// SPDX-License-Identifier: Apache-2.0
//! The range on which a pcurve use is written, and its knots.
use std::f64::consts::TAU;

use cadmpeg_ir::geometry::pcurve::{
    CirclePcurve, LinePcurve, Pcurve, PcurveGeometry, PcurveMetadata, PcurveNurbs, TrimmedPcurve,
};
use cadmpeg_ir::ids::PcurveId;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::scalar::DirectedParameterRange;
use cadmpeg_ir::scalar::FiniteVector;
use cadmpeg_ir::topology::{PcurveUse, Sense};

use super::super::{pcurve_nurbs, use_range, UseRange};

fn spline() -> PcurveGeometry {
    PcurveGeometry::Nurbs {
        nurbs: PcurveNurbs::from_lanes(
            1,
            vec![1.0, 1.0, 3.0, 3.0],
            vec![Point2::new(1.0, 2.0), Point2::new(3.0, 6.0)],
            None,
            false,
        )
        .expect("a spline"),
    }
}

fn line() -> PcurveGeometry {
    PcurveGeometry::Line(
        LinePcurve::try_new(Point2::new(0.0, 1.0), Point2::new(2.0, 0.0)).expect("a line"),
    )
}

fn circle() -> PcurveGeometry {
    PcurveGeometry::Circle(
        CirclePcurve::try_new(
            Point2::new(0.0, 0.0),
            Point2::new(1.0, 0.0),
            Point2::new(0.0, 1.0),
            1.0,
        )
        .expect("a circle"),
    )
}

fn use_over(range: Option<[f64; 2]>) -> PcurveUse {
    PcurveUse {
        parameter_range: range
            .map(|range| DirectedParameterRange::new(range).expect("a directed range")),
        ..PcurveUse::new(PcurveId::mint("test:model:pcurve#use").expect("identity grammar"))
    }
}

fn rising(directed: Option<[f64; 2]>) -> (Sense, Option<[f64; 2]>) {
    match directed {
        Some([start, end]) if end < start => (Sense::Reversed, Some([end, start])),
        _ => (Sense::Forward, directed),
    }
}

fn written(
    geometry: &PcurveGeometry,
    stated: Option<[f64; 2]>,
    edge: Option<[f64; 2]>,
) -> Option<Vec<[f64; 2]>> {
    let (sense, edge) = rising(edge);
    written_with_record_range(geometry, None, stated, sense, edge)
}

fn written_with_record_range(
    geometry: &PcurveGeometry,
    record: Option<[f64; 2]>,
    stated: Option<[f64; 2]>,
    sense: Sense,
    edge: Option<[f64; 2]>,
) -> Option<Vec<[f64; 2]>> {
    let use_ = use_over(stated);
    let pcurve = Pcurve {
        id: use_.pcurve.clone(),
        geometry: geometry.clone(),
        metadata: PcurveMetadata::general(
            None,
            record.map(|range| FiniteVector::new(range).expect("a finite range")),
            None,
        ),
    };
    let range = match use_range(&use_, &pcurve, sense, edge) {
        UseRange::Range(range) => Some(range),
        UseRange::OutsideDomain | UseRange::Missing => None,
    };
    pcurve_nurbs(geometry, range).map(|curve| curve.points)
}

#[test]
fn the_range_of_the_pcurve_comes_before_the_range_of_the_edge() {
    let record = Some([1.5, 2.0]);
    let part = vec![[1.5, 3.0], [2.0, 4.0]];
    let against = vec![[2.0, 4.0], [1.5, 3.0]];
    let written =
        |stated, sense, edge| written_with_record_range(&spline(), record, stated, sense, edge);
    for edge in [Some([1.0, 3.0]), None] {
        assert_eq!(written(None, Sense::Forward, edge), Some(part.clone()));
        assert_eq!(written(None, Sense::Reversed, edge), Some(against.clone()));
    }
    assert_eq!(
        written(Some([1.0, 1.5]), Sense::Reversed, Some([1.0, 3.0])),
        Some(vec![[1.0, 2.0], [1.5, 3.0]])
    );
}

#[test]
fn a_stated_range_outside_the_spline_is_not_written_as_the_whole_spline() {
    assert_eq!(
        written(&spline(), Some([1.5, 2.0]), None),
        Some(vec![[1.5, 3.0], [2.0, 4.0]])
    );
    assert_eq!(written(&spline(), Some([2.0, 4.0]), None), None);
}

#[test]
fn the_range_of_an_edge_bounds_a_pcurve_only_inside_its_domain() {
    let whole = Some(vec![[1.0, 2.0], [3.0, 6.0]]);
    assert_eq!(
        written(&spline(), None, Some([2.0, 1.5])),
        Some(vec![[2.0, 4.0], [1.5, 3.0]])
    );
    assert_eq!(written(&spline(), None, Some([2.0, 4.0])), whole);
    assert_eq!(written(&spline(), None, None), whole);
    assert_eq!(
        written(&line(), None, Some([2.0, 4.0])),
        Some(vec![[4.0, 1.0], [8.0, 1.0]])
    );
    assert_eq!(written(&line(), None, None), None);
}

#[test]
fn a_trim_bounds_a_use_without_a_range() {
    let trimmed = PcurveGeometry::Trimmed(
        TrimmedPcurve::try_new([1.0, 2.0], true, Box::new(line())).expect("a trimmed line"),
    );
    assert_eq!(
        written(&trimmed, None, None),
        Some(vec![[2.0, 1.0], [4.0, 1.0]])
    );
}

#[test]
fn a_pcurve_without_knots_takes_one_unit_for_each_span() {
    let knots = |geometry: PcurveGeometry, range| {
        pcurve_nurbs(&geometry, Some(range)).expect("a curve").knots
    };
    assert_eq!(knots(line(), [5.0, 9.0]), [0.0, 0.0, 1.0, 1.0]);
    assert_eq!(knots(spline(), [1.5, 2.0]), [1.5, 1.5, 2.0, 2.0]);
    for turn in [TAU, TAU * (1.0 + 4.0 * f64::EPSILON)] {
        assert_eq!(
            knots(circle(), [0.0, turn]),
            [0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 2.0, 3.0, 3.0, 4.0, 4.0, 4.0]
        );
    }
}

#[test]
fn edge_range_rounding_overshoot_clamps_to_pcurve_domain() {
    let use_ = use_over(None);
    let pcurve = Pcurve {
        id: use_.pcurve.clone(),
        geometry: spline(),
        metadata: PcurveMetadata::general(None, None, None),
    };
    assert_eq!(
        use_range(&use_, &pcurve, Sense::Forward, Some([1.5, 3.0 + 1e-15])),
        UseRange::Range([1.5, 3.0])
    );
    assert_eq!(
        use_range(&use_, &pcurve, Sense::Reversed, Some([1.0 - 1e-15, 2.5])),
        UseRange::Range([2.5, 1.0])
    );
}

#[test]
fn tiny_domain_does_not_get_absolute_floor_slack() {
    let tiny = PcurveGeometry::Nurbs {
        nurbs: PcurveNurbs::from_lanes(
            1,
            vec![0.0, 0.0, 1e-12, 1e-12],
            vec![Point2::new(0.0, 0.0), Point2::new(1.0, 0.0)],
            None,
            false,
        )
        .expect("a tiny spline"),
    };
    let use_ = use_over(None);
    let pcurve = Pcurve {
        id: use_.pcurve.clone(),
        geometry: tiny,
        metadata: PcurveMetadata::general(None, None, None),
    };
    assert_eq!(
        use_range(&use_, &pcurve, Sense::Forward, Some([0.0, 1e-12 + 1e-11])),
        UseRange::OutsideDomain
    );
}

#[test]
fn pcurve_nurbs_rejects_negative_weights() {
    let negative = PcurveGeometry::Nurbs {
        nurbs: PcurveNurbs::from_lanes(
            1,
            vec![0.0, 0.0, 1.0, 1.0],
            vec![Point2::new(0.0, 0.0), Point2::new(1.0, 0.0)],
            Some(vec![1.0, -1.0]),
            false,
        )
        .expect("IR allows negative NonZeroReal weight"),
    };
    assert!(pcurve_nurbs(&negative, Some([0.0, 1.0])).is_none());
}

#[test]
fn offset_pcurve_refuses_edge_range_outside_basis_domain() {
    let offset = PcurveGeometry::Offset(
        cadmpeg_ir::geometry::pcurve::OffsetPcurve::try_new(0.25, Box::new(spline()))
            .expect("offset pcurve"),
    );
    let use_ = use_over(None);
    let pcurve = Pcurve {
        id: use_.pcurve.clone(),
        geometry: offset,
        metadata: PcurveMetadata::general(None, None, None),
    };
    assert_eq!(
        use_range(&use_, &pcurve, Sense::Forward, Some([0.0, 4.0])),
        UseRange::OutsideDomain
    );
}

#[test]
fn unranged_pcurve_whose_ends_miss_edge_vertices_is_rejected() {
    use cadmpeg_ir::topology::EdgeCarrier;

    let mut ir = cadmpeg_ir::examples::unit_cube().expect("unit cube");
    let face = &ir.geometry.faces[0];
    let loop_id = face.loops.stated().next().expect("loop").clone();
    let shifted_pcurve = Pcurve {
        id: PcurveId::mint("test:model:pcurve#shifted").expect("id"),
        geometry: PcurveGeometry::Nurbs {
            nurbs: PcurveNurbs::from_lanes(
                1,
                vec![0.0, 0.0, 100.0, 100.0],
                vec![Point2::new(50.0, 50.0), Point2::new(60.0, 50.0)],
                None,
                false,
            )
            .expect("spline"),
        },
        metadata: PcurveMetadata::general(None, None, None),
    };
    let pcurve_id = shifted_pcurve.id.clone();
    ir.geometry.pcurves.push(shifted_pcurve);
    let coedge = ir
        .geometry
        .coedges
        .iter_mut()
        .find(|c| c.owner_loop == loop_id)
        .expect("coedge");
    let edge_id = coedge.edge.clone();
    coedge.pcurves = vec![PcurveUse::new(pcurve_id)];
    let edge = ir
        .geometry
        .edges
        .iter_mut()
        .find(|e| e.id == edge_id)
        .expect("edge");
    edge.carrier = EdgeCarrier::unbounded(edge.curve().cloned());
    let (_text, report) = crate::test_support::encode(&ir);
    assert!(
        report
            .losses
            .iter()
            .any(|loss| loss.code == crate::loss::UsdLossCode::ExportCurveRangeNotWritten.kind()),
        "expected ExportCurveRangeNotWritten loss, got {:?}",
        report.losses
    );
}

#[test]
fn unranged_pcurve_on_reversed_coedge_is_accepted_in_either_direction() {
    use cadmpeg_ir::topology::EdgeCarrier;

    let mut ir = cadmpeg_ir::examples::unit_cube().expect("unit cube");
    let face = &ir.geometry.faces[0];
    let surface_id = face.surface.clone();
    let loop_id = face.loops.stated().next().expect("loop").clone();
    let solved_surface = ir
        .geometry
        .surfaces
        .iter()
        .find(|s| s.id == surface_id)
        .expect("surface")
        .geometry
        .solved()
        .expect("solved surface")
        .clone();
    let coedge_idx = ir
        .geometry
        .coedges
        .iter()
        .position(|c| c.owner_loop == loop_id)
        .expect("coedge");
    let edge_id = ir.geometry.coedges[coedge_idx].edge.clone();
    let ends = ir
        .geometry
        .edges
        .iter()
        .find(|e| e.id == edge_id)
        .expect("edge")
        .ends
        .clone()
        .expect("ends");
    let point_of = |vid: &cadmpeg_ir::ids::VertexId| {
        let v = ir.geometry.vertices.iter().find(|v| &v.id == vid).unwrap();
        let p = ir.geometry.points.iter().find(|p| p.id == v.point).unwrap();
        let uv = cadmpeg_ir::eval::analytic_surface_parameters_solved(
            &solved_surface,
            p.position().get(),
        )
        .expect("surface uv")
        .get();
        Point2::new(uv.u, uv.v)
    };
    let (uv_start, uv_end) = (point_of(&ends.start), point_of(&ends.end));
    let reversed_pcurve = Pcurve {
        id: PcurveId::mint("test:model:pcurve#reversed").expect("id"),
        geometry: PcurveGeometry::Nurbs {
            nurbs: PcurveNurbs::from_lanes(
                1,
                vec![0.0, 0.0, 1.0, 1.0],
                vec![uv_start, uv_end],
                None,
                false,
            )
            .expect("spline"),
        },
        metadata: PcurveMetadata::general(None, None, None),
    };
    let pcurve_id = reversed_pcurve.id.clone();
    ir.geometry.pcurves.push(reversed_pcurve);
    ir.geometry.coedges[coedge_idx].sense = Sense::Reversed;
    ir.geometry.coedges[coedge_idx].pcurves = vec![PcurveUse::new(pcurve_id)];
    let edge = ir
        .geometry
        .edges
        .iter_mut()
        .find(|e| e.id == edge_id)
        .expect("edge");
    edge.carrier = EdgeCarrier::unbounded(None);

    let (text, report) = crate::test_support::encode(&ir);
    assert!(
        !report
            .losses
            .iter()
            .any(|loss| loss.code == crate::loss::UsdLossCode::ExportCurveRangeNotWritten.kind()),
        "reversed unranged pcurve meeting both vertices must not be rejected: {:?}\n{text}",
        report.losses
    );
}

#[test]
fn a_pcurve_past_the_evaluation_nesting_limit_ends_the_write() {
    use cadmpeg_ir::codec::write::{target::TargetRequest, EncodeError, EncodeInput, Encoder};
    use cadmpeg_ir::geometry::{
        PlacedSurface, SolvedSurfaceGeometry, SurfaceGeometry, MAX_GEOMETRY_NESTING,
    };
    use cadmpeg_ir::topology::EdgeCarrier;

    let mut ir = cadmpeg_ir::examples::unit_cube().expect("unit cube");
    let face = &ir.geometry.faces[0];
    let surface_id = face.surface.clone();
    let loop_id = face.loops.stated().next().expect("loop").clone();
    let pcurve_id = PcurveId::mint("test:model:pcurve#deep").expect("id");
    ir.geometry.pcurves.push(Pcurve {
        id: pcurve_id.clone(),
        geometry: spline(),
        metadata: PcurveMetadata::general(None, None, None),
    });
    let coedge = ir
        .geometry
        .coedges
        .iter_mut()
        .find(|coedge| coedge.owner_loop == loop_id)
        .expect("coedge");
    let edge_id = coedge.edge.clone();
    coedge.pcurves = vec![PcurveUse::new(pcurve_id)];
    let edge = ir
        .geometry
        .edges
        .iter_mut()
        .find(|edge| edge.id == edge_id)
        .expect("edge");
    edge.carrier = EdgeCarrier::unbounded(edge.curve().cloned());
    let surface = ir
        .geometry
        .surfaces
        .iter_mut()
        .find(|surface| surface.id == surface_id)
        .expect("surface");
    let mut placed: SolvedSurfaceGeometry = surface.geometry.solved().expect("solved").clone();
    for _ in 0..MAX_GEOMETRY_NESTING {
        placed = SolvedSurfaceGeometry::Transformed(
            PlacedSurface::try_new(
                Box::new(placed),
                cadmpeg_ir::transform::Transform::identity(),
            )
            .expect("an admitted depth"),
        );
    }
    surface.geometry = SurfaceGeometry::Solved(placed);

    // The writer's own threads have 8 MiB of stack; a test thread has less
    // than a debug build needs for 256 placements.
    let written = std::thread::Builder::new()
        .stack_size(32 << 20)
        .spawn(move || {
            let input = EncodeInput::new(&ir, None);
            crate::UsdCodec
                .plan(input.with_target(TargetRequest::Explicit("usda-1.0")))
                .map(|_| ())
        })
        .expect("a thread")
        .join()
        .expect("the write returns");
    let Err(EncodeError::ResourceLimit(limit)) = written else {
        panic!("the limit ends the write");
    };
    assert_eq!(limit.operation, "independent geometry evaluation nesting");
}
