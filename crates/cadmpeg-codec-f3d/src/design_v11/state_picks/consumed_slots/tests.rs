// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::ids::{EdgeId, RegionId, ShellId, VertexId};
use cadmpeg_ir::topology::{Region, Shell};

use super::*;

#[test]
fn the_ownership_chains_of_a_solid_end_at_its_body() {
    let solid = cadmpeg_ir::examples::unit_cube().unwrap().geometry;
    let body = solid.bodies[0].id.as_str();
    let entities = |solid: &Topology| {
        let faces = solid.faces.iter().map(|face| face.id.as_str().to_owned());
        let edges = solid.edges.iter().map(|edge| edge.id.as_str().to_owned());
        let vertices = solid.vertices.iter().map(|at| at.id.as_str().to_owned());
        faces
            .map(|id| (EntityKind::Face, id))
            .chain(edges.map(|id| (EntityKind::Edge, id)))
            .chain(vertices.map(|id| (EntityKind::Vertex, id)))
            .collect::<Vec<_>>()
    };
    let owners = Owners::new(&[&solid]);
    let entities = entities(&solid);
    assert!(!entities.is_empty());
    for (kind, id) in &entities {
        assert_eq!(owners.bodies(*kind, id), [body], "{id}");
    }

    // A chain that ends before a body gives no owner, unless another topology
    // has the rest of it.
    let mut faces = solid.clone();
    faces.shells.clear();
    let mut shells = Topology::default();
    shells.shells.clone_from(&solid.shells);
    let owners = Owners::new(&[&faces]);
    let joined = Owners::new(&[&faces, &shells]);
    for (kind, id) in &entities {
        assert!(owners.bodies(*kind, id).is_empty(), "{id}");
        assert_eq!(joined.bodies(*kind, id), [body], "{id}");
    }

    // A body that takes over the records is a second owner.
    let mut moved = Topology::default();
    moved.regions.clone_from(&solid.regions);
    for region in &mut moved.regions {
        region.body = BodyId::mint("f3d:brep:entity#900").unwrap();
    }
    let owners = Owners::new(&[&solid, &moved]);
    for (kind, id) in &entities {
        assert_eq!(owners.bodies(*kind, id).len(), 2, "{id}");
    }
}

#[test]
fn the_wire_edges_and_free_vertices_of_a_shell_belong_to_its_body() {
    let region = RegionId::mint("f3d:brep:entity#2").unwrap();
    let shell = ShellId::mint("f3d:brep:entity#3").unwrap();
    let edge = EdgeId::mint("f3d:brep:entity#4").unwrap();
    let vertex = VertexId::mint("f3d:brep:entity#5").unwrap();
    let mut wire = Topology::default();
    wire.regions.push(Region::new(
        region.clone(),
        BodyId::mint("f3d:brep:entity#1").unwrap(),
        vec![shell.clone()],
    ));
    wire.shells.push(Shell::with_members(
        shell,
        region,
        vec![edge.clone()],
        vec![vertex.clone()],
    ));
    let owners = Owners::new(&[&wire]);
    let body = ["f3d:brep:entity#1"];
    assert_eq!(owners.bodies(EntityKind::Edge, edge.as_str()), body);
    assert_eq!(owners.bodies(EntityKind::Vertex, vertex.as_str()), body);
    assert!(owners.bodies(EntityKind::Face, edge.as_str()).is_empty());
}
