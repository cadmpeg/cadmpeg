// SPDX-License-Identifier: Apache-2.0
//! Bind solved placement geometry to `JointOrigin` scopes.

use crate::ids::native_stream;
use crate::records::feature::scope::{
    DesignFeatureKind, DesignJointOriginTransform, DesignParameterScope, DesignScopePayloadMut,
};
use crate::records::placement_construction::DesignPlacementConstruction;

/// Placement versions whose solved matrix states the frame of a `JointOrigin`
/// scope at any carrier length. A later version states it by its input count.
const VERSIONS: std::ops::RangeInclusive<u32> = 4..=8;

/// The solved frame of the one placement carrier of a `JointOrigin` scope: a
/// reference of the scope names the carrier, and the carrier ends with a
/// reference to the scope.
pub(crate) fn solved_frame(
    scope: &DesignParameterScope,
    placements: &[DesignPlacementConstruction],
) -> Option<DesignJointOriginTransform> {
    if scope.kind() != DesignFeatureKind::JointOrigin {
        return None;
    }
    let stream = native_stream(&scope.id)?;
    let mut carriers = placements.iter().filter(|placement| {
        native_stream(&placement.id) == Some(stream)
            && scope
                .reference_members()
                .values()
                .any(|index| u64::from(*index) == placement.record_index)
    });
    let carrier = carriers.next().filter(|_| carriers.next().is_none())?;
    if !VERSIONS.contains(&carrier.type_version) || !names_scope(carrier, scope.record_index) {
        return None;
    }
    carrier.fields.matrix.as_ref()?;
    let frame = super::checked_solved_frame(carrier)?;
    Some(DesignJointOriginTransform {
        joint_origin_transform: frame.value,
        joint_origin_transform_offset: frame.offset,
        reference: None,
        carrier: None,
    })
}

/// Whether the last bytes of a carrier are one local reference to `scope`.
fn names_scope(carrier: &DesignPlacementConstruction, scope: u32) -> bool {
    let mut backlink = [0; 11];
    backlink[0] = 1;
    backlink[1..5].copy_from_slice(&scope.to_le_bytes());
    carrier.base_level.value.as_slice().ends_with(&backlink)
}

/// Give each `JointOrigin` scope without a frame the frame of its carrier.
pub(crate) fn bind(
    scopes: &mut [DesignParameterScope],
    placements: &[DesignPlacementConstruction],
) {
    for scope in scopes {
        let Some(frame) = solved_frame(scope, placements) else {
            continue;
        };
        if let DesignScopePayloadMut::JointOrigin(slot @ None) = scope.payload_mut() {
            *slot = Some(frame);
        }
    }
}

#[cfg(test)]
mod tests;
