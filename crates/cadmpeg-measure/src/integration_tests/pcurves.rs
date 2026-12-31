// SPDX-License-Identifier: Apache-2.0
//! Boundaries from pcurve uses: pcurve-only edges, use ranges recovered
//! from the vertices, also on a side shorter than the allowance, a short
//! side's pcurve read the nearer way round, pcurves witnessed by their 3D
//! curves, a pcurve chain that leaves its curve, a closed coedge on a
//! decreasing use interval, a closed coedge whose image starts at a corner, a
//! pcurve chain listed from its end to its start, a seam-cut cylinder side
//! and a cone tip closed by a pole edge.

use std::f64::consts::{PI, TAU};

use cadmpeg_ir::ids::{EdgeId, FaceId, VertexId};
use cadmpeg_ir::topology::{BodyKind, Sense};

use crate::reason::{Category, CaveatCode, UnavailableReason};
use crate::report::{FaceMeasures, MeasureReport, UvSource};
use crate::select::Selection;
use crate::test_support::builders::{
    assert_measured, assert_tight_box, measure, square_with_split_side, Builder, Circle, Frame,
};
use crate::value::Quantity;

fn everything() -> Selection {
    Selection {
        all_faces: true,
        all_edges: true,
        ..Selection::default()
    }
}

fn only_face(report: &MeasureReport) -> &FaceMeasures {
    let [face] = report.faces().as_slice() else {
        panic!("one face row");
    };
    face
}

fn uv_sources(face: &FaceMeasures) -> Vec<Option<UvSource>> {
    face.measures()
        .loops()
        .iter()
        .flat_map(|entry| entry.coedges().iter().map(|coedge| *coedge.uv_source()))
        .collect()
}

fn corners(builder: &mut Builder) -> [VertexId; 4] {
    [
        builder.vertex([0.0, 0.0, 0.0]),
        builder.vertex([1.0, 0.0, 0.0]),
        builder.vertex([1.0, 1.0, 0.0]),
        builder.vertex([0.0, 1.0, 0.0]),
    ]
}

fn square_face(builder: &mut Builder, sides: Vec<EdgeId>) -> FaceId {
    let surface = builder.plane([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    builder.face(
        &surface,
        Sense::Forward,
        &[sides
            .into_iter()
            .map(|edge| (edge, Sense::Forward))
            .collect()],
        true,
    )
}

const SIDES: [([f64; 2], [f64; 2]); 4] = [
    ([0.0, 0.0], [1.0, 0.0]),
    ([1.0, 0.0], [0.0, 1.0]),
    ([1.0, 1.0], [-1.0, 0.0]),
    ([0.0, 1.0], [0.0, -1.0]),
];

#[test]
fn pcurve_only_edges_bound_the_face_and_trace_their_lengths() {
    let mut builder = Builder::new();
    let [a, b, c, d] = corners(&mut builder);
    let sides = vec![
        builder.bare_edge(&a, &b),
        builder.bare_edge(&b, &c),
        builder.bare_edge(&c, &d),
        builder.bare_edge(&d, &a),
    ];
    let face = square_face(&mut builder, sides);
    for (position, (origin, direction)) in SIDES.into_iter().enumerate() {
        if position == 1 {
            builder.line_pcurve(&face, [0, position], [1.0, 1.0], [0.0, -1.0], [0.0, 1.0]);
        } else {
            builder.line_pcurve(&face, [0, position], origin, direction, [0.0, 1.0]);
        }
    }
    let ir = builder.finish(BodyKind::Sheet);
    let report = measure(&ir, &everything());
    let face = only_face(&report);
    assert_measured(face.measures().area(), 1.0, 1.0);
    assert_measured(face.measures().boundary_length(), 4.0, 4.0);
    assert_tight_box(face.measures().bbox(), [0.0; 3], [1.0, 1.0, 0.0], 1.0);
    assert!(uv_sources(face)
        .iter()
        .all(|source| *source == Some(UvSource::Pcurve)));
    assert_eq!(report.edges().len(), 4);
    for edge in report.edges() {
        assert_measured(edge.length(), 1.0, 1.0);
        assert!(!edge.degenerate());
    }
}

#[test]
fn a_stale_use_range_is_recovered_from_the_vertices() {
    let mut builder = Builder::new();
    let [a, b, c, d] = corners(&mut builder);
    let sides = vec![
        builder.bare_edge(&a, &b),
        builder.bare_edge(&b, &c),
        builder.bare_edge(&c, &d),
        builder.bare_edge(&d, &a),
    ];
    let face = square_face(&mut builder, sides);
    for (position, (origin, direction)) in SIDES.into_iter().enumerate() {
        let range = if position == 0 {
            [5.0, 6.0]
        } else {
            [0.0, 1.0]
        };
        builder.line_pcurve(&face, [0, position], origin, direction, range);
    }
    let ir = builder.finish(BodyKind::Sheet);
    let report = measure(&ir, &everything());
    let face = only_face(&report);
    assert_measured(face.measures().area(), 1.0, 1.0);
    assert_measured(face.measures().boundary_length(), 4.0, 4.0);
}

#[test]
fn a_recovered_use_range_starts_at_the_foot_of_its_vertex() {
    let mut builder = Builder::new();
    let [a, b, c, d] = corners(&mut builder);
    let sides = vec![
        builder.bare_edge(&a, &b),
        builder.bare_edge(&b, &c),
        builder.bare_edge(&c, &d),
        builder.bare_edge(&d, &a),
    ];
    let face = square_face(&mut builder, sides);
    for (position, (origin, direction)) in SIDES.into_iter().enumerate() {
        let range = if position == 0 {
            [0.004, 6.0]
        } else {
            [0.0, 1.0]
        };
        builder.line_pcurve(&face, [0, position], origin, direction, range);
    }
    let ir = builder.finish(BodyKind::Sheet);
    let report = measure(&ir, &everything());
    let face = only_face(&report);
    let [entry] = face.measures().loops().as_slice() else {
        panic!("one loop");
    };
    let gap = entry.max_gap().expect("a measured loop gap");
    assert!(gap <= 1.0e-12, "the loop opens by {gap} at the stale start");
    assert_measured(face.measures().area(), 1.0, 1.0);
}

#[test]
fn a_side_shorter_than_the_allowance_recovers_its_use_range() {
    let mut builder = Builder::new();
    let [a, b, c, d] = corners(&mut builder);
    let near = builder.vertex([0.005, 0.0, 0.0]);
    let sides = vec![
        builder.bare_edge(&a, &near),
        builder.bare_edge(&near, &b),
        builder.bare_edge(&b, &c),
        builder.bare_edge(&c, &d),
        builder.bare_edge(&d, &a),
    ];
    let face = square_face(&mut builder, sides);
    builder.line_pcurve(&face, [0, 0], [0.0, 0.0], [0.005, 0.0], [0.2, 7.0]);
    builder.line_pcurve(&face, [0, 1], [0.005, 0.0], [0.995, 0.0], [0.0, 1.0]);
    for (position, (origin, direction)) in SIDES.into_iter().enumerate().skip(1) {
        builder.line_pcurve(&face, [0, position + 1], origin, direction, [0.0, 1.0]);
    }
    let ir = builder.finish(BodyKind::Sheet);
    let report = measure(&ir, &everything());
    let face = only_face(&report);
    assert_measured(face.measures().area(), 1.0, 1.0);
    assert_measured(face.measures().boundary_length(), 4.0, 4.0);
}

#[test]
fn a_side_shorter_than_the_allowance_reads_its_pcurve_the_nearer_way_round() {
    let mut builder = Builder::new();
    let [a, b, c, d] = corners(&mut builder);
    let near = builder.vertex([0.005, 0.0, 0.0]);
    let sides = vec![
        builder.bare_edge(&a, &near),
        builder.bare_edge(&near, &b),
        builder.bare_edge(&b, &c),
        builder.bare_edge(&c, &d),
        builder.bare_edge(&d, &a),
    ];
    let face = square_face(&mut builder, sides);
    builder.line_pcurve(&face, [0, 0], [0.005, 0.0], [-0.005, 0.0], [0.0, 1.0]);
    builder.line_pcurve(&face, [0, 1], [0.005, 0.0], [0.995, 0.0], [0.0, 1.0]);
    for (position, (origin, direction)) in SIDES.into_iter().enumerate().skip(1) {
        builder.line_pcurve(&face, [0, position + 1], origin, direction, [0.0, 1.0]);
    }
    let ir = builder.finish(BodyKind::Sheet);
    let report = measure(&ir, &everything());
    let face = only_face(&report);
    let [entry] = face.measures().loops().as_slice() else {
        panic!("one loop");
    };
    let gap = entry.max_gap().expect("a measured loop gap");
    assert!(
        gap <= 1.0e-12,
        "the short side is read the wrong way round: gap {gap}"
    );
    assert_measured(face.measures().area(), 1.0, 1.0);
}

#[test]
fn pcurves_witnessed_by_their_curves_resolve_the_face() {
    let mut builder = Builder::new();
    let [a, b, c, d] = corners(&mut builder);
    let sides = vec![
        builder.line(&a, &b),
        builder.line(&b, &c),
        builder.line(&c, &d),
        builder.line(&d, &a),
    ];
    let face = square_face(&mut builder, sides);
    for (position, (origin, direction)) in SIDES.into_iter().enumerate() {
        builder.line_pcurve(&face, [0, position], origin, direction, [0.0, 1.0]);
    }
    let ir = builder.finish(BodyKind::Sheet);
    let report = measure(&ir, &everything());
    let face = only_face(&report);
    assert_measured(face.measures().area(), 1.0, 1.0);
    assert!(uv_sources(face)
        .iter()
        .all(|source| *source == Some(UvSource::Pcurve)));
}

#[test]
fn a_pcurve_chain_that_leaves_its_curve_is_a_mismatch() {
    let mut builder = Builder::new();
    let [a, b, c, d] = corners(&mut builder);
    let sides = vec![
        builder.line(&a, &b),
        builder.line(&b, &c),
        builder.line(&c, &d),
        builder.line(&d, &a),
    ];
    let face = square_face(&mut builder, sides);
    builder.line_pcurve(&face, [0, 0], [0.0, 0.0], [0.5, 0.5], [0.0, 1.0]);
    builder.line_pcurve(&face, [0, 0], [0.5, 0.5], [0.5, -0.5], [0.0, 1.0]);
    let ir = builder.finish(BodyKind::Sheet);
    let report = measure(&ir, &everything());
    let face = only_face(&report);
    let Quantity::Unavailable(area) = face.measures().area() else {
        panic!("the area is unavailable");
    };
    assert_eq!(
        area.reason(),
        UnavailableReason::BoundaryPcurveCurveMismatch
    );
    assert_eq!(area.category(), Category::Input);
    let coedge = &face.measures().loops()[0].coedges()[0];
    assert_eq!(area.entity(), Some(coedge.coedge().as_str()));
}

#[test]
fn a_seam_cut_cylinder_side_resolves_from_its_pcurves() {
    let radius = 10.0;
    let height = 30.0;
    let mut builder = Builder::new();
    let low = builder.vertex([radius, 0.0, 0.0]);
    let high = builder.vertex([radius, 0.0, height]);
    let bottom = builder.circle([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], radius, &low);
    let top = builder.circle(
        [0.0, 0.0, height],
        [0.0, 0.0, 1.0],
        [1.0, 0.0, 0.0],
        radius,
        &high,
    );
    let seam = builder.line(&low, &high);
    let surface = builder.cylinder(Frame::z_up([0.0; 3]), radius);
    let face = builder.face(
        &surface,
        Sense::Forward,
        &[vec![
            (bottom, Sense::Forward),
            (seam.clone(), Sense::Forward),
            (top, Sense::Reversed),
            (seam, Sense::Reversed),
        ]],
        true,
    );
    builder.line_pcurve(&face, [0, 0], [0.0, 0.0], [1.0, 0.0], [0.0, TAU]);
    builder.line_pcurve(&face, [0, 1], [TAU, 0.0], [0.0, 1.0], [0.0, height]);
    builder.line_pcurve(&face, [0, 2], [0.0, height], [1.0, 0.0], [0.0, TAU]);
    builder.line_pcurve(&face, [0, 3], [0.0, 0.0], [0.0, 1.0], [0.0, height]);
    let ir = builder.finish(BodyKind::Sheet);
    let report = measure(&ir, &everything());
    let face = only_face(&report);
    let measures = face.measures();
    assert_measured(
        measures.area(),
        2.0 * PI * radius * height,
        2.0 * radius * height,
    );
    assert_measured(measures.seam_length(), height, height);
    let sweep = measures
        .angular_sweep()
        .as_ref()
        .and_then(Quantity::measured)
        .expect("sweep");
    assert!(sweep.value().full);
    assert_eq!(*face.orientation().consistent(), Some(true));
    assert!(uv_sources(face)
        .iter()
        .all(|source| *source == Some(UvSource::Pcurve)));
}

#[test]
fn a_principal_branch_pcurve_bounds_a_cylinder_band() {
    let (radius, height) = (2.0, 5.0);
    let mut builder = Builder::new();
    let low = builder.vertex([radius, 0.0, 0.0]);
    let high = builder.vertex([radius, 0.0, height + 1.0]);
    let bottom = builder.bare_edge(&low, &low);
    let top = builder.bare_edge(&high, &high);
    let surface = builder.cylinder(Frame::z_up([0.0; 3]), radius);
    let face = builder.face(
        &surface,
        Sense::Forward,
        &[vec![(bottom, Sense::Forward)], vec![(top, Sense::Reversed)]],
        false,
    );
    builder.polar_harmonic_pcurve(&face, [0, 0], [0.0, 0.0, 0.0], [0.0, TAU]);
    builder.polar_harmonic_pcurve(&face, [1, 0], [height, 1.0, 0.0], [0.0, TAU]);
    let ir = builder.finish(BodyKind::Sheet);
    let report = measure(&ir, &everything());
    assert_measured(
        only_face(&report).measures().area(),
        TAU * radius * height,
        radius * height,
    );
}

#[test]
fn a_polar_harmonic_pcurve_that_cannot_unwrap_is_unavailable() {
    let mut builder = Builder::new();
    let u0 = (1.0e-9_f64).atan2(1.3);
    let start = builder.vertex([u0.cos(), u0.sin(), 0.0]);
    let edge = builder.bare_edge(&start, &start);
    let surface = builder.cylinder(Frame::z_up([0.0; 3]), 1.0);
    builder.face(
        &surface,
        Sense::Forward,
        &[vec![(edge, Sense::Forward)]],
        false,
    );
    let mut ir = builder.finish(BodyKind::Sheet);
    let pcurve_id = cadmpeg_ir::ids::PcurveId::mint("test:model:pcurve#jump").expect("id");
    let geometry = cadmpeg_ir::geometry::pcurve::PcurveGeometry::PolarHarmonic(
        cadmpeg_ir::geometry::pcurve::PolarHarmonicPcurve::try_new(
            cadmpeg_ir::math::Point2::new(0.3, 1.0e-9),
            cadmpeg_ir::math::Point2::new(1.0, 0.0),
            cadmpeg_ir::math::Point2::new(0.0, 0.0),
            0.0,
            0.0,
            0.0,
        )
        .expect("polar harmonic pcurve"),
    );
    ir.geometry
        .pcurves
        .push(cadmpeg_ir::geometry::pcurve::Pcurve {
            id: pcurve_id.clone(),
            geometry,
            metadata: cadmpeg_ir::geometry::pcurve::PcurveMetadata::default(),
        });
    ir.geometry.coedges[0].pcurves.push(
        cadmpeg_ir::topology::PcurveUse::over(pcurve_id, [0.0, TAU], false).expect("pcurve use"),
    );
    ir.finalize();
    let report = measure(&ir, &everything());
    assert_eq!(
        only_face(&report)
            .measures()
            .area()
            .unavailable()
            .map(crate::value::Unavailable::reason),
        Some(UnavailableReason::EvaluationWorkExhausted),
    );
}

#[test]
fn a_polar_nurbs_pcurve_that_cannot_unwrap_is_unavailable() {
    use cadmpeg_ir::geometry::pcurve::{
        Pcurve, PcurveGeometry, PcurveMetadata, PolarNurbsPole, PolarNurbsPoles, PolarPcurveNurbs,
    };
    use cadmpeg_ir::math::Point2;

    let mut builder = Builder::new();
    let u0 = (1.0e-9_f64).atan2(1.0);
    let start = builder.vertex([u0.cos(), u0.sin(), 0.0]);
    let edge = builder.bare_edge(&start, &start);
    let surface = builder.cylinder(Frame::z_up([0.0; 3]), 1.0);
    builder.face(
        &surface,
        Sense::Forward,
        &[vec![(edge, Sense::Forward)]],
        false,
    );
    let mut ir = builder.finish(BodyKind::Sheet);
    let pcurve_id = cadmpeg_ir::ids::PcurveId::mint("test:model:pcurve#polar_nurbs").expect("id");
    let nurbs = PolarPcurveNurbs::new(
        1,
        vec![0.0, 0.0, 0.314_159, 1.0, 1.0],
        PolarNurbsPoles::Polynomial {
            poles: vec![
                PolarNurbsPole {
                    radial: Point2::new(1.0, 1.0e-9),
                    axial: 0.0,
                },
                PolarNurbsPole {
                    radial: Point2::new(-1.0, 1.0e-9),
                    axial: 0.0,
                },
                PolarNurbsPole {
                    radial: Point2::new(1.0, 1.0e-9),
                    axial: 0.0,
                },
            ],
        },
        false,
    )
    .expect("polar nurbs pcurve");
    ir.geometry.pcurves.push(Pcurve {
        id: pcurve_id.clone(),
        geometry: PcurveGeometry::PolarNurbs { nurbs },
        metadata: PcurveMetadata::default(),
    });
    ir.geometry.coedges[0].pcurves.push(
        cadmpeg_ir::topology::PcurveUse::over(pcurve_id, [0.0, 1.0], false).expect("pcurve use"),
    );
    ir.finalize();
    let report = measure(&ir, &everything());
    assert_eq!(
        only_face(&report)
            .measures()
            .area()
            .unavailable()
            .map(crate::value::Unavailable::reason),
        Some(UnavailableReason::EvaluationWorkExhausted),
    );
}

#[test]
fn a_cone_tip_closes_through_its_pole_edge() {
    let mut builder = Builder::new();
    let rim = builder.vertex([10.0, 0.0, 20.0]);
    let apex = builder.vertex([0.0, 0.0, 0.0]);
    let circle = builder.circle(
        [0.0, 0.0, 20.0],
        [0.0, 0.0, 1.0],
        [1.0, 0.0, 0.0],
        10.0,
        &rim,
    );
    let seam = builder.line(&rim, &apex);
    let pole = builder.bare_edge(&apex, &apex);
    let surface = builder.cone(Frame::z_up([0.0, 0.0, 10.0]), 5.0, 0.5_f64.atan());
    let face = builder.face(
        &surface,
        Sense::Forward,
        &[vec![
            (circle, Sense::Reversed),
            (seam.clone(), Sense::Forward),
            (pole, Sense::Forward),
            (seam, Sense::Reversed),
        ]],
        true,
    );
    builder.line_pcurve(&face, [0, 0], [0.0, 10.0], [1.0, 0.0], [0.0, TAU]);
    builder.line_pcurve(&face, [0, 1], [0.0, 10.0], [0.0, -1.0], [0.0, 20.0]);
    builder.line_pcurve(&face, [0, 2], [0.0, -10.0], [1.0, 0.0], [0.0, TAU]);
    builder.line_pcurve(&face, [0, 3], [TAU, 10.0], [0.0, -1.0], [0.0, 20.0]);
    let ir = builder.finish(BodyKind::Sheet);
    let report = measure(&ir, &everything());
    let face = only_face(&report);
    let measures = face.measures();
    let slant = 10.0 * 5.0_f64.sqrt();
    assert_measured(measures.area(), PI * 10.0 * slant, 400.0);
    assert_measured(measures.boundary_length(), 20.0 * PI, 20.0);
    assert_measured(measures.seam_length(), slant, slant);
    let sources = uv_sources(face);
    assert_eq!(sources[2], Some(UvSource::Pole));
    let pole_edge = report
        .edges()
        .iter()
        .find(|edge| *edge.degenerate())
        .expect("a degenerate edge row");
    assert_measured(pole_edge.length(), 0.0, 1.0);
}

#[test]
fn a_closed_coedge_follows_its_pcurve_over_a_decreasing_use_interval() {
    let radius = 2.0;
    let mut builder = Builder::new();
    let vertex = builder.vertex([radius, 0.0, 0.0]);
    let edge = builder.circle([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], radius, &vertex);
    let surface = builder.plane([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let face = builder.face(
        &surface,
        Sense::Reversed,
        &[vec![(edge, Sense::Reversed)]],
        true,
    );
    builder.circle_pcurve(&face, [0, 0], [0.0, 0.0], radius, [TAU, 0.0]);
    let ir = builder.finish(BodyKind::Sheet);
    let report = measure(&ir, &everything());
    let face = only_face(&report);
    assert_measured(
        face.measures().area(),
        PI * radius * radius,
        radius * radius,
    );
    assert!(uv_sources(face)
        .iter()
        .all(|source| *source == Some(UvSource::Pcurve)));
}

#[test]
fn a_closed_coedge_starting_at_a_corner_reads_its_pcurve_backward() {
    let corners = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
    let mut builder = Builder::new();
    let vertex = builder.vertex([0.0; 3]);
    let edge = builder.closed_polyline(&corners.map(|[x, y]| [x, y, 0.0]), &vertex);
    let surface = builder.plane([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let face = builder.face(
        &surface,
        Sense::Reversed,
        &[vec![(edge, Sense::Reversed)]],
        true,
    );
    builder.closed_polyline_pcurve(&face, [0, 0], &corners, None);
    let ir = builder.finish(BodyKind::Sheet);
    let report = measure(&ir, &everything());
    let face = only_face(&report);
    assert_measured(face.measures().area(), 1.0, 1.0);
    assert!(uv_sources(face)
        .iter()
        .all(|source| *source == Some(UvSource::Pcurve)));
}

/// A coedge's pcurve uses form one chain from its start to its end in
/// traversal order (`docs/cad-ir.md`). The chain listed from its end to its
/// start measures the same face and adds the `boundary.pcurve-order` caveat
/// on that coedge; the chain in traversal order adds none.
#[test]
fn a_pcurve_chain_listed_backward_is_a_face_caveat() {
    for listed_backward in [false, true] {
        let (ir, coedge, _) = square_with_split_side(listed_backward);
        let report = measure(&ir, &everything());
        let face = only_face(&report);
        assert_measured(face.measures().area(), 1.0, 1.0);
        assert_measured(face.measures().boundary_length(), 4.0, 4.0);
        let caveats: Vec<_> = face
            .caveats()
            .iter()
            .filter(|caveat| caveat.code() == CaveatCode::BoundaryPcurveOrder)
            .collect();
        if listed_backward {
            let [caveat] = caveats.as_slice() else {
                panic!("one pcurve-order caveat");
            };
            assert_eq!(caveat.entity(), Some(coedge.as_str()));
            assert_eq!(caveat.category(), Category::Input);
        } else {
            assert!(
                caveats.is_empty(),
                "a chain in traversal order has no caveat"
            );
        }
    }
}

#[test]
fn closed_circle_loops_nest_from_their_pcurves() {
    let (outer, inner) = (9.5, 3.25);
    let mut builder = Builder::new();
    let outer_vertex = builder.vertex([outer, 0.0, 0.0]);
    let inner_vertex = builder.vertex([-inner, 0.0, 0.0]);
    let outer_edge = builder.arc(
        Circle {
            frame: Frame {
                origin: [0.0; 3],
                axis: [0.0, -1.0, 0.0],
                reference: [1.0, 0.0, 0.0],
            },
            radius: outer,
        },
        [0.0, TAU],
        &outer_vertex,
        &outer_vertex,
    );
    let inner_edge = builder.arc(
        Circle {
            frame: Frame {
                origin: [0.0; 3],
                axis: [0.0, 1.0, 0.0],
                reference: [-1.0, 0.0, 0.0],
            },
            radius: inner,
        },
        [0.0, TAU],
        &inner_vertex,
        &inner_vertex,
    );
    let surface = builder.plane([-9.5, 0.0, 0.0], [0.0, 1.0, 0.0], [-1.0, 0.0, 0.0]);
    let face = builder.face(
        &surface,
        Sense::Reversed,
        &[
            vec![(inner_edge, Sense::Forward)],
            vec![(outer_edge, Sense::Forward)],
        ],
        false,
    );
    builder.circle_pcurve(&face, [0, 0], [-9.5, 0.0], inner, [0.0, TAU]);
    builder.circle_pcurve_on_axes(&face, [1, 0], [-9.5, 0.0], [-1.0, 0.0], outer, [0.0, TAU]);
    let ir = builder.finish(BodyKind::Sheet);
    let report = measure(&ir, &everything());
    assert_measured(
        only_face(&report).measures().area(),
        PI * (outer * outer - inner * inner),
        outer * outer,
    );
}

#[test]
fn a_recovered_pcurve_accepts_its_fit_tolerance() {
    let mut builder = Builder::new();
    let [a, b, c, d] = corners(&mut builder);
    let sides = vec![
        builder.bare_edge(&a, &b),
        builder.bare_edge(&b, &c),
        builder.bare_edge(&c, &d),
        builder.bare_edge(&d, &a),
    ];
    let face = square_face(&mut builder, sides);
    builder.line_pcurve(&face, [0, 0], [0.0, 0.05], [1.0, 0.0], [5.0, 6.0]);
    builder.set_last_pcurve_metadata(None, Some(0.1));
    for (position, (origin, direction)) in SIDES.into_iter().enumerate().skip(1) {
        builder.line_pcurve(&face, [0, position], origin, direction, [0.0, 1.0]);
    }
    let ir = builder.finish(BodyKind::Sheet);
    let report = measure(&ir, &everything());
    let face = only_face(&report);
    assert_measured(face.measures().area(), 0.95, 1.0);
}

#[test]
fn a_fitted_pcurve_chain_joins_within_its_fit_tolerance() {
    let mut builder = Builder::new();
    let [a, b, c, d] = corners(&mut builder);
    let sides = vec![
        builder.bare_edge(&a, &b),
        builder.bare_edge(&b, &c),
        builder.bare_edge(&c, &d),
        builder.bare_edge(&d, &a),
    ];
    let face = square_face(&mut builder, sides);
    builder.line_pcurve(&face, [0, 0], [0.0, 0.05], [0.5, 0.0], [0.0, 1.0]);
    builder.set_last_pcurve_metadata(None, Some(0.1));
    builder.line_pcurve(&face, [0, 0], [0.5, 0.0], [0.5, 0.0], [0.0, 1.0]);
    builder.set_last_pcurve_metadata(None, Some(0.1));
    for (position, (origin, direction)) in SIDES.into_iter().enumerate().skip(1) {
        builder.line_pcurve(&face, [0, position], origin, direction, [0.0, 1.0]);
    }
    let ir = builder.finish(BodyKind::Sheet);
    let report = measure(&ir, &everything());
    let face = only_face(&report);
    assert_measured(face.measures().area(), 0.975, 1.0);
}

#[test]
fn disambiguate_keeps_the_direction_of_the_chosen_pcurve_interval() {
    let mut builder = Builder::new();
    let a = builder.vertex([0.0, 1.0, 0.0]);
    let b = builder.vertex([0.0, -1.0, 0.0]);
    let arc = builder.arc(
        Circle {
            frame: Frame {
                origin: [0.0; 3],
                axis: [0.0, 0.0, -1.0],
                reference: [1.0, 0.0, 0.0],
            },
            radius: 1.0,
        },
        [-PI / 2.0, PI / 2.0],
        &a,
        &b,
    );
    let chord = builder.bare_edge(&b, &a);
    let surface = builder.plane([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let face = builder.face(
        &surface,
        Sense::Forward,
        &[vec![(arc, Sense::Forward), (chord, Sense::Forward)]],
        true,
    );
    builder.circle_pcurve(&face, [0, 0], [0.0, 0.0], 1.0, [0.0, 1.0]);
    builder.clear_last_pcurve_use_range(&face, [0, 0]);
    builder.set_last_pcurve_metadata(Some([PI / 2.0, 3.0 * PI / 2.0]), None);
    builder.line_pcurve(&face, [0, 1], [0.0, -1.0], [0.0, 2.0], [0.0, 1.0]);
    let ir = builder.finish(BodyKind::Sheet);
    let report = measure(&ir, &everything());
    let face = only_face(&report);
    assert_measured(face.measures().area(), PI / 2.0, 1.0);
}

#[test]
fn a_closed_reversed_half_circle_pcurve_chain_is_flagged_backward() {
    let mut builder = Builder::new();
    let vertex = builder.vertex([1.0, 0.0, 0.0]);
    let edge = builder.circle([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], 1.0, &vertex);
    let surface = builder.plane([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let face = builder.face(
        &surface,
        Sense::Forward,
        &[vec![(edge, Sense::Forward)]],
        true,
    );
    builder.circle_pcurve(&face, [0, 0], [0.0, 0.0], 1.0, [0.0, -PI]);
    builder.circle_pcurve(&face, [0, 0], [0.0, 0.0], 1.0, [-PI, -TAU]);
    let ir = builder.finish(BodyKind::Sheet);
    let report = measure(&ir, &everything());
    let face = only_face(&report);
    assert_measured(face.measures().area(), PI, 1.0);
    let caveats: Vec<_> = face
        .caveats()
        .iter()
        .filter(|caveat| caveat.code() == CaveatCode::BoundaryPcurveOrder)
        .collect();
    assert_eq!(caveats.len(), 1, "expected one pcurve-order caveat");
}

/// The side from (0, 0) to (1, 0) lies between parameters 2 and 3 of a longer
/// spline whose ends and middle are local nearest places of their own.
#[test]
fn a_stale_use_range_is_recovered_from_a_spline_that_wanders() {
    let mut builder = Builder::new();
    let [a, b, c, d] = corners(&mut builder);
    let sides = vec![
        builder.bare_edge(&a, &b),
        builder.bare_edge(&b, &c),
        builder.bare_edge(&c, &d),
        builder.bare_edge(&d, &a),
    ];
    let face = square_face(&mut builder, sides);
    builder.open_polyline_pcurve(
        &face,
        [0, 0],
        &[
            [0.0, 2.0],
            [0.0, 3.0],
            [0.0, 0.0],
            [1.0, 0.0],
            [1.0, 3.0],
            [5.0, 5.0],
            [5.0, 4.0],
            [5.0, 5.0],
            [5.0, 6.0],
            [6.0, 6.0],
            [6.0, 5.0],
            [1.0, 3.0],
            [1.0, 2.0],
        ],
        Some([20.0, 21.0]),
    );
    for (position, (origin, direction)) in SIDES.into_iter().enumerate().skip(1) {
        builder.line_pcurve(&face, [0, position], origin, direction, [0.0, 1.0]);
    }
    let ir = builder.finish(BodyKind::Sheet);
    let report = measure(&ir, &everything());
    let face = only_face(&report);
    assert_measured(face.measures().area(), 1.0, 1.0);
    assert_measured(face.measures().boundary_length(), 4.0, 4.0);
}

#[test]
fn a_side_across_the_closing_point_of_a_closed_spline_pcurve_resolves() {
    let mut builder = Builder::new();
    let [a, b, c, d] = corners(&mut builder);
    let sides = vec![
        builder.bare_edge(&a, &b),
        builder.bare_edge(&b, &c),
        builder.bare_edge(&c, &d),
        builder.bare_edge(&d, &a),
    ];
    let face = square_face(&mut builder, sides);
    let outline = [[0.5, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0], [0.0, 0.0]];
    for position in 0..4 {
        builder.closed_polyline_pcurve(&face, [0, position], &outline, None);
    }
    let ir = builder.finish(BodyKind::Sheet);
    let report = measure(&ir, &everything());
    let face = only_face(&report);
    assert_measured(face.measures().area(), 1.0, 1.0);
    assert_measured(face.measures().boundary_length(), 4.0, 4.0);
}
