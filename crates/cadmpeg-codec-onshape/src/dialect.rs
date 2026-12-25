// SPDX-License-Identifier: Apache-2.0
//! Bundle schema classification.
use cadmpeg_core::dialect::{DialectLayers, DialectMatch};
use cadmpeg_core::CodecError;
use serde_json::Value;
#[path = "dialect/registry_ids.rs"]
pub(crate) mod registry_ids;
use self::registry_ids::{ONSHAPE_BUNDLE_1, ONSHAPE_UNKNOWN};
fn schema_key() -> cadmpeg_core::text::NonBlankString {
    cadmpeg_core::nonblank_const!("schema")
}
/// Classifies a format 1 bundle. `schema` is the manifest's stored schema
/// string; it enters the declared entries verbatim, and no entry is declared
/// without one.
pub(super) fn layers(schema: Option<&str>) -> DialectLayers {
    let matched = DialectMatch::admitted(ONSHAPE_BUNDLE_1);
    DialectLayers::of(match schema {
        Some(schema) => matched.with_declared_entry(schema_key(), schema),
        None => matched,
    })
}
/// The identification of an intact format 1 bundle that the reader refuses.
/// `schema` is the manifest's stored schema string, when the manifest was read.
pub(super) fn refused(schema: Option<&str>) -> DialectLayers {
    let refused = DialectMatch::refused(ONSHAPE_BUNDLE_1);
    DialectLayers::of(match schema {
        Some(schema) => refused.with_declared_entry(schema_key(), schema),
        None => refused,
    })
}
pub(super) fn validate(manifest: &Value) -> Result<(), CodecError> {
    let schema = manifest.get("schema").and_then(Value::as_str);
    if crate::archive::is_schema_1(&manifest["schema"]) {
        return Ok(());
    }
    let refused = DialectMatch::refused(ONSHAPE_UNKNOWN);
    Err(CodecError::UnsupportedDialect {
        dialects: Box::new(DialectLayers::of(match schema {
            Some(schema) => refused.with_declared_entry(schema_key(), schema),
            None => refused,
        })),
        message: "Onshape bundle schema is not supported yet; fetch a format 1 bundle".into(),
    })
}
