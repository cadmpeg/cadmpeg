// SPDX-License-Identifier: Apache-2.0
//! The surface patches of a Design as the features of the model arena.

use super::{loft_path_from_edge_selection, resolved_loft_path};
use crate::design::edge_resolve::arena::{resolved_surface_patch_edge_group, EdgeGroupTransition};
use crate::design::patch::{self, Bounds, Condition};
use crate::ids::native_stream;
use crate::records::feature::scope::DesignParameterScope;
use crate::records::feature::surface_ops::DesignSurfacePatchNormalState;
use crate::records::topology::construction::DesignConstructionOperandGroup;
use crate::records::topology::edge_identity::{DesignEdgeIdentityOperand, DesignEdgeOperand};
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::features::profiles::PathRef;
use cadmpeg_ir::features::surface_inputs::{FilledSurfaceBoundaryCondition, SurfaceContinuity};

pub(super) fn project_surface_patch(
    ctx: &DecodeContext<'_>,
    scope: &DesignParameterScope,
    construction_groups: &[DesignConstructionOperandGroup],
    edge_operands: &[DesignEdgeOperand],
    edge_identity_operands: &[DesignEdgeIdentityOperand],
    face_boundaries: &[crate::records::topology::historical_context::AsmFaceBoundary],
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<Option<cadmpeg_ir::features::FeatureDefinition>, CodecError> {
    use cadmpeg_ir::features::selections::{FaceSelection, NonEmptyMembers};
    use cadmpeg_ir::features::surface_inputs::{FilledSurfaceContinuity, SurfaceBoundary};
    use cadmpeg_ir::features::{FeatureDefinition, FeatureOperation};

    let Some(stream) = native_stream(&scope.id) else {
        return Ok(None);
    };
    let mut groups = construction_groups
        .iter()
        .filter(|group| {
            native_stream(&group.id) == Some(stream)
                && group.scope_record_index == scope.record_index
        })
        .collect::<Vec<_>>();
    groups.sort_by_key(|group| group.scope_reference_ordinal);
    let stored = patch::read(ctx, scope, &groups, losses)?;
    let reverse_normal = match stored.normal {
        None => None,
        Some(DesignSurfacePatchNormalState::Explicit { reversed }) => Some(reversed.value),
        Some(DesignSurfacePatchNormalState::Unsupported) => return Ok(None),
    };
    let path = |group: &DesignConstructionOperandGroup| {
        resolved_loft_path(
            group,
            construction_groups,
            edge_operands,
            edge_identity_operands,
            scope,
            ctx,
        )
    };
    let (boundary, continuity) = match &stored.bounds {
        None => return Ok(None),
        Some(Bounds::Path(group)) => {
            let edges = resolved_surface_patch_edge_group(
                group,
                construction_groups,
                edge_operands,
                edge_identity_operands,
                face_boundaries,
                EdgeGroupTransition {
                    previous_state_id: scope.previous_history_state_id(),
                    feature_id: &crate::ids::neutral_feature_id(scope),
                },
                ctx,
            )?;
            (
                loft_path_from_edge_selection(&group.id, edges),
                Some(FilledSurfaceContinuity::one(SurfaceContinuity::Contact)),
            )
        }
        Some(Bounds::Sketch(groups)) => (joined(groups.iter().copied(), path, scope)?, None),
        Some(Bounds::Segments(segments)) => {
            let conditions = boundary_conditions(segments.iter().map(|segment| segment.condition));
            (
                joined(segments.iter().map(|segment| segment.curve), path, scope)?,
                NonEmptyMembers::try_from(conditions)
                    .ok()
                    .map(|conditions| FilledSurfaceContinuity { conditions }),
            )
        }
    };
    let interior_constraints = stored
        .passing
        .iter()
        .map(|group| path(group))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(Some(FeatureDefinition::Operation(
        FeatureOperation::FilledSurface {
            boundary: SurfaceBoundary::Path(boundary),
            support_faces: FaceSelection::Faces(Vec::new()),
            continuity,
            merge_result: Some(false),
            interior_constraints,
            reverse_normal,
        },
    )))
}

/// The one path that `groups` make in order: the path of a sole group, else
/// the edges of every group where all of them are edges of one state.
fn joined<'a>(
    groups: impl Iterator<Item = &'a DesignConstructionOperandGroup>,
    path: impl FnMut(&'a DesignConstructionOperandGroup) -> Result<PathRef, CodecError>,
    scope: &DesignParameterScope,
) -> Result<PathRef, CodecError> {
    let mut paths = groups.map(path).collect::<Result<Vec<_>, _>>()?;
    if paths.len() == 1 {
        if let Some(path) = paths.pop() {
            return Ok(path);
        }
    }
    if let Some(state) = paths.iter().find_map(|path| {
        let PathRef::HistoricalEdges { state, .. } = path else {
            return None;
        };
        Some(state)
    }) {
        if paths.iter().all(|path| {
            matches!(path,
            PathRef::HistoricalEdges { state: candidate, .. } if candidate == state)
        }) {
            let state = state.clone();
            let mut edges = Vec::new();
            for path in &paths {
                if let PathRef::HistoricalEdges {
                    edges: group_edges, ..
                } = path
                {
                    edges.extend_from_slice(group_edges);
                }
            }
            let members = cadmpeg_ir::features::selections::SelectionMembers::try_from(edges);
            let native = scope.id.clone();
            return Ok(match members {
                Ok(edges) => PathRef::HistoricalEdges {
                    state,
                    edges,
                    native: cadmpeg_core::text::NonBlankString::new(native)
                        .ok_or_else(|| CodecError::malformed("surface patch path is blank"))?,
                },
                Err(_) => PathRef::Native(native),
            });
        }
    }
    if paths.iter().all(|path| matches!(path, PathRef::Edges(_))) {
        let mut edges = Vec::new();
        for path in &paths {
            if let PathRef::Edges(group_edges) = path {
                edges.extend_from_slice(group_edges);
            }
        }
        return Ok(PathRef::Edges(edges));
    }
    Ok(PathRef::Native(scope.id.clone()))
}

/// The condition of each boundary. An unknown continuity or an unsupported
/// active weight leaves all of them out.
pub(super) fn boundary_conditions(
    conditions: impl Iterator<Item = Condition>,
) -> Vec<FilledSurfaceBoundaryCondition> {
    conditions
        .map(|condition| match condition {
            Condition::Contact => Some(FilledSurfaceBoundaryCondition::Contact {}),
            Condition::Tangent(weight) => {
                weight.map(|_| FilledSurfaceBoundaryCondition::Tangent { weight })
            }
            Condition::Curvature(weight) => {
                weight.map(|_| FilledSurfaceBoundaryCondition::Curvature { weight })
            }
            Condition::Unknown(_) => None,
        })
        .collect::<Option<_>>()
        .unwrap_or_default()
}
