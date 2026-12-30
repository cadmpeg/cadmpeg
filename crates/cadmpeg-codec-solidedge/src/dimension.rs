// SPDX-License-Identifier: Apache-2.0
//! The value of a `CLSID_JDim` object (`docs/formats/solidedge.md` §7.1).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::{DecodeContext, View};

use crate::counted_span;
use crate::layout::{
    dimension, dimension_compact, dimension_legacy_289, dimension_legacy_317, dimension_legacy_325,
    dimension_older_348, dimension_older_358, dimension_older_402, dimension_older_410,
    dimension_older_423, dimension_older_434, dimension_older_450, sketch_dim_header,
};

struct Form {
    marker: usize,
    marker_value: u32,
    target: usize,
    target_repeat: usize,
    value: usize,
}

const FORMS: [Form; 5] = [
    Form {
        marker: dimension::MARKER,
        marker_value: dimension::MARKER_VALUE,
        target: dimension::TARGET,
        target_repeat: dimension::TARGET_REPEAT,
        value: dimension::VALUE,
    },
    Form {
        marker: dimension_compact::MARKER,
        marker_value: dimension_compact::MARKER_VALUE,
        target: dimension_compact::TARGET,
        target_repeat: dimension_compact::TARGET_REPEAT,
        value: dimension_compact::VALUE,
    },
    Form {
        marker: dimension_older_434::MARKER,
        marker_value: dimension_older_434::MARKER_VALUE,
        target: dimension_older_434::TARGET,
        target_repeat: dimension_older_434::TARGET_REPEAT,
        value: dimension_older_434::VALUE,
    },
    Form {
        marker: dimension_older_423::MARKER,
        marker_value: dimension_older_423::MARKER_VALUE,
        target: dimension_older_423::TARGET,
        target_repeat: dimension_older_423::TARGET_REPEAT,
        value: dimension_older_423::VALUE,
    },
    Form {
        marker: dimension_older_402::MARKER,
        marker_value: dimension_older_402::MARKER_VALUE,
        target: dimension_older_402::TARGET,
        target_repeat: dimension_older_402::TARGET_REPEAT,
        value: dimension_older_402::VALUE,
    },
];

fn read(bytes: &[u8], form: &Form) -> Option<f64> {
    if View::u32_le_at(bytes, form.marker)? != form.marker_value {
        return None;
    }
    let target = View::u32_le_at(bytes, form.target)?;
    if target == 0 || View::u32_le_at(bytes, form.target_repeat)? != target {
        return None;
    }
    View::f64_le_at(bytes, form.value).filter(|value| value.is_finite())
}

pub(crate) fn value(bytes: &[u8]) -> Option<f64> {
    FORMS.iter().find_map(|form| read(bytes, form)).or_else(|| {
        let form = match bytes.len() {
            450 => Form {
                marker: dimension_older_450::MARKER,
                marker_value: dimension_older_450::MARKER_VALUE,
                target: dimension_older_450::TARGET,
                target_repeat: dimension_older_450::TARGET_REPEAT,
                value: dimension_older_450::VALUE,
            },
            410 => Form {
                marker: dimension_older_410::MARKER,
                marker_value: dimension_older_410::MARKER_VALUE,
                target: dimension_older_410::TARGET,
                target_repeat: dimension_older_410::TARGET_REPEAT,
                value: dimension_older_410::VALUE,
            },
            358 => Form {
                marker: dimension_older_358::MARKER,
                marker_value: dimension_older_358::MARKER_VALUE,
                target: dimension_older_358::TARGET,
                target_repeat: dimension_older_358::TARGET_REPEAT,
                value: dimension_older_358::VALUE,
            },
            263 | 341 | 348 => Form {
                marker: dimension_older_348::MARKER,
                marker_value: dimension_older_348::MARKER_VALUE,
                target: dimension_older_348::TARGET,
                target_repeat: dimension_older_348::TARGET_REPEAT,
                value: dimension_older_348::VALUE,
            },
            317 => Form {
                marker: dimension_legacy_317::MARKER,
                marker_value: dimension_legacy_317::MARKER_VALUE,
                target: dimension_legacy_317::TARGET,
                target_repeat: dimension_legacy_317::TARGET_REPEAT,
                value: dimension_legacy_317::VALUE,
            },
            325 | 332 => Form {
                marker: dimension_legacy_325::MARKER,
                marker_value: dimension_legacy_325::MARKER_VALUE,
                target: dimension_legacy_325::TARGET,
                target_repeat: dimension_legacy_325::TARGET_REPEAT,
                value: dimension_legacy_325::VALUE,
            },
            289 | 296 => Form {
                marker: dimension_legacy_289::MARKER,
                marker_value: dimension_legacy_289::MARKER_VALUE,
                target: dimension_legacy_289::TARGET,
                target_repeat: dimension_legacy_289::TARGET_REPEAT,
                value: dimension_legacy_289::VALUE,
            },
            _ => return None,
        };
        read(bytes, &form)
    })
}

const STATE_DRIVING: u8 = 0x01;
const EPS_DIAMETER_M: f64 = 1e-6;

/// The diameter, in metres, of a diameter dimension with the header value and
/// the trailing value of `bytes`, where `circle` is the diameter of its circle
/// (§5.5), and whether only the driving state of the header states it. The
/// trailing value of a driven dimension can be zero and is then not stated.
pub(crate) fn diameter(
    bytes: &[u8],
    header: Option<f64>,
    tail: Option<f64>,
    circle: Option<f64>,
) -> Option<(f64, bool)> {
    let driving = bytes
        .get(sketch_dim_header::STATE)
        .map(|state| state & STATE_DRIVING != 0);
    if let Some(tail) = tail.filter(|tail| *tail != 0.0 || driving != Some(false)) {
        return Some((tail, false));
    }
    let header = header?;
    let fits = circle.and_then(|circle| {
        [2.0 * header, header]
            .into_iter()
            .find(|diameter| (diameter - circle).abs() <= EPS_DIAMETER_M)
    });
    if let Some(diameter) = fits {
        return Some((diameter, false));
    }
    Some((if driving? { 2.0 * header } else { header }, true))
}

const JDIM_MARKER: [u8; 2] = [0x01, 0x00];
const JDIM_TAIL_KIND_PLAIN: u8 = 0x01;
const JDIM_TAIL_KIND_ALT: u8 = 0x0F;
const JDIM_TAIL_STR_ORDER: [u8; 5] = [0x10, 0x04, 0x02, 0x01, 0x08];
const JDIM_TAIL_COMMENT_BIT: u8 = 0x10;
const JDIM_TAIL_KNOWN_BITS: u8 = 0x1F;
const JDIM_TAIL_MAX_BACKSCAN: usize = 300;
const JDIM_TAIL_MIN_ZERO_LEN: usize = 36;
const JDIM_TAIL_MAX_ZERO_LEN: usize = 74;
// resource-cap: MAX_JDIM_STR_UNITS = 1
const MAX_JDIM_STR_UNITS: usize = 128;

/// Reads the trailing `(f64 value, 0x01 0x00 <kind> <flags>, optional UTF-16LE
/// strings, zero tail)` block of a `CLSID_JDim` object.
pub(crate) fn parse_jdim_tail(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
) -> Option<(f64, Option<String>)> {
    let len = bytes.len();
    // A mark without strings, and the value before it.
    let plain = |end: usize| {
        let mark = end.checked_sub(4)?;
        let mark_mid = mark.checked_add(2)?;
        let bare = bytes.get(mark..mark_mid)? == JDIM_MARKER
            && matches!(
                *bytes.get(mark_mid)?,
                JDIM_TAIL_KIND_PLAIN | JDIM_TAIL_KIND_ALT
            )
            && *bytes.get(mark.checked_add(3)?)? == 0;
        let value = View::f64_le_at(bytes, mark.checked_sub(8)?)?;
        (bare && value.is_finite()).then_some((value, None))
    };
    if let Some(tail) = plain(len) {
        return Some(tail);
    }
    for tlen in (JDIM_TAIL_MIN_ZERO_LEN..=JDIM_TAIL_MAX_ZERO_LEN).step_by(2) {
        let Some(end) = len.checked_sub(tlen) else {
            break;
        };
        if end < 20 {
            break;
        }
        let (Some(end_1), Some(end_4)) = (end.checked_add(1), end.checked_add(4)) else {
            continue;
        };
        if bytes.get(end).is_none_or(|&b| b > 3)
            || bytes.get(end_1..end_4) != Some([0, 0, 0].as_slice())
            || bytes
                .get(end_4..)
                .is_some_and(|rest| rest.iter().any(|byte| *byte != 0))
        {
            continue;
        }
        if let Some(tail) = plain(end) {
            return Some(tail);
        }
        let floor = if end >= JDIM_TAIL_MAX_BACKSCAN {
            end.abs_diff(JDIM_TAIL_MAX_BACKSCAN)
        } else {
            16
        }
        .max(16);
        let Some(mut scan) = end.checked_sub(6) else {
            continue;
        };
        while scan >= floor {
            if let (Some(scan_2), Some(scan_3), Some(scan_4), Some(val_at)) = (
                scan.checked_add(2),
                scan.checked_add(3),
                scan.checked_add(4),
                scan.checked_sub(8),
            ) {
                if bytes.get(scan..scan_2) == Some(JDIM_MARKER.as_slice())
                    && matches!(
                        bytes.get(scan_2),
                        Some(&(JDIM_TAIL_KIND_PLAIN | JDIM_TAIL_KIND_ALT))
                    )
                {
                    if let Some(&flags) = bytes.get(scan_3) {
                        if flags != 0 && (flags & !JDIM_TAIL_KNOWN_BITS) == 0 {
                            let mut comment = None;
                            if parse_jdim_tail_strings(ctx, bytes, scan_4, end, flags, &mut comment)
                            {
                                if let Some(value) =
                                    View::f64_le_at(bytes, val_at).filter(|v| v.is_finite())
                                {
                                    return Some((value, comment));
                                }
                            }
                        }
                    }
                }
            }
            let Some(prev) = scan.checked_sub(1) else {
                break;
            };
            scan = prev;
        }
    }
    None
}

fn parse_jdim_tail_strings(
    _ctx: &DecodeContext<'_>,
    bytes: &[u8],
    mut at: usize,
    end: usize,
    flags: u8,
    comment: &mut Option<String>,
) -> bool {
    *comment = None;
    for bit in JDIM_TAIL_STR_ORDER {
        if flags & bit == 0 {
            continue;
        }
        let Some((raw, next)) = bytes.get(..end).and_then(|tail| counted_span(tail, at, 2)) else {
            return false;
        };
        let units = raw.len() / 2;
        if units == 0 || units > MAX_JDIM_STR_UNITS {
            return false;
        }
        let Ok(text) = cadmpeg_core::decode::utf16le_text(raw, units, false) else {
            return false;
        };
        if bit == JDIM_TAIL_COMMENT_BIT && !text.is_empty() {
            *comment = Some(text);
        }
        at = next;
    }
    at == end
}

#[cfg(test)]
mod tests;
