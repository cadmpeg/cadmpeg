// SPDX-License-Identifier: Apache-2.0
//! Dialect classification for standalone Open CASCADE `BRep` files.

use cadmpeg_brep::{BrepForm, BrepHeader};
use cadmpeg_core::dialect::DialectMatch;

#[path = "dialect/registry_ids.rs"]
pub(crate) mod registry_ids;
use self::registry_ids::{
    BREP_BINARY_V1, BREP_BINARY_V2, BREP_BINARY_V3, BREP_BINARY_V4, BREP_TEXT_V1, BREP_TEXT_V2,
    BREP_TEXT_V3, BREP_UNKNOWN,
};

pub(crate) fn classify(header: BrepHeader) -> DialectMatch {
    match (header.form, header.topology_version) {
        (BrepForm::Text, 1) => DialectMatch::admitted(BREP_TEXT_V1),
        (BrepForm::Text, 2) => DialectMatch::admitted(BREP_TEXT_V2),
        (BrepForm::Text, 3) => DialectMatch::admitted(BREP_TEXT_V3),
        (BrepForm::Binary, 1) => DialectMatch::admitted(BREP_BINARY_V1),
        (BrepForm::Binary, 2) => DialectMatch::admitted(BREP_BINARY_V2),
        (BrepForm::Binary, 3) => DialectMatch::admitted(BREP_BINARY_V3),
        (BrepForm::Binary, 4) => DialectMatch::admitted(BREP_BINARY_V4),
        _ => DialectMatch::refused(BREP_UNKNOWN),
    }
}

#[cfg(test)]
mod tests {
    use super::classify;
    use super::registry_ids::{
        BREP_BINARY_V1, BREP_BINARY_V2, BREP_BINARY_V3, BREP_BINARY_V4, BREP_TEXT_V1, BREP_TEXT_V2,
        BREP_TEXT_V3, BREP_UNKNOWN,
    };
    use cadmpeg_brep::{BrepForm, BrepHeader};
    use cadmpeg_core::dialect::Admission;

    #[test]
    fn classifies_text_and_binary_topology_versions() {
        for (form, version, expected, refused) in [
            (BrepForm::Text, 1, BREP_TEXT_V1, false),
            (BrepForm::Text, 2, BREP_TEXT_V2, false),
            (BrepForm::Text, 3, BREP_TEXT_V3, false),
            (BrepForm::Text, 4, BREP_UNKNOWN, true),
            (BrepForm::Binary, 1, BREP_BINARY_V1, false),
            (BrepForm::Binary, 2, BREP_BINARY_V2, false),
            (BrepForm::Binary, 3, BREP_BINARY_V3, false),
            (BrepForm::Binary, 4, BREP_BINARY_V4, false),
            (BrepForm::Binary, 5, BREP_UNKNOWN, true),
        ] {
            let matched = classify(BrepHeader {
                form,
                topology_version: version,
            });
            assert_eq!(matched.dialect(), &expected);
            assert_eq!(matches!(matched.admission(), Admission::Refused), refused);
        }
    }
}
