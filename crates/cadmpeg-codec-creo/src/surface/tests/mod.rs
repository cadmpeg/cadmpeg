// SPDX-License-Identifier: Apache-2.0
mod contours;
mod dump;
mod fillet;
mod inline;
mod planes;
mod positional;
mod resource_cache;
mod round_envelopes;
mod rows;
mod scan;

const EPS_FRAME_COMPONENT: f64 = 1.0e-12;

fn with_decode_ctx<T>(
    bytes: &[u8],
    run: impl FnOnce(&cadmpeg_core::decode::DecodeContext<'_>) -> Result<T, cadmpeg_core::CodecError>,
) -> T {
    cadmpeg_core::decode::test_support::with_decode_context(
        bytes,
        &cadmpeg_core::decode::DecodePolicy::desktop(),
        run,
    )
    .expect("run the surface fixture")
}

#[track_caller]
fn assert_field(
    record: &super::SurfacePrototypeRecord,
    name: &str,
    expected: super::SurfaceNamedValue,
) {
    assert_eq!(
        record.field(name).map(|field| field.value.clone()),
        Some(expected),
        "{name}"
    );
}

fn named_prototype_records(
    payload: &[u8],
    refusals: &mut crate::lane_refusal::LaneRefusals,
) -> Vec<super::SurfacePrototypeRecord> {
    cadmpeg_core::decode::test_support::with_decode_context(
        payload,
        &cadmpeg_core::decode::DecodePolicy::service(),
        |ctx| super::named_prototype_records(ctx, payload, refusals),
    )
    .expect("read the named prototype records")
}

fn named_surface_value(
    family: &super::SurfacePrototypeFamily,
    name: &str,
    body: &[u8],
    cache: &crate::scalar::ScalarCache,
    record: &dyn std::fmt::Display,
    refusals: &mut crate::lane_refusal::LaneRefusals,
) -> super::SurfaceNamedValue {
    with_decode_ctx(body, |ctx| {
        super::named_surface_value(ctx, family, name, body, cache, record, refusals)
    })
}

fn parameter_records(payload: &[u8]) -> Vec<super::SurfaceParameterRecord> {
    with_decode_ctx(payload, |ctx| super::parameter_records(ctx, payload))
}

fn cross_section_parameter_records(payload: &[u8]) -> Vec<super::SurfaceParameterRecord> {
    with_decode_ctx(payload, |ctx| {
        super::cross_section_parameter_records(ctx, payload, &mut Vec::new())
    })
}

fn contour_records(payload: &[u8]) -> Vec<super::SurfaceContourRecord> {
    with_decode_ctx(payload, |ctx| super::contour_records(ctx, payload))
}

fn plane_local_systems(payload: &[u8]) -> Vec<super::PlaneLocalSystem> {
    with_decode_ctx(payload, |ctx| {
        super::plane_local_systems(ctx, payload, &mut Vec::new())
    })
}

fn plane_local_systems_for_rows(
    payload: &[u8],
    rows: &[super::SurfaceRow],
) -> Vec<super::PlaneLocalSystem> {
    with_decode_ctx(payload, |ctx| {
        super::plane_local_systems_for_rows(ctx, payload, rows, &mut Vec::new())
    })
}

fn positional_spline_replay_prototype(
    payload: &[u8],
    rows: &[super::SurfaceRow],
    row: &super::SurfaceRow,
) -> Option<super::SurfacePrototypeRecord> {
    with_decode_ctx(payload, |ctx| {
        let mut replays = super::SplineReplayPrototypes::default();
        let prototype =
            super::positional_spline_replay_prototype(ctx, payload, rows, row, &mut replays)?;
        Ok(prototype.cloned())
    })
}

fn positional_spline_replay_body_end(
    payload: &[u8],
    rows: &[super::SurfaceRow],
    row: &super::SurfaceRow,
    body_start: usize,
    body_limit: usize,
    cache: &crate::scalar::ScalarCache,
) -> Option<usize> {
    let prototype = positional_spline_replay_prototype(payload, rows, row)?;
    super::positional_spline_replay_body_end(payload, &prototype, body_start, body_limit, cache)
        .expect("run the surface fixture")
}
