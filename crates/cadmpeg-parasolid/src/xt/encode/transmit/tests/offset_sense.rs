// SPDX-License-Identifier: Apache-2.0
//! The `OFFSET_SURF` header sense over a `B_SURFACE` support.

use cadmpeg_ir::geometry::nurbs::{NurbsPoleGrid, NurbsSurface, NurbsSurfaceAxis};
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, Surface, SurfaceGeometry};
use cadmpeg_ir::ids::SurfaceId;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::topology::Sense;

use super::{
    example_cube, framed, offset, read_back, transmit_profile, METRE_ROUND_TRIP_TOLERANCE,
};
use crate::records::node_type::{B_SURFACE, FACE, OFFSET_SURF};
use crate::test_support::derived::derived_model;
use crate::xt::encode::write_transmit_stream;
use crate::xt::node_kind::NodeKind;

/// The signed model offset distance of the fixtures, in millimetres.
const DISTANCE: f64 = 2.0;

/// The cube with one bilinear NURBS plane, whose normal is reversed when
/// `normal_reversed`, and an offset of that plane by [`DISTANCE`]. The first
/// face lies on the offset with `face_sense`.
fn offset_of_nurbs(normal_reversed: bool, face_sense: Sense) -> cadmpeg_ir::document::CadIr {
    let mut ir = example_cube();
    let rows = (0..2)
        .map(|u| {
            (0..2)
                .map(|v| Point3::new(f64::from(u) * 10.0, f64::from(v) * 10.0, 10.0))
                .collect()
        })
        .collect();
    let plane = NurbsSurface::new(
        NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
        NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
        NurbsPoleGrid::Polynomial { rows },
        normal_reversed,
    )
    .expect("a bilinear plane");
    let support = SurfaceId::mint("test:model:surf#nurbs-support").expect("identity grammar");
    ir.geometry.surfaces.push(Surface {
        id: support.clone(),
        geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(plane)),
        source_object: None,
    });
    let mut ir = derived_model(ir, |_| offset(support, DISTANCE, None, true));
    ir.geometry.faces[0].surface = ir.geometry.surfaces.last().expect("the offset").id.clone();
    ir.geometry.faces[0].sense = face_sense;
    ir
}

/// The header sense of the one written record of `kind`.
fn header_sense(stream: &[u8], kind: u16) -> u8 {
    let records = framed(stream);
    let mut senses = records
        .nodes()
        .filter(|node| node.kind() == kind)
        .map(|node| node.char("sense").expect("a header sense"));
    let sense = senses.next().expect("one record of the kind");
    assert!(senses.next().is_none(), "one record of kind {kind}");
    sense
}

#[test]
fn an_offset_of_a_reversed_b_surface_repeats_its_minus_sense() {
    for (normal_reversed, stated) in [(false, b'+'), (true, b'-')] {
        let ir = offset_of_nurbs(normal_reversed, Sense::Forward);
        let stream = write_transmit_stream(&ir, &transmit_profile()).expect("the offset writes");
        assert_eq!(header_sense(&stream, B_SURFACE), stated);
        assert_eq!(
            header_sense(&stream, OFFSET_SURF),
            stated,
            "OFFSET_SURF states the sense of its support"
        );
    }
}

#[test]
fn the_distance_over_a_b_surface_follows_its_sense_oriented_normal() {
    for normal_reversed in [false, true] {
        let ir = offset_of_nurbs(normal_reversed, Sense::Forward);
        let stream = write_transmit_stream(&ir, &transmit_profile()).expect("the offset writes");
        let read = read_back(&stream).offset_surfaces();
        let [offset] = read.as_slice() else {
            panic!("one offset surface reads back");
        };
        assert!(
            (offset.state.distance().get() - DISTANCE).abs() <= METRE_ROUND_TRIP_TOLERANCE,
            "{}",
            offset.state.distance().get()
        );
    }
}

#[test]
fn a_face_on_an_offset_of_a_reversed_b_surface_composes_the_minus_header() {
    for face_sense in [Sense::Forward, Sense::Reversed] {
        for (normal_reversed, flipped) in [(false, false), (true, true)] {
            let ir = offset_of_nurbs(normal_reversed, face_sense);
            let stream =
                write_transmit_stream(&ir, &transmit_profile()).expect("the offset writes");
            let records = framed(&stream);
            let stated = records
                .nodes()
                .find(|node| node.kind() == FACE)
                .and_then(|node| node.char("sense"))
                .expect("a FACE sense");
            let expected = if (face_sense == Sense::Forward) == flipped {
                b'-'
            } else {
                b'+'
            };
            assert_eq!(stated, expected, "{face_sense:?} over {normal_reversed}");
            let graph = read_back(&stream);
            let fields = graph
                .of_kind(NodeKind::Face)
                .next()
                .and_then(crate::xt::topology::Node::face_fields)
                .expect("FACE fields");
            assert_eq!(
                crate::xt::project::face_sense(&graph, &fields),
                face_sense,
                "the decoder reads the model sense back"
            );
        }
    }
}

#[test]
fn a_valid_and_an_unchecked_offset_of_a_reversed_b_surface_read_the_same() {
    for face_sense in [Sense::Forward, Sense::Reversed] {
        let ir = offset_of_nurbs(true, face_sense);
        let unchecked = write_transmit_stream(&ir, &transmit_profile()).expect("the offset writes");
        let at = framed(&unchecked)
            .nodes()
            .find(|node| node.kind() == OFFSET_SURF)
            .and_then(|node| node.field_range("check"))
            .expect("an OFFSET_SURF check")
            .start;
        assert_eq!(unchecked[at], b'U');
        let mut valid = unchecked.clone();
        valid[at] = b'V';
        for stream in [&unchecked, &valid] {
            let graph = read_back(stream);
            let read = graph.offset_surfaces();
            let [offset] = read.as_slice() else {
                panic!("one offset surface reads back");
            };
            assert!(
                (offset.state.distance().get() - DISTANCE).abs() <= METRE_ROUND_TRIP_TOLERANCE,
                "{}",
                offset.state.distance().get()
            );
            let fields = graph
                .of_kind(NodeKind::Face)
                .next()
                .and_then(crate::xt::topology::Node::face_fields)
                .expect("FACE fields");
            assert_eq!(
                crate::xt::project::face_sense(&graph, &fields),
                face_sense,
                "the check state does not change the model sense"
            );
        }
    }
}
