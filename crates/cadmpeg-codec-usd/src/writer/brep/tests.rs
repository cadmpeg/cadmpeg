// SPDX-License-Identifier: Apache-2.0

#[test]
fn only_used_vertices_are_numbered_in_first_use_order_per_face() {
    use cadmpeg_ir::math::{Point3, Vector3};
    use cadmpeg_tessellate::{FaceMesh, Options, Tessellator};

    let ir = cadmpeg_ir::examples::unit_cube().unwrap();
    let mut tessellator = Tessellator::new(&ir, Options::default());
    let faces = [&ir.geometry.faces[0].id, &ir.geometry.faces[1].id];
    let mesh = FaceMesh {
        positions: vec![
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(1.0, 0.0, 0.0),
            Point3::new(1.0, 1.0, 0.0),
            Point3::new(0.0, 1.0, 0.0),
            Point3::new(0.5, 0.5, 0.0),
        ],
        normals: vec![Vector3::new(0.0, 0.0, 1.0); 5],
        triangles: vec![[2, 3, 0], [2, 0, 1]],
        coedges: Vec::new(),
        deviation: 0.0,
        refinement_exhausted: false,
        fallback_normals: false,
        sense_reversed: false,
    };
    let coarse = FaceMesh {
        refinement_exhausted: true,
        fallback_normals: true,
        sense_reversed: true,
        ..mesh.clone()
    };
    let prepared = [
        (faces[0].clone(), Ok(mesh.clone())),
        (faces[1].clone(), Ok(coarse)),
    ]
    .into();
    let (body, faults) = super::mesh(
        &ir.geometry.bodies[0],
        &faces,
        &mut tessellator.batch(),
        prepared,
    );
    assert!(faults.unmeshed.is_empty());
    assert_eq!(faults.coarse, [faces[1].to_string()]);
    assert_eq!(faults.fallback_normals, [faces[1].to_string()]);
    assert_eq!(faults.sense_reversed, [faces[1].to_string()]);
    let (body, ranges) = body.unwrap();
    assert_eq!(ranges, [(faces[0].clone(), 0..2), (faces[1].clone(), 2..4)]);
    assert_eq!(
        body.triangles(),
        [[0, 1, 2], [0, 2, 3], [4, 5, 6], [4, 6, 7]]
    );
    let points: Vec<_> = body
        .vertices()
        .into_iter()
        .map(cadmpeg_ir::units::FinitePoint3::get)
        .collect();
    assert_eq!(
        points,
        [2, 3, 0, 1, 2, 3, 0, 1].map(|index| mesh.positions[index])
    );
}
