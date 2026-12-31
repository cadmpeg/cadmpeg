// SPDX-License-Identifier: Apache-2.0
//! Bundle schema classification.
use cadmpeg_core::dialect::{DialectLayers, DialectMatch};
use cadmpeg_core::CodecError;
use serde_json::Value;
#[path = "dialect/registry_ids.rs"]
pub(crate) mod registry_ids;
use self::registry_ids::{ONSHAPE_BUNDLE_1, ONSHAPE_UNKNOWN};
const SCHEMAS: [&str; 2] = ["dutchman.onshape-bundle/1", "onshape-bundle/1"];
pub(super) fn is_schema_1(value: &Value) -> bool {
    value
        .as_str()
        .is_some_and(|schema| SCHEMAS.contains(&schema))
}
fn schema_key() -> cadmpeg_core::text::NonBlankString {
    cadmpeg_core::nonblank_const!("schema")
}
fn with_schema(matched: DialectMatch, schema: Option<&str>) -> DialectLayers {
    DialectLayers::of(match schema {
        Some(schema) => matched.with_declared_entry(schema_key(), schema),
        None => matched,
    })
}
pub(super) fn layers(schema: Option<&str>) -> DialectLayers {
    with_schema(DialectMatch::admitted(ONSHAPE_BUNDLE_1), schema)
}
pub(super) fn refused(schema: Option<&str>) -> DialectLayers {
    with_schema(DialectMatch::refused(ONSHAPE_BUNDLE_1), schema)
}
pub(super) fn validate(manifest: &Value) -> Result<(), CodecError> {
    let schema = manifest.get("schema").and_then(Value::as_str);
    if is_schema_1(&manifest["schema"]) {
        return Ok(());
    }
    Err(CodecError::UnsupportedDialect {
        dialects: Box::new(with_schema(DialectMatch::refused(ONSHAPE_UNKNOWN), schema)),
        message: "Onshape bundle schema is not supported yet; fetch a format 1 bundle".into(),
    })
}
