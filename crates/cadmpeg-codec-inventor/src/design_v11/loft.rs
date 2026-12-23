// SPDX-License-Identifier: Apache-2.0
//! Partial Loft definitions with source selections and parameter bindings.

use cadmpeg_core::decode::{unique_index, DecodeContext};
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::swept::{Guide, Loft, LoftShape, Section, SectionForm, Spine};
use cadmpeg_ir::design::options::{
    BodyForm, Boolean, BooleanOp, NativeOption, SectionCondition, SolidOutput, Targets,
};
use cadmpeg_ir::design::selection::{Anchor, OrderedSelection, Picks, Selection};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::CadIr;

use super::operations::selections::{path_read, state_profile, SketchData};
use super::Reads;
use crate::design::{PmDcParameter, PmDcUnitDimension, ReadParameter};
use crate::feature::loft_sweep::ResolvedSelection;
use crate::feature::{
    FeatureInventory, PmDcFeature, PmDcFeatureEnumFamily, PmDcFeatureProperty,
    PmDcFeaturePropertyKind, PmDcFeatureReferenceFamily,
};
use crate::loss::InventorLossCode;

pub(super) fn project(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    inventory: &FeatureInventory,
    parameters: &[PmDcParameter],
    reads: Reads<'_>,
    selection_reads: &std::collections::BTreeMap<String, ResolvedSelection>,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let sketches = SketchData {
        sketches: &reads.sketches.sketches,
        entities: &reads.sketches.entities,
        arrangements: None,
    };
    let reads = reads.parameters;
    let sources = unique_index(
        inventory
            .features
            .iter()
            .map(|source| (source.id(), source)),
    );
    let properties = unique_index(inventory.properties.iter().map(|property| {
        (
            (
                property.identity.segment_token.as_str(),
                property.identity.record_ordinal,
            ),
            property,
        )
    }));
    let parameters = unique_index(parameters.iter().map(|parameter| {
        (
            (
                parameter.identity.segment_token.as_str(),
                parameter.identity.record_ordinal,
            ),
            parameter,
        )
    }));
    let reads = unique_index(
        reads
            .iter()
            .map(|parameter| (parameter.native_ref.as_str(), parameter)),
    );
    for feature in &mut ir.design.features {
        let FeatureOperation::Native {
            kind,
            native_options,
            source_settings,
            ..
        } = &feature.definition.operation
        else {
            continue;
        };
        if kind.as_str() != "inventor:Loft" {
            continue;
        }
        let Some(source) = feature
            .native_ref
            .as_ref()
            .and_then(|id| sources.get(id.as_str()))
            .and_then(Option::as_ref)
        else {
            continue;
        };
        let property = |ordinal| {
            properties
                .get(&(source.identity.segment_token.as_str(), ordinal))
                .and_then(Option::as_ref)
                .copied()
        };
        let Some(partial) = loft_sections(source, property) else {
            continue;
        };
        ctx.charge_entities(1, "project partial Inventor Loft")?;
        let mut options = native_options.clone();
        for (slot, reference) in source.properties.references().iter().enumerate() {
            let Some(ordinal) = reference.record_ordinal().filter(|_| reference.qualified()) else {
                continue;
            };
            let key = cadmpeg_ir::design::names::CodecName::new(
                &cadmpeg_ir::codec_id!("inventor"),
                &format!("loft_slot_{slot}"),
            )
            .ok_or_else(|| CodecError::malformed("Inventor feature slot key is blank"))?;
            let value = parameters
                .get(&(source.identity.segment_token.as_str(), ordinal))
                .and_then(Option::as_ref)
                .and_then(|raw| reads.get(raw.id().as_str()))
                .and_then(Option::as_ref)
                .map(|read| parameter_option(read))
                .or_else(|| {
                    property(ordinal).and_then(|record| match record.kind {
                        PmDcFeaturePropertyKind::Boolean { value, .. } => {
                            Some(NativeOption::Bool(Dimension::Literal(value)))
                        }
                        PmDcFeaturePropertyKind::Enumeration { value, .. } => {
                            Some(NativeOption::Integer(Dimension::Literal(i64::from(value))))
                        }
                        _ => cadmpeg_core::text::NonBlankString::new(record.id())
                            .map(|id| NativeOption::Text(Dimension::Literal(id))),
                    })
                });
            if let Some(value) = value {
                ctx.charge_entities(1, "retain Inventor feature operand")?;
                options.insert(key, value);
            }
        }
        let settings = source_settings.clone();
        for (section_index, section) in partial.sections.iter().enumerate() {
            let PmDcFeaturePropertyKind::LoftSection {
                parameters: references,
                ..
            } = section.kind
            else {
                continue;
            };
            for (index, reference) in references.iter().enumerate() {
                let Some(ordinal) = reference.record_ordinal().filter(|_| reference.qualified())
                else {
                    continue;
                };
                let Some(read) = parameters
                    .get(&(source.identity.segment_token.as_str(), ordinal))
                    .and_then(Option::as_ref)
                    .and_then(|raw| reads.get(raw.id().as_str()))
                    .and_then(Option::as_ref)
                else {
                    continue;
                };
                let key = cadmpeg_ir::design::names::CodecName::new(
                    &cadmpeg_ir::codec_id!("inventor"),
                    &format!("loft_section_{section_index}_parameter_{index}"),
                )
                .ok_or_else(|| CodecError::malformed("Inventor section parameter key is blank"))?;
                ctx.charge_entities(1, "retain Inventor loft section parameter")?;
                options.insert(key, parameter_option(read));
            }
        }
        let mut sections = Vec::with_capacity(partial.sections.len());
        let mut unread_sections = 0_usize;
        for (record, condition) in partial.sections.iter().zip(&partial.conditions) {
            let Some((profile, read)) = profile_selection(record, selection_reads, sketches) else {
                continue;
            };
            unread_sections += usize::from(!read);
            sections.push(Section {
                form: SectionForm::Profile(profile),
                flip: None,
                seam: None,
                condition: condition.clone(),
                trim_support: None,
                spine_point: None,
            });
        }
        if sections.len() != partial.sections.len() {
            continue;
        }
        let mut guides = Vec::with_capacity(partial.rails.len());
        let mut read_rails = 0_usize;
        for rail in &partial.rails {
            let Some((path, read)) = path_selection(rail, selection_reads) else {
                continue;
            };
            read_rails += usize::from(read);
            guides.push(Guide {
                path,
                tangency: None,
                influence: None,
            });
        }
        if guides.len() != partial.rails.len() {
            continue;
        }
        let mut centerline_read = false;
        let spine = match partial.centerline {
            Some(record) => {
                let Some((path, read)) = path_selection(record, selection_reads) else {
                    continue;
                };
                centerline_read = read;
                Some(Spine::Centerline {
                    path,
                    sections: None,
                    stations: Vec::new(),
                })
            }
            None => None,
        };
        for (index, point) in partial.point_map.iter().enumerate() {
            let record_key = cadmpeg_ir::design::names::CodecName::new(
                &cadmpeg_ir::codec_id!("inventor"),
                &format!("loft_point_map_{index}"),
            )
            .ok_or_else(|| CodecError::malformed("Inventor mapped-point key is blank"))?;
            let endpoint_key = cadmpeg_ir::design::names::CodecName::new(
                &cadmpeg_ir::codec_id!("inventor"),
                &format!("loft_point_map_{index}_endpoint"),
            )
            .ok_or_else(|| CodecError::malformed("Inventor mapped-point key is blank"))?;
            ctx.charge_entities(2, "retain Inventor loft mapped point")?;
            options.insert(
                record_key,
                NativeOption::Text(Dimension::Literal(
                    cadmpeg_core::text::NonBlankString::new(point.record.id())
                        .ok_or_else(|| CodecError::malformed("Inventor record id is blank"))?,
                )),
            );
            options.insert(
                endpoint_key,
                NativeOption::Real(Dimension::Literal(point.endpoint)),
            );
        }
        feature.definition.operation = FeatureOperation::Loft(Box::new(Loft {
            start: None,
            sections,
            end: None,
            cross: Vec::new(),
            spine,
            guides,
            correspondence: None,
            shape: LoftShape {
                style: None,
                max_degree: None,
                rebuild: None,
                ruled: None,
                closed: partial.closed.then_some(Dimension::Literal(true)),
                relimit: None,
                merge_tangent_faces: None,
                smoothing: None,
                section_law: None,
            },
            output: SolidOutput {
                body: partial_body(source, inventory),
                boolean: Some(partial.boolean),
            },
            native_options: options,
            source_settings: settings,
        }));
        let retained = if unread_sections == 0 {
            format!("Loft {} reads its section selections", source.id())
        } else {
            format!(
                "Loft {} retains {} of its section selections as unread",
                source.id(),
                unread_sections
            )
        };
        losses.push(InventorLossCode::FeatureLoftDefinitionPartial.note(format!(
            "{retained}; section order and parameter bindings are retained, and section members, correspondence, shape controls, and result-body joins remain unresolved."
        )));
        if read_rails != 0 {
            losses.push(InventorLossCode::FeatureLoftGuideRailsEffectUnresolved.note(format!(
                "Loft {} reads {} guide-rail selection(s) as sketch curves; the rail effect on the lofted surface is unresolved (DE-54).",
                source.id(),
                read_rails
            )));
        }
        if read_rails != partial.rails.len() {
            losses.push(InventorLossCode::FeatureLoftGuideRailsNative.note(format!(
                "Loft {} retains {} guide-rail selection(s) as unread paths; the rail effect on the lofted surface is unresolved.",
                source.id(),
                partial.rails.len() - read_rails
            )));
        }
        if partial.centerline.is_some() {
            if centerline_read {
                losses.push(InventorLossCode::FeatureLoftCenterlineEffectUnresolved.note(format!(
                    "Loft {} reads its centre-line selection as sketch curves; the centre-line effect on the sections is unresolved (DE-54).",
                    source.id()
                )));
            } else {
                losses.push(InventorLossCode::FeatureLoftCenterlineNative.note(format!(
                    "Loft {} retains its centre-line selection as an unread spine path; the centre-line effect on the sections is unresolved.",
                    source.id()
                )));
            }
        }
        if partial.closed {
            losses.push(InventorLossCode::FeatureLoftClosedLoopAssumed.note(format!(
                "Loft {} reads its closed-loop Boolean as joining the last section to the first.",
                source.id()
            )));
        }
        if partial.point_map_native {
            losses.push(InventorLossCode::FeatureLoftPointMapNative.note(format!(
                "Loft {} keeps its mapped-point operand native; the operand record or one of its members is not a read point-map form.",
                source.id()
            )));
        }
        if !partial.point_map.is_empty() {
            losses.push(
                InventorLossCode::FeatureLoftPointMapPairingUnresolved.note(format!(
                    "Loft {} reads {} mapped-point record(s); each member option names the retained native record, which holds the curve reference, and states the endpoint selector; how the points pair across the sections is unresolved (DE-54).",
                    source.id(),
                    partial.point_map.len()
                )),
            );
        }
        if partial.interior_condition_assumed {
            losses.push(InventorLossCode::FeatureLoftInteriorConditionFreeAssumed.note(format!(
                "Loft {} reads interior section condition 1 as free interpolation; no end direction or support continuity is inferred (DE-54).",
                source.id()
            )));
        }
        let non_free = partial
            .conditions
            .iter()
            .filter(|condition| condition.is_some())
            .count();
        if non_free != 0 {
            losses.push(InventorLossCode::FeatureLoftSectionConditionNative.note(format!(
                "Loft {} keeps {} section condition(s) native; the condition meaning is unresolved.",
                source.id(),
                non_free
            )));
        }
    }
    Ok(())
}

fn partial_body(source: &PmDcFeature, inventory: &FeatureInventory) -> Option<BodyForm> {
    let mut labels = inventory.labels.iter().filter(|label| {
        label.identity.segment_token == source.identity.segment_token
            && label.header.owner.record_ordinal() == Some(source.identity.record_ordinal)
    });
    let label = labels.next()?;
    if labels.next().is_some() {
        return None;
    }
    (label.class_id() == crate::feature::loft_sweep::slots::LOFT_CLASS).then_some(BodyForm::Solid)
}

fn parameter_option(read: &ReadParameter) -> NativeOption {
    match read.dimension {
        PmDcUnitDimension::Length => NativeOption::Length(Dimension::Parameter(read.id.clone())),
        PmDcUnitDimension::Angle => NativeOption::Angle(Dimension::Parameter(read.id.clone())),
        PmDcUnitDimension::Dimensionless => {
            NativeOption::Real(Dimension::Parameter(read.id.clone()))
        }
    }
}

/// The section selection of a partial loft: the resolved sketch profile
/// where the profile joins hold, otherwise the unread selection that names
/// the record. The flag states whether the read resolved.
fn profile_selection(
    record: &PmDcFeatureProperty,
    selection_reads: &std::collections::BTreeMap<String, ResolvedSelection>,
    sketches: SketchData<'_>,
) -> Option<(OrderedSelection, bool)> {
    if let Some(ResolvedSelection::Profile(read)) = selection_reads.get(record.id().as_str()) {
        if let Ok(selection) = state_profile(Some(read), sketches) {
            return Some((selection, true));
        }
    }
    unread(record).map(|selection| (selection, false))
}

/// The guide or centre-line selection of a partial loft: the resolved sketch
/// curves where the path join holds, otherwise the unread selection that
/// names the record. The flag states whether the read resolved.
fn path_selection(
    record: &PmDcFeatureProperty,
    selection_reads: &std::collections::BTreeMap<String, ResolvedSelection>,
) -> Option<(OrderedSelection, bool)> {
    if let Some(ResolvedSelection::Path(read)) = selection_reads.get(record.id().as_str()) {
        if let Ok(selection) = path_read(read) {
            return Some((selection, true));
        }
    }
    unread(record).map(|selection| (selection, false))
}

fn unread(record: &PmDcFeatureProperty) -> Option<OrderedSelection> {
    Some(Selection {
        at: Anchor::Input,
        picks: Picks::Unread,
        native: Some(vec![record.id()].try_into().ok()?),
    })
}

/// One decoded mapped point of a loft point map.
pub(super) struct MappedPoint<'a> {
    /// The mapped-point member record.
    pub(super) record: &'a PmDcFeatureProperty,
    /// The endpoint selector: 0 the curve start, 1 the curve end.
    pub(super) endpoint: cadmpeg_ir::scalar::FiniteReal,
}

/// The retained operands of a partial loft.
pub(super) struct PartialLoft<'a> {
    /// The section records, in list order.
    pub(super) sections: Vec<&'a PmDcFeatureProperty>,
    /// The native condition of each section; `None` is the free condition.
    pub(super) conditions: Vec<Option<SectionCondition>>,
    /// Whether an interior condition is read as free under DE-54.
    pub(super) interior_condition_assumed: bool,
    /// The part operation.
    pub(super) boolean: Boolean,
    /// The guide-rail section records (slot 7 with construction value 0).
    pub(super) rails: Vec<&'a PmDcFeatureProperty>,
    /// The centre-line section record (slot 7 with construction value 1).
    pub(super) centerline: Option<&'a PmDcFeatureProperty>,
    /// Whether the closed-loop Boolean is true.
    pub(super) closed: bool,
    /// The decoded mapped points of the slot-8 point map.
    pub(super) point_map: Vec<MappedPoint<'a>>,
    /// Whether slot 8 selects a record that is not a decoded point map.
    pub(super) point_map_native: bool,
}

/// The native condition of an admitted section; `None` is the free condition.
fn native_condition(value: u16, interior: bool) -> Option<SectionCondition> {
    match value {
        1 if interior => None,
        1 => Some(SectionCondition::Native(cadmpeg_core::nonblank_literal!(
            "inventor:loft-section-condition:1",
        ))),
        2 => Some(SectionCondition::Native(cadmpeg_core::nonblank_literal!(
            "inventor:loft-section-condition:2",
        ))),
        _ => None,
    }
}

/// The retained operands of a loft whose construction controls differ from the
/// positional two-section form. The section list may hold two or more distinct
/// sections in list order, the part operation may cut, slot 9 may close the
/// loop, slot 7 may hold guide rails or the centre line, slot 8 may select a
/// mapped-point record, and a section condition may be non-free. Slot 10 value
/// 2 and non-null slots 11 and 12 keep the loft native.
pub(super) fn loft_sections<'a>(
    source: &PmDcFeature,
    property: impl Fn(u32) -> Option<&'a PmDcFeatureProperty>,
) -> Option<PartialLoft<'a>> {
    fn resolve<'a>(
        source: &PmDcFeature,
        property: &impl Fn(u32) -> Option<&'a PmDcFeatureProperty>,
        reference: crate::pmdc::PmDcReference,
    ) -> Option<&'a PmDcFeatureProperty> {
        if !reference.qualified() {
            return None;
        }
        let record = property(reference.record_ordinal()?)?;
        (record.identity.segment_token == source.identity.segment_token
            && record.save_version_major == source.save_version_major())
        .then_some(record)
    }

    fn section_list<'a>(
        source: &PmDcFeature,
        property: &impl Fn(u32) -> Option<&'a PmDcFeatureProperty>,
        reference: crate::pmdc::PmDcReference,
    ) -> Option<&'a [crate::pmdc::PmDcReference]> {
        let record = resolve(source, property, reference)?;
        let PmDcFeaturePropertyKind::References {
            family: PmDcFeatureReferenceFamily::LoftSections,
            items,
        } = &record.kind
        else {
            return None;
        };
        Some(items.references())
    }

    /// Admits one loft-section record and states its condition enumeration
    /// value.
    fn admit<'a>(
        source: &PmDcFeature,
        property: &impl Fn(u32) -> Option<&'a PmDcFeatureProperty>,
        record: &'a PmDcFeatureProperty,
    ) -> Option<u16> {
        if record.identity.type_id.as_str()
            != crate::pmdc::type_id_string(crate::feature::loft_sweep::SECTION_TYPE)
        {
            return None;
        }
        let PmDcFeaturePropertyKind::LoftSection {
            entity_link,
            value: 0,
            condition,
            parameters,
            map_value: 0,
            source_value,
            option,
        } = record.kind
        else {
            return None;
        };
        if entity_link.index() == 0
            || (source_value != 1 && source_value != record.header.source_index)
            || parameters
                .iter()
                .any(|reference| !reference.qualified() || reference.index() == 0)
        {
            return None;
        }
        let condition_record = resolve(source, property, condition)?;
        if condition_record.identity.type_id.as_str()
            != crate::pmdc::type_id_string(crate::feature::loft_sweep::SECTION_CONDITION_TYPE)
        {
            return None;
        }
        let PmDcFeaturePropertyKind::Enumeration {
            family: PmDcFeatureEnumFamily::Auxiliary,
            type_value: 2,
            value: condition,
        } = condition_record.kind
        else {
            return None;
        };
        if condition > 2 {
            return None;
        }
        if option.index() != 0 {
            let option_record = resolve(source, property, option)?;
            if !matches!(
                option_record.kind,
                PmDcFeaturePropertyKind::Boolean { value: false, .. }
            ) {
                return None;
            }
        }
        Some(condition)
    }

    let slots = source.properties.references();
    if source.properties.marker() != 2
        || slots.len() != 14
        || slots.iter().enumerate().any(|(slot, reference)| {
            reference.index() != 0 && ![0, 1, 2, 7, 8, 9, 10, 13].contains(&slot)
        })
    {
        return None;
    }
    if !matches!(
        resolve(source, &property, slots[2])?.kind,
        PmDcFeaturePropertyKind::Boolean { value: false, .. }
    ) {
        return None;
    }
    let PmDcFeaturePropertyKind::Boolean { value: closed, .. } =
        resolve(source, &property, slots[9])?.kind
    else {
        return None;
    };
    let mode_record = resolve(source, &property, slots[10])?;
    if mode_record.identity.type_id.as_str()
        != crate::pmdc::type_id_string(crate::feature::loft_sweep::LOFT_MODE_TYPE)
    {
        return None;
    }
    let PmDcFeaturePropertyKind::Enumeration {
        family: PmDcFeatureEnumFamily::Auxiliary,
        type_value: 2,
        value: mode,
    } = mode_record.kind
    else {
        return None;
    };
    if mode > 1 {
        return None;
    }
    let boolean = match resolve(source, &property, slots[1])?.kind {
        PmDcFeaturePropertyKind::Enumeration {
            family: PmDcFeatureEnumFamily::PartOperation,
            type_value: 5,
            value: 1,
        } => Boolean::NewBody,
        PmDcFeaturePropertyKind::Enumeration {
            family: PmDcFeatureEnumFamily::PartOperation,
            type_value: 5,
            value: 2,
        } => Boolean::Apply {
            op: BooleanOp::Cut,
            targets: Some(Targets::unread(Anchor::Input)),
        },
        PmDcFeaturePropertyKind::Enumeration {
            family: PmDcFeatureEnumFamily::PartOperation,
            type_value: 5,
            value: 3,
        } => Boolean::Apply {
            op: BooleanOp::Join,
            targets: Some(Targets::unread(Anchor::Input)),
        },
        _ => return None,
    };
    if !matches!(&resolve(source, &property, slots[13])?.kind, PmDcFeaturePropertyKind::References { family: PmDcFeatureReferenceFamily::ObjectCollection, items } if items.marker() == 2 && items.references().len() == 1 && items.references()[0].index() != 0)
    {
        return None;
    }
    let members = section_list(source, &property, slots[0])?;
    if members.len() < 2 {
        return None;
    }
    let mut seen = std::collections::HashSet::new();
    if members
        .iter()
        .any(|reference| !seen.insert(reference.index()))
    {
        return None;
    }
    let mut sections = Vec::with_capacity(members.len());
    let mut conditions = Vec::with_capacity(members.len());
    let mut interior_condition_assumed = false;
    for (index, member) in members.iter().enumerate() {
        let record = resolve(source, &property, *member)?;
        let condition = admit(source, &property, record)?;
        let interior = index != 0 && index + 1 != members.len();
        interior_condition_assumed |= interior && condition == 1;
        conditions.push(native_condition(condition, interior));
        sections.push(record);
    }
    let mut rails = Vec::new();
    let mut centerline = None;
    if slots[7].index() != 0 {
        let auxiliary = section_list(source, &property, slots[7])?;
        if auxiliary.is_empty() {
            return None;
        }
        let mut records = Vec::with_capacity(auxiliary.len());
        for member in auxiliary {
            let record = resolve(source, &property, *member)?;
            admit(source, &property, record)?;
            records.push(record);
        }
        match mode {
            0 => rails = records,
            1 => {
                if records.len() != 1 {
                    return None;
                }
                centerline = records.pop();
            }
            _ => return None,
        }
    } else if mode == 1 {
        return None;
    }
    let mut point_map = Vec::new();
    let mut point_map_native = false;
    if slots[8].index() != 0 {
        match resolve(source, &property, slots[8]) {
            Some(record) => match &record.kind {
                PmDcFeaturePropertyKind::References {
                    family: PmDcFeatureReferenceFamily::MappedPoints,
                    items,
                } => {
                    // Any member failure keeps the whole operand native; no
                    // partial point map is presented.
                    let mut decoded = Vec::new();
                    let mut failed = false;
                    for member in items.references() {
                        let Some(member_record) = resolve(source, &property, *member) else {
                            failed = true;
                            break;
                        };
                        let endpoint = match &member_record.kind {
                            PmDcFeaturePropertyKind::MappedPoint { endpoint, .. }
                                if endpoint.get() == 0.0 || endpoint.get() == 1.0 =>
                            {
                                *endpoint
                            }
                            _ => {
                                failed = true;
                                break;
                            }
                        };
                        decoded.push(MappedPoint {
                            record: member_record,
                            endpoint,
                        });
                    }
                    if failed {
                        point_map_native = true;
                    } else {
                        point_map = decoded;
                    }
                }
                _ => point_map_native = true,
            },
            None => point_map_native = true,
        }
    }
    Some(PartialLoft {
        sections,
        conditions,
        interior_condition_assumed,
        boolean,
        rails,
        centerline,
        closed,
        point_map,
        point_map_native,
    })
}

#[cfg(test)]
mod tests;
