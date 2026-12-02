// SPDX-License-Identifier: Apache-2.0
//! The edges of operand groups as selections of the feature arena.

use super::group_edges::GroupEdges;
use super::{
    edge_flange_edges, edge_group, fillet_scope_groups, hem_edges, surface_patch_edges,
    treatment_group, DesignConstructionOperandGroup, DesignEdgeIdentityOperand, DesignEdgeOperand,
    EdgeTreatmentInputs, ScopeGroupSelection, ScopeTreatmentGroup, ScopeTreatmentInputs,
};
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::features::selections::EdgeSelection;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::{
    design::ids::FeatureId,
    features::{Feature, FeatureDefinition, FeatureOperation},
};
use std::collections::HashMap;

impl GroupEdges {
    /// The edges as the selection of the group `native` of a feature.
    pub(crate) fn arena(&self, feature: &FeatureId, native: &str) -> EdgeSelection {
        let selection = match self {
            Self::Unread => None,
            Self::Unresolved => Some(EdgeSelection::Unresolved),
            Self::Current(edges) => Some(EdgeSelection::Edges(edges.clone())),
            Self::State {
                state_id,
                slots,
                unresolved,
                ..
            } => {
                let prefix = crate::ids::feature_input_prefix(feature, *state_id);
                let state = crate::ids::feature_input_topology_id(feature, *state_id);
                let edges = slots
                    .iter()
                    .map(|slot| crate::ids::history_input_edge_id(&prefix, *slot))
                    .collect();
                let native = native.to_owned();
                if unresolved.is_empty() {
                    EdgeSelection::historical(state, edges, native).ok()
                } else {
                    EdgeSelection::historical_partial(state, edges, unresolved.clone(), native).ok()
                }
            }
        };
        selection.unwrap_or_else(|| EdgeSelection::Native(native.to_owned()))
    }
}

/// Copy the edges that `groups` states into the treatments of `features` that
/// leave members open.
pub(crate) fn copy_treatments(features: &mut [Feature], groups: &HashMap<String, GroupEdges>) {
    for feature in features {
        let id = &feature.id;
        feature
            .evaluation
            .edit(|definition, _| copy_treatment(definition, id, groups));
    }
}

pub(crate) fn copy_treatment(
    definition: &mut FeatureDefinition,
    feature: &FeatureId,
    groups: &HashMap<String, GroupEdges>,
) {
    let (FeatureDefinition::Operation(operation)
    | FeatureDefinition::PostProcess { operation, .. }) = definition;
    let selections: Vec<&mut EdgeSelection> = match operation {
        FeatureOperation::Fillet { groups } => groups.iter_mut().map(|g| &mut g.edges).collect(),
        FeatureOperation::Chamfer { groups, .. } => {
            groups.iter_mut().map(|g| &mut g.edges).collect()
        }
        _ => return,
    };
    for selection in selections {
        let native = match &*selection {
            EdgeSelection::Native(native) => native.clone(),
            EdgeSelection::HistoricalPartial { native, .. } => native.as_str().to_owned(),
            _ => continue,
        };
        if let Some(edges) = groups.get(&native) {
            *selection = edges.arena(feature, &native);
        }
    }
}

pub(in crate::design) fn resolved_edge_group(
    group: &DesignConstructionOperandGroup,
    groups: &[DesignConstructionOperandGroup],
    operands: &[DesignEdgeOperand],
    identity_operands: &[DesignEdgeIdentityOperand],
    previous_state_id: Option<i64>,
    feature_id: &FeatureId,
    ctx: &DecodeContext<'_>,
) -> Result<EdgeSelection, CodecError> {
    Ok(edge_group(
        group,
        groups,
        operands,
        identity_operands,
        previous_state_id,
        ctx,
    )?
    .arena(feature_id, &group.id))
}

#[derive(Clone, Copy)]
pub(in crate::design) struct EdgeGroupTransition<'a> {
    pub(in crate::design) previous_state_id: Option<i64>,
    pub(in crate::design) feature_id: &'a FeatureId,
}

pub(in crate::design) fn resolved_surface_patch_edge_group(
    group: &DesignConstructionOperandGroup,
    groups: &[DesignConstructionOperandGroup],
    operands: &[DesignEdgeOperand],
    identity_operands: &[DesignEdgeIdentityOperand],
    face_boundaries: &[crate::records::topology::historical_context::AsmFaceBoundary],
    transition: EdgeGroupTransition<'_>,
    ctx: &DecodeContext<'_>,
) -> Result<EdgeSelection, CodecError> {
    Ok(surface_patch_edges(
        group,
        groups,
        operands,
        identity_operands,
        face_boundaries,
        transition.previous_state_id,
        ctx,
    )?
    .arena(transition.feature_id, &group.id))
}

pub(in crate::design) fn resolved_edge_flange_group(
    group: &DesignConstructionOperandGroup,
    groups: &[DesignConstructionOperandGroup],
    operands: &[DesignEdgeOperand],
    identity_operands: &[DesignEdgeIdentityOperand],
    previous_state_id: Option<i64>,
    feature_id: &FeatureId,
    ctx: &DecodeContext<'_>,
) -> Result<EdgeSelection, CodecError> {
    Ok(edge_flange_edges(
        group,
        groups,
        operands,
        identity_operands,
        previous_state_id,
        ctx,
    )?
    .arena(feature_id, &group.id))
}

pub(in crate::design) fn resolved_hem_edge_group(
    group: &DesignConstructionOperandGroup,
    groups: &[DesignConstructionOperandGroup],
    operands: &[DesignEdgeOperand],
    identity_operands: &[DesignEdgeIdentityOperand],
    previous_state_id: Option<i64>,
    feature_id: &FeatureId,
    ctx: &DecodeContext<'_>,
) -> Result<EdgeSelection, CodecError> {
    Ok(hem_edges(
        group,
        groups,
        operands,
        identity_operands,
        previous_state_id,
        ctx,
    )?
    .arena(feature_id, &group.id))
}

#[cfg(test)]
pub(in crate::design) fn resolved_edge_treatment_group(
    group: &DesignConstructionOperandGroup,
    groups: &[DesignConstructionOperandGroup],
    operands: &[DesignEdgeOperand],
    identity_operands: &[DesignEdgeIdentityOperand],
    previous_state_id: Option<i64>,
    feature_id: &FeatureId,
    treatment_radius: Option<f64>,
) -> Result<EdgeSelection, CodecError> {
    crate::test_support::with_decode_context(|decode_ctx| {
        resolved_edge_treatment_group_with_corners(
            group,
            EdgeTreatmentInputs {
                groups,
                operands,
                identity_operands,
                vertex_operands: &[],
                histories: &[],
                previous_state_id,
                feature_id,
                treatment_radius,
            },
            decode_ctx,
            &mut Vec::new(),
        )
    })
}

pub(in crate::design) fn resolved_edge_treatment_group_with_corners(
    group: &DesignConstructionOperandGroup,
    input: EdgeTreatmentInputs<'_>,
    ctx: &DecodeContext<'_>,
    losses: &mut Vec<LossNote>,
) -> Result<EdgeSelection, CodecError> {
    Ok(treatment_group(group, input, None, ctx, losses)?.arena(input.feature_id, &group.id))
}

pub(in crate::design) fn resolved_fillet_scope_groups(
    scope_groups: &[ScopeTreatmentGroup<'_>],
    input: ScopeTreatmentInputs<'_>,
    ctx: &DecodeContext<'_>,
) -> Result<Vec<Option<ScopeGroupSelection<EdgeSelection>>>, CodecError> {
    let selections = fillet_scope_groups(scope_groups, input, ctx)?;
    Ok(scope_groups
        .iter()
        .zip(selections)
        .map(|(scope_group, selection)| {
            let (group, selection) = scope_group.group.zip(selection)?;
            Some(ScopeGroupSelection {
                edges: selection.edges.arena(input.feature_id, &group.id),
                losses: selection.losses,
            })
        })
        .collect())
}
