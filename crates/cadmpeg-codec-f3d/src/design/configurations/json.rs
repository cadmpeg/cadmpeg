// SPDX-License-Identifier: Apache-2.0
//! Parse configuration JSON within the session's limits.

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use serde_json::Value;

pub(super) fn parse_configuration_payload(
    ctx: &DecodeContext<'_>,
    entry_name: &str,
    bytes: &[u8],
) -> Result<Value, CodecError> {
    let malformed = |error: &dyn std::fmt::Display| {
        CodecError::malformed(format_args!(
            "invalid F3D configuration JSON {entry_name}: {error}"
        ))
    };
    let text = std::str::from_utf8(bytes).map_err(|error| malformed(&error))?;
    ctx.parse_json_value(text, "parse F3D configuration JSON")
        .map_err(|error| match error {
            CodecError::Malformed(message) => malformed(&message),
            error => error,
        })
}

#[cfg(test)]
mod tests;
