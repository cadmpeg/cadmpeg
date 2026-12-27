// SPDX-License-Identifier: Apache-2.0
//! Uses that lie on one piece of a spline whose pieces do not meet.

use cadmpeg_ir::eval::{admission::EvaluationAdmission, decode::pcurve_uv};
use cadmpeg_ir::examples::unit_cube;
use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsSurface, NurbsSurfaceAxis, NurbsSurfaceLanes};
use cadmpeg_ir::geometry::pcurve::{PcurveGeometry, PcurveNurbs};
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::surface_payloads::SubsetSurfaceConstruction;
use cadmpeg_ir::geometry::{
    CurveGeometry, ProceduralSurface, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface,
    SurfaceGeometry,
};
use cadmpeg_ir::ids::{ProceduralSurfaceId, SurfaceId};
use cadmpeg_ir::math::{Point2, Point3};
use cadmpeg_ir::topology::EdgeCarrier;
use cadmpeg_ir::CadIr;

use crate::loss::StepLossCode;
use crate::test_support::exchange::{decode_source, written_step};
use crate::StepSchema;

const TWO_PIECES: [f64; 6] = [0.0, 0.0, 10.0, 10.0, 20.0, 20.0];

fn written(ir: &CadIr) -> ([usize; 3], Vec<StepLossCode>, Vec<String>) {
    const LOSSES: [StepLossCode; 2] = [
        StepLossCode::GeometryCarrierNotWritten,
        StepLossCode::EdgeCurveUnsupported,
    ];
    let (text, report) = written_step(ir, StepSchema::Ap214);
    let kinds = ["MANIFOLD_SOLID_BREP(", "ADVANCED_FACE(", "EDGE_CURVE("];
    let told = |code: &StepLossCode| report.losses.iter().any(|loss| loss.code == code.kind());
    (
        kinds.map(|kind| text.matches(kind).count()),
        LOSSES.into_iter().filter(told).collect(),
        report.losses.into_iter().map(|loss| loss.message).collect(),
    )
}

/// The cube with one edge on the first of two pieces, over `range`.
fn cube_with_a_broken_edge(range: [f64; 2]) -> CadIr {
    let mut ir = unit_cube().expect("unit cube fixture is admitted");
    let poles = [
        [0.0, 0.0, 0.0],
        [10.0, 0.0, 0.0],
        [10.0, 5.0, 50.0],
        [20.0, 5.0, 50.0],
    ];
    let poles = poles.map(|[x, y, z]| Point3::new(x, y, z)).to_vec();
    let spline = NurbsCurve::from_lanes(1, TWO_PIECES.to_vec(), poles, None, false);
    let curve = &mut ir.geometry.curves[0];
    curve.geometry = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(spline.expect("a spline")));
    let id = curve.id.clone();
    for edge in &mut ir.geometry.edges {
        if edge.curve() == Some(&id) {
            edge.carrier = EdgeCarrier::new(Some(id.clone()), Some(range)).expect("a carrier");
        }
    }
    ir
}

#[test]
fn an_edge_on_one_piece_of_a_curve_keeps_its_faces() {
    let whole = written(&unit_cube().expect("unit cube fixture is admitted")).0;
    let (counts, losses, messages) = written(&cube_with_a_broken_edge([0.0, 10.0]));
    assert_eq!(counts, whole, "{messages:#?}");
    assert_eq!(losses, [StepLossCode::GeometryCarrierNotWritten]);
}

#[test]
fn an_edge_across_the_gap_of_a_curve_is_left_out_with_a_loss() {
    let (counts, losses, messages) = written(&cube_with_a_broken_edge([0.0, 20.0]));
    assert_eq!(counts[0], 0, "{messages:#?}");
    assert!(
        losses.contains(&StepLossCode::EdgeCurveUnsupported),
        "{messages:#?}"
    );
}

/// The plane of the top face, and a plane apart from it.
fn broken_surface() -> SurfaceGeometry {
    let u = NurbsSurfaceAxis::new(1, TWO_PIECES.to_vec(), false);
    let v = NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 10.0, 10.0], false);
    let rows = [(0.0, 10.0), (10.0, 10.0), (10.0, 50.0), (20.0, 50.0)];
    let points = rows
        .map(|(x, z)| [0.0, 10.0].map(|y| Point3::new(x, y, z)).to_vec())
        .to_vec();
    let surface = NurbsSurface::from_lanes(u, v, NurbsSurfaceLanes::new(points, None), false);
    SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(surface.expect("a surface")))
}

fn cube_with_top(geometry: SurfaceGeometry) -> CadIr {
    let mut ir = unit_cube().expect("unit cube fixture is admitted");
    let mut surfaces = ir.geometry.surfaces.iter_mut();
    let top = surfaces.find(|surface| surface.id.as_str().ends_with("#top"));
    top.expect("the top face").geometry = geometry;
    ir
}

#[test]
fn a_face_on_one_patch_of_a_surface_is_kept() {
    let whole = written(&unit_cube().expect("unit cube fixture is admitted")).0;
    let (counts, losses, messages) = written(&cube_with_top(broken_surface()));
    assert_eq!(counts, whole, "{messages:#?}");
    assert_eq!(losses, [StepLossCode::GeometryCarrierNotWritten]);
}

#[test]
fn a_face_on_a_part_of_one_patch_of_a_surface_is_kept() {
    let whole = written(&unit_cube().expect("unit cube fixture is admitted")).0;
    let construction =
        ProceduralSurfaceId::mint("test:model:construction#part").expect("identity grammar");
    let mut ir = cube_with_top(SurfaceGeometry::Procedural {
        construction: construction.clone(),
        cache: None,
    });
    let support = SurfaceId::mint("test:model:surface#broken").expect("identity grammar");
    ir.geometry.surfaces.push(Surface {
        id: support.clone(),
        geometry: broken_surface(),
        source_object: None,
    });
    let ranges = [[0.0, 10.0], [0.0, 10.0]];
    let part = SubsetSurfaceConstruction::try_new(support, ranges, Some(true), Some(true), None);
    ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
        construction,
        ProceduralSurfaceDefinition::Subset(part.expect("a part")),
        None,
    ));
    let (counts, _, messages) = written(&ir);
    assert_eq!(counts, whole, "{messages:#?}");
}

#[test]
fn a_use_of_one_piece_of_a_parameter_curve_is_kept() {
    let mut ir = decode_source(include_bytes!("../../../tests/fixtures/ap214_sheet.p21"))
        .into_parts()
        .0;
    let pcurves = |ir: &CadIr| {
        let (text, _) = written_step(ir, StepSchema::Ap214);
        text.matches("PCURVE(").count()
    };
    let whole = pcurves(&ir);
    let coedges = ir.geometry.coedges.iter();
    let use_ = coedges
        .flat_map(|coedge| &coedge.pcurves)
        .next()
        .expect("a use");
    let id = use_.pcurve.clone();
    let range = [0.0, 1.0];
    let mut records = ir.geometry.pcurves.iter_mut();
    let pcurve = records.find(|pcurve| pcurve.id == id).expect("a pcurve");
    let range = pcurve
        .parameter_range()
        .map_or(range, cadmpeg_ir::units::FiniteVector::get);
    let [from, to] = range.map(|at| {
        pcurve_uv(EvaluationAdmission::Standard, &pcurve.geometry, at)
            .expect("a finite point")
            .get()
    });
    let apart = |x: f64| Point2::new(to.u + 5.0 + x, to.v + 5.0);
    let knots = [range[0], range[1], range[1] + 1.0];
    let nurbs = PcurveNurbs::from_lanes(
        1,
        knots.into_iter().flat_map(|knot| [knot; 2]).collect(),
        vec![from, to, apart(0.0), apart(1.0)],
        None,
        false,
    )
    .expect("a parameter curve");
    pcurve.geometry = PcurveGeometry::Nurbs { nurbs };
    for coedge in &mut ir.geometry.coedges {
        for use_ in &mut coedge.pcurves {
            if use_.pcurve == id && use_.parameter_range.is_none() {
                use_.parameter_range = Some(
                    cadmpeg_ir::geometry::procedural_curves::DirectedParameterRange::new(range)
                        .expect("a range"),
                );
            }
        }
    }
    assert!(whole > 0);
    assert_eq!(pcurves(&ir), whole);
}
