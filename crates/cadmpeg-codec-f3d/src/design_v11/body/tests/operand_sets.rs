// SPDX-License-Identifier: Apache-2.0
//! Operand groups that select more than their members name.

use super::super::super::read::{
    group_picks, held_entity, named, unheld_face_edges, unheld_loop_edges, Read, Together,
};
use super::*;
use cadmpeg_f3d_native::records::topology::construction::DesignGroupSelection;
use cadmpeg_ir::design::selection::{Anchor, Members, Selection, Unordered};
use cadmpeg_ir::geometry::{analytic::CylinderSurface, InlineSurface};

#[test]
fn two_entities_of_a_state_with_one_witness_are_two_picks_of_a_set() {
    // Two faces on one plane, and the two halves of a cylinder.
    let half = |slot| {
        let cylinder = CylinderSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            2.0,
        )
        .unwrap();
        DesignInputEntity {
            witness: Witness {
                surface: Some(InlineSurface::Cylinder(cylinder)),
                ..Witness::default()
            },
            ..face_at(slot, 0.0)
        }
    };
    for faces in [
        vec![face_at(7, 0.0), face_at(10, 0.0)],
        vec![half(7), half(10)],
    ] {
        let mut shell = scope(DesignFeatureKind::Shell);
        shell.input_states = vec![state(4, faces)];
        let mut removed = group(0, 100, &[101], DesignOperandRole::ROLE_0X10);
        removed.selected = Some(DesignGroupSelection {
            entity: DesignGroupEntity::Face,
            state_id: 4,
            member_slots: vec![Some(7)],
            slots: vec![10, 7],
            inferred: false,
            member_evidence: Vec::new(),
        });
        let Together::Held(held) = Read::together::<Unordered>(&shell, &removed) else {
            panic!("expected both faces")
        };
        // Picks of a set without an order sort by slot number.
        assert_eq!(
            held.as_slice()
                .iter()
                .filter_map(held_entity)
                .map(|(_, slot)| slot)
                .collect::<Vec<_>>(),
            [7, 10]
        );
    }
}

#[test]
fn a_tangent_chain_does_not_read_the_seeds_of_an_unheld_set_as_its_result() {
    let seeds = Members::<_, Unordered>::new(vec![named(PickTarget::Native { within: None }, 101)])
        .unwrap();
    let selection = Selection {
        at: Anchor::Input,
        picks: group_picks(seeds, None),
        native: None,
    };
    let chained = expanded(selection, true, &mut BTreeMap::default());
    assert!(matches!(chained.picks, Picks::Rule { resolved: None, .. }));
}

#[test]
fn the_edges_of_an_unheld_set_do_not_read_as_the_edges_of_its_seeds_alone() {
    let edges = SelectionRule::Of {
        kind: NameKind::Edge,
    };
    let seeds = Members::<_, Unordered>::new(vec![named(PickTarget::Native { within: None }, 101)])
        .unwrap();
    for (rule, unheld) in [
        (edges, unheld_face_edges()),
        (SelectionRule::LoopEdges, unheld_loop_edges()),
    ] {
        for (picks, expected) in [
            (group_picks(seeds.clone(), None), &unheld),
            (group_picks(seeds.clone(), Some(seeds.clone())), &rule),
            (Picks::Named(seeds.clone()), &rule),
        ] {
            let selection = Selection {
                at: Anchor::Input,
                picks,
                native: None,
            };
            let ruled = ruled(selection, &rule);
            let Picks::Rule { terms, .. } = &ruled.picks else {
                panic!("expected a rule")
            };
            assert_eq!(terms.len(), 1);
            assert_eq!(&terms[0].rule, expected);
            assert_eq!(terms[0].seeds, seeds);
        }
    }
}
