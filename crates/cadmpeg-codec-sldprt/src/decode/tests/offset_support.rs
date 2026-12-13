// SPDX-License-Identifier: Apache-2.0
//! Unchecked `OFFSET_SURF` supports: distance polarity, nesting, and the
//! parameters of their recursive supports.

use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::math::Point3;
use cadmpeg_parasolid::test_support::xt_nodes::XtNodes;

use crate::test_support::container::sldprt_with_body;
use crate::test_support::parasolid::{triangle_sheet, Triangle};
use crate::SldprtCodec;

/// The unchecked discriminator `U` at `+19` of an `OFFSET_SURF`.
fn unchecked_offset(nodes: &mut XtNodes, xmt: u16, support: u16, distance: f64) {
    nodes
        .offset_surface(xmt, support, distance)
        .byte_at(19, b'U');
}

/// Decode the triangle at `origin` on the surface 3 that `supports` adds, and
/// return the model and the face surface.
fn decode_face_on(
    origin: [f64; 3],
    supports: impl FnOnce(&mut XtNodes),
) -> (cadmpeg_ir::CadIr, cadmpeg_ir::ids::SurfaceId) {
    let mut nodes = triangle_sheet(&[Triangle::at(10, origin).on_surface(3)]);
    supports(&mut nodes);
    let decoded = SldprtCodec
        .decode(
            &mut Cursor::new(sldprt_with_body(&nodes.stream_body())),
            &DecodeOptions::default(),
        )
        .unwrap();
    let ir = decoded.ir().clone();
    let surface = ir
        .geometry
        .faces
        .first()
        .unwrap_or_else(|| panic!("the face decodes: {:?}", decoded.report().losses))
        .surface
        .clone();
    (ir, surface)
}

fn point(ir: &cadmpeg_ir::CadIr, surface: &cadmpeg_ir::ids::SurfaceId, u: f64, v: f64) -> Point3 {
    cadmpeg_ir::eval::model_surface_point_by_id(
        cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
        &cadmpeg_ir::index::ModelIndex::build(ir),
        surface,
        u,
        v,
    )
    .unwrap()
    .get()
}

#[test]
fn unchecked_offsets_preserve_both_distance_polarities_and_nested_supports() {
    for distance in [-0.0025, 0.0025] {
        let (ir, surface) = decode_face_on([0.0, 0.0, 2.0 * distance], |nodes| {
            unchecked_offset(nodes, 3, 4, distance);
            unchecked_offset(nodes, 4, 20, distance);
            nodes.plane(20, [0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
        });
        assert_eq!(
            point(&ir, &surface, 0.25, 0.75),
            Point3::new(0.25, 0.75, distance * 2000.0)
        );
    }
}

#[test]
fn unchecked_cylinder_offset_radius_follows_the_stored_distance_sign() {
    for distance in [-0.0025, 0.0025] {
        let (ir, surface) = decode_face_on([0.0, 0.0, 0.0], |nodes| {
            unchecked_offset(nodes, 3, 20, distance);
            nodes.cylinder(20, [0.0; 3], [0.0, 0.0, 1.0], 0.00725, [1.0, 0.0, 0.0]);
        });
        let actual = point(&ir, &surface, 0.0, 3.0);
        assert!(
            actual.distance(Point3::new(7.25 + distance * 1000.0, 0.0, 3.0)) < 1.0e-12,
            "{actual:?}"
        );
    }
}
