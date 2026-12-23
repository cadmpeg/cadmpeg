// SPDX-License-Identifier: Apache-2.0

use super::{
    transfer_datum_plane_surfaces, transfer_display_tessellations,
    transfer_placed_plane_surfaces_into_ir, transfer_placed_planes, transfer_reference_circles,
    transfer_reference_ellipses, transfer_reference_lines,
};
use crate::container::{scan_bytes_ok, ContainerScan};
use crate::decode::source_carriers::SourceUnitCarriers;
use crate::legacy::PrincipalUnitSystem;
use crate::primdata::PrimitiveTriangleStrip;
use crate::scalar::PlaneSupportFrameLayout;
use crate::surface::{LocalSystemClassification, PlaneLocalSystem};
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::PositiveReal;
use cadmpeg_ir::units::FiniteVector;

fn inch_strip(positions: Vec<[f64; 3]>) -> ContainerScan<'static> {
    let mut scan = scan_bytes_ok(crate::test_support::build_prt("strip", &[]));
    scan.framing.principal_unit = Some(PrincipalUnitSystem::InchPoundMassSecond);
    scan.primitives.triangle_strips.push(
        PrimitiveTriangleStrip::new(
            0,
            positions
                .into_iter()
                .map(|position| FiniteVector::new(position).expect("finite strip position"))
                .collect(),
            None,
            vec![3],
        )
        .expect("build the triangle strip"),
    );
    scan
}

#[test]
fn display_tessellation_vertices_are_in_millimeters_at_ir_admission() {
    let scan = inch_strip(vec![[1.0, 0.0, 0.0], [0.0, 2.0, 0.0], [0.0, 0.0, 4.0]]);
    let mut ir = CadIr::empty();
    let mut annotations = cadmpeg_ir::AnnotationBuilder::new();
    crate::decode::with_service_context(|ctx| {
        transfer_display_tessellations(ctx, &scan, &mut ir, &mut annotations)
            .expect("display tessellation transfer");
    });
    assert_eq!(
        ir.model.tessellations[0].vertices()[0].get(),
        Point3::new(25.4, 0.0, 0.0)
    );
    assert_eq!(
        ir.model.tessellations[0].vertices()[1].get(),
        Point3::new(0.0, 50.8, 0.0)
    );
    assert_eq!(
        ir.model.tessellations[0].vertices()[2].get(),
        Point3::new(0.0, 0.0, 101.6)
    );
    assert_eq!(
        scan.primitives.triangle_strips[0]
            .positions()
            .next()
            .expect("first vertex")
            .get(),
        [1.0, 0.0, 0.0]
    );
    assert_eq!(
        ir.model.tessellations[0].vertices()[0].get(),
        Point3::new(25.4, 0.0, 0.0)
    );
}

#[test]
fn display_tessellation_vertices_are_retained_bytes() {
    let scan = inch_strip(vec![[1.0, 0.0, 0.0], [0.0, 2.0, 0.0], [0.0, 0.0, 4.0]]);
    crate::decode::with_service_context(|ctx| {
        let available = ctx.retained_bytes_available();
        transfer_display_tessellations(
            ctx,
            &scan,
            &mut CadIr::empty(),
            &mut cadmpeg_ir::AnnotationBuilder::new(),
        )
        .expect("display tessellation transfer");
        assert_eq!(
            available - ctx.retained_bytes_available(),
            cadmpeg_core::decode::u64_from_index(
                3 * std::mem::size_of::<cadmpeg_ir::units::FinitePoint3>()
            )
        );
    });
}

#[test]
fn display_tessellation_retained_bytes_refuse_past_the_session_allowance() {
    let scan = inch_strip(vec![[1.0, 0.0, 0.0], [0.0, 2.0, 0.0], [0.0, 0.0, 4.0]]);
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let mut policy = cadmpeg_core::decode::DecodePolicy::service();
    policy.limits.max_retained_bytes = 1;
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(&[0], &arena, &policy)
        .expect("test root is admitted");
    let mut ir = CadIr::empty();
    let error = transfer_display_tessellations(
        &ctx,
        &scan,
        &mut ir,
        &mut cadmpeg_ir::AnnotationBuilder::new(),
    )
    .expect_err("three vertices exceed one retained byte");
    assert!(matches!(error, CodecError::ResourceLimit(_)));
    assert!(ir.model.tessellations.is_empty());
}

#[test]
fn display_tessellation_vertex_overflow_refuses_unrepresentable_ir() {
    let scan = inch_strip(vec![[f64::MAX, 0.0, 0.0], [0.0, 2.0, 0.0], [0.0, 0.0, 4.0]]);
    let mut ir = CadIr::empty();
    let mut annotations = cadmpeg_ir::AnnotationBuilder::new();
    crate::decode::with_service_context(|ctx| {
        let error = transfer_display_tessellations(ctx, &scan, &mut ir, &mut annotations)
            .expect_err("scaled display vertex overflows");
        assert!(matches!(error, CodecError::NotImplemented(_)));
        assert!(ir.model.tessellations.is_empty());
    });
}

#[test]
fn display_shaded_strip_keeps_vertex_normals() {
    let mut shaded = inch_strip(vec![[1.0, 0.0, 0.0], [0.0, 2.0, 0.0], [0.0, 0.0, 4.0]]);
    shaded.primitives.triangle_strips[0] = PrimitiveTriangleStrip::new(
        0,
        shaded.primitives.triangle_strips[0]
            .positions()
            .copied()
            .collect(),
        Some(vec![
            FiniteVector::new([0.0, 0.0, 1.0])
                .expect("finite normal");
            3
        ]),
        vec![3],
    )
    .expect("service");
    let mut ir = CadIr::empty();
    crate::decode::with_service_context(|ctx| {
        transfer_display_tessellations(
            ctx,
            &shaded,
            &mut ir,
            &mut cadmpeg_ir::AnnotationBuilder::new(),
        )
        .expect("shaded strip transfer");
    });
    assert!(matches!(
        ir.model.tessellations[0].mesh(),
        cadmpeg_ir::tessellation::TessellationMesh::ShadedStrips { .. }
    ));
    assert_eq!(ir.model.tessellations[0].vertex_normals().len(), 3);
}

#[test]
fn display_strip_short_lengths_and_overflow_are_rejected() {
    assert!(PrimitiveTriangleStrip::new(
        0,
        vec![FiniteVector::new([1.0, 0.0, 0.0]).expect("finite"); 3],
        None,
        vec![2]
    )
    .is_none());
    let overflow = inch_strip(vec![[f64::MAX, 0.0, 0.0], [0.0, 2.0, 0.0], [0.0, 0.0, 4.0]]);
    let error = crate::decode::with_service_context(|ctx| {
        transfer_display_tessellations(
            ctx,
            &overflow,
            &mut CadIr::empty(),
            &mut cadmpeg_ir::AnnotationBuilder::new(),
        )
    })
    .expect_err("invalid display strip was admitted");
    match error {
        CodecError::Malformed(message) | CodecError::NotImplemented(message) => {
            assert_eq!(
                message,
                "SolidPrimdata display triangle strip at byte 0 has a vertex that cannot be represented in millimeters"
            );
        }
        error => panic!("unexpected display strip result: {error:?}"),
    }
}

#[test]
fn positional_plane_cross_overflow_refuses_at_ir_transfer() {
    let a = f64::from_bits(0x5fed_817d_bb14_96d1);
    let b = f64::from_bits(0x5fd8_c57e_64a4_a42f);
    let mut scan = scan_bytes_ok(crate::test_support::build_prt("plane", &[]));
    scan.planes.local_systems.push(PlaneLocalSystem {
        surface_id: 17,
        body: Vec::new(),
        slots: [a, b, 0.0, -b, a, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0].map(Some),
        layout: Some(PlaneSupportFrameLayout::SupportTriples),
        classification: LocalSystemClassification::Simple,
        row_offset: 0,
        offset: 0,
    });
    let mut ir = CadIr::empty();
    let mut annotations = cadmpeg_ir::AnnotationBuilder::new();
    crate::decode::with_service_context(|ctx| {
        let error = transfer_placed_plane_surfaces_into_ir(
            ctx,
            &scan,
            &mut ir,
            &mut annotations,
            &mut SourceUnitCarriers::default(),
        )
        .expect_err("finite plane support cross overflows the frame");
        assert!(matches!(error, CodecError::NotImplemented(_)));
        assert!(ir.geometry.surfaces.is_empty());
    });
}

#[test]
fn positional_plane_missing_slots_remain_unplaced() {
    let mut scan = scan_bytes_ok(crate::test_support::build_prt("plane", &[]));
    let mut slots = [Some(0.0); 12];
    slots[0] = None;
    scan.planes.local_systems.push(PlaneLocalSystem {
        surface_id: 17,
        body: Vec::new(),
        slots,
        layout: Some(PlaneSupportFrameLayout::SupportTriples),
        classification: LocalSystemClassification::Simple,
        row_offset: 0,
        offset: 0,
    });
    let mut ir = CadIr::empty();
    let mut annotations = cadmpeg_ir::AnnotationBuilder::new();
    crate::decode::with_service_context(|ctx| {
        transfer_placed_plane_surfaces_into_ir(
            ctx,
            &scan,
            &mut ir,
            &mut annotations,
            &mut SourceUnitCarriers::default(),
        )
        .expect("a missing support slot does not define a frame");
        assert!(ir.geometry.surfaces.is_empty());
    });
}

#[test]
fn nonvisible_plane_envelope_transfers_in_novisgeom_namespace() {
    let mut scan = scan_bytes_ok(crate::test_support::build_prt("plane", &[]));
    scan.surfaces
        .nonvisible_rows
        .push(crate::surface::SurfaceRow {
            id: 17,
            kind: crate::surface::SurfaceKind::Plane,
            feature_id: 1,
            reversed: false,
            boundary_type: crate::surface::BoundaryType::CodeF6,
            next_surface: 0,
            offset: 0,
        });
    scan.planes
        .nonvisible_envelopes
        .push(crate::surface::PlaneEnvelopeRecord {
            surface_id: 17,
            body: Vec::new(),
            envelope: crate::surface::PlaneEnvelope::Standard {
                bounds_2d: [[Some(0.0), Some(0.0)], [Some(1.0), Some(1.0)]],
                corners_3d: [
                    [Some(5.5), Some(14.7), Some(-13.0)],
                    [Some(5.5), Some(18.0), Some(30.0)],
                ],
            },
            corner_coordinate_equal: [Some(true), Some(false), Some(false)],
            scalar_tokens: Vec::new(),
            row_offset: 0,
            offset: 0,
        });
    let mut ir = CadIr::empty();
    let mut annotations = cadmpeg_ir::AnnotationBuilder::new();
    crate::decode::with_service_context(|ctx| {
        transfer_placed_plane_surfaces_into_ir(
            ctx,
            &scan,
            &mut ir,
            &mut annotations,
            &mut SourceUnitCarriers::default(),
        )
        .expect("nonvisible plane transfer");
    });
    let Some(cadmpeg_ir::geometry::SurfaceGeometry::Solved(
        cadmpeg_ir::geometry::SolvedSurfaceGeometry::Plane(plane),
    )) = ir
        .geometry
        .surfaces
        .first()
        .map(|surface| &surface.geometry)
    else {
        panic!("nonvisible plane was not admitted");
    };
    assert_eq!(
        ir.geometry.surfaces[0].id.as_str(),
        "creo:novisgeom:surface#17"
    );
    assert_eq!(
        ir.geometry.surfaces[0]
            .source_object
            .as_ref()
            .map(|source| source.object_id.as_str()),
        Some("NovisGeom:17")
    );
    assert_eq!(plane.origin().get(), Point3::new(5.5, 14.7, -13.0));
    assert_eq!(*plane.frame().axis().as_raw(), Vector3::new(1.0, 0.0, 0.0));
}

#[test]
fn placed_plane_origin_is_in_millimeters_at_ir_admission() {
    let mut payload = b"srf_array\0\xf8\x01".to_vec();
    crate::test_support::push_generated_plane_row(
        &mut payload,
        18,
        false,
        [0.0, 1.0, 0.0],
        [0.0, 0.0, 1.0],
        [1.0, 0.0, 0.0],
    );
    payload.extend_from_slice(b"crv_array\0\xf3\xf8\0");
    let mut scan = scan_bytes_ok(crate::test_support::build_prt(
        "plane",
        &[("ND:0:VisibGeom:0", payload)],
    ));
    scan.framing.principal_unit = Some(PrincipalUnitSystem::InchPoundMassSecond);
    let mut ir = CadIr::empty();
    let mut annotations = cadmpeg_ir::AnnotationBuilder::new();
    let scale = PositiveReal::new(25.4).expect("inch scale");
    let mut source_carriers = SourceUnitCarriers::new(Some(scale));
    crate::decode::with_service_context(|ctx| {
        transfer_placed_plane_surfaces_into_ir(
            ctx,
            &scan,
            &mut ir,
            &mut annotations,
            &mut source_carriers,
        )
        .expect("placed plane transfer");
    });
    let Some(cadmpeg_ir::geometry::SurfaceGeometry::Solved(
        cadmpeg_ir::geometry::SolvedSurfaceGeometry::Plane(plane),
    )) = ir
        .geometry
        .surfaces
        .first()
        .map(|surface| &surface.geometry)
    else {
        panic!("placed plane was not admitted");
    };
    assert_eq!(plane.origin().get(), Point3::new(25.4, 0.0, 0.0));
    let carriers = crate::decode::with_service_context(|ctx| {
        crate::decode::analytic::carriers::placed_carriers(ctx, &scan, &ir, &source_carriers)
    })
    .expect("resolve the placed carriers");
    let Some(crate::decode::analytic::equations::CarrierEquation::Plane(source_plane)) =
        carriers.get(&18)
    else {
        panic!("placed plane was lost before native topology transfer");
    };
    assert_eq!(source_plane.origin, [1.0, 0.0, 0.0]);
    let Some(cadmpeg_ir::geometry::SurfaceGeometry::Solved(
        cadmpeg_ir::geometry::SolvedSurfaceGeometry::Plane(plane),
    )) = ir
        .geometry
        .surfaces
        .first()
        .map(|surface| &surface.geometry)
    else {
        panic!("placed plane changed family");
    };
    assert_eq!(plane.origin().get(), Point3::new(25.4, 0.0, 0.0));
}

#[test]
fn placed_plane_scaled_origin_overflow_refuses_unrepresentable_ir() {
    let mut scan = scan_bytes_ok(crate::test_support::build_prt("plane", &[]));
    scan.planes.local_systems.push(PlaneLocalSystem {
        surface_id: 18,
        body: Vec::new(),
        slots: [
            1.0,
            0.0,
            0.0,
            0.0,
            1.0,
            0.0,
            0.0,
            0.0,
            0.0,
            f64::MAX,
            0.0,
            0.0,
        ]
        .map(Some),
        layout: Some(PlaneSupportFrameLayout::SupportTriples),
        classification: LocalSystemClassification::Simple,
        row_offset: 0,
        offset: 0,
    });
    scan.framing.principal_unit = Some(PrincipalUnitSystem::InchPoundMassSecond);
    let mut ir = CadIr::empty();
    let mut annotations = cadmpeg_ir::AnnotationBuilder::new();
    let mut source_carriers = SourceUnitCarriers::new(PositiveReal::new(25.4));
    crate::decode::with_service_context(|ctx| {
        let error = transfer_placed_plane_surfaces_into_ir(
            ctx,
            &scan,
            &mut ir,
            &mut annotations,
            &mut source_carriers,
        )
        .expect_err("the millimeter plane origin is not representable");
        assert!(matches!(error, CodecError::NotImplemented(_)), "{error}");
    });
    assert!(ir.geometry.surfaces.is_empty());
}

fn inch_datum_plane(offset: f64) -> ContainerScan<'static> {
    let mut scan = scan_bytes_ok(crate::test_support::build_prt("datum", &[]));
    scan.framing.principal_unit = Some(PrincipalUnitSystem::InchPoundMassSecond);
    scan.planes.datums.push(
        crate::datum::DatumPlaneRecord::new(
            5,
            1,
            crate::datum::DatumPlane::new(crate::axis::Axis::X, offset)
                .expect("valid datum fixture"),
            offset,
            [[Some(0.0); 2]; 2],
            0,
        )
        .expect("valid datum fixture"),
    );
    scan
}

#[test]
fn datum_plane_origin_is_in_millimeters_at_ir_admission() {
    let scan = inch_datum_plane(1.0);
    let mut ir = CadIr::empty();
    let mut annotations = cadmpeg_ir::AnnotationBuilder::new();
    let scale = PositiveReal::new(25.4).expect("inch scale");
    let mut source_carriers = SourceUnitCarriers::new(Some(scale));
    crate::decode::with_service_context(|ctx| {
        transfer_datum_plane_surfaces(ctx, &scan, &mut ir, &mut annotations, &mut source_carriers)
            .expect("datum plane transfer");
    });
    let surface = ir.geometry.surfaces.first().expect("datum surface");
    let cadmpeg_ir::geometry::SurfaceGeometry::Solved(
        cadmpeg_ir::geometry::SolvedSurfaceGeometry::Plane(plane),
    ) = &surface.geometry
    else {
        panic!("datum plane changed family");
    };
    assert_eq!(plane.origin().get(), Point3::new(25.4, 0.0, 0.0));
    let cadmpeg_ir::geometry::SurfaceGeometry::Solved(
        cadmpeg_ir::geometry::SolvedSurfaceGeometry::Plane(source_plane),
    ) = source_carriers.surface_geometry(surface)
    else {
        panic!("source datum plane changed family");
    };
    assert_eq!(source_plane.origin().get(), Point3::new(1.0, 0.0, 0.0));
    let cadmpeg_ir::geometry::SurfaceGeometry::Solved(
        cadmpeg_ir::geometry::SolvedSurfaceGeometry::Plane(plane),
    ) = &ir.geometry.surfaces[0].geometry
    else {
        panic!("datum plane changed family");
    };
    assert_eq!(plane.origin().get(), Point3::new(25.4, 0.0, 0.0));
}

#[test]
fn datum_plane_scaled_origin_overflow_refuses_unrepresentable_ir() {
    let scan = inch_datum_plane(f64::MAX);
    let mut ir = CadIr::empty();
    let mut annotations = cadmpeg_ir::AnnotationBuilder::new();
    let mut source_carriers = SourceUnitCarriers::new(PositiveReal::new(25.4));
    crate::decode::with_service_context(|ctx| {
        let error = transfer_datum_plane_surfaces(
            ctx,
            &scan,
            &mut ir,
            &mut annotations,
            &mut source_carriers,
        )
        .expect_err("millimeter datum origin cannot be represented");
        assert!(matches!(error, CodecError::NotImplemented(_)), "{error}");
    });
    assert!(ir.geometry.surfaces.is_empty());
}

#[test]
fn reference_line_origin_is_in_millimeters_at_ir_admission() {
    let mut scan = scan_bytes_ok(crate::test_support::build_prt("reference", &[]));
    scan.references.lines.push(
        crate::reference::ReferenceLine::try_new(
            crate::reference::ReferenceLineKind::Line,
            cadmpeg_ir::units::FinitePoint3::new(Point3::new(1.0, 0.0, 0.0))
                .expect("finite source point"),
            cadmpeg_ir::units::FinitePoint3::new(Point3::new(2.0, 0.0, 0.0))
                .expect("finite source point"),
            0,
        )
        .expect("checked reference geometry"),
    );
    let mut ir = CadIr::empty();
    let mut carriers = SourceUnitCarriers::new(PositiveReal::new(25.4));
    crate::decode::with_service_context(|ctx| {
        transfer_reference_lines(
            ctx,
            &scan,
            &mut ir,
            &mut cadmpeg_ir::AnnotationBuilder::new(),
            &mut carriers,
        )
        .expect("reference line transfer");
    });
    let curve = ir.geometry.curves.first().expect("reference line");
    let CurveGeometry::Solved(SolvedCurveGeometry::Line(line)) = &curve.geometry else {
        panic!("reference line changed family");
    };
    assert_eq!(line.origin().get(), Point3::new(25.4, 0.0, 0.0));
    let CurveGeometry::Solved(SolvedCurveGeometry::Line(source_line)) =
        carriers.curve_geometry(curve)
    else {
        panic!("source reference line changed family");
    };
    assert_eq!(source_line.origin().get(), Point3::new(1.0, 0.0, 0.0));
    let CurveGeometry::Solved(SolvedCurveGeometry::Line(line)) = &ir.geometry.curves[0].geometry
    else {
        panic!("reference line changed family");
    };
    assert_eq!(line.origin().get(), Point3::new(25.4, 0.0, 0.0));
}

#[test]
fn reference_line_scaled_origin_overflow_refuses_before_ir_admission() {
    let mut scan = scan_bytes_ok(crate::test_support::build_prt("reference", &[]));
    scan.references.lines.push(
        crate::reference::ReferenceLine::try_new(
            crate::reference::ReferenceLineKind::Line,
            cadmpeg_ir::units::FinitePoint3::new(Point3::new(f64::MAX, 0.0, 0.0))
                .expect("finite source point"),
            cadmpeg_ir::units::FinitePoint3::new(Point3::new(f64::MAX, 1.0, 0.0))
                .expect("finite source point"),
            0,
        )
        .expect("checked reference geometry"),
    );
    let mut ir = CadIr::empty();
    let mut carriers = SourceUnitCarriers::new(PositiveReal::new(25.4));
    crate::decode::with_service_context(|ctx| {
        let error = transfer_reference_lines(
            ctx,
            &scan,
            &mut ir,
            &mut cadmpeg_ir::AnnotationBuilder::new(),
            &mut carriers,
        )
        .expect_err("millimeter origin cannot be represented");
        assert!(matches!(error, CodecError::NotImplemented(_)), "{error}");
    });
    assert!(ir.geometry.curves.is_empty());
}

#[test]
fn reference_circle_radius_is_in_millimeters_at_ir_admission() {
    let mut scan = scan_bytes_ok(crate::test_support::build_prt("reference", &[]));
    scan.references.circles.push(
        crate::reference::ReferenceCircle::try_new(
            7,
            crate::reference::ReferenceCircleCenter::Stored(
                cadmpeg_ir::units::FinitePoint3::new(Point3::new(1.0, 0.0, 0.0))
                    .expect("finite center"),
            ),
            cadmpeg_ir::scalar::PositiveLength::new(2.0).expect("positive radius"),
            cadmpeg_ir::units::UnitVector3::new([0.0, 0.0, 1.0].into()).expect("unit axis"),
            [
                cadmpeg_ir::units::FinitePoint3::new(Point3::new(3.0, 0.0, 0.0))
                    .expect("finite start"),
                cadmpeg_ir::units::FinitePoint3::new(Point3::new(-1.0, 0.0, 0.0))
                    .expect("on-circle end"),
            ],
            0,
        )
        .expect("checked reference geometry"),
    );
    let mut ir = CadIr::empty();
    let mut carriers = SourceUnitCarriers::new(PositiveReal::new(25.4));
    crate::decode::with_service_context(|ctx| {
        transfer_reference_circles(
            ctx,
            &scan,
            &mut ir,
            &mut cadmpeg_ir::AnnotationBuilder::new(),
            &mut carriers,
        )
        .expect("reference circle transfer");
    });
    let curve = ir.geometry.curves.first().expect("reference circle");
    let CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle)) = &curve.geometry else {
        panic!("reference circle changed family");
    };
    assert_eq!(circle.center().get(), Point3::new(25.4, 0.0, 0.0));
    assert_eq!(circle.radius().get(), 50.8);
    let CurveGeometry::Solved(SolvedCurveGeometry::Circle(source_circle)) =
        carriers.curve_geometry(curve)
    else {
        panic!("source reference circle changed family");
    };
    assert_eq!(source_circle.radius().get(), 2.0);
}

#[test]
fn reference_ellipse_radii_are_in_millimeters_at_ir_admission() {
    let mut scan = scan_bytes_ok(crate::test_support::build_prt("reference", &[]));
    scan.references.ellipses.push(
        crate::reference::ReferenceEllipse::try_new(
            8,
            cadmpeg_ir::units::FinitePoint3::new(Point3::new(1.0, 0.0, 0.0))
                .expect("finite center"),
            cadmpeg_ir::units::UnitVector3::new([0.0, 0.0, 1.0].into()).expect("unit axis"),
            cadmpeg_ir::units::UnitVector3::new([1.0, 0.0, 0.0].into()).expect("unit direction"),
            [
                cadmpeg_ir::scalar::PositiveLength::new(2.0).expect("positive radius"),
                cadmpeg_ir::scalar::PositiveLength::new(1.0).expect("positive radius"),
            ],
            0,
        )
        .expect("checked reference geometry"),
    );
    let mut ir = CadIr::empty();
    let mut carriers = SourceUnitCarriers::new(PositiveReal::new(25.4));
    crate::decode::with_service_context(|ctx| {
        transfer_reference_ellipses(
            ctx,
            &scan,
            &mut ir,
            &mut cadmpeg_ir::AnnotationBuilder::new(),
            &mut carriers,
        )
        .expect("reference ellipse transfer");
    });
    let curve = ir.geometry.curves.first().expect("reference ellipse");
    let CurveGeometry::Solved(SolvedCurveGeometry::Ellipse(ellipse)) = &curve.geometry else {
        panic!("reference ellipse changed family");
    };
    assert_eq!(ellipse.center().get(), Point3::new(25.4, 0.0, 0.0));
    assert_eq!(ellipse.major_radius().get(), 50.8);
    assert_eq!(ellipse.minor_radius().get(), 25.4);
    let CurveGeometry::Solved(SolvedCurveGeometry::Ellipse(source_ellipse)) =
        carriers.curve_geometry(curve)
    else {
        panic!("source reference ellipse changed family");
    };
    assert_eq!(source_ellipse.major_radius().get(), 2.0);
}

#[test]
fn first_instance_prototype_chart_takes_precedence_over_a_neutral_outline_chart() {
    let mut scan = scan_bytes_ok(crate::test_support::build_prt("plane", &[]));
    scan.planes.outlines.push(crate::surface::OutlinePlane {
        surface_id: 17,
        origin: [0.0, 0.0, 2.0],
        normal: cadmpeg_ir::units::UnitVector3::Z_AXIS,
        u_axis: cadmpeg_ir::units::UnitVector3::X_AXIS,
        offset: 5,
    });
    let frame = |height: f64, axis: [f64; 3]| ([0.0, 0.0, height], axis, [-1.0, 0.0, 0.0]);
    for (frames, placed) in [
        (std::collections::BTreeMap::new(), true),
        (
            std::collections::BTreeMap::from([(17, frame(2.0, [0.0, 0.0, 1.0]))]),
            false,
        ),
        (
            std::collections::BTreeMap::from([(17, frame(2.0, [0.0, 0.0, -1.0]))]),
            false,
        ),
        (
            std::collections::BTreeMap::from([(17, frame(3.0, [0.0, 0.0, 1.0]))]),
            true,
        ),
        (
            std::collections::BTreeMap::from([(17, frame(2.0, [1.0, 0.0, 0.0]))]),
            true,
        ),
        (
            std::collections::BTreeMap::from([(18, frame(2.0, [0.0, 0.0, 1.0]))]),
            true,
        ),
    ] {
        let mut ir = CadIr::empty();
        crate::decode::with_service_context(|ctx| {
            transfer_placed_planes(
                ctx,
                &scan,
                &frames,
                &mut ir,
                &mut cadmpeg_ir::AnnotationBuilder::new(),
                &mut SourceUnitCarriers::default(),
            )
        })
        .expect("plane transfer");
        assert_eq!(ir.geometry.surfaces.len(), usize::from(placed));
    }
}
