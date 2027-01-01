// SPDX-License-Identifier: Apache-2.0
//! `Shapr3D` material instance and definition decoding.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;

use cadmpeg_core::CodecError;
use cadmpeg_ir::topology::Color;
use serde_json::Value as JsonValue;

use crate::msgpack;
use crate::sqlite::{ScanOutcome, SqliteDb};

const OWN_COLOR_PLACEHOLDER: u32 = 0xcafe_babe;
const DEFAULT_GREY_RGB: u32 = 0x00a0_a0a4;

/// Resolved color state of one `MaterialInstances` row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MaterialColor {
    /// Explicit packed RGBA color (`0xRRGGBBAA`).
    Rgba { r: u8, g: u8, b: u8, a: u8 },
    /// The `0xA0A0A4` default grey placeholder.
    DefaultGrey,
    /// The `0xCAFEBABE` placeholder referring to the material definition.
    DefinitionRequired,
}

impl MaterialColor {
    pub(crate) fn to_ir_color(self) -> Option<Color> {
        match self {
            Self::Rgba { r, g, b, a } => Some(Color::from_rgba8(r, g, b, a)),
            Self::DefaultGrey | Self::DefinitionRequired => None,
        }
    }
}

/// One decoded row from `MaterialInstances`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MaterialInstance {
    pub(crate) definition_id: i64,
    pub(crate) color: MaterialColor,
}

/// The `MaterialInstances` row that an identifier names.
pub(crate) enum MaterialRow<'a> {
    Read(&'a MaterialInstance),
    /// The row is there and cannot be decoded.
    Undecoded,
}

/// Decoded `MaterialInstances` and `MaterialDefinitions` tables.
#[derive(Debug, Default)]
pub(crate) struct MaterialTable {
    /// `None` for a row that is there but cannot be decoded.
    instances: BTreeMap<i64, Option<MaterialInstance>>,
    definitions_color: BTreeMap<i64, MaterialColor>,
    unparsed_instances: usize,
    scan_capped: bool,
}

impl MaterialTable {
    pub(crate) fn load(db: &SqliteDb<'_>) -> Result<Self, CodecError> {
        let mut table = Self::default();

        if let Some(schema) = db.table("MaterialDefinitions") {
            if schema.has_column("DefinitionID") && schema.has_column("Attributes") {
                let outcome = db.scan_table("MaterialDefinitions", |row| {
                    if let (Some(def_id), Some(bytes)) =
                        (row.get_i64("DefinitionID"), row.get_bytes("Attributes"))
                    {
                        if let Some(color) = parse_definition_color(bytes) {
                            table.definitions_color.insert(def_id, color);
                        }
                    }
                    Ok(())
                })?;
                table.scan_capped |= outcome == ScanOutcome::Capped;
            }
        }

        if db.has_table("MaterialInstances") {
            let outcome = db.scan_table("MaterialInstances", |row| {
                let Some(instance_id) = row.get_i64("InstanceID") else {
                    return Ok(());
                };
                let definition_id = row.get_i64("DefinitionID").unwrap_or(0);
                let Some(bytes) = row.get_bytes("Properties") else {
                    table.unparsed_instances = table
                        .unparsed_instances
                        .checked_add(1)
                        .ok_or_else(|| CodecError::malformed("MaterialInstances count overflow"))?;
                    table.instances.entry(instance_id).or_insert(None);
                    return Ok(());
                };
                match parse_instance_properties(definition_id, bytes) {
                    Some(mut inst) => {
                        if inst.color == MaterialColor::DefinitionRequired {
                            if let Some(&def_color) =
                                table.definitions_color.get(&inst.definition_id)
                            {
                                inst.color = def_color;
                            }
                        }
                        table.instances.insert(instance_id, Some(inst));
                    }
                    None => {
                        table.instances.entry(instance_id).or_insert(None);
                        table.unparsed_instances =
                            table.unparsed_instances.checked_add(1).ok_or_else(|| {
                                CodecError::malformed("MaterialInstances count overflow")
                            })?;
                    }
                }
                Ok(())
            })?;
            table.scan_capped |= outcome == ScanOutcome::Capped;
        }

        Ok(table)
    }

    /// `None` when no row has the identifier.
    pub(crate) fn get(&self, instance_id: i64) -> Option<MaterialRow<'_>> {
        self.instances.get(&instance_id).map(|row| {
            row.as_ref()
                .map_or(MaterialRow::Undecoded, MaterialRow::Read)
        })
    }

    pub(crate) fn unparsed_instances(&self) -> usize {
        self.unparsed_instances
    }

    pub(crate) fn scan_capped(&self) -> bool {
        self.scan_capped
    }
}

fn parse_instance_properties(definition_id: i64, bytes: &[u8]) -> Option<MaterialInstance> {
    if bytes.is_empty() {
        return None;
    }
    let first_non_ws = bytes.iter().copied().find(|b| !b.is_ascii_whitespace());
    if first_non_ws == Some(b'{') {
        let text = std::str::from_utf8(bytes).ok()?;
        let json: JsonValue = serde_json::from_str(text).ok()?;
        let color = decode_rgba_u64(json.get("baseColor")?.as_u64()?)?;
        return Some(MaterialInstance {
            definition_id,
            color,
        });
    }

    let val = msgpack::decode(bytes).ok()?;
    let arr = val.as_array()?;
    let color = decode_rgba_u64(arr.first()?.as_u64()?)?;
    Some(MaterialInstance {
        definition_id,
        color,
    })
}

fn parse_definition_color(bytes: &[u8]) -> Option<MaterialColor> {
    let val = msgpack::decode(bytes).ok()?;
    let first = val.as_array()?.first()?.as_array()?;
    let enabled = first.first()?.as_bool()?;
    if !enabled {
        return None;
    }
    let rgba = first.get(1)?.as_u64()?;
    decode_rgba_u64(rgba)
}

/// `None` when the value does not fit the stored 32-bit colour.
fn decode_rgba_u64(raw: u64) -> Option<MaterialColor> {
    let packed = u32::try_from(raw).ok()?;
    if packed == OWN_COLOR_PLACEHOLDER {
        return Some(MaterialColor::DefinitionRequired);
    }
    let rgb = packed >> 8;
    if rgb == DEFAULT_GREY_RGB {
        return Some(MaterialColor::DefaultGrey);
    }
    let [r, g, b, a] = packed.to_be_bytes();
    Some(MaterialColor::Rgba { r, g, b, a })
}

#[cfg(test)]
mod tests {
    use super::{parse_instance_properties, MaterialColor};

    #[test]
    fn decodes_json_and_msgpack_material_colors_and_rejects_overflow() {
        let json = br#"{"baseColor":632345087,"roughnessScale":1337.0,"scale":2.5,"autoRotation":false,"manualRotation":[0.0,0.0,0.0]}"#;
        let parsed = parse_instance_properties(0, json).unwrap();
        assert_eq!(
            parsed.color,
            MaterialColor::Rgba {
                r: 0x25,
                g: 0xb0,
                b: 0xd1,
                a: 0xff,
            }
        );

        let mut mp = Vec::new();
        crate::msgpack::test_encode::write_array_len(&mut mp, 7);
        crate::msgpack::test_encode::write_u32(&mut mp, 0xa0a0_a4ff);
        crate::msgpack::test_encode::write_f64(&mut mp, 1337.0);
        crate::msgpack::test_encode::write_f64(&mut mp, 1337.0);
        crate::msgpack::test_encode::write_f64(&mut mp, 0.4);
        crate::msgpack::test_encode::write_f64(&mut mp, 1337.0);
        crate::msgpack::test_encode::write_bool(&mut mp, false);
        crate::msgpack::test_encode::write_array_len(&mut mp, 3);
        crate::msgpack::test_encode::write_f64(&mut mp, 0.0);
        crate::msgpack::test_encode::write_f64(&mut mp, 0.0);
        crate::msgpack::test_encode::write_f64(&mut mp, 0.0);
        let parsed_mp = parse_instance_properties(0, &mp).unwrap();
        assert_eq!(parsed_mp.color, MaterialColor::DefaultGrey);

        let placeholder = br#"{"baseColor":3405691582,"scale":1.0}"#;
        let parsed_ph = parse_instance_properties(118, placeholder).unwrap();
        assert_eq!(parsed_ph.color, MaterialColor::DefinitionRequired);

        let overflow = br#"{"baseColor":4294967296}"#;
        assert!(parse_instance_properties(0, overflow).is_none());
    }

    #[test]
    fn a_base_colour_that_is_not_readable_counts_the_instance_as_unparsed() {
        for text in [
            r#"{"baseColor":"red"}"#,
            r#"{"scale":1.0}"#,
            r#"{"baseColor":-1}"#,
        ] {
            assert!(
                parse_instance_properties(0, text.as_bytes()).is_none(),
                "{text}"
            );
        }
    }
}
