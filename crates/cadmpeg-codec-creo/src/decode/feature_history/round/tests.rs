// SPDX-License-Identifier: Apache-2.0

mod chamfer;

#[test]
fn slot_fillet_cylinder_skips_parallel_midplane_candidates() {
    let cylinder = {
        super::slot_fillet_cylinder(
            [
                crate::plane::PlaneEquation {
                    origin: [0.0, -2.0, 0.0],
                    normal: [0.0, 1.0, 0.0],
                },
                crate::plane::PlaneEquation {
                    origin: [0.0, 3.0, 0.0],
                    normal: [0.0, 1.0, 0.0],
                },
            ],
            &[
                crate::plane::PlaneEquation {
                    origin: [-9.0, 0.0, 0.0],
                    normal: [1.0, 0.0, 0.0],
                },
                crate::plane::PlaneEquation {
                    origin: [-8.0, 0.0, 0.0],
                    normal: [1.0, 0.0, 0.0],
                },
                crate::plane::PlaneEquation {
                    origin: [-9.0, 0.0, 0.0],
                    normal: [1.0, 0.0, 0.0],
                },
                crate::plane::PlaneEquation {
                    origin: [-8.0, 0.0, 0.0],
                    normal: [1.0, 0.0, 0.0],
                },
                crate::plane::PlaneEquation {
                    origin: [0.0, 0.0, -7.0],
                    normal: [0.0, 0.0, 1.0],
                },
                crate::plane::PlaneEquation {
                    origin: [0.0, 0.0, -6.0],
                    normal: [0.0, 0.0, 1.0],
                },
            ],
        )
    }
    .expect("compute the slot fillet cylinder");

    assert_eq!(cylinder.origin, [-8.5, -2.0, -6.5]);
    assert_eq!(cylinder.radius, 0.5);
}

fn slot_radius(x: [f64; 2], y: [f64; 2]) -> Option<f64> {
    use crate::plane::PlaneEquation;
    let plane = |origin, normal| PlaneEquation { origin, normal };
    let caps = [0., 1.].map(|z| plane([0., 0., z], [0., 0., 1.]));
    let [left, right] = x.map(|x| plane([x, 0., 0.], [1., 0., 0.]));
    let [front, back] = y.map(|y| plane([0., y, 0.], [0., 1., 0.]));
    super::slot_fillet_cylinder(caps, &[left, right, front, back]).map(|cylinder| cylinder.radius)
}

#[test]
fn supports_closer_than_their_coordinates_resolve_are_one_plane() {
    for (offset, radius) in [(0., Some(2.5e-4)), (1e6, None)] {
        let found = slot_radius([offset, offset + 5e-4], [-2.5e-4, 2.5e-4]);
        assert_eq!(found, radius);
    }
}

#[test]
fn numerical_followup_slot_requires_one_tangent_radius() {
    for radius in [1e-8, 1.0] {
        for ratio in [1., 1.05] {
            let found = slot_radius([-radius, radius], [-ratio * radius, ratio * radius]);
            assert_eq!(found.is_some(), ratio == 1.);
        }
    }
}

#[test]
fn round_constant_radius_keeps_stated_dimension_when_cylinder_disagrees() {
    let mut scan = crate::test_support::empty_container_scan();
    scan.surfaces.rows.push(crate::test_support::surface_row(
        1,
        crate::surface::SurfaceKind::Cylinder,
        50,
        0,
    ));
    scan.features
        .legacy_rounds
        .push(crate::legacy_feature::LegacyRoundFeature {
            feature_id: 50,
            radius: crate::feature::dimensions::RoundDimensionRadius::Constant(
                cadmpeg_ir::scalar::PositiveReal::new(2.0).expect("radius"),
            ),
            edge_ids: None,
            offset: 0,
        });
    let mut ir = cadmpeg_ir::document::CadIr::empty();
    let surface = crate::test_support::model_surface(
        1,
        crate::test_support::cylinder_geometry(
            [0.0, 0.0, 0.0],
            [0.0, 0.0, 1.0],
            [1.0, 0.0, 0.0],
            3.0,
        ),
    );
    ir.geometry.surfaces.push(surface);
    let carriers = crate::decode::source_carriers::SourceUnitCarriers::default();
    let radius = crate::decode::with_service_context(|ctx| {
        super::round_constant_radius(ctx, &scan, &ir, &carriers, 50)
    })
    .expect("round radius");
    let second = crate::decode::with_service_context(|ctx| {
        super::round_constant_radius(ctx, &scan, &ir, &carriers, 50)
    })
    .expect("second round radius call");
    assert_eq!(radius, Some(2.0));
    assert_eq!(second, Some(2.0));
    let losses = carriers.take_losses();
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].code,
        crate::loss::CreoLossCode::FeatureRoundRadiusAssumed.kind()
    );
}

#[test]
fn round_constant_radius_keeps_direct_radius_when_placed_cylinder_disagrees() {
    let mut scan = crate::test_support::empty_container_scan();
    scan.surfaces.rows.push(crate::test_support::surface_row(
        1,
        crate::surface::SurfaceKind::Cylinder,
        51,
        0,
    ));
    let params = crate::surface::SurfaceParameterRecord {
        surface_id: 1,
        body: vec![0x53, 0, 0, 0, 0, 0, 0],
        scalar_tokens: vec![crate::surface::SurfaceParameterScalar {
            value: Some(2.0),
            raw: cadmpeg_ir::native::bytes::NativeBytes::from(vec![0x53, 0, 0, 0, 0, 0, 0]),
            offset: 0,
        }],
        opaque_spans: Vec::new(),
        scalar_frames: Vec::new(),
        carrier: crate::surface::SurfaceParameterCarrier::Unresolved(
            crate::surface::SurfaceKind::Cylinder,
        ),
        boundary: crate::surface::SurfaceBodyBoundary::CompoundClose,
        offset: 0,
        type26_minor_radius: crate::surface::InlineType26MinorRadius::Absent,
        body_offset: 0,
    };
    scan.surfaces.parameters.push(params);
    let mut ir = cadmpeg_ir::document::CadIr::empty();
    ir.geometry
        .surfaces
        .push(crate::test_support::model_surface(
            1,
            crate::test_support::cylinder_geometry(
                [0.0, 0.0, 0.0],
                [0.0, 0.0, 1.0],
                [1.0, 0.0, 0.0],
                3.0,
            ),
        ));
    let carriers = crate::decode::source_carriers::SourceUnitCarriers::default();
    let radius = crate::decode::with_service_context(|ctx| {
        super::round_constant_radius(ctx, &scan, &ir, &carriers, 51)
    })
    .expect("round radius");
    let second = crate::decode::with_service_context(|ctx| {
        super::round_constant_radius(ctx, &scan, &ir, &carriers, 51)
    })
    .expect("second round radius call");
    assert_eq!(radius, Some(2.0));
    assert_eq!(second, Some(2.0));
    let losses = carriers.take_losses();
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].code,
        crate::loss::CreoLossCode::FeatureRoundRadiusAssumed.kind()
    );
}
