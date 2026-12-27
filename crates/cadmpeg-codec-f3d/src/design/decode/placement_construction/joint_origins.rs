// SPDX-License-Identifier: Apache-2.0
//! Bind solved placement geometry to `JointOrigin` scopes.

use crate::loss::F3dLossCode;
use cadmpeg_f3d_native::records::feature::scope::{
    DesignFeatureKind, DesignJointOriginTransform, DesignParameterScope, DesignScopePayloadMut,
};
use cadmpeg_f3d_native::records::placement_construction::DesignPlacementConstruction;
use cadmpeg_ir::report::loss::LossNote;

const VERSIONS: std::ops::RangeInclusive<u32> = 4..=8;

/// The solved frame that `scope` takes from its placement construction, and
/// whether that construction has inferred-axis bytes.
pub(crate) fn solved_frame(
    scope: &DesignParameterScope,
    placements: &[DesignPlacementConstruction],
) -> Option<(DesignJointOriginTransform, bool)> {
    if scope.kind() != DesignFeatureKind::JointOrigin {
        return None;
    }
    let carrier = super::sole_referenced(scope, placements)?;
    if !VERSIONS.contains(&carrier.type_version) || !names_scope(carrier, scope.record_index) {
        return None;
    }
    carrier.fields.matrix.as_ref()?;
    let frame = super::checked_solved_frame(carrier)?;
    let origin = DesignJointOriginTransform {
        joint_origin_transform: frame.value,
        joint_origin_transform_offset: frame.offset,
        reference: None,
        carrier: None,
    };
    Some((origin, super::has_inferred_axis(carrier)))
}

fn names_scope(carrier: &DesignPlacementConstruction, scope: u32) -> bool {
    let mut backlink = [0; 11];
    backlink[0] = 1;
    backlink[1..5].copy_from_slice(&scope.to_le_bytes());
    carrier.base_level.value.as_slice().ends_with(&backlink)
}

pub(crate) fn bind(
    scopes: &mut [DesignParameterScope],
    placements: &[DesignPlacementConstruction],
) -> Vec<LossNote> {
    let mut losses = Vec::new();
    for scope in scopes {
        let Some((frame, inferred_axis)) = solved_frame(scope, placements) else {
            continue;
        };
        let assumed = inferred_axis.then(|| {
                F3dLossCode::JointOriginInferredAxisAssumed.note(format!(
                    "JointOrigin {} takes the stored frame of a placement construction whose inferred-axis bytes are nonzero (DR-813).",
                    scope.id
                ))
            });
        if let DesignScopePayloadMut::JointOrigin(slot @ None) = scope.payload_mut() {
            *slot = Some(frame);
            losses.extend(assumed);
        }
    }
    losses
}

#[cfg(test)]
mod tests;
