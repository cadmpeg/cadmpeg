// SPDX-License-Identifier: Apache-2.0
//! A work plane through three vertices.

use super::work_point_rules::vertex_recipe;
use super::*;
use cadmpeg_f3d_native::records::feature::work_geometry::DesignWorkPlaneConstruction;

/// A plane through three vertices whose stored frame has its origin at `x`
/// centimetres along the x axis.
fn through_vertices(x: f64) -> Document {
    let mut plane = scope(DesignFeatureKind::WorkPlane);
    plane.with_work_plane_transform(
        [
            [1.0, 0.0, 0.0, x],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ]
        .try_into()
        .unwrap(),
    );
    let vertices = Box::new([vertex_recipe(), vertex_recipe(), vertex_recipe()]);
    plane
        .work_plane_frame_mut()
        .unwrap()
        .work_plane_construction =
        Some(DesignWorkPlaneConstruction::try_new(21, vertices).unwrap());
    Document::new([plane])
}

/// An origin that is finite in centimetres and not in millimetres gives no
/// plane value.
#[test]
fn a_plane_through_vertices_names_a_frame_that_it_does_not_state() {
    for (x, framed) in [(0.5, true), (f64::MAX, false)] {
        let stated = through_vertices(x).stated();
        let FeatureOperation::Datum(datum) = &stated.operation else {
            panic!("a datum: {:?}", stated.losses)
        };
        let DatumElement::Plane(plane) = &datum.element else {
            panic!("a plane")
        };
        assert_eq!(plane.inputs.len(), 3);
        assert_eq!(plane.resolved.is_some(), framed);
        assert_eq!(stated.lost("the stored frame of the plane"), !framed);
    }
}
