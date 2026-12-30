// SPDX-License-Identifier: Apache-2.0
//! Trimmed curves that bound an edge without a vertex, and trims that lie
//! outside the knot domain of their parameter-space curve.

use std::f64::consts::TAU;

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::math::{Point2, Point3};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::DirectedParameterRange;
use cadmpeg_parasolid::records::fields::NULL_REAL as MISSING_TOLERANCE;
use cadmpeg_parasolid::test_support::{transmit::transmit_prefix, xt_nodes::XtNodes};

use crate::loss::XtLossCode;

use super::decode;
use crate::test_support::transmit_file;

/// The height of the ring edge, in metres.
const HEIGHT: f64 = 0.02;
/// The tolerance of the ring edge, in metres.
const TOLERANCE: f64 = 2.0e-6;

/// The loss where a trim extends its parameter-space curve.
const EXTENDED: XtLossCode = XtLossCode::GeometryCarrierAssumed;
/// The loss where the points of a trim are not the start of the ring.
const CONFLICT: XtLossCode = XtLossCode::TopologyRingEdgeStartConflict;

/// What names the curve of the ring edge.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Named {
    /// The FIN of a tolerant EDGE.
    Fin,
    /// The EDGE.
    Edge,
    /// The FIN, beside the curve 77 that the EDGE names.
    FinBesideEdge,
}

/// The curve of the ring edge.
struct Ring {
    /// Pushes the surface that the ring bounds, as node 100.
    surface: fn(&mut XtNodes),
    /// Pushes the curve that the FIN names, as node 75.
    curve: fn(&mut XtNodes, [[f64; 3]; 2], [f64; 2]),
    named: Named,
    points: [[f64; 3]; 2],
    parameters: [f64; 2],
}

/// What the decoder makes of the ring edge.
#[derive(Debug)]
struct Decoded {
    vertex: Point3,
    /// The interval of the pcurve on the tube.
    interval: Option<[f64; 2]>,
    losses: Vec<LossNote>,
}

impl Decoded {
    fn charges(&self, code: XtLossCode) -> bool {
        self.losses.iter().any(|loss| loss.code == code.kind())
    }

    fn starts_at(&self, [x, y, z]: [f64; 3]) -> bool {
        let expected = Point3::new(1000.0 * x, 1000.0 * y, 1000.0 * z);
        self.vertex.distance(expected) <= 1.0e-9
    }
}

/// The square tube of half diagonal 10 mm around the z axis. It closes at
/// `u = 0` and `u = 1`, and its record does not state a period.
fn square_tube(nodes: &mut XtNodes) {
    let corners = [
        [0.01, 0.0],
        [0.0, 0.01],
        [-0.01, 0.0],
        [0.0, -0.01],
        [0.01, 0.0],
    ];
    let poles: Vec<[f64; 3]> = corners
        .iter()
        .flat_map(|[x, y]| [[*x, *y, 0.0], [*x, *y, 0.04]])
        .collect();
    nodes.nurbs_surface(
        100,
        110,
        ([1, 1], [5, 2]),
        &poles,
        [&[0.0, 0.25, 0.5, 0.75, 1.0], &[0.0, 1.0]],
        [&[2, 1, 1, 1, 2], &[2, 2]],
    );
}

/// The blend of a ball of 2 mm between the plane 101 and a post of radius
/// 10 mm. Its spine is a circle of radius 12 mm that closes at `u = 0` and
/// `u = 1`, and its record does not state a period.
fn blend_around_a_post(nodes: &mut XtNodes) {
    nodes.cylinder(201, [0.0; 3], [0.0, 0.0, 1.0], 0.01, [1.0, 0.0, 0.0]);
    closed_circle(nodes, 0.012, HEIGHT + 0.002);
    nodes.blend_surface(100, [101, 201], 202, 0.002);
}

/// The circle 202 about the z axis, as a B-spline over `[0, 1]` that states no
/// period.
fn closed_circle(nodes: &mut XtNodes, radius: f64, height: f64) {
    let half = std::f64::consts::FRAC_1_SQRT_2;
    let poles: Vec<[f64; 4]> = [
        [1.0, 0.0],
        [1.0, 1.0],
        [0.0, 1.0],
        [-1.0, 1.0],
        [-1.0, 0.0],
        [-1.0, -1.0],
        [0.0, -1.0],
        [1.0, -1.0],
        [1.0, 0.0],
    ]
    .iter()
    .enumerate()
    .map(|(index, [x, y])| {
        let weight = if index % 2 == 0 { 1.0 } else { half };
        [x * radius, y * radius, height, 1.0].map(|value| value * weight)
    })
    .collect();
    nodes.rational_nurbs_curve(
        202,
        210,
        2,
        &poles,
        &[0.0, 0.25, 0.5, 0.75, 1.0],
        &[3, 2, 2, 2, 3],
    );
}

/// The contact of the ball with the plane, from a quarter of a turn before the
/// start of the spine.
fn along_the_blend(nodes: &mut XtNodes, points: [[f64; 3]; 2], parameters: [f64; 2]) {
    nodes
        .planar_nurbs_curve(
            80,
            120,
            1,
            &[[-0.25, 0.0], [0.75, 0.0]],
            &[0.0, 1.0],
            &[2, 2],
        )
        .sp_curve(70, 100, 80)
        .trimmed_curve(75, 70, points, parameters);
}

/// The parameter-space curve once around the tube at [`HEIGHT`].
fn around(nodes: &mut XtNodes, points: [[f64; 3]; 2], parameters: [f64; 2]) {
    nodes
        .planar_nurbs_curve(80, 120, 1, &[[0.0, 0.5], [1.0, 0.5]], &[0.0, 1.0], &[2, 2])
        .sp_curve(70, 100, 80)
        .trimmed_curve(75, 70, points, parameters);
}

/// The square around the tube at [`HEIGHT`] as a curve in space.
fn square(nodes: &mut XtNodes, points: [[f64; 3]; 2], parameters: [f64; 2]) {
    square_curve(nodes);
    nodes.trimmed_curve(75, 70, points, parameters);
}

fn square_curve(nodes: &mut XtNodes) {
    nodes.nurbs_curve(
        70,
        120,
        1,
        &[
            [0.01, 0.0, HEIGHT],
            [0.0, 0.01, HEIGHT],
            [-0.01, 0.0, HEIGHT],
            [0.0, -0.01, HEIGHT],
            [0.01, 0.0, HEIGHT],
        ],
        &[0.0, 0.25, 0.5, 0.75, 1.0],
        &[2, 1, 1, 1, 2],
    );
}

/// Decode the tube and a plane across it that share the ring edge.
fn ring(ring: &Ring) -> Decoded {
    find_ring(ring).expect("one ring edge")
}

/// The ring edge, unless the decoder omits it.
fn find_ring(ring: &Ring) -> Option<Decoded> {
    let mut nodes = XtNodes::new();
    nodes
        .body(900, 3, 901, 902)
        .region(902, 900, 901, (1, 1), b'S')
        .shell(901, 900, 902, 10)
        .face(10, 901, 20, 100, true, (11, 1), 1)
        .face(11, 901, 21, 101, true, (1, 10), 1)
        .loop_(20, 30, 10, 1)
        .loop_(21, 31, 11, 1)
        .fin(30, 20, 30, 30, 1, 31, 40, true);
    if ring.named != Named::Edge {
        nodes.byte_at(18, 0).byte_at(19, 75);
    }
    nodes.fin(31, 21, 31, 31, 1, 30, 40, false);
    match ring.named {
        Named::Fin => nodes.tolerant_edge(40, 30, TOLERANCE),
        Named::Edge => nodes.edge(40, 30, 75),
        Named::FinBesideEdge => nodes.edge(40, 30, 77),
    };
    (ring.surface)(&mut nodes);
    nodes.plane(101, [0.0, 0.0, HEIGHT], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    (ring.curve)(&mut nodes, ring.points, ring.parameters);
    let mut stream = transmit_prefix(b": TRANSMIT FILE", b"SCH_3201255_32001_13006");
    stream.extend(nodes.stream_body());
    let decoded = decode(&transmit_file("binary", "\n", &stream)).unwrap();
    let losses = decoded.report().losses.clone();
    let model = &decoded.ir().geometry;
    let [edge] = model.edges.as_slice() else {
        return None;
    };
    let start = &edge.ends.as_ref().expect("the ring closes").start;
    let vertex = model.vertices.iter().find(|vertex| vertex.id == *start);
    let point = &vertex.expect("the vertex of the ring").point;
    let point = model.points.iter().find(|candidate| candidate.id == *point);
    Some(Decoded {
        vertex: point.expect("its point").position().get(),
        interval: model
            .coedges
            .iter()
            .flat_map(|coedge| &coedge.pcurves)
            .find_map(|used| Some(used.parameter_range?.endpoints())),
        losses,
    })
}

/// The corner of the square where a full turn starts and ends.
const CORNER: [f64; 3] = [0.01, 0.0, HEIGHT];

fn trimmed(points: [[f64; 3]; 2], parameters: [f64; 2]) -> Ring {
    Ring {
        surface: square_tube,
        curve: around,
        named: Named::Fin,
        points,
        parameters,
    }
}

/// The next corner of the square.
const NEXT_CORNER: [f64; 3] = [0.0, 0.01, HEIGHT];

#[test]
fn a_trim_whole_widths_from_the_knot_domain_moves_into_it() {
    for (stated, moved) in [
        ([-1.0, 0.0], [0.0, 1.0]),
        ([0.0, -1.0], [1.0, 0.0]),
        ([3.0, 4.0], [0.0, 1.0]),
    ] {
        let decoded = ring(&trimmed([CORNER; 2], stated));
        assert!(decoded.starts_at(CORNER), "{stated:?}: {decoded:?}");
        assert_eq!(decoded.interval, Some(moved));
        assert!(!decoded.charges(EXTENDED), "{decoded:?}");
        assert!(!decoded.charges(CONFLICT), "{decoded:?}");
    }
}

#[test]
fn a_trim_moves_only_where_its_points_are_on_the_moved_interval() {
    let shifted = |millimetres: f64| {
        let [x, y, z] = CORNER;
        let point = [x, y, z + millimetres / 1000.0];
        ring(&trimmed([CORNER, point], [-1.0, 0.0]))
    };
    let within = shifted(0.9e-5);
    assert_eq!(within.interval, Some([0.0, 1.0]));
    assert!(!within.charges(EXTENDED), "{within:?}");
    assert!(shifted(1.1e-5).charges(EXTENDED));
    let null = ring(&trimmed([[MISSING_TOLERANCE; 3]; 2], [-1.0, 0.0]));
    assert!(null.charges(EXTENDED), "{null:?}");
    let over_the_seam = ring(&trimmed([[-0.01, 0.0, HEIGHT]; 2], [-0.5, 0.5]));
    assert!(over_the_seam.charges(EXTENDED), "{over_the_seam:?}");
}

#[test]
fn a_trim_in_the_knot_domain_keeps_its_interval() {
    let decoded = ring(&trimmed([CORNER; 2], [0.0, 1.0]));
    assert!(decoded.starts_at(CORNER));
    assert_eq!(decoded.interval, Some([0.0, 1.0]));
    assert!(!decoded.charges(EXTENDED), "{decoded:?}");
}

#[test]
fn a_ring_starts_where_its_trim_closes() {
    let agrees = ring(&trimmed([CORNER; 2], [0.0, 1.0]));
    assert!(agrees.starts_at(CORNER));
    assert!(!agrees.charges(CONFLICT), "{agrees:?}");
    let null = ring(&trimmed([[MISSING_TOLERANCE; 3]; 2], [0.0, 1.0]));
    assert!(null.starts_at(CORNER));
    assert!(!null.charges(CONFLICT), "{null:?}");
    for points in [[NEXT_CORNER; 2], [CORNER, NEXT_CORNER]] {
        let conflict = ring(&trimmed(points, [0.0, 1.0]));
        assert!(conflict.starts_at(CORNER), "{conflict:?}");
        assert!(conflict.charges(CONFLICT), "{conflict:?}");
    }
}

/// The blend names a support that the stream does not hold, so it has no
/// sections.
#[test]
fn a_ring_on_an_unsolved_blend_starts_at_the_point_of_its_trim() {
    let on_blend = |points| {
        find_ring(&Ring {
            surface: |nodes| {
                nodes
                    .circle(
                        202,
                        [0.0, 0.0, 0.022],
                        [0.0, 0.0, 1.0],
                        [1.0, 0.0, 0.0],
                        0.012,
                    )
                    .blend_surface(100, [101, 999], 202, 0.002);
            },
            curve: along_the_blend,
            named: Named::Fin,
            points,
            parameters: [0.0, 1.0],
        })
    };
    let start = [0.0, -0.012, HEIGHT];
    let decoded = on_blend([start; 2]).expect("the ring");
    assert!(decoded.starts_at(start), "{decoded:?}");
    assert!(!decoded.charges(CONFLICT), "{decoded:?}");
    assert!(on_blend([start, [0.012, 0.0, HEIGHT]]).is_none());
}

/// The tolerance to the original curve, 3e-6 m, bounds the miss of the points
/// on the surface.
#[test]
fn a_ring_on_an_original_curve_is_held_to_the_tolerance_of_its_surface_curve() {
    let missed = |metres: f64| {
        let [x, y, z] = CORNER;
        ring(&Ring {
            surface: square_tube,
            curve: |nodes, points, parameters| {
                square_curve(nodes);
                nodes
                    .planar_nurbs_curve(80, 130, 1, &[[0.0, 0.5], [1.0, 0.5]], &[0.0, 1.0], &[2, 2])
                    .sp_curve(71, 100, 80);
                for (at, byte) in (23..).zip(70_u16.to_be_bytes()) {
                    nodes.byte_at(at, byte);
                }
                for (at, byte) in (25..).zip(3.0e-6_f64.to_be_bytes()) {
                    nodes.byte_at(at, byte);
                }
                nodes.trimmed_curve(75, 71, points, parameters);
            },
            named: Named::Fin,
            points: [[x, y, z + metres]; 2],
            parameters: [0.0, 1.0],
        })
    };
    let within = missed(2.9e-6);
    assert!(within.starts_at(CORNER), "{within:?}");
    assert!(!within.charges(CONFLICT), "{within:?}");
    assert!(missed(3.1e-6).charges(CONFLICT));
}

#[test]
fn a_ring_on_a_solved_curve_is_held_to_the_points_of_its_trim() {
    for named in [Named::Fin, Named::Edge] {
        let solved = |points| {
            ring(&Ring {
                surface: square_tube,
                curve: square,
                named,
                points,
                parameters: [0.0, 1.0],
            })
        };
        let agrees = solved([CORNER; 2]);
        assert!(agrees.starts_at(CORNER));
        assert!(!agrees.charges(CONFLICT), "{agrees:?}");
        let conflict = solved([NEXT_CORNER; 2]);
        assert!(conflict.starts_at(CORNER));
        assert!(conflict.charges(CONFLICT), "{conflict:?}");
    }
}

#[test]
fn the_tolerance_of_the_edge_bounds_the_miss_of_its_trim() {
    let missed = |millimetres: f64| {
        let [x, y, z] = CORNER;
        ring(&trimmed([[x, y, z + millimetres / 1000.0]; 2], [0.0, 1.0]))
    };
    let own = 1000.0 * TOLERANCE;
    assert!(!missed(0.9 * own).charges(CONFLICT));
    assert!(missed(1.1 * own).charges(CONFLICT));
}

#[test]
fn a_ring_on_a_blend_starts_a_turn_of_its_closed_spine_away() {
    let start = [0.0, -0.012, HEIGHT];
    let decoded = ring(&Ring {
        surface: blend_around_a_post,
        curve: along_the_blend,
        named: Named::Fin,
        points: [start; 2],
        parameters: [0.0, 1.0],
    });
    assert!(decoded.starts_at(start), "{decoded:?}");
    assert_eq!(decoded.interval, Some([0.0, 1.0]));
    assert!(!decoded.charges(CONFLICT), "{decoded:?}");
}

/// The moved ends of the trim are its points on each of these surfaces, but the
/// parameters of the edges beside it follow on from where it is.
#[test]
fn a_trim_between_vertices_stays_in_its_loop() {
    for (around, expects_extended) in [(CYLINDER, false), (CLOSED_SWEEP, true), (BLEND, false)] {
        let decoded = triangle(&around, &[0.0, 1.0]);
        assert_eq!(
            decoded.charges(EXTENDED),
            expects_extended,
            "{:?}",
            decoded.losses
        );
        assert_eq!(decoded.interval, Some([1.0, 1.25]));
        assert_eq!(decoded.joints.len(), 3);
        for (end, start) in decoded.joints {
            assert!((end.u - start.u).abs() <= 1.0e-9, "{end:?} {start:?}");
        }
    }
}

#[test]
fn an_interval_that_no_curve_covers_is_reported() {
    let closed = triangle(&CYLINDER, &[0.0, 0.5, 1.0]);
    assert_eq!(closed.interval, Some([1.0, 1.25]));
    assert!(!closed.charges(XtLossCode::TopologyPcurveIntervalDropped));
    assert!(!closed.charges(EXTENDED));

    // Open quadratic whose last span extrapolates through both vertices outside [0, 1].
    let dropped = triangle(&CYLINDER, &[0.2, 0.52, 1.0]);
    assert_eq!(dropped.interval, None);
    assert!(dropped.charges(XtLossCode::TopologyPcurveIntervalDropped));
}

/// A surface that closes in `u`, with a triangle on it.
struct Around {
    /// Writes the surface as record 100.
    surface: fn(&mut XtNodes),
    /// The width of `u` once around.
    turn: f64,
    /// The start of a turn, the point a quarter turn on, and the point across
    /// the surface from there.
    corners: [[f64; 3]; 3],
    /// The parameter `v` of the last corner. That of the others is zero.
    across: f64,
}

const RADIUS: f64 = 0.01;
const BESIDE_THE_AXIS: [[f64; 3]; 3] = [
    [RADIUS, 0.0, 0.0],
    [0.0, RADIUS, 0.0],
    [0.0, RADIUS, RADIUS],
];

const CYLINDER: Around = Around {
    surface: |nodes| {
        nodes.cylinder(100, [0.0; 3], [0.0, 0.0, 1.0], RADIUS, [1.0, 0.0, 0.0]);
    },
    turn: TAU,
    corners: BESIDE_THE_AXIS,
    across: RADIUS,
};

/// Its section closes and states no period.
const CLOSED_SWEEP: Around = Around {
    surface: |nodes| {
        closed_circle(nodes, RADIUS, 0.0);
        nodes.swept_surface(100, 202, [0.0, 0.0, 1.0]);
    },
    turn: 1.0,
    corners: BESIDE_THE_AXIS,
    across: RADIUS,
};

/// Its spine closes and states no period.
const BLEND: Around = Around {
    surface: |nodes| {
        blend_around_a_post(nodes);
        nodes.plane(101, [0.0, 0.0, HEIGHT], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    },
    turn: 1.0,
    corners: [
        [0.012, 0.0, HEIGHT],
        [0.0, 0.012, HEIGHT],
        [0.0, 0.010, HEIGHT + 0.002],
    ],
    across: 1.0,
};

/// What the decoder makes of a triangle.
struct Triangle {
    /// The interval of the first edge's pcurve.
    interval: Option<[f64; 2]>,
    /// The end of each pcurve and the start of the next one.
    joints: Vec<(Point2, Point2)>,
    losses: Vec<LossNote>,
}

impl Triangle {
    fn charges(&self, code: XtLossCode) -> bool {
        self.losses.iter().any(|loss| loss.code == code.kind())
    }
}

/// A triangle on the surface `around`. Its first edge runs a quarter turn along
/// the turn after a parameter-space curve with poles at these `turns`.
fn triangle(around: &Around, turns: &[f64]) -> Triangle {
    let corners = around.corners;
    let poles: Vec<_> = turns.iter().map(|at| [at * around.turn, 0.0]).collect();
    let quarter = 1.25 * around.turn;
    let mut nodes = XtNodes::new();
    nodes
        .body(900, 3, 901, 902)
        .region(902, 900, 901, (1, 1), b'S')
        .shell(901, 900, 902, 10)
        .face(10, 901, 20, 100, true, (1, 1), 1)
        .loop_(20, 30, 10, 1);
    (around.surface)(&mut nodes);
    // The vertex of a FIN is where it ends.
    for (index, (fin, next, previous)) in (0..).zip([(30, 31, 32), (31, 32, 30), (32, 30, 31)]) {
        nodes
            .fin(fin, 20, next, previous, 50 + index, 1, 40 + index, true)
            .byte_at(18, 0)
            .byte_at(19, 75 + index.to_be_bytes()[1])
            .tolerant_edge(40 + index, fin, TOLERANCE)
            .vertex(50 + index, fin, 60 + index)
            .point(60 + index, corners[(usize::from(index) + 1) % 3]);
    }
    let degree = poles.len() - 1;
    let ends = u16::try_from(poles.len()).unwrap();
    nodes
        .planar_nurbs_curve(
            80,
            120,
            u16::try_from(degree).unwrap(),
            &poles,
            &[0.0, 1.0],
            &[ends, ends],
        )
        .sp_curve(70, 100, 80)
        .trimmed_curve(75, 70, [corners[0], corners[1]], [1.0, 1.25]);
    for (sp, trim, plane, uv, points) in [
        (
            71,
            76,
            81,
            [[quarter, 0.0], [quarter, around.across]],
            [corners[1], corners[2]],
        ),
        (
            72,
            77,
            82,
            [[quarter, around.across], [around.turn, 0.0]],
            [corners[2], corners[0]],
        ),
    ] {
        nodes
            .planar_nurbs_curve(plane, 10 * plane - 680, 1, &uv, &[0.0, 1.0], &[2, 2])
            .sp_curve(sp, 100, plane)
            .trimmed_curve(trim, sp, points, [0.0, 1.0]);
    }
    let mut stream = transmit_prefix(b": TRANSMIT FILE", b"SCH_3201255_32001_13006");
    stream.extend(nodes.stream_body());
    let decoded = decode(&transmit_file("binary", "\n", &stream)).unwrap();
    let model = &decoded.ir().geometry;
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let uses: Vec<_> = ["#30", "#31", "#32"]
        .iter()
        .map(|fin| {
            let coedge = model
                .coedges
                .iter()
                .find(|coedge| coedge.id.as_str().ends_with(fin))
                .expect("a coedge");
            assert!(
                !coedge.pcurves.is_empty(),
                "{fin}: {:?}",
                decoded.report().losses
            );
            let used = &coedge.pcurves[0];
            let pcurve = model.pcurves.iter().find(|pcurve| pcurve.id == used.pcurve);
            let interval = used.parameter_range.map(DirectedParameterRange::endpoints);
            (&pcurve.expect("its pcurve").geometry, interval)
        })
        .collect();
    let ends: Vec<_> = uses
        .iter()
        .filter_map(|(pcurve, interval)| {
            Some((*interval)?.map(|parameter| {
                cadmpeg_ir::eval::decode::pcurve_uv(&ctx, pcurve, parameter)
                    .expect("a point")
                    .get()
            }))
        })
        .collect();
    Triangle {
        interval: uses[0].1,
        joints: (0..ends.len())
            .map(|index| (ends[index][1], ends[(index + 1) % ends.len()][0]))
            .collect(),
        losses: decoded.report().losses.clone(),
    }
}

/// A FIN that runs a turn of the spine from a quarter of a turn before its
/// start. The EDGE names a whole circle, 77.
fn around_a_named_circle(circle: fn(&mut XtNodes)) -> Decoded {
    ring(&Ring {
        surface: circle,
        curve: along_the_blend,
        named: Named::FinBesideEdge,
        points: [[0.0, -0.012, HEIGHT]; 2],
        parameters: [0.0, 1.0],
    })
}

#[test]
fn a_ring_on_a_bare_circle_keeps_a_pcurve_that_starts_elsewhere() {
    let decoded = around_a_named_circle(|nodes| {
        blend_around_a_post(nodes);
        let axis = [0.0, 0.0, 1.0];
        nodes.circle(77, [0.0, 0.0, HEIGHT], axis, [1.0, 0.0, 0.0], 0.012);
    });
    assert_eq!(decoded.interval, Some([0.0, 1.0]), "{decoded:?}");
}

/// The pcurve closes 0.1 mm beside the circle.
#[test]
fn a_ring_on_a_bare_circle_refuses_a_pcurve_beside_it() {
    let decoded = around_a_named_circle(|nodes| {
        blend_around_a_post(nodes);
        let axis = [0.0, 0.0, 1.0];
        nodes.circle(77, [0.0, 0.0, HEIGHT], axis, [1.0, 0.0, 0.0], 0.0121);
    });
    assert_eq!(decoded.interval, None, "{decoded:?}");
}

/// The points of the trim lie beside the chart by less than its chordal error,
/// 5e-6 m, and the EDGE states no tolerance.
#[test]
fn a_ring_on_a_chart_is_held_to_the_tolerance_of_the_chart() {
    let missed = |metres: f64| {
        let [x, y, z] = CORNER;
        ring(&Ring {
            surface: square_tube,
            curve: |nodes, points, parameters| {
                nodes
                    .chart(
                        131,
                        (0.0, 1.0),
                        5.0e-6,
                        &[
                            [0.01, 0.0, HEIGHT],
                            [0.0, 0.01, HEIGHT],
                            [-0.01, 0.0, HEIGHT],
                            [0.0, -0.01, HEIGHT],
                            [0.01, 0.0, HEIGHT],
                        ],
                    )
                    .limit(132, b'H', [0.01, 0.0, HEIGHT])
                    .limit(133, b'H', [0.01, 0.0, HEIGHT])
                    .intersection(70, [100, 101], 131, (132, 133))
                    .trimmed_curve(75, 70, points, parameters);
            },
            named: Named::Edge,
            points: [[x, y, z + metres]; 2],
            parameters: [0.0, 0.04 * std::f64::consts::SQRT_2],
        })
    };
    let within = missed(4.9e-6);
    assert!(within.starts_at(CORNER), "{within:?}");
    assert!(!within.charges(CONFLICT), "{within:?}");
    assert!(missed(5.1e-6).charges(CONFLICT));
}
