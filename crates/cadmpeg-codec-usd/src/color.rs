// SPDX-License-Identifier: Apache-2.0
//! Conversion between USD's linear Rec.709 values and CADIR's encoded sRGB.

use cadmpeg_ir::math::portable::Portable;

/// The linear display colour that stands for a stated absence of one, where a
/// primvar needs a value for each element.
pub(crate) const UNSTATED: [f64; 3] = [0.5; 3];

pub(crate) fn encode(value: f64) -> f64 {
    if value <= 0.003_130_8 {
        12.92 * value
    } else if value == 1.0 {
        1.0
    } else {
        1.055 * value.portable_powf(1.0 / 2.4) - 0.055
    }
}

pub(crate) fn decode(value: f64) -> f64 {
    let linear = value / 12.92;
    let curved = ((value + 0.055) / 1.055).portable_powf(2.4);
    // The rounded sRGB constants leave overlapping images around the knee.
    // Select the binary32 source whose encoded value is closest there.
    if (0.040_449_9..=0.040_450_1).contains(&value) {
        let candidates = [linear, curved].map(|v| f64::from(crate::text::value::round_f32(v)));
        if (encode(candidates[0]) - value).abs() <= (encode(candidates[1]) - value).abs() {
            candidates[0]
        } else {
            candidates[1]
        }
    } else if value <= 0.04045 {
        linear
    } else {
        curved
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ColorSpace {
    Linear,
    Srgb,
    Unsupported,
}

pub(crate) fn color_space(
    stage: &crate::stage::Stage<'_>,
    prim: &crate::stage::Prim<'_>,
    attribute: &str,
    issues: &mut crate::schema::Issues,
) -> ColorSpace {
    let authored = if prim.attribute_metadata(attribute, "colorSpace").is_some() {
        prim.attribute_metadata_text(attribute, "colorSpace")
            .map(str::to_owned)
            .or_else(|| Some("unknown".to_owned()))
    } else {
        None
    };
    let space = authored.or_else(|| {
        let mut current = Some(prim);
        while let Some(owner) = current {
            if owner.api_schemas().contains("ColorSpaceAPI") {
                if let Some(name) = crate::schema::token(owner, "colorSpace:name", issues)
                    .filter(|name| !name.is_empty())
                {
                    return Some(name);
                }
            }
            current = owner.parent.and_then(|parent| stage.prims.get(parent));
        }
        None
    });
    let space = match space.as_deref().unwrap_or("") {
        "" | "lin_rec709_scene" | "lin_rec709" | "lin_srgb" | "raw" | "data" | "identity" => {
            ColorSpace::Linear
        }
        "srgb_rec709_scene" | "srgb_rec709_display" | "srgb_texture" | "sRGB" => ColorSpace::Srgb,
        _ => ColorSpace::Unsupported,
    };
    if space == ColorSpace::Unsupported {
        issues
            .color_spaces
            .insert(format!("{}.{attribute}", prim.path));
    }
    space
}

#[cfg(test)]
mod tests {
    use super::{decode, encode};

    #[test]
    fn binary32_values_round_trip_at_ends_and_knee() {
        let knee = (0.003_130_8_f32).to_bits();
        for range in [
            0..=4096,
            knee - 4096..=knee + 4096,
            1.0_f32.to_bits() - 4096..=1.0_f32.to_bits(),
        ] {
            for bits in range {
                let source = f32::from_bits(bits);
                let result = crate::text::value::round_f32(decode(encode(f64::from(source))));
                assert_eq!(result.to_bits(), bits);
            }
        }
    }
}
