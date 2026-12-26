// SPDX-License-Identifier: Apache-2.0
//! Pieces of one selected face that an offset joins.

use super::super::selected_in_topologies;
use super::{binding, member, offset, plane};
use crate::test_support::history::{delta_state, unlocated_recipe_reference};
use cadmpeg_f3d_native::history_records::{
    AsmDeltaState, AsmHistoricalEntityDelta, AsmHistoricalRowsDelta, AsmHistoricalTopology,
    AsmHistoricalTopologyDelta, AsmHistoricalTransition, AsmHistory,
};

const MEMBER: u32 = 21;

struct Faces {
    updated: &'static [i64],
    deleted: &'static [i64],
}

const UNCHANGED: Faces = Faces {
    updated: &[],
    deleted: &[],
};
const TOUCHED: Faces = Faces {
    updated: &[10, 40],
    deleted: &[],
};
const JOINED: Faces = Faces {
    updated: &[10, 20],
    deleted: &[40],
};

fn state(state_id: i64, last: i64, faces: &Faces) -> AsmDeltaState {
    let older = (state_id > 1).then_some(state_id - 1);
    AsmDeltaState {
        previous_ref: (state_id < last).then_some(state_id + 1),
        next_ref: older,
        transition: Some(AsmHistoricalTransition {
            geometry_unchanged: false,
            previous_state_id: older,
            records: AsmHistoricalEntityDelta::default(),
            topology: AsmHistoricalTopologyDelta {
                faces: AsmHistoricalEntityDelta {
                    updated: faces.updated.to_vec(),
                    deleted: faces.deleted.to_vec(),
                    ..Default::default()
                },
                ..Default::default()
            },
            record_revisions: Vec::new(),
            rows: AsmHistoricalRowsDelta::default(),
        }),
        ..delta_state(
            format!("f3d:test:state#{state_id}"),
            "f3d:test:history#1",
            state_id,
        )
    }
}

fn select(steps: &[Faces], named: &[i64]) -> Option<Vec<i64>> {
    let input = AsmHistoricalTopology {
        faces: vec![10, 20, 40].into(),
        face_surfaces: vec![binding(10, 100), binding(20, 200), binding(40, 400)].into(),
        surface_planes: vec![plane(100, 0.0), plane(200, 5.0), plane(400, 0.0)].into(),
        ..AsmHistoricalTopology::default()
    };
    let output = AsmHistoricalTopology {
        faces: vec![10, 20].into(),
        face_surfaces: vec![binding(10, 110), binding(20, 210)].into(),
        surface_planes: vec![plane(110, 2.0), plane(210, 5.0)].into(),
        ..AsmHistoricalTopology::default()
    };
    let last = i64::try_from(steps.len()).unwrap() + 1;
    let mut states = vec![state(1, last, &UNCHANGED)];
    states.extend(
        (2..)
            .zip(steps)
            .map(|(state_id, faces)| state(state_id, last, faces)),
    );
    let history = AsmHistory::new("f3d:test:history#1".into(), 0, None, false, states);
    let mut operand = member(MEMBER, "bounded_face", &[]);
    operand.recipe_references = vec![unlocated_recipe_reference(0, "1", 7, named)];
    let states = history.states();
    selected_in_topologies(
        &[MEMBER],
        &offset(2.0),
        &history,
        (states.last().unwrap(), &states[0]),
        (&input, &output),
        &[&operand],
    )
}

#[test]
fn a_member_that_names_each_joined_piece_selects_all_of_them() {
    assert_eq!(select(&[JOINED], &[10, 40]), Some(vec![10, 40]));
}

#[test]
fn a_piece_that_an_earlier_transition_updates_counts_as_deleted() {
    assert_eq!(select(&[TOUCHED, JOINED], &[10, 40]), Some(vec![10, 40]));
}

#[test]
fn a_member_that_does_not_name_a_joined_piece_selects_the_face_that_stays() {
    assert_eq!(select(&[JOINED], &[10]), Some(vec![10]));
}
