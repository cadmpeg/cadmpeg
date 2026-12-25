// SPDX-License-Identifier: Apache-2.0
//! Split feature property grammars and projection.

use std::collections::HashSet;

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::ids::{FeatureId, SketchEntityId};
use cadmpeg_ir::native::bytes::NativeBytes;

use crate::pmdc::PmDcReference;
use crate::record_identity::RecordTypeId;

use super::motion::BODY_SELECTION_TYPE;
use super::operation::Operation;
use super::result::FeatureResult;
use super::{
    parse_enumeration, parse_property, ClassId, PmDcFeature, PmDcFeatureEnumFamily,
    PmDcFeatureLabel, PmDcFeatureProperty, PmDcFeaturePropertyKind, PmDcFeaturePropertyPayload,
    PmDcFeatureReferenceFamily, ProjectionIndex, PropertyParser, BOUNDARY_PATCH_TYPE, FEATURE_TYPE,
    PROFILE_SELECTION_TYPE, SURFACE_BODY_TYPE,
};

pub(crate) mod face;
pub(crate) mod trim;

pub(crate) const CLASS_ID: ClassId = ClassId(NativeBytes::new([
    0xba, 0xa8, 0x71, 0x83, 0xd3, 0x11, 0x34, 0x7b, 0xc0, 0x00, 0xe3, 0x95, 0x45, 0xdf, 0x72, 0x4f,
]));

/// Slot-0 mode that splits a solid into every resulting side.
const SPLIT_SOLID: u16 = 3;
/// Slot-3 tool value that selects the slot-4 sketch profile selections.
const TOOL_SKETCH: u16 = 1;
/// Slot-3 tool value that selects the slot-5 work plane.
const TOOL_WORK_PLANE: u16 = 2;
/// Slot-3 tool value that selects the slot-8 surface-body wrapper.
const TOOL_SURFACE: u16 = 3;
/// Slot of the solid-split result collection.
const RESULT_SLOT: usize = 9;

pub(crate) const SPLIT_ENUM_TYPE: [u8; 16] = [
    0x19, 0x90, 0xe1, 0xb8, 0xd3, 0x11, 0x46, 0x7b, 0xc0, 0x00, 0xe3, 0x95, 0x45, 0xdf, 0x72, 0x4f,
];
pub(crate) const TOOL_ENUM_TYPE: [u8; 16] = [
    0x17, 0x90, 0xe1, 0xb8, 0xd3, 0x11, 0x46, 0x7b, 0xc0, 0x00, 0xe3, 0x95, 0x45, 0xdf, 0x72, 0x4f,
];
pub(crate) const SPLIT_BOOLEAN_TYPE: [u8; 16] = [
    0x9f, 0x8f, 0x2a, 0x40, 0xd2, 0x11, 0x20, 0xe6, 0x60, 0x00, 0xaa, 0xab, 0xc8, 0x43, 0x3c, 0xb0,
];

pub(crate) fn property_parser(type_id: [u8; 16]) -> Option<PropertyParser> {
    match type_id {
        SPLIT_ENUM_TYPE => Some(parse_split_enum),
        TOOL_ENUM_TYPE => Some(parse_tool_enum),
        SPLIT_BOOLEAN_TYPE => Some(parse_split_boolean),
        _ => None,
    }
}

/// The ten slots of a split with the usual feature record type.
fn slots(source: &PmDcFeature) -> Option<&[PmDcReference; 10]> {
    if source.properties.marker() != 2
        || source.identity.type_id != RecordTypeId::from_bytes(FEATURE_TYPE)
    {
        return None;
    }
    source.properties.references().try_into().ok()
}

/// The operand records of a split, read through qualified references.
struct Operands<R>(R);

impl<'a, R: Fn(u32) -> Option<&'a PmDcFeatureProperty>> Operands<R> {
    /// The record a qualified `reference` names, when it has `type_id`.
    fn record(
        &self,
        reference: PmDcReference,
        type_id: [u8; 16],
    ) -> Option<&'a PmDcFeatureProperty> {
        if !reference.qualified() {
            return None;
        }
        let property = (self.0)(reference.index())?;
        (property.identity.type_id == RecordTypeId::from_bytes(type_id)).then_some(property)
    }

    /// The value of an auxiliary enumeration that states `expected_type`.
    fn enumeration(
        &self,
        reference: PmDcReference,
        type_id: [u8; 16],
        expected_type: i16,
    ) -> Option<u16> {
        match self.record(reference, type_id)?.kind {
            PmDcFeaturePropertyKind::Enumeration {
                family: PmDcFeatureEnumFamily::Auxiliary,
                type_value,
                value,
            } if type_value == expected_type => Some(value),
            _ => None,
        }
    }

    /// The value of a Boolean with no name and a zero name value.
    fn unnamed_boolean(&self, reference: PmDcReference, type_id: [u8; 16]) -> Option<bool> {
        match &self.record(reference, type_id)?.kind {
            PmDcFeaturePropertyKind::Boolean {
                name,
                name_value: 0,
                value,
            } if name.is_empty() => Some(*value),
            _ => None,
        }
    }

    /// The entries of a type-2 reference list of `expected` family.
    fn references(
        &self,
        reference: PmDcReference,
        type_id: [u8; 16],
        expected: PmDcFeatureReferenceFamily,
    ) -> Option<&'a [PmDcReference]> {
        match &self.record(reference, type_id)?.kind {
            PmDcFeaturePropertyKind::References { family, items }
                if *family == expected && items.marker() == 2 =>
            {
                Some(items.references())
            }
            _ => None,
        }
    }

    /// The one entry of the body selection in the target slot.
    fn target(&self, inputs: PmDcReference) -> Option<PmDcReference> {
        match self.references(
            inputs,
            BODY_SELECTION_TYPE,
            PmDcFeatureReferenceFamily::BodySelection,
        )? {
            [target] => Some(*target),
            _ => None,
        }
    }

    /// The id of a surface-body wrapper that names a body without a qualifier.
    fn body(&self, reference: PmDcReference) -> Option<String> {
        let property = self.record(reference, SURFACE_BODY_TYPE)?;
        match property.kind {
            PmDcFeaturePropertyKind::SurfaceBody { body }
                if body.index() != 0 && !body.qualified() =>
            {
                Some(property.id())
            }
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NativeReason {
    Slots,
    Mode(u16),
    Control(usize),
    Selection(usize),
    Tool,
    Result,
}

impl NativeReason {
    fn note(self) -> cadmpeg_ir::report::loss::LossNote {
        let reason = match self {
            Self::Slots => "property vector is not the ten-slot type-2 form".to_owned(),
            Self::Mode(value) => {
                format!("operation mode {value} has unresolved construction operands")
            }
            Self::Control(slot) => format!("slot {slot} differs from the solid-split control form"),
            Self::Selection(slot) => format!("slot {slot} has unresolved selection operands"),
            Self::Tool => "tool identity, frame, or history position is unresolved".to_owned(),
            Self::Result => "result-body topology is unresolved".to_owned(),
        };
        let code = match self {
            Self::Mode(1) => crate::loss::InventorLossCode::FeatureSplitModeOneNative,
            Self::Mode(2) => crate::loss::InventorLossCode::FeatureSplitModeTwoNative,
            _ => crate::loss::InventorLossCode::FeatureSplitOperandsNative,
        };
        code.note(format!("Retained Inventor Split natively: {reason}."))
    }
}

/// The operation of a split feature in one of the decoded operand forms.
pub(crate) fn noted<'a>(
    source: &PmDcFeature,
    resolve: impl Fn(u32) -> Option<&'a PmDcFeatureProperty>,
    plane: impl Fn(u32) -> Option<FeatureId>,
    sketch: impl Fn(&[PmDcReference]) -> Option<Vec<SketchEntityId>>,
) -> Result<Operation, NativeReason> {
    if source.properties.marker() != 2 {
        return Err(NativeReason::Slots);
    }
    let [mode, solid_control, unused, tool_kind, patches, work_plane, side_control, inputs, surface, results] =
        source.properties.references()
    else {
        return Err(NativeReason::Slots);
    };
    let enumeration =
        |reference: &PmDcReference, type_value: i16| match resolve(reference.index())?.kind {
            PmDcFeaturePropertyKind::Enumeration {
                family: PmDcFeatureEnumFamily::Auxiliary,
                type_value: actual,
                value,
            } if actual == type_value => Some(value),
            _ => None,
        };
    let mode = enumeration(mode, 3).ok_or(NativeReason::Control(0))?;
    if mode == 1 {
        return trim::definition(source, &resolve, &plane, &sketch).ok_or(NativeReason::Mode(1));
    }
    if mode == 2 {
        return face::definition(source, &resolve, &plane, &sketch).ok_or(NativeReason::Mode(2));
    }
    if mode != SPLIT_SOLID {
        return Err(NativeReason::Mode(mode));
    }
    if !matches!(
        resolve(solid_control.index()).map(|property| &property.kind),
        Some(PmDcFeaturePropertyKind::Boolean { value: false, .. })
    ) {
        return Err(NativeReason::Control(1));
    }
    if unused.index() != 0 {
        return Err(NativeReason::Control(2));
    }
    if !matches!(
        resolve(side_control.index()).map(|property| &property.kind),
        Some(PmDcFeaturePropertyKind::Boolean { .. })
    ) {
        return Err(NativeReason::Control(6));
    }
    let tool_value = enumeration(tool_kind, 4);
    let PmDcFeaturePropertyKind::References {
        family: PmDcFeatureReferenceFamily::BoundaryPatch,
        items: patch_items,
    } = &resolve(patches.index())
        .ok_or(NativeReason::Selection(4))?
        .kind
    else {
        return Err(NativeReason::Selection(4));
    };
    if !patch_items.references().is_empty() && tool_value != Some(TOOL_SKETCH) {
        return Err(NativeReason::Selection(4));
    }
    let body = |reference: PmDcReference| {
        let property = resolve(reference.index())?;
        matches!(property.kind, PmDcFeaturePropertyKind::SurfaceBody { .. }).then(|| property.id())
    };
    let PmDcFeaturePropertyKind::References {
        family: PmDcFeatureReferenceFamily::BodySelection,
        items: targets,
    } = &resolve(inputs.index())
        .ok_or(NativeReason::Selection(7))?
        .kind
    else {
        return Err(NativeReason::Selection(7));
    };
    let [target] = targets.references() else {
        return Err(NativeReason::Selection(7));
    };
    let target = body(*target).ok_or(NativeReason::Selection(7))?;
    let PmDcFeaturePropertyKind::References {
        family: PmDcFeatureReferenceFamily::ObjectCollection,
        items: outputs,
    } = &resolve(results.index())
        .ok_or(NativeReason::Selection(9))?
        .kind
    else {
        return Err(NativeReason::Selection(9));
    };
    if outputs.references().len() < 2 {
        return Err(NativeReason::Selection(9));
    }
    let mut distinct = HashSet::new();
    for output in outputs.references() {
        if !distinct.insert(body(*output).ok_or(NativeReason::Selection(9))?) {
            return Err(NativeReason::Selection(9));
        }
    }
    let tool = match tool_value.ok_or(NativeReason::Control(3))? {
        TOOL_SKETCH
            if !work_plane.qualified()
                && work_plane.index() == 0
                && !surface.qualified()
                && surface.index() == 0 =>
        {
            let (native, curves) =
                sketch_selection(*patches, &resolve, &sketch).ok_or(NativeReason::Selection(4))?;
            super::operation::SplitTool::Sketch { native, curves }
        }
        TOOL_WORK_PLANE if surface.index() == 0 => super::operation::SplitTool::Plane {
            plane: plane(work_plane.record_ordinal().ok_or(NativeReason::Tool)?)
                .ok_or(NativeReason::Tool)?,
        },
        TOOL_SURFACE if work_plane.index() == 0 => {
            let surface = body(*surface).ok_or(NativeReason::Tool)?;
            if surface == target {
                return Err(NativeReason::Tool);
            }
            super::operation::SplitTool::Surface { native: surface }
        }
        _ => return Err(NativeReason::Tool),
    };
    Ok(Operation::SplitBody {
        extend: None,
        targets: super::maps::BodyOperand::one(target),
        tool,
    })
}

/// The sketch tool that the slot-4 boundary patch selects: its record id and
/// the sketch curves of its distinct profile selections.
fn sketch_selection<'a>(
    patches: PmDcReference,
    resolve: impl Fn(u32) -> Option<&'a PmDcFeatureProperty>,
    sketch: impl Fn(&[PmDcReference]) -> Option<Vec<SketchEntityId>>,
) -> Option<(String, Vec<SketchEntityId>)> {
    let records = Operands(resolve);
    let items = records.references(
        patches,
        BOUNDARY_PATCH_TYPE,
        PmDcFeatureReferenceFamily::BoundaryPatch,
    )?;
    if items.is_empty() {
        return None;
    }
    let mut distinct = HashSet::new();
    let mut links = Vec::with_capacity(items.len());
    for reference in items {
        if !distinct.insert(reference.index()) {
            return None;
        }
        let PmDcFeaturePropertyKind::ProfileSelection {
            entity_link,
            value: 0,
        } = records.record(*reference, PROFILE_SELECTION_TYPE)?.kind
        else {
            return None;
        };
        if !entity_link.qualified() || entity_link.index() == 0 {
            return None;
        }
        links.push(entity_link);
    }
    let native = records.record(patches, BOUNDARY_PATCH_TYPE)?.id();
    Some((native, sketch(&links)?))
}

pub(crate) fn output_slot(operation: &Operation) -> usize {
    if matches!(
        operation,
        Operation::SplitFace { .. }
            | Operation::Trim { .. }
            | Operation::TrimAtPlane { .. }
            | Operation::TrimAtSketch { .. }
    ) {
        7
    } else {
        RESULT_SLOT
    }
}

/// The datum-plane feature of a work plane whose frame admits and whose
/// history position precedes the split at `split`.
fn plane_feature(
    token: &str,
    ordinal: u32,
    split: u32,
    index: &ProjectionIndex<'_>,
    history: &super::history::History,
) -> Option<FeatureId> {
    let record = index.work_planes.get(&(token, ordinal))?.as_ref()?;
    let placement = history.placement(ordinal)?;
    if placement.kind != super::history::HistoryNodeKind::WorkPlane
        || placement.ordinal >= history.placement(split)?.ordinal
    {
        return None;
    }
    super::work_plane::frame(record)?;
    super::history_feature_id(&record.identity).ok()
}

fn sketch_curves(
    token: &str,
    split: u32,
    label: Option<&PmDcFeatureLabel>,
    links: &[PmDcReference],
    index: &ProjectionIndex<'_>,
    history: &super::history::History,
) -> Option<Vec<SketchEntityId>> {
    let label = label?;
    if label.participants.marker() != 2 {
        return None;
    }
    let [sketch_ref] = label.participants.references() else {
        return None;
    };
    if !sketch_ref.qualified() {
        return None;
    }
    let sketch_ordinal = sketch_ref.record_ordinal()?;
    let placement = history.placement(sketch_ordinal)?;
    if placement.kind != super::history::HistoryNodeKind::Sketch
        || placement.ordinal >= history.placement(split)?.ordinal
    {
        return None;
    }
    let raw = index.sketches.get(&(token, sketch_ordinal))?.as_ref()?;
    let sketch_id = index.sketch_ids.get(raw.id().as_str())?;
    let neutral = index.sketches_by_id.get(sketch_id.as_str())?;
    let link_ordinals = links
        .iter()
        .map(|reference| reference.record_ordinal())
        .collect::<Option<Vec<_>>>()?;
    index
        .profiles
        .named_wire_curves(token, sketch_ordinal, neutral, &link_ordinals)
}

pub(super) fn project(
    ctx: &DecodeContext<'_>,
    source: &PmDcFeature,
    label: Option<&PmDcFeatureLabel>,
    index: &ProjectionIndex<'_>,
    history: &super::history::History,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Option<Result<FeatureResult, CodecError>> {
    let token = source.identity.segment_token.as_str();
    let operation = match noted(
        source,
        |reference| super::resolve_property(token, reference, index),
        |ordinal| {
            plane_feature(
                token,
                ordinal,
                source.identity.record_ordinal,
                index,
                history,
            )
        },
        |links| {
            sketch_curves(
                token,
                source.identity.record_ordinal,
                label,
                links,
                index,
                history,
            )
        },
    ) {
        Ok(operation) => operation,
        Err(reason) => {
            losses.push(reason.note());
            return None;
        }
    };
    let slot = output_slot(&operation);
    let result = if slot == 7 {
        super::slot_property(source, slot, index).and_then(|collection| {
            let PmDcFeaturePropertyKind::References {
                family: PmDcFeatureReferenceFamily::BodySelection,
                items,
            } = &collection.kind
            else {
                return None;
            };
            super::feature_result_members(ctx, &source.identity, collection, items, index)
        })
    } else {
        super::feature_result(ctx, source, slot, index)
    };
    let Some(result) = result else {
        losses.push(NativeReason::Result.note());
        return None;
    };
    let result = match result {
        Ok(result) => result,
        Err(error) => return Some(Err(error)),
    };
    if let Err(error) = ctx.charge_entities(1, "project Inventor feature") {
        return Some(Err(error));
    }
    charge_assumptions(source, &operation, index, losses);
    index.note_operation(&source.id(), operation);
    Some(Ok(result))
}

/// The losses of an admitted split: each assumed reading and each operand that
/// stays native.
fn charge_assumptions(
    source: &PmDcFeature,
    operation: &Operation,
    index: &ProjectionIndex<'_>,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) {
    use crate::loss::InventorLossCode as Code;
    const SKETCH_TOOL: &str =
        "Read the Split sketch tool as the selected curves projected along the sketch normal.";
    let mut charge = |code: Code, message: &str| losses.push(code.note(message));
    match operation {
        Operation::SplitFace { .. } => {
            if face::controls_assumed(source) {
                charge(
                    Code::FeatureSplitFaceControlsAssumed,
                    "Applied the segment-major-19 Split face-control reading: retain every resulting face region.",
                );
            }
            if face::count_assumed(source, index) {
                charge(
                    Code::FeatureSplitFaceCountAssumed,
                    "Read every face item of the Split face collection as a selected face.",
                );
            }
            charge(
                Code::FeatureSplitFaceSelectionNative,
                "Retained Split target faces as a native collection with historical face selectors.",
            );
        }
        Operation::Trim { .. } => {
            if trim::version_assumed(source) {
                charge(
                    Code::FeatureSplitTrimVersionAssumed,
                    "Applied the segment-major-19 Split surface-trim form to another segment major version.",
                );
            }
            charge(
                Code::FeatureSplitTrimSideAssumed,
                "Read the Split surface-trim side Boolean against the oriented normal of the surface tool.",
            );
        }
        Operation::TrimAtSketch { .. } => {
            charge(Code::FeatureSplitSketchToolAssumed, SKETCH_TOOL);
            charge(
                Code::FeatureSplitTrimSideNative,
                "Retained the Split sketch-trim kept side natively.",
            );
        }
        Operation::SplitBody { tool, .. } => {
            if matches!(tool, super::operation::SplitTool::Sketch { .. }) {
                charge(Code::FeatureSplitSketchToolAssumed, SKETCH_TOOL);
            }
            if super::references(
                source,
                RESULT_SLOT,
                PmDcFeatureReferenceFamily::ObjectCollection,
                index,
            )
            .is_some_and(|results| results.references().len() > 2)
            {
                charge(
                    Code::FeatureSplitResultCountAssumed,
                    "Read more than two Split result bodies as the pieces of one solid split.",
                );
            }
        }
        _ => {}
    }
}

fn parse_split_boolean(
    _: &DecodeContext<'_>,
    source: View<'_>,
    version: u8,
) -> Result<PmDcFeaturePropertyPayload, CodecError> {
    parse_property(source, version, "split Boolean", |cursor| {
        // Segment major versions with class-offset words store no name and no
        // name value.
        let name_value = if crate::pmdc::class_offsets::stores_class_offsets(version) {
            0
        } else {
            let name_count = cursor.u32("split Boolean name count")?;
            let name_value = cursor.u32("split Boolean name value")?;
            if name_count != 0 || name_value != 0 {
                return Err(CodecError::malformed(
                    "Inventor PmDc split Boolean requires an empty name and zero name value",
                ));
            }
            name_value
        };
        let raw = cursor.u8("split Boolean value")?;
        if raw > 1 {
            return Err(CodecError::malformed(format_args!(
                "Inventor PmDc split Boolean value is {raw}"
            )));
        }
        Ok(PmDcFeaturePropertyKind::Boolean {
            name: String::new(),
            name_value,
            value: raw != 0,
        })
    })
}

fn parse_split_enum(
    _: &DecodeContext<'_>,
    source: View<'_>,
    version: u8,
) -> Result<PmDcFeaturePropertyPayload, CodecError> {
    checked_enumeration(source, version, 3)
}

fn parse_tool_enum(
    _: &DecodeContext<'_>,
    source: View<'_>,
    version: u8,
) -> Result<PmDcFeaturePropertyPayload, CodecError> {
    checked_enumeration(source, version, 4)
}

fn checked_enumeration(
    source: View<'_>,
    version: u8,
    expected: i16,
) -> Result<PmDcFeaturePropertyPayload, CodecError> {
    let property = parse_enumeration(source, version, PmDcFeatureEnumFamily::Auxiliary)?;
    if !matches!(
        property.kind,
        PmDcFeaturePropertyKind::Enumeration { type_value, .. } if type_value == expected
    ) {
        return Err(CodecError::malformed(format_args!(
            "Inventor PmDc split enumeration requires type value {expected}"
        )));
    }
    Ok(property)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::{SPLIT_BOOLEAN_TYPE, SPLIT_ENUM_TYPE, TOOL_ENUM_TYPE};
    use crate::feature::tests::reference;
    use crate::feature::{
        feature_property_parser, PmDcFeatureEnumFamily, PmDcFeaturePropertyKind,
        PmDcFeaturePropertyPayload,
    };
    use crate::feature::{PmDcFeature, PmDcFeatureProperty};
    use crate::pmdc::PmDcReference;
    use crate::record_identity::RecordTypeId;
    use crate::test_support::split::set_slot;
    use crate::test_support::test_fixtures::{parse, stamped_content};
    use cadmpeg_core::serde_erase::json;
    use cadmpeg_core::CodecError;

    /// The record that the one-based `index` names among `properties`.
    pub(super) fn property_by_index<'a>(
        properties: &'a [crate::feature::PmDcFeatureProperty],
    ) -> impl Fn(u32) -> Option<&'a crate::feature::PmDcFeatureProperty> {
        move |index| {
            properties
                .iter()
                .find(|property| property.identity.record_ordinal + 1 == index)
        }
    }

    /// Asserts that `refuses` holds for the record of `fixture` after a change
    /// of one slot index, one slot qualifier, the type of the property at one
    /// of `positions`, or the record type.
    #[track_caller]
    pub(super) fn assert_checks_slots_and_types(
        fixture: impl Fn() -> (PmDcFeature, Vec<PmDcFeatureProperty>),
        refuses: impl Fn(&PmDcFeature, &[PmDcFeatureProperty]) -> bool,
        positions: &[usize],
    ) {
        for slot in 0..10 {
            let (mut source, properties) = fixture();
            let old = source.properties.references()[slot];
            let replacement = if old.index() == 0 {
                reference(62)
            } else {
                reference(0)
            };
            set_slot(&mut source, slot, replacement);
            assert!(refuses(&source, &properties), "slot {slot}");
            let (mut source, properties) = fixture();
            let old = source.properties.references()[slot];
            set_slot(
                &mut source,
                slot,
                PmDcReference::new(old.index(), !old.qualified()).expect("reference"),
            );
            assert!(refuses(&source, &properties), "qualifier {slot}");
        }
        for &position in positions {
            let (source, mut properties) = fixture();
            properties[position].identity.type_id = RecordTypeId::from_bytes([0; 16]);
            assert!(refuses(&source, &properties), "type {position}");
        }
        let (mut source, properties) = fixture();
        source.identity.type_id = RecordTypeId::from_bytes([0; 16]);
        assert!(refuses(&source, &properties));
    }

    fn enumeration(version: u8, type_value: i16, value: u16) -> Vec<u8> {
        let mut bytes = stamped_content(9, version, 7);
        bytes.extend_from_slice(&type_value.to_le_bytes());
        bytes.extend_from_slice(&value.to_le_bytes());
        bytes
    }

    #[test]
    fn split_enumerations_keep_values_and_versioned_headers() {
        for version in [15, 16, 17, 18, 19, 20, 21, 22, 23, 25, 28, 29, 30, 31] {
            for (record_type, type_value) in [(SPLIT_ENUM_TYPE, 3), (TOOL_ENUM_TYPE, 4)] {
                let parser =
                    feature_property_parser(record_type).expect("registered enumeration parser");
                for value in [0, 1, 2, 3, u16::MAX] {
                    let bytes = enumeration(version, type_value, value);
                    let property = parse(&bytes, |ctx, view| parser(ctx, view, version))
                        .expect("valid enumeration");
                    assert_eq!(property.save_version_major, version);
                    assert_eq!(property.header.source_index, 9);
                    assert_eq!(
                        property.header.flags_extension,
                        (version >= 28).then_some(0)
                    );
                    let stamps: &[i32] = match version {
                        15..=22 => &[],
                        23 => &[-1],
                        _ => &[-1, 7],
                    };
                    assert_eq!(property.header.stamps, stamps);
                    assert_eq!(
                        property.kind,
                        PmDcFeaturePropertyKind::Enumeration {
                            family: PmDcFeatureEnumFamily::Auxiliary,
                            type_value,
                            value,
                        }
                    );
                    let wire = json::to_value(&property).expect("serialize property");
                    assert_eq!(
                        json::from_value::<PmDcFeaturePropertyPayload>(wire)
                            .expect("deserialize property"),
                        property
                    );
                }
            }
        }
    }

    #[test]
    fn split_enumerations_reject_wrong_types_truncation_and_trailing_bytes() {
        for (record_type, expected) in [(SPLIT_ENUM_TYPE, 3), (TOOL_ENUM_TYPE, 4)] {
            let parser =
                feature_property_parser(record_type).expect("registered enumeration parser");
            for version in [19, 23, 25, 28, 31] {
                for type_value in [i16::MIN, -expected, 0, 3, 4, i16::MAX] {
                    if type_value == expected {
                        continue;
                    }
                    let wrong = enumeration(version, type_value, 1);
                    assert!(matches!(
                        parse(&wrong, |ctx, view| parser(ctx, view, version)),
                        Err(CodecError::Malformed(_))
                    ));
                }
                let mut bytes = enumeration(version, expected, 1);
                for end in 0..bytes.len() {
                    let error = parse(&bytes, |ctx, view| {
                        parser(ctx, view.child(0, end).expect("record prefix"), version)
                    })
                    .expect_err("truncated enumeration");
                    assert!(matches!(error, CodecError::Truncated { .. }));
                }
                bytes.push(0);
                assert!(parse(&bytes, |ctx, view| parser(ctx, view, version)).is_err());
            }
        }
    }

    #[test]
    fn split_boolean_requires_the_empty_named_boolean_form() {
        let parser =
            feature_property_parser(SPLIT_BOOLEAN_TYPE).expect("registered Boolean parser");
        for version in [15, 22, 23, 25, 28, 31] {
            for raw in 0..=u8::MAX {
                let mut bytes = stamped_content(9, version, 7);
                bytes.extend_from_slice(&0u32.to_le_bytes());
                bytes.extend_from_slice(&0u32.to_le_bytes());
                bytes.push(raw);
                let parsed = parse(&bytes, |ctx, view| parser(ctx, view, version));
                if raw > 1 {
                    assert!(parsed.is_err());
                    continue;
                }
                let property = parsed.expect("valid Boolean");
                assert_eq!(property.save_version_major, version);
                assert_eq!(property.header.source_index, 9);
                assert_eq!(
                    property.header.flags_extension,
                    (version >= 28).then_some(0)
                );
                let stamps: &[i32] = match version {
                    15..=22 => &[],
                    23 => &[-1],
                    _ => &[-1, 7],
                };
                assert_eq!(property.header.stamps, stamps);
                assert_eq!(
                    property.kind,
                    PmDcFeaturePropertyKind::Boolean {
                        name: String::new(),
                        name_value: 0,
                        value: raw == 1,
                    }
                );
                bytes.pop();
                assert!(matches!(
                    parse(&bytes, |ctx, view| parser(ctx, view, version)),
                    Err(CodecError::Truncated { .. })
                ));
                bytes.extend_from_slice(&[raw, 0]);
                assert!(parse(&bytes, |ctx, view| parser(ctx, view, version)).is_err());
            }
        }
    }

    #[test]
    fn split_boolean_rejects_names_and_nonzero_name_values() {
        let parser =
            feature_property_parser(SPLIT_BOOLEAN_TYPE).expect("registered Boolean parser");
        for version in [15, 22, 23, 25, 28, 31] {
            for (name_count, name_value) in [(1u32, 0u32), (u32::MAX, 0), (0, 1), (0, u32::MAX)] {
                let mut bytes = stamped_content(9, version, 7);
                bytes.extend_from_slice(&name_count.to_le_bytes());
                bytes.extend_from_slice(&name_value.to_le_bytes());
                bytes.push(1);
                assert!(matches!(
                    parse(&bytes, |ctx, view| parser(ctx, view, version)),
                    Err(CodecError::Malformed(_))
                ));
            }
        }
        for (name, name_value) in [("a", 0u32), ("", 1), ("a", 1)] {
            let mut bytes = stamped_content(9, 19, 7);
            bytes.extend_from_slice(
                &u32::try_from(name.len())
                    .expect("short synthetic name")
                    .to_le_bytes(),
            );
            for unit in name.encode_utf16() {
                bytes.extend_from_slice(&unit.to_le_bytes());
            }
            bytes.extend_from_slice(&name_value.to_le_bytes());
            bytes.push(1);
            assert!(parse(&bytes, |ctx, view| parser(ctx, view, 19)).is_err());
        }
    }

    #[test]
    fn split_boolean_truncation_keeps_the_source_location() {
        let parser =
            feature_property_parser(SPLIT_BOOLEAN_TYPE).expect("registered Boolean parser");
        for version in [15, 22, 23, 25, 28, 31] {
            let mut bytes = vec![0; 7];
            bytes.extend_from_slice(&stamped_content(9, version, 7));
            let body = bytes.len();
            bytes.extend_from_slice(&[0; 9]);
            for (offset, width, operation) in [
                (0, 4, "split Boolean name count"),
                (4, 4, "split Boolean name value"),
                (8, 1, "split Boolean value"),
            ] {
                for available in 0..width {
                    parse(&bytes, |ctx, view| {
                        let expected = view.location_at(body + offset);
                        let source = view
                            .child(7, body + offset + available)
                            .expect("body prefix");
                        assert!(matches!(
                            parser(ctx, source, version),
                            Err(CodecError::Truncated { location, operation: field })
                                if location == expected && field == operation
                        ));
                    });
                }
            }
        }
    }

    pub(crate) mod solid {
        use super::property_by_index;
        use crate::feature::maps::BodyForm;
        use crate::feature::operation::{Operation, SplitTool};
        use cadmpeg_ir::design::ids::FeatureId;

        use crate::feature::split::noted;
        use crate::feature::tests::{reference, test_feature, test_property};
        use crate::feature::{
            PmDcFeature, PmDcFeatureEnumFamily, PmDcFeatureProperty, PmDcFeaturePropertyKind,
            PmDcFeatureReferenceFamily,
        };
        use crate::test_support::reference_list::packed_list;

        const PLANE: u32 = 50;

        fn enumeration(type_value: i16, value: u16) -> PmDcFeaturePropertyKind {
            PmDcFeaturePropertyKind::Enumeration {
                family: PmDcFeatureEnumFamily::Auxiliary,
                type_value,
                value,
            }
        }

        fn boolean(value: bool) -> PmDcFeaturePropertyKind {
            PmDcFeaturePropertyKind::Boolean {
                name: String::new(),
                name_value: 0,
                value,
            }
        }

        fn body() -> PmDcFeaturePropertyKind {
            PmDcFeaturePropertyKind::SurfaceBody { body: reference(0) }
        }

        fn properties(tool: u16) -> Vec<PmDcFeatureProperty> {
            properties_at(0, tool)
        }

        /// Ordinals `base` + 1 to 10: mode, solid control, tool kind,
        /// patches, side control, input selection, result collection, target
        /// body, and the two result bodies. Ordinal `base` + 11 is a surface
        /// tool.
        pub(crate) fn properties_at(base: u32, tool: u16) -> Vec<PmDcFeatureProperty> {
            let packed = |values: &[u32]| {
                packed_list(
                    1,
                    &values.iter().map(|value| value + base).collect::<Vec<_>>(),
                )
            };
            vec![
                test_property(base + 1, enumeration(3, 3)),
                test_property(base + 2, boolean(false)),
                test_property(base + 3, enumeration(4, tool)),
                test_property(
                    base + 4,
                    PmDcFeaturePropertyKind::References {
                        family: PmDcFeatureReferenceFamily::BoundaryPatch,
                        items: packed_list(1, &[]),
                    },
                ),
                test_property(base + 5, boolean(true)),
                test_property(
                    base + 6,
                    PmDcFeaturePropertyKind::References {
                        family: PmDcFeatureReferenceFamily::BodySelection,
                        items: packed(&[9]),
                    },
                ),
                test_property(
                    base + 7,
                    PmDcFeaturePropertyKind::References {
                        family: PmDcFeatureReferenceFamily::ObjectCollection,
                        items: packed(&[10, 11]),
                    },
                ),
                test_property(base + 8, body()),
                test_property(base + 9, body()),
                test_property(base + 10, body()),
                test_property(base + 11, body()),
            ]
        }

        fn plane_split() -> PmDcFeature {
            plane_split_at(0, 0, PLANE)
        }

        /// A solid split at `ordinal` over [`properties_at`] with `base`,
        /// using the work plane at ordinal `plane`.
        pub(crate) fn plane_split_at(ordinal: u32, base: u32, plane: u32) -> PmDcFeature {
            test_feature(
                ordinal,
                10,
                &[
                    (0, base + 1),
                    (1, base + 2),
                    (3, base + 3),
                    (4, base + 4),
                    (5, plane),
                    (6, base + 5),
                    (7, base + 6),
                    (9, base + 7),
                ],
            )
        }

        fn surface_split() -> PmDcFeature {
            test_feature(
                0,
                10,
                &[
                    (0, 1),
                    (1, 2),
                    (3, 3),
                    (4, 4),
                    (6, 5),
                    (7, 6),
                    (8, 11),
                    (9, 7),
                ],
            )
        }

        fn plane_id() -> FeatureId {
            FeatureId::compose(
                &cadmpeg_ir::identity_namespace!("inventor", "design", "feature"),
                cadmpeg_ir::identity_key!("plane"),
            )
        }

        fn admit(
            source: &PmDcFeature,
            properties: &[PmDcFeatureProperty],
        ) -> Result<Operation, crate::feature::split::NativeReason> {
            noted(
                source,
                property_by_index(properties),
                |ordinal| (ordinal == PLANE).then(plane_id),
                |_| None,
            )
        }

        fn decode(source: &PmDcFeature, properties: &[PmDcFeatureProperty]) -> Option<Operation> {
            admit(source, properties).ok()
        }

        #[test]
        fn solid_split_by_a_work_plane_or_a_surface_keeps_every_side() {
            let properties = properties(2);
            let Some(Operation::SplitBody {
                targets,
                tool: SplitTool::Plane { plane },
                extend,
            }) = decode(&plane_split(), &properties)
            else {
                panic!("plane split")
            };
            assert!(matches!(targets.form, BodyForm::One(native) if native == properties[7].id()));
            assert_eq!(plane, plane_id());
            assert!(extend.is_none());
            let properties = self::properties(3);
            let Some(Operation::SplitBody {
                targets,
                tool: SplitTool::Surface { native },
                extend,
            }) = decode(&surface_split(), &properties)
            else {
                panic!("surface split")
            };
            assert!(matches!(targets.form, BodyForm::One(native) if native == properties[7].id()));
            assert_eq!(native, properties[10].id());
            assert!(extend.is_none());
            let mut properties = self::properties(2);
            properties[4] = test_property(5, boolean(false));
            assert!(decode(&plane_split(), &properties).is_some());
        }

        fn projection_index(
            properties: &[PmDcFeatureProperty],
        ) -> crate::feature::ProjectionIndex<'_> {
            crate::feature::ProjectionIndex {
                properties: properties
                    .iter()
                    .map(|record| {
                        (
                            (
                                record.identity.segment_token.as_str(),
                                record.identity.record_ordinal,
                            ),
                            Some(record),
                        )
                    })
                    .collect(),
                ..crate::feature::ProjectionIndex::default()
            }
        }

        #[test]
        fn admitted_surface_split_emits_no_native_operand_loss() {
            let arena = cadmpeg_core::decode::DecodeArena::new();
            let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
                &[],
                &arena,
                &cadmpeg_core::decode::DecodePolicy::service(),
            )
            .expect("decode context");
            let properties = properties(3);
            let source = surface_split();
            let mut losses = Vec::new();
            let index = projection_index(&properties);
            super::super::project(
                &ctx,
                &source,
                None,
                &index,
                &crate::feature::history::History::default(),
                &mut losses,
            )
            .expect("admitted Split")
            .expect("projection");
            let operations = index.operations.borrow();
            let Some(Operation::SplitBody {
                targets,
                tool: SplitTool::Surface { native },
                extend,
            }) = operations.get(&source.id())
            else {
                panic!("surface split")
            };
            assert!(
                matches!(&targets.form, BodyForm::One(native) if *native == properties[7].id())
            );
            assert_eq!(*native, properties[10].id());
            assert!(extend.is_none());
            assert!(losses.is_empty());
        }

        #[test]
        fn native_modes_keep_both_boolean_values_and_emit_the_pinned_loss() {
            use crate::feature::history::History;
            use crate::feature::split::{project, NativeReason};

            let arena = cadmpeg_core::decode::DecodeArena::new();
            let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
                &[],
                &arena,
                &cadmpeg_core::decode::DecodePolicy::service(),
            )
            .expect("decode context");
            for (mode, expected_code, expected_loss) in [
                (
                    1,
                    "feature.split-mode-one-native",
                    crate::loss::InventorLossCode::FeatureSplitModeOneNative,
                ),
                (
                    2,
                    "feature.split-mode-two-native",
                    crate::loss::InventorLossCode::FeatureSplitModeTwoNative,
                ),
            ] {
                for first in [false, true] {
                    for second in [false, true] {
                        let mut properties = properties(2);
                        properties[0] = test_property(1, enumeration(3, mode));
                        properties[1] = test_property(2, boolean(first));
                        properties[4] = test_property(5, boolean(second));
                        let mut slots =
                            vec![(0, 1), (1, 2), (3, 3), (4, 4), (5, PLANE), (6, 5), (7, 6)];
                        if mode == 2 {
                            properties.push(test_property(
                                12,
                                PmDcFeaturePropertyKind::References {
                                    family: PmDcFeatureReferenceFamily::FaceCollection,
                                    items: packed_list(1, &[14]),
                                },
                            ));
                            slots.push((2, 12));
                        }
                        let source = test_feature(0, 10, &slots);
                        let index = projection_index(&properties);
                        assert!(
                            matches!(admit(&source, &properties), Err(NativeReason::Mode(actual)) if actual == mode)
                        );
                        let mut losses = Vec::new();
                        assert!(project(
                            &ctx,
                            &source,
                            None,
                            &index,
                            &History::default(),
                            &mut losses
                        )
                        .is_none());
                        assert_eq!(losses.len(), 1);
                        assert_eq!(losses[0].code, expected_loss.note("test").code);
                        assert_eq!(losses[0].code.namespace(), "inventor");
                        assert_eq!(losses[0].code.local_code(), expected_code);
                        assert!(losses[0]
                            .message
                            .contains(&format!("operation mode {mode}")));
                    }
                }
            }
        }

        #[test]
        fn solid_split_refuses_other_modes_tools_and_operands() {
            for (position, kind) in [
                (0, enumeration(3, 1)),
                (0, enumeration(3, 2)),
                (0, enumeration(4, 3)),
                (1, boolean(true)),
                (2, enumeration(4, 3)),
                (2, enumeration(4, 1)),
                (
                    3,
                    PmDcFeaturePropertyKind::References {
                        family: PmDcFeatureReferenceFamily::BoundaryPatch,
                        items: packed_list(1, &[8]),
                    },
                ),
                (4, enumeration(3, 3)),
                (
                    5,
                    PmDcFeaturePropertyKind::References {
                        family: PmDcFeatureReferenceFamily::BodySelection,
                        items: packed_list(1, &[]),
                    },
                ),
                (
                    5,
                    PmDcFeaturePropertyKind::References {
                        family: PmDcFeatureReferenceFamily::BodySelection,
                        items: packed_list(1, &[9, 10]),
                    },
                ),
                (
                    5,
                    PmDcFeaturePropertyKind::References {
                        family: PmDcFeatureReferenceFamily::ObjectCollection,
                        items: packed_list(1, &[9]),
                    },
                ),
                (
                    6,
                    PmDcFeaturePropertyKind::References {
                        family: PmDcFeatureReferenceFamily::ObjectCollection,
                        items: packed_list(1, &[10]),
                    },
                ),
                (
                    6,
                    PmDcFeaturePropertyKind::References {
                        family: PmDcFeatureReferenceFamily::ObjectCollection,
                        items: packed_list(1, &[10, 10]),
                    },
                ),
                (
                    6,
                    PmDcFeaturePropertyKind::References {
                        family: PmDcFeatureReferenceFamily::ObjectCollection,
                        items: packed_list(1, &[10, 2]),
                    },
                ),
                (7, boolean(true)),
            ] {
                let expected_code = match (position, &kind) {
                    (
                        0,
                        PmDcFeaturePropertyKind::Enumeration {
                            type_value: 3,
                            value: 1,
                            ..
                        },
                    ) => "feature.split-mode-one-native",
                    (
                        0,
                        PmDcFeaturePropertyKind::Enumeration {
                            type_value: 3,
                            value: 2,
                            ..
                        },
                    ) => "feature.split-mode-two-native",
                    _ => "feature.split-operands-native",
                };
                let mut properties = properties(2);
                let ordinal = properties[position].identity.record_ordinal;
                properties[position] = test_property(ordinal, kind);
                let reason = admit(&plane_split(), &properties)
                    .err()
                    .expect("unsupported operand");
                assert_eq!(reason.note().code.local_code(), expected_code, "{position}");
            }
        }

        #[test]
        fn surface_trim_emits_the_mode_one_loss_for_both_boolean_values() {
            let arena = cadmpeg_core::decode::DecodeArena::new();
            let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
                &[],
                &arena,
                &cadmpeg_core::decode::DecodePolicy::service(),
            )
            .expect("decode context");
            for side in [false, true] {
                let mut properties = properties(3);
                properties[0] = test_property(1, enumeration(3, 1));
                properties[4] = test_property(5, boolean(side));
                let source = test_feature(
                    0,
                    10,
                    &[(0, 1), (1, 2), (3, 3), (4, 4), (6, 5), (7, 6), (8, 11)],
                );
                let mut losses = Vec::new();
                assert!(super::super::project(
                    &ctx,
                    &source,
                    None,
                    &projection_index(&properties),
                    &crate::feature::history::History::default(),
                    &mut losses,
                )
                .is_none());
                assert_eq!(losses.len(), 1);
                assert_eq!(
                    losses[0].code,
                    crate::loss::InventorLossCode::FeatureSplitModeOneNative
                        .note("test")
                        .code
                );
            }
        }

        #[test]
        fn solid_split_requires_the_tool_reference_its_enumeration_selects() {
            let properties = properties(2);
            let mut source = plane_split();
            let mut references = source.properties.references().to_vec();
            references[5] = reference(PLANE + 2);
            let unknown_plane = test_feature(0, 10, &[]);
            let rebuilt = |references: Vec<crate::pmdc::PmDcReference>| {
                let mut feature = unknown_plane.clone();
                let mut payload = (*feature).clone();
                payload.properties = crate::pmdc::PmDcReferenceList::new(
                    2,
                    Some(crate::pmdc::PmDcListMetadata::U32([10, 0])),
                    references,
                )
                .expect("ten references");
                feature = crate::record_identity::Located::new(
                    payload,
                    feature.identity.type_id.clone(),
                    feature.identity.segment_token.clone(),
                    feature.identity.record_ordinal,
                );
                feature
            };
            assert!(decode(&rebuilt(references.clone()), &properties).is_none());
            references[5] = source.properties.references()[5];
            references[8] = reference(12);
            assert!(decode(&rebuilt(references.clone()), &properties).is_none());
            references[8] = reference(0);
            references[2] = reference(1);
            assert!(decode(&rebuilt(references), &properties).is_none());

            let properties = self::properties(3);
            source = surface_split();
            let mut references = source.properties.references().to_vec();
            references[5] = reference(PLANE + 1);
            assert!(decode(&rebuilt(references.clone()), &properties).is_none());
            references[5] = reference(0);
            references[8] = reference(9);
            assert!(decode(&rebuilt(references.clone()), &properties).is_none());
            references[8] = reference(2);
            assert!(decode(&rebuilt(references), &properties).is_none());
            assert!(decode(&plane_split(), &properties).is_none());
            assert!(decode(&test_feature(0, 9, &[(0, 1)]), &properties).is_none());
        }
    }
}
