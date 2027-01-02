// SPDX-License-Identifier: Apache-2.0
//! Exact JT version text with a bounded decimal version token.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use crate::layout::jt_document_header;

/// Validated 80-byte JT file-header version field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JtVersionField {
    field: String,
    major: u16,
    minor: u16,
}

impl JtVersionField {
    /// Validates an 80-byte ASCII version string starting with `Version <major>.<minor>`.
    pub fn new(field: String) -> Result<Self, &'static str> {
        if field.len() != jt_document_header::BYTE_ORDER
            || !field
                .bytes()
                .all(|byte| byte.is_ascii_graphic() || byte.is_ascii_whitespace())
        {
            return Err(
                "JtVersionField.version_field must contain 80 ASCII graphic or whitespace bytes",
            );
        }
        let token = field
            .strip_prefix("Version ")
            .and_then(|suffix| suffix.split_ascii_whitespace().next())
            .ok_or("JtVersionField.version_field lacks its Version token")?;
        let (major, minor) = token
            .split_once('.')
            .ok_or("JtVersionField.version_field lacks major.minor")?;
        let major = major
            .parse::<u16>()
            .map_err(|_| "JtVersionField.version_field major is not u16")?;
        let minor = minor
            .parse::<u16>()
            .map_err(|_| "JtVersionField.version_field minor is not u16")?;
        Ok(Self {
            field,
            major,
            minor,
        })
    }

    /// Parses an 80-byte slice into a validated [`JtVersionField`].
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, &'static str> {
        let text = std::str::from_utf8(bytes)
            .map_err(|_| "JtVersionField.version_field must be valid ASCII")?;
        Self::new(text.to_owned())
    }

    /// Returns the parsed major version number.
    #[must_use]
    pub const fn major(&self) -> u16 {
        self.major
    }

    /// Returns the parsed minor version number.
    #[must_use]
    pub const fn minor(&self) -> u16 {
        self.minor
    }

    /// Consumes the field and returns the exact 80-byte string.
    #[must_use]
    pub fn into_string(self) -> String {
        self.field
    }

    /// Borrows the exact 80-byte string.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.field
    }
}

#[cfg(test)]
mod tests {
    use super::JtVersionField;

    #[test]
    fn exact_version_text_preserves_numeric_spelling_and_padding() {
        for (text, expected) in [
            ("Version 9.5", (9, 5)),
            ("Version \t+0009.+0010 metadata", (9, 10)),
            ("Version 65535.65535", (65535, 65535)),
        ] {
            let text = format!("{text:<80}");
            let version = JtVersionField::new(text.clone()).unwrap();
            assert_eq!((version.major(), version.minor()), expected);
            assert_eq!(version.into_string(), text);
        }
        for (text, expected_err) in [
            (
                "Version 65536.0",
                "JtVersionField.version_field major is not u16",
            ),
            (
                "Version 9.-1",
                "JtVersionField.version_field minor is not u16",
            ),
            (
                "Version 9.x",
                "JtVersionField.version_field minor is not u16",
            ),
            (
                "Version 9.5.1",
                "JtVersionField.version_field minor is not u16",
            ),
            (
                "Version .5",
                "JtVersionField.version_field major is not u16",
            ),
            (
                "9.5",
                "JtVersionField.version_field lacks its Version token",
            ),
        ] {
            assert_eq!(
                JtVersionField::new(format!("{text:<80}")),
                Err(expected_err)
            );
        }
        assert_eq!(
            JtVersionField::new("Version 9.5".into()),
            Err("JtVersionField.version_field must contain 80 ASCII graphic or whitespace bytes")
        );
    }
}
