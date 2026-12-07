// SPDX-License-Identifier: Apache-2.0
//! Feature-label class `0009faf4d1110b2e60008eb801f31bb0`, stated as a face
//! draft whose operands are unread.

use cadmpeg_ir::native::bytes::NativeBytes;

use super::node::{NodeKind, Nodes};
use super::{ClassId, PmDcFeature};

/// The feature-label class of the face draft.
pub(crate) const CLASS_ID: ClassId = ClassId(NativeBytes::new([
    0x00, 0x09, 0xfa, 0xf4, 0xd1, 0x11, 0x0b, 0x2e, 0x60, 0x00, 0x8e, 0xb8, 0x01, 0xf3, 0x1b, 0xb0,
]));

/// The node family of a feature of [`CLASS_ID`] in the 21-slot record form: the
/// class family with the form named after it.
pub(crate) const KIND: &str = "InventorClass:0009faf4d1110b2e60008eb801f31bb0/form-21";

/// The property count of the record form.
const PROPERTY_COUNT: usize = 21;

/// The property slots that the record form leaves null.
const NULL_SLOTS: [usize; 6] = [8, 10, 11, 12, 13, 19];

/// Whether `feature` has the face-draft record form: the feature record type,
/// property marker 2 with 21 counted properties, null properties exactly at
/// [`NULL_SLOTS`], and a qualified reference in every other slot.
pub(crate) fn has_record_form(feature: &PmDcFeature) -> bool {
    let properties = &feature.properties;
    let references = properties.references();
    feature.identity.type_id
        == crate::record_identity::RecordTypeId::from_bytes(super::FEATURE_TYPE)
        && properties.marker() == 2
        && properties
            .metadata()
            .is_some_and(|metadata| matches!(metadata, crate::pmdc::PmDcListMetadata::U32([21, _])))
        && references.len() == PROPERTY_COUNT
        && references.iter().enumerate().all(|(slot, reference)| {
            if NULL_SLOTS.contains(&slot) {
                reference.index() == 0
            } else {
                reference.index() != 0 && reference.qualified()
            }
        })
}

/// The node family of `feature` when its label class is [`CLASS_ID`] and its
/// record has the face-draft form. The label name plays no part.
pub(crate) fn node_kind(
    label: Option<&super::PmDcFeatureLabel>,
    feature: &PmDcFeature,
) -> Option<NodeKind> {
    (label.is_some_and(|label| label.class_id() == CLASS_ID) && has_record_form(feature))
        .then(|| NodeKind::Feature(KIND.to_owned()))
}

/// One note for each face-draft node, naming the assumption that states its
/// family.
pub(crate) fn assumed_family_losses(nodes: Nodes<'_>) -> Vec<cadmpeg_ir::report::loss::LossNote> {
    nodes
        .nodes
        .iter()
        .filter(|node| matches!(&node.kind, NodeKind::Feature(family) if family == KIND))
        .map(|node| {
            crate::loss::InventorLossCode::FeatureClassFamilyAssumed.note(format!(
                "Feature {} of feature-label class {CLASS_ID} is stated as a draft with unread \n                 operands, an assumed family: the class's 21-slot record form and its default \n                 label stem support it, and the native class family is passed over.",
                node.id
            ))
        })
        .collect()
}

#[cfg(test)]
mod tests;
