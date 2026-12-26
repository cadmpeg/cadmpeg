// SPDX-License-Identifier: Apache-2.0
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_core::CodecError;
use cadmpeg_ir::unknown::part::Cause;

use crate::brep::model::{
    CurveGeometry, ExactModel, LoopDefect, Precision, RecordKind, SurfaceGeometry,
};
use crate::layout::token::{EXACT_EDGE_CURVE, EXACT_PCURVE, EXACT_SINGULAR_USE, EXACT_SURFACE};
use crate::test_support::exact::{cube_stream, Payload, Stream, NONE};

fn parse_with(id: u32, bytes: &[u8]) -> Result<ExactModel, CodecError> {
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, root) = DecodeContext::from_root_bytes(bytes, &arena, &policy).unwrap();
    crate::brep::parse(&ctx, id, root)
}

fn parse(stream: Stream) -> Result<ExactModel, CodecError> {
    let id = stream.id();
    parse_with(id, &stream.finish())
}

/// Kind, index, and cause of each record of `stream` that does not read.
fn unread(stream: Stream) -> Vec<(RecordKind, usize, Cause)> {
    parse(stream)
        .unwrap()
        .unread
        .iter()
        .map(|record| (record.kind, record.index, record.cause))
        .collect()
}

/// The two curve sections: tag, dimension, and kind of their records.
const CURVE_SECTIONS: [(u8, usize, RecordKind); 2] = [
    (EXACT_EDGE_CURVE, 3, RecordKind::EdgeCurve),
    (EXACT_PCURVE, 2, RecordKind::Pcurve),
];

fn plane_stream(double: bool) -> Stream {
    let mut stream = Stream::new(double);
    stream.plane(
        [1.0, 2.0, 3.0],
        [1.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
        [0.0, 0.0, 1.0],
    );
    stream
}

#[test]
fn stream_identity_selects_scalar_width() {
    for double in [false, true] {
        let model = parse(plane_stream(double)).unwrap();
        let expected = if double {
            Precision::Double
        } else {
            Precision::Single
        };
        assert_eq!(model.precision, expected);
        let SurfaceGeometry::Plane { origin, normal, .. } = model.faces[0].surface.geometry else {
            panic!("plane");
        };
        assert_eq!(origin, [1.0, 2.0, 3.0]);
        assert_eq!(normal, [0.0, 0.0, 1.0]);
    }
}

#[test]
fn analytic_records_read_their_geometry_scalars_in_order() {
    let mut stream = Stream::new(true);
    let counting = |start: f64, count: usize| -> Vec<f64> {
        (0..count)
            .map(|index| start + f64::from(u32::try_from(index).unwrap()))
            .collect()
    };
    for (surface_type, count) in [(2_u8, 12), (1, 14), (8, 12), (9, 21)] {
        let payload = stream
            .payload()
            .u8(surface_type)
            .u8(0x80)
            .u8(1)
            .scalars(&counting(1.0, count))
            .scalars(&[10.0, 11.0, 12.0, 13.0])
            .u8(0)
            .bytes();
        stream.record(EXACT_SURFACE, &payload);
    }
    let model = parse(stream).unwrap();
    for face in &model.faces {
        assert!(face.surface.embedded.is_none());
    }
    let SurfaceGeometry::Cylinder { origin, x, y, axis } = model.faces[0].surface.geometry else {
        panic!("cylinder");
    };
    assert_eq!(
        [origin, x, y, axis],
        [
            [1.0, 2.0, 3.0],
            [4.0, 5.0, 6.0],
            [7.0, 8.0, 9.0],
            [10.0, 11.0, 12.0]
        ]
    );
    let SurfaceGeometry::Cone { a, b, axis, .. } = model.faces[1].surface.geometry else {
        panic!("cone");
    };
    assert_eq!((axis, a, b), ([10.0, 11.0, 12.0], 13.0, 14.0));
    let SurfaceGeometry::Sphere { z, .. } = model.faces[2].surface.geometry else {
        panic!("sphere");
    };
    assert_eq!(z, [10.0, 11.0, 12.0]);
    let SurfaceGeometry::Torus(torus) = model.faces[3].surface.geometry else {
        panic!("torus");
    };
    assert_eq!(torus.axis, [10.0, 11.0, 12.0]);
    assert_eq!(torus.minor_sin, [19.0, 20.0, 21.0]);
}

#[test]
fn bspline_surface_reads_body_ranges_and_periodic_bits() {
    let mut stream = Stream::new(false);
    let payload = stream
        .payload()
        .u8(4)
        .u8(0x90)
        .u8(1)
        .u8(0)
        .u32(2)
        .u32(4)
        .scalars(&[0.0, 0.0, 1.0, 1.0])
        .u32(2)
        .u32(4)
        .scalars(&[0.0, 0.0, 2.0, 2.0])
        .u32(2)
        .u32(2)
        .scalars(&[0.0, 0.0, 0.0, 1.0, 0.0, 1.0, 0.0, 1.0])
        .scalars(&[1.0, 0.0, 0.0, 1.0, 1.0, 1.0, 0.0, 1.0])
        .scalars(&[0.0, 1.0, 0.5, 1.5])
        .u8(0)
        .bytes();
    stream.record(EXACT_SURFACE, &payload);
    let model = parse(stream).unwrap();
    let face = &model.faces[0].surface;
    let SurfaceGeometry::Bspline(surface) = &face.geometry else {
        panic!("B-spline");
    };
    assert!(!surface.rational);
    assert_eq!((surface.u_order, surface.v_order), (2, 2));
    assert_eq!((surface.u_count, surface.v_count), (2, 2));
    assert_eq!(surface.v_knots, [0.0, 0.0, 2.0, 2.0]);
    assert_eq!(surface.poles[2], [1.0, 0.0, 0.0, 1.0]);
    assert_eq!(surface.periodic, [false, true]);
    assert!(model.unknown_bits.is_empty());
}

/// Kind, index, unknown `flags`, and unknown `marker` of each kept head.
fn unknown_heads(model: &ExactModel) -> Vec<(RecordKind, usize, u8, u8)> {
    model
        .unknown_bits
        .iter()
        .map(|bits| (bits.kind, bits.index, bits.flags, bits.marker))
        .collect()
}

/// The payload of a plane record with the head bytes `flags` and `marker`
/// and the range pairs they select.
fn plane_payload(stream: &Stream, flags: u8, marker: u8) -> Vec<u8> {
    let pairs = usize::from(flags & 0x80 != 0) + usize::from(marker & 1);
    stream
        .payload()
        .u8(5)
        .u8(flags)
        .u8(marker)
        .scalars(&[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0])
        .scalars(&[0.0, 1.0, 0.0, 1.0][..2 * pairs])
        .u8(0)
        .bytes()
}

#[test]
fn unknown_surface_head_bits_are_kept_and_the_surface_is_read() {
    let mut stream = Stream::new(true);
    for (flags, marker) in [(0x80, 1), (0x00, 0), (0xc0, 1), (0x08, 0), (0x00, 0x06)] {
        let payload = plane_payload(&stream, flags, marker);
        stream.record(EXACT_SURFACE, &payload);
    }
    let model = parse(stream).unwrap();
    assert_eq!(model.faces.len(), 5);
    assert!(model
        .faces
        .iter()
        .all(|face| matches!(face.surface.geometry, SurfaceGeometry::Plane { .. })));
    assert_eq!(
        unknown_heads(&model),
        [
            (RecordKind::Surface, 2, 0x40, 0),
            (RecordKind::Surface, 3, 0x08, 0),
            (RecordKind::Surface, 4, 0, 0x06),
        ]
    );
    assert_eq!(model.unknown_bits[0].offset, model.faces[2].offset);
}

#[test]
fn unknown_curve_flags_are_kept_and_the_stated_flags_are_not() {
    let line = |stream: &Stream, flags: u8, dimension: usize| {
        stream
            .payload()
            .u8(5)
            .u8(flags)
            .scalars(&[0.0, 0.0, 0.0, 1.0, 0.0, 0.0][..2 * dimension])
            .u8(0)
            .bytes()
    };
    let circle = |stream: &Stream, flags: u8| {
        let range: &[f64] = if flags & 0x08 == 0 { &[] } else { &[0.0, 1.0] };
        stream
            .payload()
            .u8(1)
            .u8(flags)
            .scalars(&[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0])
            .scalars(range)
            .u8(0)
            .bytes()
    };
    let mut stream = plane_stream(true);
    for flags in [0x02, 0x08, 0x0a] {
        let payload = circle(&stream, flags);
        stream.record(EXACT_EDGE_CURVE, &payload);
    }
    for flags in [0x00, 0x04, 0x08] {
        let payload = line(&stream, flags, 3);
        stream.record(EXACT_EDGE_CURVE, &payload);
    }
    for flags in [0x04, 0x02, 0x14] {
        let payload = line(&stream, flags, 2);
        stream.record(EXACT_PCURVE, &payload);
    }
    let model = parse(stream).unwrap();
    assert_eq!((model.edges.len(), model.pcurves.len()), (6, 3));
    assert_eq!(
        unknown_heads(&model),
        [
            (RecordKind::EdgeCurve, 2, 0x02, 0),
            (RecordKind::EdgeCurve, 4, 0x04, 0),
            (RecordKind::EdgeCurve, 5, 0x08, 0),
            (RecordKind::Pcurve, 1, 0x02, 0),
            (RecordKind::Pcurve, 2, 0x10, 0),
        ]
    );
}

#[test]
fn unknown_bits_of_an_embedded_head_do_not_refuse_the_stream() {
    for (surface_type, reads) in [(4_u8, true), (5, false)] {
        let mut stream = Stream::new(true);
        let head = stream
            .payload()
            .u8(5)
            .u8(0)
            .u8(0)
            .scalars(&[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0])
            .u8(surface_type)
            .u8(0x20)
            .u8(0)
            .u8(0);
        let payload = head
            .u32(2)
            .u32(4)
            .scalars(&[0.0, 0.0, 1.0, 1.0])
            .u32(2)
            .u32(4)
            .scalars(&[0.0, 0.0, 1.0, 1.0])
            .u32(2)
            .u32(2)
            .scalars(&[0.0, 0.0, 0.0, 1.0, 0.0, 1.0, 0.0, 1.0])
            .scalars(&[1.0, 0.0, 0.0, 1.0, 1.0, 1.0, 0.0, 1.0])
            .bytes();
        stream.record(EXACT_SURFACE, &payload);
        let model = parse(stream);
        if reads {
            let model = model.unwrap();
            assert!(model.faces[0].surface.embedded.is_some());
            assert_eq!(
                unknown_heads(&model),
                [(RecordKind::EmbeddedSurface, 0, 0x20, 0)]
            );
        } else {
            assert!(matches!(model, Err(CodecError::Malformed(_))));
        }
    }
}

#[test]
fn inner_loop_marker_names_the_first_loop_of_its_face() {
    let mut stream = plane_stream(false);
    stream.loop_record(5).terminator();
    assert!(matches!(parse(stream), Err(CodecError::Malformed(_))));
    let mut stream = plane_stream(false);
    stream.loop_record(-2).terminator();
    stream.plane([0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]);
    stream.loop_record(0).terminator();
    assert!(matches!(parse(stream), Err(CodecError::Malformed(_))));
    let mut stream = plane_stream(false);
    stream.loop_record(-2).terminator();
    stream.loop_record(0).terminator();
    stream.loop_record(1).terminator();
    assert!(matches!(parse(stream), Err(CodecError::Malformed(_))));
    let mut stream = plane_stream(false);
    stream.loop_record(-2).terminator();
    stream.loop_record(-2).terminator();
    stream.loop_record(1).terminator();
    assert!(matches!(parse(stream), Err(CodecError::Malformed(_))));
}

#[test]
fn singular_use_opens_a_scope_that_holds_a_tag_0a_record() {
    let mut stream = plane_stream(false);
    let singular = stream.payload().u32(0).scalar(0.0).scalar(1.0).bytes();
    stream.record(EXACT_SINGULAR_USE, &singular);
    let opaque = stream.payload().u32(0).u32(1).u32(7).bytes();
    stream.record(0x0a_u32, &opaque).terminator();
    stream.loop_record(-2).coedge(0, 1, NONE, NONE).terminator();
    stream.line_edge([0.0; 3], [0.0; 3]);
    let model = parse(stream).unwrap();
    let singular = model.faces[0].singular_uses[0];
    assert_eq!(singular.edge, 0);
    assert_eq!(model.opaque.len(), 1);
    assert_eq!(model.opaque[0].tag, 0x0a);
    assert_eq!(model.loops.len(), 1);
}

#[test]
fn edge_and_pcurve_records_interleave_after_the_faces() {
    let mut stream = plane_stream(false);
    stream.line_edge([0.0; 3], [1.0, 0.0, 0.0]);
    stream.line_pcurve([0.0; 2], [1.0, 0.0]);
    stream.line_edge([0.0; 3], [0.0, 1.0, 0.0]);
    let model = parse(stream).unwrap();
    assert_eq!((model.edges.len(), model.pcurves.len()), (2, 1));
    let mut late = plane_stream(false);
    late.line_edge([0.0; 3], [1.0, 0.0, 0.0]);
    late.plane([0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]);
    assert!(parse(late).is_err());
}

#[test]
fn edge_curve_records_follow_their_layouts() {
    let mut stream = plane_stream(true);
    let circle = stream
        .payload()
        .u8(1)
        .u8(0x08)
        .scalars(&[0.0, 0.0, 0.0, 2.0, 0.0, 0.0, 0.0, 2.0, 0.0, 0.5, 1.5])
        .u8(0)
        .bytes();
    let full_circle = stream
        .payload()
        .u8(1)
        .u8(0x02)
        .scalars(&[0.0, 0.0, 0.0, 2.0, 0.0, 0.0, 0.0, 2.0, 0.0])
        .u8(0)
        .bytes();
    let point = stream
        .payload()
        .u8(3)
        .u8(0)
        .scalars(&[1.0, 2.0, 3.0])
        .u8(0)
        .bytes();
    let composite = stream
        .payload()
        .u8(2)
        .u8(0)
        .u32(2)
        .u32(0)
        .u32(1)
        .u8(0)
        .bytes();
    let spline = stream
        .payload()
        .u8(6)
        .u8(0)
        .u8(1)
        .u32(2)
        .u32(4)
        .scalars(&[0.0, 0.0, 1.0, 1.0])
        .u32(2)
        .scalars(&[0.0, 0.0, 0.0, 1.0, 2.0, 0.0, 0.0, 2.0])
        .u8(0)
        .bytes();
    let polyline = stream
        .payload()
        .u8(7)
        .u8(0)
        .u32(2)
        .scalars(&[0.0, 0.0, 0.0, 1.0, 1.0, 1.0])
        .u8(0)
        .bytes();
    for payload in [
        &circle,
        &full_circle,
        &point,
        &composite,
        &spline,
        &polyline,
    ] {
        stream.record(EXACT_EDGE_CURVE, payload);
    }
    let model = parse(stream).unwrap();
    let CurveGeometry::Circle(conic) = &model.edges[0].geometry else {
        panic!("circle");
    };
    assert_eq!(conic.range, Some([0.5, 1.5]));
    let CurveGeometry::Circle(conic) = &model.edges[1].geometry else {
        panic!("circle");
    };
    assert_eq!(conic.range, None);
    assert_eq!(
        model.edges[2].geometry,
        CurveGeometry::Point([1.0, 2.0, 3.0])
    );
    assert_eq!(
        model.edges[3].geometry,
        CurveGeometry::Composite(vec![0, 1])
    );
    let CurveGeometry::Bspline(curve) = &model.edges[4].geometry else {
        panic!("B-spline");
    };
    assert!(curve.rational);
    assert_eq!(curve.weighted, [[0.0, 0.0, 0.0], [2.0, 0.0, 0.0]]);
    assert_eq!(curve.weights, [1.0, 2.0]);
    assert_eq!(
        model.edges[5].geometry,
        CurveGeometry::Polyline(vec![[0.0, 0.0, 0.0], [1.0, 1.0, 1.0]])
    );
}

#[test]
fn pcurve_records_follow_their_layouts() {
    let mut stream = plane_stream(false);
    let ellipse = stream
        .payload()
        .u8(4)
        .u8(0x08)
        .scalars(&[1.0, 1.0, 2.0, 0.0, 0.0, 1.0, 0.0, 3.0])
        .u8(0)
        .bytes();
    let spline = stream
        .payload()
        .u8(6)
        .u8(0x08)
        .u8(0)
        .u32(2)
        .u32(4)
        .scalars(&[0.0, 0.0, 1.0, 1.0])
        .u32(2)
        .scalars(&[0.0, 0.0, 1.0, 1.0, 1.0, 1.0])
        .scalars(&[0.25, 0.75])
        .u8(0)
        .bytes();
    let polyline = stream
        .payload()
        .u8(7)
        .u8(0x04)
        .u32(3)
        .scalars(&[0.0, 0.0, 1.0, 0.0, 1.0, 1.0])
        .u8(0)
        .bytes();
    let circle = stream
        .payload()
        .u8(1)
        .u8(0)
        .scalars(&[0.0; 6])
        .u8(0)
        .bytes();
    for payload in [&ellipse, &spline, &polyline, &circle] {
        stream.record(EXACT_PCURVE, payload);
    }
    let model = parse(stream).unwrap();
    let CurveGeometry::Ellipse(conic) = &model.pcurves[0].geometry else {
        panic!("ellipse");
    };
    assert_eq!(
        (conic.center, conic.y, conic.range),
        ([1.0, 1.0], [0.0, 1.0], Some([0.0, 3.0]))
    );
    let CurveGeometry::Bspline(curve) = &model.pcurves[1].geometry else {
        panic!("B-spline");
    };
    assert_eq!(curve.range, Some([0.25, 0.75]));
    assert_eq!(curve.weighted, [[0.0, 0.0], [1.0, 1.0]]);
    assert!(
        matches!(&model.pcurves[2].geometry, CurveGeometry::Polyline(points) if points.len() == 3)
    );
    assert_eq!(
        model.pcurves[3].geometry,
        CurveGeometry::Undefined { curve_type: 1 }
    );
}

#[test]
fn record_counts_cannot_exceed_their_payload() {
    let curve_head = |kind: u8| Payload::new(false).u8(kind).u8(0);
    let knots = |payload: Payload| payload.u32(2).u32(4).scalars(&[0.0, 0.0, 1.0, 1.0]);
    for count in [1_000_000, u32::MAX] {
        // Polyline points, curve knots, and curve poles.
        for payload in [
            curve_head(7).u32(count).u8(0),
            curve_head(6).u8(0).u32(2).u32(count).u8(0),
            knots(curve_head(6).u8(0)).u32(count).u8(0),
        ] {
            let payload = payload.bytes();
            for (tag, _, kind) in CURVE_SECTIONS {
                let mut stream = plane_stream(false);
                stream.record(tag, &payload);
                assert_eq!(
                    unread(stream),
                    [(kind, 0, Cause::Unreadable)],
                    "{payload:02x?}"
                );
            }
        }
        // A composite edge decides the edge index of every coedge (§8.2).
        let composite = curve_head(2).u32(count).u8(0).bytes();
        let mut stream = plane_stream(false);
        stream.record(EXACT_EDGE_CURVE, &composite);
        assert!(matches!(parse(stream), Err(CodecError::Malformed(_))));
        let mut stream = plane_stream(false);
        stream.record(EXACT_PCURVE, &composite);
        assert_eq!(unread(stream), [(RecordKind::Pcurve, 0, Cause::Unreadable)]);
        // Surface knots and surface poles.
        let surface_head = || Payload::new(false).u8(4).u8(0).u8(0).u8(0);
        for payload in [
            surface_head().u32(2).u32(count).u8(0),
            knots(knots(surface_head())).u32(count).u32(count).u8(0),
        ] {
            let mut stream = plane_stream(false);
            stream.record(EXACT_SURFACE, &payload.bytes());
            assert_eq!(
                unread(stream),
                [(RecordKind::Surface, 1, Cause::Unreadable)]
            );
        }
    }
}

#[test]
fn an_exact_stream_cut_at_any_byte_is_refused() {
    let stream = cube_stream(false, [false; 6], [false; 6]);
    let id = stream.id();
    let bytes = stream.finish();
    assert!(parse_with(id, &bytes).is_ok());
    for cut in 0..bytes.len() {
        assert!(
            matches!(
                parse_with(id, &bytes[..cut]),
                Err(CodecError::Malformed(_) | CodecError::Truncated { .. })
            ),
            "cut at {cut}"
        );
    }
}

fn spline_surface_record(stream: &Stream, u_order: u32, u_knots: &[f64]) -> Vec<u8> {
    let knot_count = u32::try_from(u_knots.len()).unwrap();
    let u_count = knot_count - u_order;
    let poles = vec![1.0; usize::try_from(u_count * 2 * 4).unwrap()];
    stream
        .payload()
        .u8(4)
        .u8(0)
        .u8(0)
        .u8(0)
        .u32(u_order)
        .u32(knot_count)
        .scalars(u_knots)
        .u32(2)
        .u32(4)
        .scalars(&[0.0, 0.0, 1.0, 1.0])
        .u32(u_count)
        .u32(2)
        .scalars(&poles)
        .u8(0)
        .bytes()
}

fn spline_curve_record(stream: &Stream, dimension: usize, order: u32, knots: &[f64]) -> Vec<u8> {
    let knot_count = u32::try_from(knots.len()).unwrap();
    let pole_count = knot_count - order;
    let poles = vec![1.0; usize::try_from(pole_count).unwrap() * (dimension + 1)];
    stream
        .payload()
        .u8(6)
        .u8(0)
        .u8(0)
        .u32(order)
        .u32(knot_count)
        .scalars(knots)
        .u32(pole_count)
        .scalars(&poles)
        .u8(0)
        .bytes()
}

fn clamped_knots(order: u32) -> Vec<f64> {
    let order = usize::try_from(order).unwrap();
    let mut knots = vec![0.0; order];
    knots.extend(vec![1.0; order]);
    knots
}

#[test]
fn bspline_knots_are_finite_and_do_not_decrease() {
    for knots in [
        [0.0, 0.0, f64::NAN, 1.0],
        [0.0, 0.0, f64::INFINITY, f64::INFINITY],
        [0.0, 1.0, 0.5, 1.0],
    ] {
        let mut surface = plane_stream(true);
        let record = spline_surface_record(&surface, 2, &knots);
        surface.record(EXACT_SURFACE, &record);
        assert_eq!(
            unread(surface),
            [(RecordKind::Surface, 1, Cause::Unreadable)],
            "surface knots {knots:?}"
        );
        for (tag, dimension, kind) in CURVE_SECTIONS {
            let mut curve = plane_stream(true);
            let record = spline_curve_record(&curve, dimension, 2, &knots);
            curve.record(tag, &record);
            assert_eq!(
                unread(curve),
                [(kind, 0, Cause::Unreadable)],
                "curve knots {knots:?}"
            );
        }
    }
}

#[test]
fn bspline_degree_is_at_most_the_admitted_degree() {
    let admitted = 21_u32;
    for order in [admitted, admitted + 1] {
        let past = |kind: RecordKind, index: usize| {
            if order > admitted {
                vec![(kind, index, Cause::Undecoded)]
            } else {
                Vec::new()
            }
        };
        let knots = clamped_knots(order);
        let mut surface = plane_stream(true);
        let record = spline_surface_record(&surface, order, &knots);
        surface.record(EXACT_SURFACE, &record);
        assert_eq!(
            unread(surface),
            past(RecordKind::Surface, 1),
            "surface order {order}"
        );
        for (tag, dimension, kind) in CURVE_SECTIONS {
            let mut curve = plane_stream(true);
            let record = spline_curve_record(&curve, dimension, order, &knots);
            curve.record(tag, &record);
            assert_eq!(unread(curve), past(kind, 0), "curve order {order}");
        }
    }
}

#[test]
fn a_record_that_does_not_read_keeps_its_place_and_costs_no_other_record() {
    let mut stream = plane_stream(true);
    // A plane record with no scalar, whose head also sets an unknown bit.
    stream.record(EXACT_SURFACE, &[5, 0x40, 0]);
    stream.plane([0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]);
    stream.loop_record(-2).coedge(1, 1, 1, NONE).terminator();
    stream.record(EXACT_EDGE_CURVE, &[5, 0]);
    stream.line_edge([0.0; 3], [1.0, 0.0, 0.0]);
    stream.record(EXACT_PCURVE, &[5, 0]);
    stream.line_pcurve([0.0; 2], [1.0, 0.0]);
    let model = parse(stream).unwrap();
    assert_eq!(
        (model.faces.len(), model.edges.len(), model.pcurves.len()),
        (3, 2, 2)
    );
    let kinds: Vec<_> = model
        .unread
        .iter()
        .map(|record| (record.kind, record.index, record.record_type))
        .collect();
    assert_eq!(
        kinds,
        [
            (RecordKind::Surface, 1, 5),
            (RecordKind::EdgeCurve, 0, 5),
            (RecordKind::Pcurve, 0, 5),
        ]
    );
    assert_eq!(model.unread[0].offset, model.faces[1].offset);
    assert!(model.unknown_bits.is_empty());
    assert_eq!(
        model.faces[1].surface.geometry,
        SurfaceGeometry::Undefined { surface_type: 5 }
    );
    assert!(matches!(
        model.faces[2].surface.geometry,
        SurfaceGeometry::Plane { .. }
    ));
    let coedge = model.loops[0].coedges[0];
    assert_eq!((coedge.edge, coedge.pcurve), (Some(1), Some(1)));
    assert!(matches!(
        model.edges[1].geometry,
        CurveGeometry::Line { .. }
    ));
}

#[test]
fn a_record_without_a_type_byte_is_refused() {
    for tag in [EXACT_SURFACE, EXACT_EDGE_CURVE, EXACT_PCURVE] {
        let mut stream = plane_stream(true);
        stream.record(tag, &[]);
        assert!(
            matches!(
                parse(stream),
                Err(CodecError::Malformed(_) | CodecError::Truncated { .. })
            ),
            "{tag:#x}"
        );
    }
}

#[test]
fn a_stream_in_which_no_surface_reads_is_refused_for_the_first_cause() {
    let order = u32::try_from(crate::brep::records::MAX_BSPLINE_DEGREE).unwrap() + 2;
    let mut bounded = Stream::new(true);
    let record = spline_surface_record(&bounded, order, &clamped_knots(order));
    bounded.record(EXACT_SURFACE, &record);
    bounded.record(EXACT_SURFACE, &[5, 0, 0]);
    assert!(matches!(parse(bounded), Err(CodecError::NotImplemented(_))));
    let mut broken = Stream::new(true);
    broken.record(EXACT_SURFACE, &[5, 0, 0]);
    assert!(matches!(parse(broken), Err(CodecError::Malformed(_))));
}

#[test]
fn coedge_edge_index_skips_composite_members() {
    let mut stream = plane_stream(false);
    stream.loop_record(-2).coedge(1, 1, NONE, NONE).terminator();
    let singular = stream.payload().u32(0).scalar(0.0).scalar(1.0).bytes();
    stream.record(EXACT_SINGULAR_USE, &singular).terminator();
    stream.line_edge([0.0; 3], [1.0, 0.0, 0.0]);
    stream.line_edge([1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
    let composite = stream
        .payload()
        .u8(2)
        .u8(0)
        .u32(2)
        .u32(0)
        .u32(1)
        .u8(0)
        .bytes();
    stream.record(EXACT_EDGE_CURVE, &composite);
    stream.line_edge([0.0; 3], [0.0, 0.0, 1.0]);
    let model = parse(stream).unwrap();
    assert_eq!(model.loops[0].coedges[0].edge, Some(3));
    assert_eq!(model.faces[0].singular_uses[0].edge, 2);
    assert!(
        matches!(&model.edges[2].geometry, CurveGeometry::Composite(members) if members == &[0, 1])
    );
}
#[test]
fn an_undefined_loop_marker_leaves_out_its_face_only() {
    for markers in [[-1, -2], [-2, i32::MIN]] {
        let mut stream = plane_stream(false);
        for (edge, marker) in (0..).zip(markers) {
            stream
                .loop_record(marker)
                .coedge(edge, 1, NONE, NONE)
                .terminator();
        }
        stream.plane([0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]);
        stream.loop_record(-2).coedge(1, 0, NONE, NONE).terminator();
        stream.line_edge([0.0; 3], [1.0, 0.0, 0.0]);
        stream.line_edge([0.0; 3], [0.0, 1.0, 0.0]);
        let model = parse(stream).unwrap();
        let left_out = model.faces[0].left_out.as_ref().unwrap();
        let marker = markers.into_iter().find(|marker| *marker != -2).unwrap();
        assert_eq!(left_out.reason, LoopDefect::Marker(marker));
        assert_eq!(left_out.edges, [0, 1]);
        assert!(model.faces[0].loops.is_empty());
        assert!(model.faces[1].left_out.is_none());
        // The loops of the left-out face keep their global indexes.
        assert_eq!(model.faces[1].loops, [2]);
        assert_eq!(model.loops[2].coedges[0].edge, Some(1));
    }
}

#[test]
fn a_loop_with_no_coedge_leaves_out_its_face_only() {
    let mut stream = plane_stream(false);
    stream.loop_record(-2).coedge(0, 1, NONE, NONE).terminator();
    stream.loop_record(0).terminator();
    stream.plane([0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]);
    stream.loop_record(-2).coedge(0, 0, NONE, NONE).terminator();
    stream.line_edge([0.0; 3], [1.0, 0.0, 0.0]);
    let model = parse(stream).unwrap();
    let left_out = model.faces[0].left_out.as_ref().unwrap();
    assert_eq!(left_out.reason, LoopDefect::NoCoedge);
    assert_eq!(left_out.offset, model.loops[1].offset);
    assert_eq!(left_out.edges, [0]);
    assert!(model.faces[1].left_out.is_none());
}
