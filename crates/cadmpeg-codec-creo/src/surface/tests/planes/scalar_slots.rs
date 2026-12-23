// SPDX-License-Identifier: Apache-2.0

use crate::scalar;
use crate::surface::SurfacePrototypeFamily;

fn with_surface_ctx<T>(
    input: &[u8],
    run: impl FnOnce(&cadmpeg_core::decode::DecodeContext<'_>) -> Result<T, cadmpeg_core::CodecError>,
) -> Result<T, cadmpeg_core::CodecError> {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) =
        DecodeContext::from_root_bytes(input, &arena, &policy).expect("input fits root byte limit");
    run(&ctx)
}

#[test]
fn named_spline_invalid_scalar_has_no_slots() {
    let body = [0xff];
    let slots = crate::surface::named_spline_scalar_slots(
        &SurfacePrototypeFamily::Spline(crate::surface::SplineLabel::Spline),
        "tangts",
        &body,
        1,
        &scalar::ScalarCache::default(),
        &mut crate::surface::ScalarBodyRefusal::default(),
    );
    assert!(slots.is_none());
}

#[test]
fn named_local_system_invalid_scalar_has_no_slots() {
    let body = [0xff];
    let slots = crate::surface::sequential_named_local_system_slots(
        &body,
        1,
        &scalar::ScalarCache::default(),
        &mut crate::surface::ScalarBodyRefusal::default(),
    );
    assert!(slots.is_none());
}

#[test]
fn surface_parameter_reads_one_header() {
    let payload = [7, 0x22, 4, 0x01, 0, 0, 0xe4, 0xe3];
    let rows = [crate::surface::SurfaceRow {
        id: 7,
        kind: crate::surface::SurfaceKind::Plane,
        feature_id: 4,
        reversed: false,
        boundary_type: crate::surface::BoundaryType::Code00,
        next_surface: 0,
        offset: 0,
    }];
    let service = with_surface_ctx(&payload, |ctx| {
        crate::surface::parameter_records_for_rows(ctx, &payload, &rows, &mut Vec::new())
    })
    .expect("one parameter record fits service limits");
    assert_eq!(service.len(), 1);
}

#[test]
fn surface_scalar_reads_one_token() {
    let body = [0xe4];
    let service = crate::surface::scalar_tokens(
        crate::surface::SurfaceKind::Plane,
        &body,
        &scalar::ScalarCache::default(),
    );
    assert_eq!(service.len(), 1);
}

#[test]
fn plane_envelope_slot_table_reads_three_slots() {
    let body = [0x0e, 0x0e, 0x18];
    let table = crate::surface::plane_envelope_scalar_slots_with_tokens_and_end(
        &body,
        3,
        &scalar::ScalarCache::default(),
    )
    .expect("three slots are admitted");
    assert_eq!(table.slots.len(), 3);
}

#[test]
fn plane_envelope_final_positive_slot_completes_table() {
    let body = [
        0x0f, 0xe4, 0x0d, 0x0f, 0x0f, 0x0f, 0xe4, 0x0d, 0x0f, 0x99, 1, 2, 3, 4, 5, 6,
    ];
    let table = crate::surface::complete_plane_envelope_slots_with_final_positive_dict(
        &body,
        9,
        &scalar::ScalarCache::default(),
    )
    .expect("ten slots are admitted");
    assert_eq!(table.slots.len(), 10);
}

#[test]
fn plane_envelope_close_slot_finds_close() {
    let body = [
        0x0f, 0xe4, 0x0d, 0x0f, 0x0f, 0x0f, 0xe4, 0x0d, 0x0f, 0x99, 1, 2, 3, 4, 5, 6, 0xe3,
    ];
    let close = with_surface_ctx(&body, |ctx| {
        crate::surface::plane_envelope_compound_close(
            ctx,
            &body,
            &scalar::ScalarCache::default(),
            &mut Vec::new(),
        )
    })
    .expect("ten slots are admitted");
    assert_eq!(close, Some(body.len() - 1));
}

#[test]
fn plane_envelope_reader_reads_one_envelope() {
    let payload = [
        7, 0x22, 4, 0x01, 0, 0, 0x0f, 0xe4, 0x0d, 0x0f, 0x0f, 0x0f, 0xe4, 0x0d, 0x0f, 0x99, 1, 2,
        3, 4, 5, 6, 0xe3,
    ];
    let rows = [crate::surface::SurfaceRow {
        id: 7,
        kind: crate::surface::SurfaceKind::Plane,
        feature_id: 4,
        reversed: false,
        boundary_type: crate::surface::BoundaryType::Code00,
        next_surface: 0,
        offset: 0,
    }];
    let envelopes = with_surface_ctx(&payload, |ctx| {
        crate::surface::plane_envelopes_for_rows(ctx, &payload, &rows, &mut Vec::new(), |_| true)
    })
    .expect("compute the plane envelopes for rows");
    assert_eq!(envelopes.len(), 1);
}

#[test]
fn named_surface_scalar_sequence_reads_one_scalar() {
    let body = [0x0e];
    let value = with_surface_ctx(&body, |ctx| {
        crate::surface::named_surface_value(
            ctx,
            &SurfacePrototypeFamily::Torus(crate::surface::TorusLabel::Torus),
            "radius1",
            &body,
            &scalar::ScalarCache::default(),
            &"named torus fixture",
            &mut crate::lane_refusal::LaneRefusals::new(),
        )
    })
    .expect("one scalar is admitted");
    assert_eq!(
        value,
        crate::surface::SurfaceNamedValue::ScalarSequence(vec![0.5])
    );
}

#[test]
fn normalized_plane_frame_reads_local_system() {
    let body = [
        0x10, 0x18, 0xe5, 0x10, 0x18, 0xe5, 0x0f, 0x18, 0x2f, 0x05, 0x00, 0x00, 0x0c, 0x98,
    ];
    let frame = with_surface_ctx(&body, |ctx| {
        crate::surface::complete_plane_local_system(
            ctx,
            &body,
            &scalar::ScalarCache::default(),
            &mut Vec::new(),
        )
    })
    .expect("twelve normalized bytes are admitted");
    assert!(frame.is_some());
}

#[test]
fn local_system_slots_read_declared_count() {
    let body = [0x10];
    let values = crate::surface::sequential_named_local_system_slots(
        &body,
        1,
        &scalar::ScalarCache::default(),
        &mut crate::surface::ScalarBodyRefusal::default(),
    );
    assert_eq!(values, Some(vec![Some(0.0)]));
}

#[test]
fn compact_plane_origin_requires_exact_consumption_and_reports_its_loss() {
    let mut body = Vec::new();
    for _ in 0..2 {
        body.extend([0x0f, 0x18, 0xe5]);
    }
    body.push(0x0f);
    body.extend([0x2f, 0x00, 0x00, 0x18, 0xe4]);
    let cache = scalar::ScalarCache::default();
    let mut losses = Vec::new();
    let parsed = with_surface_ctx(&body, |ctx| {
        crate::surface::complete_plane_local_system(ctx, &body, &cache, &mut losses)
    })
    .expect("bounded frame")
    .expect("complete frame");
    assert_eq!(&parsed.0.as_raw()[9..], &[2.0, 0.0, 0.0]);
    assert!(losses.is_empty());
    body.push(0x18);
    assert!(
        with_surface_ctx(&body, |ctx| crate::surface::complete_plane_local_system(
            ctx,
            &body,
            &cache,
            &mut losses
        ))
        .expect("bounded frame")
        .is_none()
    );
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].code,
        crate::loss::CreoLossCode::PlaneCompactFrameUnresolved.kind()
    );
    let reflected = [0x0f, 0x18, 0xe5, 0x0f, 0x18, 0xe5, 0x10, 0x18, 0xe5];
    losses.clear();
    assert!(with_surface_ctx(&reflected, |ctx| {
        crate::surface::complete_plane_local_system(ctx, &reflected, &cache, &mut losses)
    })
    .expect("bounded reflected frame")
    .is_none());
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].code,
        crate::loss::CreoLossCode::PlaneCompactFrameUnresolved.kind()
    );
}

#[test]
fn plane_local_system_close_search_records_no_refusal_at_a_data_close() {
    // The origin literal `2f e3 00` is 38912.0 and holds the close byte as data.
    let mut payload = vec![
        7, 0x22, 4, 0x01, 0, 0, // plane row
        0xe4, 0xe4, 0xe4, 0xe4, 0x0f, 0x0f, 0x0f, 0xe4, 0x0f, 0xe4, 0xe3, // envelope
        0x0f, 0x18, 0xe5, 0x0f, 0x18, 0xe5, 0x0f, 0x2f, 0xe3, 0x00, 0x18, 0xe4, 0xe3,
    ];
    let mut losses = Vec::new();
    let systems = with_surface_ctx(&payload, |ctx| {
        crate::surface::plane_local_systems(ctx, &payload, &mut losses)
    })
    .expect("bounded plane row");
    assert_eq!(systems.len(), 1);
    assert_eq!(
        systems[0].layout,
        Some(scalar::PlaneSupportFrameLayout::CompactRotation)
    );
    assert_eq!(
        &systems[0].slots[9..],
        &[Some(38912.0), Some(0.0), Some(0.0)]
    );
    assert!(losses.is_empty());

    let close = payload.len() - 1;
    payload.insert(close, 0x18);
    losses.clear();
    let systems = with_surface_ctx(&payload, |ctx| {
        crate::surface::plane_local_systems(ctx, &payload, &mut losses)
    })
    .expect("bounded plane row");
    assert_eq!(systems.len(), 1);
    assert_eq!(systems[0].layout, None);
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].code,
        crate::loss::CreoLossCode::PlaneCompactFrameUnresolved.kind()
    );
    assert!(losses[0]
        .message
        .starts_with("Plane 7 local system at byte 17:"));
}

#[test]
fn plane_envelope_slots_keep_signed_units_and_bounded_scalar_repeats() {
    let body = [
        0x2f, 0, 0, 0xe4, 0x18, 0x0f, 0x2d, 0x10, 0, 0, 0, 0, 0, 0, 0xe5, 0x10, 0x0e, 0xe4,
    ];
    let table =
        crate::surface::complete_plane_envelope_slots(&body, 10, &scalar::ScalarCache::default())
            .expect("complete stateful envelope");
    let values: Vec<_> = table.slots.iter().map(|slot| slot.0).collect();
    assert_eq!(
        values,
        [2.0, 2.0, 0.0, 1.0, 4.0, 4.0, 4.0, -1.0, 0.5, 0.5].map(Some)
    );
    for body in [
        &[0xe4, 0x18, 0x18, 0x18, 0x18, 0x18, 0x18, 0x18, 0x18, 0x18][..],
        &[0x0f, 0xe6, 0xe6, 0xe5, 0xe5][..],
    ] {
        assert!(crate::surface::complete_plane_envelope_slots(
            body,
            10,
            &scalar::ScalarCache::default()
        )
        .is_none());
    }
}

#[test]
fn plane_envelope_invalid_literal_fallback_is_retained_with_a_loss() {
    let payload = [
        7, 0x22, 4, 1, 0, 0, 0xe4, 0x18, 0x18, 0x18, 0x18, 0x18, 0x18, 0x18, 0x18, 0x18, 0xff, 0xe3,
    ];
    let mut losses = Vec::new();
    let envelopes = with_surface_ctx(&payload, |ctx| {
        crate::surface::plane_envelopes_with_losses(ctx, &payload, &mut losses)
    })
    .expect("bounded plane envelope");
    assert!(envelopes.is_empty());
    assert!(losses
        .iter()
        .any(|loss| loss.code == crate::loss::CreoLossCode::PlaneEnvelopeUnresolved.kind()));
}

#[test]
fn standard_plane_envelope_prefix_selects_its_literal_production() {
    let body = [0x0f, 0x0f, 0x0f, 0x0f, 0x0f, 0x0f, 0xe4, 0xe4, 0x0f, 0xe4];
    let cache = scalar::ScalarCache::default();
    let slots = crate::surface::complete_standard_plane_envelope_slots(&body, &cache)
        .expect("complete literal envelope");
    assert_eq!(
        slots
            .slots
            .iter()
            .map(|slot| slot.0.expect("finite envelope scalar"))
            .collect::<Vec<_>>(),
        [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 0.0, 1.0]
    );
    let mut unsupported_full_ieee = vec![0x0f; 4];
    unsupported_full_ieee.extend_from_slice(&[0xed, 0x7f, 0xf8, 0, 0, 0, 0, 0, 0]);
    unsupported_full_ieee.extend_from_slice(&[0x0f; 5]);
    assert!(
        crate::surface::complete_standard_plane_envelope_slots(&unsupported_full_ieee, &cache)
            .is_none()
    );
    let mut trailing = body.to_vec();
    trailing.push(0x18);
    assert!(crate::surface::complete_standard_plane_envelope_slots(&trailing, &cache).is_none());
    let mut stateful = body;
    stateful[0] = 0x18;
    let slots = crate::surface::complete_standard_plane_envelope_slots(&stateful, &cache)
        .expect("complete stateful envelope");
    assert_eq!(
        slots
            .slots
            .iter()
            .map(|slot| slot.0.expect("finite envelope scalar"))
            .collect::<Vec<_>>(),
        [0.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0]
    );
}

#[test]
fn standard_plane_literal_fallback_reconciles_with_the_stored_frame() {
    let body = [
        0x2f, 0, 0, 0xe4, 0x0f, 0xe4, 0x0f, 0xe4, 0x0f, 0xe4, 0xe4, 0x0f,
    ];
    let cache = scalar::ScalarCache::default();
    let slots = crate::surface::complete_standard_plane_envelope_slots(&body, &cache)
        .expect("complete stateful envelope");
    let record = crate::surface::PlaneEnvelopeRecord {
        surface_id: 7,
        body: body.to_vec(),
        envelope: crate::surface::PlaneEnvelope::Standard {
            bounds_2d: [
                [slots.slots[0].0, slots.slots[1].0],
                [slots.slots[2].0, slots.slots[3].0],
            ],
            corners_3d: [
                [slots.slots[4].0, slots.slots[5].0, slots.slots[6].0],
                [slots.slots[7].0, slots.slots[8].0, slots.slots[9].0],
            ],
        },
        corner_coordinate_equal: [Some(true); 3],
        scalar_tokens: crate::surface::copied_plane_envelope_tokens(&slots)
            .into_iter()
            .map(Into::into)
            .collect(),
        row_offset: 0,
        offset: 6,
    };
    for (z, expected) in [(0.0, 0.0), (1.0, 1.0)] {
        let frame = crate::surface::PlaneLocalSystem {
            surface_id: 7,
            body: Vec::new(),
            slots: [1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, z].map(Some),
            layout: Some(scalar::PlaneSupportFrameLayout::SupportTriples),
            classification: crate::surface::LocalSystemClassification::Unclassified,
            row_offset: 0,
            offset: 20,
        };
        let mut records = [record.clone()];
        crate::surface::reconcile_plane_envelope_literals(&mut records, &[frame], &cache);
        let crate::surface::PlaneEnvelope::Standard { corners_3d, .. } = &records[0].envelope
        else {
            panic!("standard envelope")
        };
        assert_eq!(corners_3d[0][2], Some(expected));
        assert_eq!(corners_3d[1][2], Some(expected));
    }
}

#[test]
fn compact_plane_linkage_follows_a_complete_closed_frame() {
    let mut body = vec![0x0f, 0x18, 0xe5, 0x0f, 0x18, 0xe5, 0x0f];
    body.extend_from_slice(&[0x2f, 0x10, 0x00, 0x2f, 0x18, 0x00, 0x2f, 0x20, 0x00]);
    body.extend_from_slice(&[0xe1, 0xf7, 0x25]);
    let cache = scalar::ScalarCache::default();
    let mut losses = Vec::new();
    let frame = with_surface_ctx(&body, |ctx| {
        crate::surface::complete_plane_local_system(ctx, &body, &cache, &mut losses)
    })
    .expect("bounded frame")
    .expect("closed frame with linkage");
    assert_eq!(&frame.0.as_raw()[9..], &[4.0, 6.0, 8.0]);
    assert!(losses.is_empty());
    for suffix in [&[0xf7][..], &[0xf7, 0x25, 0x18][..]] {
        body.truncate(body.len() - 2);
        body.extend_from_slice(suffix);
        losses.clear();
        assert!(with_surface_ctx(&body, |ctx| {
            crate::surface::complete_plane_local_system(ctx, &body, &cache, &mut losses)
        })
        .expect("bounded refusal")
        .is_none());
        assert!(
            losses
                .iter()
                .any(|loss| loss.code
                    == crate::loss::CreoLossCode::PlaneCompactFrameUnresolved.kind())
        );
        body.truncate(
            body.iter()
                .position(|byte| *byte == 0xe1)
                .expect("frame close")
                + 1,
        );
        body.extend_from_slice(&[0xf7, 0x25]);
    }
}

#[test]
fn compact_plane_envelope_slots_do_not_use_the_angular_stream() {
    let cache = scalar::ScalarCache::default();
    let compact = [0x11, 0x18, 0x18, 0x18, 0x18, 0x18, 0x18, 0x18, 0x18];
    assert!(crate::surface::complete_plane_envelope_slots(&compact, 9, &cache).is_none());
    let standard = [0x11, 0x18, 0x18, 0x18, 0x18, 0x18, 0x18, 0x18, 0x18, 0x18];
    assert!(crate::surface::complete_plane_envelope_slots(&standard, 10, &cache).is_some());
}

#[test]
fn standard_plane_envelope_accepts_angular_stream_literals_and_counted_repeats() {
    let cache = scalar::ScalarCache::default();
    let body = [0x02, 0x0f, 0x44, 0xb8, 0x30, 0x18, 0xe7, 0x08, 0xf7, 0x0c];
    let slots = crate::surface::complete_standard_plane_envelope_slots(&body, &cache)
        .expect("angular-stream envelope");
    assert_eq!(slots.slots.len(), 10);
    assert_eq!(slots.consumed, 8);
    assert!(slots.slots[0].0.is_some_and(f64::is_finite));
    assert!(slots.slots[1..].iter().all(|slot| slot.0 == Some(0.0)));
}

#[test]
fn plane_envelope_stateful_lane_reads_constant_replacements() {
    let cache = scalar::ScalarCache::default();
    let body = [
        0x0f, 0x18, 0x18, 0x18, 0x18, 0x00, 0x0c, 0x80, 0x18, 0x18, 0x18, 0x18,
    ];
    let slots = crate::surface::complete_standard_plane_envelope_slots(&body, &cache)
        .expect("stateful envelope with constant replacement");
    assert_eq!(slots.slots.len(), 10);
    assert_eq!(slots.slots[0].0, Some(1.0));
    assert_eq!(
        slots.slots[5].0.map(f64::to_bits),
        Some(0x3fb9_9999_9999_9980)
    );
    assert!(slots
        .slots
        .iter()
        .enumerate()
        .all(|(index, slot)| index == 5 || slot.1 == [0x18] || index == 0));
}

#[test]
fn plane_envelope_literal_four_is_largest_double_below_one() {
    let cache = scalar::ScalarCache::default();
    let below_one = f64::from_bits(0x3fef_ffff_ffff_ffff);
    let standard = [0x04, 0x18, 0x18, 0x18, 0x18, 0x18, 0x18, 0x18, 0x18, 0x18];
    let slots = crate::surface::complete_standard_plane_envelope_slots(&standard, &cache)
        .expect("standard envelope with literal four");
    assert_eq!(slots.slots[0].0, Some(below_one));
    assert!(slots.slots[1..].iter().all(|slot| slot.0 == Some(0.0)));
    let compact = [0x04; 9];
    let slots = crate::surface::complete_plane_envelope_slots(&compact, 9, &cache)
        .expect("compact envelope with literal four");
    assert!(slots.slots.iter().all(|slot| slot.0 == Some(below_one)));
}

#[test]
fn plane_envelope_close_admits_oblique_angular_local_system_through_envelope() {
    let envelope = [
        0xb9, 0xa0, 0x9e, 0x66, 0x7f, 0x3b, 0xf0, 0x46, 0x26, 0xac, 0x91, 0xb2, 0xf9, 0xc5, 0xbc,
        0x71, 0xa0, 0x9e, 0x66, 0x7f, 0x3b, 0xb4, 0x2d, 0x26, 0xac, 0x91, 0xb2, 0xf9, 0xc5, 0xb8,
        0x2d, 0x41, 0x95, 0xf6, 0x19, 0x98, 0x0c, 0x42, 0x34, 0xde, 0x00, 0xb2, 0x81, 0x96, 0x70,
        0xae, 0xc2, 0xc0, 0x2d, 0x49, 0xf4, 0xb2, 0x33, 0x4f, 0x23, 0x45, 0x00, 0x04, 0xeb, 0x31,
        0x30, 0x43, 0x71, 0xd9, 0xab, 0x73, 0xf7, 0x0c,
    ];
    let frame = [
        0x00, 0x0e, 0x0b, 0x71, 0xa0, 0x9e, 0x66, 0x7f, 0x3b, 0xca, 0x29, 0xdf, 0xff, 0x71, 0xa0,
        0x9e, 0x66, 0x7f, 0x3b, 0xc3, 0x18, 0xb9, 0xa0, 0x9e, 0x66, 0x7f, 0x3b, 0xd8, 0x43, 0xe0,
        0x00, 0x71, 0xa0, 0x9e, 0x66, 0x7f, 0x3b, 0xd0, 0x41, 0xdf, 0xff, 0xff, 0xff, 0xff, 0xff,
        0xee, 0x2d, 0x45, 0xc5, 0x54, 0x26, 0x73, 0x97, 0xc4, 0x00, 0x0e, 0x03, 0x2d, 0x1f, 0x92,
        0xd6, 0xff, 0xd1, 0x6f, 0xea,
    ];
    let mut body = envelope.to_vec();
    body.push(0xe3);
    body.extend_from_slice(&frame);
    body.push(0xe3);
    let rows = [crate::surface::SurfaceRow {
        id: 7,
        kind: crate::surface::SurfaceKind::Plane,
        feature_id: 4,
        reversed: false,
        boundary_type: crate::surface::BoundaryType::Code00,
        next_surface: 0,
        offset: 0,
    }];
    let payload = {
        let mut payload = vec![7, 0x22, 4, 0x01, 0, 0];
        payload.extend_from_slice(&body);
        payload
    };
    with_surface_ctx(&payload, |ctx| {
        let mut losses = Vec::new();
        let records =
            crate::surface::plane_envelopes_for_rows(ctx, &payload, &rows, &mut losses, |_| true)?;
        assert_eq!(records.len(), 1);
        assert!(losses.is_empty());
        Ok::<(), cadmpeg_core::CodecError>(())
    })
    .expect("oblique angular local system closes the envelope");
}

#[test]
fn literal_plane_envelope_reads_world_coordinates_with_one_sign_in_every_slot() {
    use super::plane_envelopes;
    use crate::psb;
    use crate::surface::PlaneEnvelope;

    let world = |prefix: u8, ieee: f64| {
        let mut token = ieee.to_be_bytes();
        token[0] = prefix;
        token
    };
    let body = [
        &[0x0e][..],
        &world(0x2d, 8.0),
        &[0x0f],
        &world(0x46, 2.0),
        &world(0x2d, 2.0),
        &[0x0f],
        &world(0x2d, 4.0),
        &world(0x46, 8.0),
        &[0x0f],
        &world(0x46, 4.0),
    ]
    .concat();
    let mut payload = vec![7, 0x22, 4, 0x01, 0, 0];
    payload.extend_from_slice(&body);
    payload.push(psb::token::COMPOUND_CLOSE);

    let envelopes = plane_envelopes(&payload);

    assert_eq!(envelopes.len(), 1);
    assert_eq!(
        envelopes[0].envelope,
        PlaneEnvelope::Compact {
            prefix: [8.0, 0.0, -2.0].map(Some),
            corners_3d: [[2.0, 0.0, 4.0].map(Some), [-8.0, 0.0, -4.0].map(Some)],
        }
    );
}

#[test]
fn literal_plane_envelope_short_of_a_world_coordinate_is_refused() {
    use super::plane_envelopes;
    use crate::psb;
    use crate::surface::rows;

    let mut body = vec![0x0e, 0x0f, 0x0f, 0x0f, 0x0f, 0x0f, 0x0f, 0x0f];
    body.extend_from_slice(&[0x2d, 0, 0, 0, 0, 0, 0, 0]);
    let mut payload = vec![7, 0x22, 4, 0x01, 0, 0];
    payload.extend_from_slice(&body);
    payload.push(psb::token::COMPOUND_CLOSE);

    assert_eq!(rows(&payload).len(), 1);
    assert!(plane_envelopes(&payload).is_empty());
}
