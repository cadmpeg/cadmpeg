// SPDX-License-Identifier: Apache-2.0
//! A torus face whose two loops are stated rings about the axis is written
//! on the band of the tube that the ring directions and its sense give,
//! whatever whole turns of `v` its ring pcurves state.

use std::collections::BTreeSet;
use std::f64::consts::{FRAC_PI_2, PI, TAU};

use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::geometry::analytic::{CylinderSurface, TorusSurface};
use cadmpeg_ir::geometry::pcurve::{
    LinePcurve, Pcurve, PcurveGeometry, PcurveMetadata, PcurveNurbs,
};
use cadmpeg_ir::geometry::procedural_curves::DirectedParameterRange;
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::ids::{LoopId, PcurveId};
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::topology::{FaceLoops, PcurveUse, Sense};
use cadmpeg_ir::CadIr;

use super::analytic_pcurves::{band_between, reversed};
use super::written;
use crate::loss::RhinoLossCode;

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

/// `ir` with the line pcurve of its ring `key`, over a turn from its origin,
/// stated as two splines of half a turn each. Their uses state no interval, and
/// neither reaches the whole edge, so the direction of the ring is not decided.
fn with_ring_halves(mut ir: CadIr, key: &str) -> CadIr {
    let line = PcurveId::mint(format!("test:band:pcurve#{key}")).expect("identity grammar");
    let position = ir
        .geometry
        .pcurves
        .iter()
        .position(|pcurve| pcurve.id == line)
        .expect("the ring pcurve");
    let record = ir.geometry.pcurves.remove(position);
    let PcurveGeometry::Line(line) = &record.geometry else {
        panic!("a line pcurve");
    };
    let origin = line.origin().as_raw();
    let mut uses = Vec::new();
    for (half, [from, to]) in [("first", [0.0, PI]), ("second", [PI, TAU])] {
        let id =
            PcurveId::mint(format!("test:band:pcurve#{key}-{half}")).expect("identity grammar");
        let at = |turned: f64| Point2::new(origin.u + turned, origin.v);
        let nurbs = PcurveNurbs::from_lanes(
            1,
            vec![from, from, to, to],
            vec![at(from), at(to)],
            None,
            false,
        )
        .expect("half a ring");
        uses.push(PcurveUse {
            pcurve: id.clone(),
            isoparametric: None,
            parameter_range: None,
        });
        ir.geometry.pcurves.push(Pcurve {
            id,
            geometry: PcurveGeometry::Nurbs { nurbs },
            metadata: record.metadata.clone(),
        });
    }
    let coedge = ir
        .geometry
        .coedges
        .iter_mut()
        .find(|coedge| coedge.id.as_str() == format!("test:band:coedge#{key}"))
        .expect("the ring coedge");
    coedge.pcurves = uses;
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
        ir.geometry.faces[0]
            .loops
            .stated()
            .next()
            .map(LoopId::as_str),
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

/// Rings whose uses state intervals run those intervals' way, also where
/// their pcurves start an eighth of a turn before their vertices: no band is
/// assumed.
#[test]
fn a_ring_use_interval_decides_the_ring_direction() {
    let ir = band_between(torus(), ring(0.0), ring(FRAC_PI_2), false);
    let ir = with_ring_lines(
        ir,
        [
            Point2::new(-PI / 4.0, 0.0),
            Point2::new(-PI / 4.0, FRAC_PI_2),
        ],
        [Some([0.0, TAU]), Some([TAU, 0.0])],
    );
    let (decoded, losses) = written(&ir);
    assert_eq!(decoded.geometry.faces.len(), 1, "{losses:#?}");
    let code = RhinoLossCode::WriterTorusBandAssumed.kind().to_string();
    assert!(
        !losses.iter().any(|loss| loss.starts_with(&code)),
        "{losses:#?}"
    );
}

/// Asserts that the test band is not written, for a reason that holds
/// `reason`.
fn assert_band_undecided(label: &str, ir: &CadIr, reason: &str) {
    let (decoded, losses) = written(ir);
    assert!(decoded.geometry.faces.is_empty(), "{label}: {losses:#?}");
    assert!(
        losses.iter().any(
            |loss| loss.contains("test:band:face#band is not written") && loss.contains(reason)
        ),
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

/// A band whose rings are each two pcurves without an interval run no
/// decided way along their coedges: it is written on the
/// band between the stated latitudes of its rings, with a warning that
/// names the face and both rings.
#[test]
fn a_band_whose_ring_direction_is_not_decided_is_written_on_its_stated_band() {
    let ir = undecided_band();
    let (decoded, losses) = written(&ir);
    assert_eq!(decoded.geometry.faces.len(), 1, "{losses:#?}");
    let code = RhinoLossCode::WriterTorusBandAssumed.kind().to_string();
    assert!(
        losses.iter().any(|loss| loss.starts_with(&code)
            && loss.contains("face test:band:face#band of ")
            && loss.contains(
                "as the directions of its rings test:band:coedge#high and \
                     test:band:coedge#low along their coedges are not decided",
            )),
        "{losses:#?}"
    );
}

/// The test band whose ring directions are not decided.
fn undecided_band() -> CadIr {
    let ir = stated_band(0.0, FRAC_PI_2, [0.0, FRAC_PI_2], false);
    with_ring_halves(with_ring_halves(ir, "low"), "high")
}

/// `ir` with a copy of each face, loop, coedge, edge, vertex, point, curve,
/// surface and pcurve record of `twin`, each identity in the copies that
/// names one of those records suffixed with `-twin`, in the body and shell
/// of `ir`.
fn with_twin(ir: &CadIr, twin: &CadIr) -> CadIr {
    const ARENAS: [&str; 9] = [
        "faces", "loops", "coedges", "edges", "vertices", "points", "curves", "surfaces", "pcurves",
    ];
    fn renamed(value: &mut serde_json::Value, ids: &BTreeSet<String>) {
        match value {
            serde_json::Value::String(text) if ids.contains(text.as_str()) => {
                text.push_str("-twin");
            }
            serde_json::Value::Array(items) => {
                for item in items {
                    renamed(item, ids);
                }
            }
            serde_json::Value::Object(fields) => {
                for field in fields.values_mut() {
                    renamed(field, ids);
                }
            }
            _ => {}
        }
    }
    let mut target = cadmpeg_core::serde_erase::json::to_value(ir).expect("serialize the document");
    let source = cadmpeg_core::serde_erase::json::to_value(twin).expect("serialize the twin");
    let records = |arena: &str| {
        source["geometry"][arena]
            .as_array()
            .cloned()
            .unwrap_or_default()
    };
    let ids = ARENAS
        .iter()
        .flat_map(|arena| records(arena))
        .filter_map(|record| record["id"].as_str().map(str::to_owned))
        .collect::<BTreeSet<_>>();
    for arena in ARENAS {
        let merged = target["geometry"][arena].as_array_mut().expect("an arena");
        for mut record in records(arena) {
            renamed(&mut record, &ids);
            merged.push(record);
        }
        merged.sort_by(|left, right| left["id"].as_str().cmp(&right["id"].as_str()));
    }
    let mut merged: CadIr =
        cadmpeg_core::serde_erase::json::from_value(target).expect("deserialize the document");
    merged.finalize();
    merged
}

/// A body of two torus faces whose bands are assumed, one of which the
/// writer leaves out as its ring pcurves start at two values of `u` and span
/// more than a turn, charges the assumed band of the written face alone.
#[test]
fn a_face_left_out_charges_no_assumed_band() {
    let left_out = band_between(torus(), ring(0.0), ring(FRAC_PI_2), false);
    let left_out = with_ring_lines(
        left_out,
        [Point2::new(-PI / 4.0, 0.0), Point2::new(-0.6, FRAC_PI_2)],
        [None, None],
    );
    let ir = with_twin(&left_out, &undecided_band());
    let (decoded, losses) = written(&ir);
    assert_eq!(decoded.geometry.faces.len(), 1, "{losses:#?}");
    assert!(
        losses
            .iter()
            .any(|loss| loss.contains("test:band:face#band is not written")
                && loss.contains("exceeds one revolution")),
        "{losses:#?}"
    );
    let code = RhinoLossCode::WriterTorusBandAssumed.kind().to_string();
    let assumed = losses
        .iter()
        .filter(|loss| loss.starts_with(&code))
        .collect::<Vec<_>>();
    assert_eq!(assumed.len(), 1, "{losses:#?}");
    assert!(
        assumed[0].contains("face test:band:face#band-twin of "),
        "{losses:#?}"
    );
}

/// The area of the band of the test torus from latitude `lo` to `hi`,
/// `2πr (R (hi − lo) + r (sin hi − sin lo))`.
fn band_area(lo: f64, hi: f64) -> f64 {
    TAU * MINOR * (MAJOR * (hi - lo) + MINOR * (hi.sin() - lo.sin()))
}

/// The area of the patch that `ir`'s one face is written on.
fn written_patch_area(label: &str, ir: &CadIr) -> f64 {
    let (decoded, losses) = written(ir);
    decoded_patch_area(label, &decoded, &losses)
}

/// The area of the patch of the one face of `decoded`, a written file read
/// back, whose writer states `losses`.
fn decoded_patch_area(label: &str, decoded: &CadIr, losses: &[String]) -> f64 {
    assert_eq!(decoded.geometry.faces.len(), 1, "{label}: {losses:#?}");
    let face = &decoded.geometry.faces[0];
    let surface = decoded
        .geometry
        .surfaces
        .iter()
        .find(|surface| surface.id == face.surface)
        .expect("the written face's surface");
    patch_area(&surface.geometry)
}

/// Asserts that `area` is `expected` within `1e-4` of it.
fn assert_area(label: &str, area: f64, expected: f64) {
    assert!(
        (area - expected).abs() <= 1e-4 * expected,
        "{label}: area {area}, expected {expected}"
    );
}

/// One ring whose use states an interval decides the band where the other
/// ring's direction is not decided: the undecided upper ring, stated a turn
/// down, moves to its band, and no band is assumed.
#[test]
fn one_decided_ring_decides_the_band() {
    let ir = band_between(torus(), ring(0.0), ring(FRAC_PI_2), false);
    let ir = with_ring_lines(
        ir,
        [
            Point2::new(-PI / 4.0, 0.0),
            Point2::new(0.0, FRAC_PI_2 - TAU),
        ],
        [Some([0.0, TAU]), None],
    );
    let ir = with_ring_halves(ir, "high");
    let (decoded, losses) = written(&ir);
    let code = RhinoLossCode::WriterTorusBandAssumed.kind().to_string();
    assert!(
        !losses.iter().any(|loss| loss.starts_with(&code)),
        "{losses:#?}"
    );
    assert_area(
        "one decided ring",
        decoded_patch_area("one decided ring", &decoded, &losses),
        band_area(0.0, FRAC_PI_2),
    );
}

/// A reversed face whose rings run as on the forward face lies on the other
/// side of each ring: it is written on the three quarters of the tube from
/// the top circle over the inner equator to the outer equator.
#[test]
fn a_reversed_face_on_the_same_rings_is_written_on_the_other_band() {
    let mut ir = stated_band(0.0, FRAC_PI_2, [0.0, FRAC_PI_2], false);
    ir.geometry.faces[0].sense = Sense::Reversed;
    ir.finalize();
    assert_band_kept("reversed face, same rings", &ir);
    assert_area(
        "reversed face, same rings",
        written_patch_area("reversed face, same rings", &ir),
        band_area(FRAC_PI_2, TAU),
    );
}

/// Two rings on the outer equator whose directions are not decided bound
/// the whole tube, and no band is assumed.
#[test]
fn two_undecided_rings_at_one_latitude_bound_the_whole_tube() {
    let ir = stated_band(0.0, 0.0, [0.0, 0.0], false);
    let ir = with_ring_halves(with_ring_halves(ir, "low"), "high");
    let (decoded, losses) = written(&ir);
    let code = RhinoLossCode::WriterTorusBandAssumed.kind().to_string();
    assert!(
        !losses.iter().any(|loss| loss.starts_with(&code)),
        "{losses:#?}"
    );
    let label = "undecided rings at one latitude";
    assert_area(
        label,
        decoded_patch_area(label, &decoded, &losses),
        whole_tube_area(),
    );
}

/// The area of the whole test torus, `4π²Rr`.
fn whole_tube_area() -> f64 {
    4.0 * PI * PI * MAJOR * MINOR
}

/// The area of the read-back NURBS patch `surface` over its knot domain, by
/// the midpoint rule on a grid of [`AREA_CELLS`] cells a side with central
/// differences for the partials.
fn patch_area(surface: &SurfaceGeometry) -> f64 {
    let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(nurbs)) = surface else {
        panic!("the written torus face lies on a NURBS patch");
    };
    let domain = |knots: &[f64], degree: u32| {
        let degree = usize::try_from(degree).expect("a degree");
        [knots[degree], knots[knots.len() - degree - 1]]
    };
    let [u0, u1] = domain(nurbs.u_knots().as_slice(), nurbs.u_degree());
    let [v0, v1] = domain(nurbs.v_knots().as_slice(), nurbs.v_degree());
    let point = |u: f64, v: f64| {
        cadmpeg_ir::eval::decode::surface_point(EvaluationAdmission::Standard, surface, u, v)
            .expect("a patch point")
            .get()
    };
    let cells = f64::from(AREA_CELLS);
    let (du, dv) = ((u1 - u0) / cells, (v1 - v0) / cells);
    let (hu, hv) = (du * 1e-3, dv * 1e-3);
    let mut area = 0.0;
    for i in 0..AREA_CELLS {
        for j in 0..AREA_CELLS {
            let (u, v) = (
                u0 + (f64::from(i) + 0.5) * du,
                v0 + (f64::from(j) + 0.5) * dv,
            );
            let along_u = point(u + hu, v).vector_from(point(u - hu, v));
            let along_v = point(u, v + hv).vector_from(point(u, v - hv));
            area += along_u.cross(along_v).norm() / (4.0 * hu * hv) * du * dv;
        }
    }
    area
}

/// The cells a side of the grid of [`patch_area`].
const AREA_CELLS: u32 = 200;

/// Asserts that `ir` is written on a patch whose area is that of the whole
/// tube.
fn assert_whole_tube(label: &str, ir: &CadIr) {
    assert_area(label, written_patch_area(label, ir), whole_tube_area());
}

/// Two rings on the outer equator, stated at one latitude, bound the whole
/// tube.
#[test]
fn two_rings_stated_at_one_latitude_bound_the_whole_tube() {
    let ir = stated_band(0.0, 0.0, [0.0, 0.0], false);
    assert_whole_tube("one latitude", &ir);
}

/// Two rings on the outer equator, stated a rounding error apart, bound the
/// whole tube.
#[test]
fn two_rings_stated_a_rounding_error_apart_bound_the_whole_tube() {
    let ir = stated_band(0.0, 0.0, [0.0, 1e-13], false);
    assert_whole_tube("a rounding error apart", &ir);
}

/// Two rings on the outer equator, stated a period apart, bound the whole
/// tube.
#[test]
fn two_rings_stated_a_period_apart_bound_the_whole_tube() {
    let ir = stated_band(0.0, 0.0, [0.0, TAU], false);
    assert_whole_tube("a period apart", &ir);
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

/// Runs each trim of a torus band along `direction` and writes the band. No
/// loss refuses it as a torus band.
#[track_caller]
fn assert_band_along_is_not_a_ring(direction: Point2) {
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
            LinePcurve::try_new(line.origin().get(), direction).expect("a line pcurve"),
        );
    }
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
    assert_band_along_is_not_a_ring(Point2::new(1.0, 0.01));
}

/// A loop whose one trim runs half a turn of `u` is not a ring: a band of
/// two such loops that run the same way is not refused as a torus band.
#[test]
fn a_trim_that_runs_half_a_turn_is_not_a_ring() {
    assert_band_along_is_not_a_ring(Point2::new(0.5, 0.0));
}
