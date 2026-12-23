// SPDX-License-Identifier: Apache-2.0
//! Unit tests of the generic projection helpers.

use cadmpeg_ir::geometry::analytic::PlaneSurface;
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, Surface, SurfaceGeometry};
use cadmpeg_ir::ids::SurfaceId;
use cadmpeg_ir::math::{Point3, Vector3};

mod mint;

mod emission;

mod derived;

mod intersection;

mod refined_chart;

mod charted_blend;

mod blend_levels;

mod pair_supports;

mod stored_spine_fit;

mod periodic_loop;

mod curve_orientation;
mod cylindrical_pcurve;
mod linear_sweep_patch;
mod revolved_circle;

/// The minted identity of the synthetic entity `name`.
fn key(name: &str) -> String {
    format!("test:model:entity#synthetic:{name}")
}

/// The plane through the origin with `normal` and the x axis as reference.
fn plane(name: &str, normal: Vector3) -> Surface {
    Surface {
        id: SurfaceId::mint(key(name)).unwrap(),
        source_object: None,
        geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
            PlaneSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                normal,
                Vector3::new(1.0, 0.0, 0.0),
            )
            .unwrap(),
        )),
    }
}

/// The identity profile of the derived-pass tests.
const DERIVED_PASS_PROFILE: crate::xt::identity::ParasolidIdentityProfile<'static> =
    crate::xt::identity::ParasolidIdentityProfile::new("nx");

/// A policy that mints each derived record from its composite key.
struct DerivedPassPolicy;

impl crate::xt::policy::EmittedProjectionHost for DerivedPassPolicy {
    fn profiles(&self) -> crate::xt::identity::XtProfiles<'_> {
        crate::xt::identity::XtProfiles::new(
            &DERIVED_PASS_PROFILE,
            &crate::xt::identity::ParasolidAnnotationProfile,
        )
    }

    fn identity_key(
        &self,
        _site: crate::xt::policy::XtProjectionSite,
        candidate: &crate::xt::policy::IdentityCandidate<'_>,
    ) -> crate::xt::policy::XtKeySources {
        if candidate.composite.is_some() {
            crate::xt::policy::XtKeySources::Composite
        } else {
            crate::xt::policy::XtKeySources::RecordAttr
        }
    }
}
mod edge_free;
mod numerical_range;
mod offset_support;
mod pruned_inverse;
mod spherical_meridian;
mod supports;

#[test]
fn numerical_followup_inverse_ambiguity_is_independent_of_parameter_units() {
    for domain in [1e-200, 1e-12, 1.0, 1e200] {
        assert!(matches!(
            super::unique_inverse_parameter(
                vec![(0.25 * domain, 0.), (0.75 * domain, 0.)],
                0.001,
                [0., domain]
            ),
            super::InverseResolution::Ambiguous
        ));
        assert!(matches!(
            super::unique_inverse_parameter(
                vec![(0.25 * domain, 0.), (0.25 * domain, 0.)],
                0.001,
                [0., domain]
            ),
            super::InverseResolution::Unique(_)
        ));
    }
}

fn with_test_context<T>(f: impl FnOnce(&cadmpeg_core::decode::DecodeContext<'_>) -> T) -> T {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service())
        .expect("test context");
    f(&ctx)
}

fn test_nurbs_curve(
    degree: u32,
    knots: Vec<f64>,
    control_points: Vec<cadmpeg_ir::math::Point3>,
    weights: Option<Vec<f64>>,
) -> cadmpeg_ir::geometry::nurbs::NurbsCurve {
    cadmpeg_ir::geometry::nurbs::NurbsCurve::from_lanes(
        degree,
        knots,
        control_points,
        weights,
        false,
    )
    .expect("valid test NURBS curve")
}

#[test]
fn homogeneous_quadratic_identity_proves_constant_radius() {
    let radius = 2.0;
    let checked_radius = cadmpeg_ir::scalar::PositiveLength::new(radius).expect("positive radius");
    let controls = [
        cadmpeg_ir::math::Point2::new(radius, 0.0),
        cadmpeg_ir::math::Point2::new(radius, radius),
        cadmpeg_ir::math::Point2::new(0.0, radius),
    ];
    let weights = [1.0, std::f64::consts::FRAC_1_SQRT_2, 1.0];
    let knots = [0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
    assert!(super::quadratic_nurbs_has_constant_radius(
        &controls,
        Some(&weights),
        &knots,
        checked_radius,
    ));

    let mut invalid = controls;
    invalid[1].u += 0.01;
    assert!(!super::quadratic_nurbs_has_constant_radius(
        &invalid,
        Some(&weights),
        &knots,
        checked_radius,
    ));
}

#[test]
fn repeated_nurbs_endpoint_candidates_are_ambiguous() {
    let curve = test_nurbs_curve(
        2,
        vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        vec![
            cadmpeg_ir::math::Point3::new(0.0, 0.0, 0.0),
            cadmpeg_ir::math::Point3::new(1.0, 0.0, 0.0),
            cadmpeg_ir::math::Point3::new(0.0, 0.0, 0.0),
        ],
        None,
    );
    assert!(matches!(
        with_test_context(|ctx| super::nurbs_parameter_at_point(
            ctx,
            &curve,
            cadmpeg_ir::math::Point3::new(0.0, 0.0, 0.0)
        ))
        .expect("inverse evaluation"),
        super::InverseResolution::Ambiguous
    ));
}

#[test]
fn parallel_derived_pcurves_match_serial_and_preserve_projections_scope() {
    use crate::xt::carrier::geometry_work::projections::Projections;
    use cadmpeg_ir::geometry::analytic::{CircleCurve, CylinderSurface, SphereSurface};
    use cadmpeg_ir::geometry::nurbs::{NurbsSurface, NurbsSurfaceAxis, NurbsSurfaceLanes};
    use cadmpeg_ir::geometry::{
        Curve, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface, SurfaceGeometry,
    };
    use cadmpeg_ir::ids::{
        CoedgeId, CurveId, EdgeId, FaceId, LoopId, PointId, ShellId, SurfaceId, VertexId,
    };
    use cadmpeg_ir::math::{Point3, Vector3};
    use cadmpeg_ir::topology::{
        Coedge, Edge, EdgeCarrier, EdgeEnds, Face, FaceLoops, Loop, LoopBoundary, LoopRing, Point,
        Sense, Vertex,
    };
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;

    // 1. Verify `ordered_derive` installs `Projections::current()` on workers.
    with_test_context(|ctx| {
        let shared = Arc::new(Projections::default());
        let saw_scope = AtomicBool::new(true);
        let items: Vec<usize> = (0..16).collect();
        let results = shared.scope(|| {
            super::ordered_derive(ctx, None, &items, |_, &item| {
                let active =
                    Projections::current().is_some_and(|current| Arc::ptr_eq(&current, &shared));
                if !active {
                    saw_scope.store(false, Ordering::Relaxed);
                }
                Ok(item * 2)
            })
            .unwrap()
        });
        assert!(saw_scope.load(Ordering::Relaxed));
        assert_eq!(results, items.iter().map(|i| i * 2).collect::<Vec<_>>());
    });

    // 2. Build a B-rep with 32 cylindrical, 16 spherical, and 8 NURBS coedges
    // so every parallel threshold in `project.rs` triggers and compare
    // against serial (`CADMPEG_THREADS=1` / single-item evaluation).
    let mut brep = super::ProjectedBrep::default();
    let shell_id = ShellId::mint("test:par:shell#1").unwrap();

    // Cylindrical section (32 coedges -> >= PARALLEL_CYLINDRICAL_MIN_CANDIDATES).
    let cyl_surf = SurfaceId::mint("test:par:surface#cyl").unwrap();
    let cyl_curve = CurveId::mint("test:par:curve#cyl").unwrap();
    let cyl_face = FaceId::mint("test:par:face#cyl").unwrap();
    let cyl_loop = LoopId::mint("test:par:loop#cyl").unwrap();
    let cyl_edge = EdgeId::mint("test:par:edge#cyl").unwrap();
    let cyl_v0 = VertexId::mint("test:par:v#cyl0").unwrap();
    let cyl_v1 = VertexId::mint("test:par:v#cyl1").unwrap();
    let cyl_p0 = PointId::mint("test:par:p#cyl0").unwrap();
    let cyl_p1 = PointId::mint("test:par:p#cyl1").unwrap();
    brep.surfaces.push(Surface {
        id: cyl_surf.clone(),
        geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
            CylinderSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                2.0,
            )
            .unwrap(),
        )),
        source_object: None,
    });
    brep.curves.push(Curve {
        id: cyl_curve.clone(),
        geometry: CurveGeometry::Solved(SolvedCurveGeometry::Line(
            cadmpeg_ir::geometry::analytic::LineCurve::try_new(
                Point3::new(2.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
            )
            .unwrap(),
        )),
        parameter_range: None,
        source_object: None,
    });
    brep.points.push(Point::new(
        cyl_p0.clone(),
        cadmpeg_ir::units::FinitePoint3::new(Point3::new(2.0, 0.0, 0.0)).unwrap(),
        None,
    ));
    brep.points.push(Point::new(
        cyl_p1.clone(),
        cadmpeg_ir::units::FinitePoint3::new(Point3::new(2.0, 0.0, 5.0)).unwrap(),
        None,
    ));
    brep.vertices.push(Vertex {
        id: cyl_v0.clone(),
        point: cyl_p0,
        tolerance: None,
    });
    brep.vertices.push(Vertex {
        id: cyl_v1.clone(),
        point: cyl_p1,
        tolerance: None,
    });
    brep.edges.push(Edge {
        id: cyl_edge.clone(),
        carrier: EdgeCarrier::unbounded(Some(cyl_curve)),
        ends: Some(EdgeEnds::new(cyl_v0, cyl_v1)),
        tolerance: None,
    });
    brep.faces.push(Face {
        id: cyl_face.clone(),
        shell: shell_id.clone(),
        surface: cyl_surf,
        sense: Sense::Forward,
        loops: FaceLoops::unspecified(vec![cyl_loop.clone()]),
        name: None,
        color: None,
        tolerance: None,
    });
    let mut cyl_coedges = Vec::new();
    for i in 0..32 {
        let id = CoedgeId::mint(format!("test:par:coedge#cyl{i}")).unwrap();
        cyl_coedges.push(id.clone());
        brep.coedges.push(Coedge {
            id,
            owner_loop: cyl_loop.clone(),
            edge: cyl_edge.clone(),
            radial_next: CoedgeId::mint(format!("test:par:coedge#cyl_next{i}")).unwrap(),
            sense: Sense::Forward,
            pcurves: Vec::new(),
            use_curve: None,
        });
    }
    brep.loops.push(Loop {
        id: cyl_loop,
        face: cyl_face,
        boundary: LoopBoundary::Ring(LoopRing::new(cyl_coedges, Vec::new()).unwrap()),
    });

    // Spherical section (16 coedges -> >= PARALLEL_SPHERICAL_MIN_CANDIDATES).
    let sph_surf = SurfaceId::mint("test:par:surface#sph").unwrap();
    let sph_curve = CurveId::mint("test:par:curve#sph").unwrap();
    let sph_face = FaceId::mint("test:par:face#sph").unwrap();
    let sph_loop = LoopId::mint("test:par:loop#sph").unwrap();
    let sph_edge = EdgeId::mint("test:par:edge#sph").unwrap();
    let sph_v = VertexId::mint("test:par:v#sph0").unwrap();
    let sph_p = PointId::mint("test:par:p#sph0").unwrap();
    brep.surfaces.push(Surface {
        id: sph_surf.clone(),
        geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(
            SphereSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                1.0,
            )
            .unwrap(),
        )),
        source_object: None,
    });
    brep.curves.push(Curve {
        id: sph_curve.clone(),
        geometry: CurveGeometry::Solved(SolvedCurveGeometry::Circle(
            CircleCurve::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                1.0,
            )
            .unwrap(),
        )),
        parameter_range: None,
        source_object: None,
    });
    brep.points.push(Point::new(
        sph_p.clone(),
        cadmpeg_ir::units::FinitePoint3::new(Point3::new(1.0, 0.0, 0.0)).unwrap(),
        None,
    ));
    brep.vertices.push(Vertex {
        id: sph_v.clone(),
        point: sph_p,
        tolerance: None,
    });
    brep.edges.push(Edge {
        id: sph_edge.clone(),
        carrier: EdgeCarrier::unbounded(Some(sph_curve)),
        ends: Some(EdgeEnds::new(sph_v.clone(), sph_v)),
        tolerance: None,
    });
    brep.faces.push(Face {
        id: sph_face.clone(),
        shell: shell_id.clone(),
        surface: sph_surf,
        sense: Sense::Forward,
        loops: FaceLoops::unspecified(vec![sph_loop.clone()]),
        name: None,
        color: None,
        tolerance: None,
    });
    let mut sph_coedges = Vec::new();
    for i in 0..16 {
        let id = CoedgeId::mint(format!("test:par:coedge#sph{i}")).unwrap();
        sph_coedges.push(id.clone());
        brep.coedges.push(Coedge {
            id,
            owner_loop: sph_loop.clone(),
            edge: sph_edge.clone(),
            radial_next: CoedgeId::mint(format!("test:par:coedge#sph_next{i}")).unwrap(),
            sense: Sense::Forward,
            pcurves: Vec::new(),
            use_curve: None,
        });
    }
    brep.loops.push(Loop {
        id: sph_loop,
        face: sph_face,
        boundary: LoopBoundary::Ring(LoopRing::new(sph_coedges, Vec::new()).unwrap()),
    });

    // NURBS isoparametric section (8 coedges -> >= PARALLEL_NURBS_MIN_CANDIDATES).
    let nurbs_surf = SurfaceId::mint("test:par:surface#nurbs").unwrap();
    let nurbs_curve = CurveId::mint("test:par:curve#nurbs").unwrap();
    let nurbs_face = FaceId::mint("test:par:face#nurbs").unwrap();
    let nurbs_loop = LoopId::mint("test:par:loop#nurbs").unwrap();
    let nurbs_edge = EdgeId::mint("test:par:edge#nurbs").unwrap();
    let nurbs_v0 = VertexId::mint("test:par:v#nurbs0").unwrap();
    let nurbs_v1 = VertexId::mint("test:par:v#nurbs1").unwrap();
    let nurbs_p0 = PointId::mint("test:par:p#nurbs0").unwrap();
    let nurbs_p1 = PointId::mint("test:par:p#nurbs1").unwrap();
    brep.surfaces.push(Surface {
        id: nurbs_surf.clone(),
        geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(
            NurbsSurface::from_lanes(
                NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
                NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
                NurbsSurfaceLanes::new(
                    vec![
                        vec![Point3::new(0.0, 0.0, 0.0), Point3::new(0.0, 10.0, 0.0)],
                        vec![Point3::new(10.0, 0.0, 0.0), Point3::new(10.0, 10.0, 0.0)],
                    ],
                    None,
                ),
                false,
            )
            .unwrap(),
        )),
        source_object: None,
    });
    brep.curves.push(Curve {
        id: nurbs_curve.clone(),
        geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(test_nurbs_curve(
            1,
            vec![0.0, 0.0, 1.0, 1.0],
            vec![Point3::new(0.0, 5.0, 0.0), Point3::new(10.0, 5.0, 0.0)],
            None,
        ))),
        parameter_range: None,
        source_object: None,
    });
    brep.points.push(Point::new(
        nurbs_p0.clone(),
        cadmpeg_ir::units::FinitePoint3::new(Point3::new(0.0, 5.0, 0.0)).unwrap(),
        None,
    ));
    brep.points.push(Point::new(
        nurbs_p1.clone(),
        cadmpeg_ir::units::FinitePoint3::new(Point3::new(10.0, 5.0, 0.0)).unwrap(),
        None,
    ));
    brep.vertices.push(Vertex {
        id: nurbs_v0.clone(),
        point: nurbs_p0,
        tolerance: None,
    });
    brep.vertices.push(Vertex {
        id: nurbs_v1.clone(),
        point: nurbs_p1,
        tolerance: None,
    });
    brep.edges.push(Edge {
        id: nurbs_edge.clone(),
        carrier: EdgeCarrier::new(Some(nurbs_curve), Some([0.0, 1.0])).unwrap(),
        ends: Some(EdgeEnds::new(nurbs_v0, nurbs_v1)),
        tolerance: None,
    });
    brep.faces.push(Face {
        id: nurbs_face.clone(),
        shell: shell_id,
        surface: nurbs_surf,
        sense: Sense::Forward,
        loops: FaceLoops::unspecified(vec![nurbs_loop.clone()]),
        name: None,
        color: None,
        tolerance: None,
    });
    let mut nurbs_coedges = Vec::new();
    for i in 0..8 {
        let id = CoedgeId::mint(format!("test:par:coedge#nurbs{i}")).unwrap();
        nurbs_coedges.push(id.clone());
        brep.coedges.push(Coedge {
            id,
            owner_loop: nurbs_loop.clone(),
            edge: nurbs_edge.clone(),
            radial_next: CoedgeId::mint(format!("test:par:coedge#nurbs_next{i}")).unwrap(),
            sense: Sense::Forward,
            pcurves: Vec::new(),
            use_curve: None,
        });
    }
    brep.loops.push(Loop {
        id: nurbs_loop,
        face: nurbs_face,
        boundary: LoopBoundary::Ring(LoopRing::new(nurbs_coedges, Vec::new()).unwrap()),
    });

    with_test_context(|ctx| {
        let shared = Arc::new(Projections::default());
        let lookup = super::BrepLookup::new(super::BrepArenas::of(&brep));
        let policy = DerivedPassPolicy;
        let role = crate::xt::identity::XtScopeRole::Stream(0);

        let cyl_par = shared.scope(|| {
            super::derive_cylindrical_pcurves_with_lookup(
                ctx,
                &lookup,
                &brep.coedges,
                &policy,
                role,
                "cylinder:",
            )
            .unwrap()
        });
        assert_eq!(cyl_par.derived.len(), 32);
        for (slot, (index, pcurve)) in cyl_par.derived.iter().enumerate() {
            let single = super::derive_cylindrical_pcurves_with_lookup(
                ctx,
                &lookup,
                &brep.coedges[*index..=*index],
                &policy,
                role,
                "cylinder:",
            )
            .unwrap();
            assert_eq!(single.derived.len(), 1);
            assert_eq!(pcurve, &single.derived[0].1, "cylindrical slot {slot}");
        }

        let sph_par = shared.scope(|| {
            super::derive_spherical_pcurves_with_lookup(
                ctx,
                &lookup,
                &brep.coedges,
                &policy,
                role,
                "sphere:",
            )
            .unwrap()
        });
        assert_eq!(sph_par.derived.len(), 16);
        for (slot, (index, pcurve, range)) in sph_par.derived.iter().enumerate() {
            let single = super::derive_spherical_pcurves_with_lookup(
                ctx,
                &lookup,
                &brep.coedges[*index..=*index],
                &policy,
                role,
                "sphere:",
            )
            .unwrap();
            assert_eq!(single.derived.len(), 1);
            assert_eq!(pcurve, &single.derived[0].1, "spherical slot {slot}");
            assert_eq!(range, &single.derived[0].2, "spherical range {slot}");
        }

        let nurbs_par = shared.scope(|| {
            super::derive_nurbs_isoparametric_pcurves_with_lookup(
                ctx,
                None,
                &lookup,
                &brep.coedges,
                &policy,
                role,
                ("nurbs-surface-cache:", "nurbs-isoparametric:"),
            )
            .unwrap()
        });
        assert_eq!(nurbs_par.derived.len(), 8);
        for (slot, item) in nurbs_par.derived.iter().enumerate() {
            let single = super::derive_nurbs_isoparametric_pcurves_with_lookup(
                ctx,
                None,
                &lookup,
                &brep.coedges[item.coedge..=item.coedge],
                &policy,
                role,
                ("nurbs-surface-cache:", "nurbs-isoparametric:"),
            )
            .unwrap();
            assert_eq!(single.derived.len(), 1);
            assert_eq!(item.pcurve, single.derived[0].pcurve, "nurbs slot {slot}");
        }
    });
}
