// SPDX-License-Identifier: Apache-2.0

use super::{
    transfer_display_tessellations, transfer_placed_plane_surfaces_into_ir, transfer_placed_planes,
};
use crate::container::{scan_bytes_ok, ContainerScan};
use crate::decode::source_carriers::SourceUnitCarriers;
use crate::legacy::PrincipalUnitSystem;
use crate::primdata::PrimitiveTriangleStrip;
use crate::scalar::PlaneSupportFrameLayout;
use crate::surface::{LocalSystemClassification, PlaneLocalSystem};
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::scalar::FiniteVector;
use cadmpeg_ir::scalar::PositiveReal;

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

fn push_support_plane(scan: &mut ContainerScan<'_>, surface_id: u32, slots: [Option<f64>; 12]) {
    scan.planes.local_systems.push(PlaneLocalSystem {
        surface_id,
        body: Vec::new(),
        slots,
        layout: Some(PlaneSupportFrameLayout::SupportTriples),
        classification: LocalSystemClassification::Simple,
        row_offset: 0,
        offset: 0,
    });
}

fn transfer_surface_planes(
    scan: &ContainerScan<'_>,
    ir: &mut CadIr,
    source_carriers: &mut SourceUnitCarriers,
) -> Result<Vec<cadmpeg_ir::report::loss::LossNote>, CodecError> {
    let mut losses = Vec::new();
    crate::decode::with_service_context(|ctx| {
        transfer_placed_plane_surfaces_into_ir(
            ctx,
            scan,
            ir,
            &mut cadmpeg_ir::AnnotationBuilder::new(),
            &mut losses,
            source_carriers,
        )
    })?;
    Ok(losses)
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
        &mut Vec::new(),
    )
    .expect_err("three vertices exceed one retained byte");
    assert!(matches!(error, CodecError::ResourceLimit(_)));
    assert!(ir.model.tessellations.is_empty());
}

#[test]
fn positional_plane_cross_overflow_loses_that_plane() {
    let a = f64::from_bits(0x5fed_817d_bb14_96d1);
    let b = f64::from_bits(0x5fd8_c57e_64a4_a42f);
    let mut scan = scan_bytes_ok(crate::test_support::build_prt("plane", &[]));
    push_support_plane(
        &mut scan,
        17,
        [a, b, 0.0, -b, a, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0].map(Some),
    );
    push_support_plane(
        &mut scan,
        18,
        [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0].map(Some),
    );
    let mut ir = CadIr::empty();
    let losses = transfer_surface_planes(&scan, &mut ir, &mut SourceUnitCarriers::default())
        .expect("one plane outside the number range does not stop the decode");
    assert_eq!(
        losses.iter().map(|loss| &loss.code).collect::<Vec<_>>(),
        [&crate::loss::CreoLossCode::PlaneLocalSystemUnresolved.kind()]
    );
    assert_eq!(
        ir.geometry
            .surfaces
            .iter()
            .map(|surface| surface.id.as_str())
            .collect::<Vec<_>>(),
        ["creo:visibgeom:surface#18"]
    );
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
    let scale = PositiveReal::new(25.4).expect("inch scale");
    let mut source_carriers = SourceUnitCarriers::new(Some(scale));
    transfer_surface_planes(&scan, &mut ir, &mut source_carriers).expect("placed plane transfer");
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
fn first_instance_prototype_chart_takes_precedence_over_a_neutral_outline_chart() {
    let mut scan = scan_bytes_ok(crate::test_support::build_prt("plane", &[]));
    scan.planes.outlines.push(crate::surface::OutlinePlane {
        surface_id: 17,
        origin: [0.0, 0.0, 2.0],
        normal: cadmpeg_ir::scalar::UnitVector3::Z_AXIS,
        u_axis: cadmpeg_ir::scalar::UnitVector3::X_AXIS,
        offset: 5,
    });
    let frame = |height: f64, axis: [f64; 3]| ([0.0, 0.0, height], axis, [-1.0, 0.0, 0.0]);
    for (frames, placed, assumed) in [
        (std::collections::BTreeMap::new(), true, 0),
        (
            std::collections::BTreeMap::from([(17, frame(2.0, [0.0, 0.0, 1.0]))]),
            false,
            0,
        ),
        (
            std::collections::BTreeMap::from([(17, frame(2.0, [0.0, 0.0, -1.0]))]),
            false,
            0,
        ),
        (
            std::collections::BTreeMap::from([(17, frame(3.0, [0.0, 0.0, 1.0]))]),
            true,
            1,
        ),
        (
            std::collections::BTreeMap::from([(17, frame(2.0, [1.0, 0.0, 0.0]))]),
            true,
            1,
        ),
        (
            std::collections::BTreeMap::from([(18, frame(2.0, [0.0, 0.0, 1.0]))]),
            true,
            0,
        ),
    ] {
        let mut ir = CadIr::empty();
        let mut losses = Vec::new();
        crate::decode::with_service_context(|ctx| {
            transfer_placed_planes(
                ctx,
                &scan,
                &frames,
                &mut ir,
                &mut cadmpeg_ir::AnnotationBuilder::new(),
                &mut losses,
                &mut SourceUnitCarriers::default(),
            )
        })
        .expect("plane transfer");
        assert_eq!(ir.geometry.surfaces.len(), usize::from(placed));
        assert_eq!(losses.len(), assumed);
        assert!(losses
            .iter()
            .all(|loss| loss.code == crate::loss::CreoLossCode::PlaneOutlineAssumed.kind()));
    }
}

#[test]
fn datum_planes_that_share_an_id_give_no_carrier() {
    let mut scan = crate::test_support::empty_container_scan();
    scan.planes.datums = [(4, 1.0), (4, 2.0), (6, 3.0)]
        .map(|(id, offset)| {
            crate::datum::DatumPlaneRecord::new(
                id,
                1,
                crate::datum::DatumPlane::new(crate::axis::Axis::Z, offset).expect("datum plane"),
                offset,
                [[Some(0.0); 2]; 2],
                0,
            )
            .expect("datum plane record")
        })
        .to_vec();
    let mut ir = cadmpeg_ir::document::CadIr::empty();
    let mut losses = Vec::new();
    crate::decode::with_service_context(|ctx| {
        super::transfer_datum_plane_surfaces(
            ctx,
            &scan,
            &mut ir,
            &mut cadmpeg_ir::AnnotationBuilder::new(),
            &mut losses,
            &mut crate::decode::source_carriers::SourceUnitCarriers::default(),
        )
    })
    .expect("transfer datum planes");
    let ambiguous = crate::loss::CreoLossCode::VisibGeomSurfaceAmbiguous.kind();
    assert_eq!(
        losses.iter().map(|loss| &loss.code).collect::<Vec<_>>(),
        [&ambiguous, &ambiguous]
    );
    let ids: Vec<_> = ir
        .geometry
        .surfaces
        .iter()
        .map(|surface| surface.id.as_str())
        .collect();
    assert_eq!(ids, ["creo:actdatums:surface#6"]);
}

#[test]
fn a_small_circle_with_uneven_stored_ends_is_transferred() {
    let mut scan = crate::test_support::empty_container_scan();
    let point =
        |point: [f64; 3]| cadmpeg_ir::scalar::FinitePoint3::new(point.into()).expect("point");
    scan.references.circles.push(
        crate::reference::ReferenceCircle::try_new(
            7,
            crate::reference::ReferenceCircleCenter::Diameter,
            cadmpeg_ir::scalar::PositiveLength::new(0.02).expect("radius"),
            cadmpeg_ir::scalar::UnitVector3::Z_AXIS,
            [point([0.0, 0.0, 0.0]), point([0.04, 0.0, 1.0e-10])],
            8,
        )
        .expect("the reader admits the circle"),
    );
    let mut ir = CadIr::empty();
    crate::decode::with_service_context(|ctx| {
        super::transfer_reference_circles(
            ctx,
            &scan,
            &mut ir,
            &mut cadmpeg_ir::AnnotationBuilder::new(),
            &mut Vec::new(),
            &mut SourceUnitCarriers::default(),
        )
    })
    .expect("one circle does not stop the decode");
    assert_eq!(ir.geometry.curves.len(), 1);
}

#[test]
fn overflowing_display_strip_skips_only_the_strip_with_a_loss() {
    let scan = inch_strip(vec![[1.0e308, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]);
    let mut ir = CadIr::empty();
    let mut losses = Vec::new();
    let result = crate::decode::with_service_context(|ctx| {
        transfer_display_tessellations(
            ctx,
            &scan,
            &mut ir,
            &mut cadmpeg_ir::AnnotationBuilder::new(),
            &mut losses,
        )
    });
    assert!(
        result.is_ok(),
        "overflowing display strip must not abort model decode: {result:?}"
    );
    assert!(ir.model.tessellations.is_empty());
    assert!(losses
        .iter()
        .any(|loss| loss.code == crate::loss::CreoLossCode::TriangleStripUnread.kind()));
}

#[test]
fn degenerate_reference_circle_records_a_loss() {
    let mut scan = scan_bytes_ok(crate::test_support::build_prt("refcircle", &[]));
    let point =
        |point: [f64; 3]| cadmpeg_ir::scalar::FinitePoint3::new(point.into()).expect("point");
    scan.references.circles.push(
        crate::reference::ReferenceCircle::try_new(
            9,
            crate::reference::ReferenceCircleCenter::Stored(point([0.0, 0.0, 0.0])),
            cadmpeg_ir::scalar::PositiveLength::new(1.0e-13).expect("tiny radius"),
            cadmpeg_ir::scalar::UnitVector3::Z_AXIS,
            [point([0.0, 0.0, 0.0]), point([0.0, 0.0, 0.0])],
            12,
        )
        .expect("tiny circle accepted by ReferenceCircle::try_new"),
    );
    let built = crate::decode::with_service_context(|ctx| {
        let token = cadmpeg_ir::codec::Codec::native_token(&crate::CreoCodec);
        let classification = crate::dialect::classify(&scan)?;
        super::build_ir(ctx, token, &scan, &classification)
    })
    .expect("build_ir");
    assert!(
        built
            .transfer_losses
            .iter()
            .any(|loss| loss.code == crate::loss::CreoLossCode::ReferenceRowUnread.kind()),
        "expected ReferenceRowUnread for degenerate reference circle: {:?}",
        built.transfer_losses
    );
}

#[test]
fn stored_hole_places_leave_the_converted_geometry_unchanged() {
    use cadmpeg_ir::codec::Codec;
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../corpus/nist-pmi/creo/nist_ctc_01_asme1_rd_cr10030.prt.5");
    let mut scan = scan_bytes_ok(std::fs::read(path).expect("read corpus part"));
    let classification = crate::dialect::classify(&scan).expect("classify corpus part");
    let token = crate::CreoCodec.native_token();
    assert!(!scan.features.hole_places.is_empty());
    let placed = crate::decode::with_service_context(|ctx| {
        super::build_ir(ctx, token, &scan, &classification)
    })
    .expect("build with stored placements");
    scan.features.hole_places.clear();
    let original = crate::decode::with_service_context(|ctx| {
        super::build_ir(ctx, token, &scan, &classification)
    })
    .expect("build without stored placements");
    assert_eq!(placed.ir.geometry, original.ir.geometry);
}
