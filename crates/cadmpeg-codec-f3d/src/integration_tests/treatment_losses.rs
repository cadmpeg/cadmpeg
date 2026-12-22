// SPDX-License-Identifier: Apache-2.0

use crate::design::edge_resolve::group_edges::{self, GroupEdges};
use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use crate::records::topology::construction::DesignConstructionOperandGroup;
use crate::records::topology::edge_identity::{DesignEdgeOperand, ReplacedFirstSide};
use cadmpeg_core::serde_erase::json;
use std::collections::HashSet;

/// A group of the Fillet at record 1 with edge operands as members.
fn edge_group(record: u32, members: &[u32]) -> DesignConstructionOperandGroup {
    let offsets = (0..members.len())
        .map(|ordinal| 11 * ordinal)
        .collect::<Vec<_>>();
    json::from_value(cadmpeg_core::json!({
        "id": format!("f3d:test/Design/BulkStream.dat:group-{record}"), "scope_record_index": 1, "scope_reference_ordinal": 0,
        "record_index": record, "byte_offset": 0, "class_tag": "300",
        "members": members, "member_offsets": offsets,
        "frame": { "layout": "counted", "member_count_offset": 0,
            "identity_record_index": 9, "identity_record_offset": 0,
            "opaque_index": 1, "opaque_index_offset": 18,
            "opaque_scalar": 1.0, "opaque_scalar_offset": 22, "variant": false },
        "role": 0x10_0000_0000u64, "role_offset": 0,
        "paired_class_tag": "258", "paired_byte_offset": 0
    }))
    .unwrap()
}

/// An edge operand whose first side names no edge. Its operation deletes the
/// edges 10 and 11.
fn edge_operand(index: u32) -> DesignEdgeOperand {
    let reference_contexts = [1, 2].map(|face| {
        cadmpeg_core::json!({
            "reference_ordinal": face - 1,
            "preceding_faces": [format!("f3d:brep:entity#{face}")],
            "result_faces": [], "result_shared_edge_slots": [],
            "shared_edge_slots": [], "changed_shared_edge_slots": [],
            "changed_reference_edge_slots": [10, 11]
        })
    });
    let recipe_sides = [0, 1].map(|_| {
        cadmpeg_core::json!({
            "field_count": 1, "header_value": 0, "scalars": [], "payload_prefix": [], "payload_entry_count": 0, "entries": []
        })
    });
    json::from_value(cadmpeg_core::json!({
        "id": format!("f3d:test/Design/BulkStream.dat:edge-operand#{index}"),
        "scope_record_index": 1, "scope_reference_ordinal": 0,
        "record_index": index, "byte_offset": 0, "class_tag": "297",
        "paired_byte_offset": 16, "paired_class_tag": "259",
        "recipe_record_index": index + 3, "recipe_record_byte_offset": 32,
        "recipe_id": "f3d:test/Design/BulkStream.dat:recipe", "recipe_prefix_offset": 43, "recipe_prefix_bytes": "",
        "recipe_references": [], "recipe_program_offset": 0, "recipe_program": [],
        "recipe_structure": { "root": 2, "sides": recipe_sides },
        "recipe_reference_contexts": reference_contexts,
        "transition_deleted_edge_slots": [10, 11],
        "next_record_index": index + 4, "next_byte_offset": 160
    }))
    .unwrap()
}

#[test]
fn edge_resolve_deleted_set_assumption_reaches_decode_losses() {
    let scope: DesignParameterScope = json::from_value(cadmpeg_core::json!({
        "id": "f3d:test/Design/BulkStream.dat:scope", "byte_offset": 0, "class_tag": "300",
        "record_index": 1, "frame_length": 200, "kind": "Fillet", "kind_offset": 32,
        "feature_ordinal": 1, "feature_ordinal_offset": 128,
        "history_state_id": 8, "history_state_id_offset": 24,
        "previous_history_state_id": 7, "previous_history_state_id_offset": 158,
        "reference_count_offset": 9, "reference_members": [2], "reference_member_offsets": [14],
        "fixed_fillet_parameters": { "groups": [{
            "radii": [0.3], "radius_record_indexes": [5], "radius_offsets": [0],
            "intermediate_parameters": [], "intermediate_parameter_record_indexes": [],
            "intermediate_parameter_offsets": []
        }] },
        "paired_class_tag": "261", "paired_byte_offset": 200
    }))
    .unwrap();
    let group = edge_group(2, &[10, 11]);
    let operands = [10, 11].map(edge_operand);
    for (resolved, expected_notes) in [(None, 1), (Some(99), 0), (Some(10), 0)] {
        let mut operands = operands.clone();
        operands[0].resolved_edge_slot = resolved;
        let mut losses = Vec::new();
        let sources = group_edges::Sources {
            scopes: std::slice::from_ref(&scope),
            groups: std::slice::from_ref(&group),
            radius_groups: &[],
            operands: &operands,
            identities: &[],
            vertices: &[],
            owners: &[],
            parameters: &[],
            boundaries: &[],
        };
        let resolved_groups = crate::test_support::with_decode_context(|ctx| {
            group_edges::resolve(ctx, sources, &[], &mut losses)
        })
        .unwrap()
        .into_groups();
        let Some(GroupEdges::State {
            state_id,
            slots,
            unresolved,
            ..
        }) = resolved_groups.get(&group.id)
        else {
            panic!("the group states its historical edges");
        };
        assert_eq!(*state_id, 7);
        if resolved == Some(99) {
            assert_eq!(slots, &[99]);
            assert_eq!(unresolved, &[operands[1].id.clone()]);
        } else {
            assert_eq!(slots, &[10, 11]);
            assert!(unresolved.is_empty());
        }
        // An edge that the node of a member gives leaves the first sides, which
        // read the whole deleted set.
        operands[0].replaced_first_side = Some(ReplacedFirstSide {
            edge_slot: None,
            note: None,
            node_note: None,
        });
        let readings = crate::test_support::with_decode_context(|ctx| {
            let sources = group_edges::Sources {
                operands: &operands,
                scopes: std::slice::from_ref(&scope),
                groups: std::slice::from_ref(&group),
                radius_groups: &[],
                identities: &[],
                vertices: &[],
                owners: &[],
                parameters: &[],
                boundaries: &[],
            };
            group_edges::first_side_readings(ctx, sources, &[])
        })
        .unwrap();
        let reading = &readings[&scope.id];
        assert_eq!(reading.edges[0].complete(), Some((7, &[10, 11][..])));
        assert_eq!(reading.notes.len(), 1);
        assert_eq!(reading.member_edges, [HashSet::new()]);
        assert_eq!(losses.len(), expected_notes);
        if expected_notes == 1 {
            assert_eq!(losses[0],
                crate::loss::F3dLossCode::HistoricalEdgeSelectionDeletedSetAssumed.note(
                    "Group f3d:test/Design/BulkStream.dat:group-2 is read with the assumption that the treated edge set equals the transition-deleted set."
                ));
        }
    }
}

/// The member of the second group gives edge 11 alone, which the members of the
/// first group can also select.
#[test]
fn the_edges_of_single_members_stay_with_their_group() {
    let mut scope = DesignParameterScope::empty(
        "f3d:test/Design/BulkStream.dat:scope",
        DesignFeatureKind::Fillet,
        1,
    );
    scope
        .try_edit(|draft| {
            draft.history_state_id = Some(8);
            draft.previous_history_state_id = Some(7);
            draft.layout_fixture_tail();
        })
        .unwrap();
    let groups = [edge_group(2, &[10, 11]), edge_group(3, &[12])];
    let mut operands = [10, 11, 12].map(edge_operand);
    operands[0].replaced_first_side = Some(ReplacedFirstSide {
        edge_slot: None,
        note: None,
        node_note: None,
    });
    operands[2].resolved_edge_slot = Some(11);
    let readings = crate::test_support::with_decode_context(|ctx| {
        let sources = group_edges::Sources {
            operands: &operands,
            scopes: std::slice::from_ref(&scope),
            groups: &groups,
            radius_groups: &[],
            identities: &[],
            vertices: &[],
            owners: &[],
            parameters: &[],
            boundaries: &[],
        };
        group_edges::first_side_readings(ctx, sources, &[])
    })
    .unwrap();
    assert_eq!(
        readings[&scope.id].member_edges,
        [HashSet::new(), HashSet::from([11])]
    );
}

/// The fillet of the save rounds one edge, and its blend names that edge.
#[test]
fn an_edge_reading_that_the_blends_contradict_leaves_no_trace_in_the_decode() {
    use crate::loss::F3dLossCode;
    use crate::test_support::native_fixture::f3d_native;
    let save = || {
        super::decode(
            include_bytes!("../../../../corpus/f3d/combine_join_then_fillet.f3d").to_vec(),
        )
    };
    let plain = save();
    crate::decode::design_intent::inject_edge_reading(|operands, losses| {
        let (operand, edge) = operands
            .iter_mut()
            .find_map(|operand| {
                let edge = operand.resolved_edge_slot?;
                Some((operand, edge))
            })
            .expect("the fillet selects an edge");
        let other = operand
            .preceding_boundary_edge_slots
            .iter()
            .copied()
            .find(|slot| *slot != edge)
            .expect("another edge of the supports");
        let node_note = F3dLossCode::HistoricalEdgeSelectionRecipeNodeAssumed.note("node");
        operand.resolved_edge_slot = Some(other);
        operand.replaced_first_side = Some(ReplacedFirstSide {
            edge_slot: Some(edge),
            note: Some(F3dLossCode::HistoricalEdgeSelectionInferred.note("first side")),
            node_note: Some(node_note.clone()),
        });
        losses.push(node_note);
    });
    let settled = save();
    assert_eq!(settled.ir().design.features, plain.ir().design.features);
    let slots = |result: &cadmpeg_test_support::EditableDecodeResult| {
        f3d_native(result.ir())
            .design_edge_operands
            .iter()
            .map(|operand| operand.resolved_edge_slot)
            .collect::<Vec<_>>()
    };
    assert_eq!(slots(&settled), slots(&plain));
    let mut losses = settled.report().losses.clone();
    let before = losses.len();
    losses.retain(|loss| loss.message != "first side");
    assert_eq!(losses.len() + 1, before);
    assert_eq!(losses, plain.report().losses);
}
