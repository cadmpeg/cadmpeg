// SPDX-License-Identifier: Apache-2.0
//! Connected wire carriers, using vertex identities rather than coordinates.

use crate::writer::{refs, Emitter, Ref};
use cadmpeg_ir::disjoint_set::{groups, labels};
use cadmpeg_ir::topology::Edge;

/// Writes one wireframe model of the edges of `wires`, with a set for each
/// connected part of each wire. `None` where no wire has an edge.
pub(super) fn wireframe_model(emitter: &mut Emitter, wires: &[Vec<(Ref, &Edge)>]) -> Option<Ref> {
    let sets = wires
        .iter()
        .flat_map(|edges| connected_components(edges))
        .map(|part| emitter.emit("CONNECTED_EDGE_SET", &format!("'',{}", refs(&part))))
        .collect::<Vec<_>>();
    (!sets.is_empty())
        .then(|| emitter.emit("EDGE_BASED_WIREFRAME_MODEL", &format!("'',{}", refs(&sets))))
}

fn connected_components(edges: &[(Ref, &Edge)]) -> Vec<Vec<Ref>> {
    let uses = edges
        .iter()
        .enumerate()
        .flat_map(|(index, (_, edge))| edge.vertices().into_iter().map(move |at| (index, at)));
    groups(&labels(edges.len(), uses))
        .into_iter()
        .map(|part| part.into_iter().map(|index| edges[index].0).collect())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::connected_components;
    use crate::writer::Ref;
    use cadmpeg_ir::{
        ids::{EdgeId, VertexId},
        topology::Edge,
    };

    #[test]
    fn components_follow_topological_vertices_including_bridges_branches_and_cycles() {
        let carrier = cadmpeg_ir::examples::unit_cube()
            .expect("cube")
            .geometry
            .edges[0]
            .carrier
            .clone();
        let edge = |id: usize, start: usize, end: usize| Edge {
            ends: Some(cadmpeg_ir::topology::EdgeEnds::new(
                VertexId::mint(format!("test:model:vertex#{start}")).expect("vertex id"),
                VertexId::mint(format!("test:model:vertex#{end}")).expect("vertex id"),
            )),
            ..Edge::new(
                EdgeId::mint(format!("test:model:edge#{id}")).expect("edge id"),
                carrier.clone(),
            )
        };
        let edges = [
            edge(1, 1, 2),
            edge(2, 3, 4),
            edge(3, 2, 3),
            edge(4, 4, 1),
            edge(5, 2, 5),
            edge(6, 6, 7),
            edge(7, 7, 7),
        ];
        let emitted = edges
            .iter()
            .enumerate()
            .map(|(i, edge)| (Ref(cadmpeg_core::decode::u64_from_index(i) + 1), edge))
            .collect::<Vec<_>>();
        assert_eq!(
            connected_components(&emitted),
            vec![
                vec![Ref(1), Ref(2), Ref(3), Ref(4), Ref(5)],
                vec![Ref(6), Ref(7)]
            ]
        );
        assert!(connected_components(&[]).is_empty());
    }
}
