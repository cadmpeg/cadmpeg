// SPDX-License-Identifier: Apache-2.0
//! A pcurve whose use states no interval is written from its coedge's start.
//! A loop on a periodic surface whose trims then do not meet in the surface
//! parameters is written with each trim moved by whole periods to start where
//! the trim before it ends.

use std::f64::consts::TAU;

use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::geometry::pcurve::{LinePcurve, Pcurve, PcurveGeometry, PcurveMetadata};
use cadmpeg_ir::geometry::procedural_curves::DirectedParameterRange;
use cadmpeg_ir::ids::PcurveId;
use cadmpeg_ir::math::{Point2, Point3};
use cadmpeg_ir::topology::{EdgeCarrier, PcurveUse};
use cadmpeg_ir::units::FiniteVector;
use cadmpeg_ir::CadIr;
use cadmpeg_test_support::solids::{solid_cylinder, CYLINDER_HEIGHT};

use super::{make_planar_nurbs_trimmed_face, polygon_sheet, written};

/// Distance in the surface parameters within which two written trims meet.
const TRIM_JOIN: f64 = 1e-9;

/// One side coedge's line pcurve: the coedge key, the line's origin and
/// direction, the interval its use states, and the interval its record
/// states.
type SideLine = (
    &'static str,
    Point2,
    Point2,
    Option<[f64; 2]>,
    Option<[f64; 2]>,
);

/// The shared solid cylinder, its circle edges ranged over one turn, whose
/// side coedges carry `lines`.
fn cylinder_with_side_lines(lines: &[SideLine; 4]) -> CadIr {
    let mut ir = solid_cylinder();
    for edge in &mut ir.geometry.edges {
        if edge.param_range().is_none() {
            edge.carrier =
                EdgeCarrier::new(edge.curve().cloned(), Some([0.0, TAU])).expect("a bounded edge");
        }
    }
    for &(key, origin, direction, use_range, record_range) in lines {
        let pcurve = Pcurve {
            id: PcurveId::mint(format!("test:model:pcurve#{key}")).expect("identity grammar"),
            geometry: PcurveGeometry::Line(
                LinePcurve::try_new(origin, direction).expect("a line pcurve"),
            ),
            metadata: PcurveMetadata::general(
                None,
                record_range.map(|range| FiniteVector::new(range).expect("a finite range")),
                None,
            ),
        };
        let coedge = ir
            .geometry
            .coedges
            .iter_mut()
            .find(|coedge| coedge.id.as_str() == format!("test:model:coedge#{key}"))
            .expect("the side coedge");
        coedge.pcurves = vec![PcurveUse {
            pcurve: pcurve.id.clone(),
            isoparametric: None,
            parameter_range: use_range
                .map(|range| DirectedParameterRange::new(range).expect("a directed range")),
        }];
        ir.geometry.pcurves.push(pcurve);
    }
    ir.finalize();
    ir
}

/// The side lines of the cylinder from the pcurve origins of the bottom, the
/// upward seam, the top and the downward seam. The two circle pcurves state
/// the `circle` interval and the two seam pcurves the `seam` interval.
fn cylinder_with_four_sides(
    [bottom, up, top, down]: [Point2; 4],
    [circle, seam]: [Option<[f64; 2]>; 2],
) -> CadIr {
    let around = Point2::new(1.0, 0.0);
    let along = Point2::new(0.0, 1.0);
    cylinder_with_side_lines(&[
        ("side-bottom", bottom, around, None, circle),
        ("side-seam-up", up, along, None, seam),
        ("side-top", top, around, None, circle),
        ("side-seam-down", down, along, None, seam),
    ])
}

/// The side line pcurves that run their edges' way, the two seam pcurves at
/// `seam_u`, with `record_ranges` stated on their records in the edges' way
/// where it is true, and no interval on their uses.
fn cylinder_with_edge_pcurves_ranged(seam_u: f64, record_ranges: bool) -> CadIr {
    let circle = record_ranges.then_some([0.0, TAU]);
    let seam = record_ranges.then_some([0.0, CYLINDER_HEIGHT]);
    cylinder_with_four_sides(
        [
            Point2::new(0.0, 0.0),
            Point2::new(seam_u, 0.0),
            Point2::new(0.0, CYLINDER_HEIGHT),
            Point2::new(seam_u, 0.0),
        ],
        [circle, seam],
    )
}

/// The side line pcurves that run their edges' way and state no interval:
/// the two seam pcurves lie at `seam_u`.
fn cylinder_with_edge_pcurves(seam_u: f64) -> CadIr {
    cylinder_with_edge_pcurves_ranged(seam_u, false)
}

/// The surface parameters at the start and end of `coedge`'s first pcurve
/// use, in the coedge's direction.
fn trim_ends(ir: &CadIr, coedge: &cadmpeg_ir::topology::Coedge) -> [Point2; 2] {
    let use_ = coedge.pcurves.first().expect("a written trim");
    let pcurve = ir
        .geometry
        .pcurves
        .iter()
        .find(|pcurve| pcurve.id == use_.pcurve)
        .expect("the trim's pcurve");
    let [start, end] = use_
        .parameter_range
        .map(DirectedParameterRange::endpoints)
        .or_else(|| {
            pcurve
                .parameter_range()
                .map(cadmpeg_ir::units::FiniteVector::get)
        })
        .expect("a written trim interval");
    [start, end].map(|parameter| {
        cadmpeg_ir::eval::decode::pcurve_uv(
            EvaluationAdmission::Standard,
            &pcurve.geometry,
            parameter,
        )
        .expect("a trim point")
        .get()
    })
}

/// Each trim of each written loop ends where the next one starts.
fn assert_loops_meet(label: &str, ir: &CadIr) {
    for loop_ in &ir.geometry.loops {
        let ends = loop_
            .coedges()
            .iter()
            .map(|id| {
                let coedge = ir
                    .geometry
                    .coedges
                    .iter()
                    .find(|coedge| &coedge.id == id)
                    .expect("the loop's coedge");
                trim_ends(ir, coedge)
            })
            .collect::<Vec<_>>();
        for (index, [_, end]) in ends.iter().enumerate() {
            let [start, _] = ends[(index + 1) % ends.len()];
            assert!(
                (end.u - start.u).abs() <= TRIM_JOIN && (end.v - start.v).abs() <= TRIM_JOIN,
                "{label}: loop {} trim {index} ends at {end:?}, the next starts at {start:?}",
                loop_.id
            );
        }
    }
}

/// A pcurve that runs against its coedge, with no interval on its use, is
/// written the coedge's way on a plane and on a spline patch.
#[test]
fn a_pcurve_against_its_coedge_is_written_the_way_of_the_coedge() {
    let sheet = polygon_sheet(&[
        Point3::new(0.0, 0.0, 0.0),
        Point3::new(3.0, 0.0, 0.0),
        Point3::new(3.0, 2.0, 0.0),
        Point3::new(0.0, 2.0, 0.0),
    ]);
    let plane = sheet.geometry.surfaces[0].geometry.clone();
    let mut patch = sheet;
    make_planar_nurbs_trimmed_face(&mut patch);
    let pcurve = &mut patch.geometry.pcurves[1];
    let [low, high] = pcurve.parameter_range().expect("a stated range").get();
    let PcurveGeometry::Line(line) = &pcurve.geometry else {
        panic!("the fixture states lines");
    };
    let (origin, direction) = (line.origin().as_raw(), line.direction().as_raw());
    let turned = LinePcurve::try_new(
        Point2::new(
            origin.u + (low + high) * direction.u,
            origin.v + (low + high) * direction.v,
        ),
        Point2::new(-direction.u, -direction.v),
    );
    pcurve.geometry = PcurveGeometry::Line(turned.expect("the turned line"));
    let mut planar = patch.clone();
    planar.geometry.surfaces[0].geometry = plane;
    for (label, ir) in [("plane", planar), ("patch", patch)] {
        let (decoded, losses) = written(&ir);
        assert!(
            !losses.iter().any(|loss| loss.contains("misses")),
            "{label}: {losses:#?}"
        );
        assert_eq!(decoded.geometry.coedges.len(), 4, "{label}: {losses:#?}");
        assert_loops_meet(label, &decoded);
    }
}

/// Both seam pcurves at u = 0, each running up the seam, and the top
/// circle's pcurve running the edge's way on a reversed coedge: the written
/// side loop runs the top circle and the downward seam against their edges,
/// with the upward seam one period over.
#[test]
fn seam_pcurves_at_one_u_are_written_a_period_apart() {
    let ir = cylinder_with_edge_pcurves(0.0);
    let (decoded, losses) = written(&ir);
    assert!(
        !losses.iter().any(|loss| loss.contains("misses")),
        "{losses:#?}"
    );
    assert_eq!(decoded.geometry.faces.len(), 3, "{losses:#?}");
    assert_loops_meet("seam at u = 0", &decoded);
    cadmpeg_measure::test_support::round_trip::measures_agree("seam at u = 0", &ir, &decoded)
        .expect("the round trip keeps its measured geometry");
}

/// Seam pcurves off the seam leave the loop open after any whole-period
/// shift, so the pcurves are written as stated, and the writer reports the
/// trims that miss their edge.
#[test]
fn seam_pcurves_off_the_seam_are_written_as_stated() {
    let ir = cylinder_with_edge_pcurves(1.0);
    let (_, losses) = written(&ir);
    assert!(
        losses
            .iter()
            .any(|loss| loss.contains("test:model:pcurve#side-seam-up") && loss.contains("misses")),
        "{losses:#?}"
    );
}

/// Record intervals in the edges' way leave the direction of a use that
/// states no interval to the vertices, as with no record interval.
#[test]
fn record_ranges_do_not_direct_a_use_without_an_interval() {
    let ir = cylinder_with_edge_pcurves_ranged(0.0, true);
    let (decoded, losses) = written(&ir);
    assert!(
        !losses.iter().any(|loss| loss.contains("misses")),
        "{losses:#?}"
    );
    assert_eq!(decoded.geometry.faces.len(), 3, "{losses:#?}");
    assert_loops_meet("record ranges", &decoded);
}

/// A side loop whose uses state intervals that meet is written with the
/// trims at the parameters stated.
#[test]
fn a_loop_that_meets_as_stated_is_written_as_stated() {
    let h = CYLINDER_HEIGHT;
    let ir = cylinder_with_side_lines(&[
        (
            "side-bottom",
            Point2::new(0.0, 0.0),
            Point2::new(1.0, 0.0),
            Some([0.0, TAU]),
            None,
        ),
        (
            "side-seam-up",
            Point2::new(TAU, 0.0),
            Point2::new(0.0, 1.0),
            Some([0.0, h]),
            None,
        ),
        (
            "side-top",
            Point2::new(0.0, h),
            Point2::new(1.0, 0.0),
            Some([TAU, 0.0]),
            None,
        ),
        (
            "side-seam-down",
            Point2::new(0.0, 0.0),
            Point2::new(0.0, 1.0),
            Some([h, 0.0]),
            None,
        ),
    ]);
    let (decoded, losses) = written(&ir);
    assert!(
        !losses.iter().any(|loss| loss.contains("misses")),
        "{losses:#?}"
    );
    assert_loops_meet("stated loop", &decoded);
    let side = decoded
        .geometry
        .loops
        .iter()
        .find(|loop_| loop_.coedges().len() == 4)
        .expect("the side loop");
    let mut starts = side
        .coedges()
        .iter()
        .map(|id| {
            let coedge = decoded
                .geometry
                .coedges
                .iter()
                .find(|coedge| &coedge.id == id)
                .expect("the loop's coedge");
            let [start, _] = trim_ends(&decoded, coedge);
            [start.u, start.v]
        })
        .collect::<Vec<_>>();
    starts.sort_by(|a, b| a.partial_cmp(b).expect("finite parameters"));
    let stated = [[0.0, 0.0], [0.0, h], [TAU, 0.0], [TAU, h]];
    for (start, stated) in starts.iter().zip(stated) {
        assert!(
            (start[0] - stated[0]).abs() <= TRIM_JOIN && (start[1] - stated[1]).abs() <= TRIM_JOIN,
            "{starts:?}"
        );
    }
}

/// The side line pcurves that run their edges' way and state no interval,
/// moved by `offset` in u, with the downward seam pcurve one period below the
/// upward one: the stated trims span two periods, beyond a written patch.
fn cylinder_spanning_two_periods(offset: f64) -> CadIr {
    let h = CYLINDER_HEIGHT;
    cylinder_with_four_sides(
        [
            Point2::new(offset, 0.0),
            Point2::new(offset, 0.0),
            Point2::new(offset, h),
            Point2::new(offset - TAU, 0.0),
        ],
        [None, None],
    )
}

/// A face whose stated trims span more than a written patch is written once
/// its moved trims close in one period.
#[test]
fn a_face_written_after_the_moves_has_its_trims_on_its_edges() {
    let ir = cylinder_spanning_two_periods(0.0);
    let (decoded, losses) = written(&ir);
    assert!(
        !losses.iter().any(|loss| loss.contains("misses")),
        "{losses:#?}"
    );
    assert_eq!(decoded.geometry.faces.len(), 3, "{losses:#?}");
    assert_loops_meet("two periods", &decoded);
}

/// A move by whole periods keeps the image of a trim. A face whose trims run off
/// their edges is written with its moved trims, and the writer reports each
/// trim that misses its edge.
#[test]
fn a_face_whose_moved_trims_miss_their_edges_is_written() {
    let ir = cylinder_spanning_two_periods(0.01);
    let (decoded, losses) = written(&ir);
    assert_eq!(decoded.geometry.faces.len(), 3, "{losses:#?}");
    assert_loops_meet("off the edges", &decoded);
    assert!(
        losses
            .iter()
            .any(|loss| loss.contains("test:model:pcurve#side-seam-up") && loss.contains("misses")),
        "{losses:#?}"
    );
}
