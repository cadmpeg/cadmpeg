// SPDX-License-Identifier: Apache-2.0
//! Boundary Patch features
//! ([spec §13.14](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/inventor.md#1314-boundary-patch)).

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::native::bytes::NativeBytes;

use super::operation::Operation;
use super::result::FeatureResult;
use super::{BoundaryProfile, ClassId, PmDcFeature, PmDcFeatureLabel, ProjectionIndex};

/// Feature-label class of a Boundary Patch.
pub(crate) const CLASS_ID: ClassId = ClassId(NativeBytes::new([
    0x8f, 0xbf, 0x94, 0x8a, 0x9a, 0x40, 0x7b, 0xc5, 0xf5, 0x3d, 0xce, 0xae, 0xad, 0xac, 0x7b, 0x53,
]));

/// Native family of a feature whose operands are not read.
pub(super) const KIND: &str = "BoundaryPatch";

/// Slot of the profile selections.
const PROFILE_SLOT: usize = 0;

/// Slot of the result surface-body wrapper.
pub(super) const RESULT_SLOT: usize = 4;

/// Whether `source` has the sketch-profile record form: six property slots,
/// all null but the profile and the result.
fn has_profile_form(source: &PmDcFeature) -> bool {
    let slots = source.properties.references();
    slots.len() == 6
        && slots.iter().enumerate().all(|(slot, reference)| {
            (reference.index() != 0) == [PROFILE_SLOT, RESULT_SLOT].contains(&slot)
        })
}

/// Project a Boundary Patch that fills regions of the sketch its label names.
pub(super) fn project(
    ctx: &DecodeContext<'_>,
    source: &PmDcFeature,
    label: &PmDcFeatureLabel,
    index: &ProjectionIndex<'_>,
) -> Option<Result<FeatureResult, CodecError>> {
    if !has_profile_form(source) {
        return None;
    }
    let profile = BoundaryProfile::new(source, label, PROFILE_SLOT, index)?;
    let result = super::body_result(ctx, source, RESULT_SLOT, index)?;
    if result.is_ok() {
        index.note_operation(
            &source.id(),
            Operation::Patch {
                profile: profile.resolve(index),
            },
        );
    }
    Some(result)
}

/// One note for the Boundary Patch features that stay native.
pub(crate) fn native_losses(
    nodes: super::node::Nodes<'_>,
) -> Option<cadmpeg_ir::report::loss::LossNote> {
    let count = nodes.native().filter(|(_, family)| *family == KIND).count();
    (count != 0).then(|| {
        crate::loss::InventorLossCode::FeatureBoundaryPatchOperandsNative.note(format!(
            "Retained {count} Boundary Patch feature(s) natively: their boundary is not a profile selection of one sketch, and its loop and segment records are not read."
        ))
    })
}

#[cfg(test)]
mod tests;
