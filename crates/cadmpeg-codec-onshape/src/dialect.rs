// SPDX-License-Identifier: Apache-2.0
//! Bundle schema classification.
use cadmpeg_core::dialect::{DialectLayers, DialectMatch};
use cadmpeg_core::CodecError;
#[path = "dialect/registry_ids.rs"]
pub(crate) mod registry_ids;
use self::registry_ids::ONSHAPE_BUNDLE_1;
/// Classifies a format 1 bundle. `schema` is the manifest's stored schema
/// string; it enters the declared entries verbatim, and no entry is declared
/// without one.
pub(super) fn layers(schema: Option<&str>) -> DialectLayers {
    let matched = DialectMatch::admitted(ONSHAPE_BUNDLE_1);
    DialectLayers::of(match schema {
        Some(schema) => {
            matched.with_declared_entry(cadmpeg_core::nonblank_const!("schema"), schema)
        }
        None => matched,
    })
}
pub(super) fn validate(manifest: &serde_json::Value) -> Result<(), CodecError> {
    if crate::archive::is_schema_1(&manifest["schema"]) {
        Ok(())
    } else {
        Err(CodecError::malformed("unsupported Onshape bundle schema"))
    }
}

#[cfg(test)]
mod tests {
    use super::validate;
    use serde_json::json;

    #[test]
    fn schema_version_1_spellings_are_accepted() {
        for schema in crate::archive::SCHEMAS {
            assert!(validate(&json!({"schema": schema})).is_ok());
        }
    }

    #[test]
    fn schema_version_2_spellings_are_rejected() {
        for schema in ["onshape-bundle/2", "dutchman.onshape-bundle/2"] {
            assert!(validate(&json!({"schema": schema})).is_err());
        }
    }
}
