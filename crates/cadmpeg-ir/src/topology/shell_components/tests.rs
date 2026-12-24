// SPDX-License-Identifier: Apache-2.0

use super::{connected_faces, Join, ShellArenas};
use crate::document::Topology;
use crate::ids::{BodyId, CoedgeId, EdgeId, LoopId, RegionId, ShellId, SurfaceId, VertexId};
use crate::topology::{
    Coedge, Edge, EdgeCarrier, EdgeEnds, Face, FaceLoops, Loop, LoopBoundary, LoopRing, Region,
    RegionUnstated, Sense, Shell,
};

fn id<T: From<crate::ids::Identity>>(kind: &str, index: usize) -> T {
    crate::ids::Identity::new(format!("test:model:{kind}#{index}"))
        .expect("identity grammar")
        .into()
}

/// One face for each ring of vertices, `(shell, ring)`, with one edge for each
/// pair of vertices that follow each other. A ring of one vertex is a vertex
/// loop, and an empty ring is a face without a loop. One region lists the
/// shells.
fn model(faces: &[(usize, &[usize])]) -> Topology {
    let mut geometry = Topology::default();
    let mut edges: Vec<[usize; 2]> = Vec::new();
    for (index, (shell, ring)) in faces.iter().enumerate() {
        let mut coedges: Vec<CoedgeId> = Vec::new();
        if ring.len() > 1 {
            for (&from, &to) in ring.iter().zip(ring.iter().cycle().skip(1)) {
                let ends = [from.min(to), from.max(to)];
                let edge = edges
                    .iter()
                    .position(|edge| *edge == ends)
                    .unwrap_or_else(|| {
                        edges.push(ends);
                        edges.len() - 1
                    });
                let coedge: CoedgeId = id("coedge", geometry.coedges.len());
                coedges.push(coedge.clone());
                geometry.coedges.push(Coedge {
                    id: coedge.clone(),
                    owner_loop: id("loop", index),
                    edge: id("edge", edge),
                    radial_next: coedge,
                    sense: Sense::Forward,
                    pcurves: Vec::new(),
                    use_curve: None,
                });
            }
        }
        let boundary = match ring {
            [] => None,
            [vertex] => Some(LoopBoundary::Vertex {
                vertex: id("vertex", *vertex),
                pcurves: Vec::new(),
            }),
            _ => Some(LoopBoundary::Ring(
                LoopRing::new(coedges, Vec::new()).expect("a ring of coedges"),
            )),
        };
        let loops: Vec<LoopId> = boundary.iter().map(|_| id("loop", index)).collect();
        geometry.loops.extend(boundary.map(|boundary| Loop {
            id: id("loop", index),
            face: id("face", index),
            boundary,
        }));
        geometry.faces.push(Face {
            id: id("face", index),
            shell: id("shell", *shell),
            surface: id::<SurfaceId>("surface", index),
            sense: Sense::Forward,
            loops: FaceLoops::unspecified(loops),
            name: None,
            color: None,
            tolerance: None,
        });
    }
    geometry.edges = edges
        .iter()
        .enumerate()
        .map(|(index, [start, end])| Edge {
            id: id::<EdgeId>("edge", index),
            carrier: EdgeCarrier::Free,
            ends: Some(EdgeEnds::new(
                id::<VertexId>("vertex", *start),
                id("vertex", *end),
            )),
            tolerance: None,
        })
        .collect();
    let shells = faces.iter().map(|(shell, _)| shell + 1).max().unwrap_or(0);
    geometry.shells = (0..shells)
        .map(|shell| Shell::new(id("shell", shell), id("region", 0)))
        .collect();
    geometry.regions = vec![Region::new(
        id::<RegionId>("region", 0),
        id::<BodyId>("body", 0),
        (0..shells).map(|shell| id("shell", shell)).collect(),
    )];
    geometry
}

fn groups(faces: &[(usize, &[usize])], join: Join) -> Vec<usize> {
    let model = model(faces);
    connected_faces(
        &model.faces,
        &model.loops,
        &model.coedges,
        &model.edges,
        join,
    )
}

/// Splits every shell of `geometry` whose position in `shells` is listed.
fn split(geometry: &mut Topology, shells: &[usize]) {
    let shells: Vec<ShellId> = shells.iter().map(|shell| id("shell", *shell)).collect();
    ShellArenas {
        faces: &mut geometry.faces,
        loops: &geometry.loops,
        coedges: &geometry.coedges,
        edges: &geometry.edges,
        shells: &mut geometry.shells,
        regions: &mut geometry.regions,
    }
    .split_shells(
        Join::EdgeOrVertex,
        |shell| shells.contains(&shell.id),
        |shell, ordinal, first| {
            ShellId::mint(format!("{shell}.{ordinal}.{first}")).expect("identity grammar")
        },
    );
}

fn keys<'a>(ids: impl IntoIterator<Item = &'a ShellId>) -> Vec<&'a str> {
    ids.into_iter()
        .map(|id| id.as_str().split_once('#').expect("a keyed identity").1)
        .collect()
}

#[test]
fn an_edge_joins_faces_and_a_vertex_only_where_the_join_has_vertices() {
    let faces: [(usize, &[usize]); 5] = [
        (0, &[0, 1, 2]),
        (0, &[2, 3, 4]),
        (0, &[1, 0, 5]),
        (0, &[6, 7, 8]),
        (0, &[7]),
    ];
    assert_eq!(groups(&faces, Join::Edge), [0, 1, 0, 2, 3]);
    assert_eq!(groups(&faces, Join::EdgeOrVertex), [0, 0, 0, 1, 1]);
}

#[test]
fn faces_of_two_shells_are_in_two_groups() {
    let faces: [(usize, &[usize]); 3] = [(0, &[0, 1, 2]), (1, &[0, 1, 3]), (0, &[1, 0, 4])];
    assert_eq!(groups(&faces, Join::Edge), [0, 1, 0]);
    assert_eq!(groups(&faces, Join::EdgeOrVertex), [0, 1, 0]);
}

#[test]
fn a_face_without_a_loop_is_a_group_of_its_own() {
    let faces: [(usize, &[usize]); 3] = [(0, &[]), (0, &[0, 1, 2]), (0, &[])];
    assert_eq!(groups(&faces, Join::EdgeOrVertex), [0, 1, 2]);
}

#[test]
fn a_split_lists_each_new_shell_after_the_shell_it_comes_from() {
    let mut geometry = model(&[
        (0, &[0, 1, 2]),
        (1, &[10, 11, 12]),
        (0, &[3, 4, 5]),
        (1, &[13, 14, 15]),
        (0, &[6, 7, 8]),
        (0, &[4, 3, 9]),
    ]);
    split(&mut geometry, &[0]);
    assert_eq!(
        keys(geometry.faces.iter().map(|face| &face.shell)),
        ["0", "1", "0.1.2", "1", "0.2.4", "0.1.2"]
    );
    assert_eq!(
        keys(geometry.shells.iter().map(|shell| &shell.id)),
        ["0", "1", "0.1.2", "0.2.4"]
    );
    assert_eq!(
        keys(geometry.regions[0].stated_shells()),
        ["0", "0.1.2", "0.2.4", "1"]
    );
    assert!(geometry
        .shells
        .iter()
        .all(|shell| shell.region == geometry.regions[0].id));
}

#[test]
fn a_new_shell_of_a_marked_region_is_in_the_list_of_the_mark() {
    let mut geometry = model(&[(0, &[0, 1, 2]), (1, &[3, 4, 5]), (0, &[6, 7, 8])]);
    let region = &mut geometry.regions[0];
    region.set_shells(Vec::new());
    region.unstated = Some(RegionUnstated::Unclassified {
        shells: vec![id("shell", 0), id("shell", 1)],
    });
    split(&mut geometry, &[0, 1]);
    assert_eq!(
        geometry.regions[0].unstated,
        Some(RegionUnstated::Unclassified {
            shells: vec![
                id("shell", 0),
                ShellId::mint("test:model:shell#0.1.2").expect("identity grammar"),
                id("shell", 1),
            ],
        })
    );
}

#[test]
fn a_connected_shell_stays_as_it_is() {
    let mut geometry = model(&[(0, &[0, 1, 2]), (0, &[2, 1, 3])]);
    let before = geometry.clone();
    split(&mut geometry, &[0]);
    assert_eq!(geometry, before);
}
