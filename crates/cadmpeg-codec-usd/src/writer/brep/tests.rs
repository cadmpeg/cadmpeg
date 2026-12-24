// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::compare::floats_agree;

use super::{mesh_options, CHORD_RATIO, MIN_CHORD_TOLERANCES};
use crate::test_support::decode;

/// A complete sphere has no vertices. The chord is a share of the diameter
/// box, not the tessellator's 0.01 default.
#[test]
fn an_untrimmed_sphere_takes_its_chord_from_the_radius() {
    let decoded = decode(
        "#usda 1.0\n(\n    metersPerUnit = 0.01\n)\ndef Sphere \"Ball\"\n{\n    double radius = 2\n}\n",
    );
    let ir = decoded.ir();
    let [body] = ir.geometry.bodies.as_slice() else {
        panic!("one body");
    };
    let options = mesh_options(&cadmpeg_ir::index::ModelIndex::new_model_only(ir), body);
    let radius = 20.0_f64;
    let diagonal = (3.0 * (2.0 * radius).powi(2)).sqrt();
    let expected = (diagonal * CHORD_RATIO).max(ir.tolerances.linear.get() * MIN_CHORD_TOLERANCES);
    assert!(
        floats_agree(options.chord, expected),
        "chord {} vs {expected} from diagonal {diagonal}",
        options.chord
    );
}

#[test]
fn a_box_keeps_the_chord_of_its_vertices() {
    let decoded = decode(
        "#usda 1.0\n(\n    metersPerUnit = 0.01\n)\ndef Cube \"Box\"\n{\n    double size = 3\n}\n",
    );
    let ir = decoded.ir();
    let [body] = ir.geometry.bodies.as_slice() else {
        panic!("one body");
    };
    let options = mesh_options(&cadmpeg_ir::index::ModelIndex::new_model_only(ir), body);
    assert!(options.chord > cadmpeg_tessellate::Options::default().chord);
    assert!(floats_agree(
        options.chord,
        30.0 * 3.0_f64.sqrt() * CHORD_RATIO
    ));
}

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
    };
    let coarse = FaceMesh {
        refinement_exhausted: true,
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
