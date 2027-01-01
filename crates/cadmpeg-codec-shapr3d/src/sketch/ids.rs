// SPDX-License-Identifier: Apache-2.0
//! Keys of `Shapr3D` sketch rows and identities of sketch entities and constraints.

use cadmpeg_core::text::lower_hex;
use cadmpeg_ir::design::ids::{SketchConstraintId, SketchEntityId};
use cadmpeg_ir::identity_component;
use cadmpeg_ir::ids::IdentityKey;

use crate::ids::design_namespace;
use crate::sqlite::SqliteValue;

pub(super) fn raw_value_key(value: &SqliteValue<'_>) -> Option<String> {
    match value {
        SqliteValue::Int(number) => Some(number.to_string()),
        SqliteValue::Text(text) => non_empty_key(text.as_ref()),
        SqliteValue::Blob(bytes) => {
            if bytes.is_empty() {
                return None;
            }
            if let Ok(text) = std::str::from_utf8(bytes.as_ref()) {
                return Some(text.to_owned());
            }
            Some(lower_hex(bytes.as_ref()))
        }
        SqliteValue::Float(_) | SqliteValue::Null => None,
    }
}

pub(crate) fn json_id_key(value: &serde_json::Value) -> Option<String> {
    match value {
        serde_json::Value::Number(number) => number
            .as_i64()
            .map(|n| n.to_string())
            .or_else(|| number.as_u64().map(|n| n.to_string())),
        serde_json::Value::String(text) => non_empty_key(text),
        _ => None,
    }
}

/// The id that the field `field` of a JSON object holds.
pub(super) fn field_id_key(
    obj: &serde_json::Map<String, serde_json::Value>,
    field: &str,
) -> Option<String> {
    obj.get(field).and_then(json_id_key)
}

fn non_empty_key(text: &str) -> Option<String> {
    (!text.is_empty()).then(|| text.to_owned())
}

fn tagged_key(controller_key: &str, tag: &str, key: &str) -> IdentityKey {
    IdentityKey::encode_key_text(&format!("{controller_key}-{tag}-{key}"))
}

pub(super) fn entity_id(controller_key: &str, tag: &str, key: &str) -> SketchEntityId {
    let ns = design_namespace(&identity_component!("sketch-entity"));
    SketchEntityId::compose(&ns, tagged_key(controller_key, tag, key))
}

pub(super) fn constraint_id(controller_key: &str, tag: &str, key: &str) -> SketchConstraintId {
    let ns = design_namespace(&identity_component!("sketch-constraint"));
    SketchConstraintId::compose(&ns, tagged_key(controller_key, tag, key))
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use cadmpeg_check::validate::validate_neutral;
    use cadmpeg_core::decode::DecodeDepth;
    use cadmpeg_ir::codec::{Codec, DecodeOptions};
    use cadmpeg_ir::design::ops::sketch::{EntityDefinition, PlanarCurve};
    use cadmpeg_ir::report::Severity;

    use crate::loss::Shapr3dLossCode;
    use crate::test_support::{sqlite_db_with_tables, zip_archive, Field, TableData};
    use crate::Shapr3dCodec;

    #[test]
    fn escaped_sketch_and_curve_keys_do_not_collide_with_literal_hex_or_percent() {
        let row = |id: u64, key: &'static str, name: &'static str, z: f64| {
            (
                id,
                vec![
                    Field::Text(key),
                    Field::Text(name),
                    Field::Int(0),
                    Field::Int(0),
                    Field::Float(0.0),
                    Field::Float(0.0),
                    Field::Float(z),
                    Field::Float(0.0),
                    Field::Float(1.0),
                    Field::Float(0.0),
                    Field::Float(1.0),
                    Field::Float(0.0),
                    Field::Float(0.0),
                ],
            )
        };
        let line_json = r#"{"type":0,"start":{"id":"p 1","x":0.0,"y":0.0},"end":{"id":"x702031","x":0.01,"y":0.0}}"#;
        let db = sqlite_db_with_tables(&[
            TableData {
                name: "SketchControllers",
                sql: "CREATE TABLE SketchControllers(SketchID BLOB PRIMARY KEY, Name BLOB, IsHidden INT, OrderInList INT, PlaneCenterX DOUBLE, PlaneCenterY DOUBLE, PlaneCenterZ DOUBLE, PlaneNormX DOUBLE, PlaneNormY DOUBLE, PlaneNormZ DOUBLE, PlaneUDirX DOUBLE, PlaneUDirY DOUBLE, PlaneUDirZ DOUBLE)",
                without_rowid: false,
                rows: vec![
                    row(1, "a b", "Space", 0.0),
                    row(2, "x612062", "HexSpace", 0.01),
                    row(3, "a%20b", "Percent", 0.02),
                    row(4, "a#b", "Hash", 0.03),
                    row(5, "x612362", "HexHash", 0.04),
                ],
            },
            TableData {
                name: "SketchCurves",
                sql: "CREATE TABLE SketchCurves(CurveID BLOB PRIMARY KEY, SketchID BLOB, Data BLOB, IsMissingReference INT)",
                without_rowid: false,
                rows: vec![
                    (1, vec![Field::Text("a b"), Field::Text("a b"), Field::Text(line_json), Field::Int(0)]),
                    (2, vec![Field::Text("x612062"), Field::Text("a b"), Field::Text(line_json), Field::Int(0)]),
                ],
            },
        ]);
        let archive = zip_archive(&[("workspace", &db)], true);
        let options = DecodeOptions {
            demand: DecodeDepth::Design.into(),
            ..DecodeOptions::default()
        };
        let decoded = Shapr3dCodec
            .decode(&mut Cursor::new(&archive), &options)
            .unwrap();
        let findings = validate_neutral(decoded.ir()).unwrap();
        assert!(
            !findings
                .findings
                .iter()
                .any(|f| f.severity == Severity::Error),
            "unexpected validation errors: {:?}",
            findings.findings
        );
        assert!(
            !decoded
                .report()
                .losses
                .iter()
                .any(|l| Shapr3dLossCode::SketchRowUnreadable.matches(l)),
            "unexpected unreadable losses: {:?}",
            decoded.report().losses
        );
        let mut sketch_keys: Vec<_> = decoded
            .ir()
            .design
            .sketches
            .iter()
            .map(|s| s.id.as_str().rsplit('#').next().unwrap())
            .collect();
        sketch_keys.sort_unstable();
        assert_eq!(
            sketch_keys,
            vec!["a%20b", "a%23b", "a%2520b", "x612062", "x612362"]
        );
        let mut entity_keys: Vec<_> = decoded
            .ir()
            .design
            .sketch_entities
            .iter()
            .filter(|e| {
                matches!(
                    e.definition,
                    EntityDefinition::Free(PlanarCurve::Line { .. })
                )
            })
            .map(|e| e.id.as_str().rsplit('#').next().unwrap())
            .collect();
        entity_keys.sort_unstable();
        assert_eq!(entity_keys, vec!["a%20b-c-a%20b", "a%20b-c-x612062"]);
    }
}
