// SPDX-License-Identifier: Apache-2.0
//! Dialect classification for standalone Siemens JT files.
//!
//! [`classify`] is the single construction path for a `jt:` [`DialectMatch`].
//! The major version parsed from the 80-byte file-header version string selects
//! `jt:v8`, `jt:v9`, or `jt:v10`; any other valid major version resolves to
//! `jt:unknown` (refused on decode).

use cadmpeg_core::dialect::DialectMatch;
use cadmpeg_jt::version::JtVersionField;

#[path = "dialect/registry_ids.rs"]
pub(crate) mod registry_ids;
use self::registry_ids::{JT_UNKNOWN, JT_V10, JT_V8, JT_V9};

pub(crate) fn classify(version: &JtVersionField) -> DialectMatch {
    match version.major() {
        8 => DialectMatch::admitted(JT_V8),
        9 => DialectMatch::admitted(JT_V9),
        10 => DialectMatch::admitted(JT_V10),
        _ => DialectMatch::refused(JT_UNKNOWN),
    }
}

#[cfg(test)]
mod tests {
    use super::classify;
    use super::registry_ids::{JT_UNKNOWN, JT_V10, JT_V8, JT_V9};
    use cadmpeg_core::dialect::Admission;
    use cadmpeg_jt::version::JtVersionField;

    #[test]
    fn classifies_major_versions_to_registered_dialects() {
        for (banner, expected, refused) in [
            ("Version 8.0", JT_V8, false),
            ("Version 8.1 JT", JT_V8, false),
            ("Version 9.5 JT", JT_V9, false),
            ("Version 10.5 JT", JT_V10, false),
            ("Version 7.0 JT", JT_UNKNOWN, true),
            ("Version 11.0 JT", JT_UNKNOWN, true),
        ] {
            let version = JtVersionField::new(format!("{banner:<80}")).unwrap();
            let matched = classify(&version);
            assert_eq!(matched.dialect(), &expected);
            assert_eq!(matches!(matched.admission(), Admission::Refused), refused);
        }
    }
}
