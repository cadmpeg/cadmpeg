// SPDX-License-Identifier: Apache-2.0
//! Positional solid-loft operand admission.

use crate::design::ParameterValue;
use crate::feature::operation::BodyBoolean;

use crate::design::PmDcParameter;
use crate::feature::history_views::StateLimit;
use crate::feature::{
    PmDcFeature, PmDcFeatureProperty, PmDcFeaturePropertyKind, PmDcFeatureReferenceFamily,
};
use crate::pmdc::{type_id_string, PmDcReference};

use super::projection::zero_control;
use super::{
    FACE_LOOP_GROUP_TYPE, FACE_LOOP_PARTICIPANT_TYPE, LOFT_MODE_TYPE, SECTION_CONDITION_TYPE,
    SECTION_TYPE,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NativeReason {
    Controls,
    Slot(usize),
    ResultCollection,
    SectionList,
    SectionRecord,
    SectionCondition,
    SectionOption,
    SectionParameters,
    Profile,
    ResultTopology,
    ResultStateBounded(StateLimit),
    ResultStateFailed,
    ResultJoin,
    ResultIdentity,
}

impl NativeReason {
    pub(crate) fn note(self) -> cadmpeg_ir::report::loss::LossNote {
        self.note_for("solid")
    }

    pub(crate) fn note_for(self, kind: &str) -> cadmpeg_ir::report::loss::LossNote {
        use crate::loss::InventorLossCode;
        let code = match self {
            Self::SectionParameters => InventorLossCode::FeatureLoftSectionScalarsNative,
            Self::Controls
            | Self::Slot(_)
            | Self::SectionList
            | Self::SectionRecord
            | Self::SectionCondition
            | Self::SectionOption => InventorLossCode::FeatureLoftOperandsNative,
            Self::ResultTopology
            | Self::ResultStateBounded(_)
            | Self::ResultStateFailed
            | Self::ResultJoin => InventorLossCode::FeatureLoftResultOperandsNative,
            Self::ResultCollection | Self::Profile | Self::ResultIdentity => {
                InventorLossCode::FeatureLoftControlsUnresolved
            }
        };
        let reason = match self {
            Self::Controls => "construction controls differ from the positional two-section form".to_owned(),
            Self::Slot(slot) => format!("property slot {slot} differs from the positional operand pattern"),
            Self::ResultCollection => "result collection does not contain one body".to_owned(),
            Self::SectionList => "ordered section list does not contain two distinct sections".to_owned(),
            Self::SectionRecord => "section selection has unresolved scalar or link controls".to_owned(),
            Self::SectionCondition => "section condition is not the positional form".to_owned(),
            Self::SectionOption => "section option is not null or false".to_owned(),
            Self::SectionParameters => "section scalar operands differ from zero dimensionless and right-angle nominal and model values".to_owned(),
            Self::Profile => "section selection does not resolve to one consumed planar profile".to_owned(),
            Self::ResultTopology => "complete generator-owned result does not prove ordered positional loft construction".to_owned(),
            Self::ResultStateFailed => "history state of the loft does not decode".to_owned(),
            Self::ResultJoin => "joined result body does not merge with a body of the preceding history state".to_owned(),
            Self::ResultStateBounded(StateLimit::Work) => "history state of the loft passed the local work cap of state views".to_owned(),
            Self::ResultStateBounded(limit) => format!("history state of the loft reached {limit}"),
            Self::ResultIdentity => "result body identity does not resolve".to_owned(),
        };
        code.note(format!(
            "Inventor {kind} loft construction operands remain native: {reason}."
        ))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct AdmittedSection {
    pub(crate) record: PmDcReference,
    pub(crate) entity_link: PmDcReference,
    pub(crate) source_index: u32,
    pub(crate) source_value: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Form {
    /// Part operation value 1 or 3; slot 13 holds one result body.
    Solid,
    /// Part operation value 5; slot 6 holds the result surface-body wrapper.
    Surface,
}

impl Form {
    fn result_slot(self) -> usize {
        match self {
            Self::Solid => 13,
            Self::Surface => 6,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct FaceLoopSections {
    pub(crate) sketch: AdmittedSection,
    pub(crate) face_loop: AdmittedSection,
    pub(crate) sketch_first: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SolidSections {
    Sketches([PmDcReference; 2]),
    FaceLoop(FaceLoopSections),
}

pub(crate) fn sections<'a>(
    source: &PmDcFeature,
    property: impl Fn(PmDcReference) -> Option<&'a PmDcFeatureProperty>,
    parameter: impl Fn(PmDcReference) -> Option<(&'a PmDcParameter, &'a ParameterValue)>,
) -> Result<(SolidSections, BodyBoolean), NativeReason> {
    let ([first, last], op) = admit(source, Form::Solid, property, parameter)?;
    if first.source_value == 1 && last.source_value == 1 {
        return Ok((
            SolidSections::Sketches([first.entity_link, last.entity_link]),
            op,
        ));
    }
    Ok((SolidSections::FaceLoop(pair_face_loop(first, last)?), op))
}

pub(crate) fn surface_sections<'a>(
    source: &PmDcFeature,
    property: impl Fn(PmDcReference) -> Option<&'a PmDcFeatureProperty>,
    parameter: impl Fn(PmDcReference) -> Option<(&'a PmDcParameter, &'a ParameterValue)>,
) -> Result<FaceLoopSections, NativeReason> {
    let ([first, last], _) = admit(source, Form::Surface, property, parameter)?;
    pair_face_loop(first, last)
}

fn pair_face_loop(
    first: AdmittedSection,
    last: AdmittedSection,
) -> Result<FaceLoopSections, NativeReason> {
    let is_loop = |section: &AdmittedSection| section.source_value == section.source_index;
    let is_sketch = |section: &AdmittedSection| section.source_value == 1 && !is_loop(section);
    if is_sketch(&first) && is_loop(&last) {
        Ok(FaceLoopSections {
            sketch: first,
            face_loop: last,
            sketch_first: true,
        })
    } else if is_loop(&first) && is_sketch(&last) {
        Ok(FaceLoopSections {
            sketch: last,
            face_loop: first,
            sketch_first: false,
        })
    } else {
        Err(NativeReason::SectionRecord)
    }
}

const SURFACE_LOFT_OPERATION: u16 = 5;

fn admit<'a>(
    source: &PmDcFeature,
    form: Form,
    property: impl Fn(PmDcReference) -> Option<&'a PmDcFeatureProperty>,
    parameter: impl Fn(PmDcReference) -> Option<(&'a PmDcParameter, &'a ParameterValue)>,
) -> Result<([AdmittedSection; 2], BodyBoolean), NativeReason> {
    let slots = source.properties.references();
    let result_slot = form.result_slot();
    if slots.len() != 14
        || source.properties.marker() != 2
        || slots.iter().enumerate().any(|(slot, reference)| {
            reference.index() != 0 && ![0, 1, 2, 9, 10, result_slot].contains(&slot)
        })
    {
        return Err(NativeReason::Controls);
    }
    let code = property(slots[1])
        .and_then(PmDcFeatureProperty::part_operation)
        .ok_or(NativeReason::Slot(1))?;
    let op = match (form, BodyBoolean::from_code(code)) {
        (Form::Solid, Some(op @ (BodyBoolean::NewBody | BodyBoolean::Join))) => op,
        (Form::Surface, None) if code == SURFACE_LOFT_OPERATION => BodyBoolean::NewBody,
        _ => return Err(NativeReason::Slot(1)),
    };
    for slot in [2, 9] {
        if !matches!(
            property(slots[slot]).ok_or(NativeReason::Slot(slot))?.kind,
            PmDcFeaturePropertyKind::Boolean { value: false, .. }
        ) {
            return Err(NativeReason::Slot(slot));
        }
    }
    if !zero_control(
        property(slots[10]).ok_or(NativeReason::Slot(10))?,
        LOFT_MODE_TYPE,
        2,
    ) {
        return Err(NativeReason::Slot(10));
    }
    match form {
        Form::Solid => {
            property(slots[13])
                .and_then(PmDcFeatureProperty::sole_result)
                .ok_or(NativeReason::ResultCollection)?;
        }
        Form::Surface => {
            if !matches!(
                property(slots[6])
                    .ok_or(NativeReason::ResultCollection)?
                    .kind,
                PmDcFeaturePropertyKind::SurfaceBody { .. }
            ) {
                return Err(NativeReason::ResultCollection);
            }
        }
    }
    let items = property(slots[0])
        .and_then(|list| list.listed(PmDcFeatureReferenceFamily::LoftSections))
        .ok_or(NativeReason::SectionList)?;
    let [first, last] = items.references() else {
        return Err(NativeReason::SectionList);
    };
    if first.index() == last.index() {
        return Err(NativeReason::SectionList);
    }
    let sections = [
        property(*first).ok_or(NativeReason::SectionRecord)?,
        property(*last).ok_or(NativeReason::SectionRecord)?,
    ];
    let mut admitted = [AdmittedSection {
        record: PmDcReference::from_packed(0),
        entity_link: PmDcReference::from_packed(0),
        source_index: 0,
        source_value: 0,
    }; 2];
    for (ordinal, section) in sections.into_iter().enumerate() {
        let read = read_loft_section(section, &property).map_err(|error| match error {
            SectionError::Record => NativeReason::SectionRecord,
            SectionError::Condition => NativeReason::SectionCondition,
            SectionError::Option => NativeReason::SectionOption,
        })?;
        if read.source_index == 1 {
            return Err(NativeReason::SectionRecord);
        }
        if read.condition != 0 {
            return Err(NativeReason::SectionCondition);
        }
        admitted[ordinal] = AdmittedSection {
            record: [*first, *last][ordinal],
            entity_link: read.entity_link,
            source_index: read.source_index,
            source_value: read.source_value,
        };
        let (first, first_value) =
            parameter(read.parameters[0]).ok_or(NativeReason::SectionParameters)?;
        let (second, second_value) =
            parameter(read.parameters[1]).ok_or(NativeReason::SectionParameters)?;
        if first.nominal_value.get() != 0.0
            || first.model_value.get() != 0.0
            || !matches!(first_value, ParameterValue::Real(value) if value.get() == 0.0)
            || second.nominal_value.get() != std::f64::consts::FRAC_PI_2
            || second.model_value.get() != std::f64::consts::FRAC_PI_2
            || !matches!(second_value, ParameterValue::Angle(value) if value.get() == std::f64::consts::FRAC_PI_2)
        {
            return Err(NativeReason::SectionParameters);
        }
    }
    Ok((admitted, op))
}

pub(crate) struct ReadLoftSection {
    pub(crate) entity_link: PmDcReference,
    pub(crate) source_index: u32,
    pub(crate) source_value: u32,
    pub(crate) condition: u16,
    pub(crate) parameters: [PmDcReference; 2],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SectionError {
    Record,
    Condition,
    Option,
}

pub(crate) fn read_loft_section<'a>(
    section: &PmDcFeatureProperty,
    property: impl Fn(PmDcReference) -> Option<&'a PmDcFeatureProperty>,
) -> Result<ReadLoftSection, SectionError> {
    use crate::feature::PmDcFeatureEnumFamily;
    use crate::pmdc::type_id_eq;

    if !type_id_eq(section.identity.type_id.as_str(), SECTION_TYPE) {
        return Err(SectionError::Record);
    }
    let PmDcFeaturePropertyKind::LoftSection {
        entity_link,
        value: 0,
        condition,
        parameters,
        map_value: 0,
        source_value,
        option,
    } = section.kind
    else {
        return Err(SectionError::Record);
    };
    if entity_link.index() == 0
        || (source_value != 1 && source_value != section.header.source_index)
    {
        return Err(SectionError::Record);
    }
    let condition_record = property(condition).ok_or(SectionError::Condition)?;
    if !type_id_eq(
        condition_record.identity.type_id.as_str(),
        SECTION_CONDITION_TYPE,
    ) {
        return Err(SectionError::Condition);
    }
    let PmDcFeaturePropertyKind::Enumeration {
        family: PmDcFeatureEnumFamily::Auxiliary,
        type_value: 2,
        value: condition,
    } = condition_record.kind
    else {
        return Err(SectionError::Condition);
    };
    if option.index() != 0
        && !matches!(
            property(option).ok_or(SectionError::Option)?.kind,
            PmDcFeaturePropertyKind::Boolean { value: false, .. }
        )
    {
        return Err(SectionError::Option);
    }
    Ok(ReadLoftSection {
        entity_link,
        source_index: section.header.source_index,
        source_value,
        condition,
        parameters,
    })
}

pub(crate) fn face_loop_participant<'a, 't>(
    label: &crate::label::PmDcFeatureLabel,
    sketch_ordinal: u32,
    type_at: impl Fn(u32) -> Option<&'t str>,
    property: impl Fn(PmDcReference) -> Option<&'a PmDcFeatureProperty>,
) -> bool {
    let [first, last] = label.participants.references() else {
        return false;
    };
    let others = [first, last]
        .into_iter()
        .filter(|reference| reference.record_ordinal() != Some(sketch_ordinal))
        .collect::<Vec<_>>();
    let [participant_ref] = others.as_slice() else {
        return false;
    };
    let Some(participant_ordinal) = participant_ref.record_ordinal() else {
        return false;
    };
    let participant_type = type_id_string(FACE_LOOP_PARTICIPANT_TYPE);
    let group_type = type_id_string(FACE_LOOP_GROUP_TYPE);
    let face_item_type = type_id_string(crate::pmdc::class_offsets::FACE_ITEM_TYPE);
    let edge_item_type = type_id_string(crate::pmdc::class_offsets::EDGE_ITEM_TYPE);
    if type_at(participant_ordinal) != Some(participant_type.as_str()) {
        return false;
    }
    let Some(participant) = property(**participant_ref) else {
        return false;
    };
    let PmDcFeaturePropertyKind::LoftFaceLoopParticipant {
        face_item,
        edge_items,
        group,
        value: 1,
    } = &participant.kind
    else {
        return false;
    };
    if participant.identity.type_id.as_str() != participant_type
        || face_item.record_ordinal().and_then(&type_at) != Some(face_item_type.as_str())
        || edge_items.references().is_empty()
        || !edge_items.references().iter().all(|reference| {
            reference.record_ordinal().and_then(&type_at) == Some(edge_item_type.as_str())
        })
        || group.record_ordinal().and_then(&type_at) != Some(group_type.as_str())
    {
        return false;
    }
    let Some(group_record) = property(*group) else {
        return false;
    };
    let PmDcFeaturePropertyKind::LoftFaceLoopGroup {
        state: -1,
        items,
        owner,
    } = &group_record.kind
    else {
        return false;
    };
    if group_record.identity.type_id.as_str() != group_type
        || owner.record_ordinal() != Some(participant_ordinal)
    {
        return false;
    }
    let expected = std::iter::once(face_item.record_ordinal())
        .chain(
            edge_items
                .references()
                .iter()
                .copied()
                .map(PmDcReference::record_ordinal),
        )
        .collect::<Vec<_>>();
    let actual = items
        .references()
        .iter()
        .copied()
        .map(PmDcReference::record_ordinal)
        .collect::<Vec<_>>();
    expected.iter().all(Option::is_some) && actual == expected
}

pub(crate) fn wrapper_used_earlier(
    source: &PmDcFeature,
    features: &[PmDcFeature],
    position: impl Fn(&PmDcFeature) -> Option<u64>,
) -> bool {
    let Some(wrapper) = source
        .properties
        .references()
        .get(Form::Surface.result_slot())
        .and_then(|reference| reference.record_ordinal())
    else {
        return true;
    };
    let Some(own) = position(source) else {
        return true;
    };
    features
        .iter()
        .filter(|other| {
            other.identity.segment_token == source.identity.segment_token
                && other.identity.record_ordinal != source.identity.record_ordinal
        })
        .filter(|other| {
            other
                .properties
                .references()
                .iter()
                .any(|reference| reference.record_ordinal() == Some(wrapper))
        })
        .any(|other| position(other).is_none_or(|at| at < own))
}

#[cfg(test)]
mod tests;
