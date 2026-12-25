// SPDX-License-Identifier: Apache-2.0
//! Bind named cylinder primitives to their solved placement operands.

use crate::loss::F3dLossCode;
use cadmpeg_f3d_native::ids::native_stream;
use cadmpeg_f3d_native::records::feature::primitives::DesignCylinderConstruction;
use cadmpeg_f3d_native::records::feature::scope::{DesignParameterScope, DesignScopePayloadMut};
use cadmpeg_f3d_native::records::identity::Located;
use cadmpeg_f3d_native::records::placement_construction::DesignPlacementConstruction;
use cadmpeg_f3d_native::records::sketch_placement::SketchPlacementMatrix;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::transform::Transform;

struct SolvedFrame {
    frame: Located<SketchPlacementMatrix>,
    inferred_axis: bool,
}

fn solved_frame(
    scope: &DesignParameterScope,
    placements: &[DesignPlacementConstruction],
    construction: Option<&DesignCylinderConstruction>,
) -> Option<SolvedFrame> {
    let stream = native_stream(&scope.id)?;
    let mut matches = placements.iter().filter(|placement| {
        native_stream(&placement.id) == Some(stream)
            && scope.reference_members().values().any(|record_index| {
                u64::from(*record_index) == placement.record_index
                    && construction
                        .is_none_or(|value| value.placement_record_index == *record_index)
            })
    });
    let placement = matches.next()?;
    let supported_version = match construction {
        Some(_) => matches!(placement.type_version, 4 | 6 | 8 | 9 | 16),
        None => matches!(placement.type_version, 8 | 9 | 16),
    };
    if matches.next().is_some() || !supported_version {
        return None;
    }
    let inferred_axis =
        placement.fields.inferred_x_axis.value != 0 || placement.fields.inferred_z_axis.value != 0;
    let frame = super::checked_solved_frame(placement)?;
    if construction.is_some() || matches!(placement.type_version, 8 | 16) {
        let [x, y, z, _] = frame.value.rows();
        cadmpeg_ir::units::ProperRigidTransform::new(cadmpeg_ir::transform::Transform::affine([
            x, y, z,
        ])?)?;
    }
    let Some(local) = construction.and_then(|value| value.local_frame) else {
        return Some(SolvedFrame {
            frame,
            inferred_axis,
        });
    };
    let [support_x, support_y, support_z, _] = frame.value.rows();
    let [local_x, local_y, local_z, _] = local.value.rows();
    let composed = Transform::affine([support_x, support_y, support_z])?
        .compose(Transform::affine([local_x, local_y, local_z])?)
        .ok()?;
    if !composed.is_proper_rigid() {
        return None;
    }
    Some(SolvedFrame {
        frame: Located {
            value: composed.rows().try_into().ok()?,
            offset: frame.offset,
        },
        inferred_axis,
    })
}

pub(crate) fn bind(
    scopes: &mut [DesignParameterScope],
    placements: &[DesignPlacementConstruction],
) -> Vec<LossNote> {
    let mut losses = Vec::new();
    for scope in scopes {
        let DesignScopePayloadMut::CylinderPrimitive(Some(cylinder)) = scope.payload_mut() else {
            continue;
        };
        if cylinder.transform.is_some() {
            continue;
        }
        let construction = cylinder.construction.clone();
        if construction
            .as_ref()
            .is_some_and(|construction| construction.bodies.is_none())
        {
            losses.push(F3dLossCode::CylinderBodiesUnparsed.note(format!(
                "CylinderPrimitive {} stores no readable runs of its created, consumed, and target bodies.",
                scope.id
            )));
        }
        let solved = solved_frame(scope, placements, construction.as_ref());
        let transform = solved.as_ref().map(|solved| solved.frame);
        if solved.is_some_and(|solved| solved.inferred_axis) {
            losses.push(F3dLossCode::CylinderLocalFrameAssumed.note(format!(
                "CylinderPrimitive {} takes the stored frame of a support placement whose inferred-axis bytes are nonzero (DR-813).",
                scope.id
            )));
        }
        if let DesignScopePayloadMut::CylinderPrimitive(Some(cylinder)) = scope.payload_mut() {
            cylinder.transform = transform;
        }
        if let Some(construction) = construction {
            if transform.is_some() {
                if construction.local_frame.is_none() {
                    losses.push(F3dLossCode::CylinderLocalFrameAssumed.note(format!(
                        "CylinderPrimitive {} uses the referenced support frame as its base frame (DR-813).",
                        scope.id
                    )));
                }
            } else {
                losses.push(F3dLossCode::CylinderPlacementUnbound.note(format!(
                    "CylinderPrimitive {} retains its native placement because support record {} has no unique checked solved frame.",
                    scope.id, construction.placement_record_index
                )));
            }
        } else if transform.is_none() {
            losses.push(F3dLossCode::CylinderPlacementUnbound.note(format!(
                "CylinderPrimitive {} retains its native placement because its references require one checked version-8, version-9, or version-16 placement operand.",
                scope.id
            )));
        }
    }
    losses
}

#[cfg(test)]
mod tests;
