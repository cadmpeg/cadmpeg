// SPDX-License-Identifier: Apache-2.0
use super::{refine, ProceduralChart, RefineCache, ResolvedProcedural};
use crate::budget::PassAllowance;
use crate::cached_values::Placement;
use crate::canonical::surface::{Chart, PlaneChart};
use crate::context::Eval;
use crate::owners::Owners;
use crate::reason::UnavailableReason;
use crate::test_support::builders::{service_context, Builder};
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::eval::foot::FootAxis;
use cadmpeg_ir::eval::model_surface_partials_by_id;
use cadmpeg_ir::geometry::analytic::{CircleCurve, LineCurve};
use cadmpeg_ir::geometry::curve_payloads::SubsetCurveConstruction;
use cadmpeg_ir::geometry::legacy_cache::CacheContract;
use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsSurface, NurbsSurfaceAxis, NurbsSurfaceLanes};
use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::revision_forms::{
    RevisionCacheForm, RevisionSurfaceForm, RevisionSurfaceParameterization,
};
use cadmpeg_ir::geometry::surface_payloads::{
    AxisRevolutionSurfaceConstruction, ExtrusionSurfaceConstruction,
    LinearSweepSurfaceConstruction, OffsetSurfaceConstruction, RevolutionSurfaceConstruction,
    SubsetSurfaceConstruction, SumSurfaceConstruction,
};
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, ProceduralCurve, ProceduralSurface, RecordBounds, SolvedCurveGeometry,
    SolvedSurfaceGeometry, Surface, SurfaceGeometry,
};
use cadmpeg_ir::ids::{CurveId, ProceduralCurveId, ProceduralSurfaceId, SurfaceId};
use cadmpeg_ir::index::ModelIndex;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::{
    DirectedParameterRange, FinitePoint3, FiniteReal, FiniteVector3, IncreasingParameterInterval,
    PositiveI64, UnitVector3,
};
use cadmpeg_ir::topology::{BodyKind, Sense};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::CadIr;

fn real(value: f64) -> FiniteReal {
    FiniteReal::new(value).unwrap()
}

fn vec3(x: f64, y: f64, z: f64) -> FiniteVector3 {
    FiniteVector3::new(Vector3::new(x, y, z)).unwrap()
}

fn unit(x: f64, y: f64, z: f64) -> UnitVector3 {
    UnitVector3::new(Vector3::new(x, y, z)).unwrap()
}

fn surface_id(name: &str) -> SurfaceId {
    SurfaceId::mint(format!("test:model:surface#{name}")).unwrap()
}

fn proc_surface_id(name: &str) -> ProceduralSurfaceId {
    ProceduralSurfaceId::mint(format!("test:model:surface-construction#{name}")).unwrap()
}

fn curve_id(name: &str) -> CurveId {
    CurveId::mint(format!("test:model:curve#{name}")).unwrap()
}

fn proc_curve_id(name: &str) -> ProceduralCurveId {
    ProceduralCurveId::mint(format!("test:model:curve-construction#{name}")).unwrap()
}

fn add_curve(ir: &mut CadIr, name: &str, geometry: CurveGeometry) -> CurveId {
    let id = curve_id(name);
    ir.geometry.curves.push(Curve::new(id.clone(), geometry));
    id
}

fn add_proc_surface(
    ir: &mut CadIr,
    name: &str,
    definition: ProceduralSurfaceDefinition,
) -> SurfaceId {
    let sid = surface_id(name);
    let cid = proc_surface_id(name);
    ir.geometry
        .procedural_surfaces
        .push(ProceduralSurface::new(cid.clone(), definition, None));
    ir.geometry.surfaces.push(Surface::new(
        sid.clone(),
        SurfaceGeometry::Procedural {
            construction: cid,
            cache: None,
        },
    ));
    sid
}

fn add_proc_curve(ir: &mut CadIr, name: &str, definition: ProceduralCurveDefinition) -> CurveId {
    let id = curve_id(name);
    let cid = proc_curve_id(name);
    ir.geometry
        .procedural_curves
        .push(ProceduralCurve::new(cid.clone(), definition));
    ir.geometry.curves.push(Curve::new(
        id.clone(),
        CurveGeometry::Procedural {
            construction: cid,
            cache: None,
        },
    ));
    id
}

fn cubic_poly_curve() -> NurbsCurve {
    NurbsCurve::from_lanes(
        3,
        vec![0.0, 0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0, 1.0],
        vec![
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(1.0, 1.5, 0.2),
            Point3::new(2.0, -0.5, 0.4),
            Point3::new(3.0, 1.0, 0.1),
            Point3::new(4.0, 0.0, 0.0),
        ],
        None,
        false,
    )
    .unwrap()
}

fn cubic_rat_curve() -> NurbsCurve {
    NurbsCurve::from_lanes(
        3,
        vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
        vec![
            Point3::new(2.0, 0.0, 0.0),
            Point3::new(2.5, 1.2, 0.3),
            Point3::new(1.0, 2.0, 0.8),
            Point3::new(0.0, 1.5, 1.2),
        ],
        Some(vec![1.0, 1.5, 0.8, 1.2]),
        false,
    )
    .unwrap()
}

fn bicubic_nurbs_surface(rational: bool, normal_reversed: bool) -> NurbsSurface {
    let poles = (0..4)
        .map(|i| {
            let x = f64::from(i);
            (0..4)
                .map(|j| {
                    let y = f64::from(j);
                    let z = 0.2 * (x - 1.5) * (y - 1.0) + 0.05 * x * x;
                    Point3::new(x, y, z)
                })
                .collect::<Vec<_>>()
        })
        .collect::<Vec<_>>();
    let weights = rational.then(|| {
        (0..4)
            .map(|i| {
                (0..4)
                    .map(|j| 1.0 + 0.1 * f64::from(i) + 0.05 * f64::from(j))
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>()
    });
    NurbsSurface::from_lanes(
        NurbsSurfaceAxis::new(3, vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0], false),
        NurbsSurfaceAxis::new(3, vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0], false),
        NurbsSurfaceLanes::new(poles, weights),
        normal_reversed,
    )
    .unwrap()
}

fn assert_close_vec(actual: Vector3, expected: Vector3, label: &str) {
    let scale = actual.norm().max(expected.norm()).max(1.0);
    let diff = (actual - expected).norm();
    assert!(
        diff <= 1.0e-12 * scale,
        "{label}: actual={actual:?} expected={expected:?} diff={diff} scale={scale}"
    );
}

fn assert_close_pt(actual: Point3, expected: Point3, label: &str) {
    let scale = actual
        .vector_from(Point3::new(0.0, 0.0, 0.0))
        .norm()
        .max(expected.vector_from(Point3::new(0.0, 0.0, 0.0)).norm())
        .max(1.0);
    let diff = actual.distance(expected);
    assert!(
        diff <= 1.0e-12 * scale,
        "{label}: actual={actual:?} expected={expected:?} diff={diff} scale={scale}"
    );
}

fn assert_agrees(ir: &CadIr, id: &SurfaceId, samples: &[(f64, f64)], label: &str) {
    let ctx = service_context();
    let owners = Owners::new(ir);
    let pass = PassAllowance::new(1 << 24);
    let slice = pass.face_slice();
    let eval = Eval {
        ctx: &ctx,
        index: &owners.index,
        work: &slice,
    };
    let resolved = ResolvedProcedural::resolve(&owners.index, id)
        .expect("resolved procedural must be constructed");
    assert!(
        resolved.surface.is_some(),
        "{label}: expected resolved surface evaluator"
    );
    let chart = ProceduralChart {
        surface: id,
        placement: Placement::identity(),
        periods: [None, None],
        seeds: [[0.0, 1.0]; 2],
        seed_counts: [4, 4],
        clamps: [None, None],
        linear_v: false,
        resolved: Some(std::sync::Arc::new(resolved)),
    };
    for &(u, v) in samples {
        let actual = chart.partials(&eval, u, v);
        let expected =
            model_surface_partials_by_id(EvaluationAdmission::Standard, &owners.index, id, u, v);
        match (actual, expected) {
            (Ok(got), Ok(want)) => {
                assert_close_pt(
                    got.point,
                    want.point.get(),
                    &format!("{label} pt ({u},{v})"),
                );
                assert_close_vec(got.du, want.du.get(), &format!("{label} du ({u},{v})"));
                assert_close_vec(got.dv, want.dv.get(), &format!("{label} dv ({u},{v})"));
            }
            (
                Err(crate::failure::MeasureFailure::Unavailable { reason: r_got, .. }),
                Err(cadmpeg_ir::eval::EvaluationFailure::NoValue),
            ) => assert_eq!(
                r_got,
                UnavailableReason::EvaluationNoValue,
                "{label} ({u},{v})"
            ),
            (
                Err(crate::failure::MeasureFailure::Unavailable { reason: r_got, .. }),
                Err(cadmpeg_ir::eval::EvaluationFailure::NonFinite(_)),
            ) => assert_eq!(
                r_got,
                UnavailableReason::EvaluationNonFinite,
                "{label} ({u},{v})"
            ),
            (got, want) => panic!("{label} ({u},{v}): mismatch got={got:?} want={want:?}"),
        }
    }
}

fn build_all_constructions() -> (CadIr, Vec<(&'static str, SurfaceId, Vec<(f64, f64)>)>) {
    let mut ir = CadIr::empty();
    let line = add_curve(
        &mut ir,
        "line",
        CurveGeometry::Solved(SolvedCurveGeometry::Line(
            LineCurve::try_new(Point3::new(1.0, 2.0, 0.0), Vector3::new(0.0, 1.0, 0.0)).unwrap(),
        )),
    );
    let circle = add_curve(
        &mut ir,
        "circle",
        CurveGeometry::Solved(SolvedCurveGeometry::Circle(
            CircleCurve::try_new(
                Point3::new(5.0, 0.0, 0.0),
                Vector3::new(0.0, 1.0, 0.0),
                Vector3::new(1.0, 0.0, 0.0),
                1.5,
            )
            .unwrap(),
        )),
    );
    let poly = add_curve(
        &mut ir,
        "poly",
        CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(cubic_poly_curve())),
    );
    let rat = add_curve(
        &mut ir,
        "rat",
        CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(cubic_rat_curve())),
    );
    let subset_poly = add_proc_curve(
        &mut ir,
        "subset_poly",
        ProceduralCurveDefinition::Subset(
            SubsetCurveConstruction::try_new(poly.clone(), [0.15, 0.85], false, None).unwrap(),
        ),
    );
    let replica_poly = add_proc_curve(
        &mut ir,
        "replica_poly",
        ProceduralCurveDefinition::Replica {
            source: poly.clone(),
            transform: Transform::from_finite_rows([
                [real(1.0), real(0.0), real(0.0), real(2.0)],
                [real(0.0), real(0.0), real(-1.0), real(1.0)],
                [real(0.0), real(1.0), real(0.0), real(-0.5)],
            ]),
        },
    );

    let sweep_line = add_proc_surface(
        &mut ir,
        "sweep_line",
        ProceduralSurfaceDefinition::LinearSweep(
            LinearSweepSurfaceConstruction::try_new(line.clone(), Vector3::new(0.0, 0.0, 2.0))
                .unwrap(),
        ),
    );
    let sweep_poly = add_proc_surface(
        &mut ir,
        "sweep_poly",
        ProceduralSurfaceDefinition::LinearSweep(
            LinearSweepSurfaceConstruction::try_new(poly.clone(), Vector3::new(0.2, 0.1, 1.5))
                .unwrap(),
        ),
    );
    let sweep_rat = add_proc_surface(
        &mut ir,
        "sweep_rat",
        ProceduralSurfaceDefinition::LinearSweep(
            LinearSweepSurfaceConstruction::try_new(rat.clone(), Vector3::new(0.0, 0.0, 2.0))
                .unwrap(),
        ),
    );
    let ext_subset = add_proc_surface(
        &mut ir,
        "ext_subset",
        ProceduralSurfaceDefinition::Extrusion(ExtrusionSurfaceConstruction::legacy(
            subset_poly.clone(),
            None,
            vec3(0.0, 0.3, 1.2),
            None,
            None,
        )),
    );
    let ext_replica = add_proc_surface(
        &mut ir,
        "ext_replica",
        ProceduralSurfaceDefinition::Extrusion(ExtrusionSurfaceConstruction::legacy(
            replica_poly.clone(),
            None,
            vec3(0.0, 0.0, 1.0),
            None,
            None,
        )),
    );
    let ext_mapped_def = ExtrusionSurfaceConstruction::legacy(
        poly.clone(),
        IncreasingParameterInterval::new([0.2, 0.8]),
        vec3(0.0, 0.2, 1.0),
        None,
        None,
    );
    let ext_mapped_cid = proc_surface_id("ext_mapped");
    let ext_mapped = surface_id("ext_mapped");
    let ext_mapped_rec = ProceduralSurface::new(
        ext_mapped_cid.clone(),
        ProceduralSurfaceDefinition::Extrusion(ext_mapped_def),
        Some(RecordBounds::try_new([Some(0.0), Some(2.0), None, None]).unwrap()),
    );
    ir.geometry.procedural_surfaces.push(ext_mapped_rec);
    ir.geometry.surfaces.push(Surface::new(
        ext_mapped.clone(),
        SurfaceGeometry::Procedural {
            construction: ext_mapped_cid,
            cache: None,
        },
    ));
    let ext_rev_form = RevisionSurfaceForm {
        revision: PositiveI64::new(1).unwrap(),
        support_bounds: [None; 4],
        reference_endpoints: [None; 2],
        second_endpoints: [None; 2],
        flags: vec![true],
        cache: RevisionCacheForm::Parameterization(RevisionSurfaceParameterization {
            u_interval: [None; 2],
            v_interval: [None; 2],
            u_closure: 0,
            v_closure: 0,
            u_singularity: 0,
            v_singularity: 0,
        }),
        discontinuities: Default::default(),
        tail_flag: false,
        trailing_flags: vec![],
    };
    let poly_sym = add_curve(
        &mut ir,
        "poly_sym",
        CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
            NurbsCurve::from_lanes(
                1,
                vec![-1.0, -1.0, 1.0, 1.0],
                vec![Point3::new(-1.0, 0.0, 0.0), Point3::new(1.0, 2.0, 0.0)],
                None,
                false,
            )
            .unwrap(),
        )),
    );
    let ext_rev = add_proc_surface(
        &mut ir,
        "ext_rev",
        ProceduralSurfaceDefinition::Extrusion(
            ExtrusionSurfaceConstruction::try_new(
                poly_sym,
                Some([0.2, 0.8]),
                Vector3::new(0.0, 0.2, 1.0),
                None,
                Some(CacheContract::Revision { form: ext_rev_form }),
            )
            .unwrap(),
        ),
    );
    let axis_rev_circle = add_proc_surface(
        &mut ir,
        "axis_rev_circle",
        ProceduralSurfaceDefinition::AxisRevolution(
            AxisRevolutionSurfaceConstruction::try_new(
                circle.clone(),
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
            )
            .unwrap(),
        ),
    );
    let axis_rev_rat = add_proc_surface(
        &mut ir,
        "axis_rev_rat",
        ProceduralSurfaceDefinition::AxisRevolution(
            AxisRevolutionSurfaceConstruction::try_new(
                rat.clone(),
                Point3::new(-1.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
            )
            .unwrap(),
        ),
    );
    let rev_transposed = add_proc_surface(
        &mut ir,
        "rev_transposed",
        ProceduralSurfaceDefinition::Revolution(
            RevolutionSurfaceConstruction::try_new(
                poly.clone(),
                (
                    FinitePoint3::new(Point3::new(0.0, -3.0, 0.0)).unwrap(),
                    unit(0.0, 0.0, 1.0),
                ),
                [0.0, std::f64::consts::PI],
                Some([0.0, 1.0]),
                Some([0.0, 1.0]),
                true,
                None,
            )
            .unwrap(),
        ),
    );
    let ruled = add_proc_surface(
        &mut ir,
        "ruled",
        ProceduralSurfaceDefinition::Ruled {
            first: subset_poly.clone(),
            second: line.clone(),
            cache: None,
        },
    );
    let sum = add_proc_surface(
        &mut ir,
        "sum",
        ProceduralSurfaceDefinition::Sum(
            SumSurfaceConstruction::try_new(
                poly.clone(),
                circle.clone(),
                Vector3::new(1.0, -1.0, 0.5),
                None,
            )
            .unwrap(),
        ),
    );

    let nurbs_poly_id = surface_id("nurbs_poly");
    ir.geometry.surfaces.push(Surface::new(
        nurbs_poly_id.clone(),
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(bicubic_nurbs_surface(
            false, false,
        ))),
    ));
    let nurbs_rat_rev_id = surface_id("nurbs_rat_rev");
    ir.geometry.surfaces.push(Surface::new(
        nurbs_rat_rev_id.clone(),
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(bicubic_nurbs_surface(
            true, true,
        ))),
    ));
    let off_nurbs_poly = add_proc_surface(
        &mut ir,
        "off_nurbs_poly",
        ProceduralSurfaceDefinition::Offset(OffsetSurfaceConstruction::neutral(
            nurbs_poly_id.clone(),
            real(0.25),
        )),
    );
    let off_nurbs_rat_rev = add_proc_surface(
        &mut ir,
        "off_nurbs_rat_rev",
        ProceduralSurfaceDefinition::Offset(OffsetSurfaceConstruction::neutral(
            nurbs_rat_rev_id.clone(),
            real(0.15),
        )),
    );
    let off_off_nurbs = add_proc_surface(
        &mut ir,
        "off_off_nurbs",
        ProceduralSurfaceDefinition::Offset(OffsetSurfaceConstruction::neutral(
            off_nurbs_poly.clone(),
            real(-0.1),
        )),
    );
    let off_zero_nurbs = add_proc_surface(
        &mut ir,
        "off_zero_nurbs",
        ProceduralSurfaceDefinition::Offset(OffsetSurfaceConstruction::neutral(
            nurbs_poly_id.clone(),
            real(0.0),
        )),
    );
    let off_sweep = add_proc_surface(
        &mut ir,
        "off_sweep",
        ProceduralSurfaceDefinition::Offset(OffsetSurfaceConstruction::neutral(
            sweep_poly.clone(),
            real(0.3),
        )),
    );
    let off_ext_subset = add_proc_surface(
        &mut ir,
        "off_ext_subset",
        ProceduralSurfaceDefinition::Offset(OffsetSurfaceConstruction::neutral(
            ext_subset.clone(),
            real(-0.2),
        )),
    );
    let off_rev = add_proc_surface(
        &mut ir,
        "off_rev",
        ProceduralSurfaceDefinition::Offset(OffsetSurfaceConstruction::neutral(
            axis_rev_rat.clone(),
            real(0.1),
        )),
    );
    let off_ruled = add_proc_surface(
        &mut ir,
        "off_ruled",
        ProceduralSurfaceDefinition::Offset(OffsetSurfaceConstruction::neutral(
            ruled.clone(),
            real(0.1),
        )),
    );
    let off_sum = add_proc_surface(
        &mut ir,
        "off_sum",
        ProceduralSurfaceDefinition::Offset(OffsetSurfaceConstruction::neutral(
            sum.clone(),
            real(0.1),
        )),
    );
    let subset_off = add_proc_surface(
        &mut ir,
        "subset_off",
        ProceduralSurfaceDefinition::Subset(SubsetSurfaceConstruction::from_parts(
            off_sweep.clone(),
            [
                DirectedParameterRange::new([0.1, 0.9]).unwrap(),
                DirectedParameterRange::new([0.2, 1.4]).unwrap(),
            ],
            Some(false),
            Some(true),
            None,
        )),
    );
    let off_subset = add_proc_surface(
        &mut ir,
        "off_subset",
        ProceduralSurfaceDefinition::Offset(OffsetSurfaceConstruction::neutral(
            subset_off.clone(),
            real(0.15),
        )),
    );
    let replica_sim = add_proc_surface(
        &mut ir,
        "replica_sim",
        ProceduralSurfaceDefinition::Replica {
            source: off_sweep.clone(),
            transform: Transform::from_finite_rows([
                [real(0.0), real(2.0), real(0.0), real(1.0)],
                [real(2.0), real(0.0), real(0.0), real(-1.0)],
                [real(0.0), real(0.0), real(2.0), real(3.0)],
            ]),
        },
    );
    let replica_shear = add_proc_surface(
        &mut ir,
        "replica_shear",
        ProceduralSurfaceDefinition::Replica {
            source: off_sweep.clone(),
            transform: Transform::from_finite_rows([
                [real(1.0), real(0.5), real(0.0), real(0.0)],
                [real(0.0), real(1.0), real(0.0), real(0.0)],
                [real(0.0), real(0.0), real(2.0), real(0.0)],
            ]),
        },
    );
    let bounded = add_proc_surface(
        &mut ir,
        "bounded",
        ProceduralSurfaceDefinition::CurveBounded {
            support: off_ext_subset.clone(),
            boundaries: vec![],
            boundary_pcurves: vec![],
            implicit_outer: false,
        },
    );

    let unit_uv = vec![(0.2, 0.3), (0.5, 0.7), (0.8, 0.1)];
    let subset_uv = vec![(0.1, 0.2), (0.4, 0.9), (-0.1, 0.2)];
    let cases = vec![
        ("sweep_line", sweep_line, vec![(0.3, 0.5), (0.8, f64::NAN)]),
        ("sweep_poly", sweep_poly, unit_uv.clone()),
        ("sweep_rat", sweep_rat, unit_uv.clone()),
        (
            "ext_subset",
            ext_subset,
            vec![(0.1, 0.4), (0.5, 0.8), (0.9, 0.2)],
        ),
        ("ext_replica", ext_replica, unit_uv.clone()),
        (
            "ext_mapped",
            ext_mapped,
            vec![(0.2, 0.3), (1.0, 0.5), (2.5, 0.1)],
        ),
        (
            "ext_rev",
            ext_rev,
            vec![(0.3, 0.5), (-0.5, 0.3), (0.9, 0.1)],
        ),
        ("axis_rev_circle", axis_rev_circle, unit_uv.clone()),
        ("axis_rev_rat", axis_rev_rat, unit_uv.clone()),
        ("rev_transposed", rev_transposed, unit_uv.clone()),
        ("ruled", ruled, vec![(0.1, 0.3), (0.4, 0.8)]),
        ("sum", sum, unit_uv.clone()),
        ("off_nurbs_poly", off_nurbs_poly, unit_uv.clone()),
        ("off_nurbs_rat_rev", off_nurbs_rat_rev, unit_uv.clone()),
        ("off_off_nurbs", off_off_nurbs, unit_uv.clone()),
        ("off_zero_nurbs", off_zero_nurbs, unit_uv.clone()),
        ("off_sweep", off_sweep, unit_uv.clone()),
        (
            "off_ext_subset",
            off_ext_subset,
            vec![(0.1, 0.3), (0.4, 0.9)],
        ),
        ("off_rev", off_rev, unit_uv.clone()),
        ("off_ruled", off_ruled, vec![(0.1, 0.3), (0.4, 0.8)]),
        ("off_sum", off_sum, unit_uv.clone()),
        ("subset_off", subset_off, subset_uv.clone()),
        ("off_subset", off_subset, subset_uv),
        ("replica_sim", replica_sim, unit_uv.clone()),
        ("replica_shear", replica_shear, unit_uv.clone()),
        ("bounded", bounded, vec![(0.1, 0.3), (0.4, 0.9)]),
    ];
    (ir, cases)
}

#[test]
fn resolved_procedural_agrees_with_model_evaluator() {
    let (ir, cases) = build_all_constructions();
    for (label, id, samples) in &cases {
        assert_agrees(&ir, id, samples, label);
    }
}

#[test]
fn resolved_evaluator_uses_no_model_lookups_per_point() {
    let (ir, cases) = build_all_constructions();
    let owners = Owners::new(&ir);
    let empty = CadIr::empty();
    let empty_index = ModelIndex::new_model_only(&empty);
    let ctx = service_context();
    let pass = PassAllowance::new(1 << 20);
    let slice = pass.face_slice();
    let eval = Eval {
        ctx: &ctx,
        index: &empty_index,
        work: &slice,
    };
    for (label, id, samples) in &cases {
        let resolved = ResolvedProcedural::resolve(&owners.index, id).unwrap();
        let chart = ProceduralChart {
            surface: id,
            placement: Placement::identity(),
            periods: [None, None],
            seeds: [[0.0, 1.0]; 2],
            seed_counts: [4, 4],
            clamps: [None, None],
            linear_v: false,
            resolved: Some(std::sync::Arc::new(resolved)),
        };
        let &(u, v) = &samples[0];
        let got = chart.partials(&eval, u, v).expect(label);
        let want =
            model_surface_partials_by_id(EvaluationAdmission::Standard, &owners.index, id, u, v)
                .expect(label);
        assert_close_pt(got.point, want.point.get(), label);
    }
}

#[test]
fn linear_v_integrals_charge_one_sample_and_match_quadrature() {
    let mut ir = CadIr::empty();
    let poly = add_curve(
        &mut ir,
        "poly",
        CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(cubic_poly_curve())),
    );
    let sweep = add_proc_surface(
        &mut ir,
        "sweep",
        ProceduralSurfaceDefinition::LinearSweep(
            LinearSweepSurfaceConstruction::try_new(poly, Vector3::new(0.2, 0.1, 1.5)).unwrap(),
        ),
    );
    let owners = Owners::new(&ir);
    let resolved = ResolvedProcedural::resolve(&owners.index, &sweep).unwrap();
    let fast_chart = Chart::Procedural(ProceduralChart {
        surface: &sweep,
        placement: Placement::identity(),
        periods: [None, None],
        seeds: [[0.0, 1.0]; 2],
        seed_counts: [4, 4],
        clamps: [None, None],
        linear_v: true,
        resolved: Some(std::sync::Arc::new(resolved)),
    });
    let slow_chart = Chart::Procedural(ProceduralChart {
        surface: &sweep,
        placement: Placement::identity(),
        periods: [None, None],
        seeds: [[0.0, 1.0]; 2],
        seed_counts: [4, 4],
        clamps: [None, None],
        linear_v: false,
        resolved: None,
    });
    let ctx = service_context();
    let measure_area = |chart: &Chart<'_>| {
        let pass = PassAllowance::new(1 << 20);
        let slice = pass.face_slice();
        let initial = slice.remaining();
        let eval = Eval {
            ctx: &ctx,
            index: &owners.index,
            work: &slice,
        };
        let value =
            crate::area::inner_isoline_for_test(&eval, chart, 0.35, [0.2, 2.7], 5.0).unwrap();
        (value, initial - slice.remaining())
    };
    let (fast_area, fast_work) = measure_area(&fast_chart);
    let (slow_area, slow_work) = measure_area(&slow_chart);
    assert!(
        (fast_area - slow_area).abs() <= 1.0e-12 * slow_area.abs().max(1.0),
        "fast={fast_area} slow={slow_area}"
    );
    assert!(fast_work > 0);
    assert!(
        fast_work * 10 < slow_work,
        "expected >10x less work: fast={fast_work} slow={slow_work}"
    );

    let origin = Point3::new(0.5, -1.0, 0.3);
    let measure_flux = |chart: &Chart<'_>, orientation_only: bool| {
        let pass = PassAllowance::new(1 << 20);
        let slice = pass.face_slice();
        let initial = slice.remaining();
        let eval = Eval {
            ctx: &ctx,
            index: &owners.index,
            work: &slice,
        };
        let value = crate::flux::inner_flux_for_test(
            &eval,
            chart,
            0.35,
            [0.2, 2.7],
            origin,
            5.0,
            orientation_only,
        )
        .unwrap();
        (value, initial - slice.remaining())
    };
    let (fast_orient, fast_orient_work) = measure_flux(&fast_chart, true);
    let (slow_orient, slow_orient_work) = measure_flux(&slow_chart, true);
    for k in 0..4 {
        let scale = fast_orient[k].abs().max(slow_orient[k].abs()).max(1.0);
        assert!(
            (fast_orient[k] - slow_orient[k]).abs() <= 1.0e-12 * scale,
            "orient[{k}]: fast={} slow={}",
            fast_orient[k],
            slow_orient[k]
        );
    }
    assert!(fast_orient_work > 0);
    assert!(
        fast_orient_work * 10 < slow_orient_work,
        "expected >10x less orientation work: fast={fast_orient_work} slow={slow_orient_work}"
    );

    let (fast_solid, fast_solid_work) = measure_flux(&fast_chart, false);
    let (slow_solid, _) = measure_flux(&slow_chart, false);
    for k in 0..fast_solid.len() {
        let scale = fast_solid[k].abs().max(slow_solid[k].abs()).max(1.0);
        assert!(
            (fast_solid[k] - slow_solid[k]).abs() <= 1.0e-12 * scale,
            "solid[{k}]: fast={} slow={}",
            fast_solid[k],
            slow_solid[k]
        );
    }
    assert!(
        fast_solid_work > fast_orient_work * 5,
        "solid moments must stay on quadrature: solid={fast_solid_work} orient={fast_orient_work}"
    );
}

#[test]
fn nurbs_direct_offset_agrees_with_model_evaluator() {
    let mut ir = CadIr::empty();
    let poly_id = surface_id("nurbs_poly");
    ir.geometry.surfaces.push(Surface::new(
        poly_id.clone(),
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(bicubic_nurbs_surface(
            false, false,
        ))),
    ));
    let rat_rev_id = surface_id("nurbs_rat_rev");
    ir.geometry.surfaces.push(Surface::new(
        rat_rev_id.clone(),
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(bicubic_nurbs_surface(
            true, true,
        ))),
    ));
    let off_poly = add_proc_surface(
        &mut ir,
        "off_poly",
        ProceduralSurfaceDefinition::Offset(OffsetSurfaceConstruction::neutral(
            poly_id,
            real(0.35),
        )),
    );
    let off_off_rat_rev = {
        let mid = add_proc_surface(
            &mut ir,
            "mid_rat",
            ProceduralSurfaceDefinition::Offset(OffsetSurfaceConstruction::neutral(
                rat_rev_id,
                real(0.2),
            )),
        );
        add_proc_surface(
            &mut ir,
            "off_off_rat_rev",
            ProceduralSurfaceDefinition::Offset(OffsetSurfaceConstruction::neutral(
                mid,
                real(-0.05),
            )),
        )
    };
    let owners = Owners::new(&ir);
    let ctx = service_context();
    for id in [&off_poly, &off_off_rat_rev] {
        let surface = owners.surface(id.as_str()).unwrap();
        let carrier =
            crate::canonical::Carrier::resolve_in(&owners, surface, Placement::identity()).unwrap();
        let crate::canonical::Shape::Charted(chart) = carrier.shape else {
            panic!("expected charted offset");
        };
        let Chart::Nurbs(nurbs) = *chart else {
            panic!("expected NurbsChart for offset of solved NURBS");
        };
        assert!(nurbs.column_offset.is_some());
        for (u, v) in [(0.2, 0.3), (0.5, 0.6), (0.85, 0.15)] {
            let pass = PassAllowance::new(1 << 20);
            let slice = pass.face_slice();
            let initial = slice.remaining();
            let eval = Eval {
                ctx: &ctx,
                index: &owners.index,
                work: &slice,
            };
            let got = nurbs.evaluated_partials(&eval, u, v).unwrap();
            let want = model_surface_partials_by_id(
                EvaluationAdmission::Standard,
                &owners.index,
                id,
                u,
                v,
            )
            .unwrap();
            assert_close_pt(got.point, want.point.get(), "nurbs offset pt");
            assert_close_vec(got.du, want.du.get(), "nurbs offset du");
            assert_close_vec(got.dv, want.dv.get(), "nurbs offset dv");
            assert!(initial - slice.remaining() > 0);
        }
    }
}

#[test]
fn cyclic_offset_returns_none_without_panicking() {
    let mut ir = CadIr::empty();
    let a = surface_id("a");
    let b = surface_id("b");
    let pa = proc_surface_id("a");
    let pb = proc_surface_id("b");
    ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
        pa.clone(),
        ProceduralSurfaceDefinition::Offset(OffsetSurfaceConstruction::neutral(
            b.clone(),
            real(1.0),
        )),
        None,
    ));
    ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
        pb.clone(),
        ProceduralSurfaceDefinition::Offset(OffsetSurfaceConstruction::neutral(
            a.clone(),
            real(1.0),
        )),
        None,
    ));
    ir.geometry.surfaces.push(Surface::new(
        a.clone(),
        SurfaceGeometry::Procedural {
            construction: pa,
            cache: None,
        },
    ));
    ir.geometry.surfaces.push(Surface::new(
        b,
        SurfaceGeometry::Procedural {
            construction: pb,
            cache: None,
        },
    ));
    let owners = Owners::new(&ir);
    assert!(ResolvedProcedural::resolve(&owners.index, &a).is_none());
}

#[test]
fn refine_stops_immediately_when_normalized_step_clamps_to_boundary() {
    let mut builder = Builder::new();
    let floor = builder.plane([0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
    builder.face(&floor, Sense::Forward, &[], false);
    let ir = builder.finish(BodyKind::Sheet);
    let ctx = service_context();
    let owners = Owners::new(&ir);
    let pass = PassAllowance::new(1 << 16);
    let slice = pass.face_slice();
    let eval = Eval {
        ctx: &ctx,
        index: &owners.index,
        work: &slice,
    };
    let chart = Chart::Plane(PlaneChart {
        origin: Point3::new(0.0, 0.0, 0.0),
        eu: Vector3::new(1.0, 0.0, 0.0),
        ev: Vector3::new(0.0, 1.0, 0.0),
        h: 1.0,
    });
    let target = Point3::new(-5.0, 0.5, 1.0);
    let axes = [FootAxis::between([0.0, 1.0]); 2];
    for noise in [0.0, 1.0e-9] {
        let mut cache = RefineCache::default();
        let (uv, reached) = refine(&chart, &eval, target, [0.0, 0.5], axes, noise, &mut cache)
            .unwrap()
            .unwrap();
        assert_eq!(uv, [0.0, 0.5]);
        assert_eq!((reached.x, reached.y), (0.0, 0.5));
    }
}
