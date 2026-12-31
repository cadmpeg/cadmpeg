// SPDX-License-Identifier: Apache-2.0
//! A torus face whose two loops are stated rings about the axis is written
//! on the band of the tube that the ring directions and its sense give,
//! whatever whole turns of `v` its ring pcurves state.

use std::collections::BTreeSet;
use std::f64::consts::{FRAC_PI_2, PI, TAU};

use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::geometry::analytic::CylinderSurface;
use cadmpeg_ir::geometry::pcurve::{LinePcurve, Pcurve, PcurveGeometry, PcurveMetadata};
use cadmpeg_ir::geometry::procedural_curves::{
    CompoundComponent, CompoundCurveConstruction, ProceduralCurveDefinition,
};
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, ProceduralCurve, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::ids::{CurveId, LoopId, PcurveId, ProceduralCurveId};
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::scalar::DirectedParameterRange;
use cadmpeg_ir::topology::{Edge, FaceLoops, PcurveUse, Sense};
use cadmpeg_ir::CadIr;

use super::analytic_pcurves::{band_between, reversed};
use super::written;
use crate::loss::RhinoLossCode;

const MAJOR: f64 = 20.0;
const MINOR: f64 = 5.0;

const INNER: f64 = PI - 0.3;

fn torus() -> SolvedSurfaceGeometry {
    cadmpeg_test_support::model::z_torus(MAJOR, MINOR)
}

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

fn with_ring_lines(mut ir: CadIr, origins: [Point2; 2], uses: [Option<[f64; 2]>; 2]) -> CadIr {
    for ((key, origin), range) in ["low", "high"].into_iter().zip(origins).zip(uses) {
        let pcurve = Pcurve {
            id: PcurveId::mint(format!("test:model:pcurve#{key}")).expect("identity grammar"),
            geometry: PcurveGeometry::Line(
                LinePcurve::try_new(origin, Point2::new(1.0, 0.0)).expect("a line pcurve"),
            ),
            metadata: PcurveMetadata::general(None, None, None),
        };
        let coedge = ir
            .geometry
            .coedges
            .iter_mut()
            .find(|coedge| coedge.id.as_str() == format!("test:model:coedge#{key}"))
            .expect("the ring coedge");
        coedge.pcurves = vec![PcurveUse {
            parameter_range: range
                .map(|range| DirectedParameterRange::new(range).expect("a directed range")),
            ..PcurveUse::new(pcurve.id.clone())
        }];
        ir.geometry.pcurves.push(pcurve);
    }
    listed_in_arena_order(ir)
}

fn with_compound_ring(mut ir: CadIr, key: &str) -> CadIr {
    let name = |kind: &str| format!("test:model:{kind}#{key}-compound");
    let ring = format!("test:model:edge#{key}");
    let edges = &ir.geometry.edges;
    let edge = edges.iter().find(|edge| edge.id.as_str() == ring);
    let circle = edge.and_then(Edge::curve).cloned().expect("the ring curve");
    let component = CurveId::mint(name("curve")).expect("identity grammar");
    let construction = ProceduralCurveId::mint(name("procedural-curve")).expect("identity grammar");
    let compound = CompoundCurveConstruction::try_new(
        vec![0.0, TAU],
        vec![CompoundComponent {
            parameter: 0.0,
            component: component.clone(),
        }],
        None,
    );
    ir.geometry.procedural_curves.push(ProceduralCurve::new(
        construction.clone(),
        ProceduralCurveDefinition::Compound(compound.expect("a compound")),
    ));
    let curves = &mut ir.geometry.curves;
    let record = curves.iter_mut().find(|curve| curve.id == circle);
    let record = record.expect("the ring curve record");
    let compound = CurveGeometry::Procedural {
        construction,
        cache: None,
    };
    let part = Curve {
        geometry: std::mem::replace(&mut record.geometry, compound),
        id: component,
        ..record.clone()
    };
    curves.push(part);
    listed_in_arena_order(ir)
}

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

fn first_ring_listed_first(mut ir: CadIr) -> CadIr {
    let renamed = |id: &LoopId| match id.as_str() {
        "test:model:loop#low" => LoopId::try_from("test:model:loop#a-low".to_owned()),
        "test:model:loop#high" => LoopId::try_from("test:model:loop#b-high".to_owned()),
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
        cadmpeg_check::validate::validate_neutral(&decoded)
            .expect("validate the neutral model")
            .is_ok(),
        "{label}"
    );
}

#[test]
fn a_band_whose_upper_ring_is_stated_a_turn_down_is_written_on_its_band() {
    let ir = stated_band(0.0, FRAC_PI_2, [0.0, FRAC_PI_2 - TAU], false);
    assert_band_kept("upper ring a turn down", &ir);
    assert_band_kept("reversed, upper ring a turn down", &reversed(ir));
}

#[test]
fn a_band_across_the_cut_of_v_is_written_on_its_band() {
    let ir = stated_band(INNER, -INNER, [INNER, -INNER], false);
    assert_band_kept("across the cut", &ir);
    assert_band_kept("reversed, across the cut", &reversed(ir));
}

#[test]
fn a_band_wider_than_half_the_tube_is_written_on_its_band() {
    let ir = stated_band(0.0, -FRAC_PI_2, [0.0, -FRAC_PI_2], false);
    assert_band_kept("three quarters", &ir);
}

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
        Some("test:model:loop#a-low")
    );
    assert_band_kept("lower ring first", &ir);
}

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

fn assert_band_undecided(label: &str, ir: &CadIr, reason: &str) {
    let (decoded, losses) = written(ir);
    assert!(decoded.geometry.faces.is_empty(), "{label}: {losses:#?}");
    let omitted = RhinoLossCode::WriterRecordOmitted.kind().to_string();
    assert!(
        losses.iter().any(|loss| loss.starts_with(&omitted)
            && loss.contains("test:model:face#band")
            && loss.contains(reason)),
        "{label}: {losses:#?}"
    );
}

#[test]
fn a_band_whose_rings_run_the_same_way_is_not_written() {
    let ir = stated_band(0.0, FRAC_PI_2, [0.0, FRAC_PI_2], true);
    assert_eq!(ir.geometry.faces[0].sense, Sense::Forward);
    assert_band_undecided("same way", &ir, SAME_SIDE);
}

#[test]
fn a_band_whose_ring_direction_is_not_decided_is_written_on_its_stated_band() {
    let ir = undecided_band();
    let (decoded, losses) = written(&ir);
    assert_eq!(decoded.geometry.faces.len(), 1, "{losses:#?}");
    let code = RhinoLossCode::WriterTorusBandAssumed.kind().to_string();
    assert!(
        losses.iter().any(|loss| loss.starts_with(&code)
            && loss.contains("test:model:face#band")
            && loss.contains("test:model:coedge#high")
            && loss.contains("test:model:coedge#low")),
        "{losses:#?}"
    );
}

fn undecided_band() -> CadIr {
    let ir = stated_band(0.0, FRAC_PI_2, [0.0, FRAC_PI_2], false);
    with_compound_ring(with_compound_ring(ir, "low"), "high")
}

fn with_twin(ir: &CadIr, twin: &CadIr) -> CadIr {
    const ARENAS: [&str; 10] = [
        "faces",
        "loops",
        "coedges",
        "edges",
        "vertices",
        "points",
        "curves",
        "surfaces",
        "pcurves",
        "procedural_curves",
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
    let omitted = RhinoLossCode::WriterRecordOmitted.kind().to_string();
    assert!(
        losses.iter().any(|loss| loss.starts_with(&omitted)
            && loss.contains("test:model:face#band")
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
        assumed[0].contains("test:model:face#band-twin"),
        "{losses:#?}"
    );
}

fn band_area(lo: f64, hi: f64) -> f64 {
    TAU * MINOR * (MAJOR * (hi - lo) + MINOR * (hi.sin() - lo.sin()))
}

fn written_patch_area(label: &str, ir: &CadIr) -> f64 {
    let (decoded, losses) = written(ir);
    decoded_patch_area(label, &decoded, &losses)
}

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

fn assert_area(label: &str, area: f64, expected: f64) {
    assert!(
        (area - expected).abs() <= 1e-4 * expected,
        "{label}: area {area}, expected {expected}"
    );
}

#[test]
fn one_decided_ring_decides_the_band() {
    let ir = band_between(torus(), ring(0.0), ring(FRAC_PI_2), false);
    let ir = with_ring_lines(
        ir,
        [Point2::new(0.0, 0.0), Point2::new(0.0, FRAC_PI_2 - TAU)],
        [Some([0.0, TAU]), None],
    );
    let ir = with_compound_ring(ir, "high");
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

#[test]
fn two_undecided_rings_at_one_latitude_bound_the_whole_tube() {
    let ir = stated_band(0.0, 0.0, [0.0, 0.0], false);
    let ir = with_compound_ring(with_compound_ring(ir, "low"), "high");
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

fn whole_tube_area() -> f64 {
    4.0 * PI * PI * MAJOR * MINOR
}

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

const AREA_CELLS: u32 = 200;

fn assert_whole_tube(label: &str, ir: &CadIr) {
    assert_area(label, written_patch_area(label, ir), whole_tube_area());
}

#[test]
fn two_equivalent_rings_bound_the_whole_tube() {
    assert_whole_tube(
        "a rounding error apart",
        &stated_band(0.0, 0.0, [0.0, 1e-13], false),
    );
    assert_whole_tube("a period apart", &stated_band(0.0, 0.0, [0.0, TAU], false));
}

const SAME_SIDE: &str = "no band of the torus is the face";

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

#[test]
fn non_ring_trims_are_not_treated_as_torus_rings() {
    assert_band_along_is_not_a_ring(Point2::new(1.0, 0.01));
    assert_band_along_is_not_a_ring(Point2::new(0.5, 0.0));
}

#[test]
fn cylinder_band_seam_uses_edge_tolerance_for_off_axis_circle() {
    let cylinder = SolvedSurfaceGeometry::Cylinder(
        CylinderSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            MAJOR,
        )
        .expect("a cylinder"),
    );
    let mut ir = band_between(
        cylinder,
        [0.0, MAJOR + 5.0e-5, 0.0],
        [MINOR, MAJOR, 0.0],
        false,
    );
    for edge in &mut ir.geometry.edges {
        edge.tolerance = cadmpeg_ir::scalar::PositiveLength::new(1.0e-4);
    }
    let (_, losses) = written(&ir);
    assert!(
        losses
            .iter()
            .any(|loss| loss.contains(&RhinoLossCode::WriterSeamEdgeAdded.kind().to_string())),
        "expected cylinder band seam edge to be added using edge tolerance: {losses:#?}"
    );
}

#[test]
fn sphere_single_loop_cap_extends_domain_to_enclosed_pole() {
    use crate::writer::convert::{ring_band::sphere_cap_hull, CoedgePcurve, PcurveForm};
    use cadmpeg_ir::geometry::nurbs::homogeneous::HomogeneousSpline;
    use cadmpeg_ir::geometry::nurbs::NurbsCurve;
    use cadmpeg_ir::geometry::periods::sphere_pole_cap;

    let v = FRAC_PI_2 * 0.5;
    let north = sphere_pole_cap([TAU, 0.0], [v, v], true, 1.0e-9 * TAU);
    assert_eq!(north, Some([v, FRAC_PI_2]));
    let south = sphere_pole_cap([-TAU, 0.0], [v, v], true, 1.0e-9 * TAU);
    assert_eq!(south, Some([-FRAC_PI_2, v]));
    let reversed = sphere_pole_cap([TAU, 0.0], [v, v], false, 1.0e-9 * TAU);
    assert_eq!(reversed, Some([-FRAC_PI_2, v]));

    let sphere = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(
        cadmpeg_ir::geometry::analytic::SphereSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            10.0,
        )
        .expect("sphere"),
    ));
    let line = NurbsCurve::from_lanes(
        1,
        vec![0.0, 0.0, 1.0, 1.0],
        vec![Point3::new(0.0, v, 0.0), Point3::new(TAU, v, 0.0)],
        None,
        false,
    )
    .expect("line");
    let pcurves = vec![(
        "c0".to_owned(),
        Some(CoedgePcurve {
            id: "p0".to_owned(),
            form: PcurveForm::Stated(HomogeneousSpline::from(&line)),
            directed: true,
            fit_tolerance: None,
        }),
    )];
    let hull = sphere_cap_hull(
        &sphere,
        Sense::Forward,
        &pcurves,
        std::slice::from_ref(&(0..1)),
    )
    .expect("cap hull");
    assert_eq!(hull.0, [0.0, TAU]);
    assert_eq!(hull.1, [v, FRAC_PI_2]);
}
