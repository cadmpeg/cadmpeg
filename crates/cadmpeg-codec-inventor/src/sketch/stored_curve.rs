// SPDX-License-Identifier: Apache-2.0
//! The stored B-spline block of planar and spatial sketch members.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::scalar::FiniteReal;
use serde::{Deserialize, Serialize};

use crate::layout::pm_dc_spline_curve_prefix::SCALAR_WIDTH_VALUE;
use crate::reader::Cursor;

/// One stored curve whose poles are of type `P`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct StoredCurve<P> {
    pub(crate) form: u32,
    pub(crate) degree: u32,
    pub(crate) tolerance: FiniteReal,
    pub(crate) knot_value: u32,
    pub(crate) knots: Vec<FiniteReal>,
    pub(crate) weight_value: u32,
    pub(crate) weights: Vec<FiniteReal>,
    pub(crate) pole_value: u32,
    pub(crate) poles: Vec<P>,
    pub(crate) pole_tolerance: FiniteReal,
    pub(crate) values: [u32; 2],
    pub(crate) interval: [FiniteReal; 2],
    pub(crate) terminal_value: FiniteReal,
}

impl<P> StoredCurve<P> {
    /// The knot domain of a polynomial B-spline that is clamped at both ends.
    pub(crate) fn clamped_domain(&self) -> Option<[FiniteReal; 2]> {
        let degree = usize::try_from(self.degree).ok()?;
        let (knots, poles) = (&self.knots, self.poles.len());
        let expected_knots = poles.checked_add(degree)?.checked_add(1)?;
        if degree == 0
            || poles == 0
            || knots.len() != expected_knots
            || self.weight_value != 0
            || !self.weights.is_empty()
            || !knots.windows(2).all(|pair| pair[0] <= pair[1])
        {
            return None;
        }
        let [first, last] = [knots[degree], knots[poles]];
        let last_knot = poles.checked_add(degree).and_then(|idx| knots.get(idx))?;
        (first < last && knots[0] == first && *last_knot == last).then_some([first, last])
    }
}

pub(super) fn width(cursor: &mut Cursor<'_>) -> Result<(), CodecError> {
    if cursor.u32("stored curve scalar width")? != SCALAR_WIDTH_VALUE {
        return Err(CodecError::NotImplemented(
            "Inventor stored curve scalar width is not 8".into(),
        ));
    }
    Ok(())
}

pub(super) fn stored_curve<const N: usize>(
    ctx: &DecodeContext<'_>,
    cursor: &mut Cursor<'_>,
) -> Result<StoredCurve<[FiniteReal; N]>, CodecError> {
    let form = cursor.u32("stored curve form")?;
    let degree = cursor.u32("stored curve degree")?;
    let tolerance = cursor.f64("stored curve tolerance")?;
    let (knot_value, knots) = lane(
        ctx,
        cursor,
        "stored curve knot",
        FiniteReal::ZERO,
        Cursor::f64,
    )?;
    let (weight_value, weights) = lane(
        ctx,
        cursor,
        "stored curve weight",
        FiniteReal::ZERO,
        Cursor::f64,
    )?;
    let (pole_value, poles) = lane(
        ctx,
        cursor,
        "stored curve pole",
        [FiniteReal::ZERO; N],
        Cursor::f64_array,
    )?;
    Ok(StoredCurve {
        form,
        degree,
        tolerance,
        knot_value,
        knots,
        weight_value,
        weights,
        pole_value,
        poles,
        pole_tolerance: cursor.f64("stored curve pole tolerance")?,
        values: cursor.u32_array("stored curve values")?,
        interval: cursor.f64_array("stored curve interval")?,
        terminal_value: cursor.f64("stored curve terminal value")?,
    })
}

fn lane<'a, T: Copy>(
    ctx: &DecodeContext<'_>,
    cursor: &mut Cursor<'a>,
    field: &'static str,
    empty: T,
    read: fn(&mut Cursor<'a>, &'static str) -> Result<T, CodecError>,
) -> Result<(u32, Vec<T>), CodecError> {
    let count = cursor.u32(field)?;
    let value = cursor.u32(field)?;
    width(cursor)?;
    let count = cursor
        .view
        .counted(u64::from(count), size_of::<T>())
        .ok_or_else(|| {
            CodecError::malformed(format_args!(
                "Inventor {field} count exceeds remaining payload"
            ))
        })?;
    let mut entries = ctx.alloc_filled_bounded(count, empty, "read Inventor stored curve")?;
    for entry in &mut entries {
        *entry = read(cursor, field)?;
    }
    Ok((value, entries))
}
