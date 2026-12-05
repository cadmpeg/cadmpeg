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
pub(super) fn layers() -> DialectLayers {
    DialectLayers::of(
        DialectMatch::admitted(ONSHAPE_BUNDLE_1)
            .with_declared_entry(schema_key(), crate::archive::SCHEMA),
    )
}
pub(super) fn validate(manifest: &Value) -> Result<(), CodecError> {
    let schema = manifest.get("schema").and_then(Value::as_str);
    if schema == Some(crate::archive::SCHEMA) {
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
