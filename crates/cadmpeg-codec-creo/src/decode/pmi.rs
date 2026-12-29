// SPDX-License-Identifier: Apache-2.0
//! Geometric tolerances from neutral attributes and annotation elements.

mod dimensions;
mod elements;
pub(super) mod tags;
mod targets;

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::names::NativeName;
use cadmpeg_ir::design::options::NativeOptions;
use std::collections::BTreeMap;
use std::num::NonZeroU32;

use cadmpeg_core::decode::{ArenaClass, DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::PmiId;
use cadmpeg_ir::pmi::modifiers::{DatumModifier, ToleranceModifier};
use cadmpeg_ir::pmi::{
    DatumReference, GeometricToleranceKind, PmiAnnotation, PmiDefinition, PmiMagnitude,
    PmiQuantity, PmiTarget, PmiValue,
};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::topology::Unstated;
use cadmpeg_ir::unknown::part::{Cause, DecodeParts, GivenUpPart, GivenUpRecord, Part};
use cadmpeg_ir::{AnnotationBuilder, Exactness};

use crate::attributes;
use crate::container::{ContainerScan, UnitHeapConflict};
use crate::loss::CreoLossCode;

use crate::attributes::{Attribute, Value};

#[derive(Default)]
struct Tolerance<'a> {
    kind: Option<&'a [u8]>,
    magnitude: Option<f64>,
    secondary: Option<&'a [u8]>,
    all_around: Option<bool>,
    text_below: Option<(&'a [u8], usize)>,
    invalid_decoration: bool,
    datums: [[Option<DatumLabel<'a>>; 3]; 2],
    duplicate: bool,
    offset: usize,
}

#[derive(Clone, Copy)]
struct DatumLabel<'a> {
    text: &'a [u8],
    offset: usize,
}

#[derive(Default)]
struct DatumState {
    ids: BTreeMap<String, PmiId>,
    unresolved: Vec<String>,
}

pub(super) fn transfer(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan<'_>,
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder,
    losses: &mut Vec<LossNote>,
    given_up: &mut Vec<GivenUpPart>,
) -> Result<BTreeMap<u32, Vec<PmiTarget>>, CodecError> {
    let Some(neutral) = section(scan, "NeuPrtSld") else {
        return Ok(BTreeMap::new());
    };
    let has_pmi_attributes = [b"PTC_GTOL_TYPE\0".as_slice(), b"PTC_DIM_TYPE\0".as_slice()]
        .into_iter()
        .any(|marker| cadmpeg_core::bytes::contains(neutral.window(), marker));
    if !has_pmi_attributes {
        return Ok(BTreeMap::new());
    }
    let attributes = match attributes::attributes(ctx, neutral)? {
        Ok(attributes) => attributes,
        Err(unread) => {
            given_up.push(give_up_neutral(
                ctx,
                scan,
                neutral,
                ("neutral-section", neutral),
                (unread.cause, unread.why.to_owned()),
            )?);
            return Ok(BTreeMap::new());
        }
    };
    let mut tolerances = BTreeMap::<(u32, u32), Tolerance<'_>>::new();
    let mut unresolved = Vec::new();
    let mut unformed = Vec::new();
    let mut ownerless_tolerances = Vec::new();
    let unit_overrides = attributes
        .iter()
        .flatten()
        .filter(|attribute| {
            !attribute.unit.is_empty()
                && ((matches!(attribute.value, Value::Real(_))
                    && (attribute.name == b"PTC_GTOL_PRIMARY_TOL"
                        || dimensions::dimension_field(attribute.name)))
                    || attribute.name == b"PTC_GTOL_2_TOL_STRING")
        })
        .map(|attribute| {
            let name = String::from_utf8_lossy(attribute.name);
            format!("{name} at byte {}", attribute.offset)
        })
        .collect::<Vec<_>>();
    losses.extend(CreoLossCode::PmiAttributeUnitAssumed.notes_naming(
        "PMI attributes have a unit field; their values use the model length unit or stored radians \
         by assumption",
        &unit_overrides,
    ));
    let mut owners_with_unhandled_gtol_attrs = std::collections::BTreeSet::new();
    for attribute in attributes.iter().flatten().copied() {
        let (Some(owner), Some(owner_type)) = (attribute.owner, attribute.owner_type) else {
            if attribute.name == b"PTC_GTOL_TYPE" {
                ownerless_tolerances.push((attribute.offset, attribute.end));
            }
            continue;
        };
        if handled_gtol_field(attribute.name) {
            let tolerance = tolerances.entry((owner, owner_type)).or_default();
            add_attribute(tolerance, attribute);
        } else if attribute.name.starts_with(b"PTC_GTOL_") {
            owners_with_unhandled_gtol_attrs.insert((owner, owner_type));
        }
    }
    let mut owners = BTreeMap::<(u32, u32), Option<(elements::Element, &str)>>::new();
    let mut element_tables = Vec::new();
    for name in ["BasFullData", "FullMData"] {
        let Some(section) = section(scan, name) else {
            continue;
        };
        let elements = match elements::elements(ctx, section)? {
            elements::ElementsTable::Absent => continue,
            elements::ElementsTable::Read(elements) => elements,
            elements::ElementsTable::Unread(unread) => {
                losses.push(CreoLossCode::PmiRecordUnresolved.note(format!(
                    "{name} annot_elems unread ({:?}): {}",
                    unread.cause, unread.why
                )));
                continue;
            }
        };
        for element in elements.iter().flatten().copied() {
            if element.annotation_type != Some(32) || element.annotation.is_none() {
                continue;
            }
            let key = (element.owner, element.owner_type);
            match owners.entry(key) {
                std::collections::btree_map::Entry::Vacant(entry) => {
                    entry.insert(Some((element, name)));
                }
                std::collections::btree_map::Entry::Occupied(mut entry) => {
                    if entry.get().is_some_and(|(existing, _)| existing != element) {
                        entry.insert(None);
                    }
                }
            }
        }
        element_tables.push((name, elements));
    }
    let scale = scan
        .framing
        .principal_unit
        .and_then(crate::legacy::PrincipalUnitSystem::length_scale_mm);
    let unit_conflict = scan.framing.unit_heap_conflict.as_ref();
    let dimension_targets = targets::dimension_targets(scan, &element_tables, ir, losses);
    let ownerless_dimensions = dimensions::transfer(
        ctx,
        &attributes,
        &dimensions::AnnotationIndex {
            elements: &element_tables,
            dimension_targets: &dimension_targets,
        },
        &dimensions::DimensionSource {
            length_scale_mm: scale.map(cadmpeg_ir::scalar::PositiveReal::get),
            length_unit_conflict: unit_conflict.map(UnitHeapConflict::disagreement),
            release_major: crate::container::banner_release_major(&scan.framing.data),
        },
        ir,
        annotations,
        losses,
    )?;
    let targets = targets::tolerance_targets(
        ctx,
        scan,
        &owners,
        &tolerances,
        &dimension_targets,
        ir,
        losses,
    )?;
    let mut emitted = 0usize;
    let mut missing_associations = 0usize;
    let mut unresolved_modifiers = 0usize;
    let mut text_magnitudes = Vec::new();
    let mut conflicting = Vec::new();
    let mut datum_state = DatumState::default();
    let mut inferred_targets = Vec::new();
    let mut dimension_targets_used = Vec::new();
    for ((owner, owner_type), tolerance) in tolerances {
        let first_key = format!("{owner_type}:{owner}");
        match owners.get(&(owner, owner_type)) {
            Some(Some(_)) => {}
            Some(None) | None => {
                unformed.push(pmi_record(&first_key));
                continue;
            }
        }
        let mut semantics = Vec::new();
        let target = targets.get(&(owner, owner_type));
        let target_faces = target
            .map(targets::ToleranceTarget::faces)
            .unwrap_or_default();
        let inferred = match target {
            Some(targets::ToleranceTarget::Surface(_)) => Some(&mut inferred_targets),
            Some(targets::ToleranceTarget::Dimension(_)) => Some(&mut dimension_targets_used),
            None => None,
        };
        let references = datum_system(
            ctx,
            ir,
            annotations,
            &mut datum_state,
            &tolerance.datums[0],
            &first_key,
        )?;
        let second_key = format!("{owner_type}:{owner}:segment2");
        let second_references = datum_system(
            ctx,
            ir,
            annotations,
            &mut datum_state,
            &tolerance.datums[1],
            &second_key,
        )?;
        let Some(kind) = tolerance.kind.and_then(kind) else {
            unformed.push(pmi_record(&first_key));
            continue;
        };
        if tolerance.duplicate {
            conflicting.push(pmi_record(&first_key));
        }
        let has_unhandled_modifiers =
            owners_with_unhandled_gtol_attrs.contains(&(owner, owner_type));
        if let Some(value) = tolerance
            .magnitude
            .and_then(|value| {
                PmiValue::new(
                    value * scale.map_or(1.0, cadmpeg_ir::scalar::PositiveReal::get),
                    PmiQuantity::Length,
                )
            })
            .and_then(PmiMagnitude::new)
        {
            if target_faces.is_empty() || references.1.is_some() {
                missing_associations += 1;
            }
            if has_unhandled_modifiers {
                unresolved_modifiers += 1;
            }
            let id = push_tolerance(
                ctx,
                ir,
                annotations,
                (&first_key, tolerance.offset),
                (kind.clone(), value, tolerance.all_around == Some(true)),
                references,
                target_faces.clone(),
            )?;
            semantics.push(id);
            emitted += 1;
        } else {
            unformed.push(pmi_record(&first_key));
        }
        if tolerance.secondary.is_some_and(|text| !text.is_empty())
            || tolerance.datums[1]
                .iter()
                .flatten()
                .any(|label| !label.text.is_empty())
        {
            if let Some(secondary) = tolerance
                .secondary
                .and_then(text_magnitude)
                .and_then(|value| {
                    PmiValue::new(
                        value * scale.map_or(1.0, cadmpeg_ir::scalar::PositiveReal::get),
                        PmiQuantity::Length,
                    )
                })
                .and_then(PmiMagnitude::new)
            {
                if target_faces.is_empty() || second_references.1.is_some() {
                    missing_associations += 1;
                }
                if has_unhandled_modifiers || tolerance.secondary.is_some_and(states_diameter_zone)
                {
                    unresolved_modifiers += 1;
                }
                let id = push_tolerance(
                    ctx,
                    ir,
                    annotations,
                    (&second_key, tolerance.offset),
                    (kind, secondary, tolerance.all_around == Some(true)),
                    second_references,
                    target_faces.clone(),
                )?;
                semantics.push(id);
                emitted += 1;
                text_magnitudes.push(pmi_record(&second_key));
            } else {
                unformed.push(pmi_record(&second_key));
            }
        }
        if let Some(inferred) = inferred {
            inferred.extend(semantics.iter().map(ToString::to_string));
        }
        if tolerance.invalid_decoration && !semantics.is_empty() {
            unresolved.push(pmi_record(&first_key));
        }
        if let Some((text, offset)) = tolerance.text_below.filter(|(text, _)| !text.is_empty()) {
            match std::str::from_utf8(text) {
                Ok(text) if !semantics.is_empty() => {
                    let id = PmiId::try_from(format!("creo:annotation:pmi#{first_key}:text-below"))
                        .map_err(|_| CodecError::malformed("invalid Creo frame-text identity"))?;
                    ctx.charge_entities(1, "Creo geometric tolerance text")?;
                    super::native::annotate(
                        annotations,
                        &id,
                        "NeuPrtSld",
                        cadmpeg_core::decode::u64_from_index(offset),
                        "geometric tolerance frame text",
                        Exactness::Derived,
                    )?;
                    ir.model.pmi.push(PmiAnnotation {
                        unstated: None,
                        id,
                        name: None,
                        visible: None,
                        targets: target_faces.into_iter().map(Into::into).collect(),
                        definition: PmiDefinition::Presentation(
                            cadmpeg_ir::pmi::Presentation::new(
                                Some(text.to_owned()),
                                None,
                                semantics,
                            ),
                        ),
                        native_ref: None,
                        native_options: NativeOptions::new(),
                        source_settings: NativeOptions::new(),
                    });
                }
                _ => unformed.push(pmi_record(format_args!("{first_key}:text-below"))),
            }
        }
    }
    ir.model.pmi.sort_unstable_by(|a, b| a.id.cmp(&b.id));
    losses.extend(CreoLossCode::PmiRecordUnresolved.notes_naming(
        "Transferred geometric tolerances have an all-around or text-below attribute of another \
         value type",
        &unresolved,
    ));
    let code = CreoLossCode::PmiRecordUnresolved.kind();
    for record in &unformed {
        losses.push(
            GivenUpRecord::new(
                cadmpeg_ir::ids::Identity::new(record)?,
                Cause::Undecoded,
                format_args!("{code}: the geometric-tolerance attributes form no PMI record"),
            )
            .loss(),
        );
    }
    for (rows, what) in [
        (&ownerless_tolerances, "geometric-tolerance type"),
        (&ownerless_dimensions, "dimensional"),
    ] {
        for &(start, end) in rows {
            let row = neutral.child(start, end).ok_or_else(|| {
                CodecError::malformed("a Creo attribute row is outside its section")
            })?;
            given_up.push(give_up_neutral(
                ctx,
                scan,
                neutral,
                ("pmi-attribute-row", row),
                (
                    Cause::Undecoded,
                    format!("{code}: the {what} attribute row names no owner"),
                ),
            )?);
        }
    }
    losses.extend(CreoLossCode::PmiFirstAttributeAssumed.notes_naming(
        "Geometric tolerances use the first value of conflicting attributes",
        &conflicting,
    ));
    if missing_associations != 0 {
        losses.push(CreoLossCode::PmiAssociationsUnresolved.note(
            "Geometric-tolerance datum-feature and geometric-target associations remain incomplete."
        ));
    }
    if unresolved_modifiers != 0 {
        losses.push(CreoLossCode::PmiModifiersUnresolved.note(format!(
            "{unresolved_modifiers} geometric tolerance(s) retain unresolved modifiers and zone constraints."
        )));
    }
    if emitted != 0 {
        if let Some(conflict) = unit_conflict {
            losses.push(CreoLossCode::PmiLengthUnitAssumed.note(format!(
                "Geometric-tolerance values use the stored scale while {}",
                conflict.disagreement()
            )));
        } else if scale.is_none() {
            losses.push(
                CreoLossCode::PmiLengthUnitAssumed
                    .note("Geometric-tolerance values use the default millimetre unit."),
            );
        }
    }
    for (code, text, names) in [
        (
            CreoLossCode::PmiToleranceTargetInferred,
            "Geometric tolerances use the unique face of the referenced surface as the target",
            inferred_targets,
        ),
        (
            CreoLossCode::PmiToleranceTargetInferred,
            "Geometric tolerances attached to a dimension use the targets of that dimension",
            dimension_targets_used,
        ),
        (
            CreoLossCode::PmiTextMagnitudeInferred,
            "Composite tolerance segments use the leading numeric value of the formatted \
             magnitude; trailing text and segment grouping are unresolved",
            text_magnitudes,
        ),
    ] {
        losses.extend(code.notes_naming(text, &names));
    }
    if !datum_state.ids.is_empty() {
        losses.push(
            CreoLossCode::PmiDatumIdentityInferred
                .note("Datum references with the same label use an inferred shared identity."),
        );
    }
    losses.extend(CreoLossCode::PmiDatumLabelUnresolved.notes_naming(
        "Datum-reference labels of these geometric tolerances could not be decoded",
        &datum_state.unresolved,
    ));
    Ok(targets::dimension_targets_by_slot(&dimension_targets))
}

fn pmi_record(key: impl std::fmt::Display) -> String {
    format!("creo:annotation:pmi#{key}")
}

fn give_up_neutral(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan<'_>,
    neutral: View<'_>,
    (kind, part): (&'static str, View<'_>),
    (cause, why): (Cause, String),
) -> Result<GivenUpPart, CodecError> {
    let namespace = if scan
        .framing
        .expansion_losses
        .iter()
        .any(|loss| loss.section_offset == neutral.start())
    {
        cadmpeg_ir::identity_namespace!("creo", "compressed", "section")
    } else {
        cadmpeg_ir::identity_namespace!("creo", "NeuPrtSld", "section")
    };
    let section = crate::identity::compose_checked::<cadmpeg_ir::ids::UnknownId>(
        &namespace,
        neutral.start(),
    )?;
    ctx.give_up_part(
        Part::new("creo", kind, part, [ArenaClass::Model])
            .contained_in(cadmpeg_ir::ids::Identity::from(section))
            .digest_only(),
        cause,
        cause.error(why),
    )
}

fn section<'a>(scan: &'a ContainerScan<'_>, name: &str) -> Option<View<'a>> {
    let mut sections = scan
        .framing
        .sections
        .iter()
        .filter(|section| section.name() == name);
    let (Some(section), None) = (sections.next(), sections.next()) else {
        return None;
    };
    View::over_retained(&scan.framing.data).child(section.offset(), section.end())
}

fn add_attribute<'a>(tolerance: &mut Tolerance<'a>, attribute: Attribute<'a>) {
    match (attribute.name, attribute.value) {
        (b"PTC_GTOL_ALLAROUND_SYMBOL", Value::Logical(Some(value))) => {
            if let Some(previous) = tolerance.all_around {
                tolerance.duplicate |= previous != value;
            } else {
                tolerance.all_around = Some(value);
            }
        }
        (b"PTC_GTOL_TEXT_BELOW", Value::Text(value)) => {
            if let Some((previous, _)) = tolerance.text_below {
                tolerance.duplicate |= previous != value;
            } else {
                tolerance.text_below = Some((value, attribute.offset));
            }
        }
        (b"PTC_GTOL_ALLAROUND_SYMBOL" | b"PTC_GTOL_TEXT_BELOW", _) => {
            tolerance.invalid_decoration = true;
        }
        (b"PTC_GTOL_TYPE", Value::Text(value)) => {
            if let Some(previous) = tolerance.kind {
                tolerance.duplicate |= previous != value;
            } else {
                tolerance.kind = Some(value);
                tolerance.offset = attribute.offset;
            }
        }
        (b"PTC_GTOL_PRIMARY_TOL", Value::Real(Some(value))) => {
            if let Some(previous) = tolerance.magnitude {
                tolerance.duplicate |= previous.to_bits() != value.to_bits();
            } else {
                tolerance.magnitude = Some(value);
            }
        }
        (b"PTC_GTOL_2_TOL_STRING", Value::Text(value)) => {
            if let Some(previous) = tolerance.secondary {
                tolerance.duplicate |= previous != value;
            } else {
                tolerance.secondary = Some(value);
            }
        }
        (name, Value::Text(value)) => {
            if let Some((segment, compartment)) = datum_field(name) {
                let label = DatumLabel {
                    text: value,
                    offset: attribute.offset,
                };
                let field = &mut tolerance.datums[segment][compartment];
                if let Some(previous) = field {
                    tolerance.duplicate |= previous.text != value;
                } else {
                    *field = Some(label);
                }
            }
        }
        _ => {}
    }
}

fn handled_gtol_field(name: &[u8]) -> bool {
    matches!(
        name,
        b"PTC_GTOL_TYPE"
            | b"PTC_GTOL_PRIMARY_TOL"
            | b"PTC_GTOL_2_TOL_STRING"
            | b"PTC_GTOL_ALLAROUND_SYMBOL"
            | b"PTC_GTOL_TEXT_BELOW"
    ) || datum_field(name).is_some()
}

fn datum_field(name: &[u8]) -> Option<(usize, usize)> {
    match name {
        b"PTC_GTOL_1_DTM_PRIM_STRING" => Some((0, 0)),
        b"PTC_GTOL_1_DTM_SEC_STRING" => Some((0, 1)),
        b"PTC_GTOL_1_DTM_TERT_STRING" => Some((0, 2)),
        b"PTC_GTOL_2_DTM_PRIM_STRING" => Some((1, 0)),
        b"PTC_GTOL_2_DTM_SEC_STRING" => Some((1, 1)),
        b"PTC_GTOL_2_DTM_TERT_STRING" => Some((1, 2)),
        _ => None,
    }
}

type SegmentDatums = (Option<PmiId>, Option<Unstated>);

fn datum_system(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder,
    state: &mut DatumState,
    labels: &[Option<DatumLabel<'_>>; 3],
    key: &str,
) -> Result<SegmentDatums, CodecError> {
    let mut references = Vec::new();
    let mut offset = None;
    let mut unstated = None;
    for (index, field) in labels.iter().enumerate() {
        let Some(field) = field else { continue };
        if field.text.is_empty() {
            continue;
        }
        let parts = std::str::from_utf8(field.text)
            .ok()
            .map(|text| text.split('-'))
            .filter(|parts| parts.clone().all(|part| datum_part(part).is_some()));
        let precedence = u32::try_from(index + 1).ok().and_then(NonZeroU32::new);
        let (Some(parts), Some(precedence)) = (parts, precedence) else {
            state
                .unresolved
                .push(format!("{} (datum {})", pmi_record(key), index + 1));
            unstated = Some(Unstated::Members);
            continue;
        };
        offset.get_or_insert(field.offset);
        for part in parts {
            let Some((label, modifier)) = datum_part(part) else {
                continue;
            };
            let datum = if let Some(id) = state.ids.get(label) {
                id.clone()
            } else {
                let id = PmiId::try_from(format!("creo:annotation:pmi#datum:{label}"))
                    .map_err(|_| CodecError::malformed("invalid Creo datum identity"))?;
                ctx.charge_entities(1, "Creo datum identification")?;
                super::native::annotate(
                    annotations,
                    &id,
                    "NeuPrtSld",
                    cadmpeg_core::decode::u64_from_index(field.offset),
                    "datum label",
                    Exactness::Inferred,
                )?;
                ir.model.pmi.push(PmiAnnotation {
                    unstated: None,
                    id: id.clone(),
                    name: None,
                    visible: None,
                    targets: Vec::new(),
                    definition: PmiDefinition::Datum {
                        identification: cadmpeg_core::text::NonBlankString::new(label.to_owned()),
                    },
                    native_ref: None,
                    native_options: NativeOptions::new(),
                    source_settings: NativeOptions::new(),
                });
                state.ids.insert(label.to_owned(), id.clone());
                id
            };
            references.push(DatumReference {
                modifiers: modifier.into_iter().collect(),
                ..DatumReference::new(datum, precedence)
            });
        }
    }
    let (Some(offset), None) = (offset, unstated) else {
        return Ok((None, unstated));
    };
    let id = PmiId::try_from(format!("creo:annotation:pmi#system:{key}"))
        .map_err(|_| CodecError::malformed("invalid Creo datum-system identity"))?;
    ctx.charge_entities(1, "Creo datum system")?;
    super::native::annotate(
        annotations,
        &id,
        "NeuPrtSld",
        cadmpeg_core::decode::u64_from_index(offset),
        "datum-reference labels",
        Exactness::Inferred,
    )?;
    ir.model.pmi.push(PmiAnnotation {
        unstated: None,
        id: id.clone(),
        name: None,
        visible: None,
        targets: Vec::new(),
        definition: PmiDefinition::DatumSystem { references },
        native_ref: None,
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    });
    Ok((Some(id), None))
}

fn datum_part(text: &str) -> Option<(&str, Option<DatumModifier>)> {
    let (label, modifier) = if let Some(label) = text.strip_suffix('Ⓜ') {
        (label, Some(DatumModifier::MaximumMaterialRequirement))
    } else if let Some(label) = text.strip_suffix('Ⓛ') {
        (label, Some(DatumModifier::LeastMaterialRequirement))
    } else {
        (text, None)
    };
    (!label.is_empty()
        && label
            .bytes()
            .all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit()))
    .then_some((label, modifier))
}

fn diameter_zone(text: &[u8]) -> (bool, &[u8]) {
    let text = text.strip_prefix(b"\xe8").unwrap_or(text);
    text.strip_prefix("⌀".as_bytes())
        .map_or((false, text), |rest| (true, rest))
}

fn states_diameter_zone(text: &[u8]) -> bool {
    diameter_zone(text).0
}

fn text_magnitude(text: &[u8]) -> Option<f64> {
    let (_, text) = diameter_zone(text);
    let count = text
        .iter()
        .take_while(|byte| byte.is_ascii_digit() || **byte == b'.')
        .count();
    let value = std::str::from_utf8(text.get(..count)?)
        .ok()?
        .parse::<f64>()
        .ok()?;
    value.is_finite().then_some(value)
}

fn push_tolerance(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder,
    source: (&str, usize),
    definition: (GeometricToleranceKind, PmiMagnitude, bool),
    (datum_system, unstated): SegmentDatums,
    targets: Vec<PmiTarget>,
) -> Result<PmiId, CodecError> {
    let (key, offset) = source;
    let id = PmiId::try_from(format!("creo:annotation:pmi#{key}"))
        .map_err(|_| CodecError::malformed("invalid Creo PMI identity"))?;
    ctx.charge_entities(1, "Creo geometric tolerance")?;
    super::native::annotate(
        annotations,
        &id,
        "NeuPrtSld",
        cadmpeg_core::decode::u64_from_index(offset),
        "geometric tolerance attributes",
        Exactness::Derived,
    )?;
    ir.model.pmi.push(PmiAnnotation {
        unstated,
        id: id.clone(),
        name: None,
        visible: None,
        targets: targets.into_iter().map(Into::into).collect(),
        definition: PmiDefinition::GeometricTolerance {
            tolerance: definition.0,
            magnitude: Some(definition.1),
            defined_unit: None,
            defined_area_unit: None,
            defined_area_second_unit: None,
            datum_system,
            modifiers: if definition.2 {
                vec![ToleranceModifier::AllAround]
            } else {
                Vec::new()
            },
            displacement: None,
            maximum_upper: None,
            composite_of: None,
            zones: Vec::new(),
        },
        native_ref: None,
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    });
    Ok(id)
}

fn kind(value: &[u8]) -> Option<GeometricToleranceKind> {
    Some(match value {
        b"POSITION" => GeometricToleranceKind::Position,
        b"FLATNESS" => GeometricToleranceKind::Flatness,
        b"SURFACE" => GeometricToleranceKind::SurfaceProfile,
        b"LINE" => GeometricToleranceKind::LineProfile,
        b"PERPENDICULAR" => GeometricToleranceKind::Perpendicularity,
        b"ANGULAR" => GeometricToleranceKind::Angularity,
        b"PARALLEL" => GeometricToleranceKind::Parallelism,
        b"STRAIGHTNESS" => GeometricToleranceKind::Straightness,
        b"CIRCULAR" => GeometricToleranceKind::Roundness,
        b"CYLINDRICITY" => GeometricToleranceKind::Cylindricity,
        b"CONCENTRICITY" => GeometricToleranceKind::Concentricity,
        b"SYMMETRY" => GeometricToleranceKind::Symmetry,
        b"CIRCULAR RUNOUT" => GeometricToleranceKind::CircularRunout,
        b"TOTAL RUNOUT" => GeometricToleranceKind::TotalRunout,
        _ => GeometricToleranceKind::Native(NativeName::text(
            cadmpeg_ir::codec_id!("creo"),
            NonBlankString::new(std::str::from_utf8(value).ok()?)?,
        )),
    })
}

#[cfg(test)]
mod tests;
