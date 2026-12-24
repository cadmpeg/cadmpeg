mod binding;
mod circle;
mod evidence;
mod point_table;
mod population_merge;
mod topology_bounds;
mod transfer;

use crate::families::standard::records::StandardCurveSupport;
use cadmpeg_ir::geometry::pcurve::PcurveGeometry;
use cadmpeg_ir::geometry::{CurveGeometry, SurfaceGeometry};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::units::FinitePoint3;

fn standard_pcurve_geometry(
    surface: &SurfaceGeometry,
    support: &StandardCurveSupport,
    start: Point3,
    end: Point3,
    witness: Option<FinitePoint3>,
    edge_curve: Option<&CurveGeometry>,
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Option<(PcurveGeometry, [f64; 2])> {
    crate::test_support::with_service_context(|ctx| {
        crate::families::standard::decode::edge_geometry::standard_pcurve_geometry(
            ctx,
            surface,
            support,
            (start, end),
            witness,
            edge_curve,
            refusal,
        )
    })
    .expect("compute the standard pcurve geometry")
}

/// Asserts that `result` refuses the entity that follows the first `limit` entities.
#[track_caller]
fn assert_entity_refusal<T>(result: &Result<T, cadmpeg_core::CodecError>, limit: u64) {
    let Err(cadmpeg_core::CodecError::ResourceLimit(refusal)) = result else {
        panic!("the next entity must exceed the entity limit");
    };
    assert_eq!(
        refusal.dimension,
        cadmpeg_core::decode::ResourceDimension::Entities
    );
    assert_eq!(refusal.used, limit);
    assert_eq!(refusal.operation, "admit CATIA family model entity");
}

/// Asserts that the standard route of `bytes` refuses the entity after `max_entities`.
#[track_caller]
fn assert_standard_entity_refusal(bytes: &[u8], max_entities: u64) {
    let scan = crate::test_support::scan_service(bytes.to_vec());
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let mut policy = cadmpeg_core::decode::DecodePolicy::service();
    policy.limits.max_entities = max_entities;
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(bytes, &arena, &policy)
        .expect("the fixture fits the input-byte limit");
    assert_entity_refusal(
        &crate::families::standard::decode::try_decode_standard(
            &ctx,
            &scan,
            &mut crate::nurbs::LaneRefusals::new(),
        ),
        max_entities,
    );
}

fn checked_circle(
    center: cadmpeg_ir::math::Point3,
    radius: f64,
) -> crate::families::standard::records::StandardCurveGeometry {
    crate::families::standard::records::StandardCurveGeometry::Circle {
        center: cadmpeg_ir::units::FinitePoint3::new(center).expect("finite circle center"),
        radius: cadmpeg_ir::scalar::PositiveLength::new(radius).expect("positive circle radius"),
    }
}
