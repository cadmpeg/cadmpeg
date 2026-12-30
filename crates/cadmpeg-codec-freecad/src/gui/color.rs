// SPDX-License-Identifier: Apache-2.0
//! Packed colors of the GUI document.

use cadmpeg_core::CodecError;
use cadmpeg_ir::topology::Color;

pub(crate) fn requires_alpha_conversion(program_version: Option<&str>) -> bool {
    program_version
        .and_then(crate::native::freecad_program_version)
        .is_some_and(|version| version < (1, 1))
}

pub(super) fn decode_color(value: u32, transparency: Option<f32>) -> Result<Color, CodecError> {
    let [r, g, b, a] = value.to_be_bytes();
    let color = Color::from_rgba8(r, g, b, a);
    match transparency {
        None => Some(color),
        Some(transparency) => color
            .with_alpha(f64::from(transparency))
            .map(Color::invert_alpha),
    }
    .ok_or_else(|| CodecError::Malformed("GUI color components must be in [0, 1]".into()))
}

pub(super) fn convert_packed_alpha(value: u32, required: bool) -> u32 {
    if required {
        (value & 0xffff_ff00) | (0xff - (value & 0xff))
    } else {
        value
    }
}
