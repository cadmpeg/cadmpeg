// SPDX-License-Identifier: Apache-2.0
//! Physical source records carrying complete NURBS limit programs.

use cadmpeg_core::decode::{u64_from_index, DecodeContext, View};
use cadmpeg_core::CodecError;
use serde::{Deserialize, Serialize};

use crate::families::e5::limit_program::{CurveLimits, SurfaceLimits};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum LimitProgram {
    Pcurve(CurveLimits),
    Surface(SurfaceLimits),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CatiaE5NurbsLimitRecord {
    pub(crate) id: String,
    byte_offset: u64,
    byte_len: u64,
    record_id: u32,
    class_word: u16,
    limit_payload_offset: u64,
    program: LimitProgram,
}

fn axis_control_count(view: &mut View<'_>) -> Option<usize> {
    let (degree, _word, count, _first_arc) = crate::families::e5::records::nurbs_axis_header(view)?;
    let degree = usize::try_from(degree).ok()?;
    if count < 2 {
        return None;
    }
    let mut previous = None;
    for _ in 0..count {
        let knot = view.f64_le()?;
        if !knot.is_finite() || previous.is_some_and(|value| knot <= value) {
            return None;
        }
        previous = Some(knot);
    }
    let mut sum = 0usize;
    for _ in 0..count {
        let multiplicity = usize::try_from(view.u32_le()?).ok()?;
        if multiplicity == 0 {
            return None;
        }
        sum = sum.checked_add(multiplicity)?;
    }
    let controls = sum.checked_sub(degree.checked_add(1)?)?;
    (controls > degree).then_some(controls)
}

fn skip_f64_lane(
    view: &mut View<'_>,
    count: usize,
    stride: usize,
    accepts: impl Fn(f64) -> bool,
) -> Option<()> {
    view.counted(u64_from_index(count), stride.checked_mul(8)?)?;
    for _ in 0..count.checked_mul(stride)? {
        if !accepts(view.f64_le()?) {
            return None;
        }
    }
    Some(())
}

fn program(payload: &[u8], class_word: u16) -> Option<(usize, LimitProgram)> {
    let mut view = View::over_retained(payload);
    match class_word {
        0x00aa => {
            if view.u8()? != 0x81 {
                return None;
            }
            let mut position = 1;
            crate::families::e5::graph::e5_object_ref(payload, &mut position)?;
            view.seek(position)?;
            let mode = view.u16_le()?;
            if !matches!(mode, 0 | 1) {
                return None;
            }
            let count = axis_control_count(&mut view)?;
            skip_f64_lane(&mut view, count, 2, f64::is_finite)?;
            if mode == 1 {
                skip_f64_lane(&mut view, count, 1, |w| w.is_finite() && w != 0.0)?;
            }
            let offset = payload.len().checked_sub(view.remaining())?;
            let limits = CurveLimits::read(&mut view)?;
            Some((offset, LimitProgram::Pcurve(limits)))
        }
        0x00e7 => {
            if view.u8()? != 0x80 {
                return None;
            }
            let u = axis_control_count(&mut view)?;
            let v = axis_control_count(&mut view)?;
            let mode = view.u16_le()?;
            if !matches!(mode, 0 | 1) {
                return None;
            }
            let count = u.checked_mul(v)?;
            skip_f64_lane(&mut view, count, 3, f64::is_finite)?;
            if mode == 1 {
                skip_f64_lane(&mut view, count, 1, |w| w.is_finite() && w != 0.0)?;
            }
            let offset = payload.len().checked_sub(view.remaining())?;
            let limits = SurfaceLimits::read(&mut view)?;
            Some((offset, LimitProgram::Surface(limits)))
        }
        _ => None,
    }
}

pub(super) fn derive(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
) -> Result<Vec<CatiaE5NurbsLimitRecord>, CodecError> {
    super::derive_e5_records(
        ctx,
        bytes,
        "nurbs-limits",
        "admit CATIA E5 NURBS limit programs",
        |header, payload| {
            if !matches!(header.class_word, 0x00aa | 0x00e7) {
                return None;
            }
            let (offset, program) = program(payload, header.class_word)?;
            Some(CatiaE5NurbsLimitRecord {
                id: header.id,
                byte_offset: header.byte_offset,
                byte_len: header.byte_len,
                record_id: header.record_id,
                class_word: header.class_word,
                limit_payload_offset: u64_from_index(offset),
                program,
            })
        },
    )
}

#[cfg(test)]
mod tests;
