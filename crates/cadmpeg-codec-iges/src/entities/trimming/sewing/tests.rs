// SPDX-License-Identifier: Apache-2.0
use std::collections::{BTreeMap, HashMap};

use cadmpeg_ir::ids::{CoedgeId, EdgeId, LoopId};
use cadmpeg_ir::topology::{Coedge, Sense};

use super::{orient_component, SewingWorkspace};

/// A face glued to itself along an edge that it uses twice in one direction is a
/// Möbius band, which no turn of the face orients.
#[test]
fn a_face_glued_to_itself_in_one_direction_has_one_side() {
    for (second, orientable) in [(Sense::Reversed, true), (Sense::Forward, false)] {
        let edge = EdgeId::mint("test:model:edge#seam").expect("identity grammar");
        let uses = [("first", Sense::Forward), ("second", second)].map(|(key, sense)| {
            let id = CoedgeId::mint(format!("test:model:coedge#{key}")).expect("identity grammar");
            Coedge {
                radial_next: id.clone(),
                id,
                owner_loop: LoopId::mint("test:model:loop#outer").expect("identity grammar"),
                edge: edge.clone(),
                sense,
                pcurves: Vec::new(),
                use_curve: None,
            }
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
