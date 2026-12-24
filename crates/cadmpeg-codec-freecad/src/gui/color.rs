// SPDX-License-Identifier: Apache-2.0
//! Packed colors of the GUI document.

use cadmpeg_core::CodecError;
use cadmpeg_ir::topology::Color;

pub(crate) fn requires_alpha_conversion(program_version: Option<&str>) -> bool {
    program_version.is_some_and(|version| version.starts_with('0') || version.starts_with("1.0"))
}

pub(super) fn decode_color(value: u32, transparency: Option<f32>) -> Result<Color, CodecError> {
    Color::new(
        f64::from(
            u8::try_from((value >> 24) & 0xff).map_err(|_| {
                CodecError::Malformed("GUI color channel exceeds byte range".into())
            })?,
        ) / 255.0,
        f64::from(
            u8::try_from((value >> 16) & 0xff).map_err(|_| {
                CodecError::Malformed("GUI color channel exceeds byte range".into())
            })?,
        ) / 255.0,
        f64::from(
            u8::try_from((value >> 8) & 0xff).map_err(|_| {
                CodecError::Malformed("GUI color channel exceeds byte range".into())
            })?,
        ) / 255.0,
        transparency.map_or(
            f64::from(u8::try_from(value & 0xff).map_err(|_| {
                CodecError::Malformed("GUI color channel exceeds byte range".into())
            })?) / 255.0,
            |value| 1.0 - f64::from(value),
        ),
    )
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
