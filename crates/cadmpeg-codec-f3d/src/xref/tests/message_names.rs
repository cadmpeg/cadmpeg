// SPDX-License-Identifier: Apache-2.0
//! The names that messages give stored paths.

use std::collections::BTreeMap;

use cadmpeg_ir::ExternalDocument;

use crate::test_support::unplaced_xref_reference;
use crate::xref::lineage::LineageMembers;
use crate::xref::{message_name, XrefTable};
use cadmpeg_f3d_native::records::xref::XrefReference;

fn reference(ordinal: u32, path: &str) -> XrefReference {
    unplaced_xref_reference(ordinal, path, "role-guid")
}

fn assert_tagged(name: &str, file_name: &str) {
    let tag = name
        .strip_prefix(&format!("{file_name:?}"))
        .and_then(|rest| rest.strip_prefix(" ("))
        .and_then(|rest| rest.strip_suffix(')'))
        .unwrap_or_else(|| panic!("{name} is not a tagged {file_name}"));
    assert_eq!(tag.len(), 6, "{name}");
    assert!(tag.bytes().all(|byte| byte.is_ascii_hexdigit()), "{name}");
}

#[test]
fn equal_file_names_take_a_tag_that_depends_on_the_path_alone() {
    let first = "/srv/invented-account/a/part.f3d";
    let second = r"D:\invented-account\b\part.f3d";
    let third = "part.f3d";
    let message_name = |path, known: &[&str]| message_name(path, known.iter().copied());
    let name = message_name(first, &[first, second]);
    assert_tagged(&name, "part.f3d");
    assert_eq!(message_name(first, &[third]), name);
    assert_eq!(message_name(first, &[third, second, first]), name);
    assert_ne!(message_name(second, &[first]), name);
}

#[test]
fn a_percent_encoded_separator_ends_a_folder() {
    for path in [
        "D%3A%5Cinvented-account%5Cpart.f3d",
        "D%3a%5cinvented-account%5cpart.f3d",
        "%2Fsrv%2finvented-account%2Fpart.f3d",
        "D%3Apart.f3d",
    ] {
        assert_eq!(message_name(path, [path]), r#""part.f3d""#, "{path}");
    }
}

#[test]
fn a_trailing_separator_leaves_the_last_component_that_is_not_empty() {
    for path in [
        "D:/invented-account/part.f3d/",
        r"D:\invented-account\part.f3d\\",
        "D%3A%5Cinvented-account%5Cpart.f3d%5C",
    ] {
        assert_eq!(message_name(path, [path]), r#""part.f3d""#, "{path}");
    }
    for path in ["/", r"\\", "%2F%5C"] {
        assert_eq!(message_name(path, [path]), "unnamed reference", "{path}");
    }
}

#[test]
fn lineage_resolution_keeps_the_name_of_a_path() {
    let first = "D:/invented-account/a/part.f3d";
    let second = "D:/invented-account/b/part.f3d";
    let identity = ExternalDocument {
        document_id: cadmpeg_core::text::NonBlankString::new("urn:lineage"),
        version: cadmpeg_core::text::NonBlankString::new("urn:version"),
        ..ExternalDocument::default()
    };
    let members = LineageMembers::new(
        &BTreeMap::from([("part.f3d".to_owned(), identity.clone())]),
        ["part.f3d"].into_iter(),
        |_| true,
    );
    let mut table = XrefTable {
        references: vec![reference(0, first), reference(1, second)],
        documents: BTreeMap::from([(first.to_owned(), identity)]),
        ..XrefTable::default()
    };
    let before_first = table.message_name(first);
    let before_second = table.message_name(second);
    assert_tagged(&before_first, "part.f3d");

    crate::xref::lineage::resolve(&mut table, &members);

    assert_eq!(table.references[0].relative_path.as_str(), "part.f3d");
    assert_eq!(table.message_name(second), before_second);
    assert_eq!(table.identity_losses.len(), 1);
    let message = &table.identity_losses[0].message;
    assert!(
        message.starts_with(&format!(
            "reference {before_first}: resolved to archive member \"part.f3d\" ("
        )),
        "{message}"
    );
    assert!(!message.contains("invented-account"), "{message}");
}

#[test]
fn lineage_resolution_reports_conflicting_identity_and_fills_absent() {
    let redirected = "D:/invented-account/a/part.f3d";
    let key = ExternalDocument {
        document_id: cadmpeg_core::text::NonBlankString::new("urn:lineage"),
        version: cadmpeg_core::text::NonBlankString::new("urn:version-ref"),
        ..ExternalDocument::default()
    };
    let members = LineageMembers::new(
        &BTreeMap::from([("part.f3d".to_owned(), key.clone())]),
        ["part.f3d"].into_iter(),
        |_| true,
    );
    let conflicting = ExternalDocument {
        document_id: cadmpeg_core::text::NonBlankString::new("urn:lineage"),
        version: cadmpeg_core::text::NonBlankString::new("urn:version-member"),
        ..ExternalDocument::default()
    };
    let mut table = XrefTable {
        references: vec![reference(0, redirected)],
        documents: BTreeMap::from([
            (redirected.to_owned(), key.clone()),
            ("part.f3d".to_owned(), conflicting),
        ]),
        ..XrefTable::default()
    };

    crate::xref::lineage::resolve(&mut table, &members);

    assert_eq!(
        table.documents["part.f3d"]
            .version
            .as_ref()
            .unwrap()
            .as_str(),
        "urn:version-member"
    );
    assert!(
        table
            .identity_losses
            .iter()
            .any(|loss| loss.code == crate::loss::F3dLossCode::XrefArchiveIdentityDisagrees.kind()),
        "expected XrefArchiveIdentityDisagrees, got: {:?}",
        table.identity_losses
    );

    let missing_version = ExternalDocument {
        document_id: cadmpeg_core::text::NonBlankString::new("urn:lineage"),
        version: None,
        ..ExternalDocument::default()
    };
    let mut filling = XrefTable {
        references: vec![reference(0, redirected)],
        documents: BTreeMap::from([
            (redirected.to_owned(), key),
            ("part.f3d".to_owned(), missing_version),
        ]),
        ..XrefTable::default()
    };
    crate::xref::lineage::resolve(&mut filling, &members);
    assert_eq!(
        filling.documents["part.f3d"]
            .version
            .as_ref()
            .unwrap()
            .as_str(),
        "urn:version-ref"
    );
    assert!(
        filling
            .identity_losses
            .iter()
            .all(|loss| loss.code != crate::loss::F3dLossCode::XrefArchiveIdentityDisagrees.kind()),
        "absent version must not report a conflict: {:?}",
        filling.identity_losses
    );
}
