// SPDX-License-Identifier: Apache-2.0
//! Dimensional annotations from neutral attributes.

use std::collections::BTreeMap;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::names::NativeName;
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::design::parameter::{DeviationPair, Tolerance};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::PmiId;
use cadmpeg_ir::pmi::{
    PmiAnnotation, PmiDefinition, PmiDimension, PmiDimensionKind as DimensionKind, PmiQuantity,
    PmiTarget, PmiValue,
};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::unknown::part::{Cause, GivenUpRecord};
use cadmpeg_ir::{AnnotationBuilder, Exactness};

use crate::loss::CreoLossCode;

use super::attributes::{Attribute, Value};
use super::elements::Element;

const SYMMETRIC_LENGTH_LIMIT_ROUNDING_TOLERANCE_MM: f64 = 1.0e-9;
const SYMMETRIC_ANGLE_LIMIT_ROUNDING_TOLERANCE_RAD: f64 = 1.0e-12;
const DEVIATION_LIMIT_RELEASE: u32 = 4;
const ABSOLUTE_LIMIT_RELEASE: u32 = 10;

/// A tolerance as the attributes state it: deviations about the nominal, or
/// the lower and upper bounds.
#[derive(Clone, Copy, Debug, PartialEq)]
enum DimensionTolerance {
    PlusMinus { lower: PmiValue, upper: PmiValue },
    Limits { lower: PmiValue, upper: PmiValue },
}

/// A dimension admitted from its kind, nominal, and stated tolerance, with
/// the native values its annotation keeps.
struct Admitted {
    dimension: PmiDimension,
    native_options: NativeOptions,
    source_settings: NativeOptions,
}

/// Admit a dimension, refusing a nominal or tolerance whose quantity
/// disagrees with the kind and reversed bounds. Bounds about a nominal are
/// its deviations; bounds with no nominal, and a pair of equal values, stay
/// native.
fn admit(
    kind: &DimensionKind,
    nominal: Option<PmiValue>,
    tolerance: Option<DimensionTolerance>,
    mode: Option<&[u8]>,
) -> Result<Admitted, String> {
    let expected = kind.quantity().or(nominal.map(|value| value.quantity));
    if nominal.is_some_and(|value| Some(value.quantity) != expected) {
        return Err("dimension nominal quantity disagrees with its kind".into());
    }
    let mut native_options = NativeOptions::new();
    let mut source_settings = NativeOptions::new();
    let stated = match tolerance {
        None => None,
        Some(
            DimensionTolerance::PlusMinus { lower, upper }
            | DimensionTolerance::Limits { lower, upper },
        ) if lower.quantity != upper.quantity => {
            return Err("dimension tolerance quantities disagree".into());
        }
        Some(
            DimensionTolerance::PlusMinus { lower, .. } | DimensionTolerance::Limits { lower, .. },
        ) if expected.is_some_and(|quantity| quantity != lower.quantity) => {
            return Err("dimension tolerance quantity disagrees with its kind or nominal".into());
        }
        Some(DimensionTolerance::Limits { lower, upper })
            if lower.value.get() > upper.value.get() =>
        {
            return Err("dimension lower limit exceeds its upper limit".into());
        }
        Some(tolerance) => {
            let (pair, stored) = match tolerance {
                DimensionTolerance::PlusMinus { lower, upper } => (
                    Some(DeviationPair::new(lower.value, upper.value)),
                    [
                        (cadmpeg_ir::codec_name!("creo:lower_deviation"), lower),
                        (cadmpeg_ir::codec_name!("creo:upper_deviation"), upper),
                    ],
                ),
                DimensionTolerance::Limits { lower, upper } => (
                    nominal.and_then(|nominal| {
                        DeviationPair::of_limits(nominal.value, lower.value, upper.value)
                    }),
                    [
                        (cadmpeg_ir::codec_name!("creo:lower_limit"), lower),
                        (cadmpeg_ir::codec_name!("creo:upper_limit"), upper),
                    ],
                ),
            };
            match pair {
                Some(DeviationPair::Ordered(deviations) | DeviationPair::Reversed(deviations)) => {
                    Some(Tolerance::Deviations(deviations))
                }
                Some(DeviationPair::Equal(_)) | None => {
                    for (name, value) in stored {
                        native_options.insert(name, NativeOption::measured(value));
                    }
                    None
                }
            }
        }
    };
    if tolerance.is_some() {
        if let Some(mode) = mode
            .and_then(|mode| std::str::from_utf8(mode).ok())
            .and_then(NonBlankString::new)
        {
            source_settings.insert(
                cadmpeg_ir::codec_name!("creo:tol_type"),
                NativeOption::Text(Dimension::Literal(mode)),
            );
        }
    }
    let mut dimension = PmiDimension::new(kind.clone());
    dimension.nominal = nominal.map(Dimension::Literal);
    dimension.tolerance = stated;
    Ok(Admitted {
        dimension,
        native_options,
        source_settings,
    })
}

/// How `PTC_DIM_LOWER_LIMIT` and `PTC_DIM_UPPER_LIMIT` state a dimension's bounds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LimitForm {
    /// The attributes are the lower and upper bounds.
    Absolute,
    /// The attributes are deviations below and above the nominal.
    Deviation,
}

impl LimitForm {
    fn other(self) -> Self {
        match self {
            Self::Absolute => Self::Deviation,
            Self::Deviation => Self::Absolute,
        }
    }
}

#[derive(Default)]
struct DimensionFields<'a> {
    kind: Option<&'a [u8]>,
    nominal: Option<f64>,
    mode: Option<&'a [u8]>,
    tolerance: Option<f64>,
    upper_tolerance: Option<f64>,
    lower_tolerance: Option<f64>,
    upper_limit: Option<f64>,
    lower_limit: Option<f64>,
    angular_unit: Option<&'a [u8]>,
    duplicate: bool,
    invalid: bool,
    offset: Option<usize>,
}

struct ProjectedDimension {
    owner: u32,
    owner_type: u32,
    offset: usize,
    definition: Admitted,
    targets: Vec<PmiTarget>,
}

/// Source-wide inputs to dimension values.
pub(super) struct DimensionSource {
    /// Millimetres per model length unit, when the unit system is known.
    pub(super) length_scale_mm: Option<f64>,
    /// Disagreement between the unit-system length name and stored scale,
    /// when both are present and do not agree.
    pub(super) length_unit_conflict: Option<String>,
    /// Major release of the saving product, from the `#Creo  TM` banner.
    pub(super) release_major: Option<u32>,
}

/// Annotation elements by section and the targets of their dimension slots.
pub(super) struct AnnotationIndex<'a> {
    pub(super) elements: &'a [(&'a str, Vec<Option<Element>>)],
    pub(super) dimension_targets: &'a BTreeMap<(&'a str, u32), super::targets::DimensionTarget>,
}

/// Returns the byte ranges of the dimension attribute rows that name no owner.
pub(super) fn transfer(
    ctx: &DecodeContext<'_>,
    attributes: &[Option<Attribute<'_>>],
    index: &AnnotationIndex<'_>,
    source: &DimensionSource,
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder,
    losses: &mut Vec<LossNote>,
) -> Result<Vec<(usize, usize)>, CodecError> {
    let mut ownerless = Vec::new();
    let mut fields_by_owner = BTreeMap::<(u32, u32), DimensionFields<'_>>::new();
    let mut unresolved = 0usize;
    let mut unformed = Vec::new();
    for attribute in attributes.iter().flatten() {
        if !dimension_field(attribute.name) {
            continue;
        }
        let (Some(owner), Some(owner_type)) = (attribute.owner, attribute.owner_type) else {
            ownerless.push((attribute.offset, attribute.end));
            continue;
        };
        add_attribute(
            fields_by_owner.entry((owner, owner_type)).or_default(),
            attribute,
        );
    }

    let mut elements_by_owner = BTreeMap::<(u32, u32), Vec<(&str, Element)>>::new();
    for (section, elements) in index.elements {
        for element in elements.iter().flatten() {
            if element.annotation_type == Some(8) {
                elements_by_owner
                    .entry((element.owner, element.owner_type))
                    .or_default()
                    .push((section, *element));
            }
        }
    }

    let mut projected = Vec::new();
    let mut length_dimensions = 0usize;
    let mut assumed_length_kinds = 0usize;
    let mut surface_targets = 0usize;
    let mut edge_targets = 0usize;
    let mut conflicting = 0usize;
    let mut assumed_angular_units = 0usize;
    let mut assumed_deviation_limits = 0usize;
    let mut assumed_absolute_limits = 0usize;
    for (owner, fields) in fields_by_owner {
        let record = super::pmi_record(format_args!("{}:{}", owner.1, owner.0));
        let Some(kind) = fields.kind else {
            unformed.push(record);
            continue;
        };
        let Some(candidates) = elements_by_owner.get(&owner) else {
            unformed.push(record);
            continue;
        };
        // More than one annotation element claims the owner.
        if candidates.len() != 1 {
            unformed.push(record);
            continue;
        }
        if fields.duplicate {
            conflicting += 1;
        }
        let mut partial = fields.invalid;
        let (section, element) = candidates[0];
        let Some(kind_text) = std::str::from_utf8(kind)
            .ok()
            .filter(|text| !text.is_empty())
        else {
            unformed.push(record);
            continue;
        };
        let Some(dimension_kind) = dimension_kind(kind_text) else {
            unformed.push(record);
            continue;
        };
        let is_unknown_kind = matches!(dimension_kind, DimensionKind::Native(_));
        let quantity = dimension_kind.quantity().unwrap_or(PmiQuantity::Length);
        if quantity == PmiQuantity::Angle
            && !matches!(
                fields.angular_unit,
                Some(unit) if unit == b"Degrees" || unit == b"Radians"
            )
        {
            assumed_angular_units += 1;
        }
        let length_scale = source.length_scale_mm.unwrap_or(1.0);
        let nominal = match fields.nominal {
            Some(value) => match value_for(value, quantity, length_scale) {
                Some(value) => Some(value),
                None => {
                    unformed.push(record);
                    continue;
                }
            },
            None => None,
        };
        let (mut form, form_selected) = limit_form(source.release_major, &fields);
        let (mut dimension_tolerance, mut unresolved_tolerance) =
            tolerance(&fields, fields.nominal, form, quantity, length_scale);
        let admissible = |candidate: &Option<DimensionTolerance>| {
            candidate.is_some() && admit(&dimension_kind, nominal, *candidate, fields.mode).is_ok()
        };
        if !form_selected && reads_limits(&fields) && !admissible(&dimension_tolerance) {
            let other = form.other();
            let retry = tolerance(&fields, fields.nominal, other, quantity, length_scale);
            if admissible(&retry.0) {
                (dimension_tolerance, unresolved_tolerance) = retry;
                form = other;
            }
        }
        let assumed_form = !form_selected && dimension_tolerance.is_some() && reads_limits(&fields);
        partial |= unresolved_tolerance;
        let definition = match admit(&dimension_kind, nominal, dimension_tolerance, fields.mode) {
            Ok(definition) => {
                if assumed_form {
                    match form {
                        LimitForm::Deviation => assumed_deviation_limits += 1,
                        LimitForm::Absolute => assumed_absolute_limits += 1,
                    }
                }
                definition
            }
            Err(_) => {
                let Ok(definition) = admit(&dimension_kind, nominal, None, fields.mode) else {
                    unformed.push(record);
                    continue;
                };
                partial = true;
                definition
            }
        };
        if quantity == PmiQuantity::Length {
            length_dimensions += 1;
        }
        let Some(offset) = fields.offset else {
            unformed.push(record);
            continue;
        };
        let target = element
            .annotation
            .and_then(|slot| index.dimension_targets.get(&(section, slot)));
        surface_targets += usize::from(target.is_some_and(|target| !target.from_edges));
        edge_targets += usize::from(target.is_some_and(|target| target.from_edges));
        let targets = target
            .map(|target| target.faces.clone())
            .unwrap_or_default();
        unresolved += usize::from(partial);
        projected.push(ProjectedDimension {
            owner: element.owner,
            owner_type: element.owner_type,
            offset,
            definition,
            targets,
        });
        if is_unknown_kind {
            assumed_length_kinds += 1;
        }
    }

    for dimension in &projected {
        let id = PmiId::try_from(format!(
            "creo:annotation:pmi#{}:{}",
            dimension.owner_type, dimension.owner
        ))
        .map_err(|_| CodecError::malformed("invalid Creo dimension identity"))?;
        ctx.charge_entities(1, "Creo dimensional annotation")?;
        super::super::native::annotate(
            annotations,
            &id,
            "NeuPrtSld",
            cadmpeg_core::decode::u64_from_index(dimension.offset),
            "dimensional attributes",
            Exactness::Derived,
        )?;
        let mut annotation = PmiAnnotation::new(
            id,
            dimension.targets.iter().cloned().map(Into::into).collect(),
            PmiDefinition::Dimension(dimension.definition.dimension.clone()),
        );
        annotation
            .native_options
            .clone_from(&dimension.definition.native_options);
        annotation
            .source_settings
            .clone_from(&dimension.definition.source_settings);
        ir.model.pmi.push(annotation);
    }

    if unresolved != 0 {
        losses.push(CreoLossCode::PmiRecordUnresolved.note(format!(
            "{unresolved} transferred dimension(s) have an invalid attribute value or an unresolved tolerance mode."
        )));
    }
    let code = CreoLossCode::PmiRecordUnresolved.kind();
    for record in &unformed {
        losses.push(
            GivenUpRecord::new(
                cadmpeg_ir::ids::Identity::new(record)?,
                Cause::Undecoded,
                format_args!("{code}: the dimensional attributes form no PMI record"),
            )
            .loss(),
        );
    }
    if conflicting != 0 {
        losses.push(CreoLossCode::PmiFirstAttributeAssumed.note(format!(
            "{conflicting} dimension(s) use the first value of conflicting attributes."
        )));
    }
    let untargeted = projected
        .iter()
        .filter(|dimension| dimension.targets.is_empty())
        .count();
    if untargeted != 0 {
        losses.push(CreoLossCode::PmiAssociationsUnresolved.note(format!(
            "{untargeted} dimensional annotation(s) have unresolved geometric targets."
        )));
    }
    if !projected.is_empty() {
        losses.push(CreoLossCode::PmiAssociationsUnresolved.note(format!(
            "{} dimensional annotation(s) have unresolved display state.",
            projected.len()
        )));
        losses.push(CreoLossCode::PmiModifiersUnresolved.note(format!(
            "{} dimensional annotation(s) have unresolved modifiers.",
            projected.len()
        )));
    }
    if surface_targets != 0 {
        losses.push(CreoLossCode::PmiDimensionTargetInferred.note(format!(
            "{surface_targets} dimension(s) use the faces of their referenced surfaces, or the visible faces on a referenced datum cylinder, as targets."
        )));
    }
    if edge_targets != 0 {
        losses.push(CreoLossCode::PmiDimensionTargetInferred.note(format!(
            "{edge_targets} dimension(s) referencing two edges use, for each edge, its face that the other edge does not bound."
        )));
    }
    if assumed_length_kinds != 0 {
        losses.push(CreoLossCode::PmiDimensionKindInferred.note(format!(
            "{assumed_length_kinds} dimension(s) with an unknown kind use length values by assumption."
        )));
    }
    if assumed_deviation_limits + assumed_absolute_limits != 0 {
        losses.push(CreoLossCode::PmiDimensionLimitFormAssumed.note(format!(
            "{assumed_deviation_limits} dimension(s) read their limit attributes as deviations from the nominal and {assumed_absolute_limits} as absolute bounds; deviations are read when both values lie nearer zero than the nominal, or when only that form gives a valid tolerance."
        )));
    }
    if assumed_angular_units != 0 {
        losses.push(CreoLossCode::PmiAngularUnitAssumed.note(format!(
            "{assumed_angular_units} angular dimension(s) use stored radians by assumption."
        )));
    }
    if length_dimensions != 0 {
        if let Some(conflict) = &source.length_unit_conflict {
            losses.push(CreoLossCode::PmiLengthUnitAssumed.note(format!(
                "Dimensional lengths use the stored scale while {conflict}"
            )));
        } else if source.length_scale_mm.is_none() {
            losses.push(
                CreoLossCode::PmiLengthUnitAssumed
                    .note("Dimensional lengths use the default millimetre unit."),
            );
        }
    }
    Ok(ownerless)
}

pub(super) fn dimension_field(name: &[u8]) -> bool {
    matches!(
        name,
        b"PTC_DIM_TYPE"
            | b"PTC_DIM_NOMINAL_VAL"
            | b"PTC_TOLERANCE_MODE"
            | b"PTC_DIM_TOL_VALUE"
            | b"PTC_DIM_UPPER_TOL_VALUE"
            | b"PTC_DIM_LOWER_TOL_VALUE"
            | b"PTC_DIM_UPPER_LIMIT"
            | b"PTC_DIM_LOWER_LIMIT"
            | b"PTC_DIM_ANGULARDIM_UNIT"
    )
}

fn add_attribute<'a>(fields: &mut DimensionFields<'a>, attribute: &Attribute<'a>) {
    match (attribute.name, attribute.value) {
        (b"PTC_DIM_TYPE", Value::Text(value)) => {
            fields.duplicate |= retain_first_text(&mut fields.kind, value);
            fields.offset.get_or_insert(attribute.offset);
        }
        (b"PTC_TOLERANCE_MODE", Value::Text(value)) => {
            fields.duplicate |= retain_first_text(&mut fields.mode, value);
        }
        (b"PTC_DIM_ANGULARDIM_UNIT", Value::Text(value)) => {
            fields.duplicate |= retain_first_text(&mut fields.angular_unit, value);
        }
        (b"PTC_DIM_NOMINAL_VAL", Value::Real(Some(value))) => {
            fields.duplicate |= retain_first_real(&mut fields.nominal, value);
        }
        (b"PTC_DIM_TOL_VALUE", Value::Real(Some(value))) => {
            fields.duplicate |= retain_first_real(&mut fields.tolerance, value);
        }
        (b"PTC_DIM_UPPER_TOL_VALUE", Value::Real(Some(value))) => {
            fields.duplicate |= retain_first_real(&mut fields.upper_tolerance, value);
        }
        (b"PTC_DIM_LOWER_TOL_VALUE", Value::Real(Some(value))) => {
            fields.duplicate |= retain_first_real(&mut fields.lower_tolerance, value);
        }
        (b"PTC_DIM_UPPER_LIMIT", Value::Real(Some(value))) => {
            fields.duplicate |= retain_first_real(&mut fields.upper_limit, value);
        }
        (b"PTC_DIM_LOWER_LIMIT", Value::Real(Some(value))) => {
            fields.duplicate |= retain_first_real(&mut fields.lower_limit, value);
        }
        _ => fields.invalid = true,
    }
}

fn retain_first_text<'a>(slot: &mut Option<&'a [u8]>, value: &'a [u8]) -> bool {
    match slot {
        Some(previous) => *previous != value,
        None => {
            *slot = Some(value);
            false
        }
    }
}

fn retain_first_real(slot: &mut Option<f64>, value: f64) -> bool {
    match slot {
        Some(previous) => previous.to_bits() != value.to_bits(),
        None => {
            *slot = Some(value);
            false
        }
    }
}

fn dimension_kind(source: &str) -> Option<DimensionKind> {
    Some(match source {
        "Linear" => DimensionKind::Linear,
        "Diameter" => DimensionKind::Diameter,
        "Radius" => DimensionKind::Radius,
        "Angle" => DimensionKind::Angular,
        _ => DimensionKind::Native(NativeName::text(
            cadmpeg_ir::codec_id!("creo"),
            NonBlankString::new(source)?,
        )),
    })
}

fn value_for(value: f64, quantity: PmiQuantity, length_scale: f64) -> Option<PmiValue> {
    let value = if quantity == PmiQuantity::Length {
        value * length_scale
    } else {
        value
    };
    PmiValue::new(value, quantity)
}

/// The limit form a dimension uses, and whether the saving release selects it.
fn limit_form(release_major: Option<u32>, fields: &DimensionFields<'_>) -> (LimitForm, bool) {
    match release_major {
        Some(DEVIATION_LIMIT_RELEASE) => (LimitForm::Deviation, true),
        Some(ABSOLUTE_LIMIT_RELEASE) => (LimitForm::Absolute, true),
        _ => {
            let nearer_zero = |value: f64, nominal: f64| (value - nominal).abs() > value.abs();
            let form = match (fields.nominal, fields.lower_limit, fields.upper_limit) {
                (Some(nominal), Some(lower), Some(upper))
                    if nearer_zero(lower, nominal) && nearer_zero(upper, nominal) =>
                {
                    LimitForm::Deviation
                }
                _ => LimitForm::Absolute,
            };
            (form, false)
        }
    }
}

/// Whether the dimension's tolerance mode takes its values from the limit attributes.
fn reads_limits(fields: &DimensionFields<'_>) -> bool {
    match fields.mode {
        Some(b"Limits") => true,
        Some(b"+- Symmetric") => fields.tolerance.is_none(),
        Some(b"Plus-Minus") => fields.upper_tolerance.is_none() || fields.lower_tolerance.is_none(),
        _ => false,
    }
}

/// The lower and upper bounds the limit attributes state, in source units.
fn absolute_limits(
    fields: &DimensionFields<'_>,
    nominal: Option<f64>,
    form: LimitForm,
) -> Option<(f64, f64)> {
    let lower = fields.lower_limit?;
    let upper = fields.upper_limit?;
    match form {
        LimitForm::Absolute => Some((lower, upper)),
        LimitForm::Deviation => nominal.map(|nominal| (nominal - lower, nominal + upper)),
    }
}

fn tolerance(
    fields: &DimensionFields<'_>,
    nominal: Option<f64>,
    form: LimitForm,
    quantity: PmiQuantity,
    length_scale: f64,
) -> (Option<DimensionTolerance>, bool) {
    let limits = absolute_limits(fields, nominal, form);
    match fields.mode {
        Some(b"Limits") => match limits {
            Some((lower, upper)) => match (
                value_for(lower, quantity, length_scale),
                value_for(upper, quantity, length_scale),
            ) {
                (Some(lower), Some(upper)) => {
                    (Some(DimensionTolerance::Limits { lower, upper }), false)
                }
                _ => (None, true),
            },
            _ => (None, true),
        },
        Some(b"+- Symmetric") => {
            let magnitude = fields.tolerance.or_else(|| {
                let nominal = nominal?;
                let (lower, upper) = limits?;
                let lower_deviation = (lower - nominal).abs();
                let upper_deviation = (upper - nominal).abs();
                let (lower_comparison, upper_comparison, rounding_tolerance) = match quantity {
                    PmiQuantity::Length => (
                        lower_deviation * length_scale,
                        upper_deviation * length_scale,
                        SYMMETRIC_LENGTH_LIMIT_ROUNDING_TOLERANCE_MM,
                    ),
                    PmiQuantity::Angle => (
                        lower_deviation,
                        upper_deviation,
                        SYMMETRIC_ANGLE_LIMIT_ROUNDING_TOLERANCE_RAD,
                    ),
                    PmiQuantity::Ratio | PmiQuantity::Area => return None,
                };
                ((lower_comparison - upper_comparison).abs() <= rounding_tolerance)
                    .then_some(f64::midpoint(lower_deviation, upper_deviation))
            });
            match magnitude.and_then(|value| value_for(value.abs(), quantity, length_scale)) {
                Some(magnitude) => match PmiValue::new(-magnitude.value.get(), quantity) {
                    Some(negative) => (
                        Some(DimensionTolerance::PlusMinus {
                            lower: negative,
                            upper: magnitude,
                        }),
                        false,
                    ),
                    None => (None, true),
                },
                None => (None, true),
            }
        }
        Some(b"Plus-Minus") => {
            let stated = match (fields.upper_tolerance, fields.lower_tolerance) {
                (Some(upper), Some(lower)) => value_for(-lower.abs(), quantity, length_scale)
                    .zip(value_for(upper.abs(), quantity, length_scale))
                    .map(|(lower, upper)| DimensionTolerance::PlusMinus { lower, upper }),
                // Bounds state their deviations only about a nominal.
                _ => nominal.and(limits).and_then(|(lower, upper)| {
                    Some(DimensionTolerance::Limits {
                        lower: value_for(lower, quantity, length_scale)?,
                        upper: value_for(upper, quantity, length_scale)?,
                    })
                }),
            };
            (stated, stated.is_none())
        }
        Some(b"Nominal") => (
            None,
            fields.tolerance.is_some()
                || fields.upper_tolerance.is_some()
                || fields.lower_tolerance.is_some()
                || fields.upper_limit.is_some()
                || fields.lower_limit.is_some(),
        ),
        Some(_) => (None, true),
        None => (
            None,
            fields.tolerance.is_some()
                || fields.upper_tolerance.is_some()
                || fields.lower_tolerance.is_some()
                || fields.upper_limit.is_some()
                || fields.lower_limit.is_some(),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::{
        add_attribute, dimension_kind, tolerance, transfer, AnnotationIndex, Attribute,
        DimensionFields, DimensionKind, DimensionSource, DimensionTolerance, Element, LimitForm,
        Value,
    };
    use crate::loss::CreoLossCode;
    use cadmpeg_ir::document::CadIr;
    use cadmpeg_ir::pmi::{PmiAnnotation, PmiDefinition, PmiQuantity, PmiValue};
    use cadmpeg_ir::report::loss::LossNote;
    use cadmpeg_ir::AnnotationBuilder;
    use std::collections::BTreeMap;
    use std::f64::consts::PI;

    const VALUE_TOLERANCE: f64 = 1.0e-12;
    const CTC_ANGLE_NOMINAL_RADIANS: f64 = 1.047_197_551_196_596_6;
    const CTC_ANGLE_TOLERANCE_RADIANS: f64 = 0.008_726_646_259_971_65;

    #[track_caller]
    fn close(actual: f64, expected: f64) {
        assert!((actual - expected).abs() < VALUE_TOLERANCE);
    }

    #[track_caller]
    fn assert_limits(
        tolerance: Option<DimensionTolerance>,
        expected_lower: f64,
        expected_upper: f64,
    ) {
        let Some(DimensionTolerance::Limits { lower, upper }) = tolerance else {
            panic!("limit tolerance")
        };
        close(lower.value.get(), expected_lower);
        close(upper.value.get(), expected_upper);
    }

    #[track_caller]
    fn assert_plus_minus(
        tolerance: Option<DimensionTolerance>,
        expected_lower: f64,
        expected_upper: f64,
    ) {
        let Some(DimensionTolerance::PlusMinus { lower, upper }) = tolerance else {
            panic!("plus-minus tolerance")
        };
        close(lower.value.get(), expected_lower);
        close(upper.value.get(), expected_upper);
    }

    fn numeric_dimension(
        kind: &str,
        fields: &DimensionFields<'static>,
    ) -> (
        Option<PmiValue>,
        Option<DimensionTolerance>,
        bool,
        DimensionKind,
    ) {
        let dimension_kind = dimension_kind(kind).expect("a stated kind");
        let quantity = dimension_kind.quantity().unwrap_or(PmiQuantity::Length);
        let raw_nominal = fields.nominal;
        let (tolerance, unresolved) =
            tolerance(fields, raw_nominal, LimitForm::Absolute, quantity, 1.0);
        let nominal =
            raw_nominal.map(|value| PmiValue::new(value, quantity).expect("finite nominal"));
        (nominal, tolerance, unresolved, dimension_kind)
    }

    #[test]
    fn limits_use_absolute_bounds_from_the_ctc_workbook() {
        let (nominal, tolerance, unresolved, kind) = numeric_dimension(
            "Diameter",
            &DimensionFields {
                nominal: Some(35.0),
                mode: Some(b"Limits"),
                upper_limit: Some(35.2),
                lower_limit: Some(34.8),
                ..DimensionFields::default()
            },
        );
        assert_eq!(kind, DimensionKind::Diameter);
        close(nominal.expect("nominal").value.get(), 35.0);
        assert_limits(tolerance, 34.8, 35.2);
        assert!(!unresolved);
    }

    #[test]
    fn symmetric_tolerance_uses_signed_deviations_from_the_ctc_workbook() {
        let (_, tolerance, unresolved, kind) = numeric_dimension(
            "Diameter",
            &DimensionFields {
                nominal: Some(25.0),
                mode: Some(b"+- Symmetric"),
                tolerance: Some(0.15),
                upper_limit: Some(25.15),
                lower_limit: Some(24.85),
                ..DimensionFields::default()
            },
        );
        assert_eq!(kind, DimensionKind::Diameter);
        assert_plus_minus(tolerance, -0.15, 0.15);
        assert!(!unresolved);
    }

    #[test]
    fn plus_minus_fields_preserve_unequal_and_one_sided_signs() {
        for (nominal, upper_value, lower_value, expected_lower, expected_upper) in [
            (20.0, 0.05, 0.1, -0.1, 0.05),
            (20.0, 0.1, 0.05, -0.05, 0.1),
            (35.0, 0.2, 0.0, 0.0, 0.2),
            (35.0, 0.0, 0.2, -0.2, 0.0),
        ] {
            let (_, tolerance, unresolved, kind) = numeric_dimension(
                "Diameter",
                &DimensionFields {
                    nominal: Some(nominal),
                    mode: Some(b"Plus-Minus"),
                    upper_tolerance: Some(upper_value),
                    lower_tolerance: Some(lower_value),
                    ..DimensionFields::default()
                },
            );
            assert_eq!(kind, DimensionKind::Diameter);
            assert_plus_minus(tolerance, expected_lower, expected_upper);
            assert!(!unresolved);
        }
    }

    #[test]
    fn angular_tolerance_values_are_radians_as_in_the_step_twin() {
        let (nominal, tolerance, unresolved, kind) = numeric_dimension(
            "Angle",
            &DimensionFields {
                nominal: Some(CTC_ANGLE_NOMINAL_RADIANS),
                mode: Some(b"+- Symmetric"),
                tolerance: Some(CTC_ANGLE_TOLERANCE_RADIANS),
                angular_unit: Some(b"Degrees"),
                ..DimensionFields::default()
            },
        );
        assert_eq!(kind, DimensionKind::Angular);
        close(nominal.expect("nominal").value.get(), PI / 3.0);
        assert_plus_minus(tolerance, -PI / 360.0, PI / 360.0);
        assert!(!unresolved);
    }

    #[test]
    fn symmetric_limit_inference_allows_floating_point_rounding() {
        let (_, tolerance, unresolved, _) = numeric_dimension(
            "Diameter",
            &DimensionFields {
                nominal: Some(25.0),
                mode: Some(b"+- Symmetric"),
                upper_limit: Some(25.150_000_000_000_002),
                lower_limit: Some(24.85),
                ..DimensionFields::default()
            },
        );
        assert_plus_minus(tolerance, -0.15, 0.15);
        assert!(!unresolved);
    }

    #[test]
    fn conflicting_auxiliary_values_keep_the_first_supported_nominal() {
        let mut fields = DimensionFields {
            nominal: Some(85.0),
            mode: Some(b"Nominal"),
            ..DimensionFields::default()
        };
        let first = Attribute {
            name: b"PTC_DIM_UPPER_TOL_VALUE",
            value: Value::Real(Some(0.01)),
            owner: Some(3886),
            owner_type: Some(3),
            unit: b"",
            offset: 1,
            end: 2,
        };
        let conflicting = Attribute {
            value: Value::Real(Some(0.02)),
            offset: 2,
            ..first
        };
        add_attribute(&mut fields, &first);
        add_attribute(&mut fields, &conflicting);
        close(fields.nominal.expect("preserved nominal"), 85.0);
        close(fields.upper_tolerance.expect("first tolerance"), 0.01);
        assert!(fields.duplicate);
        let (tolerance, unresolved) = tolerance(
            &fields,
            fields.nominal,
            LimitForm::Absolute,
            PmiQuantity::Length,
            1.0,
        );
        assert!(tolerance.is_none());
        assert!(unresolved);
    }

    fn transferred_radius(
        length_scale_mm: Option<f64>,
        length_unit_conflict: Option<&str>,
    ) -> (Vec<PmiAnnotation>, Vec<LossNote>) {
        let attribute = |name: &'static [u8], value, offset| Attribute {
            name,
            value,
            owner: Some(7),
            owner_type: Some(3),
            unit: b"",
            offset,
            end: offset + 1,
        };
        let attributes = [
            Some(attribute(b"PTC_DIM_TYPE", Value::Text(b"Radius"), 40)),
            Some(attribute(
                b"PTC_DIM_NOMINAL_VAL",
                Value::Real(Some(5.0)),
                60,
            )),
        ];
        let elements = [(
            "BasFullData",
            vec![Some(Element {
                owner: 7,
                owner_type: 3,
                annotation: None,
                annotation_type: Some(8),
            })],
        )];
        let dimension_targets = BTreeMap::new();
        let index = AnnotationIndex {
            elements: &elements,
            dimension_targets: &dimension_targets,
        };
        let mut ir = CadIr::empty();
        let mut losses = Vec::new();
        crate::decode::with_service_context(|ctx| {
            transfer(
                ctx,
                &attributes,
                &index,
                &DimensionSource {
                    length_scale_mm,
                    length_unit_conflict: length_unit_conflict.map(str::to_owned),
                    release_major: None,
                },
                &mut ir,
                &mut AnnotationBuilder::new(),
                &mut losses,
            )
        })
        .expect("radius dimension transfers");
        (ir.model.pmi, losses)
    }

    #[test]
    fn radius_dimension_type_decodes_as_a_length_radius() {
        for (length_scale_mm, expected_nominal_mm) in [(None, 5.0), (Some(25.4), 127.0)] {
            let (pmi, losses) = transferred_radius(length_scale_mm, None);
            assert_eq!(pmi.len(), 1);
            let PmiDefinition::Dimension(dimension) = &pmi[0].definition else {
                panic!("dimension definition")
            };
            assert_eq!(&dimension.dimension, &DimensionKind::Radius);
            let nominal = dimension.literal_nominal().expect("nominal");
            assert_eq!(nominal.quantity, PmiQuantity::Length);
            close(nominal.value.get(), expected_nominal_mm);
            assert!(losses
                .iter()
                .all(|loss| loss.code != CreoLossCode::PmiDimensionKindInferred.kind()));
        }
    }

    #[test]
    fn a_length_dimension_with_conflicting_unit_readings_charges_the_unit_assumption() {
        let conflict = "the UnitSystemDef_L03 length name `in` states 25.4 mm per unit while its stored scale is 0.001 m (1 mm per unit)";
        let (pmi, losses) = transferred_radius(Some(1.0), Some(conflict));
        assert_eq!(pmi.len(), 1);
        assert_eq!(charged(&losses, CreoLossCode::PmiLengthUnitAssumed), 1);
        let loss = losses
            .iter()
            .find(|loss| loss.code == CreoLossCode::PmiLengthUnitAssumed.kind())
            .expect("unit assumption loss");
        assert!(loss.message.contains("`in`"));
        assert!(loss.message.contains("25.4"));
        assert!(loss.message.contains("0.001"));
    }

    #[test]
    fn nominal_linear_dimensions_keep_the_value_without_an_inferred_tolerance() {
        for (source_nominal, expected_nominal) in [(85.0, 85.0), (49.992_187_5, 49.992_187_5)] {
            let (nominal, tolerance, unresolved, kind) = numeric_dimension(
                "Linear",
                &DimensionFields {
                    nominal: Some(source_nominal),
                    mode: Some(b"Nominal"),
                    upper_tolerance: Some(0.01),
                    lower_tolerance: Some(0.01),
                    upper_limit: Some(source_nominal + 0.01),
                    lower_limit: Some(source_nominal - 0.01),
                    ..DimensionFields::default()
                },
            );
            assert_eq!(kind, DimensionKind::Linear);
            close(nominal.expect("nominal").value.get(), expected_nominal);
            assert!(tolerance.is_none());
            assert!(unresolved);
        }
    }

    fn transferred_annotation(
        mode: &'static [u8],
        lower: f64,
        upper: f64,
        release_major: Option<u32>,
        tolerance_values: &[(&'static [u8], f64)],
    ) -> (PmiAnnotation, Vec<LossNote>) {
        let attribute = |name: &'static [u8], value, offset| Attribute {
            name,
            value,
            owner: Some(9),
            owner_type: Some(3),
            unit: b"",
            offset,
            end: offset + 1,
        };
        let mut attributes = vec![
            Some(attribute(b"PTC_DIM_TYPE", Value::Text(b"Diameter"), 10)),
            Some(attribute(
                b"PTC_DIM_NOMINAL_VAL",
                Value::Real(Some(35.0)),
                20,
            )),
            Some(attribute(b"PTC_TOLERANCE_MODE", Value::Text(mode), 30)),
            Some(attribute(
                b"PTC_DIM_LOWER_LIMIT",
                Value::Real(Some(lower)),
                40,
            )),
            Some(attribute(
                b"PTC_DIM_UPPER_LIMIT",
                Value::Real(Some(upper)),
                50,
            )),
        ];
        attributes.extend(
            tolerance_values
                .iter()
                .map(|(name, value)| Some(attribute(name, Value::Real(Some(*value)), 60))),
        );
        let elements = [(
            "BasFullData",
            vec![Some(Element {
                owner: 9,
                owner_type: 3,
                annotation: None,
                annotation_type: Some(8),
            })],
        )];
        let dimension_targets = BTreeMap::new();
        let index = AnnotationIndex {
            elements: &elements,
            dimension_targets: &dimension_targets,
        };
        let mut ir = CadIr::empty();
        let mut losses = Vec::new();
        crate::decode::with_service_context(|ctx| {
            transfer(
                ctx,
                &attributes,
                &index,
                &DimensionSource {
                    length_scale_mm: Some(1.0),
                    length_unit_conflict: None,
                    release_major,
                },
                &mut ir,
                &mut AnnotationBuilder::new(),
                &mut losses,
            )
        })
        .expect("dimension transfers");
        assert_eq!(ir.model.pmi.len(), 1);
        (ir.model.pmi.remove(0), losses)
    }

    fn transferred_tolerance(
        mode: &'static [u8],
        lower: f64,
        upper: f64,
        release_major: Option<u32>,
        tolerance_values: &[(&'static [u8], f64)],
    ) -> (Option<DimensionTolerance>, Vec<LossNote>) {
        let (annotation, losses) =
            transferred_annotation(mode, lower, upper, release_major, tolerance_values);
        let PmiDefinition::Dimension(dimension) = &annotation.definition else {
            panic!("dimension definition")
        };
        let limits = annotation.source_settings.get("creo:tol_type")
            == Some(&cadmpeg_ir::design::options::NativeOption::Text(
                cadmpeg_ir::design::dimension::Dimension::Literal(
                    cadmpeg_core::text::NonBlankString::new("Limits").expect("a mode"),
                ),
            ));
        let nominal = dimension
            .literal_nominal()
            .map_or(0.0, |value| value.value.get());
        let length = |value| PmiValue::new(value, PmiQuantity::Length).expect("finite length");
        let tolerance = match &dimension.tolerance {
            Some(cadmpeg_ir::design::parameter::Tolerance::Deviations(deviations)) if limits => {
                Some(DimensionTolerance::Limits {
                    lower: length(nominal + deviations.lower.get()),
                    upper: length(nominal + deviations.upper.get()),
                })
            }
            Some(cadmpeg_ir::design::parameter::Tolerance::Deviations(deviations)) => {
                Some(DimensionTolerance::PlusMinus {
                    lower: length(deviations.lower.get()),
                    upper: length(deviations.upper.get()),
                })
            }
            _ => None,
        };
        (tolerance, losses)
    }

    fn limit_form_losses(losses: &[LossNote]) -> usize {
        losses
            .iter()
            .filter(|loss| loss.code == CreoLossCode::PmiDimensionLimitFormAssumed.kind())
            .count()
    }

    #[test]
    fn creo_4_limits_are_deviations_and_creo_10_limits_are_bounds() {
        for (release, lower, upper) in [(4, 0.2, 0.2), (10, 34.8, 35.2)] {
            let (tolerance, losses) =
                transferred_tolerance(b"Limits", lower, upper, Some(release), &[]);
            assert_limits(tolerance, 34.8, 35.2);
            assert_eq!(limit_form_losses(&losses), 0);
        }
    }

    #[test]
    fn a_limit_transfers_as_the_shortest_deviation_that_gives_it_back() {
        let (annotation, _) = transferred_annotation(b"Limits", 34.8, 35.2, Some(10), &[]);
        let PmiDefinition::Dimension(dimension) = &annotation.definition else {
            panic!("dimension definition")
        };
        let deviations = dimension
            .tolerance
            .as_ref()
            .and_then(cadmpeg_ir::design::parameter::Tolerance::deviations)
            .expect("deviations");
        assert_eq!(
            (deviations.lower.get(), deviations.upper.get()),
            (-0.2, 0.2)
        );
    }

    #[test]
    fn a_pair_of_equal_values_states_no_tolerance_and_stays_native() {
        for (mode, limit, magnitude, names, value) in [
            (
                b"+- Symmetric".as_slice(),
                34.8,
                [(b"PTC_DIM_TOL_VALUE".as_slice(), 0.0)].as_slice(),
                ["creo:lower_deviation", "creo:upper_deviation"],
                0.0,
            ),
            (
                b"Limits",
                35.0,
                &[],
                ["creo:lower_limit", "creo:upper_limit"],
                35.0,
            ),
        ] {
            let (annotation, losses) =
                transferred_annotation(mode, limit, limit, Some(10), magnitude);
            let PmiDefinition::Dimension(dimension) = &annotation.definition else {
                panic!("dimension definition")
            };
            assert_eq!(dimension.tolerance, None);
            for name in names {
                let Some(cadmpeg_ir::design::options::NativeOption::Length(
                    cadmpeg_ir::design::dimension::Dimension::Literal(stored),
                )) = annotation.native_options.get(name)
                else {
                    panic!("{name} is kept")
                };
                close(stored.get(), value);
            }
            assert!(annotation.source_settings.contains_key("creo:tol_type"));
            assert_eq!(limit_form_losses(&losses), 0);
        }
    }

    #[test]
    fn plus_minus_without_tolerance_values_reads_the_release_limit_form() {
        for (release, lower, upper) in [(4, 0.2, 0.2), (10, 34.8, 35.2)] {
            let (tolerance, losses) =
                transferred_tolerance(b"Plus-Minus", lower, upper, Some(release), &[]);
            assert_plus_minus(tolerance, -0.2, 0.2);
            assert_eq!(limit_form_losses(&losses), 0);
        }
    }

    #[test]
    fn plus_minus_bounds_on_one_side_of_the_nominal_keep_their_signs() {
        for (lower, upper, deviations) in [
            (35.1, 35.3, (0.1, 0.3)),
            (34.7, 34.9, (-0.3, -0.1)),
            (34.9, 35.3, (-0.1, 0.3)),
        ] {
            let (tolerance, _) = transferred_tolerance(b"Plus-Minus", lower, upper, Some(10), &[]);
            let Some(DimensionTolerance::PlusMinus { lower, upper }) = tolerance else {
                panic!("plus-minus tolerance")
            };
            assert_eq!((lower.value.get(), upper.value.get()), deviations);
        }
    }

    #[test]
    fn limits_without_a_selecting_release_are_deviations_only_nearer_zero_and_are_charged() {
        for (release, lower, upper, expected_lower, expected_upper) in [
            (None, 0.2, 0.2, 34.8, 35.2),
            (Some(7), 34.8, 35.2, 34.8, 35.2),
            (Some(3), 34.975, 34.991, 34.975, 34.991),
            (Some(12), 34.8, 35.2, 34.8, 35.2),
            (None, 35.1, 35.3, 35.1, 35.3),
        ] {
            let (tolerance, losses) = transferred_tolerance(b"Limits", lower, upper, release, &[]);
            assert_limits(tolerance, expected_lower, expected_upper);
            assert_eq!(limit_form_losses(&losses), 1);
        }
    }

    #[test]
    fn symmetric_mode_without_a_magnitude_reads_creo_4_deviations() {
        let (tolerance, losses) = transferred_tolerance(b"+- Symmetric", 0.2, 0.2, Some(4), &[]);
        assert_plus_minus(tolerance, -0.2, 0.2);
        assert_eq!(limit_form_losses(&losses), 0);
    }

    #[test]
    fn unread_limits_charge_no_limit_form() {
        let (tolerance, losses) = transferred_tolerance(
            b"Plus-Minus",
            0.2,
            0.2,
            None,
            &[
                (b"PTC_DIM_UPPER_TOL_VALUE", 0.1),
                (b"PTC_DIM_LOWER_TOL_VALUE", 0.05),
            ],
        );
        assert_plus_minus(tolerance, -0.05, 0.1);
        assert_eq!(limit_form_losses(&losses), 0);
    }

    #[test]
    fn a_selecting_release_overrides_the_nearer_zero_rule() {
        for (release, lower, upper, expected_lower, expected_upper) in
            [(4, 30.0, 40.0, 5.0, 75.0), (10, 0.2, 0.3, 0.2, 0.3)]
        {
            let (tolerance, losses) =
                transferred_tolerance(b"Limits", lower, upper, Some(release), &[]);
            assert_limits(tolerance, expected_lower, expected_upper);
            assert_eq!(limit_form_losses(&losses), 0);
        }
    }

    #[test]
    fn plus_minus_without_a_selecting_release_reads_nearer_zero_limits_as_deviations() {
        let (tolerance, losses) = transferred_tolerance(b"Plus-Minus", 0.2, 0.2, None, &[]);
        assert_plus_minus(tolerance, -0.2, 0.2);
        assert_eq!(limit_form_losses(&losses), 1);
    }

    #[test]
    fn an_invalid_rule_reading_takes_the_other_limit_form() {
        let (tolerance, losses) = transferred_tolerance(b"Limits", -0.3, 0.2, None, &[]);
        assert_limits(tolerance, -0.3, 0.2);
        assert_eq!(limit_form_losses(&losses), 1);
    }

    /// What one owner's dimension attributes transfer to, with the target the
    /// annotation element links to, if any (`true`: from edge links).
    fn transferred_dimension(
        attributes: &[(&'static [u8], Value<'static>)],
        target_from_edges: Option<bool>,
        length_scale_mm: Option<f64>,
    ) -> (Vec<PmiAnnotation>, Vec<LossNote>) {
        let attributes: Vec<_> = attributes
            .iter()
            .zip(1_usize..)
            .map(|((name, value), offset)| {
                Some(Attribute {
                    name,
                    value: *value,
                    owner: Some(7),
                    owner_type: Some(3),
                    unit: b"",
                    offset: offset * 10,
                    end: offset * 10 + 1,
                })
            })
            .collect();
        let elements = [(
            "BasFullData",
            vec![Some(Element {
                owner: 7,
                owner_type: 3,
                annotation: Some(4),
                annotation_type: Some(8),
            })],
        )];
        let mut dimension_targets = BTreeMap::new();
        if let Some(from_edges) = target_from_edges {
            dimension_targets.insert(
                ("BasFullData", 4),
                super::super::targets::DimensionTarget {
                    faces: Vec::new(),
                    from_edges,
                },
            );
        }
        let index = AnnotationIndex {
            elements: &elements,
            dimension_targets: &dimension_targets,
        };
        let mut ir = CadIr::empty();
        let mut losses = Vec::new();
        crate::decode::with_service_context(|ctx| {
            transfer(
                ctx,
                &attributes,
                &index,
                &DimensionSource {
                    length_scale_mm,
                    length_unit_conflict: None,
                    release_major: None,
                },
                &mut ir,
                &mut AnnotationBuilder::new(),
                &mut losses,
            )
        })
        .expect("dimension transfers");
        (ir.model.pmi, losses)
    }

    fn charged(losses: &[LossNote], code: CreoLossCode) -> usize {
        let kind = code.kind();
        losses.iter().filter(|loss| loss.code == kind).count()
    }

    #[test]
    fn a_length_dimension_without_a_unit_system_states_its_assumptions() {
        let radius: &[(&'static [u8], Value<'static>)] = &[
            (b"PTC_DIM_TYPE", Value::Text(b"Radius")),
            (b"PTC_DIM_NOMINAL_VAL", Value::Real(Some(5.0))),
        ];
        let (pmi, losses) = transferred_dimension(radius, None, None);
        assert_eq!(pmi.len(), 1);
        assert_eq!(charged(&losses, CreoLossCode::PmiLengthUnitAssumed), 1);
        assert_eq!(charged(&losses, CreoLossCode::PmiAssociationsUnresolved), 2);
        assert_eq!(charged(&losses, CreoLossCode::PmiModifiersUnresolved), 1);
        for code in [
            CreoLossCode::PmiAngularUnitAssumed,
            CreoLossCode::PmiDimensionKindInferred,
            CreoLossCode::PmiFirstAttributeAssumed,
            CreoLossCode::PmiDimensionTargetInferred,
            CreoLossCode::PmiRecordUnresolved,
        ] {
            assert_eq!(charged(&losses, code), 0, "{code:?}");
        }
        let (_, scaled) = transferred_dimension(radius, None, Some(25.4));
        assert_eq!(charged(&scaled, CreoLossCode::PmiLengthUnitAssumed), 0);
    }

    #[test]
    fn an_angle_without_a_stated_unit_is_charged_and_a_stated_unit_is_not() {
        let angle = |unit: Option<&'static [u8]>| {
            let mut attributes: Vec<(&'static [u8], Value<'static>)> = vec![
                (b"PTC_DIM_TYPE", Value::Text(b"Angle")),
                (b"PTC_DIM_NOMINAL_VAL", Value::Real(Some(1.0))),
            ];
            if let Some(unit) = unit {
                attributes.push((b"PTC_DIM_ANGULARDIM_UNIT", Value::Text(unit)));
            }
            transferred_dimension(&attributes, None, None).1
        };
        let assumed = angle(None);
        assert_eq!(charged(&assumed, CreoLossCode::PmiAngularUnitAssumed), 1);
        assert_eq!(charged(&assumed, CreoLossCode::PmiLengthUnitAssumed), 0);
        for unit in [&b"Degrees"[..], b"Radians"] {
            assert_eq!(
                charged(&angle(Some(unit)), CreoLossCode::PmiAngularUnitAssumed),
                0
            );
        }
    }

    #[test]
    fn an_unrecognized_kind_stays_native_and_is_read_as_a_length() {
        let (pmi, losses) = transferred_dimension(
            &[
                (b"PTC_DIM_TYPE", Value::Text(b"Ordinate")),
                (b"PTC_DIM_NOMINAL_VAL", Value::Real(Some(5.0))),
            ],
            None,
            None,
        );
        assert_eq!(charged(&losses, CreoLossCode::PmiDimensionKindInferred), 1);
        let PmiDefinition::Dimension(dimension) = &pmi[0].definition else {
            panic!("dimension definition")
        };
        assert!(matches!(dimension.dimension, DimensionKind::Native(_)));
    }

    #[test]
    fn conflicting_dimension_attributes_keep_the_first_value() {
        let (pmi, losses) = transferred_dimension(
            &[
                (b"PTC_DIM_TYPE", Value::Text(b"Linear")),
                (b"PTC_DIM_NOMINAL_VAL", Value::Real(Some(5.0))),
                (b"PTC_DIM_NOMINAL_VAL", Value::Real(Some(6.0))),
            ],
            None,
            Some(1.0),
        );
        assert_eq!(charged(&losses, CreoLossCode::PmiFirstAttributeAssumed), 1);
        let PmiDefinition::Dimension(dimension) = &pmi[0].definition else {
            panic!("dimension definition")
        };
        close(
            dimension.literal_nominal().expect("nominal").value.get(),
            5.0,
        );
    }

    #[test]
    fn a_dimension_attribute_of_another_value_type_is_counted_as_unresolved() {
        let (pmi, losses) = transferred_dimension(
            &[
                (b"PTC_DIM_TYPE", Value::Text(b"Linear")),
                (b"PTC_DIM_NOMINAL_VAL", Value::Text(b"5")),
            ],
            None,
            Some(1.0),
        );
        assert_eq!(pmi.len(), 1);
        assert_eq!(charged(&losses, CreoLossCode::PmiRecordUnresolved), 1);
    }

    #[test]
    fn a_dimension_target_from_surfaces_or_edges_is_charged_apart() {
        let linear: &[(&'static [u8], Value<'static>)] = &[
            (b"PTC_DIM_TYPE", Value::Text(b"Linear")),
            (b"PTC_DIM_NOMINAL_VAL", Value::Real(Some(5.0))),
        ];
        for from_edges in [false, true] {
            let (_, losses) = transferred_dimension(linear, Some(from_edges), Some(1.0));
            assert_eq!(
                charged(&losses, CreoLossCode::PmiDimensionTargetInferred),
                1
            );
            let note = losses
                .iter()
                .find(|loss| loss.code == CreoLossCode::PmiDimensionTargetInferred.kind())
                .expect("target note");
            assert_eq!(note.message.contains("two edges"), from_edges);
        }
    }
}
