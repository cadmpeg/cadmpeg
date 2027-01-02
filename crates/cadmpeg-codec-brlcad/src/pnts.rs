// SPDX-License-Identifier: Apache-2.0
//! Bounded big-endian parser for BRL-CAD v5 `ID_PNTS` (`Minor_Type = 41`)
//! point-cloud bodies.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use cadmpeg_core::decode::{index_from_u32, View, WorkBudget};
use cadmpeg_ir::report::loss::LossNote;

use crate::loss::BrlcadLossCode;

/// Maximum points admitted per `ID_PNTS` object.
// resource-cap: MAX_PNTS_POINTS = 2
pub(crate) const MAX_PNTS_POINTS: usize = 2_000_000;

/// Bit flag in `rt_pnt_type`: per-point RGB color (`3 x f64` in `[0.0, 1.0]`).
pub(crate) const PNT_FLAG_COLOR: u32 = 1;
/// Bit flag in `rt_pnt_type`: per-point scale (`1 x f64`).
pub(crate) const PNT_FLAG_SCALE: u32 = 2;
/// Bit flag in `rt_pnt_type`: per-point normal vector (`3 x f64`).
pub(crate) const PNT_FLAG_NORMAL: u32 = 4;

/// Fixed byte length of the `ID_PNTS` v5 header (`count: u32`, `type: u32`,
/// `scale: f64`).
pub(crate) const PNTS_HEADER_BYTES: usize = 16;

/// Parsed BRL-CAD v5 `ID_PNTS` point cloud payload.
#[derive(Debug, Clone)]
pub(crate) struct ParsedPnts {
    pub(crate) point_type: u32,
    pub(crate) positions: Vec<[f64; 3]>,
    pub(crate) colors: Option<Vec<[u8; 3]>>,
    pub(crate) scales: Option<Vec<f64>>,
    pub(crate) normals: Option<Vec<[f64; 3]>>,
}

/// Parses a BRL-CAD v5 `ID_PNTS` body payload under `budget`.
///
/// Layout: `count: u32 BE`, `point_type: u32 BE` (`0..=7`), `scale: f64 BE`,
/// followed by `count` interleaved point records carrying `v[3]` (`f64 BE`),
/// optional `rgb[3]` (`f64 BE`, `0.0..=1.0`), optional `scale` (`f64 BE`),
/// and optional `n[3]` (`f64 BE`).
pub(crate) fn parse_pnts_body(
    mut view: View<'_>,
    name: &str,
    budget: &WorkBudget,
    losses: &mut Vec<LossNote>,
) -> Option<ParsedPnts> {
    if view.remaining() < PNTS_HEADER_BYTES {
        return None;
    }
    let count_u32 = view.u32_be()?;
    let point_type = view.u32_be()?;
    let default_scale = view.f64_be()?;

    if count_u32 == 0 || point_type > 7 || !default_scale.is_finite() || default_scale < 0.0 {
        return None;
    }
    let count = index_from_u32(count_u32);
    if count > MAX_PNTS_POINTS {
        losses.push(BrlcadLossCode::ScanCapped.note(format!(
            "BRL-CAD ID_PNTS `{name}` point count ({count}) exceeds cap ({MAX_PNTS_POINTS})"
        )));
        return None;
    }

    let has_color = (point_type & PNT_FLAG_COLOR) != 0;
    let has_scale = (point_type & PNT_FLAG_SCALE) != 0;
    let has_normal = (point_type & PNT_FLAG_NORMAL) != 0;

    let mut stride = 24_usize;
    if has_color {
        stride = stride.checked_add(24)?;
    }
    if has_scale {
        stride = stride.checked_add(8)?;
    }
    if has_normal {
        stride = stride.checked_add(24)?;
    }

    let payload_bytes = count.checked_mul(stride)?;
    if view.remaining() != payload_bytes {
        return None;
    }

    if !budget.charge_by(count) {
        losses.push(BrlcadLossCode::ScanCapped.note(format!(
            "BRL-CAD ID_PNTS `{name}` exceeded work budget ({count} points)"
        )));
        return None;
    }

    let mut positions = Vec::new();
    if positions.try_reserve_exact(count).is_err() {
        return None;
    }
    let mut colors = if has_color {
        let mut buf = Vec::new();
        if buf.try_reserve_exact(count).is_err() {
            return None;
        }
        Some(buf)
    } else {
        None
    };
    let mut scales = if has_scale {
        let mut buf = Vec::new();
        if buf.try_reserve_exact(count).is_err() {
            return None;
        }
        Some(buf)
    } else {
        None
    };
    let mut normals = if has_normal {
        let mut buf = Vec::new();
        if buf.try_reserve_exact(count).is_err() {
            return None;
        }
        Some(buf)
    } else {
        None
    };

    for _ in 0..count {
        let px = view.f64_be()?;
        let py = view.f64_be()?;
        let pz = view.f64_be()?;
        if !px.is_finite() || !py.is_finite() || !pz.is_finite() {
            return None;
        }
        positions.push([px, py, pz]);

        if let Some(ref mut col_vec) = colors {
            let r = view.f64_be()?;
            let g = view.f64_be()?;
            let b = view.f64_be()?;
            if !r.is_finite() || !g.is_finite() || !b.is_finite() {
                return None;
            }
            col_vec.push([
                float_unit_to_u8(r),
                float_unit_to_u8(g),
                float_unit_to_u8(b),
            ]);
        }

        if let Some(ref mut sca_vec) = scales {
            let s = view.f64_be()?;
            if !s.is_finite() || s < 0.0 {
                return None;
            }
            sca_vec.push(s);
        }

        if let Some(ref mut nrm_vec) = normals {
            let nx = view.f64_be()?;
            let ny = view.f64_be()?;
            let nz = view.f64_be()?;
            if !nx.is_finite() || !ny.is_finite() || !nz.is_finite() {
                return None;
            }
            nrm_vec.push([nx, ny, nz]);
        }
    }

    Some(ParsedPnts {
        point_type,
        positions,
        colors,
        scales,
        normals,
    })
}

fn float_unit_to_u8(channel: f64) -> u8 {
    let clamped = channel.clamp(0.0, 1.0);
    let scaled = (clamped * 255.0).round();
    let mut lo = 0_u16;
    let mut hi = 255_u16;
    while lo < hi {
        let mid = lo.checked_add(hi).map_or(hi, |s| s / 2);
        if f64::from(mid) < scaled {
            lo = mid.checked_add(1).unwrap_or(hi);
        } else {
            hi = mid;
        }
    }
    u8::try_from(lo).unwrap_or(255)
}
