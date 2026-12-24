// SPDX-License-Identifier: Apache-2.0
//! Packed colors of the GUI document.

use cadmpeg_core::CodecError;
use cadmpeg_ir::topology::Color;

pub(crate) fn requires_alpha_conversion(program_version: Option<&str>) -> bool {
    program_version.is_some_and(|version| version.starts_with('0') || version.starts_with("1.0"))
}

/// The color of a packed `0xRRGGBBAA` value. A stated `transparency` replaces
/// the packed opacity.
pub(super) fn decode_color(value: u32, transparency: Option<f32>) -> Result<Color, CodecError> {
    let [r, g, b, a] = value.to_be_bytes();
    let color = Color::from_rgba8(r, g, b, a);
    match transparency {
        None => Some(color),
        Some(transparency) => color.with_alpha(1.0 - f64::from(transparency)),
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

#[cfg(test)]
mod tests {
    use super::{decode_color, requires_alpha_conversion};

    #[test]
    fn packed_alpha_is_used_without_a_transparency_property() {
        let color = decode_color(0x1122_3340, None).expect("valid color");
        assert!((color.a() - 64.0 / 255.0).abs() < f64::from(f32::EPSILON));
    }

    #[test]
    fn transparency_property_overrides_packed_alpha() {
        let color = decode_color(0x1122_3300, Some(0.25)).expect("valid color");
        assert!((color.a() - 0.75).abs() < f64::from(f32::EPSILON));
    }

    #[test]
    fn program_version_selects_legacy_alpha_conversion() {
        assert!(requires_alpha_conversion(Some("0.21R33668")));
        assert!(requires_alpha_conversion(Some("1.0R39109")));
        assert!(!requires_alpha_conversion(Some("1.1R42000")));
        assert!(!requires_alpha_conversion(Some("cadmpeg")));
        assert!(!requires_alpha_conversion(None));
    }
}
