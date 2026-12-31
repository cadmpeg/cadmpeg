// SPDX-License-Identifier: Apache-2.0
//! Field access inside a fixed-size record window.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::View;
use cadmpeg_core::CodecError;

pub(crate) fn at(record: View<'_>, offset: usize) -> Result<View<'_>, CodecError> {
    let mut field = record;
    record
        .start()
        .checked_add(offset)
        .and_then(|position| field.seek(position))
        .ok_or_else(|| {
            CodecError::malformed(format_args!(
                "field offset {offset} lies outside the {}-byte record at offset {}",
                record.window().len(),
                record.start()
            ))
        })?;
    Ok(field)
}

pub(crate) fn record<'a>(view: &mut View<'a>, len: usize) -> Result<View<'a>, CodecError> {
    Ok(view.req_take_child(len)?)
}

/// Reads three consecutive little-endian `f32` values.
pub(crate) fn f32x3(view: &mut View<'_>) -> Result<[f32; 3], CodecError> {
    Ok([view.req_f32_le()?, view.req_f32_le()?, view.req_f32_le()?])
}
