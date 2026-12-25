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
use cadmpeg_ir::ids::{CurveId, ProceduralSurfaceId};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::PositiveI64;
use cadmpeg_ir::topology::{BodyKind, Sense};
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

/// [`oblique_extrusion`] whose construction states a directrix interval, and
/// record U bounds or a reversal.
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
    // The directrix spline spans [0, 1].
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
