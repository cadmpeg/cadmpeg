// SPDX-License-Identifier: Apache-2.0
use super::configuration_solid;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::topology::ShellMember;

#[test]
fn a_configuration_solid_holds_the_vertices_of_its_own_bodies_only() {
    let ir = cadmpeg_ir::examples::unit_cube().unwrap();
    let corner = Point3::new(10.0, 10.0, 10.0);
    let body = ir.geometry.bodies[0].id.clone();
    assert!(configuration_solid(&ir, Some(&[body])).marks(corner));
    assert!(configuration_solid(&ir, Some(&[])).is_empty());
    assert!(!configuration_solid(&ir, Some(&[])).marks(corner));
    assert!(configuration_solid(&ir, None).marks(corner));
}

#[test]
fn a_configuration_solid_holds_the_wire_edges_of_its_bodies() {
    let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
    let corner = Point3::new(10.0, 10.0, 10.0);
    let geometry = &mut ir.geometry;
    let body = geometry.bodies[0].id.clone();
    let edges: Vec<_> = geometry.edges.iter().map(|edge| edge.id.clone()).collect();
    for id in edges {
        geometry.shells[0]
            .members
            .push(ShellMember::WireEdge { id });
    }
    geometry.coedges.clear();
    assert!(configuration_solid(&ir, Some(&[body])).marks(corner));
}
