// SPDX-License-Identifier: Apache-2.0
//! Semantic dimension records stored in `PMISemanticDataDB`.

use std::collections::{BTreeMap, HashMap, HashSet};

use cadmpeg_core::convert::{f64_from_i64, truncate_f64_to_i64};
use cadmpeg_core::decode::{u64_from_index, DecodeContext, View, WorkBudget};
use cadmpeg_core::CodecError;
use cadmpeg_ir::annotations::Annotations;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::Exactness;
use rmp::Marker;

use crate::container::ContainerScan;
use crate::design_read::nodes::{Node, Role};
use crate::loss::SldprtLossCode;
use crate::records::PmiDimension;

mod patch_slots;
use patch_slots::{BooleanPatchSlot, FloatPatchSlot, IntegerPatchSlot};

fn exact_count(value: f64) -> Option<i64> {
    // resource-cap: MAX_EXCLUSIVE_COUNT = N
    const MAX_EXCLUSIVE_COUNT: f64 = 9_223_372_036_854_775_808.0;
    if !(0.0..MAX_EXCLUSIVE_COUNT).contains(&value) {
        return None;
    }
    let count = truncate_f64_to_i64(value)?;
    (value.fract() == 0.0).then_some(count)
}

fn dimension_subtype(
    record: &PmiDimension,
    empty_subtype_is_count: bool,
) -> crate::design_read::parameters::PmiDimensionSubtype {
    use crate::design_read::parameters::PmiDimensionSubtype;

    match record.subtype.as_str() {
        "Linear" => PmiDimensionSubtype::Linear,
        "Angle" => PmiDimensionSubtype::Angle,
        "Diameter" => PmiDimensionSubtype::Diameter,
        "Radial" => PmiDimensionSubtype::Radial,
        "Ordinate" => PmiDimensionSubtype::Ordinate,
        "" if empty_subtype_is_count && exact_count(record.value.get()).is_some() => {
            PmiDimensionSubtype::Count
        }
        other => PmiDimensionSubtype::Native(other.to_owned()),
    }
}

fn parameter_is_count(
    node: &Node,
    name: &str,
    value: Option<&crate::design_read::parameters::ParameterValue>,
) -> bool {
    use crate::design_read::parameters::ParameterValue;

    matches!(value, Some(ParameterValue::Integer(_)))
        || (matches!(name, "D1" | "D2") && node.role == Role::LinearPattern)
}

/// Relative tolerance within which a typed length equals the number its
/// bare Keywords display shows.
const BARE_DISPLAY_MATCH_TOLERANCE: f64 = 1.0e-12;

/// Whether `parameter` holds the length its bare display reads in
/// millimetres: a number Keywords shows with no unit, typed as a length
/// before the record that states the length was read.
fn typed_from_bare_display(parameter: &crate::design_read::parameters::Parameter) -> bool {
    let Some(crate::design_read::parameters::ParameterValue::Length(length)) = parameter.value
    else {
        return false;
    };
    crate::history::literals::DisplayNumber::of(&parameter.expression).is_some_and(|shown| {
        (length.get() - shown.number).abs()
            <= BARE_DISPLAY_MATCH_TOLERANCE * shown.number.abs().max(1.0)
    })
}

#[cfg(test)]
mod tests;

/// Return whether two retained records encode the same semantic dimension.
///
/// Record identity and byte locations are intentionally excluded. `SolidWorks`
/// can retain multiple GUID records for one owner-qualified dimension. Every
/// editable semantic field must agree before those records are aliases.
fn equivalent_dimensions(left: &PmiDimension, right: &PmiDimension) -> bool {
    left.cad_text == right.cad_text
        && left.item_count == right.item_count
        && left.subtype == right.subtype
        && left.value.get().to_bits() == right.value.get().to_bits()
        && left.precision == right.precision
        && left.display_text() == right.display_text()
        && left.basic == right.basic
        && left.inspection == right.inspection
        && left.reference_only == right.reference_only
}

/// Return one deterministic representative for each owner-qualified dimension
/// whose retained records all agree semantically.
fn agreed_dimension_records(records: &[PmiDimension]) -> Vec<&PmiDimension> {
    let mut groups = BTreeMap::<&str, Vec<&PmiDimension>>::new();
    for record in records {
        groups
            .entry(record.cad_text.as_str())
            .or_default()
            .push(record);
    }
    let mut representatives = Vec::new();
    for mut group in groups.into_values() {
        group.sort_unstable_by(|left, right| left.id.cmp(&right.id));
        let Some(&canonical) = group.first() else {
            continue;
        };
        if canonical.item_count.get() == 1
            && group.iter().all(|record| {
                record.item_count.get() == 1 && equivalent_dimensions(canonical, record)
            })
        {
            representatives.push(canonical);
        }
    }
    representatives.sort_unstable_by(|left, right| left.id.cmp(&right.id));
    representatives
}

/// Count native semantic dimensions not represented by a bound record or one
/// of its semantically identical retained aliases.
pub(crate) fn unbound_dimension_count(
    records: &[PmiDimension],
    bound_ids: &HashSet<&str>,
) -> usize {
    let bound = records
        .iter()
        .filter(|record| bound_ids.contains(record.id.as_str()))
        .collect::<Vec<_>>();
    records
        .iter()
        .filter(|record| !bound_ids.contains(record.id.as_str()))
        .filter(|record| {
            !bound
                .iter()
                .any(|candidate| equivalent_dimensions(record, candidate))
        })
        .count()
}

/// Add uniquely owner-qualified PMI dimensions to a projection copy of history.
pub(crate) fn enrich_history_parameters(
    histories: &mut [crate::records::FeatureHistory],
    records: &[PmiDimension],
) {
    enrich_history_parameters_with_nodes(histories, records, &[]);
}

/// Add uniquely owner-qualified PMI dimensions, with the owners' `nodes`.
pub(crate) fn enrich_history_parameters_with_nodes(
    histories: &mut [crate::records::FeatureHistory],
    records: &[PmiDimension],
    nodes: &[Node],
) {
    let mut owners = BTreeMap::<String, Vec<(usize, usize)>>::new();
    for (history_index, history) in histories.iter().enumerate() {
        for (feature_index, feature) in history.features.iter().enumerate() {
            owners
                .entry(feature.name.clone())
                .or_default()
                .push((history_index, feature_index));
        }
    }
    for record in agreed_dimension_records(records) {
        let Some((name, owner_name)) = record.cad_text.split_once('@') else {
            continue;
        };
        let Some([(history_index, feature_index)]) = owners.get(owner_name).map(Vec::as_slice)
        else {
            continue;
        };
        let millimetres = record.value.get() * 1000.0;
        let feature = &histories[*history_index].features[*feature_index];
        let empty_subtype_is_count = feature.parameters.get(name).is_some_and(|expression| {
            matches!(
                crate::history::parameters::parse_native_parameter_literal(
                    feature, name, expression
                ),
                Some(crate::design_read::parameters::ParameterValue::Integer(_))
            )
        }) || nodes
            .iter()
            .any(|node| node.native_ref == feature.id && parameter_is_count(node, name, None));
        let expression = match dimension_subtype(record, empty_subtype_is_count) {
            crate::design_read::parameters::PmiDimensionSubtype::Linear
            | crate::design_read::parameters::PmiDimensionSubtype::Ordinate => {
                format!("{millimetres}mm")
            }
            crate::design_read::parameters::PmiDimensionSubtype::Angle => {
                record.value.get().to_string()
            }
            crate::design_read::parameters::PmiDimensionSubtype::Diameter => {
                format!("<MOD-DIAM>{millimetres}mm")
            }
            crate::design_read::parameters::PmiDimensionSubtype::Radial => {
                format!("R{millimetres}mm")
            }
            crate::design_read::parameters::PmiDimensionSubtype::Count => {
                match exact_count(record.value.get()) {
                    Some(count) => count.to_string(),
                    None => continue,
                }
            }
            crate::design_read::parameters::PmiDimensionSubtype::Native(_) => continue,
        };
        let parameters = &mut histories[*history_index].features[*feature_index].parameters;
        if parameters.contains_key(name) {
            continue;
        }
        let Some(name) = cadmpeg_core::text::NonBlankString::new(name.to_owned()) else {
            continue;
        };
        parameters.insert(name, expression);
    }
}

/// Writes the PMI dimension records of block `block_id` from the parameters
/// that bind them; a record of a parameter that is not `edited` keeps its
/// stored bytes. Returns one loss per edited record that keeps its stored
/// value or display text because the record cannot state the edit.
pub(crate) fn patch_payload(
    ir: &cadmpeg_ir::CadIr,
    parameters: &[crate::design_read::parameters::Parameter],
    block_id: &str,
    payload: &mut [u8],
    edited: &dyn Fn(&cadmpeg_ir::design::ids::ParameterId) -> bool,
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    token: NativeToken,
) -> Result<Vec<cadmpeg_ir::report::loss::LossNote>, cadmpeg_core::CodecError> {
    use crate::design_read::parameters::{ParameterValue, PmiDimensionSubtype};

    let mut kept = Vec::new();
    let mut keep =
        |parameter: &crate::design_read::parameters::Parameter, record: &str, reason: &str| {
            kept.push(cadmpeg_ir::codec::write::edit_dropped_note(
                cadmpeg_ir::schema::EntityKind::DesignParameter,
                format!(
                    "PMI dimension record {record} of parameter {} keeps its stored {reason}.",
                    parameter.id.as_str()
                ),
            ));
        };
    let Some(namespace) = ir.native.own(token) else {
        return Ok(kept);
    };
    let native = crate::native::SldprtNative::load_in(ctx, namespace, ir.tolerances.linear)
        .map_err(cadmpeg_core::CodecError::from)?;
    let records_by_id = native
        .pmi_dimensions
        .iter()
        .map(|record| (record.id.as_str(), record))
        .collect::<HashMap<_, _>>();
    for record in native
        .pmi_dimensions
        .iter()
        .filter(|record| record.parent == block_id)
    {
        if record.item_count.get() != 1 {
            continue;
        }
        let mut bound = parameters.iter().filter_map(|parameter| {
            let semantic = parameter.pmi.as_ref()?;
            (semantic.native_ref == record.id
                || records_by_id
                    .get(semantic.native_ref.as_str())
                    .is_some_and(|bound| equivalent_dimensions(record, bound)))
            .then_some((parameter, semantic))
        });
        let Some((parameter, semantic)) = bound.next() else {
            continue;
        };
        if bound.next().is_some() {
            return Err(cadmpeg_core::CodecError::malformed(format_args!(
                "multiple parameters reference PMI record {}",
                record.id
            )));
        }
        if !edited(&parameter.id) {
            continue;
        }
        let empty_subtype_is_count = semantic.subtype == PmiDimensionSubtype::Count;
        let subtype = dimension_subtype(record, empty_subtype_is_count);
        if semantic.subtype != subtype {
            keep(
                parameter,
                &record.id,
                "value and dimension subtype; the record cannot change its subtype",
            );
            continue;
        }
        let native_value = match (&subtype, &parameter.value) {
            (PmiDimensionSubtype::Angle, Some(ParameterValue::Angle(angle))) => angle.get(),
            (
                PmiDimensionSubtype::Linear
                | PmiDimensionSubtype::Diameter
                | PmiDimensionSubtype::Radial
                | PmiDimensionSubtype::Ordinate,
                Some(ParameterValue::Length(length)),
            ) => length.get() / 1000.0,
            (PmiDimensionSubtype::Count, Some(ParameterValue::Integer(count))) => {
                let Some(count) = f64_from_i64(*count) else {
                    keep(
                        parameter,
                        &record.id,
                        "value; the edited count is beyond exact float range",
                    );
                    continue;
                };
                count
            }
            _ => {
                keep(
                    parameter,
                    &record.id,
                    "value; the edited value is not of the record's dimension subtype",
                );
                continue;
            }
        };
        FloatPatchSlot::read(payload, record.offset, ctx)?.write(native_value);
        IntegerPatchSlot::read(payload, record.offset, "valPrecision", ctx)?
            .write(semantic.precision)
            .map_err(cadmpeg_core::CodecError::malformed)?;
        for (field, value) in [
            ("isBasic", semantic.basic),
            ("isInspection", semantic.inspection),
            ("isReferenceOnly", semantic.reference_only),
        ] {
            BooleanPatchSlot::read(payload, record.offset, field, ctx)?.write(value);
        }
        if semantic.display_text.as_deref() != record.display_text() {
            let (Some((previous, offset)), Some(text)) = (
                record.display_text.as_ref(),
                semantic.display_text.as_deref(),
            ) else {
                keep(
                    parameter,
                    &record.id,
                    "display text; the record cannot add or remove its optional display text",
                );
                continue;
            };
            if text.len() != previous.len() {
                keep(
                    parameter,
                    &record.id,
                    "display text; the record cannot change the display-text width",
                );
                continue;
            }
            patch_bytes(payload, *offset, text.as_bytes(), &record.id)?;
        }
    }
    Ok(kept)
}

fn patch_bytes(
    payload: &mut [u8],
    offset: u64,
    bytes: &[u8],
    record: &str,
) -> Result<(), cadmpeg_core::CodecError> {
    let start = usize::try_from(offset).map_err(|_| {
        cadmpeg_core::CodecError::malformed(format_args!(
            "SLDPRT PMI record {record} exceeds address space"
        ))
    })?;
    let end = start.checked_add(bytes.len()).ok_or_else(|| {
        cadmpeg_core::CodecError::malformed(format_args!(
            "SLDPRT PMI record {record} offset overflows"
        ))
    })?;
    payload
        .get_mut(start..end)
        .ok_or_else(|| {
            cadmpeg_core::CodecError::malformed(format_args!(
                "SLDPRT PMI record {record} lies outside its block"
            ))
        })?
        .copy_from_slice(bytes);
    Ok(())
}

/// A parameter whose bare Keywords number `apply_to_parameters` typed as a
/// length: the number and the millimetres in the unit it is displayed in.
#[derive(Debug, Clone)]
pub(crate) struct RefinedLength {
    pub(crate) parameter: cadmpeg_ir::design::ids::ParameterId,
    pub(crate) displayed: crate::design_v11::DisplayedLength,
}

/// Bind the agreed PMI records to parameters. Returns the parameters whose
/// bare Keywords number became a length, for the configurations that hold
/// that parameter's other values. `length_unit` and `length_places` are the
/// document's.
pub(crate) fn apply_to_parameters(
    parameters: &mut Vec<crate::design_read::parameters::Parameter>,
    nodes: &[Node],
    records: &[PmiDimension],
    length_unit: Option<cadmpeg_ir::design::units::UnitSymbol>,
    length_places: Option<u32>,
) -> Result<Vec<RefinedLength>, cadmpeg_core::CodecError> {
    use crate::design_read::parameters::{
        DimensionDisplay, Parameter, ParameterValue, Pmi, PmiDimensionSubtype,
    };
    use cadmpeg_ir::design::ids::ParameterId;
    use cadmpeg_ir::scalar::Length;

    let mut refined = Vec::new();
    let mut feature_names = BTreeMap::<&str, Vec<&Node>>::new();
    for node in nodes {
        if let Some(name) = node.name.as_deref() {
            feature_names.entry(name).or_default().push(node);
        }
    }
    for record in agreed_dimension_records(records) {
        let Some((name, owner_name)) = record.cad_text.split_once('@') else {
            continue;
        };
        let Some([owner]) = feature_names.get(owner_name).map(Vec::as_slice) else {
            continue;
        };
        let existing_parameter = parameters.iter().position(|parameter| {
            parameter.owner.as_ref() == Some(&owner.id) && parameter.name == name
        });
        let empty_subtype_is_count = parameter_is_count(
            owner,
            name,
            existing_parameter.and_then(|index| parameters[index].value.as_ref()),
        );
        let subtype = dimension_subtype(record, empty_subtype_is_count);
        let millimetres = record.value.get() * 1000.0;
        let (expression, display, value) = match subtype {
            PmiDimensionSubtype::Linear => (
                format!("{millimetres}mm"),
                None,
                Some(ParameterValue::Length(
                    Length::new(millimetres).ok_or_else(|| {
                        cadmpeg_core::CodecError::Malformed(
                            "SolidWorks projected length must be finite".into(),
                        )
                    })?,
                )),
            ),
            PmiDimensionSubtype::Angle => (
                record.value.get().to_string(),
                None,
                Some(ParameterValue::Angle(
                    cadmpeg_ir::scalar::Angle::from_assigned_real(record.value),
                )),
            ),
            PmiDimensionSubtype::Diameter => (
                format!("<MOD-DIAM>{millimetres}mm"),
                Some(DimensionDisplay::Diameter),
                Some(ParameterValue::Length(
                    Length::new(millimetres).ok_or_else(|| {
                        cadmpeg_core::CodecError::Malformed(
                            "SolidWorks projected length must be finite".into(),
                        )
                    })?,
                )),
            ),
            PmiDimensionSubtype::Radial => (
                format!("R{millimetres}mm"),
                Some(DimensionDisplay::Radius),
                Some(ParameterValue::Length(
                    Length::new(millimetres).ok_or_else(|| {
                        cadmpeg_core::CodecError::Malformed(
                            "SolidWorks projected length must be finite".into(),
                        )
                    })?,
                )),
            ),
            PmiDimensionSubtype::Ordinate => (
                format!("{millimetres}mm"),
                None,
                Some(ParameterValue::Length(
                    Length::new(millimetres).ok_or_else(|| {
                        cadmpeg_core::CodecError::Malformed(
                            "SolidWorks projected length must be finite".into(),
                        )
                    })?,
                )),
            ),
            PmiDimensionSubtype::Count => {
                let Some(count) = exact_count(record.value.get()) else {
                    continue;
                };
                (
                    count.to_string(),
                    None,
                    Some(ParameterValue::Integer(count)),
                )
            }
            PmiDimensionSubtype::Native(_) => (record.value.get().to_string(), None, None),
        };
        let semantic = Pmi {
            subtype,
            precision: record.precision,
            display_text: record.display_text().map(str::to_owned),
            basic: record.basic,
            inspection: record.inspection,
            reference_only: record.reference_only,
            native_ref: record.id.clone(),
        };
        if let Some(parameter) = existing_parameter.map(|index| &mut parameters[index]) {
            // Keywords is the authoritative design value when it already
            // supplied this parameter. PMI still contributes its semantic
            // annotation and source identity. A bare number Keywords shows
            // for a length is the record's value in the document's unit, so
            // the record supplies the length.
            let round = matches!(
                semantic.subtype,
                PmiDimensionSubtype::Diameter | PmiDimensionSubtype::Radial
            );
            let text = if round {
                crate::history::literals::DimensionText::of(&parameter.expression).number
            } else {
                parameter.expression.as_str()
            };
            if (round
                || matches!(
                    semantic.subtype,
                    PmiDimensionSubtype::Linear | PmiDimensionSubtype::Ordinate
                ))
                && (matches!(
                    parameter.value,
                    None | Some(ParameterValue::Real(_) | ParameterValue::Integer(_))
                ) || typed_from_bare_display(parameter))
            {
                if let Some((displayed, length)) = crate::design_v11::displayed_length(
                    text,
                    record.value.get(),
                    length_unit,
                    length_places,
                )
                .zip(Length::new(millimetres))
                {
                    parameter.expression = if round {
                        expression
                    } else {
                        crate::history::literals::format_length_mm(length)
                    };
                    parameter.value = Some(ParameterValue::Length(length));
                    refined.push(RefinedLength {
                        parameter: parameter.id.clone(),
                        displayed,
                    });
                }
            }
            parameter.pmi = Some(semantic);
            continue;
        }
        let ordinal = match parameters
            .iter()
            .filter(|parameter| parameter.owner.as_ref() == Some(&owner.id))
            .map(|parameter| parameter.ordinal)
            .max()
        {
            Some(ordinal) => ordinal.checked_add(1).ok_or_else(|| {
                cadmpeg_core::CodecError::Malformed("SLDPRT PMI parameter ordinal overflows".into())
            })?,
            None => 0,
        };
        parameters.push(Parameter {
            id: ParameterId::compose(
                &cadmpeg_ir::identity_namespace!("sldprt", "model", "parameter"),
                cadmpeg_ir::identity_key!("pmi:").then(
                    cadmpeg_ir::ids::IdentityKey::try_new(record.guid.clone()).map_err(
                        |error| {
                            cadmpeg_core::CodecError::malformed(format_args!(
                                "SLDPRT PMI record guid is not identity key text: {error}"
                            ))
                        },
                    )?,
                ),
            ),
            owner: Some(
                cadmpeg_ir::design::ids::FeatureId::mint(owner.id.as_str().to_owned())
                    .map_err(cadmpeg_core::CodecError::malformed)?,
            ),
            ordinal,
            name: name.to_owned(),
            expression,
            display,
            value,
            dependencies: Vec::new(),
            properties: BTreeMap::new(),
            pmi: Some(semantic),
            native_ref: None,
        });
    }
    Ok(refined)
}

/// Parse work one `PMISemanticDataDB` section may spend per payload byte. One
/// unit is one `MessagePack` value or one byte of a validated string. The
/// candidates left when the section runs out are skipped and counted in one
/// loss.
const PMI_PARSE_WORK_PER_PAYLOAD_BYTE: usize = 16;

/// The part of a candidate map the dimension reader looks at. Other parts are
/// validated as strictly as kept ones but not stored, so one parse holds at
/// most one record's fields.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Shape {
    /// Nothing is read: strings stay unvalidated and every value is opaque
    /// except plain scalars.
    Skip,
    /// Scalars and strings are kept; containers are validated and opaque.
    Scalar,
    /// The candidate map: keeps `cadText`, `dimText` and `dimItems`.
    Record,
    /// `dimItems`: keeps its length and its first element as an item map.
    Items,
    /// The first `DimSemData` item: keeps the fields the record states.
    Item,
}

impl Shape {
    /// Shape of the value under `key` in a map of this shape, or `None` when
    /// the reader never looks at that key.
    fn field(self, key: &str) -> Option<Self> {
        match (self, key) {
            (Self::Record, "dimItems") => Some(Self::Items),
            (Self::Record, "cadText" | "dimText")
            | (
                Self::Item,
                "class" | "value" | "valPrecision" | "isBasic" | "isInspection" | "isReferenceOnly"
                | "dimSubType",
            ) => Some(Self::Scalar),
            _ => None,
        }
    }
}

/// What one parse keeps and the section budget it spends.
#[derive(Clone, Copy)]
struct Parse<'w> {
    shape: Shape,
    work: &'w WorkBudget,
}

impl Parse<'_> {
    fn with(self, shape: Shape) -> Self {
        Self { shape, ..self }
    }
}

/// One `MessagePack` value with absolute source spans for in-place patching.
#[derive(Debug)]
struct SpannedValue<'a> {
    kind: ValueKind<'a>,
    /// Absolute offset of this value's marker byte.
    start: usize,
    /// Absolute offset of the writable scalar payload (kind-dependent).
    data_offset: usize,
}

#[derive(Debug)]
enum ValueKind<'a> {
    Bool(bool),
    Int(i64),
    Float(f64),
    String(&'a str),
    /// The length of `dimItems` and its first element.
    Array {
        len: usize,
        first: Option<Box<SpannedValue<'a>>>,
    },
    Map(BTreeMap<&'a str, SpannedValue<'a>>),
    Opaque,
}

/// Extract semantic dimensions from `PMISemanticDataDB` sections.
///
/// A GUID-prefixed `MessagePack` map that does not parse gives up its
/// dimension record instead of shrinking the document silently. Each section spends at most
/// [`PMI_PARSE_WORK_PER_PAYLOAD_BYTE`] per payload byte; candidates left when
/// it runs out emit one [`SldprtLossCode::PmiSemanticParseCapped`].
pub(crate) fn dimensions(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan,
    annotations: &mut Annotations,
    losses: &mut Vec<LossNote>,
) -> Result<Vec<PmiDimension>, CodecError> {
    let mut records = Vec::new();
    let mut seen = HashSet::<String>::new();
    for source in scan.sections() {
        let Some(section) = source.name() else {
            continue;
        };
        if !section.eq_ignore_ascii_case("Contents/PMISemanticDataDB") {
            continue;
        }
        collect_dimensions(
            ctx,
            source.payload(),
            source.source_stream(),
            source.native_id().as_str(),
            annotations,
            losses,
            DimensionOutput {
                records: &mut records,
                seen: &mut seen,
            },
        )?;
    }
    records.sort_by(|left, right| left.id.cmp(&right.id));
    Ok(records)
}

/// Parse PMI records from a raw `PMISemanticDataDB` payload.
///
/// Used by focused tests and the `sldprt_pmi` fuzz target. Parent/section are
/// placeholders; production decode supplies real block identities.
pub(crate) fn parse_payload(
    ctx: &DecodeContext<'_>,
    payload: &[u8],
    losses: &mut Vec<LossNote>,
) -> Result<Vec<PmiDimension>, CodecError> {
    let mut annotations = Annotations::default();
    let mut records = Vec::new();
    let mut seen = HashSet::<String>::new();
    let stream = cadmpeg_ir::stream_name!("Contents/PMISemanticDataDB");
    collect_dimensions(
        ctx,
        payload,
        &stream,
        "sldprt:block#pmi-payload",
        &mut annotations,
        losses,
        DimensionOutput {
            records: &mut records,
            seen: &mut seen,
        },
    )?;
    records.sort_by(|left, right| left.id.cmp(&right.id));
    Ok(records)
}

struct DimensionOutput<'a> {
    records: &'a mut Vec<PmiDimension>,
    seen: &'a mut HashSet<String>,
}

fn collect_dimensions(
    ctx: &DecodeContext<'_>,
    payload: &[u8],
    stream: &cadmpeg_ir::StreamName,
    parent: &str,
    annotations: &mut Annotations,
    losses: &mut Vec<LossNote>,
    output: DimensionOutput<'_>,
) -> Result<(), CodecError> {
    let DimensionOutput { records, seen } = output;
    let mut candidates = candidate_maps(payload);
    let Some(work_limit) = payload.len().checked_mul(PMI_PARSE_WORK_PER_PAYLOAD_BYTE) else {
        let skipped = candidates.count();
        if skipped > 0 {
            losses.push(parse_capped_loss(parent, payload.len(), 0, skipped));
        }
        return Ok(());
    };
    let work = WorkBudget::new(work_limit);
    while let Some((guid, offset)) = candidates.next() {
        let normalized = guid.to_ascii_lowercase();
        if seen.contains(&normalized) {
            continue;
        }
        match extract_dimension(ctx, payload, offset, &normalized, parent, &work) {
            Ok(Some(record)) => {
                crate::annotations::note(
                    annotations,
                    crate::annotations::native_key(&record.id)?,
                    stream,
                    u64_from_index(offset),
                    "messagepack_dim_sem_data",
                    Exactness::ByteExact,
                )?;
                records.push(record);
            }
            Ok(None) => {}
            Err(PmiParseError::Malformed(message)) => {
                // The scan finds a candidate map by its keys, outside a
                // record frame, so it does not tell a defect from a form it
                // does not read.
                losses.push(
                    cadmpeg_ir::unknown::part::GivenUpRecord::new(
                        cadmpeg_ir::ids::Identity::new(format!(
                            "sldprt:pmi:dimension#{normalized}"
                        ))?,
                        cadmpeg_ir::unknown::part::Cause::Undecoded,
                        format_args!(
                            "PMISemanticDataDB map at offset {offset} (guid {normalized}) {message}"
                        ),
                    )
                    .at(cadmpeg_ir::SourceProvenance::in_stream(
                        "sldprt",
                        stream.clone(),
                        u64_from_index(offset),
                    ))
                    .loss(),
                );
            }
            Err(PmiParseError::Capped) => {
                let skipped = candidates.count() + 1;
                losses.push(parse_capped_loss(parent, payload.len(), offset, skipped));
                return Ok(());
            }
            Err(PmiParseError::Resource(error)) => return Err(error),
        }
        seen.insert(normalized);
    }
    Ok(())
}

fn parse_capped_loss(parent: &str, payload_len: usize, offset: usize, skipped: usize) -> LossNote {
    SldprtLossCode::PmiSemanticParseCapped.note(format!(
        "PMISemanticDataDB section {parent}: {skipped} candidate map(s) from offset {offset} \
         were not parsed because the section reached the local work cap \
         PMI_PARSE_WORK_PER_PAYLOAD_BYTE ({PMI_PARSE_WORK_PER_PAYLOAD_BYTE}) times its \
         {payload_len}-byte payload."
    ))
}

enum PmiParseError {
    Malformed(String),
    /// The section work budget ran out inside this candidate.
    Capped,
    Resource(CodecError),
}

impl From<&str> for PmiParseError {
    fn from(message: &str) -> Self {
        Self::Malformed(message.to_owned())
    }
}

impl From<String> for PmiParseError {
    fn from(message: String) -> Self {
        Self::Malformed(message)
    }
}

impl From<CodecError> for PmiParseError {
    fn from(error: CodecError) -> Self {
        Self::Resource(error)
    }
}

/// `Ok(None)` means the map is not a PMI dimension.
/// Malformed candidates carry a loss; resource refusals end the decode.
fn extract_dimension(
    ctx: &DecodeContext<'_>,
    payload: &[u8],
    offset: usize,
    guid: &str,
    parent: &str,
    work: &WorkBudget,
) -> Result<Option<PmiDimension>, PmiParseError> {
    let mut cursor = offset;
    let parse = Parse {
        shape: Shape::Record,
        work,
    };
    let Some(outer_value) = parse_value(ctx, payload, &mut cursor, 0, parse)? else {
        if work.exhausted() {
            return Err(PmiParseError::Capped);
        }
        // Only attribute a loss when the window still names the PMI keys; a
        // bare GUID before an unrelated fixmap is common in UnQLite payloads.
        return if looks_like_pmi_map(payload, offset) {
            Err("failed to parse MessagePack map".into())
        } else {
            Ok(None)
        };
    };
    let ValueKind::Map(outer) = outer_value.kind else {
        return Ok(None);
    };
    let has_cad_text = outer.contains_key("cadText");
    let has_dim_items = outer.contains_key("dimItems");
    if !has_cad_text && !has_dim_items {
        return Ok(None);
    }
    if !has_cad_text || !has_dim_items {
        return Err("map is missing cadText or dimItems".into());
    }
    let Some(cad_text) = string_field(&outer, "cadText") else {
        return Err("cadText is not a string".into());
    };
    let Some(items_value) = outer.get("dimItems") else {
        return Err("dimItems missing after key check".into());
    };
    let ValueKind::Array { len, first } = &items_value.kind else {
        return Err("dimItems is not an array".into());
    };
    let Ok(item_count) = u32::try_from(*len) else {
        return Err("dimItems length exceeds u32".into());
    };
    let Some(item_count) = std::num::NonZeroU32::new(item_count) else {
        return Err("dimItems is empty".into());
    };
    let Some(item_value) = first.as_deref() else {
        return Err("dimItems is empty".into());
    };
    let ValueKind::Map(item) = &item_value.kind else {
        return Err("first dimItems element is not a map".into());
    };
    if string_field(item, "class") != Some("DimSemData") {
        return Err("first dimItems element is not DimSemData".into());
    }
    let value_field = item
        .get("value")
        .ok_or_else(|| "DimSemData lacks value".to_string())?;
    if payload.get(value_field.start) != Some(&Marker::F64.to_u8()) {
        return Err("value is not an f64 (0xcb) MessagePack float".into());
    }
    let value = float_from(value_field).ok_or_else(|| "value is not a finite float".to_string())?;
    let precision_field = item
        .get("valPrecision")
        .ok_or_else(|| "DimSemData lacks valPrecision".to_string())?;
    let basic_field = item
        .get("isBasic")
        .ok_or_else(|| "DimSemData lacks isBasic".to_string())?;
    let inspection_field = item
        .get("isInspection")
        .ok_or_else(|| "DimSemData lacks isInspection".to_string())?;
    let reference_field = item
        .get("isReferenceOnly")
        .ok_or_else(|| "DimSemData lacks isReferenceOnly".to_string())?;
    let id = format!("sldprt:pmi:dimension#{guid}");
    let display_text = match outer.get("dimText") {
        Some(SpannedValue {
            kind: ValueKind::String(text),
            data_offset,
            ..
        }) => Some(((*text).to_owned(), u64_from_index(*data_offset))),
        _ => None,
    };
    Ok(Some(PmiDimension {
        id,
        parent: parent.to_owned(),
        offset: u64_from_index(offset),
        guid: guid.to_owned(),
        cad_text: cad_text.to_owned(),
        item_count,
        subtype: string_field(item, "dimSubType")
            .unwrap_or_default()
            .to_owned(),
        value,
        value_offset: u64_from_index(value_field.data_offset),
        precision: int_from(precision_field)
            .ok_or_else(|| "valPrecision is not an integer".to_string())?,
        precision_offset: u64_from_index(precision_field.data_offset),
        display_text,
        basic: bool_from(basic_field).ok_or_else(|| "basic is not a boolean".to_string())?,
        basic_offset: u64_from_index(basic_field.data_offset),
        inspection: bool_from(inspection_field)
            .ok_or_else(|| "inspection is not a boolean".to_string())?,
        inspection_offset: u64_from_index(inspection_field.data_offset),
        reference_only: bool_from(reference_field)
            .ok_or_else(|| "reference_only is not a boolean".to_string())?,
        reference_only_offset: u64_from_index(reference_field.data_offset),
    }))
}

/// True when a short window after `offset` still encodes the PMI map keys.
///
/// Used only to decide whether a failed parse is an attributed PMI loss or an
/// unrelated GUID/map collision. It is not the field locator.
fn looks_like_pmi_map(payload: &[u8], offset: usize) -> bool {
    let Some(end) = offset.checked_add(1024) else {
        return false;
    };
    let end = end.min(payload.len());
    let window = payload.get(offset..end).unwrap_or(&[]);
    contains_fixstr_key(window, "cadText") && contains_fixstr_key(window, "dimItems")
}

fn contains_fixstr_key(window: &[u8], key: &str) -> bool {
    if key.len() >= 32 {
        return false;
    }
    let Ok(key_len) = u8::try_from(key.len()) else {
        return false;
    };
    let mut encoded = Vec::with_capacity(key.len() + 1);
    encoded.push(0xa0 | key_len);
    encoded.extend_from_slice(key.as_bytes());
    memchr::memmem::find(window, &encoded).is_some()
}

/// Locate GUID-prefixed `MessagePack` maps. Key order and map length do not matter.
fn candidate_maps(payload: &[u8]) -> impl Iterator<Item = (&str, usize)> {
    let scan = if payload.len() > 36 {
        &payload[23..payload.len() - 13]
    } else {
        &[][..]
    };
    memchr::memchr_iter(b'-', scan).filter_map(move |rel| {
        let offset = rel + 36;
        let marker = *payload.get(offset)?;
        if matches!(
            Marker::from_u8(marker),
            Marker::FixMap(_) | Marker::Map16 | Marker::Map32
        ) {
            guid_before(payload, offset).map(|guid| (guid, offset))
        } else {
            None
        }
    })
}

fn guid_before(payload: &[u8], offset: usize) -> Option<&str> {
    let start = offset.checked_sub(36)?;
    let bytes = payload.get(start..offset)?;
    if bytes.get(8) != Some(&b'-')
        || bytes.get(13) != Some(&b'-')
        || bytes.get(18) != Some(&b'-')
        || bytes.get(23) != Some(&b'-')
        || !bytes
            .iter()
            .enumerate()
            .all(|(index, byte)| matches!(index, 8 | 13 | 18 | 23) || byte.is_ascii_hexdigit())
    {
        return None;
    }
    std::str::from_utf8(bytes).ok()
}

/// `Ok(None)` rejects the value, including when `parse.work` runs out; the
/// budget then reads exhausted.
fn parse_value<'a>(
    ctx: &DecodeContext<'_>,
    bytes: &'a [u8],
    cursor: &mut usize,
    depth: usize,
    parse: Parse<'_>,
) -> Result<Option<SpannedValue<'a>>, CodecError> {
    let _depth = ctx.enter_nested("parse SLDPRT PMI MessagePack")?;
    // The nesting cap rejects this one MessagePack value.
    if depth > 16 {
        return Ok(None);
    }
    if !parse.work.charge() {
        return Ok(None);
    }
    let start = *cursor;
    let Some(marker) = take_u8(bytes, cursor).map(Marker::from_u8) else {
        return Ok(None);
    };
    let value = match marker {
        Marker::FixMap(len) => {
            parse_map(ctx, bytes, cursor, usize::from(len), depth, start, parse)?
        }
        Marker::FixArray(len) => {
            parse_array(ctx, bytes, cursor, usize::from(len), depth, start, parse)?
        }
        Marker::FixStr(len) => parse_string(bytes, cursor, usize::from(len), start, parse),
        Marker::Str8 => match take_u8(bytes, cursor) {
            Some(len) => parse_string(bytes, cursor, usize::from(len), start, parse),
            None => None,
        },
        Marker::Str16 => match take_u16(bytes, cursor) {
            Some(len) => parse_string(bytes, cursor, usize::from(len), start, parse),
            None => None,
        },
        Marker::Str32 => match take_u32(bytes, cursor).and_then(|len| usize::try_from(len).ok()) {
            Some(len) => parse_string(bytes, cursor, len, start, parse),
            None => None,
        },
        Marker::Array16 => match take_u16(bytes, cursor) {
            Some(len) => parse_array(ctx, bytes, cursor, usize::from(len), depth, start, parse)?,
            None => None,
        },
        Marker::Array32 => {
            match take_u32(bytes, cursor).and_then(|len| usize::try_from(len).ok()) {
                Some(len) => parse_array(ctx, bytes, cursor, len, depth, start, parse)?,
                None => None,
            }
        }
        Marker::Map16 => match take_u16(bytes, cursor) {
            Some(len) => parse_map(ctx, bytes, cursor, usize::from(len), depth, start, parse)?,
            None => None,
        },
        Marker::Map32 => match take_u32(bytes, cursor).and_then(|len| usize::try_from(len).ok()) {
            Some(len) => parse_map(ctx, bytes, cursor, len, depth, start, parse)?,
            None => None,
        },
        _ => parse_scalar(bytes, cursor, marker, start),
    };
    Ok(value)
}

fn parse_scalar<'a>(
    bytes: &'a [u8],
    cursor: &mut usize,
    marker: Marker,
    start: usize,
) -> Option<SpannedValue<'a>> {
    match marker {
        Marker::FixPos(value) => Some(SpannedValue {
            kind: ValueKind::Int(i64::from(value)),
            start,
            data_offset: start,
        }),
        Marker::FixNeg(value) => Some(SpannedValue {
            kind: ValueKind::Int(i64::from(value)),
            start,
            data_offset: start,
        }),
        Marker::FixMap(_) | Marker::FixArray(_) | Marker::FixStr(_) => None,
        Marker::Null => Some(opaque(start)),
        Marker::False => Some(SpannedValue {
            kind: ValueKind::Bool(false),
            start,
            data_offset: start,
        }),
        Marker::True => Some(SpannedValue {
            kind: ValueKind::Bool(true),
            start,
            data_offset: start,
        }),
        Marker::Bin8 => {
            let len = usize::from(take_u8(bytes, cursor)?);
            skip_bytes(bytes, cursor, len)?;
            Some(opaque(start))
        }
        Marker::Bin16 => {
            let len = usize::from(take_u16(bytes, cursor)?);
            skip_bytes(bytes, cursor, len)?;
            Some(opaque(start))
        }
        Marker::Bin32 => {
            let len = usize::try_from(take_u32(bytes, cursor)?).ok()?;
            skip_bytes(bytes, cursor, len)?;
            Some(opaque(start))
        }
        Marker::Ext8 => {
            let len = usize::from(take_u8(bytes, cursor)?);
            let _typeid = take_u8(bytes, cursor)?;
            skip_bytes(bytes, cursor, len)?;
            Some(opaque(start))
        }
        Marker::Ext16 => {
            let len = usize::from(take_u16(bytes, cursor)?);
            let _typeid = take_u8(bytes, cursor)?;
            skip_bytes(bytes, cursor, len)?;
            Some(opaque(start))
        }
        Marker::Ext32 => {
            let len = usize::try_from(take_u32(bytes, cursor)?).ok()?;
            let _typeid = take_u8(bytes, cursor)?;
            skip_bytes(bytes, cursor, len)?;
            Some(opaque(start))
        }
        Marker::F32 => {
            let bits = take_u32(bytes, cursor)?;
            Some(SpannedValue {
                kind: ValueKind::Float(f64::from(f32::from_bits(bits))),
                start,
                data_offset: start + 1,
            })
        }
        Marker::F64 => {
            let bits = take_u64(bytes, cursor)?;
            Some(SpannedValue {
                kind: ValueKind::Float(f64::from_bits(bits)),
                start,
                data_offset: start + 1,
            })
        }
        Marker::U8 => Some(SpannedValue {
            kind: ValueKind::Int(i64::from(take_u8(bytes, cursor)?)),
            start,
            data_offset: start + 1,
        }),
        Marker::U16 => Some(SpannedValue {
            kind: ValueKind::Int(i64::from(take_u16(bytes, cursor)?)),
            start,
            data_offset: start + 1,
        }),
        Marker::U32 => Some(SpannedValue {
            kind: ValueKind::Int(i64::from(take_u32(bytes, cursor)?)),
            start,
            data_offset: start + 1,
        }),
        Marker::U64 => {
            let value = take_u64(bytes, cursor)?;
            Some(SpannedValue {
                kind: i64::try_from(value).map_or(ValueKind::Opaque, ValueKind::Int),
                start,
                data_offset: start + 1,
            })
        }
        Marker::I8 => Some(SpannedValue {
            kind: ValueKind::Int(i64::from(take_u8(bytes, cursor)?.cast_signed())),
            start,
            data_offset: start + 1,
        }),
        Marker::I16 => Some(SpannedValue {
            kind: ValueKind::Int(i64::from(take_u16(bytes, cursor)?.cast_signed())),
            start,
            data_offset: start + 1,
        }),
        Marker::I32 => Some(SpannedValue {
            kind: ValueKind::Int(i64::from(take_u32(bytes, cursor)?.cast_signed())),
            start,
            data_offset: start + 1,
        }),
        Marker::I64 => Some(SpannedValue {
            kind: ValueKind::Int(take_u64(bytes, cursor)?.cast_signed()),
            start,
            data_offset: start + 1,
        }),
        Marker::FixExt1 => {
            let _typeid = take_u8(bytes, cursor)?;
            skip_bytes(bytes, cursor, 1)?;
            Some(opaque(start))
        }
        Marker::FixExt2 => {
            let _typeid = take_u8(bytes, cursor)?;
            skip_bytes(bytes, cursor, 2)?;
            Some(opaque(start))
        }
        Marker::FixExt4 => {
            let _typeid = take_u8(bytes, cursor)?;
            skip_bytes(bytes, cursor, 4)?;
            Some(opaque(start))
        }
        Marker::FixExt8 => {
            let _typeid = take_u8(bytes, cursor)?;
            skip_bytes(bytes, cursor, 8)?;
            Some(opaque(start))
        }
        Marker::FixExt16 => {
            let _typeid = take_u8(bytes, cursor)?;
            skip_bytes(bytes, cursor, 16)?;
            Some(opaque(start))
        }
        Marker::Str8
        | Marker::Str16
        | Marker::Str32
        | Marker::Array16
        | Marker::Array32
        | Marker::Map16
        | Marker::Map32 => None,
        Marker::Reserved => None,
    }
}

fn opaque(start: usize) -> SpannedValue<'static> {
    SpannedValue {
        kind: ValueKind::Opaque,
        start,
        data_offset: start,
    }
}

/// Keys are always validated; only maps of a keeping shape store their read
/// fields.
fn parse_map<'a>(
    ctx: &DecodeContext<'_>,
    bytes: &'a [u8],
    cursor: &mut usize,
    len: usize,
    depth: usize,
    start: usize,
    parse: Parse<'_>,
) -> Result<Option<SpannedValue<'a>>, CodecError> {
    let Some(remaining) = bytes.len().checked_sub(*cursor) else {
        return Ok(None);
    };
    // Each entry is at least a one-byte key marker and a one-byte value marker.
    let Some(len) = cadmpeg_core::decode::bounded_len(u64_from_index(len), 2, remaining) else {
        return Ok(None);
    };
    let mut values = BTreeMap::new();
    let next_depth = depth + 1;
    for _ in 0..len {
        let Some(key_value) =
            parse_value(ctx, bytes, cursor, next_depth, parse.with(Shape::Scalar))?
        else {
            return Ok(None);
        };
        let ValueKind::String(key) = key_value.kind else {
            return Ok(None);
        };
        let field = parse.shape.field(key);
        let value_parse = parse.with(field.unwrap_or(Shape::Skip));
        let Some(value) = parse_value(ctx, bytes, cursor, next_depth, value_parse)? else {
            return Ok(None);
        };
        if field.is_some() {
            values.insert(key, value);
        }
    }
    let kind = match parse.shape {
        Shape::Record | Shape::Item => ValueKind::Map(values),
        Shape::Skip | Shape::Scalar | Shape::Items => ValueKind::Opaque,
    };
    Ok(Some(SpannedValue {
        kind,
        start,
        data_offset: start,
    }))
}

fn parse_array<'a>(
    ctx: &DecodeContext<'_>,
    bytes: &'a [u8],
    cursor: &mut usize,
    len: usize,
    depth: usize,
    start: usize,
    parse: Parse<'_>,
) -> Result<Option<SpannedValue<'a>>, CodecError> {
    // Every element encodes as at least one marker byte, so a length exceeding
    // the unread input cannot be satisfied and is rejected before allocating.
    let Some(remaining) = bytes.len().checked_sub(*cursor) else {
        return Ok(None);
    };
    let Some(len) = cadmpeg_core::decode::bounded_len(u64_from_index(len), 1, remaining) else {
        return Ok(None);
    };
    let items = parse.shape == Shape::Items;
    let mut first = None;
    let next_depth = depth + 1;
    for index in 0..len {
        let keep = items && index == 0;
        let shape = if keep { Shape::Item } else { Shape::Skip };
        let Some(value) = parse_value(ctx, bytes, cursor, next_depth, parse.with(shape))? else {
            return Ok(None);
        };
        if keep {
            first = Some(Box::new(value));
        }
    }
    let kind = if items {
        ValueKind::Array { len, first }
    } else {
        ValueKind::Opaque
    };
    Ok(Some(SpannedValue {
        kind,
        start,
        data_offset: start,
    }))
}

/// A skipped string is not validated; any other string charges its length.
fn parse_string<'a>(
    bytes: &'a [u8],
    cursor: &mut usize,
    len: usize,
    start: usize,
    parse: Parse<'_>,
) -> Option<SpannedValue<'a>> {
    let data_offset = *cursor;
    let end = cursor.checked_add(len)?;
    let value = bytes.get(*cursor..end)?;
    let kind = if parse.shape == Shape::Skip {
        ValueKind::Opaque
    } else {
        if !parse.work.charge_by(len) {
            return None;
        }
        std::str::from_utf8(value).map_or(ValueKind::Opaque, ValueKind::String)
    };
    *cursor = end;
    Some(SpannedValue {
        kind,
        start,
        data_offset,
    })
}

fn skip_bytes(bytes: &[u8], cursor: &mut usize, len: usize) -> Option<()> {
    let end = cursor.checked_add(len)?;
    // discarded-value: the skipped range is proven to lie in the record; ? states the refusal and the slice has no reader
    let _ = bytes.get(*cursor..end)?;
    *cursor = end;
    Some(())
}

fn take_u8(bytes: &[u8], cursor: &mut usize) -> Option<u8> {
    let value = *bytes.get(*cursor)?;
    *cursor += 1;
    Some(value)
}

fn take_u16(bytes: &[u8], cursor: &mut usize) -> Option<u16> {
    let mut view = View::over_retained(bytes);
    view.seek(*cursor)?;
    let value = view.u16_be()?;
    *cursor = view.position();
    Some(value)
}

fn take_u32(bytes: &[u8], cursor: &mut usize) -> Option<u32> {
    let mut view = View::over_retained(bytes);
    view.seek(*cursor)?;
    let value = view.u32_be()?;
    *cursor = view.position();
    Some(value)
}

fn take_u64(bytes: &[u8], cursor: &mut usize) -> Option<u64> {
    let mut view = View::over_retained(bytes);
    view.seek(*cursor)?;
    let value = view.u64_be()?;
    *cursor = view.position();
    Some(value)
}

fn string_field<'a>(map: &'a BTreeMap<&str, SpannedValue<'_>>, key: &str) -> Option<&'a str> {
    match &map.get(key)?.kind {
        ValueKind::String(value) => Some(value),
        _ => None,
    }
}

fn bool_from(value: &SpannedValue) -> Option<bool> {
    match value.kind {
        ValueKind::Bool(value) => Some(value),
        _ => None,
    }
}

fn int_from(value: &SpannedValue) -> Option<i64> {
    match value.kind {
        ValueKind::Int(value) => Some(value),
        _ => None,
    }
}

fn float_from(value: &SpannedValue) -> Option<FiniteReal> {
    match value.kind {
        ValueKind::Float(value) => FiniteReal::new(value),
        ValueKind::Int(value) => FiniteReal::new(f64_from_i64(value)?),
        _ => None,
    }
}
