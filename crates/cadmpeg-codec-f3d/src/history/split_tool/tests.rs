// SPDX-License-Identifier: Apache-2.0

use super::super::face_operand_history::{
    bind_historical_face_operand_candidates, FaceOperandTransition,
};
use super::tool_faces;
use crate::design::decode::dimension_frames::decode_recipe_references;
use crate::history::face_recipe::MAX_FACE_RECIPE_MATCH_WORK;
use crate::history::fallback_face::Withdrawals;
use crate::loss::F3dLossCode;
use crate::test_support::history::{
    cut_history, edge_sample, face_name_tag, plane_faces_from, PlaneFace,
};
use cadmpeg_core::decode::{BudgetExhausted, WorkBudget};
use cadmpeg_core::serde_erase::json;
use cadmpeg_f3d_native::history_records::{
    AsmHistoricalRelation, AsmHistoricalTopology, HeldTopologies,
};
use cadmpeg_f3d_native::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use cadmpeg_f3d_native::records::recipes::ConstructionRecipeKind;
use cadmpeg_f3d_native::records::topology::face::DesignFaceOperand;
use cadmpeg_ir::math::Point3;

/// The record index word of the recipe: a reference of its further item.
const ITEM_REFERENCE: i32 = 6;

/// A body slot with its horizontal square faces, each a slot and a height.
type Body<'a> = (i64, &'a [(i64, f64)]);

/// Faces 31 and 32 are the two pieces of the named face, at height 5.
const WHOLE: Body<'static> = (1, &[(31, 5.0), (32, 5.0), (33, 3.0), (34, 6.0)]);
const LOWER: Body<'static> = (1, &[(33, 3.0), (35, 5.0)]);
const UPPER: Body<'static> = (2, &[(36, 5.0), (34, 6.0)]);

fn topology(bodies: &[Body<'_>], first: i64) -> AsmHistoricalTopology {
    let square = vec![(0.0, 0.0), (4.0, 0.0), (4.0, 4.0), (0.0, 4.0)];
    let mut faces = bodies
        .iter()
        .flat_map(|(_, faces)| *faces)
        .map(|&(face, height)| (face, height, vec![square.clone()]))
        .collect::<Vec<PlaneFace>>();
    faces.sort_by_key(|(face, ..)| *face);
    let mut topology = plane_faces_from(&faces, first);
    for &(body, faces) in bodies {
        let (region, shell) = (body + 100, body + 200);
        topology.bodies.push(body);
        topology.regions.push(region);
        topology.shells.push(shell);
        let row = |owner_ref, member_refs| AsmHistoricalRelation {
            owner_ref,
            member_refs,
        };
        topology.body_regions.push(row(body, vec![region]));
        topology.region_shells.push(row(region, vec![shell]));
        let faces = faces.iter().map(|(face, _)| *face).collect();
        topology.shell_faces.push(row(shell, faces));
    }
    topology
}

/// The state before the step. Face 33 carries the name with a further
/// reference, face 34 a part of it.
fn before(bodies: &[Body<'_>]) -> AsmHistoricalTopology {
    let mut topology = topology(bodies, 10_000);
    let names: [(i64, &[i64]); 4] = [(31, &[7, 9]), (32, &[7, 9]), (33, &[7, 8, 9]), (34, &[9])];
    for (face, references) in names {
        topology
            .persistent_subentity_tags
            .push(face_name_tag(face, "2", references));
    }
    topology
}

fn after(bodies: &[Body<'_>]) -> AsmHistoricalTopology {
    topology(bodies, 20_000)
}

/// Reference `ordinal` of the scope, without a group as the decoder reads the
/// members of a tool group: a recipe with one name of the references 7 and 9 and
/// one further item.
fn tool_operand(ordinal: u32) -> DesignFaceOperand {
    let mut prefix = vec![0; 10];
    for word in [1_u32, 3, 1, 1, 1] {
        prefix.extend_from_slice(&word.to_le_bytes());
    }
    prefix.extend_from_slice(b"2");
    for word in [0_u32, 2, 7, 9, 0, 1, 1, 0, 0, 3, 4, 6, 9, 0] {
        prefix.extend_from_slice(&word.to_le_bytes());
    }
    let mut operand: DesignFaceOperand = json::from_value(cadmpeg_core::json!({
        "id": "f3d:test:face-operand#21", "scope_record_index": 10,
        "scope_reference_ordinal": ordinal, "record_index": 21, "byte_offset": 0,
        "class_tag": "282", "paired_byte_offset": 12, "paired_class_tag": "259",
        "recipe_record_index": 24, "recipe_record_byte_offset": 24,
        "recipe_id": "f3d:test:recipe#22", "recipe_prefix_offset": 35,
        "recipe_prefix_bytes": "", "recipe_references": [],
        "recipe_kind": "face", "recipe_program_offset": 0,
        "recipe_program": [0, 0], "recipe_node_offsets": [],
        "recipe_nodes": [], "next_record_index": 23, "next_byte_offset": 36
    }))
    .unwrap();
    assert_eq!(operand.group_record_index(), None);
    operand.recipe_references = decode_recipe_references(&prefix, 0);
    operand.recipe_prefix_bytes = prefix.into();
    let references = operand.recipe_references.iter();
    assert_eq!(
        references
            .map(|reference| reference.design_reference)
            .collect::<Vec<_>>(),
        [7, 9]
    );
    operand
}

fn tool(before: &AsmHistoricalTopology, after: &AsmHistoricalTopology) -> Vec<i64> {
    let work = WorkBudget::new(MAX_FACE_RECIPE_MATCH_WORK);
    tool_faces(&tool_operand(1), before, after, &work).unwrap()
}

/// f3d.md: the tool is the set of the fully named faces in the plane of the cut.
#[test]
fn the_pieces_of_the_named_face_are_the_tool_of_the_cut_in_their_plane() {
    assert_eq!(tool(&before(&[WHOLE]), &after(&[LOWER, UPPER])), [31, 32]);
    let lower: Body<'_> = (1, &[(36, 5.0), (34, 6.0)]);
    let upper: Body<'_> = (2, &[(33, 3.0), (35, 5.0)]);
    assert_eq!(tool(&before(&[WHOLE]), &after(&[lower, upper])), [31, 32]);
}

#[test]
fn a_step_without_a_cut_in_the_plane_of_the_names_states_no_tool() {
    let none = Vec::<i64>::new();
    let whole = before(&[WHOLE]);
    let cases: [(&str, &[Body<'_>]); 6] = [
        ("no body is inserted", &[LOWER]),
        ("the body stays on both sides", &[WHOLE, UPPER]),
        (
            "the inserted body lies on the same side",
            &[LOWER, (2, &[(36, 5.0), (34, 4.0)])],
        ),
        (
            "the inserted body lies on both sides",
            &[LOWER, (2, &[(36, 5.0), (34, 6.0), (37, 4.0)])],
        ),
        (
            "the inserted body has no face in the plane",
            &[LOWER, (2, &[(36, 5.5), (34, 6.0)])],
        ),
        (
            "the kept body has no face in the plane",
            &[(1, &[(33, 3.0), (35, 4.5)]), UPPER],
        ),
    ];
    for (case, bodies) in cases {
        assert_eq!(tool(&whole, &after(bodies)), none, "{case}");
    }
    let one_sided = before(&[(1, &[(31, 5.0), (32, 5.0), (33, 3.0)])]);
    assert_eq!(tool(&one_sided, &after(&[LOWER, UPPER])), none);
}

#[test]
fn an_edge_that_bulges_across_the_plane_refuses_the_piece() {
    let mut after = after(&[LOWER, UPPER]);
    let edge = after.edges.iter().copied().min().unwrap();
    after
        .edge_samples
        .push(edge_sample(edge, Point3::new(2.0, 0.0, 5.5), None));
    assert_eq!(tool(&before(&[WHOLE]), &after), Vec::<i64>::new());
}

#[test]
fn named_faces_in_two_planes_state_no_tool() {
    let mut before = before(&[WHOLE]);
    before
        .persistent_subentity_tags
        .push(face_name_tag(34, "2", &[7, 9]));
    assert_eq!(tool(&before, &after(&[LOWER, UPPER])), Vec::<i64>::new());
}

#[test]
fn a_face_that_lacks_a_name_of_the_recipe_is_not_a_tool() {
    let mut operand = tool_operand(1);
    let mut second = operand.recipe_references[0].clone();
    second.token = "4".to_owned();
    second.token_offset += 40;
    second.design_reference = 11;
    operand.recipe_references.push(second);
    let mut before = before(&[WHOLE]);
    before
        .persistent_subentity_tags
        .push(face_name_tag(31, "4", &[11]));
    let work = WorkBudget::new(MAX_FACE_RECIPE_MATCH_WORK);
    let faces = tool_faces(&operand, &before, &after(&[LOWER, UPPER]), &work).unwrap();
    assert_eq!(faces, [31]);
}

#[test]
fn a_recipe_with_nodes_or_without_budget_states_no_tool() {
    let (before, after) = (before(&[WHOLE]), after(&[LOWER, UPPER]));
    let read = |operand: &DesignFaceOperand, work: usize| {
        tool_faces(operand, &before, &after, &WorkBudget::new(work))
    };
    let mut operand = tool_operand(1);
    assert!(matches!(read(&operand, 0), Err(BudgetExhausted)));
    operand.recipe_program = vec![0, -1];
    assert_eq!(
        read(&operand, MAX_FACE_RECIPE_MATCH_WORK).ok(),
        Some(vec![31, 32])
    );
    operand.recipe_program = vec![0, 0, 4];
    assert_eq!(
        read(&operand, MAX_FACE_RECIPE_MATCH_WORK).ok(),
        Some(Vec::new())
    );
    operand.recipe_program = vec![0, 0];
    operand.recipe_kind = ConstructionRecipeKind::BoundedFace;
    assert_eq!(
        read(&operand, MAX_FACE_RECIPE_MATCH_WORK).ok(),
        Some(Vec::new())
    );
}

/// The tool faces that reference `ordinal` of the scope binds with the terminal
/// word `terminal`, and the messages of its losses.
fn bound_faces(ordinal: u32, terminal: i32) -> (Vec<i64>, Vec<String>) {
    let previous = before(&[WHOLE]);
    let histories = [cut_history(previous.clone(), after(&[LOWER, UPPER]))];
    let [history] = &histories;
    let scope =
        DesignParameterScope::try_empty("f3d:test:scope#10", DesignFeatureKind::Split, 10).unwrap();
    let mut operand = tool_operand(ordinal);
    operand.recipe_program = vec![0, terminal];
    let recipe = operand.recipe_id.clone();
    let mut withdrawals = Withdrawals::default();
    let state_index = crate::history::state_index::StateIndex::new(std::sync::Arc::new(previous));
    bind_historical_face_operand_candidates(
        &mut operand,
        &FaceOperandTransition {
            scope: &scope,
            history,
            state: &history.states()[0],
            previous: &history.states()[1],
            topology: state_index.topology(),
            held: &HeldTopologies::new(&histories),
        },
        &[],
        &std::iter::once((recipe.as_str(), ITEM_REFERENCE)).collect(),
        &state_index,
        &mut crate::history::topology_cache::TopologyQueryCache::default(),
        &mut withdrawals,
    )
    .unwrap();
    let own_name = F3dLossCode::FeatureFaceRecipeOwnNameAssumed.kind();
    let losses = withdrawals.losses.into_iter().map(|loss| {
        assert_eq!(loss.code, own_name, "{}", loss.message);
        loss.message
    });
    (operand.resolved_face_slots, losses.collect())
}

/// DR-118: a face recipe at reference zero has no tool group.
#[test]
fn a_member_of_the_tool_group_with_a_further_item_binds_and_charges_its_reading() {
    for (ordinal, terminal) in [(1, 0), (1, -1), (2, 0)] {
        let (faces, losses) = bound_faces(ordinal, terminal);
        assert_eq!(faces, [31, 32]);
        let [loss] = losses.as_slice() else {
            panic!("one loss: {losses:?}")
        };
        assert!(
            loss.contains("f3d:test:face-operand#21") && loss.contains("31, 32"),
            "{loss}"
        );
    }
    assert_eq!(bound_faces(0, 0), (Vec::new(), Vec::new()));
}
