// SPDX-License-Identifier: Apache-2.0
//! How a dimension's number and lines are drawn.

#[cfg(feature = "schema")]
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::scalar::{Angle, FiniteReal};

/// The directions of a distance dimension's lines, counterclockwise in the
/// view plane from the view's x axis.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct LineDirections {
    /// The dimension line's direction.
    pub dimension_line: Angle,
    /// The extension lines' direction.
    pub extension_lines: Angle,
}

/// The meaning of a dimension's format text.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cadmpeg_derive::New)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct NumberFormat {
    /// The text before the number; empty where the source states no text there.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_prefix"
    )]
    pub prefix: Option<String>,
    /// The text after the number; empty where the source states no text there.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_suffix"
    )]
    pub suffix: Option<String>,
    /// The digits after the point.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_decimals"
    )]
    pub decimals: Option<u8>,
    /// Whether trailing zeros and a trailing point are removed.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_trim_zeros"
    )]
    pub trim_zeros: Option<bool>,
    /// The increment the number is rounded to.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_round_to"
    )]
    pub round_to: Option<FiniteReal>,
    /// Whether a length's unit symbol follows the number.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_unit_shown"
    )]
    pub unit_shown: Option<bool>,
}

cadmpeg_core::named_optional_field!(deserialize_prefix, String, "prefix");
cadmpeg_core::named_optional_field!(deserialize_suffix, String, "suffix");
cadmpeg_core::named_optional_field!(deserialize_decimals, u8, "decimals");
cadmpeg_core::named_optional_field!(deserialize_trim_zeros, bool, "trim_zeros");
cadmpeg_core::named_optional_field!(deserialize_round_to, FiniteReal, "round_to");
cadmpeg_core::named_optional_field!(deserialize_unit_shown, bool, "unit_shown");

rewrite_scalar!(LineDirections);
rewrite_record!(NumberFormat, []; {prefix, suffix, decimals, trim_zeros, round_to, unit_shown});

#[cfg(test)]
mod tests {
    use super::{LineDirections, NumberFormat};
    use cadmpeg_core::json;
    use cadmpeg_core::serde_erase::json;

    #[test]
    fn a_number_format_and_line_directions_round_trip_and_name_their_fields() {
        let wire = json!({"prefix": "", "suffix": "", "decimals": 2, "trim_zeros": true,
            "round_to": 0.05, "unit_shown": false});
        let format: NumberFormat = json::from_value(wire.clone()).unwrap();
        assert_eq!(json::to_value(&format).unwrap(), wire);
        for field in wire.as_object().unwrap().keys() {
            let mut rejected = wire.clone();
            rejected[field] = serde_json::Value::Null;
            assert!(json::from_value::<NumberFormat>(rejected)
                .unwrap_err()
                .to_string()
                .contains(field));
        }
        let wire = json!({"dimension_line": 0.5, "extension_lines": 2.0});
        let lines: LineDirections = json::from_value(wire.clone()).unwrap();
        assert_eq!(json::to_value(lines).unwrap(), wire);
    }
}

one_zero_record!(LineDirections; {dimension_line, extension_lines});
