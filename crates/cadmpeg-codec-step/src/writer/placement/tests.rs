// SPDX-License-Identifier: Apache-2.0

use std::borrow::Cow;
use std::f64::consts::TAU;

use cadmpeg_ir::eval::admission::EvaluationAdmission::Standard;
use cadmpeg_ir::eval::decode::pcurve_uv;
use cadmpeg_ir::eval::{model_curve_point_by_id, model_surface_point_by_id};
use cadmpeg_ir::examples::unit_cube;
use cadmpeg_ir::geometry::pcurve::{
    CirclePcurve, HarmonicPcurve, LinePcurve, Pcurve, PcurveGeometry, PcurveMetadata,
};
use cadmpeg_ir::geometry::procedural_curves::DirectedParameterRange;
use cadmpeg_ir::ids::PcurveId;
use cadmpeg_ir::index::ModelIndex;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::scalar::PositiveLength;
use cadmpeg_ir::topology::PcurveUse;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::CadIr;
use cadmpeg_test_support::solids::{solid_cylinder, CYLINDER_HEIGHT, CYLINDER_RADIUS};
use cadmpeg_test_support::swept::RevolvedSheet;

use super::placed_bodies;
use crate::test_support::exchange::written_and_decoded;
use crate::StepSchema;

const TOLERANCE: f64 = 0.002;
const SCALE: f64 = 10.0;
const ALLOWED: f64 = 1.0e-12;
const ON_EDGE: f64 = 1.0e-9;
const ON_SPLINE_EDGE: f64 = 1.1e-5;
const STEPS: u32 = 16;

fn toleranced_cube(factors: [f64; 3]) -> CadIr {
    let [x, y, z] = factors;
    let mut ir = unit_cube().expect("unit cube");
    ir.geometry.edges[0].tolerance = PositiveLength::new(TOLERANCE);
    ir.geometry.bodies[0].transform = Some(
        Transform::affine([[x, 0.0, 0.0, 1.0], [0.0, y, 0.0, 2.0], [0.0, 0.0, z, 3.0]])
            .expect("a finite transform"),
    );
    ir
}

#[test]
fn a_scale_stretches_the_tolerance_of_an_edge() {
    let ir = toleranced_cube([SCALE; 3]);
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let (placed, losses) = placed_bodies(&ctx, &ir, StepSchema::Ap214).expect("placed");
    assert!(losses.is_empty(), "{losses:?}");
    assert_eq!(placed.geometry.bodies[0].transform, None);
    let tolerance = placed.geometry.edges[0].tolerance.expect("a tolerance");
    assert!((tolerance.get() - TOLERANCE * SCALE).abs() <= ALLOWED);
}

#[test]
fn a_rigid_motion_and_an_unequal_scale_stay_placements() {
    for factors in [[1.0; 3], [1.0, 2.0, 1.0]] {
        let ir = toleranced_cube(factors);
        let ctx = cadmpeg_core::decode::test_support::service_decode_context();
        let (placed, losses) = placed_bodies(&ctx, &ir, StepSchema::Ap214).expect("placed");
        assert!(matches!(placed, Cow::Borrowed(_)), "{factors:?}");
        assert!(losses.is_empty(), "{losses:?}");
    }
}

fn cylinder_with_pcurves() -> CadIr {
    let (radius, height) = (CYLINDER_RADIUS, CYLINDER_HEIGHT);
    let at = |[u, v]: [f64; 2]| Point2::new(u, v);
    let line = |origin, direction| {
        PcurveGeometry::Line(LinePcurve::try_new(at(origin), at(direction)).expect("a line"))
    };
    let circle = PcurveGeometry::Circle(
        CirclePcurve::try_new(at([0.0, 0.0]), at([1.0, 0.0]), at([0.0, 1.0]), radius)
            .expect("a circle"),
    );
    let harmonic = PcurveGeometry::Harmonic(
        HarmonicPcurve::try_new(at([0.0, 0.0]), at([radius, 0.0]), at([0.0, radius]))
            .expect("a harmonic"),
    );
    let mut ir = solid_cylinder();
    for (key, geometry, range) in [
        ("side-bottom", line([0.0, 0.0], [1.0, 0.0]), [0.0, TAU]),
        ("side-seam-up", line([TAU, 0.0], [0.0, 1.0]), [0.0, height]),
        ("side-top", line([0.0, height], [1.0, 0.0]), [0.0, TAU]),
        (
            "side-seam-down",
            line([0.0, 0.0], [0.0, 1.0]),
            [0.0, height],
        ),
        ("bottom", circle, [0.0, TAU]),
        ("top", harmonic, [0.0, TAU]),
    ] {
        let id = PcurveId::mint(format!("test:model:pcurve#{key}")).expect("identity grammar");
        let coedge = (ir.geometry.coedges.iter_mut())
            .find(|coedge| coedge.id.as_str() == format!("test:model:coedge#{key}"))
            .expect("a coedge");
        coedge.pcurves.push(PcurveUse {
            pcurve: id.clone(),
            isoparametric: None,
            parameter_range: Some(DirectedParameterRange::new(range).expect("a range")),
        });
        ir.geometry.pcurves.push(Pcurve {
            id,
            geometry,
            metadata: PcurveMetadata::general(None, None, None),
        });
    }
    ir.finalize();
    ir
}

#[track_caller]
fn assert_pcurves_follow_their_edges(ir: &CadIr) {
    let geometry = &ir.geometry;
    let index = ModelIndex::build(ir);
    for coedge in &geometry.coedges {
        let owner = (geometry.loops.iter())
            .find(|loop_| loop_.id == coedge.owner_loop)
            .expect("a loop");
        let face = (geometry.faces.iter())
            .find(|face| face.id == owner.face)
            .expect("a face");
        let edge = (geometry.edges.iter())
            .find(|edge| edge.id == coedge.edge)
            .expect("an edge");
        let [use_] = coedge.pcurves.as_slice() else {
            panic!("{} has one pcurve", coedge.id);
        };
        let pcurve = (geometry.pcurves.iter())
            .find(|pcurve| pcurve.id == use_.pcurve)
            .expect("a pcurve");
        let [start, end] = use_.parameter_range.expect("a range").endpoints();
        for step in 0..=STEPS {
            let parameter = (end - start).mul_add(f64::from(step) / f64::from(STEPS), start);
            let uv = pcurve_uv(Standard, &pcurve.geometry, parameter)
                .expect("a pcurve point")
                .get();
            let on_surface = model_surface_point_by_id(Standard, &index, &face.surface, uv.u, uv.v)
                .expect("a surface point")
                .get();
            let curve = edge.curve().expect("a curve");
            let on_edge = model_curve_point_by_id(Standard, &index, curve, parameter)
                .expect("a curve point")
                .get();
            assert!(
                on_surface.distance(on_edge) <= ON_EDGE,
                "{} at {parameter}: {on_surface:?} is off {on_edge:?}",
                coedge.id
            );
        }
    }
}

#[test]
fn the_pcurves_of_an_image_follow_its_edges_at_the_same_parameter() {
    let source = cylinder_with_pcurves();
    assert_pcurves_follow_their_edges(&source);
    for rows in [
        [
            [SCALE, 0.0, 0.0, 30.0],
            [0.0, SCALE, 0.0, -20.0],
            [0.0, 0.0, SCALE, 10.0],
        ],
        [
            [-1.0, 0.0, 0.0, 12.0],
            [0.0, 1.0, 0.0, 5.0],
            [0.0, 0.0, 1.0, 0.0],
        ],
        [
            [0.0, -0.5, 0.0, 3.0],
            [-0.5, 0.0, 0.0, -2.0],
            [0.0, 0.0, 0.5, 1.0],
        ],
    ] {
        let mut ir = source.clone();
        ir.geometry.bodies[0].transform = Some(Transform::affine(rows).expect("a similarity"));
        let ctx = cadmpeg_core::decode::test_support::service_decode_context();
        let (placed, losses) = placed_bodies(&ctx, &ir, StepSchema::Ap214).expect("placed");
        assert!(losses.is_empty(), "{losses:?}");
        assert_eq!(placed.geometry.bodies[0].transform, None);
        assert_pcurves_follow_their_edges(&placed);
    }
}

#[test]
fn the_pcurves_of_a_scaled_revolution_stay_on_its_written_spline() {
    let uniform = |scale: f64| {
        Transform::affine([
            [scale, 0.0, 0.0, 0.0],
            [0.0, scale, 0.0, 0.0],
            [0.0, 0.0, scale, 0.0],
        ])
    };
    for sheet in [RevolvedSheet::CYLINDER, RevolvedSheet::CONE] {
        let mut ir = sheet.model();
        for scale in [SCALE, 1.0 / SCALE] {
            ir.geometry.bodies[0].transform = uniform(scale);
            let (text, _, decoded) = written_and_decoded(&ir, StepSchema::Ap214);
            assert!(!text.contains("MAPPED_ITEM"), "{text}");
            ir = decoded;
        }
        let gap = sheet.boundary_gap(&ir);
        assert!(gap < ON_SPLINE_EDGE, "{sheet:?}: {gap}");
    }
}

#[test]
fn cacheless_procedural_surfaces_place_directly_and_preserve_points() {
    use cadmpeg_ir::eval::model_surface_point_by_id;
    use cadmpeg_ir::geometry::analytic::{LineCurve, PlaneSurface};
    use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
    use cadmpeg_ir::geometry::surface_payloads::{
        AxisRevolutionSurfaceConstruction, ExtrusionSurfaceConstruction,
        LinearSweepSurfaceConstruction, OffsetSurfaceConstruction,
        ParallelOffsetSurfaceConstruction,
    };
    use cadmpeg_ir::geometry::{
        Curve, CurveGeometry, ProceduralSurface, SolvedCurveGeometry, SolvedSurfaceGeometry,
        SurfaceGeometry,
    };
    use cadmpeg_ir::ids::{CurveId, ProceduralSurfaceId, SurfaceId};
    use cadmpeg_ir::math::{Point3, Vector3};
    use cadmpeg_ir::scalar::FiniteReal;
    use cadmpeg_ir::units::{FinitePoint3, FiniteVector3, UnitVector3};

    let transforms = [
        Transform::affine([
            [SCALE, 0.0, 0.0, 5.0],
            [0.0, SCALE, 0.0, -3.0],
            [0.0, 0.0, SCALE, 2.0],
        ])
        .unwrap(),
        Transform::affine([
            [-1.0, 0.0, 0.0, 7.0],
            [0.0, 1.0, 0.0, -1.0],
            [0.0, 0.0, 1.0, 4.0],
        ])
        .unwrap(),
        Transform::affine([
            [-SCALE, 0.0, 0.0, 1.0],
            [0.0, SCALE, 0.0, 2.0],
            [0.0, 0.0, SCALE, 3.0],
        ])
        .unwrap(),
    ];

    for transform in transforms {
        let mut ir = unit_cube().expect("unit cube");
        let dir_id = CurveId::mint("test:proc:curve#directrix").unwrap();
        ir.geometry.curves.push(Curve {
            id: dir_id.clone(),
            parameter_range: None,
            source_object: None,
            geometry: CurveGeometry::Solved(SolvedCurveGeometry::Line(LineCurve::new(
                FinitePoint3::new(Point3::new(1.0, 2.0, 0.0)).unwrap(),
                UnitVector3::X_AXIS,
            ))),
        });
        let base_plane_id = SurfaceId::mint("test:proc:surface#base-plane").unwrap();
        ir.geometry.surfaces.push(cadmpeg_ir::geometry::Surface {
            id: base_plane_id.clone(),
            geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                PlaneSurface::try_new(
                    Point3::new(0.0, 0.0, 0.0),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                )
                .unwrap(),
            )),
            source_object: None,
        });

        let defs = [
            (
                "sweep",
                ProceduralSurfaceDefinition::LinearSweep(
                    LinearSweepSurfaceConstruction::try_new(
                        dir_id.clone(),
                        Vector3::new(0.0, 3.0, 1.0),
                    )
                    .unwrap(),
                ),
                0.5,
                0.7,
            ),
            (
                "extrusion",
                ProceduralSurfaceDefinition::Extrusion(ExtrusionSurfaceConstruction::legacy(
                    dir_id.clone(),
                    None,
                    FiniteVector3::new(Vector3::new(0.0, 2.0, 5.0)).unwrap(),
                    Some(FinitePoint3::new(Point3::new(1.0, 0.0, 2.0)).unwrap()),
                    None,
                )),
                0.5,
                0.7,
            ),
            (
                "axis_rev",
                ProceduralSurfaceDefinition::AxisRevolution(
                    AxisRevolutionSurfaceConstruction::try_new(
                        dir_id.clone(),
                        Point3::new(0.0, 0.0, 0.0),
                        Vector3::new(0.0, 1.0, 0.0),
                    )
                    .unwrap(),
                ),
                0.8,
                0.5,
            ),
            (
                "offset",
                ProceduralSurfaceDefinition::Offset(OffsetSurfaceConstruction::neutral(
                    base_plane_id.clone(),
                    FiniteReal::new(2.5).unwrap(),
                )),
                0.4,
                -0.6,
            ),
            (
                "parallel_offset",
                ProceduralSurfaceDefinition::ParallelOffset(
                    ParallelOffsetSurfaceConstruction::try_new(base_plane_id.clone(), -1.5, None)
                        .unwrap(),
                ),
                0.4,
                0.6,
            ),
        ];

        for (name, def, u, v) in defs {
            let mut doc = ir.clone();
            let face_surface_id = doc.geometry.faces[0].surface.clone();
            let proc_id =
                ProceduralSurfaceId::mint(format!("test:proc:procedural-surface#{name}")).unwrap();
            doc.geometry
                .procedural_surfaces
                .push(ProceduralSurface::new(proc_id.clone(), def, None));
            doc.geometry
                .surfaces
                .iter_mut()
                .find(|s| s.id == face_surface_id)
                .unwrap()
                .geometry = SurfaceGeometry::Procedural {
                construction: proc_id,
                cache: None,
            };
            doc.geometry.bodies[0].transform = Some(transform);

            let orig_idx = ModelIndex::build(&doc);
            let orig_pt = model_surface_point_by_id(Standard, &orig_idx, &face_surface_id, u, v)
                .expect(name)
                .get();
            let expected = transform.apply_point(orig_pt).expect("finite").get();

            let ctx = cadmpeg_core::decode::test_support::service_decode_context();
            let (placed, losses) =
                placed_bodies(&ctx, &doc, StepSchema::Ap242Edition3).expect("placed");
            assert!(
                losses.is_empty(),
                "{name} produced unexpected losses: {losses:?}"
            );
            assert_eq!(placed.geometry.bodies[0].transform, None, "{name}");

            let placed_idx = ModelIndex::build(&placed);
            let scale = transform.linear_columns()[0].get().norm();
            let (pu, pv) = match name {
                "sweep" | "extrusion" => (u * scale, v),
                "axis_rev" => (u, v * scale),
                "offset" | "parallel_offset" => {
                    let orig_base = &doc
                        .geometry
                        .surfaces
                        .iter()
                        .find(|s| s.id == base_plane_id)
                        .unwrap()
                        .geometry;
                    let (_, chart, _) =
                        cadmpeg_ir::geometry::placement::image::surface_image(orig_base, transform)
                            .expect("plane image");
                    let mapped = chart.apply(Point2::new(u, v));
                    (mapped.u, mapped.v)
                }
                _ => (u, v),
            };
            let actual = model_surface_point_by_id(Standard, &placed_idx, &face_surface_id, pu, pv)
                .expect(name)
                .get();
            assert!(
                actual.distance(expected) <= 1.0e-9 * scale.max(1.0),
                "{name}: expected {expected:?}, got {actual:?}"
            );
        }
    }
}
