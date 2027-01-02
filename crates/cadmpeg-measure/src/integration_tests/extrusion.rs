// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::geometry::analytic::PlaneSurface;
use cadmpeg_ir::geometry::legacy_cache::{CacheContract, FitTolerance, LegacyCache};
use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsPoles3};
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::revision_forms::{
    RevisionCacheForm, RevisionSurfaceForm, RevisionSurfaceParameterization,
};
use cadmpeg_ir::geometry::surface_payloads::ExtrusionSurfaceConstruction;
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, ProceduralSurface, RecordBounds, SolvedCurveGeometry,
    SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::ids::{CurveId, EdgeId, ProceduralSurfaceId};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::FiniteVector3;
use cadmpeg_ir::scalar::{PositiveI64, PositiveLength};
use cadmpeg_ir::topology::{BodyKind, Edge, EdgeCarrier, EdgeEnds, Sense};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::CadIr;

use crate::select::Selection;
use crate::test_support::builders::{assert_measured, measure, Builder};

const BOX_TOLERANCE: f64 = 1.0e-8;

pub(super) fn oblique_extrusion(unknown_cache: bool) -> CadIr {
    let mut builder = Builder::new();
    let vertices = [
        [0.0, 0.0, 0.0],
        [2.0, 0.0, 0.0],
        [4.0, 6.0, 0.0],
        [2.0, 6.0, 0.0],
    ]
    .map(|point| builder.vertex(point));
    let ring = (0..4)
        .map(|i| {
            (
                builder.line(&vertices[i], &vertices[(i + 1) % 4]),
                Sense::Forward,
            )
        })
        .collect();
    let surface = builder.plane([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    builder.face(&surface, Sense::Forward, &[ring], true);
    let mut ir = builder.finish(BodyKind::Sheet);
    let curve = CurveId::mint("test:model:curve#extrusion-directrix").unwrap();
    let construction =
        ProceduralSurfaceId::mint("test:model:surface-construction#extrusion").unwrap();
    ir.geometry.curves.push(Curve::new(
        curve.clone(),
        CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
            NurbsCurve::new(
                1,
                vec![0.0, 0.0, 1.0, 1.0],
                NurbsPoles3::from_lanes(
                    vec![Point3::new(0.0, 0.0, 0.0), Point3::new(2.0, 0.0, 0.0)],
                    None,
                )
                .unwrap(),
                false,
            )
            .unwrap(),
        )),
    ));
    ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
        construction.clone(),
        ProceduralSurfaceDefinition::Extrusion(ExtrusionSurfaceConstruction::legacy(
            curve,
            None,
            FiniteVector3::new(Vector3::new(1.0, 3.0, 0.0)).unwrap(),
            None,
            None,
        )),
        None,
    ));
    ir.geometry
        .surfaces
        .iter_mut()
        .find(|item| item.id == surface)
        .unwrap()
        .geometry = SurfaceGeometry::Procedural {
        construction,
        cache: unknown_cache.then_some(SolvedSurfaceGeometry::Unknown { record: None }),
    };
    ir.finalize();
    ir
}

#[test]
fn an_oblique_bspline_extrusion_measures_a_face_with_3d_boundaries() {
    for unknown_cache in [false, true] {
        for placed in [false, true] {
            let mut ir = oblique_extrusion(unknown_cache);
            if placed {
                ir.geometry.bodies[0].transform = Some(
                    Transform::affine([
                        [-2.0, 0.0, 0.0, 10.0],
                        [0.0, 2.0, 0.0, -4.0],
                        [0.0, 0.0, 2.0, 3.0],
                    ])
                    .unwrap(),
                );
            }
            let report = measure(
                &ir,
                &Selection {
                    all_faces: true,
                    ..Selection::default()
                },
            );
            let [face] = report.faces().as_slice() else {
                panic!("one face")
            };
            let expected_area = if placed { 48.0 } else { 12.0 };
            assert_measured(face.measures().area(), expected_area, expected_area);
            let bbox = face
                .measures()
                .bbox()
                .measured()
                .expect("bounded face")
                .value();
            for (actual, expected) in bbox
                .min
                .coordinates()
                .into_iter()
                .chain(bbox.max.coordinates())
                .zip(if placed {
                    [2.0, -4.0, 3.0, 10.0, 8.0, 3.0]
                } else {
                    [0.0, 0.0, 0.0, 4.0, 6.0, 0.0]
                })
            {
                assert!((actual.get() - expected).abs() < BOX_TOLERANCE);
            }
        }
    }
}

fn mapped_extrusion(interval: [f64; 2], bounds: Option<[f64; 2]>, reversed: bool) -> CadIr {
    let mut ir = oblique_extrusion(false);
    let stored = &ir.geometry.procedural_surfaces[0];
    let ProceduralSurfaceDefinition::Extrusion(extrusion) = stored.definition() else {
        panic!("extrusion")
    };
    let form = reversed.then(|| RevisionSurfaceForm {
        revision: PositiveI64::new(1).unwrap(),
        support_bounds: [None; 4],
        reference_endpoints: [None; 2],
        second_endpoints: [None; 2],
        flags: vec![true],
        cache: RevisionCacheForm::Parameterization(RevisionSurfaceParameterization::default()),
        discontinuities: Default::default(),
        tail_flag: false,
        trailing_flags: Vec::new(),
    });
    let mapped = ProceduralSurface::new(
        stored.id.clone(),
        ProceduralSurfaceDefinition::Extrusion(
            ExtrusionSurfaceConstruction::try_new(
                extrusion.directrix().clone(),
                Some(interval),
                extrusion.direction().get(),
                Some(Point3::new(0.0, 0.0, 0.0)),
                CacheContract::from_form(form),
            )
            .unwrap(),
        ),
        bounds.map(|[start, end]| {
            RecordBounds::try_from([Some(start), Some(end), None, None]).unwrap()
        }),
    );
    ir.geometry.procedural_surfaces[0] = mapped;
    ir.finalize();
    ir
}

#[test]
fn an_extrusion_with_a_mapped_directrix_parameter_measures_its_face() {
    for (interval, bounds, reversed) in [
        ([0.0, 1.0], None, false),
        ([0.0, 1.0], Some([3.0, 7.0]), false),
        ([-1.0, 0.0], None, true),
    ] {
        let ir = mapped_extrusion(interval, bounds, reversed);
        let report = measure(
            &ir,
            &Selection {
                all_faces: true,
                ..Selection::default()
            },
        );
        let [face] = report.faces().as_slice() else {
            panic!("one face")
        };
        assert_measured(face.measures().area(), 12.0, 12.0);
    }
}

#[test]
fn a_mapped_extrusion_with_a_solved_cache_is_measured_on_the_cache() {
    let mut ir = mapped_extrusion([0.0, 1.0], None, false);
    let ProceduralSurfaceDefinition::Extrusion(extrusion) =
        ir.geometry.procedural_surfaces[0].definition()
    else {
        panic!("extrusion")
    };
    let cached = ExtrusionSurfaceConstruction::legacy(
        extrusion.directrix().clone(),
        extrusion.parameter_interval(),
        *extrusion.direction(),
        extrusion.native_position(),
        Some(LegacyCache::new(FitTolerance::ZERO)),
    );
    let id = ir.geometry.procedural_surfaces[0].id.clone();
    ir.geometry.procedural_surfaces[0] =
        ProceduralSurface::new(id, ProceduralSurfaceDefinition::Extrusion(cached), None);
    let plane = PlaneSurface::try_new(
        Point3::new(0.0, 0.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
    )
    .unwrap();
    for surface in &mut ir.geometry.surfaces {
        if let SurfaceGeometry::Procedural { cache, .. } = &mut surface.geometry {
            *cache = Some(SolvedSurfaceGeometry::Plane(plane));
        }
    }
    ir.finalize();
    let report = measure(
        &ir,
        &Selection {
            all_faces: true,
            ..Selection::default()
        },
    );
    let [face] = report.faces().as_slice() else {
        panic!("one face")
    };
    assert_eq!(*face.carrier().chain(), ["procedural", "cache:plane"]);
    assert_measured(face.measures().area(), 12.0, 12.0);
}

#[test]
fn an_extrusion_whose_interval_leaves_its_directrix_stays_unavailable() {
    let ir = mapped_extrusion([0.0, 2.0], None, false);
    let report = measure(
        &ir,
        &Selection {
            all_faces: true,
            ..Selection::default()
        },
    );
    let [face] = report.faces().as_slice() else {
        panic!("one face")
    };
    assert!(face.measures().area().measured().is_none());
}

fn quadratic_bezier_arc_length(q0: [f64; 2], q1: [f64; 2], q2: [f64; 2]) -> f64 {
    let v0 = [2.0 * (q1[0] - q0[0]), 2.0 * (q1[1] - q0[1])];
    let accel = [
        2.0 * (q0[0] - 2.0 * q1[0] + q2[0]),
        2.0 * (q0[1] - 2.0 * q1[1] + q2[1]),
    ];
    let a = accel[0] * accel[0] + accel[1] * accel[1];
    let b = 2.0 * (accel[0] * v0[0] + accel[1] * v0[1]);
    let c = v0[0] * v0[0] + v0[1] * v0[1];
    let sqrt_a = a.sqrt();
    let antideriv = |t: f64| {
        let q = (a * t * t + b * t + c).sqrt();
        let lin = 2.0 * a * t + b;
        (lin / (4.0 * a)) * q
            + ((4.0 * a * c - b * b) / (8.0 * a * sqrt_a)) * (2.0 * sqrt_a * q + lin).ln()
    };
    antideriv(1.0) - antideriv(0.0)
}

fn clamped_quadratic_bspline(z: f64) -> SolvedCurveGeometry {
    SolvedCurveGeometry::Nurbs(
        NurbsCurve::new(
            2,
            vec![0.0, 0.0, 0.0, 1.0, 2.0, 3.0, 3.0, 3.0],
            NurbsPoles3::from_lanes(
                vec![
                    Point3::new(-10.0, -10.0, z),
                    Point3::new(10.0, -10.0, z),
                    Point3::new(10.0, 10.0, z),
                    Point3::new(-10.0, 10.0, z),
                    Point3::new(-10.0, -10.0, z),
                ],
                None,
            )
            .unwrap(),
            false,
        )
        .unwrap(),
    )
}

#[test]
fn a_clamped_quadratic_bspline_pad_matches_closed_form_volume_area_and_moments() {
    // Regression test for issue #4823: the clamped degree-2 B-spline with poles
    // (-10,-10), (10,-10), (10,10), (-10,10), (-10,-10) and knots [0,0,0,1,2,3,3,3]
    // splits via Boehm knot insertion at t=1 and t=2 into three quadratic Bezier spans:
    //   [0,1]: (-10,-10), (10,-10), (10,0)   (triangle area 100, cut 100/3)
    //   [1,2]: (10,0),    (10,10),  (0,10)   (triangle area 50,  cut 50/3)
    //   [2,3]: (0,10),    (-10,10), (-10,-10)(triangle area 100, cut 100/3)
    // Exact 2D area is 400 - 250/3 = 950/3 mm^2; extruded by h = 5 mm gives:
    //   volume   = 4750/3 mm^3
    //   centroid = (-4/19, -4/19, 5/2) mm
    //   central second moments: xx = yy = 16644500/399, zz = 59375/18, xy = 180750/19 mm^5
    let height = 5.0;
    let profile_area = 950.0 / 3.0;
    let perimeter = quadratic_bezier_arc_length([-10.0, -10.0], [10.0, -10.0], [10.0, 0.0])
        + quadratic_bezier_arc_length([10.0, 0.0], [10.0, 10.0], [0.0, 10.0])
        + quadratic_bezier_arc_length([0.0, 10.0], [-10.0, 10.0], [-10.0, -10.0]);
    let expected_volume = height * profile_area;
    let expected_area = 2.0 * profile_area + height * perimeter;
    let expected_centroid = [-4.0 / 19.0, -4.0 / 19.0, height / 2.0];
    let expected_xx = 16_644_500.0 / 399.0;
    let expected_zz = 59_375.0 / 18.0;
    let expected_xy = 180_750.0 / 19.0;

    let mut builder = Builder::new();
    let v_low = builder.vertex([-10.0, -10.0, 0.0]);
    let v_high = builder.vertex([-10.0, -10.0, height]);
    let seam = builder.line(&v_low, &v_high);
    let side_surface = builder.plane([0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let bottom_edge = EdgeId::mint("test:model:edge#bspline-bottom").unwrap();
    let top_edge = EdgeId::mint("test:model:edge#bspline-top").unwrap();
    let side_face = builder.face(
        &side_surface,
        Sense::Reversed,
        &[vec![
            (top_edge.clone(), Sense::Reversed),
            (seam.clone(), Sense::Reversed),
            (bottom_edge.clone(), Sense::Forward),
            (seam, Sense::Forward),
        ]],
        false,
    );
    builder.line_pcurve(&side_face, [0, 0], [0.0, -height], [1.0, 0.0], [3.0, 0.0]);
    builder.line_pcurve(&side_face, [0, 1], [0.0, 0.0], [0.0, -1.0], [height, 0.0]);
    builder.line_pcurve(&side_face, [0, 2], [0.0, 0.0], [1.0, 0.0], [0.0, 3.0]);
    builder.line_pcurve(&side_face, [0, 3], [3.0, 0.0], [0.0, -1.0], [0.0, height]);

    let floor = builder.plane([0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    builder.face(
        &floor,
        Sense::Reversed,
        &[vec![(bottom_edge.clone(), Sense::Reversed)]],
        true,
    );
    let roof = builder.plane([0.0, 0.0, height], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    builder.face(
        &roof,
        Sense::Forward,
        &[vec![(top_edge.clone(), Sense::Forward)]],
        true,
    );
    let mut ir = builder.finish(BodyKind::Solid);

    let bottom_curve = CurveId::mint("test:model:curve#bspline-bottom").unwrap();
    let top_curve = CurveId::mint("test:model:curve#bspline-top").unwrap();
    let directrix = CurveId::mint("test:model:curve#bspline-directrix").unwrap();
    let construction =
        ProceduralSurfaceId::mint("test:model:surface-construction#bspline-extrusion").unwrap();
    for (id, z) in [
        (bottom_curve.clone(), 0.0),
        (top_curve.clone(), height),
        (directrix.clone(), 0.0),
    ] {
        ir.geometry.curves.push(Curve::new(
            id,
            CurveGeometry::Solved(clamped_quadratic_bspline(z)),
        ));
    }
    ir.geometry.edges.push(Edge {
        ends: Some(EdgeEnds::new(v_low.clone(), v_low)),
        tolerance: Some(PositiveLength::new(1.0e-7).unwrap()),
        ..Edge::new(
            bottom_edge,
            EdgeCarrier::new(Some(bottom_curve), Some([0.0, 3.0])).unwrap(),
        )
    });
    ir.geometry.edges.push(Edge {
        ends: Some(EdgeEnds::new(v_high.clone(), v_high)),
        tolerance: Some(PositiveLength::new(1.0e-7).unwrap()),
        ..Edge::new(
            top_edge,
            EdgeCarrier::new(Some(top_curve), Some([0.0, 3.0])).unwrap(),
        )
    });
    ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
        construction.clone(),
        ProceduralSurfaceDefinition::Extrusion(ExtrusionSurfaceConstruction::legacy(
            directrix,
            None,
            FiniteVector3::new(Vector3::new(0.0, 0.0, -1.0)).unwrap(),
            None,
            None,
        )),
        None,
    ));
    ir.geometry
        .surfaces
        .iter_mut()
        .find(|item| item.id == side_surface)
        .unwrap()
        .geometry = SurfaceGeometry::Procedural {
        construction,
        cache: None,
    };
    ir.finalize();

    let report = measure(&ir, &Selection::default());
    let [body] = report.bodies().as_slice() else {
        panic!("one body");
    };
    assert_eq!(*body.orientation().consistent(), Some(true));
    assert!(*body.shells()[0].closed());

    let volume = body.volume().as_ref().expect("volume");
    let area = body.area().as_ref().expect("area");
    assert_measured(volume, expected_volume, expected_volume);
    assert_measured(area, expected_area, expected_area);

    let volume_measured = volume.measured().expect("measured volume");
    let volume_err = (volume_measured.value().value.get() - expected_volume).abs();
    assert!(
        volume_err <= volume_measured.numeric_error().get()
            && volume_err <= volume_measured.model_uncertainty().get(),
        "volume error {volume_err} exceeded numeric_error {} or model_uncertainty {}",
        volume_measured.numeric_error().get(),
        volume_measured.model_uncertainty().get()
    );

    let centroid = body
        .centroid()
        .as_ref()
        .expect("centroid")
        .measured()
        .expect("measured centroid");
    let point = centroid.value().value.get();
    for (actual, expected) in [point.x, point.y, point.z]
        .into_iter()
        .zip(expected_centroid)
    {
        assert!(
            (actual - expected).abs() <= centroid.numeric_error().get() + 1.0e-8,
            "centroid {actual} vs {expected}"
        );
    }

    let moments = body
        .second_moments()
        .as_ref()
        .expect("second moments")
        .measured()
        .expect("measured second moments");
    let expected_moments = [expected_xx, expected_xx, expected_zz, expected_xy, 0.0, 0.0];
    for (actual, expected) in moments
        .value()
        .value
        .entries()
        .into_iter()
        .zip(expected_moments)
    {
        assert!(
            (actual - expected).abs() <= moments.numeric_error().get() + 1.0e-5,
            "moment {actual} vs {expected}"
        );
    }
}

#[derive(Clone, Copy)]
enum SweepKind {
    NeutralExtrusion,
    LinearSweep,
    MappedExtrusion,
}

fn swept_bspline_pad(kind: SweepKind, shear: [f64; 2], height: f64, reversed: bool) -> CadIr {
    use cadmpeg_ir::geometry::surface_payloads::LinearSweepSurfaceConstruction;

    let [sx, sy] = shear;
    let dx = -sx * height;
    let dy = -sy * height;
    let (u0, u1) = match kind {
        SweepKind::MappedExtrusion => (3.0, 7.0),
        SweepKind::NeutralExtrusion | SweepKind::LinearSweep => (0.0, 3.0),
    };
    let (pu0, pu1) = if reversed { (u1, u0) } else { (u0, u1) };
    let mut builder = Builder::new();
    let v_low = builder.vertex([-10.0, -10.0, 0.0]);
    let v_high = builder.vertex([-10.0 + dx, -10.0 + dy, height]);
    let seam = builder.line(&v_low, &v_high);
    let side_surface = builder.plane([0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let bottom_edge = EdgeId::mint("test:model:edge#bspline-bottom").unwrap();
    let top_edge = EdgeId::mint("test:model:edge#bspline-top").unwrap();
    let side_face = builder.face(
        &side_surface,
        if reversed {
            Sense::Forward
        } else {
            Sense::Reversed
        },
        &[vec![
            (top_edge.clone(), Sense::Reversed),
            (seam.clone(), Sense::Reversed),
            (bottom_edge.clone(), Sense::Forward),
            (seam, Sense::Forward),
        ]],
        false,
    );
    let u_len = pu1 - pu0;
    let u_dir = if reversed { -1.0 } else { 1.0 };
    builder.line_pcurve(
        &side_face,
        [0, 0],
        [pu0, -height],
        [u_dir, 0.0],
        [u_len.abs(), 0.0],
    );
    builder.line_pcurve(&side_face, [0, 1], [pu0, 0.0], [0.0, -1.0], [height, 0.0]);
    builder.line_pcurve(
        &side_face,
        [0, 2],
        [pu0, 0.0],
        [u_dir, 0.0],
        [0.0, u_len.abs()],
    );
    builder.line_pcurve(&side_face, [0, 3], [pu1, 0.0], [0.0, -1.0], [0.0, height]);

    let floor = builder.plane([0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    builder.face(
        &floor,
        Sense::Reversed,
        &[vec![(bottom_edge.clone(), Sense::Reversed)]],
        true,
    );
    let roof = builder.plane([dx, dy, height], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    builder.face(
        &roof,
        Sense::Forward,
        &[vec![(top_edge.clone(), Sense::Forward)]],
        true,
    );
    let mut ir = builder.finish(BodyKind::Solid);

    let bottom_curve = CurveId::mint("test:model:curve#bspline-bottom").unwrap();
    let top_curve = CurveId::mint("test:model:curve#bspline-top").unwrap();
    let directrix = CurveId::mint("test:model:curve#bspline-directrix").unwrap();
    let construction =
        ProceduralSurfaceId::mint("test:model:surface-construction#bspline-sweep").unwrap();
    let shifted_bspline = |ox: f64, oy: f64, oz: f64| {
        let knots = vec![0.0, 0.0, 0.0, 1.0, 2.0, 3.0, 3.0, 3.0];
        let poles = [
            [-10.0, -10.0],
            [10.0, -10.0],
            [10.0, 10.0],
            [-10.0, 10.0],
            [-10.0, -10.0],
        ]
        .into_iter()
        .map(|[x, y]| Point3::new(x + ox, y + oy, oz))
        .collect();
        SolvedCurveGeometry::Nurbs(
            NurbsCurve::new(
                2,
                knots,
                NurbsPoles3::from_lanes(poles, None).unwrap(),
                false,
            )
            .unwrap(),
        )
    };
    for (id, shift) in [
        (bottom_curve.clone(), [0.0, 0.0, 0.0]),
        (top_curve.clone(), [dx, dy, height]),
        (directrix.clone(), [0.0, 0.0, 0.0]),
    ] {
        ir.geometry.curves.push(Curve::new(
            id,
            CurveGeometry::Solved(shifted_bspline(shift[0], shift[1], shift[2])),
        ));
    }
    ir.geometry.edges.push(Edge {
        ends: Some(EdgeEnds::new(v_low.clone(), v_low)),
        tolerance: Some(PositiveLength::new(1.0e-7).unwrap()),
        ..Edge::new(
            bottom_edge,
            EdgeCarrier::new(Some(bottom_curve), Some([0.0, 3.0])).unwrap(),
        )
    });
    ir.geometry.edges.push(Edge {
        ends: Some(EdgeEnds::new(v_high.clone(), v_high)),
        tolerance: Some(PositiveLength::new(1.0e-7).unwrap()),
        ..Edge::new(
            top_edge,
            EdgeCarrier::new(Some(top_curve), Some([0.0, 3.0])).unwrap(),
        )
    });
    let direction = Vector3::new(sx, sy, -1.0);
    let (definition, bounds) = match kind {
        SweepKind::NeutralExtrusion => (
            ProceduralSurfaceDefinition::Extrusion(ExtrusionSurfaceConstruction::legacy(
                directrix,
                None,
                FiniteVector3::new(direction).unwrap(),
                None,
                None,
            )),
            None,
        ),
        SweepKind::LinearSweep => (
            ProceduralSurfaceDefinition::LinearSweep(
                LinearSweepSurfaceConstruction::try_new(directrix, direction).unwrap(),
            ),
            None,
        ),
        SweepKind::MappedExtrusion => {
            let form = reversed.then(|| RevisionSurfaceForm {
                revision: PositiveI64::new(1).unwrap(),
                support_bounds: [None; 4],
                reference_endpoints: [None; 2],
                second_endpoints: [None; 2],
                flags: vec![true],
                cache: RevisionCacheForm::Parameterization(
                    RevisionSurfaceParameterization::default(),
                ),
                discontinuities: Default::default(),
                tail_flag: false,
                trailing_flags: Vec::new(),
            });
            let (interval, bounds) = if reversed {
                ([-3.0, 0.0], None)
            } else {
                ([0.0, 3.0], Some([3.0, 7.0]))
            };
            (
                ProceduralSurfaceDefinition::Extrusion(
                    ExtrusionSurfaceConstruction::try_new(
                        directrix,
                        Some(interval),
                        direction,
                        Some(Point3::new(0.0, 0.0, 0.0)),
                        CacheContract::from_form(form),
                    )
                    .unwrap(),
                ),
                bounds.map(|[start, end]| {
                    RecordBounds::try_from([Some(start), Some(end), None, None]).unwrap()
                }),
            )
        }
    };
    ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
        construction.clone(),
        definition,
        bounds,
    ));
    ir.geometry
        .surfaces
        .iter_mut()
        .find(|item| item.id == side_surface)
        .unwrap()
        .geometry = SurfaceGeometry::Procedural {
        construction,
        cache: None,
    };
    ir.finalize();
    ir
}

#[test]
fn swept_oblique_bspline_solids_match_closed_form_volume_centroid_and_inertia() {
    let height = 5.0;
    let profile_area = 950.0 / 3.0;
    let expected_volume = height * profile_area;
    let i_uu = 16_644_500.0 / 399.0 / height;
    let i_ww = i_uu;
    let i_uw = 180_750.0 / 19.0 / height;
    let v_h2_12 = 59_375.0 / 18.0;

    for (kind, shear, reversed) in [
        (SweepKind::NeutralExtrusion, [0.4, -0.2], false),
        (SweepKind::LinearSweep, [0.4, -0.2], false),
        (SweepKind::MappedExtrusion, [0.4, -0.2], false),
    ] {
        let [sx, sy] = shear;
        let ir = swept_bspline_pad(kind, shear, height, reversed);
        let report = measure(&ir, &Selection::default());
        let [body] = report.bodies().as_slice() else {
            panic!("one body");
        };
        assert_eq!(*body.orientation().consistent(), Some(true));
        assert!(*body.shells()[0].closed());

        let volume = body.volume().as_ref().expect("volume");
        assert_measured(volume, expected_volume, expected_volume);

        let expected_centroid = [
            -4.0 / 19.0 - sx * height / 2.0,
            -4.0 / 19.0 - sy * height / 2.0,
            height / 2.0,
        ];
        let centroid = body
            .centroid()
            .as_ref()
            .expect("centroid")
            .measured()
            .expect("measured centroid");
        let point = centroid.value().value.get();
        for (actual, expected) in [point.x, point.y, point.z]
            .into_iter()
            .zip(expected_centroid)
        {
            assert!(
                (actual - expected).abs() <= centroid.numeric_error().get() + 1.0e-8,
                "centroid {actual} vs {expected}"
            );
        }

        let expected_moments = [
            height * i_uu + sx * sx * v_h2_12,
            height * i_ww + sy * sy * v_h2_12,
            v_h2_12,
            height * i_uw + sx * sy * v_h2_12,
            -sy * v_h2_12,
            -sx * v_h2_12,
        ];
        let moments = body
            .second_moments()
            .as_ref()
            .expect("second moments")
            .measured()
            .expect("measured second moments");
        for (actual, expected) in moments
            .value()
            .value
            .entries()
            .into_iter()
            .zip(expected_moments)
        {
            assert!(
                (actual - expected).abs() <= moments.numeric_error().get() + 1.0e-5,
                "moment {actual} vs {expected}"
            );
        }
    }
}

#[test]
fn swept_chart_matches_model_evaluator_and_clears_for_offsets() {
    use crate::budget::PassAllowance;
    use crate::cached_values::Placement;
    use crate::canonical::surface::Chart;
    use crate::canonical::Carrier;
    use crate::context::Eval;
    use crate::owners::Owners;
    use crate::test_support::builders::service_context;
    use cadmpeg_ir::geometry::surface_payloads::OffsetSurfaceConstruction;
    use cadmpeg_ir::geometry::Surface;
    use cadmpeg_ir::ids::SurfaceId;
    use cadmpeg_ir::scalar::FiniteReal;

    let placement_transform = Transform::affine([
        [-2.0, 0.3, 0.0, 10.0],
        [0.0, 1.5, -0.2, -4.0],
        [0.1, 0.0, 2.0, 3.0],
    ])
    .unwrap();
    let placement = Placement::of(placement_transform).unwrap();

    for (kind, reversed, samples) in [
        (SweepKind::NeutralExtrusion, false, [0.25, 1.5, 2.75]),
        (SweepKind::LinearSweep, false, [0.25, 1.5, 2.75]),
        (SweepKind::MappedExtrusion, false, [3.2, 5.0, 6.8]),
        (SweepKind::MappedExtrusion, true, [-2.8, -1.5, -0.2]),
    ] {
        let ir = swept_bspline_pad(kind, [0.4, -0.2], 5.0, reversed);
        let owners = Owners::new(&ir);
        let side_surface = owners
            .surface(ir.geometry.faces[0].surface.as_str())
            .unwrap();
        let carrier = Carrier::resolve_in(&owners, side_surface, placement).unwrap();
        let Chart::Procedural(chart) = carrier.chart().unwrap() else {
            panic!("procedural chart");
        };
        assert!(chart.sweep.is_some(), "expected resolved sweep evaluator");
        let ctx = service_context();
        let pass = PassAllowance::new(1 << 24);
        let slice = pass.face_slice();
        let eval = Eval {
            ctx: &ctx,
            index: &owners.index,
            work: &slice,
        };
        for u in samples {
            for v in [-4.5, -1.25, 0.0] {
                let got = chart.partials(&eval, u, v).unwrap();
                let expected = eval
                    .work
                    .evaluate(&ctx, |admission| {
                        cadmpeg_ir::eval::model_surface_partials_by_id(
                            admission,
                            &owners.index,
                            chart.surface,
                            u,
                            v,
                        )
                    })
                    .unwrap();
                let expected = placement.partials(expected.point, expected.du, expected.dv);
                assert!(got.point.distance(expected.point) <= 1.0e-12);
                assert!((got.du - expected.du).norm() <= 1.0e-12);
                assert!((got.dv - expected.dv).norm() <= 1.0e-12);
            }
        }
        if let Some([low, high]) = chart.clamps[0] {
            let outside = low - 1.0;
            assert!(chart.swept(&eval, outside, -1.0).unwrap().is_none());
            assert!(chart.swept(&eval, high + 1.0, -1.0).unwrap().is_none());
        }
    }

    let mut ir = swept_bspline_pad(SweepKind::NeutralExtrusion, [0.4, -0.2], 5.0, false);
    let support_surface = ir.geometry.faces[0].surface.clone();
    let offset_surface = SurfaceId::mint("test:model:surface#offset-sweep").unwrap();
    let offset_construction =
        ProceduralSurfaceId::mint("test:model:surface-construction#offset-sweep").unwrap();
    ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
        offset_construction.clone(),
        ProceduralSurfaceDefinition::Offset(OffsetSurfaceConstruction::neutral(
            support_surface,
            FiniteReal::new(2.0).unwrap(),
        )),
        None,
    ));
    ir.geometry.surfaces.push(Surface::new(
        offset_surface.clone(),
        SurfaceGeometry::Procedural {
            construction: offset_construction,
            cache: None,
        },
    ));
    ir.finalize();
    let owners = Owners::new(&ir);
    let surface = owners.surface(offset_surface.as_str()).unwrap();
    let carrier = Carrier::resolve_in(&owners, surface, Placement::identity()).unwrap();
    let Chart::Procedural(chart) = carrier.chart().unwrap() else {
        panic!("procedural offset chart");
    };
    assert!(
        chart.sweep.is_none(),
        "offset of a sweep must not reuse the un-offset sweep evaluator"
    );
}

#[test]
fn sweep_orientation_charges_one_eval_along_v_while_moments_use_quadrature() {
    use crate::boundary::piece::Piece;
    use crate::boundary::{LoopKind, ResolvedLoop};
    use crate::budget::PassAllowance;
    use crate::cached_values::Placement;
    use crate::canonical::Carrier;
    use crate::context::Eval;
    use crate::flux::{FluxFrame, MEASURE_COMPONENTS, ORIENTATION_COMPONENTS};
    use crate::owners::Owners;
    use crate::test_support::builders::service_context;

    let ir = swept_bspline_pad(SweepKind::NeutralExtrusion, [0.4, -0.2], 5.0, false);
    let owners = Owners::new(&ir);
    let surface = owners
        .surface(ir.geometry.faces[0].surface.as_str())
        .unwrap();
    let carrier = Carrier::resolve_in(&owners, surface, Placement::identity()).unwrap();
    let chart = carrier.chart().unwrap();
    let corners = [[0.2, -4.0], [2.8, -4.0], [2.8, -0.5], [0.2, -0.5]];
    let resolved = ResolvedLoop {
        kind: LoopKind::Ring,
        pieces: (0..4)
            .map(|i| {
                Piece::segment(
                    corners[i],
                    corners[(i + 1) % 4],
                    Point3::new(0.0, 0.0, 0.0),
                    false,
                )
            })
            .collect(),
        net_shift: [0, 0],
        max_gap: 0.0,
        off_surface: 0.0,
        deviations: Vec::new(),
        directed: true,
        pcurve_order: Vec::new(),
    };
    let run = |active: [bool; 16]| {
        let ctx = service_context();
        let pass = PassAllowance::new(1 << 24);
        let slice = pass.face_slice();
        let eval = Eval {
            ctx: &ctx,
            index: &owners.index,
            work: &slice,
        };
        let frame = FluxFrame {
            chart,
            origin: Point3::new(0.0, 0.0, 0.0),
            scale: 20.0,
            reach: 20.0,
            active,
            exact_orientation: true,
            span_bases: None,
        };
        let flux = frame.loop_flux(&eval, &resolved, -4.0, None).unwrap();
        (flux, pass.used())
    };
    let (orient, orient_used) = run(ORIENTATION_COMPONENTS);
    let (full, full_used) = run(MEASURE_COMPONENTS);
    assert!(
        orient_used * 5 < full_used,
        "expected orientation shortcut to charge far less work than moment quadrature: {orient_used} vs {full_used}"
    );
    assert!((orient.volume() - full.volume()).abs() <= 1.0e-11 * full.volume().abs().max(1.0));
    for axis in 0..3 {
        assert!(
            (orient.closure()[axis] - full.closure()[axis]).abs()
                <= 1.0e-11 * full.closure()[axis].abs().max(1.0)
        );
    }
}

#[test]
fn mapped_extrusion_at_large_carrier_offset_preserves_short_span_and_tangent() {
    use crate::budget::PassAllowance;
    use crate::cached_values::Placement;
    use crate::canonical::surface::Chart;
    use crate::canonical::Carrier;
    use crate::context::Eval;
    use crate::owners::Owners;
    use crate::test_support::builders::service_context;

    let mut ir = oblique_extrusion(false);
    let directrix_id = match ir.geometry.procedural_surfaces[0].definition() {
        ProceduralSurfaceDefinition::Extrusion(extrusion) => extrusion.directrix().clone(),
        _ => panic!("extrusion"),
    };
    let short_span = 1.0e-4;
    ir.geometry
        .curves
        .iter_mut()
        .find(|curve| curve.id == directrix_id)
        .unwrap()
        .geometry = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
        NurbsCurve::new(
            2,
            vec![0.0, 0.0, 0.0, 0.5, 0.5 + short_span, 1.0, 1.0, 1.0],
            NurbsPoles3::from_lanes(
                vec![
                    Point3::new(0.0, 0.0, 0.0),
                    Point3::new(1.0, 0.5, 0.0),
                    Point3::new(2.0, 0.2, 0.5),
                    Point3::new(3.0, 1.0, 0.2),
                    Point3::new(4.0, 0.0, 0.0),
                ],
                None,
            )
            .unwrap(),
            false,
        )
        .unwrap(),
    ));
    let stored = &ir.geometry.procedural_surfaces[0];
    let ProceduralSurfaceDefinition::Extrusion(extrusion) = stored.definition() else {
        panic!("extrusion");
    };
    let carrier_start = 1.0e6;
    let carrier_width = 1.0e-3;
    let mapped = ProceduralSurface::new(
        stored.id.clone(),
        ProceduralSurfaceDefinition::Extrusion(
            ExtrusionSurfaceConstruction::try_new(
                directrix_id,
                Some([0.0, 1.0]),
                extrusion.direction().get(),
                Some(Point3::new(0.0, 0.0, 0.0)),
                None,
            )
            .unwrap(),
        ),
        Some(
            RecordBounds::try_from([
                Some(carrier_start),
                Some(carrier_start + carrier_width),
                None,
                None,
            ])
            .unwrap(),
        ),
    );
    ir.geometry.procedural_surfaces[0] = mapped;
    ir.finalize();

    let owners = Owners::new(&ir);
    let side_surface = owners
        .surface(ir.geometry.faces[0].surface.as_str())
        .unwrap();
    let carrier = Carrier::resolve_in(&owners, side_surface, Placement::identity()).unwrap();
    let Chart::Procedural(chart) = carrier.chart().unwrap() else {
        panic!("procedural chart");
    };
    let sweep = chart.sweep.as_ref().expect("resolved sweep");
    assert!(sweep.map.is_some(), "expected affine directrix map");

    let ctx = service_context();
    let pass = PassAllowance::new(1 << 24);
    let slice = pass.face_slice();
    let eval = Eval {
        ctx: &ctx,
        index: &owners.index,
        work: &slice,
    };
    for frac in [0.1, 0.5 + 0.5 * short_span, 0.9] {
        let u = carrier_start + frac * carrier_width;
        let got = chart.partials(&eval, u, 2.0).unwrap();
        let expected = eval
            .work
            .evaluate(&ctx, |admission| {
                cadmpeg_ir::eval::model_surface_partials_by_id(
                    admission,
                    &owners.index,
                    chart.surface,
                    u,
                    2.0,
                )
            })
            .unwrap();
        let expected = Placement::identity().partials(expected.point, expected.du, expected.dv);
        assert!(
            got.point.distance(expected.point)
                <= 1.0e-12 * expected.point.distance(Point3::new(0.0, 0.0, 0.0)).max(1.0)
        );
        assert!(
            (got.du - expected.du).norm() <= 1.0e-12 * expected.du.norm().max(1.0),
            "du mismatch at frac={frac}: {:?} vs {:?}",
            got.du,
            expected.du
        );
        assert!((got.dv - expected.dv).norm() <= 1.0e-12 * expected.dv.norm().max(1.0));
    }
    assert!(chart
        .swept(&eval, carrier_start - 1.0, 0.0)
        .unwrap()
        .is_none());
    assert!(chart
        .swept(&eval, carrier_start + carrier_width + 1.0, 0.0)
        .unwrap()
        .is_none());
}

#[test]
fn sweep_orientation_avoids_sweep_cancellation_and_bounds_operand_error() {
    use crate::boundary::piece::Piece;
    use crate::boundary::{LoopKind, ResolvedLoop};
    use crate::budget::PassAllowance;
    use crate::cached_values::Placement;
    use crate::canonical::Carrier;
    use crate::context::Eval;
    use crate::flux::{FluxFrame, ORIENTATION_COMPONENTS};
    use crate::owners::Owners;
    use crate::test_support::builders::service_context;

    let shift = 1.0e8;
    let direction = Vector3::new(0.6, 0.0, 0.8);
    let mut ir = oblique_extrusion(false);
    let directrix_id = match ir.geometry.procedural_surfaces[0].definition() {
        ProceduralSurfaceDefinition::Extrusion(extrusion) => extrusion.directrix().clone(),
        _ => panic!("extrusion"),
    };
    ir.geometry
        .curves
        .iter_mut()
        .find(|curve| curve.id == directrix_id)
        .unwrap()
        .geometry = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
        NurbsCurve::new(
            1,
            vec![0.0, 0.0, 1.0, 1.0],
            NurbsPoles3::from_lanes(
                vec![
                    Point3::new(3.0 + shift * direction.x, 0.0, shift * direction.z),
                    Point3::new(3.0 + shift * direction.x, 1.0, shift * direction.z),
                ],
                None,
            )
            .unwrap(),
            false,
        )
        .unwrap(),
    ));
    let stored = &ir.geometry.procedural_surfaces[0];
    let ProceduralSurfaceDefinition::Extrusion(extrusion) = stored.definition() else {
        panic!("extrusion");
    };
    let updated = ProceduralSurface::new(
        stored.id.clone(),
        ProceduralSurfaceDefinition::Extrusion(ExtrusionSurfaceConstruction::legacy(
            extrusion.directrix().clone(),
            None,
            FiniteVector3::new(direction).unwrap(),
            None,
            None,
        )),
        None,
    );
    ir.geometry.procedural_surfaces[0] = updated;
    ir.finalize();

    let owners = Owners::new(&ir);
    let surface = owners
        .surface(ir.geometry.faces[0].surface.as_str())
        .unwrap();
    let carrier = Carrier::resolve_in(&owners, surface, Placement::identity()).unwrap();
    let chart = carrier.chart().unwrap();
    let corners = [
        [0.0, -shift],
        [1.0, -shift],
        [1.0, -shift + 2.0],
        [0.0, -shift + 2.0],
    ];
    let resolved = ResolvedLoop {
        kind: LoopKind::Ring,
        pieces: (0..4)
            .map(|i| {
                Piece::segment(
                    corners[i],
                    corners[(i + 1) % 4],
                    Point3::new(0.0, 0.0, 0.0),
                    false,
                )
            })
            .collect(),
        net_shift: [0, 0],
        max_gap: 0.0,
        off_surface: 0.0,
        deviations: Vec::new(),
        directed: true,
        pcurve_order: Vec::new(),
    };
    let ctx = service_context();
    let pass = PassAllowance::new(1 << 24);
    let slice = pass.face_slice();
    let eval = Eval {
        ctx: &ctx,
        index: &owners.index,
        work: &slice,
    };
    let frame = FluxFrame {
        chart,
        origin: Point3::new(0.0, 0.0, 0.0),
        scale: 2.0,
        reach: 10.0,
        active: ORIENTATION_COMPONENTS,
        exact_orientation: true,
        span_bases: None,
    };
    let flux = frame.loop_flux(&eval, &resolved, -shift, None).unwrap();
    let expected_volume = 1.6;
    let expected_closure = [1.6, 0.0, -1.2];
    let volume_diff = (flux.volume() - expected_volume).abs();
    assert!(
        volume_diff <= flux.volume_error(),
        "volume diff {volume_diff} exceeded reported error {}",
        flux.volume_error()
    );
    assert!(
        flux.volume_error() >= 1.0e-7,
        "expected operand-magnitude error bound, got {}",
        flux.volume_error()
    );
    assert!(volume_diff <= 1.0e-6, "volume diff {volume_diff}");
    let closure_diff: f64 = (0..3)
        .map(|axis| (flux.closure()[axis] - expected_closure[axis]).abs())
        .sum();
    assert!(
        closure_diff <= flux.closure_error(),
        "closure diff {closure_diff} exceeded reported error {}",
        flux.closure_error()
    );
}

#[test]
fn swept_subset_directrix_matches_model_evaluator_at_interior_and_ends() {
    use crate::budget::PassAllowance;
    use crate::cached_values::Placement;
    use crate::canonical::surface::Chart;
    use crate::canonical::Carrier;
    use crate::context::Eval;
    use crate::owners::Owners;
    use crate::test_support::builders::service_context;
    use cadmpeg_ir::geometry::curve_payloads::SubsetCurveConstruction;
    use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
    use cadmpeg_ir::geometry::ProceduralCurve;
    use cadmpeg_ir::ids::ProceduralCurveId;

    let placement = Placement::of(
        Transform::affine([
            [-1.5, 0.25, 0.0, 4.0],
            [0.0, 2.0, -0.3, -2.0],
            [0.2, 0.0, 1.25, 1.0],
        ])
        .unwrap(),
    )
    .unwrap();

    let add_subset = |ir: &mut CadIr,
                      id_name: &str,
                      source: &CurveId,
                      range: [f64; 2],
                      sense: bool|
     -> CurveId {
        let curve_id = CurveId::mint(format!("test:model:curve#{id_name}")).unwrap();
        let proc_id = ProceduralCurveId::mint(format!("test:model:proc-curve#{id_name}")).unwrap();
        ir.geometry.curves.push(Curve::new(
            curve_id.clone(),
            CurveGeometry::Procedural {
                construction: proc_id.clone(),
                cache: None,
            },
        ));
        ir.geometry.procedural_curves.push(ProceduralCurve::new(
            proc_id,
            ProceduralCurveDefinition::Subset(
                SubsetCurveConstruction::try_new(source.clone(), range, sense, None).unwrap(),
            ),
        ));
        curve_id
    };

    let set_directrix = |ir: &mut CadIr, directrix: CurveId| {
        let construction = &mut ir.geometry.procedural_surfaces[0];
        let ProceduralSurfaceDefinition::Extrusion(ext) = construction.definition() else {
            panic!("expected extrusion");
        };
        let direction = *ext.direction();
        let parameter_interval = ext.parameter_interval();
        let replacement =
            ProceduralSurfaceDefinition::Extrusion(ExtrusionSurfaceConstruction::legacy(
                directrix,
                parameter_interval,
                direction,
                None,
                None,
            ));
        *construction = ProceduralSurface::new(
            construction.id.clone(),
            replacement,
            construction.record_bounds(),
        );
    };

    let check_case = |label: &str, ir: &CadIr, expected_domain: [f64; 2]| {
        let owners = Owners::new(ir);
        let side_surface = owners
            .surface(ir.geometry.faces[0].surface.as_str())
            .unwrap();
        let carrier = Carrier::resolve_in(&owners, side_surface, placement).unwrap();
        let Chart::Procedural(chart) = carrier.chart().unwrap() else {
            panic!("{label}: expected procedural chart");
        };
        assert!(chart.sweep.is_some(), "{label}: expected resolved sweep");
        let [low, high] = chart.clamps[0].expect("subset domain clamp");
        assert!(
            (low - expected_domain[0]).abs() <= 1.0e-12
                && (high - expected_domain[1]).abs() <= 1.0e-12,
            "{label}: domain [{low}, {high}] != {expected_domain:?}"
        );
        let ctx = service_context();
        let pass = PassAllowance::new(1 << 24);
        let slice = pass.face_slice();
        let eval = Eval {
            ctx: &ctx,
            index: &owners.index,
            work: &slice,
        };
        let mid = low + 0.5 * (high - low);
        let quarter = low + 0.25 * (high - low);
        for u in [low, quarter, mid, high] {
            for v in [-2.5, 0.0] {
                let got = chart
                    .swept(&eval, u, v)
                    .unwrap()
                    .unwrap_or_else(|| panic!("{label}: swept returned None at u={u}, v={v}"));
                let expected = eval
                    .work
                    .evaluate(&ctx, |admission| {
                        cadmpeg_ir::eval::model_surface_partials_by_id(
                            admission,
                            &owners.index,
                            chart.surface,
                            u,
                            v,
                        )
                    })
                    .unwrap_or_else(|err| {
                        panic!(
                            "{label}: model_surface_partials_by_id failed at u={u}, v={v}: {err:?}"
                        )
                    });
                let expected = placement.partials(expected.point, expected.du, expected.dv);
                assert!(
                    got.point.distance(expected.point) <= 1.0e-12,
                    "{label} point mismatch at u={u}, v={v}"
                );
                assert!(
                    (got.du - expected.du).norm() <= 1.0e-12,
                    "{label} du mismatch at u={u}, v={v}"
                );
                assert!(
                    (got.dv - expected.dv).norm() <= 1.0e-12,
                    "{label} dv mismatch at u={u}, v={v}"
                );
            }
        }
        for outside in [low - 1.0e-6, high + 1.0e-6] {
            assert!(
                chart.swept(&eval, outside, 0.0).unwrap().is_none(),
                "{label}: expected None outside domain at u={outside}"
            );
            let err = eval.work.evaluate(&ctx, |admission| {
                cadmpeg_ir::eval::model_surface_partials_by_id(
                    admission,
                    &owners.index,
                    chart.surface,
                    outside,
                    0.0,
                )
            });
            assert!(
                matches!(
                    err,
                    Err(crate::failure::MeasureFailure::Unavailable {
                        reason: crate::reason::UnavailableReason::EvaluationNoValue,
                        ..
                    })
                ),
                "{label}: expected EvaluationNoValue outside domain at u={outside}, got {err:?}"
            );
        }
    };

    let base_directrix = CurveId::mint("test:model:curve#bspline-directrix").unwrap();

    // Forward subset: [0.5, 2.5], sense = true -> u in [0.0, 2.0], leaf = 0.5 + u.
    let mut forward = swept_bspline_pad(SweepKind::NeutralExtrusion, [0.4, -0.2], 5.0, false);
    let forward_id = add_subset(&mut forward, "sub-fwd", &base_directrix, [0.5, 2.5], true);
    set_directrix(&mut forward, forward_id);
    check_case("forward", &forward, [0.0, 2.0]);

    // Reversed subset: [0.5, 2.5], sense = false -> u in [0.0, 2.0], leaf = 2.5 - u.
    let mut reversed = swept_bspline_pad(SweepKind::NeutralExtrusion, [0.4, -0.2], 5.0, false);
    let reversed_id = add_subset(&mut reversed, "sub-rev", &base_directrix, [0.5, 2.5], false);
    set_directrix(&mut reversed, reversed_id);
    check_case("reversed", &reversed, [0.0, 2.0]);

    // Nested subset falls back to the general evaluator (`sweep == None`).
    let mut nested = swept_bspline_pad(SweepKind::NeutralExtrusion, [0.4, -0.2], 5.0, false);
    let inner = add_subset(&mut nested, "sub-inner", &base_directrix, [0.2, 2.8], false);
    let outer = add_subset(&mut nested, "sub-outer", &inner, [0.4, 2.0], false);
    set_directrix(&mut nested, outer);
    let owners = Owners::new(&nested);
    let side_surface = owners
        .surface(nested.geometry.faces[0].surface.as_str())
        .unwrap();
    let carrier = Carrier::resolve_in(&owners, side_surface, placement).unwrap();
    let Chart::Procedural(chart) = carrier.chart().unwrap() else {
        panic!("nested: expected procedural chart");
    };
    assert!(chart.sweep.is_none(), "nested subset must not resolve");
    let ctx = service_context();
    let pass = PassAllowance::new(1 << 24);
    let slice = pass.face_slice();
    let eval = Eval {
        ctx: &ctx,
        index: &owners.index,
        work: &slice,
    };
    for u in [0.0, 0.8, 1.6] {
        let got = chart.partials(&eval, u, -1.0).unwrap();
        let expected = eval
            .work
            .evaluate(&ctx, |admission| {
                cadmpeg_ir::eval::model_surface_partials_by_id(
                    admission,
                    &owners.index,
                    chart.surface,
                    u,
                    -1.0,
                )
            })
            .unwrap();
        let expected = placement.partials(expected.point, expected.du, expected.dv);
        assert!(got.point.distance(expected.point) <= 1.0e-12);
        assert!((got.du - expected.du).norm() <= 1.0e-12);
        assert!((got.dv - expected.dv).norm() <= 1.0e-12);
    }

    // Mapped extrusion with parameter_interval over a subset does not resolve directly.
    let mut mapped_sub = swept_bspline_pad(SweepKind::NeutralExtrusion, [0.4, -0.2], 5.0, false);
    let mapped_sub_id = add_subset(
        &mut mapped_sub,
        "sub-mapped",
        &base_directrix,
        [0.5, 2.5],
        false,
    );
    let proc_id = mapped_sub.geometry.procedural_surfaces[0].id.clone();
    let direction = match mapped_sub.geometry.procedural_surfaces[0].definition() {
        ProceduralSurfaceDefinition::Extrusion(ext) => ext.direction().get(),
        _ => panic!("expected extrusion"),
    };
    let mapped_ext = ExtrusionSurfaceConstruction::try_new(
        mapped_sub_id,
        Some([0.0, 2.0]),
        direction,
        Some(Point3::new(0.0, 0.0, 0.0)),
        CacheContract::from_form(None),
    )
    .unwrap();
    mapped_sub.geometry.procedural_surfaces[0] = ProceduralSurface::new(
        proc_id,
        ProceduralSurfaceDefinition::Extrusion(mapped_ext),
        Some(RecordBounds::try_from([Some(3.0), Some(7.0), None, None]).unwrap()),
    );
    mapped_sub.finalize();
    let owners = Owners::new(&mapped_sub);
    let side_surface = owners
        .surface(mapped_sub.geometry.faces[0].surface.as_str())
        .unwrap();
    let carrier = Carrier::resolve_in(&owners, side_surface, placement).unwrap();
    assert!(
        !matches!(carrier.chart(), Ok(Chart::Procedural(chart)) if chart.sweep.is_some()),
        "mapped extrusion over subset must not resolve directly"
    );
    let ctx = service_context();
    let pass = PassAllowance::new(1 << 24);
    let slice = pass.face_slice();
    for u in [3.0, 5.0, 7.0] {
        let got = slice.evaluate(&ctx, |admission| {
            cadmpeg_ir::eval::model_surface_partials_by_id(
                admission,
                &owners.index,
                &side_surface.id,
                u,
                -1.0,
            )
        });
        assert!(got.is_ok(), "general evaluator failed at u={u}: {got:?}");
    }

    // Collinear subset keeps seeds and clamp untouched when sweep resolution is refused.
    let mut collinear = swept_bspline_pad(SweepKind::NeutralExtrusion, [0.0, 0.0], 5.0, false);
    let line_id = CurveId::mint("test:model:curve#collinear-line").unwrap();
    collinear.geometry.curves.push(Curve::new(
        line_id.clone(),
        CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
            NurbsCurve::new(
                1,
                vec![0.0, 0.0, 3.0, 3.0],
                NurbsPoles3::from_lanes(
                    vec![Point3::new(0.0, 0.0, 0.0), Point3::new(0.0, 0.0, 3.0)],
                    None,
                )
                .unwrap(),
                false,
            )
            .unwrap(),
        )),
    ));
    let collinear_sub = add_subset(&mut collinear, "sub-collinear", &line_id, [0.5, 2.5], true);
    set_directrix(&mut collinear, collinear_sub);
    let owners = Owners::new(&collinear);
    let side_surface = owners
        .surface(collinear.geometry.faces[0].surface.as_str())
        .unwrap();
    let carrier = Carrier::resolve_in(&owners, side_surface, placement).unwrap();
    let Chart::Procedural(chart) = carrier.chart().unwrap() else {
        panic!("collinear: expected procedural chart");
    };
    assert!(chart.sweep.is_none(), "collinear subset must not resolve");
    assert_eq!(chart.clamps[0], None);
    assert_eq!(chart.seeds[0], [0.0, 0.0]);
}
