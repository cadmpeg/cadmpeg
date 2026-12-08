// SPDX-License-Identifier: Apache-2.0
use super::configuration_solid;
use cadmpeg_ir::math::Point3;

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
