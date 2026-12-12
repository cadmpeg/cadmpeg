// SPDX-License-Identifier: Apache-2.0
//! A torus face whose two loops are stated rings about the axis is written
//! on the band of the tube that the ring directions and its sense give,
//! whatever whole turns of `v` its ring pcurves state.

use std::f64::consts::{FRAC_PI_2, PI, TAU};

use cadmpeg_ir::geometry::analytic::{CylinderSurface, TorusSurface};
use cadmpeg_ir::geometry::pcurve::{LinePcurve, Pcurve, PcurveGeometry, PcurveMetadata};
use cadmpeg_ir::geometry::procedural_curves::DirectedParameterRange;
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::ids::{LoopId, PcurveId};
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::topology::{FaceLoops, PcurveUse, Sense};
use cadmpeg_ir::CadIr;

use super::analytic_pcurves::{band_between, reversed};
use super::written;

/// The major radius of the test torus.
const MAJOR: f64 = 20.0;
/// The minor radius of the test torus.
const MINOR: f64 = 5.0;

/// The latitude, short of the inner equator, of the rings of the band across
/// the cut of `v`.
const INNER: f64 = PI - 0.3;

/// The torus about the z axis through the origin.
fn torus() -> SolvedSurfaceGeometry {
    SolvedSurfaceGeometry::Torus(
        TorusSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            MAJOR,
            MINOR,
        )
        .expect("a torus"),
    )
}

/// The height, radius and vertex angle of the ring at latitude `v`.
fn ring(v: f64) -> [f64; 3] {
    [MINOR * v.sin(), MAJOR + MINOR * v.cos(), 0.0]
}

/// The torus band whose first ring, at latitude `first`, runs
/// counterclockwise about the axis and whose second, at `second`, runs
/// clockwise, or counterclockwise too where `same_way`. Each ring carries a
/// line pcurve from `u` zero at the latitude `stated` gives it, toward
/// increasing `u`, with no interval on its use.
fn stated_band(first: f64, second: f64, stated: [f64; 2], same_way: bool) -> CadIr {
    let ir = band_between(torus(), ring(first), ring(second), same_way);
    with_ring_lines(ir, stated.map(|v| Point2::new(0.0, v)), [None, None])
}

/// `ir` with a line pcurve on its first and second ring from the origin
/// `origins` gives it, toward increasing `u`, and the use interval `uses`
/// gives it, its face listing its loops in arena order.
fn with_ring_lines(mut ir: CadIr, origins: [Point2; 2], uses: [Option<[f64; 2]>; 2]) -> CadIr {
    for ((key, origin), range) in ["low", "high"].into_iter().zip(origins).zip(uses) {
        let pcurve = Pcurve {
            id: PcurveId::mint(format!("test:band:pcurve#{key}")).expect("identity grammar"),
            geometry: PcurveGeometry::Line(
                LinePcurve::try_new(origin, Point2::new(1.0, 0.0)).expect("a line pcurve"),
            ),
            metadata: PcurveMetadata::general(None, None, None),
        };
        let coedge = ir
            .geometry
            .coedges
            .iter_mut()
            .find(|coedge| coedge.id.as_str() == format!("test:band:coedge#{key}"))
            .expect("the ring coedge");
        coedge.pcurves = vec![PcurveUse {
            pcurve: pcurve.id.clone(),
            isoparametric: None,
            parameter_range: range
                .map(|range| DirectedParameterRange::new(range).expect("a directed range")),
        }];
        ir.geometry.pcurves.push(pcurve);
    }
    listed_in_arena_order(ir)
}

/// `ir` with its face listing its loops in the order of the loop arena, the
/// order in which the writer takes the loops of a one-face sheet.
fn listed_in_arena_order(mut ir: CadIr) -> CadIr {
    ir.finalize();
    let order = ir
        .geometry
        .loops
        .iter()
        .map(|loop_| loop_.id.clone())
        .collect::<Vec<_>>();
    ir.geometry.faces[0].loops = FaceLoops::unspecified(order);
    ir.finalize();
    ir
}

/// `ir` with its first ring's loop renamed to sort before its second's, so
/// that its face lists the first ring first.
fn first_ring_listed_first(mut ir: CadIr) -> CadIr {
    let renamed = |id: &LoopId| match id.as_str() {
        "test:band:loop#low" => LoopId::try_from("test:band:loop#a-low".to_owned()),
        "test:band:loop#high" => LoopId::try_from("test:band:loop#b-high".to_owned()),
        _ => Ok(id.clone()),
    };
    for loop_ in &mut ir.geometry.loops {
        loop_.id = renamed(&loop_.id).expect("identity grammar");
    }
    for coedge in &mut ir.geometry.coedges {
        coedge.owner_loop = renamed(&coedge.owner_loop).expect("identity grammar");
    }
    listed_in_arena_order(ir)
}

/// Writes `ir`, reads it back, and checks that its face is written and reads
/// back with the measured geometry of the source.
fn assert_band_kept(label: &str, ir: &CadIr) {
    let (decoded, losses) = written(ir);
    assert_eq!(
        decoded.geometry.faces.len(),
        ir.geometry.faces.len(),
        "{label}: {losses:#?}"
    );
    cadmpeg_measure::test_support::round_trip::measures_agree(label, ir, &decoded)
        .expect("the round trip keeps its measured geometry");
    assert!(
        cadmpeg_ir::validate_neutral(&decoded)
            .expect("validate the neutral model")
            .is_ok(),
        "{label}"
    );
}

/// The band between the outer equator and the top circle, its rings stated
/// at their latitudes, is written on that band.
#[test]
fn a_band_whose_rings_are_stated_at_its_latitudes_is_written() {
    let ir = stated_band(0.0, FRAC_PI_2, [0.0, FRAC_PI_2], false);
    assert_band_kept("stated latitudes", &ir);
}

/// The same band with its top ring stated a turn of `v` down, so that the
/// stated values bound the other band, is written on its own band.
#[test]
fn a_band_whose_upper_ring_is_stated_a_turn_down_is_written_on_its_band() {
    let ir = stated_band(0.0, FRAC_PI_2, [0.0, FRAC_PI_2 - TAU], false);
    assert_band_kept("upper ring a turn down", &ir);
    assert_band_kept("reversed, upper ring a turn down", &reversed(ir));
}

/// A narrow band about the inner equator, its rings stated on either side of
/// the cut of `v`, is written on that band and not on the rest of the tube.
#[test]
fn a_band_across_the_cut_of_v_is_written_on_its_band() {
    let ir = stated_band(INNER, -INNER, [INNER, -INNER], false);
    assert_band_kept("across the cut", &ir);
    assert_band_kept("reversed, across the cut", &reversed(ir));
}

/// A band from the outer equator over the top to the bottom circle, three
/// quarters of the tube, is written on that band and not on the quarter
/// between its stated latitudes.
#[test]
fn a_band_wider_than_half_the_tube_is_written_on_its_band() {
    let ir = stated_band(0.0, -FRAC_PI_2, [0.0, -FRAC_PI_2], false);
    assert_band_kept("three quarters", &ir);
}

/// The band across the cut with its lower ring listed first is written on
/// the same band.
#[test]
fn a_band_listed_from_its_lower_ring_is_written_on_its_band() {
    let ir = stated_band(INNER, -INNER, [INNER, -INNER], false);
    let ir = first_ring_listed_first(ir);
    assert_eq!(
        ir.geometry.faces[0].loops.stated().next().map(LoopId::as_str),
        Some("test:band:loop#a-low")
    );
    assert_band_kept("lower ring first", &ir);
}

/// Ring uses that state their intervals give the ring directions: the
/// clockwise ring's use runs its line toward decreasing `u`.
#[test]
fn a_band_whose_ring_uses_state_intervals_is_written_on_its_band() {
    let ir = band_between(torus(), ring(INNER), ring(-INNER), false);
    let ir = with_ring_lines(
        ir,
        [Point2::new(0.0, INNER), Point2::new(0.0, -INNER)],
        [Some([0.0, TAU]), Some([TAU, 0.0])],
    );
    assert_band_kept("stated intervals", &ir);
}

/// A ring whose use states an interval runs that interval's way, also where
/// its pcurve starts an eighth of a turn before its vertex, so that the
/// image of its pcurve leaves its direction open.
#[test]
fn a_ring_use_interval_decides_the_ring_direction() {
    let ir = band_between(torus(), ring(0.0), ring(FRAC_PI_2), false);
    let ir = with_ring_lines(
        ir,
        [Point2::new(-PI / 4.0, 0.0), Point2::new(0.0, FRAC_PI_2)],
        [Some([0.0, TAU]), None],
    );
    let (_, losses) = written(&ir);
    assert!(
        !losses.iter().any(|loss| loss.contains("is not decided")),
        "{losses:#?}"
    );
}

/// Asserts that the test band is not written, for a reason that holds
/// `reason`.
fn assert_band_undecided(label: &str, ir: &CadIr, reason: &str) {
    let (decoded, losses) = written(ir);
    assert!(decoded.geometry.faces.is_empty(), "{label}: {losses:#?}");
    assert!(
        losses
            .iter()
            .any(|loss| loss.contains("test:band:face#band is not written") && loss.contains(reason)),
        "{label}: {losses:#?}"
    );
}

/// A band whose two rings run the same way about the axis puts the face on
/// the same side of both and is not written.
#[test]
fn a_band_whose_rings_run_the_same_way_is_not_written() {
    let ir = stated_band(0.0, FRAC_PI_2, [0.0, FRAC_PI_2], true);
    assert_eq!(ir.geometry.faces[0].sense, Sense::Forward);
    assert_band_undecided("same way", &ir, SAME_SIDE);
}

/// A band whose ring pcurve starts an eighth of a turn before its vertex
/// runs no decided way along its coedge and is not written.
#[test]
fn a_band_whose_ring_direction_is_not_decided_is_not_written() {
    let ir = band_between(torus(), ring(0.0), ring(FRAC_PI_2), false);
    let ir = with_ring_lines(
        ir,
        [Point2::new(-PI / 4.0, 0.0), Point2::new(0.0, FRAC_PI_2)],
        [None, None],
    );
    assert_band_undecided(
        "direction not decided",
        &ir,
        "the direction of its ring test:band:coedge#low is not decided",
    );
}

/// A band whose ring pcurves state one latitude for both rings is not
/// written.
#[test]
fn a_band_whose_rings_are_stated_at_one_latitude_is_not_written() {
    let ir = stated_band(0.0, FRAC_PI_2, [0.0, 0.0], false);
    assert_band_undecided("one latitude", &ir, "its two rings lie at one v");
}

/// The refusal of a band whose rings put the face on the same side of them.
const SAME_SIDE: &str = "no band of the torus is the face";

/// A band on a cylinder, whose `v` has no period, is not a torus band: its
/// stated rings that run the same way do not refuse it as one.
#[test]
fn a_cylinder_band_with_stated_rings_is_not_a_torus_band() {
    let cylinder = SolvedSurfaceGeometry::Cylinder(
        CylinderSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            MAJOR,
        )
        .expect("a cylinder"),
    );
    let ir = band_between(cylinder, [0.0, MAJOR, 0.0], [MINOR, MAJOR, 0.0], true);
    let ir = with_ring_lines(
        ir,
        [Point2::new(0.0, 0.0), Point2::new(0.0, MINOR)],
        [None, None],
    );
    let (_, losses) = written(&ir);
    assert!(
        !losses.iter().any(|loss| loss.contains(SAME_SIDE)),
        "{losses:#?}"
    );
}

/// A loop whose one trim climbs in `v` as it runs a turn of `u` is not a
/// ring: a band of two such loops that run the same way is not refused as a
/// torus band.
#[test]
fn a_trim_that_climbs_in_v_is_not_a_ring() {
    let ir = band_between(torus(), ring(0.0), ring(FRAC_PI_2), true);
    let mut ir = with_ring_lines(
        ir,
        [Point2::new(0.0, 0.0), Point2::new(0.0, FRAC_PI_2)],
        [None, None],
    );
    for pcurve in &mut ir.geometry.pcurves {
        let PcurveGeometry::Line(line) = &pcurve.geometry else {
            continue;
        };
        pcurve.geometry = PcurveGeometry::Line(
            LinePcurve::try_new(line.origin().get(), Point2::new(1.0, 0.01)).expect("a line pcurve"),
        );
    }
    let (_, losses) = written(&ir);
    assert!(
        !losses.iter().any(|loss| loss.contains(SAME_SIDE)),
        "{losses:#?}"
    );
}
