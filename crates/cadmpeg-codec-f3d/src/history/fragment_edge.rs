// SPDX-License-Identifier: Apache-2.0

use cadmpeg_f3d_native::records::topology::historical_context::DesignEdgeRecipeReferenceContext;
use std::collections::{BTreeMap, BTreeSet};

fn side_one_ordinals(
    structure: Option<
        &cadmpeg_f3d_native::records::topology::edge_recipe::DesignEdgeRecipeStructure,
    >,
) -> Option<Vec<usize>> {
    let [side, _] = structure?.two_sides()?;
    side.reference_ordinals()
        .filter(|ordinals| ordinals.len() >= 2)
}

fn common_edge(
    structure: Option<
        &cadmpeg_f3d_native::records::topology::edge_recipe::DesignEdgeRecipeStructure,
    >,
    candidate_boundary_edges: &[i64],
    transition_deleted_edges: &[i64],
    required_edges: Option<&[i64]>,
    mut lane: impl FnMut(usize) -> Option<BTreeMap<i64, BTreeSet<i64>>>,
) -> Option<super::edge_operand_history::SideOneEdge> {
    let ordinals = side_one_ordinals(structure)?;
    let lanes = ordinals
        .into_iter()
        .map(lane)
        .collect::<Option<Vec<BTreeMap<i64, BTreeSet<i64>>>>>()?;
    let common = crate::design::edge_resolve::shared_edge::common_edges(
        lanes
            .iter()
            .map(|edges| Some(edges.keys().copied().collect::<Vec<_>>())),
    )?;
    let common: Vec<i64> = common
        .into_iter()
        .filter(|edge| required_edges.is_none_or(|required| required.contains(edge)))
        .filter(|edge| {
            let mut supports = BTreeSet::new();
            for edges in &lanes {
                if let Some(faces) = edges.get(edge) {
                    supports.extend(faces.iter().copied());
                }
            }
            supports.len() >= 2
        })
        .collect();
    if required_edges.is_some() && common.len() != 1 {
        return None;
    }
    super::reference_edge::side_one_edge(&common, candidate_boundary_edges, |edge| {
        transition_deleted_edges.contains(&edge)
    })
}

pub(crate) fn context_edge(
    operand: &cadmpeg_f3d_native::records::topology::edge_identity::DesignEdgeOperand,
    boundaries: &std::collections::HashMap<
        &str,
        &cadmpeg_f3d_native::records::topology::historical_context::AsmFaceBoundary,
    >,
) -> Option<super::edge_operand_history::SideOneEdge> {
    let lanes =
        cadmpeg_f3d_native::records::dimensions::reference_lanes(&operand.recipe_references);
    let disjoint_names = side_one_ordinals(operand.recipe_structure.as_ref())?
        .into_iter()
        .filter_map(|ordinal| lanes.get(ordinal))
        .any(|lane| super::recipe_index::reference_lane_faces(lane).disjoint_names);
    common_edge(
        operand.recipe_structure.as_ref(),
        &operand.preceding_boundary_edge_slots,
        &operand.transition_deleted_edge_slots,
        disjoint_names.then_some(operand.transition_deleted_edge_slots.as_slice()),
        |ordinal| {
            let context =
                DesignEdgeRecipeReferenceContext::at(&operand.recipe_reference_contexts, ordinal)?;
            if context.preceding_faces.is_empty()
                || context.preceding_faces.len() != context.preceding_face_boundary_ids.len()
            {
                return None;
            }
            let mut edges: BTreeMap<i64, BTreeSet<i64>> = BTreeMap::new();
            for (face, id) in context
                .preceding_faces
                .iter()
                .zip(&context.preceding_face_boundary_ids)
            {
                let face = super::body_closures::stable_ref(face.as_str())?;
                let boundary = boundaries.get(id.as_str())?;
                if boundary.face_slot != face || boundary.loops.is_empty() {
                    return None;
                }
                for face_loop in &boundary.loops {
                    let mut nonempty = false;
                    for coedge in face_loop.boundary.coedges() {
                        edges.entry(coedge.edge_slot).or_default().insert(face);
                        nonempty = true;
                    }
                    if !nonempty {
                        return None;
                    }
                }
            }
            Some(edges)
        },
    )
    .map(|mut edge| {
        edge.inferred |= disjoint_names;
        edge
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadmpeg_core::serde_erase::json;
    use cadmpeg_f3d_native::records::dimensions::DesignRecipeReference;
    use cadmpeg_ir::ids::FaceId;

    #[test]
    fn recipe_reference_disjoint_names_require_one_deleted_common_edge() {
        let mut operand: cadmpeg_f3d_native::records::topology::edge_identity::DesignEdgeOperand =
            json::from_value(cadmpeg_core::json!({
                "id":"f3d:Design/BulkStream.dat:edge-operand#7", "scope_record_index":42,
                "scope_reference_ordinal":0, "record_index":7, "byte_offset":0, "class_tag":"297",
                "paired_byte_offset":16, "paired_class_tag":"259", "recipe_record_index":10,
                "recipe_record_byte_offset":32, "recipe_id":"f3d:test:recipe", "recipe_prefix_offset":43,
                "recipe_prefix_bytes":"", "recipe_references":[], "recipe_program_offset":0,
                "recipe_program":[], "next_record_index":11, "next_byte_offset":160,
            })).unwrap();
        let program = [
            -1, -1, 2, 0, -1, 1, -1, 2, -1, 3, 1, -1, 0, -1, 2, -1, 0, 0, -1, 3, 0, -1, 0, -1, 0,
            -1, 0, 0, -1,
        ];
        operand.recipe_structure =
            crate::design::decode::operands::recipe_structure::edge_recipe_structure(
                &cadmpeg_core::decode::test_support::service_decode_context(),
                &program,
            )
            .unwrap();
        operand.recipe_references = [(0, 0, 10), (0, 40, 20), (80, 80, 40)]
            .into_iter()
            .map(
                |(operand_offset, selector_offset, face)| DesignRecipeReference {
                    selector: 1,
                    selector_offset,
                    operand_offset: Some(operand_offset),
                    token: "2".into(),
                    token_integer: 0,
                    discriminator: 0,
                    token_offset: selector_offset + 8,
                    design_reference: 301,
                    design_reference_offset: selector_offset + 17,
                    candidate_faces: vec![FaceId::mint(cadmpeg_f3d_native::ids::brep_entity_id(
                        face,
                    ))
                    .unwrap()],
                    candidate_edges: vec![],
                    alternate_selector_faces: vec![],
                    alternate_selector_edges: vec![],
                },
            )
            .collect();
        operand.recipe_reference_contexts = cadmpeg_f3d_native::records::dimensions::reference_lanes(&operand.recipe_references)
            .into_iter().enumerate().map(|(ordinal, lane)| {
                let faces = super::super::recipe_index::reference_lane_faces(lane).faces;
                json::from_value(cadmpeg_core::json!({
                    "reference_ordinal":ordinal, "result_faces":[], "result_shared_edge_slots":[],
                    "preceding_face_boundary_ids":faces.iter().map(|f| format!("boundary-{}", super::super::body_closures::stable_ref(f.as_str()).unwrap())).collect::<Vec<_>>(),
                    "preceding_faces":faces, "shared_edge_slots":[], "changed_shared_edge_slots":[],
                })).unwrap()
            }).collect();
        let boundaries: Vec<cadmpeg_f3d_native::records::topology::historical_context::AsmFaceBoundary> =
            [(10, vec![31]), (20, vec![32]), (40, vec![31,32])].into_iter().map(|(face, edges)| {
                json::from_value(cadmpeg_core::json!({
                    "id":format!("boundary-{face}"), "parent":"state-1", "face_slot":face,
                    "loops":[{"loop_slot":face,"coedge_slots":edges.iter().map(|e| e*10+face).collect::<Vec<_>>(),"edge_slots":edges}],
                })).unwrap()
            }).collect();
        let index = boundaries.iter().map(|b| (b.id.as_str(), b)).collect();
        for (deleted, expected) in [
            (vec![31], Some((31, true))),
            (vec![32], Some((32, true))),
            (vec![], None),
            (vec![31, 32], None),
        ] {
            operand.transition_deleted_edge_slots = deleted;
            assert_eq!(
                context_edge(&operand, &index).map(|e| (e.slot, e.inferred)),
                expected
            );
        }
    }
}
