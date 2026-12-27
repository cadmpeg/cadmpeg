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
use cadmpeg_ir::scalar::{PositiveI64, PositiveLength};
use cadmpeg_ir::topology::{BodyKind, Edge, EdgeCarrier, EdgeEnds, Sense};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::units::FiniteVector3;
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
    ir.geometry.curves.push(Curve {
        id: curve.clone(),
        geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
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
        parameter_range: None,
        source_object: None,
    });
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
        ir.geometry.curves.push(Curve {
            id,
            geometry: CurveGeometry::Solved(clamped_quadratic_bspline(z)),
            parameter_range: None,
            source_object: None,
        });
    }
    ir.geometry.edges.push(Edge {
        id: bottom_edge,
        carrier: EdgeCarrier::new(Some(bottom_curve), Some([0.0, 3.0])).unwrap(),
        ends: Some(EdgeEnds::new(v_low.clone(), v_low)),
        tolerance: Some(PositiveLength::new(1.0e-7).unwrap()),
    });
    ir.geometry.edges.push(Edge {
        id: top_edge,
        carrier: EdgeCarrier::new(Some(top_curve), Some([0.0, 3.0])).unwrap(),
        ends: Some(EdgeEnds::new(v_high.clone(), v_high)),
        tolerance: Some(PositiveLength::new(1.0e-7).unwrap()),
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
