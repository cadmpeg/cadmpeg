// SPDX-License-Identifier: Apache-2.0
use std::collections::{BTreeMap, HashMap};

use cadmpeg_ir::ids::{CoedgeId, EdgeId, LoopId};
use cadmpeg_ir::topology::{Coedge, Sense};

use super::{component_is_closed, orient_component, SewingWorkspace};

#[test]
fn a_face_glued_to_itself_in_one_direction_has_one_side() {
    for (second, orientable) in [(Sense::Reversed, true), (Sense::Forward, false)] {
        let edge = EdgeId::mint("test:model:edge#seam").expect("identity grammar");
        let uses = [("first", Sense::Forward), ("second", second)].map(|(key, sense)| {
            let id = CoedgeId::mint(format!("test:model:coedge#{key}")).expect("identity grammar");
            Coedge::new(
                id.clone(),
                LoopId::mint("test:model:loop#outer").expect("identity grammar"),
                edge.clone(),
                id,
                sense,
            )
        });
        let by_edge = BTreeMap::from([(
            edge.clone(),
            uses.iter().map(|coedge| (0, coedge.id.clone())).collect(),
        )]);
        let mut workspace = SewingWorkspace {
            points: BTreeMap::new(),
            vertices: BTreeMap::new(),
            edges: BTreeMap::new(),
            pcurves: BTreeMap::new(),
            coedges: uses.map(|coedge| (coedge.id.clone(), coedge)).into(),
            loops: BTreeMap::new(),
            faces: BTreeMap::new(),
            face_slots: Vec::new(),
            coedge_by_edge: HashMap::new(),
            face_by_loop: HashMap::new(),
        };
        assert_eq!(
            orient_component(&mut workspace, &[0], &by_edge),
            orientable,
            "{second:?}"
        );
    }
}

#[test]
fn four_use_edge_closes_only_when_balanced() {
    let edge = EdgeId::mint("test:model:edge#shared").expect("identity grammar");
    let loop_id = LoopId::mint("test:model:loop#outer").expect("identity grammar");
    for (senses, expected) in [
        (
            [
                Sense::Forward,
                Sense::Reversed,
                Sense::Forward,
                Sense::Reversed,
            ],
            true,
        ),
        (
            [
                Sense::Forward,
                Sense::Forward,
                Sense::Forward,
                Sense::Reversed,
            ],
            false,
        ),
    ] {
        let mut coedges = BTreeMap::new();
        let mut uses = Vec::new();
        for (i, sense) in senses.into_iter().enumerate() {
            let id = CoedgeId::mint(format!("test:model:coedge#u{i}")).expect("identity grammar");
            coedges.insert(
                id.clone(),
                Coedge::new(id.clone(), loop_id.clone(), edge.clone(), id.clone(), sense),
            );
            uses.push((i / 2, id));
        }
        let by_edge = BTreeMap::from([(edge.clone(), uses)]);
        assert_eq!(
            component_is_closed(&by_edge, &coedges),
            expected,
            "{senses:?}"
        );
    }
}
