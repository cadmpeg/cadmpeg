// SPDX-License-Identifier: Apache-2.0
//! The registry is the oracle for the pinned ids, so the test reads it rather
//! than a second copy of the list.

use super::registry_ids::FORMAT;
use super::{F3dDialect, DECLARED_ROOT_DOCUMENT_MEMBERS, DECLARED_TOP_LEVEL_MANIFEST_VERSION};
use cadmpeg_core::dialect::{Admission, DialectMatch};

fn classify_f3z(members: &[&str]) -> DialectMatch {
    F3dDialect::classify_f3z(members)
}

#[test]
fn enum_and_registry_rows_are_closed_bidirectionally() -> Result<(), Box<dyn std::error::Error>> {
    cadmpeg_test_support::assert_dialect_rows_closed(&F3dDialect::ALL.map(F3dDialect::id), FORMAT)?;
    Ok(())
}

#[test]
fn an_f3z_match_names_its_row_and_records_the_root_members() {
    let matched = classify_f3z(&["Assembly.f3d", "Part.f3d"]);

    assert_eq!(matched.format(), FORMAT);
    assert_eq!(matched.dialect().as_str(), "f3d:f3z-multi-document");
    assert_eq!(
        matched.declared()[DECLARED_ROOT_DOCUMENT_MEMBERS],
        "Assembly.f3d,Part.f3d"
    );
    assert!(
        !matched
            .declared()
            .contains_key(DECLARED_TOP_LEVEL_MANIFEST_VERSION),
        "the F3Z branch reads no version field, so it must declare none"
    );
    assert_eq!(matched.admission(), &Admission::Admitted);
}
