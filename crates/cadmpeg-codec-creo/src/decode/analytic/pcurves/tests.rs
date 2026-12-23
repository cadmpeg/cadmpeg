// SPDX-License-Identifier: Apache-2.0

use super::super::equations::{CarrierEquation, PlaneEquation};
use super::{
    map_two_chart_endpoint_sets, mapped_pcurve_endpoints, mapped_two_chart_endpoint_sets,
    mirrored_support_apex_cone, pcurve_edge_endpoint_evidence_with_carriers,
    pcurve_edge_endpoint_evidence_with_diagnostics, pcurve_mismatch_detail,
    pcurve_plane_carrier_status, point_coordinate_error, support_cone_witness_matches,
    topology_ignored_surface_ids, transfer_analytic_pcurve_carriers, unique_model_surface,
    MappedPcurvePath, ModelSurfaceIndex, PcurveCarrierStatus, PcurveCarrierUnknownReason,
    TwoChartEndpointSets, TwoChartMapping,
};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::nurbs::NurbsSurface;
use cadmpeg_ir::geometry::{
    CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface, SurfaceGeometry,
};
use cadmpeg_ir::ids::{CurveId, SurfaceId};
use cadmpeg_ir::math::{Point3, Vector3};
use std::collections::BTreeMap;
use std::collections::BTreeSet;

#[test]
fn legacy_spline_topology_filter_is_layout_scoped() {
    let rows = vec![
        crate::surface::SurfaceRow {
            id: 7,
            kind: crate::surface::SurfaceKind::Spline,
            feature_id: 0,
            reversed: false,
            boundary_type: crate::surface::BoundaryType::Code00,
            next_surface: 0,
            offset: 0,
        },
        crate::surface::SurfaceRow {
            id: 8,
            kind: crate::surface::SurfaceKind::Plane,
            feature_id: 0,
            reversed: false,
            boundary_type: crate::surface::BoundaryType::Code00,
            next_surface: 0,
            offset: 0,
        },
    ];

    let mut scan = crate::test_support::empty_container_scan();
    scan.framing.layout = crate::test_support::legacy_layout();
    scan.surfaces.rows = rows;
    assert_eq!(topology_ignored_surface_ids(&scan), BTreeSet::from([7]),);
    scan.framing.layout = crate::container::Layout::Nd;
    assert!(topology_ignored_surface_ids(&scan).is_empty());
}

fn one_plane_pcurve_fixture() -> (crate::container::ContainerScan<'static>, CadIr) {
    let mut scan = crate::test_support::empty_container_scan();
    scan.curves.pcurves.push(crate::curve::PcurveEndpoints {
        curve_id: 7,
        faces: [std::num::NonZeroU32::new(10), None],
        face_0_endpoints: [[1.0, 2.0], [3.0, 4.0]],
        face_1_endpoints: [[1.0, 2.0], [3.0, 4.0]],
        offset: 0,
    });
    let mut ir = CadIr::empty();
    ir.geometry.surfaces.push(Surface {
        id: SurfaceId::mint("creo:visibgeom:surface#10".to_string()).expect("identity grammar"),
        geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
            cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .expect("valid PlaneSurface fixture"),
        )),
        source_object: None,
    });
    (scan, ir)
}

#[test]
fn unresolved_plane_chart_keeps_envelope_geometry_out_of_endpoint_evidence() {
    let (mut scan, ir) = one_plane_pcurve_fixture();
    let carriers = crate::decode::source_carriers::SourceUnitCarriers::default();
    let before = crate::decode::with_service_context(|ctx| {
        pcurve_edge_endpoint_evidence_with_diagnostics(ctx, &scan, &ir, &carriers)
    })
    .expect("map complete chart");
    assert!(before.0.contains_key(&7));
    scan.planes
        .local_systems
        .push(crate::surface::PlaneLocalSystem {
            surface_id: 10,
            body: vec![0],
            slots: [None; 12],
            layout: None,
            classification: crate::surface::LocalSystemClassification::Unclassified,
            row_offset: 0,
            offset: 0,
        });
    assert_eq!(topology_ignored_surface_ids(&scan), BTreeSet::from([10]));
    let losses = super::unresolved_pcurve_chart_losses(&scan);
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].code,
        crate::loss::CreoLossCode::PcurveChartUnresolved.kind()
    );
    let after = crate::decode::with_service_context(|ctx| {
        pcurve_edge_endpoint_evidence_with_diagnostics(ctx, &scan, &ir, &carriers)
    })
    .expect("retain unresolved chart");
    assert!(after.0.is_empty());
    let samples = crate::curve::TwoChartPcurveSamples {
        curve_id: 7,
        faces: [10, 11],
        samples: vec![[[1.0, 2.0]; 2], [[3.0, 4.0]; 2]],
        offset: 0,
    };
    let mapped = crate::decode::with_service_context(|ctx| {
        mapped_two_chart_endpoint_sets(
            ctx,
            &scan,
            &ModelSurfaceIndex::new(&ir.geometry.surfaces),
            &samples,
            &carriers,
        )
    })
    .expect("retain unresolved sampled chart");
    assert!(mapped.is_none());
    assert_eq!(ir.geometry.surfaces.len(), 1);
}

#[test]
fn support_cone_witness_preserves_service_result() {
    let planes = BTreeMap::from([(
        2,
        PlaneEquation {
            origin: [0.0, 0.0, 0.0],
            normal: [0.0, 0.0, 1.0],
        },
    )]);
    let mut witnesses = BTreeMap::new();
    super::collect_support_cone_plane_witness(
        &mut witnesses,
        &planes,
        [std::num::NonZeroU32::new(1), std::num::NonZeroU32::new(2)],
        [Some([[1.0, 2.0], [3.0, 4.0]]), None],
    );
    let witness = witnesses.get(&1).expect("face witness");
    assert_eq!(witness.len(), 1);
    assert_eq!(witness[0].0, [[1.0, 2.0], [3.0, 4.0]]);
    assert_eq!(witness[0].1.origin, planes[&2].origin);
    assert_eq!(witness[0].1.normal, planes[&2].normal);
}

#[test]
fn pcurve_evidence_preserves_one_plane_path() {
    let (scan, ir) = one_plane_pcurve_fixture();
    let (evidence, diagnostics) = crate::decode::with_service_context(|ctx| {
        pcurve_edge_endpoint_evidence_with_carriers(
            ctx,
            &scan,
            &ir,
            &BTreeMap::new(),
            &crate::decode::source_carriers::SourceUnitCarriers::default(),
        )
    })
    .expect("resolve the pcurve edge endpoint evidence");
    assert_eq!(
        evidence.get(&7).map(|entry| entry.points),
        Some([[1.0, 2.0, 0.0], [3.0, 4.0, 0.0]])
    );
    assert_eq!(diagnostics.accepted_records, 1);
}

/// An angular-selected frame whose second stored face reference is zero
/// can still establish one-sided endpoint evidence from its only chart.
#[test]
fn single_face_angular_two_chart_retains_one_sided_endpoint_evidence() {
    let (mut scan, ir) = one_plane_pcurve_fixture();
    let carriers = crate::decode::source_carriers::SourceUnitCarriers::default();
    let mut samples = crate::curve::TwoChartPcurveSamples {
        curve_id: 7,
        faces: [10, 0],
        samples: vec![
            [[1.0, 0.0], [0.0, 0.0]],
            [[0.0, 1.0], [0.0, 0.0]],
            [[-1.0, 0.0], [0.0, 0.0]],
        ],
        offset: 0,
    };
    scan.curves.angular_two_chart_curve_ids.insert(7);
    assert!(scan.curves.legacy_compatible_angular_curve_ids.is_empty());
    let model_surfaces = ModelSurfaceIndex::new(&ir.geometry.surfaces);
    let mapped = crate::decode::with_service_context(|ctx| {
        mapped_two_chart_endpoint_sets(ctx, &scan, &model_surfaces, &samples, &carriers)
    })
    .expect("map single-face angular chart");
    assert_eq!(
        mapped,
        Some(TwoChartEndpointSets::First([[1.0, 0.0], [-1.0, 0.0]]))
    );

    samples.faces = [10, 11];
    let mapped = crate::decode::with_service_context(|ctx| {
        mapped_two_chart_endpoint_sets(ctx, &scan, &model_surfaces, &samples, &carriers)
    })
    .expect("map two-face angular chart");
    assert!(mapped.is_none());
}

#[test]
fn sampled_pcurve_carrier_requires_every_stored_point() {
    let (mut scan, mut ir) = one_plane_pcurve_fixture();
    scan.curves.pcurves.clear();
    scan.curves
        .two_chart_pcurves
        .push(crate::curve::TwoChartPcurveSamples {
            curve_id: 7,
            faces: [10, 11],
            samples: vec![[[0.0, 0.0]; 2], [[1.0, 1.0]; 2], [[2.0, 0.0]; 2]],
            offset: 0,
        });
    let mut annotations = cadmpeg_ir::AnnotationBuilder::new();
    let mut source_carriers = crate::decode::source_carriers::SourceUnitCarriers::default();
    let mut losses = Vec::new();
    let transferred = crate::decode::with_service_context(|ctx| {
        transfer_analytic_pcurve_carriers(
            ctx,
            &scan,
            &mut ir,
            &mut annotations,
            &mut losses,
            &mut source_carriers,
        )
    })
    .expect("inspect every sampled point");
    assert!(transferred.is_empty());
    assert!(ir.geometry.curves.is_empty());
    assert_eq!(scan.curves.two_chart_pcurves[0].samples.len(), 3);
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].code,
        crate::loss::CreoLossCode::SampledPcurveCarrierUnresolved.kind()
    );
    scan.curves.two_chart_pcurves[0].samples[1] = [[1.0, 0.0]; 2];
    losses.clear();
    let transferred = crate::decode::with_service_context(|ctx| {
        transfer_analytic_pcurve_carriers(
            ctx,
            &scan,
            &mut ir,
            &mut annotations,
            &mut losses,
            &mut source_carriers,
        )
    })
    .expect("admit the agreeing sampled line");
    assert_eq!(transferred.len(), 1);
    assert!(losses.is_empty());
}

#[test]
fn sampled_planar_circle_carrier_requires_four_or_more_points() {
    let plane = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
        cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .expect("plane fixture"),
    ));
    let mut record = crate::curve::TwoChartPcurveSamples {
        curve_id: 7,
        faces: [10, 11],
        samples: [0.0, 0.25, 0.5, 0.75, 1.0]
            .into_iter()
            .map(|fraction| {
                let angle = std::f64::consts::PI * fraction;
                [[2.0 * angle.cos(), 2.0 * angle.sin()], [0.0, 0.0]]
            })
            .collect(),
        offset: 0,
    };
    let carrier =
        super::sampled_planar_circle_carrier(&plane, &record, 0).expect("planar circle carrier");
    assert!(matches!(
        carrier,
        CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle))
            if (circle.radius().get() - 2.0).abs() < 1.0e-12
    ));
    record.samples.truncate(3);
    assert!(super::sampled_planar_circle_carrier(&plane, &record, 0).is_none());
    record.samples = [[0.0, 0.0], [1.0, 0.0], [2.0, 1.0e-5], [3.0, 0.0]]
        .map(|uv| [uv, [0.0, 0.0]])
        .to_vec();
    assert!(super::sampled_planar_circle_carrier(&plane, &record, 0).is_none());
    record.samples = [0.0, 0.25, 0.5, 0.75, 1.0]
        .into_iter()
        .map(|fraction| {
            let angle = std::f64::consts::PI * fraction;
            let mut uv = [10.0 * angle.cos(), 10.0 * angle.sin()];
            if fraction == 0.5 {
                uv[1] += 1.0e-4;
            }
            [uv, [0.0, 0.0]]
        })
        .collect();
    assert!(super::sampled_planar_circle_carrier(&plane, &record, 0).is_none());
}

#[test]
fn sampled_intersection_conic_carriers_transfer_plane_cone_and_plane_cylinder_charts() {
    let surface = |id: u32, geometry: SolvedSurfaceGeometry| Surface {
        id: SurfaceId::mint(format!("creo:visibgeom:surface#{id}")).expect("identity grammar"),
        geometry: SurfaceGeometry::Solved(geometry),
        source_object: None,
    };
    let transfer = |samples: Vec<[[f64; 2]; 2]>, surfaces: Vec<Surface>| {
        let mut scan = crate::test_support::empty_container_scan();
        scan.curves
            .two_chart_pcurves
            .push(crate::curve::TwoChartPcurveSamples {
                curve_id: 7,
                faces: [10, 11],
                samples,
                offset: 0,
            });
        let mut ir = CadIr::empty();
        ir.geometry.surfaces = surfaces;
        let mut losses = Vec::new();
        let transferred = crate::decode::with_service_context(|ctx| {
            transfer_analytic_pcurve_carriers(
                ctx,
                &scan,
                &mut ir,
                &mut cadmpeg_ir::AnnotationBuilder::new(),
                &mut losses,
                &mut crate::decode::source_carriers::SourceUnitCarriers::default(),
            )
        })
        .expect("transfer sampled conic carriers");
        (transferred.len(), ir, losses)
    };

    let cone = surface(
        10,
        SolvedSurfaceGeometry::Cone(
            cadmpeg_ir::geometry::analytic::ConeSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                0.0,
                1.0,
                std::f64::consts::FRAC_PI_4,
            )
            .expect("cone fixture"),
        ),
    );
    let hyperbola_plane = surface(
        11,
        SolvedSurfaceGeometry::Plane(
            cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                Point3::new(0.3, 0.0, 0.0),
                Vector3::new(1.0, 0.0, 0.0),
                Vector3::new(0.0, 1.0, 0.0),
            )
            .expect("plane fixture"),
        ),
    );
    let samples: Vec<_> = [-0.4_f64, -0.2, 0.0, 0.2, 0.4]
        .into_iter()
        .map(|y| {
            let z = (y * y + 0.09_f64).sqrt();
            [[y.atan2(0.3), z], [y, z]]
        })
        .collect();
    let (transferred, ir, losses) =
        transfer(samples.clone(), vec![cone.clone(), hyperbola_plane.clone()]);
    assert_eq!((transferred, losses.len()), (1, 0));
    assert!(matches!(
        &ir.geometry.curves[0].geometry,
        CurveGeometry::Solved(SolvedCurveGeometry::Hyperbola(hyperbola))
            if (hyperbola.major_radius().get() - 0.3).abs() < 1.0e-9
                && (hyperbola.minor_radius().get() - 0.3).abs() < 1.0e-9
    ));
    let opposite_samples: Vec<_> = [-0.4_f64, -0.2, 0.0, 0.2, 0.4]
        .into_iter()
        .map(|y| {
            let z = (y * y + 0.09_f64).sqrt();
            [[y.atan2(0.3) + std::f64::consts::PI, -z], [y, -z]]
        })
        .collect();
    let (transferred, ir, losses) = transfer(
        opposite_samples,
        vec![cone.clone(), hyperbola_plane.clone()],
    );
    assert_eq!((transferred, losses.len()), (1, 0));
    assert!(matches!(
        &ir.geometry.curves[0].geometry,
        CurveGeometry::Solved(SolvedCurveGeometry::Hyperbola(_))
    ));
    let (transferred, _ir, losses) = transfer(samples[..3].to_vec(), vec![cone, hyperbola_plane]);
    assert_eq!((transferred, losses.len()), (1, 0));

    let half_root_two = std::f64::consts::FRAC_1_SQRT_2;
    let cylinder = surface(
        10,
        SolvedSurfaceGeometry::Cylinder(
            cadmpeg_ir::geometry::analytic::CylinderSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                1.0,
            )
            .expect("cylinder fixture"),
        ),
    );
    let ellipse_plane = surface(
        11,
        SolvedSurfaceGeometry::Plane(
            cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, -half_root_two, half_root_two),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .expect("plane fixture"),
        ),
    );
    let samples: Vec<_> = [-0.4_f64, -0.2, 0.0, 0.2, 0.4]
        .into_iter()
        .map(|angle| {
            let (sine, cosine) = angle.sin_cos();
            [[angle, sine], [cosine, std::f64::consts::SQRT_2 * sine]]
        })
        .collect();
    let (transferred, ir, losses) = transfer(samples, vec![cylinder, ellipse_plane]);
    assert_eq!((transferred, losses.len()), (1, 0));
    assert!(matches!(
        &ir.geometry.curves[0].geometry,
        CurveGeometry::Solved(SolvedCurveGeometry::Ellipse(ellipse))
            if (ellipse.major_radius().get() - std::f64::consts::SQRT_2).abs() < 1.0e-9
                && (ellipse.minor_radius().get() - 1.0).abs() < 1.0e-9
    ));
}

#[test]
fn curved_plane_chart_samples_support_the_cylinder_chart_circle() {
    let radius = 2.0;
    let angles = [
        0.0,
        std::f64::consts::FRAC_PI_4,
        std::f64::consts::FRAC_PI_2,
    ];
    let mut scan = crate::test_support::empty_container_scan();
    scan.curves
        .two_chart_pcurves
        .push(crate::curve::TwoChartPcurveSamples {
            curve_id: 7,
            faces: [10, 11],
            samples: angles
                .map(|angle| [[angle, 0.0], [radius * angle.cos(), radius * angle.sin()]])
                .to_vec(),
            offset: 0,
        });
    let surface = |id: u32, geometry: SolvedSurfaceGeometry| Surface {
        id: SurfaceId::mint(format!("creo:visibgeom:surface#{id}")).expect("identity grammar"),
        geometry: SurfaceGeometry::Solved(geometry),
        source_object: None,
    };
    let mut ir = CadIr::empty();
    ir.geometry.surfaces.push(surface(
        10,
        SolvedSurfaceGeometry::Cylinder(
            cadmpeg_ir::geometry::analytic::CylinderSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                radius,
            )
            .expect("valid CylinderSurface fixture"),
        ),
    ));
    ir.geometry.surfaces.push(surface(
        11,
        SolvedSurfaceGeometry::Plane(
            cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .expect("valid PlaneSurface fixture"),
        ),
    ));
    let transfer = |ir: &CadIr| {
        let mut ir = ir.clone();
        let mut losses = Vec::new();
        let transferred = crate::decode::with_service_context(|ctx| {
            transfer_analytic_pcurve_carriers(
                ctx,
                &scan,
                &mut ir,
                &mut cadmpeg_ir::AnnotationBuilder::new(),
                &mut losses,
                &mut crate::decode::source_carriers::SourceUnitCarriers::default(),
            )
        })
        .expect("transfer the sampled carriers");
        let sampled_losses = losses
            .iter()
            .filter(|loss| {
                loss.code == crate::loss::CreoLossCode::SampledPcurveCarrierUnresolved.kind()
            })
            .count();
        (transferred.len(), ir, sampled_losses)
    };

    let (transferred, ir_after, sampled_losses) = transfer(&ir);
    assert_eq!((transferred, sampled_losses), (1, 0));
    assert!(matches!(
        &ir_after.geometry.curves[0].geometry,
        CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle))
            if circle.radius().get() == radius
    ));

    ir.geometry.surfaces.remove(0);
    let (transferred, _, sampled_losses) = transfer(&ir);
    assert_eq!((transferred, sampled_losses), (0, 1));
}

#[test]
fn paired_cylinder_sampled_paths_emit_loss_without_admitted_topology() {
    let large = cadmpeg_ir::geometry::analytic::CylinderSurface::try_new(
        Point3::new(0.0, 0.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
        10.0,
    )
    .expect("large cylinder");
    let small = cadmpeg_ir::geometry::analytic::CylinderSurface::try_new(
        Point3::new(2.5, 8.0, -1.5),
        Vector3::new(0.0, -1.0, 0.0),
        Vector3::new(-1.0, 0.0, 0.0),
        1.2,
    )
    .expect("small cylinder");
    let samples = (0..24)
        .map(|index| {
            let u = std::f64::consts::PI * (1.0 - f64::from(index) / 23.0);
            let x = 2.5 - 1.2 * u.cos();
            let z = if matches!(index, 0 | 23) {
                -1.5
            } else {
                -1.5 - 1.2 * u.sin()
            };
            let y = -(100.0 - x * x).sqrt();
            [[y.atan2(x), z], [u, 8.0 - y]]
        })
        .collect();
    let mut scan = crate::test_support::empty_container_scan();
    scan.curves
        .two_chart_pcurves
        .push(crate::curve::TwoChartPcurveSamples {
            curve_id: 7,
            faces: [10, 11],
            samples,
            offset: 0,
        });
    let surface = |id: u32, geometry: SolvedSurfaceGeometry| Surface {
        id: SurfaceId::mint(format!("creo:visibgeom:surface#{id}")).expect("identity grammar"),
        geometry: SurfaceGeometry::Solved(geometry),
        source_object: None,
    };
    let mut ir = CadIr::empty();
    ir.geometry
        .surfaces
        .push(surface(10, SolvedSurfaceGeometry::Cylinder(large)));
    ir.geometry
        .surfaces
        .push(surface(11, SolvedSurfaceGeometry::Cylinder(small)));
    let mut losses = Vec::new();
    let transferred = crate::decode::with_service_context(|ctx| {
        transfer_analytic_pcurve_carriers(
            ctx,
            &scan,
            &mut ir,
            &mut cadmpeg_ir::AnnotationBuilder::new(),
            &mut losses,
            &mut crate::decode::source_carriers::SourceUnitCarriers::default(),
        )
    })
    .expect("inspect paired cylinder samples");
    assert!(transferred.is_empty());
    assert!(ir.geometry.curves.is_empty());
    assert_eq!(
        losses
            .iter()
            .filter(|loss| {
                loss.code == crate::loss::CreoLossCode::SampledPcurveCarrierUnresolved.kind()
            })
            .count(),
        1
    );
}

#[test]
fn sampled_carrier_evaluation_refusal_has_a_distinct_loss() {
    let (_, ir) = one_plane_pcurve_fixture();
    let samples = crate::curve::TwoChartPcurveSamples {
        curve_id: 7,
        faces: [10, 11],
        samples: vec![[[0.0, 0.0]; 2]],
        offset: 0,
    };
    let unknown = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record: None });
    let outcome = crate::decode::with_service_context(|ctx| {
        let carrier = super::linear_pcurve_carrier(
            ctx,
            &ir.geometry.surfaces[0].geometry,
            [[0.0, 0.0], [1.0, 0.0]],
        )?
        .expect("line on a plane");
        super::sampled_pcurve_carrier_matches(ctx, &unknown, &carrier, &samples, 0, 1.0e-7)
    })
    .expect("evaluation refusal retains the samples");
    assert_eq!(outcome, super::SampledCarrierMatch::Unevaluable);
    let loss = outcome
        .loss_code()
        .expect("evaluation refusal loss")
        .note("unevaluable surface");
    assert_eq!(
        loss.code,
        crate::loss::CreoLossCode::SampledPcurveEvaluationUnresolved.kind()
    );
    assert_ne!(
        loss.code,
        crate::loss::CreoLossCode::SampledPcurveCarrierUnresolved.kind()
    );
    assert_eq!(samples.samples.len(), 1);
}

#[test]
fn analytic_pcurve_transfer_preserves_service_curve() {
    let (scan, mut ir) = one_plane_pcurve_fixture();
    let mut annotations = cadmpeg_ir::AnnotationBuilder::new();
    let mut source_carriers = crate::decode::source_carriers::SourceUnitCarriers::default();
    let transferred = crate::decode::with_service_context(|ctx| {
        transfer_analytic_pcurve_carriers(
            ctx,
            &scan,
            &mut ir,
            &mut annotations,
            &mut Vec::new(),
            &mut source_carriers,
        )
    })
    .expect("transfer the analytic pcurve carriers");
    assert_eq!(transferred.len(), 1);
    assert_eq!(ir.geometry.curves.len(), 1);
}

#[test]
fn mapped_pcurve_endpoints_reject_duplicate_face_surfaces() {
    let mut ir = CadIr::empty();
    ir.geometry.surfaces.extend([
        Surface {
            id: SurfaceId::mint("creo:visibgeom:surface#7".to_string()).expect("identity grammar"),
            geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                    Point3::new(0.0, 0.0, 0.0),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                )
                .expect("valid PlaneSurface fixture"),
            )),
            source_object: None,
        },
        Surface {
            id: SurfaceId::mint("creo:visibgeom:surface#7".to_string()).expect("identity grammar"),
            geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                    Point3::new(0.0, 0.0, 1.0),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                )
                .expect("valid PlaneSurface fixture"),
            )),
            source_object: None,
        },
    ]);

    assert!(mapped_pcurve_endpoints(
        &ir,
        [7, 7],
        [[[0.0, 0.0], [1.0, 0.0]], [[0.0, 0.0], [1.0, 0.0]]],
    )
    .expect("evaluator allocation succeeds")
    .is_none());
}

#[test]
fn placed_plane_pcurve_mapping_uses_source_origin() {
    let id = SurfaceId::mint("creo:visibgeom:surface#7").expect("identity grammar");
    let plane = |x| {
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
            cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                Point3::new(x, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .expect("valid PlaneSurface fixture"),
        ))
    };
    let mut source_carriers = crate::decode::source_carriers::SourceUnitCarriers::default();
    source_carriers.record_surface(&Surface {
        id: id.clone(),
        geometry: plane(1.0),
        source_object: None,
    });
    let mut ir = CadIr::empty();
    ir.geometry.surfaces.push(Surface {
        id,
        geometry: plane(25.4),
        source_object: None,
    });

    let mapped = crate::decode::with_service_context(|ctx| {
        super::map_pcurve_paths(
            ctx,
            &ModelSurfaceIndex::new(&ir.geometry.surfaces),
            [(std::num::NonZeroU32::new(7), [[0.0, 0.0], [1.0, 0.0]])],
            &source_carriers,
        )
    })
    .expect("map the pcurve paths");
    assert_eq!(mapped.missing_surfaces, 0);
    assert_eq!(mapped.unevaluable_paths, 0);
    assert_eq!(mapped.mapped.len(), 1);
    assert_eq!(
        mapped.mapped[0].endpoints,
        [[1.0, 0.0, 0.0], [2.0, 0.0, 0.0]]
    );
}

#[test]
fn two_chart_samples_validate_every_point_and_extend_a_nurbs_boundary_span() {
    let evaluation_arena = cadmpeg_core::decode::DecodeArena::new();
    let evaluation_policy = cadmpeg_core::decode::DecodePolicy::service();
    let (evaluation_ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &[],
        &evaluation_arena,
        &evaluation_policy,
    )
    .expect("evaluation root");

    let scan = crate::test_support::empty_container_scan();
    let mut ir = CadIr::empty();
    ir.geometry.surfaces.extend([
        Surface {
            id: SurfaceId::mint("creo:visibgeom:surface#7".to_string()).expect("identity grammar"),
            geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(
                NurbsSurface::from_lanes(
                    cadmpeg_ir::geometry::nurbs::NurbsSurfaceAxis::new(
                        1,
                        vec![0.0, 0.0, 1.0, 1.0],
                        false,
                    ),
                    cadmpeg_ir::geometry::nurbs::NurbsSurfaceAxis::new(
                        1,
                        vec![0.0, 0.0, 1.0, 1.0],
                        false,
                    ),
                    cadmpeg_ir::geometry::nurbs::NurbsSurfaceLanes::new(
                        vec![
                            vec![Point3::new(0.0, 0.0, 0.0), Point3::new(0.0, 1.0, 0.0)],
                            vec![Point3::new(1.0, 0.0, 0.0), Point3::new(1.0, 1.0, 0.0)],
                        ],
                        None,
                    ),
                    false,
                )
                .expect("valid test surface"),
            )),
            source_object: None,
        },
        Surface {
            id: SurfaceId::mint("creo:visibgeom:surface#8".to_string()).expect("identity grammar"),
            geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                    Point3::new(0.0, 0.0, 0.0),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                )
                .expect("valid PlaneSurface fixture"),
            )),
            source_object: None,
        },
    ]);
    let model_surfaces = ModelSurfaceIndex::new(&ir.geometry.surfaces);
    let mut pcurve = crate::curve::TwoChartPcurveSamples {
        curve_id: 9,
        faces: [7, 8],
        samples: vec![
            [[-0.01, 0.25], [-0.01, 0.25]],
            [[0.5, 0.5], [0.5, 0.5]],
            [[1.01, 0.75], [1.01, 0.75]],
        ],
        offset: 0,
    };

    assert_eq!(
        mapped_two_chart_endpoint_sets(
            &evaluation_ctx,
            &scan,
            &model_surfaces,
            &pcurve,
            &crate::decode::source_carriers::SourceUnitCarriers::default()
        )
        .expect("compute the mapped two chart endpoint sets"),
        Some(TwoChartEndpointSets::Both([
            [[-0.01, 0.25], [1.01, 0.75]],
            [[-0.01, 0.25], [1.01, 0.75]],
        ]))
    );

    pcurve.samples[1][1][0] = 0.6;
    let mapping = map_two_chart_endpoint_sets(
        &evaluation_ctx,
        &scan,
        &model_surfaces,
        &pcurve,
        &crate::decode::source_carriers::SourceUnitCarriers::default(),
    )
    .expect("map two chart endpoint sets");
    assert!(matches!(
        mapping,
        TwoChartMapping::Mapped {
            surface_mismatch: true,
            endpoint_sets: Some(_),
            ..
        }
    ));
    assert!(mapped_two_chart_endpoint_sets(
        &evaluation_ctx,
        &scan,
        &model_surfaces,
        &pcurve,
        &crate::decode::source_carriers::SourceUnitCarriers::default()
    )
    .expect("compute the mapped two chart endpoint sets")
    .is_none());

    pcurve.samples[1][1][0] = 0.5;
}

#[test]
fn non_angular_two_chart_mapping_and_evidence_accept_stored_sample_rounding() {
    let (mut scan, mut ir) = one_plane_pcurve_fixture();
    scan.curves.pcurves.clear();
    ir.geometry.surfaces.push(Surface {
        id: SurfaceId::mint("creo:visibgeom:surface#11".to_string()).expect("identity grammar"),
        geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
            cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .expect("valid PlaneSurface fixture"),
        )),
        source_object: None,
    });
    let samples = crate::curve::TwoChartPcurveSamples {
        curve_id: 9,
        faces: [10, 11],
        samples: vec![
            [[1.0, 2.0], [1.0, 2.0 + 5.0e-7]],
            [[2.0, 3.0], [2.0, 3.0 + 5.0e-7]],
            [[3.0, 4.0], [3.0, 4.0 + 5.0e-7]],
        ],
        offset: 0,
    };
    scan.curves.two_chart_pcurves.push(samples.clone());
    let (mapped, (evidence, _)) = crate::decode::with_service_context(|ctx| {
        let mapped = mapped_two_chart_endpoint_sets(
            ctx,
            &scan,
            &ModelSurfaceIndex::new(&ir.geometry.surfaces),
            &samples,
            &crate::decode::source_carriers::SourceUnitCarriers::default(),
        )?;
        let evidence = pcurve_edge_endpoint_evidence_with_carriers(
            ctx,
            &scan,
            &ir,
            &BTreeMap::new(),
            &crate::decode::source_carriers::SourceUnitCarriers::default(),
        )?;
        Ok::<_, cadmpeg_core::CodecError>((mapped, evidence))
    })
    .expect("resolve stored-precision two-chart endpoint evidence");
    assert!(matches!(mapped, Some(TwoChartEndpointSets::Both(_))));
    let evidence = evidence.get(&9).expect("two-chart endpoint evidence");
    assert_eq!(evidence.points[0], [1.0, 2.0, 0.0]);
    assert_eq!(evidence.points[1], [3.0, 4.0, 0.0]);
}

#[test]
fn vertex_domain_agreement_uses_stored_sample_precision() {
    let constraints = vec![
        ([1, 2], [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0]]),
        ([1, 3], [[0.0, 0.0, 5.0e-7], [0.0, 1.0, 0.0]]),
    ];
    let solved = super::solve_pcurve_vertex_domains(
        &constraints,
        &BTreeMap::new(),
        &BTreeMap::new(),
        &BTreeMap::new(),
    );
    assert_eq!(solved.len(), 3);
    assert_eq!(solved.get(&1), Some(&[0.0, 0.0, 0.0]));
    assert_eq!(solved.get(&2), Some(&[1.0, 0.0, 0.0]));
    assert!(solved.contains_key(&3));
}

#[test]
fn two_chart_endpoint_carrier_proof_ignores_interior_disagreement() {
    const EPS_EXPECTED_POINT: f64 = 1.0e-12;
    let mut scan = crate::test_support::empty_container_scan();
    scan.curves
        .two_chart_pcurves
        .push(crate::curve::TwoChartPcurveSamples {
            curve_id: 17,
            faces: [1, 2],
            samples: vec![
                [[0.0, 0.5], [0.0, -0.5]],
                [[std::f64::consts::FRAC_PI_2, 0.5], [1.0, 0.0]],
                [[std::f64::consts::PI, 0.5], [0.0, 0.5]],
            ],
            offset: 0,
        });
    let mut ir = CadIr::empty();
    ir.geometry.surfaces.extend([
        Surface {
            id: SurfaceId::mint("creo:visibgeom:surface#1".to_string()).expect("identity grammar"),
            geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(
                cadmpeg_ir::geometry::analytic::ConeSurface::try_new(
                    Point3::new(-1.0, 0.0, 0.0),
                    Vector3::new(1.0, 0.0, 0.0),
                    Vector3::new(0.0, 0.0, -1.0),
                    0.0,
                    1.0,
                    std::f64::consts::FRAC_PI_4,
                )
                .expect("valid ConeSurface fixture"),
            )),
            source_object: None,
        },
        Surface {
            id: SurfaceId::mint("creo:visibgeom:surface#2".to_string()).expect("identity grammar"),
            geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                    Point3::new(-0.5, 0.0, 0.0),
                    Vector3::new(1.0, 0.0, 0.0),
                    Vector3::new(0.0, 1.0, 0.0),
                )
                .expect("valid PlaneSurface fixture"),
            )),
            source_object: None,
        },
    ]);
    let carriers = BTreeMap::from([
        (
            1,
            CarrierEquation::Cone(
                super::super::equations::ConeEquation::new(
                    [-1.0, 0.0, 0.0],
                    [1.0, 0.0, 0.0],
                    [0.0, 0.0, -1.0],
                    0.0,
                    1.0,
                    std::f64::consts::FRAC_PI_4,
                )
                .expect("valid test cone"),
            ),
        ),
        (
            2,
            CarrierEquation::Plane(PlaneEquation {
                origin: [-0.5, 0.0, 0.0],
                normal: [1.0, 0.0, 0.0],
            }),
        ),
    ]);
    let (evidence, diagnostics) = crate::decode::with_service_context(|ctx| {
        pcurve_edge_endpoint_evidence_with_carriers(
            ctx,
            &scan,
            &ir,
            &carriers,
            &crate::decode::source_carriers::SourceUnitCarriers::default(),
        )
    })
    .expect("resolve the pcurve edge endpoint evidence");

    assert_eq!(diagnostics.two_chart_surface_mismatch_records, 1);
    assert_eq!(diagnostics.carrier_validated_paths, 2);
    assert_eq!(diagnostics.accepted_records, 1);
    let evidence = evidence.get(&17).expect("two-chart endpoint evidence");
    assert!(evidence.complete);
    assert!(point_coordinate_error(evidence.points[0], [-0.5, 0.0, -0.5]) <= EPS_EXPECTED_POINT);
    assert!(point_coordinate_error(evidence.points[1], [-0.5, 0.0, 0.5]) <= EPS_EXPECTED_POINT);
}

#[test]
fn pcurve_mismatch_diagnostics_measure_both_endpoint_orders() {
    const EPS_TEST_ERROR: f64 = 1.0e-12;
    let mapped = vec![
        MappedPcurvePath {
            face_id: 7,
            endpoints: [[0.0, 0.0, 0.0], [2.0, 0.0, 0.0]],
        },
        MappedPcurvePath {
            face_id: 8,
            endpoints: [[1.0, 0.0, 0.0], [3.0, 0.0, 0.0]],
        },
    ];

    let detail = pcurve_mismatch_detail(11, &mapped).expect("two mapped paths");
    assert_eq!(detail.curve_id, 11);
    assert_eq!(detail.faces, [7, 8]);
    assert!((detail.same_order_error - 1.0).abs() < EPS_TEST_ERROR);
    assert!((detail.reverse_order_error - 3.0).abs() < EPS_TEST_ERROR);
}

#[test]
fn pcurve_diagnostics_count_inactive_face_paths() {
    let mut scan = crate::test_support::empty_container_scan();
    scan.curves
        .topology_rows
        .push(crate::curve::CurveTopologyRow {
            id: 7,
            type_byte: 0,
            feature_id: 0,
            directions: [0x01, 0xf6],
            faces: [std::num::NonZeroU32::new(10), std::num::NonZeroU32::new(11)],
            next_edges: [7, 7],
            offset: 0,
        });
    scan.curves.pcurves.push(crate::curve::PcurveEndpoints {
        curve_id: 7,
        faces: [10, 11].map(std::num::NonZeroU32::new),
        face_0_endpoints: [[1.0, 2.0], [3.0, 4.0]],
        face_1_endpoints: [[1.0, 2.0], [3.0, 4.0]],
        offset: 0,
    });
    scan.topology.loops.push(crate::test_support::closed_loop(
        std::num::NonZeroU32::new(10),
        vec![crate::topology::HalfEdgeId {
            curve_id: 7,
            side: crate::topology::Side::Zero,
        }],
    ));
    let mut ir = CadIr::empty();
    ir.geometry.surfaces.extend([
        Surface {
            id: SurfaceId::mint("creo:visibgeom:surface#10".to_string()).expect("identity grammar"),
            geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                    Point3::new(0.0, 0.0, 0.0),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                )
                .expect("valid PlaneSurface fixture"),
            )),
            source_object: None,
        },
        Surface {
            id: SurfaceId::mint("creo:visibgeom:surface#11".to_string()).expect("identity grammar"),
            geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                    Point3::new(0.0, 0.0, 0.0),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                )
                .expect("valid PlaneSurface fixture"),
            )),
            source_object: None,
        },
    ]);

    let (evidence, diagnostics) = crate::decode::with_service_context(|ctx| {
        pcurve_edge_endpoint_evidence_with_diagnostics(
            ctx,
            &scan,
            &ir,
            &crate::decode::source_carriers::SourceUnitCarriers::default(),
        )
    })
    .expect("resolve the pcurve edge endpoint evidence");
    assert_eq!(
        evidence.get(&7).map(|value| (value.points, value.complete)),
        Some(([[1.0, 2.0, 0.0], [3.0, 4.0, 0.0]], true))
    );
    assert_eq!(diagnostics.records, 1);
    assert_eq!(diagnostics.paths(), 2);
    assert_eq!(diagnostics.inactive_paths, 1);
    assert_eq!(diagnostics.inactive_records, 0);
    assert_eq!(diagnostics.partial_records, 1);
    assert_eq!(diagnostics.topology_mismatch_records, 0);
    assert_eq!(diagnostics.accepted_records, 1);
    assert_eq!(diagnostics.complete_records, 1);
}

#[test]
fn short_fc02_path_supplies_one_sided_endpoint_evidence() {
    let token_specs = [
        (-14.5, vec![0x48, 0x45, 0x00]),
        (0.75, vec![0x2a, 0xe8, 0x00]),
        (0.0, vec![0x18]),
        (1.0, vec![0xe4]),
        (-12.5, vec![0x48, 0x41, 0x00]),
        (0.75, vec![0x2a, 0xe8, 0x00]),
        (
            f64::from_bits(0x3fff_ffff_ffff_ffff),
            vec![0x29, 0xff, 0xff],
        ),
    ];
    let mut body = vec![0xfc, 0x02];
    let mut scalar_tokens = Vec::new();
    for (value, raw) in token_specs {
        let offset = body.len();
        body.extend_from_slice(&raw);
        scalar_tokens.push(crate::curve::CurveParameterScalar { value, raw, offset });
    }
    body.extend_from_slice(&[0x34, 0xb0, 0x00]);
    let record = crate::curve::CurveParameterRecord {
        curve_id: 846,
        type_byte: 0,
        scalar_tokens,
        reference_geometry: [0, 0],
        opaque_spans: vec![
            crate::curve::CurveParameterOpaqueSpan {
                raw: vec![0xfc, 0x02],
                offset: 0,
            },
            crate::curve::CurveParameterOpaqueSpan {
                raw: vec![0x34, 0xb0, 0x00],
                offset: body.len() - 3,
            },
        ],
        body,
        references: Vec::new(),
        offset: 100,
        body_offset: 100,
        suffix_offset: 122,
        count_framed: false,
    };
    let mut scan = crate::test_support::empty_container_scan();
    scan.curves.parameters.push(record);
    scan.curves
        .topology_rows
        .push(crate::curve::CurveTopologyRow {
            id: 846,
            type_byte: 0,
            feature_id: 57,
            directions: [0x01, 0xf6],
            faces: [
                std::num::NonZeroU32::new(43),
                std::num::NonZeroU32::new(163),
            ],
            next_edges: [841, 164],
            offset: 100,
        });
    let mut ir = CadIr::empty();
    ir.geometry.surfaces.push(Surface {
        id: SurfaceId::mint("creo:visibgeom:surface#43".to_string()).expect("identity grammar"),
        geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
            cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 1.0, 0.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .expect("valid PlaneSurface fixture"),
        )),
        source_object: None,
    });

    let (evidence, diagnostics) = crate::decode::with_service_context(|ctx| {
        pcurve_edge_endpoint_evidence_with_diagnostics(
            ctx,
            &scan,
            &ir,
            &crate::decode::source_carriers::SourceUnitCarriers::default(),
        )
    })
    .expect("resolve the pcurve edge endpoint evidence");
    assert_eq!(
        evidence
            .get(&846)
            .map(|value| (value.points, value.complete)),
        Some(([[-14.5, 0.0, -0.75], [-12.5, 0.0, -0.75]], false,))
    );
    assert_eq!(diagnostics.records, 1);
    assert_eq!(diagnostics.paths(), 1);
    assert_eq!(diagnostics.mapped_paths, 1);
    assert_eq!(diagnostics.accepted_records, 1);
    assert_eq!(diagnostics.evidence, 1);
    assert_eq!(diagnostics.complete_records, 0);

    let mut annotations = cadmpeg_ir::AnnotationBuilder::new();
    let transferred = crate::decode::with_service_context(|ctx| {
        transfer_analytic_pcurve_carriers(
            ctx,
            &scan,
            &mut ir,
            &mut annotations,
            &mut Vec::new(),
            &mut crate::decode::source_carriers::SourceUnitCarriers::default(),
        )
    })
    .expect("valid source object identity");
    assert_eq!(
        transferred,
        BTreeSet::from([
            CurveId::mint("creo:visibgeom:curve#846".to_string()).expect("identity grammar")
        ])
    );
    assert!(ir.geometry.curves.iter().any(|curve| {
        curve.id == CurveId::mint("creo:visibgeom:curve#846".to_string()).expect("identity grammar")
            && matches!(
                curve.geometry,
                CurveGeometry::Solved(SolvedCurveGeometry::Line(_))
            )
    }));
}

#[test]
fn pcurve_plane_carrier_status_requires_a_unique_join() {
    let surface = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
        cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .expect("valid PlaneSurface fixture"),
    ));
    let face_carrier = CarrierEquation::Plane(PlaneEquation {
        origin: [0.0, 0.0, 0.0],
        normal: [0.0, 0.0, 1.0],
    });
    let crossing_carrier = CarrierEquation::Plane(PlaneEquation {
        origin: [0.0, 0.0, 0.0],
        normal: [1.0, 0.0, 0.0],
    });
    assert_eq!(
        ({
            let arena = cadmpeg_core::decode::DecodeArena::new();
            let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
                &[],
                &arena,
                &cadmpeg_core::decode::DecodePolicy::service(),
            )
            .expect("root");
            pcurve_plane_carrier_status(
                &ctx,
                &surface,
                face_carrier,
                crossing_carrier,
                [[0.0, 0.0], [0.0, 1.0]],
            )
        })
        .expect("compute the pcurve plane carrier status"),
        PcurveCarrierStatus::Validated,
    );
    assert_eq!(
        ({
            let arena = cadmpeg_core::decode::DecodeArena::new();
            let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
                &[],
                &arena,
                &cadmpeg_core::decode::DecodePolicy::service(),
            )
            .expect("root");
            pcurve_plane_carrier_status(
                &ctx,
                &surface,
                face_carrier,
                crossing_carrier,
                [[0.0, 0.0], [1.0, 0.0]],
            )
        })
        .expect("compute the pcurve plane carrier status"),
        PcurveCarrierStatus::Rejected,
    );
    assert_eq!(
        ({
            let arena = cadmpeg_core::decode::DecodeArena::new();
            let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
                &[],
                &arena,
                &cadmpeg_core::decode::DecodePolicy::service(),
            )
            .expect("root");
            pcurve_plane_carrier_status(
                &ctx,
                &surface,
                face_carrier,
                CarrierEquation::Plane(PlaneEquation {
                    origin: [0.0, 0.0, 1.0],
                    normal: [0.0, 0.0, 1.0],
                }),
                [[0.0, 0.0], [0.0, 1.0]],
            )
        })
        .expect("compute the pcurve plane carrier status"),
        PcurveCarrierStatus::Unknown(PcurveCarrierUnknownReason::ParallelPlanePair),
    );
}

#[test]
fn positional_pcurve_endpoint_agreement_uses_stored_sample_precision() {
    let mut scan = crate::test_support::empty_container_scan();
    scan.curves
        .topology_rows
        .push(crate::curve::CurveTopologyRow {
            id: 7,
            type_byte: 0,
            feature_id: 0,
            directions: [0x01, 0xf6],
            faces: [std::num::NonZeroU32::new(10), std::num::NonZeroU32::new(11)],
            next_edges: [7, 7],
            offset: 0,
        });
    scan.curves.pcurves.push(crate::curve::PcurveEndpoints {
        curve_id: 7,
        faces: [10, 11].map(std::num::NonZeroU32::new),
        face_0_endpoints: [[0.0, 1.0], [0.0, 3.0]],
        face_1_endpoints: [[1.0 + 5.0e-8, 0.0], [3.0 + 5.0e-8, 0.0]],
        offset: 0,
    });
    let mut ir = CadIr::empty();
    ir.geometry.surfaces.extend([
        Surface {
            id: SurfaceId::mint("creo:visibgeom:surface#10".to_string()).expect("identity grammar"),
            geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                    Point3::new(0.0, 0.0, 0.0),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                )
                .expect("valid PlaneSurface fixture"),
            )),
            source_object: None,
        },
        Surface {
            id: SurfaceId::mint("creo:visibgeom:surface#11".to_string()).expect("identity grammar"),
            geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                    Point3::new(0.0, 0.0, 0.0),
                    Vector3::new(1.0, 0.0, 0.0),
                    Vector3::new(0.0, 1.0, 0.0),
                )
                .expect("valid PlaneSurface fixture"),
            )),
            source_object: None,
        },
    ]);
    let (evidence, diagnostics) = crate::decode::with_service_context(|ctx| {
        pcurve_edge_endpoint_evidence_with_diagnostics(
            ctx,
            &scan,
            &ir,
            &crate::decode::source_carriers::SourceUnitCarriers::default(),
        )
    })
    .expect("resolve positional pcurve endpoints at stored precision");
    assert_eq!(
        evidence.get(&7).map(|value| value.points),
        Some([[0.0, 1.0, 0.0], [0.0, 3.0, 0.0]])
    );
    assert_eq!(diagnostics.accepted_records, 1);
}

#[test]
fn pcurve_carrier_join_keeps_one_valid_face_path() {
    let mut scan = crate::test_support::empty_container_scan();
    scan.curves
        .topology_rows
        .push(crate::curve::CurveTopologyRow {
            id: 7,
            type_byte: 0,
            feature_id: 0,
            directions: [0x01, 0xf6],
            faces: [std::num::NonZeroU32::new(10), std::num::NonZeroU32::new(11)],
            next_edges: [7, 7],
            offset: 0,
        });
    scan.curves.pcurves.push(crate::curve::PcurveEndpoints {
        curve_id: 7,
        faces: [10, 11].map(std::num::NonZeroU32::new),
        face_0_endpoints: [[0.0, 0.0], [0.0, 1.0]],
        face_1_endpoints: [[0.0, 0.0], [0.0, 1.0]],
        offset: 0,
    });
    let mut ir = CadIr::empty();
    ir.geometry.surfaces.extend([
        Surface {
            id: SurfaceId::mint("creo:visibgeom:surface#10".to_string()).expect("identity grammar"),
            geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                    Point3::new(0.0, 0.0, 0.0),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                )
                .expect("valid PlaneSurface fixture"),
            )),
            source_object: None,
        },
        Surface {
            id: SurfaceId::mint("creo:visibgeom:surface#11".to_string()).expect("identity grammar"),
            geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                    Point3::new(0.0, 0.0, 0.0),
                    Vector3::new(1.0, 0.0, 0.0),
                    Vector3::new(0.0, 1.0, 0.0),
                )
                .expect("valid PlaneSurface fixture"),
            )),
            source_object: None,
        },
    ]);

    let (evidence, diagnostics) = crate::decode::with_service_context(|ctx| {
        pcurve_edge_endpoint_evidence_with_diagnostics(
            ctx,
            &scan,
            &ir,
            &crate::decode::source_carriers::SourceUnitCarriers::default(),
        )
    })
    .expect("resolve the pcurve edge endpoint evidence");
    assert_eq!(
        evidence.get(&7).map(|value| (value.points, value.complete)),
        Some(([[0.0, 0.0, 0.0], [0.0, 1.0, 0.0]], false)),
    );
    assert_eq!(diagnostics.carrier_validated_paths, 1);
    assert_eq!(diagnostics.carrier_rejected_paths, 1);
    assert_eq!(diagnostics.carrier_rejected_records, 0);
    assert_eq!(diagnostics.accepted_records, 1);
}

#[test]
fn support_apex_cone_mirror_is_selected_by_plane_endpoint_witness() {
    let current = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(
        cadmpeg_ir::geometry::analytic::ConeSurface::try_new(
            Point3::new(1.0, 0.0, 0.0),
            Vector3::new(-1.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, -1.0),
            0.0,
            1.0,
            std::f64::consts::FRAC_PI_4,
        )
        .expect("valid ConeSurface fixture"),
    ));
    let mirrored = mirrored_support_apex_cone(&current).expect("support cone mirror");
    let plane = PlaneEquation {
        origin: [-0.5, 0.0, 0.0],
        normal: [1.0, 0.0, 0.0],
    };
    let perpendicular_plane = PlaneEquation {
        origin: [0.0, 0.0, 0.5],
        normal: [0.0, 0.0, 1.0],
    };
    let endpoints = [[0.0, 0.5], [std::f64::consts::PI, 0.5]];

    assert!(!({
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
            &[],
            &arena,
            &cadmpeg_core::decode::DecodePolicy::service(),
        )
        .expect("root");
        support_cone_witness_matches(&ctx, &current, endpoints, plane)
    })
    .expect("check support cone witness matches"));
    assert!(({
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
            &[],
            &arena,
            &cadmpeg_core::decode::DecodePolicy::service(),
        )
        .expect("root");
        support_cone_witness_matches(&ctx, &mirrored, endpoints, plane)
    })
    .expect("check support cone witness matches"));
    let perpendicular_endpoints = [[std::f64::consts::PI, 0.5]; 2];
    assert!(({
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
            &[],
            &arena,
            &cadmpeg_core::decode::DecodePolicy::service(),
        )
        .expect("root");
        support_cone_witness_matches(&ctx, &current, perpendicular_endpoints, perpendicular_plane)
    })
    .expect("check support cone witness matches"));
    assert!(({
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
            &[],
            &arena,
            &cadmpeg_core::decode::DecodePolicy::service(),
        )
        .expect("root");
        support_cone_witness_matches(
            &ctx,
            &mirrored,
            perpendicular_endpoints,
            perpendicular_plane,
        )
    })
    .expect("check support cone witness matches"));
}

#[test]
fn a_zero_half_angle_apex_cone_is_not_a_support_apex_cone() {
    let degenerate = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(
        cadmpeg_ir::geometry::analytic::ConeSurface::try_new(
            Point3::new(1.0, 0.0, 0.0),
            Vector3::new(-1.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, -1.0),
            0.0,
            1.0,
            0.0,
        )
        .expect("valid ConeSurface fixture"),
    ));

    assert!(mirrored_support_apex_cone(&degenerate).is_none());
}

#[test]
fn an_apex_cone_mirrors_on_every_frame_the_ir_admits() {
    // `OrthonormalFrame3` admits a unit length and an orthogonality within 1e-9. This axis
    // is 5e-10 long of unit and this reference is 5e-10 out of square with it, so both sit
    // inside that admission and outside the 1e-10 the module applies to native record
    // directions.
    let slack = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(
        cadmpeg_ir::geometry::analytic::ConeSurface::try_new(
            Point3::new(1.0, 0.0, 0.0),
            Vector3::new(-1.0 - 5.0e-10, 0.0, 0.0),
            Vector3::new(5.0e-10, 0.0, -1.0 - 5.0e-10),
            0.0,
            1.0,
            std::f64::consts::FRAC_PI_4,
        )
        .expect("valid ConeSurface fixture"),
    ));
    let expected = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(
        cadmpeg_ir::geometry::analytic::ConeSurface::try_new(
            Point3::new(-1.0, 0.0, 0.0),
            Vector3::new(1.0 + 5.0e-10, 0.0, 0.0),
            Vector3::new(5.0e-10, 0.0, -1.0 - 5.0e-10),
            0.0,
            1.0,
            std::f64::consts::FRAC_PI_4,
        )
        .expect("valid ConeSurface fixture"),
    ));

    assert_eq!(mirrored_support_apex_cone(&slack), Some(expected));
}

#[test]
fn linear_pcurve_carrier_accepts_near_constant_torus_and_sphere_endpoints() {
    let torus = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(
        cadmpeg_ir::geometry::analytic::TorusSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            5.0,
            1.0,
        )
        .expect("valid torus fixture"),
    ));
    let sphere = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(
        cadmpeg_ir::geometry::analytic::SphereSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            2.0,
        )
        .expect("valid sphere fixture"),
    ));
    crate::decode::with_service_context(|ctx| {
        for (surface, endpoints) in [
            (&torus, [[0.0, 0.5], [1.0, 0.5 + 1.0e-9]]),
            (&sphere, [[0.0, 0.5], [0.5, 0.5 + 1.0e-9]]),
        ] {
            let carrier = super::linear_pcurve_carrier(ctx, surface, endpoints)?
                .expect("near-constant angular endpoint produces a ring circle");
            assert!(matches!(
                carrier,
                CurveGeometry::Solved(SolvedCurveGeometry::Circle(_))
            ));
        }
        Ok::<(), cadmpeg_core::CodecError>(())
    })
    .expect("linear pcurve carriers evaluate");
}

/// A plane whose origin is the largest finite x coordinate: the pcurve
/// point u = MAX lifts to a point without a finite x, and u = -MAX lifts
/// onto the plane x = 0.
mod overflowing_and_envelope;
