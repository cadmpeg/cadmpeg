// SPDX-License-Identifier: Apache-2.0
//! Face Draft features
//! ([spec §13.15](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/inventor.md#1315-face-draft)).

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::native::bytes::NativeBytes;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::SlopeAngle;

use super::node::Nodes;
use super::operation::operands::{EdgeRead, FaceRead};
use super::operation::{DraftHold, Operation, PlaneSource, PlaneTarget};
use super::result::FeatureResult;
use super::{
    ClassId, PmDcFeature, PmDcFeatureEnumFamily, PmDcFeatureProperty, PmDcFeaturePropertyKind,
    PmDcFeatureReferenceFamily, ProjectionIndex,
};

/// The feature-label class of the face draft.
pub(crate) const CLASS_ID: ClassId = ClassId(NativeBytes::new([
    0x00, 0x09, 0xfa, 0xf4, 0xd1, 0x11, 0x0b, 0x2e, 0x60, 0x00, 0x8e, 0xb8, 0x01, 0xf3, 0x1b, 0xb0,
]));

/// Native family of a feature whose operands are not read.
pub(crate) const KIND: &str = "FaceDraft";

pub(super) const CONSTRUCTION_TYPE: [u8; 16] = [
    0xb0, 0xe5, 0x70, 0x31, 0xc4, 0x4d, 0x11, 0xb7, 0x87, 0x52, 0xd3, 0xb1, 0x41, 0x8a, 0x88, 0x9c,
];
pub(super) const HOLD_TYPE: [u8; 16] = [
    0x0c, 0x01, 0x85, 0x0b, 0x8c, 0x40, 0xc8, 0x6b, 0xc6, 0x33, 0x3f, 0xbe, 0x4e, 0x0e, 0xc5, 0xd7,
];
pub(super) const CONTROL_16_TYPE: [u8; 16] = [
    0x65, 0x82, 0x1c, 0x1a, 0xc9, 0x4b, 0x19, 0x59, 0xb2, 0x9e, 0x37, 0xb6, 0x1b, 0x7e, 0x54, 0x07,
];

const PROPERTY_COUNT: usize = 21;
const DIRECTION_SLOT: usize = 0;
const FACES_SLOT: usize = 1;
const EDGES_SLOT: usize = 2;
pub(crate) const ANGLE_SLOT: usize = 3;
/// Slot of the body selection that names the drafted body.
pub(super) const RESULT_SLOT: usize = 4;
const DIMENSIONS_SLOT: usize = 5;
const CONSTRUCTION_SLOT: usize = 6;
const HOLD_SLOT: usize = 9;
const FACE_SLOT: usize = 10;
const PLANE_SLOT: usize = 11;
const MODE_SLOT: usize = 15;
const CONTROL_16_SLOT: usize = 16;

/// The slot-15 value of a draft that holds a model face.
pub(crate) const MODEL_FACE_MODE: u16 = 3;

/// The slots that every read record leaves null.
const NULL_SLOTS: [usize; 4] = [8, 12, 13, 19];

/// The Boolean controls and their one read value each.
const CONTROLS: [(usize, bool); 5] = [(7, false), (14, true), (17, false), (18, true), (20, true)];

/// The value of the enumeration in `slot`, stored with `type_value`.
fn enumeration(
    source: &PmDcFeature,
    slot: usize,
    type_value: u32,
    index: &ProjectionIndex<'_>,
) -> Option<u32> {
    match super::slot_property(source, slot, index)?.kind {
        PmDcFeaturePropertyKind::WideEnumeration {
            type_value: stored,
            value: 0,
        } if stored & 0xffff == type_value => Some(stored >> 16),
        _ => None,
    }
}

/// The collection in `slot`, whose members are distinct and all named.
fn collection<'a>(
    source: &PmDcFeature,
    slot: usize,
    family: PmDcFeatureReferenceFamily,
    index: &'a ProjectionIndex<'a>,
) -> Option<&'a PmDcFeatureProperty> {
    let members = super::references(source, slot, family, index)?.references();
    let mut distinct = std::collections::HashSet::new();
    (!members.is_empty()
        && members
            .iter()
            .all(|member| member.index() != 0 && distinct.insert(member.index())))
    .then(|| super::slot_property(source, slot, index))?
}

/// The geometry that the draft leaves in place. The three selector
/// enumerations agree on it, and only its own slot is filled.
fn hold(source: &PmDcFeature, index: &ProjectionIndex<'_>) -> Option<DraftHold> {
    let slots = source.properties.references();
    let PmDcFeaturePropertyKind::Enumeration {
        family: PmDcFeatureEnumFamily::Auxiliary,
        type_value: 4,
        value: mode,
    } = super::slot_property(source, MODE_SLOT, index)?.kind
    else {
        return None;
    };
    let selectors = (
        enumeration(source, CONSTRUCTION_SLOT, 3, index)?,
        enumeration(source, HOLD_SLOT, 4, index)?,
        mode,
    );
    let filled = |slot: usize| {
        [EDGES_SLOT, FACE_SLOT, PLANE_SLOT]
            .iter()
            .all(|&held| (slots[held].index() != 0) == (held == slot))
    };
    match selectors {
        (0, 0, 0) if filled(EDGES_SLOT) => {
            let edges = collection(
                source,
                EDGES_SLOT,
                PmDcFeatureReferenceFamily::EdgeCollection,
                index,
            )?;
            Some(DraftHold::Edges(super::edge_selection::resolve(
                edges, index,
            )))
        }
        (1, 1, 2) if filled(PLANE_SLOT) => {
            let record = index
                .work_planes
                .get(&(
                    source.identity.segment_token.as_str(),
                    slots[PLANE_SLOT].record_ordinal()?,
                ))?
                .as_ref()?;
            Some(DraftHold::Plane(PlaneTarget {
                plane: super::work_plane::frame(record)?,
                native: cadmpeg_core::text::NonBlankString::new(record.id())?,
                source: PlaneSource::WorkPlane,
            }))
        }
        (1, 2, MODEL_FACE_MODE) if filled(FACE_SLOT) => {
            let face = super::slot_property(source, FACE_SLOT, index)?;
            matches!(face.kind, PmDcFeaturePropertyKind::FaceItem { .. })
                .then(|| DraftHold::Face { native: face.id() })
        }
        _ => None,
    }
}

fn read(source: &PmDcFeature, index: &ProjectionIndex<'_>) -> Option<Operation> {
    let slots = source.properties.references();
    if source.properties.marker() != 2
        || slots.len() != PROPERTY_COUNT
        || NULL_SLOTS.iter().any(|&slot| slots[slot].index() != 0)
        || CONTROLS
            .iter()
            .any(|&(slot, value)| super::boolean(source, slot, index) != Some(value))
        || enumeration(source, CONTROL_16_SLOT, 2, index) != Some(0)
    {
        return None;
    }
    super::references(
        source,
        DIMENSIONS_SLOT,
        PmDcFeatureReferenceFamily::FeatureDimensions,
        index,
    )?;
    let direction = super::resolve_direction(source, DIRECTION_SLOT, index)?;
    let pull = cadmpeg_ir::units::UnitVector3::normalized(
        direction
            .direction
            .map(cadmpeg_ir::scalar::FiniteReal::get)
            .into(),
    )?;
    let faces = collection(
        source,
        FACES_SLOT,
        PmDcFeatureReferenceFamily::FaceCollection,
        index,
    )?;
    Some(Operation::Draft {
        faces: FaceRead::Native(faces.id()),
        hold: hold(source, index)?,
        pull,
        angle: SlopeAngle::try_from(super::angle_parameter(source, ANGLE_SLOT, index)?).ok()?,
    })
}

/// Project a Face Draft on the one body that its body selection names.
pub(super) fn project(
    ctx: &DecodeContext<'_>,
    source: &PmDcFeature,
    index: &ProjectionIndex<'_>,
) -> Option<Result<FeatureResult, CodecError>> {
    let operation = read(source, index)?;
    let selection = super::slot_property(source, RESULT_SLOT, index)?;
    let PmDcFeaturePropertyKind::References {
        family: PmDcFeatureReferenceFamily::BodySelection,
        items,
    } = &selection.kind
    else {
        return None;
    };
    if items.references().len() != 1 {
        return None;
    }
    super::noted_result(
        ctx,
        source,
        index,
        super::feature_result_members(ctx, &source.identity, selection, items, index),
        operation,
    )
}

/// One note for the Face Drafts whose record is not read, and one for those
/// that keep a face or edge selection by its record.
pub(crate) fn native_losses(nodes: Nodes<'_>) -> Vec<LossNote> {
    let unread = nodes.native().filter(|(_, family)| *family == KIND).count();
    let selections = nodes
        .operations
        .values()
        .filter(|operation| match operation {
            Operation::Draft { faces, hold, .. } => {
                matches!(faces, FaceRead::Native(_))
                    || matches!(hold, DraftHold::Edges(EdgeRead::Native(_)))
            }
            _ => false,
        })
        .count();
    let code = crate::loss::InventorLossCode::FeatureFaceDraftOperandsNative;
    let mut losses = Vec::new();
    if unread > 0 {
        losses.push(code.note(format!(
            "Stated {unread} Face Draft feature(s) without operands: a selector, a control, or an operand slot has no read form."
        )));
    }
    if selections > 0 {
        losses.push(code.note(format!(
            "Stated {selections} Face Draft feature(s) with a face or edge selection that names its record: its items do not join stored topology."
        )));
    }
    losses
}

#[cfg(test)]
mod tests;
