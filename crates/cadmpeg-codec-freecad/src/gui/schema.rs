// SPDX-License-Identifier: Apache-2.0
//! Admission of the independent `GuiDocument.xml` schema layer.

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Admission {
    /// Schema 1 uses the verified GUI vocabulary.
    Schema1,
    Unverified {
        declaration: Option<String>,
    },
}

pub(super) fn classify(schema_version: Option<&str>) -> Admission {
    match schema_version {
        Some("1") => Admission::Schema1,
        Some(value) => Admission::Unverified {
            declaration: Some(value.to_owned()),
        },
        None => Admission::Unverified { declaration: None },
    }
}
