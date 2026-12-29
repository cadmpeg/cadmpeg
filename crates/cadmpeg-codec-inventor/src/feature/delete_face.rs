// SPDX-License-Identifier: Apache-2.0
//! `DeleteFace` operands, admission, and native losses
//! ([spec §13.7](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/inventor.md#137-deleteface-property-vector)).

use cadmpeg_ir::report::loss::LossNote;
use std::collections::HashSet;

use super::operation::{operands::FaceRead, Operation, Operations};
use super::{
    PmDcFeature, PmDcFeatureProperty, PmDcFeaturePropertyKind, PmDcFeatureReferenceFamily,
};
use crate::label::ClassId;
use crate::loss::InventorLossCode;
use crate::pmdc::PmDcReference;

pub(super) const CLASS_BYTES: [u8; 16] = [
    0x68, 0x6e, 0x16, 0xd3, 0x33, 0x4f, 0x63, 0x71, 0x61, 0xa6, 0xa1, 0x9b, 0xdd, 0x3d, 0x2b, 0xe8,
];
pub(crate) const CLASS_ID: ClassId =
    ClassId(cadmpeg_ir::native::bytes::NativeBytes::new(CLASS_BYTES));

const WRAPPER_TYPE_ID: &str = "474d8790d011f8d10008cabc0663dc09";
const FACE_ITEM_TYPE_ID: &str = "ccb59f50d1114f6b0008a1ba32a3dc09";

/// The slots of the two Booleans that select the heal mode.
pub(super) const CONTROL_SLOTS: [usize; 2] = [1, 2];

pub(super) fn operation<'a>(
    source: &PmDcFeature,
    property: impl Fn(PmDcReference) -> Option<&'a PmDcFeatureProperty>,
    record_type: impl Fn(u32) -> Option<&'a str>,
) -> Result<Operation, &'static str> {
    const FACES: &str = "slot 0 is not a face collection of distinct face items";
    if source.properties.marker() != 2 {
        return Err("property vector marker differs from type 2");
    }
    let [faces, slot_1, slot_2, selection] = source.properties.references() else {
        return Err("property vector differs from the four-slot form");
    };
    let collection = property(*faces).ok_or(FACES)?;
    let PmDcFeaturePropertyKind::References {
        family: PmDcFeatureReferenceFamily::FaceCollection,
        items,
    } = &collection.kind
    else {
        return Err(FACES);
    };
    let of_type = |member: &PmDcReference, type_id| {
        member.record_ordinal().and_then(&record_type) == Some(type_id)
    };
    let mut distinct = HashSet::new();
    if !items
        .references()
        .iter()
        .all(|member| of_type(member, FACE_ITEM_TYPE_ID) && distinct.insert(member.index()))
    {
        return Err(FACES);
    }
    let boolean = |reference: &PmDcReference| {
        matches!(
            property(*reference).map(|property| &property.kind),
            Some(PmDcFeaturePropertyKind::Boolean { .. })
        )
    };
    if !boolean(slot_1) {
        return Err("slot 1 is not a Boolean");
    }
    if !boolean(slot_2) {
        return Err("slot 2 is not a Boolean");
    }
    // A null member selects no body; each non-null member names a distinct
    // surface-body wrapper (section 13, ordered body selection).
    let mut wrappers = HashSet::new();
    let selection_valid = matches!(
        property(*selection).map(|property| &property.kind),
        Some(PmDcFeaturePropertyKind::References {
            family: PmDcFeatureReferenceFamily::BodySelection,
            items,
        }) if items.references().iter().all(|member| member.index() == 0
            || (of_type(member, WRAPPER_TYPE_ID) && wrappers.insert(member.index())))
    );
    if !selection_valid {
        return Err("slot 3 is not a body selection of distinct surface-body wrappers");
    }
    Ok(Operation::DeleteFaces {
        faces: if items.references().is_empty() {
            FaceRead::Empty
        } else {
            FaceRead::Native(collection.id())
        },
    })
}

pub(crate) fn heal_loss(operations: &Operations) -> Option<LossNote> {
    let count = operations
        .values()
        .filter(|operation| matches!(operation, Operation::DeleteFaces { .. }))
        .count();
    InventorLossCode::FeatureDeleteFaceHealUnread.counted(count, |count| {
        format!("{count} Inventor DeleteFace feature(s) state no heal mode: the slot 1 and slot 2 Booleans are native options.")
    })
}

#[cfg(test)]
mod tests;
