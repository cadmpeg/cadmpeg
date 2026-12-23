// SPDX-License-Identifier: Apache-2.0
//! The names that messages give stored paths.

use std::collections::BTreeMap;

use cadmpeg_ir::products::ExternalDocument;

use crate::loss::F3dLossCode;
use crate::records::xref::XrefReference;
use crate::xref::lineage::LineageMembers;
use crate::xref::{message_name, XrefTable};

fn reference(ordinal: u32, path: &str) -> XrefReference {
    XrefReference {
        current_pose: None,
        operation_pose: None,
        contained_poses: Vec::new(),
        owned_poses: Vec::new(),
        hidden_contained: Vec::new(),
        id: format!("f3d:xref:reference#{ordinal}"),
        ordinal,
        occurrence_ordinal: 0,
        placement_source: None,
        from: "root.f3d".to_owned().try_into().unwrap(),
        relative_path: path.to_owned().try_into().unwrap(),
        neutron_role: "role-guid".to_owned().try_into().unwrap(),
        neutron_data: String::new(),
        transform: None,
    }
}

fn assert_tagged(name: &str, file_name: &str) {
    let tag = name
        .strip_prefix(file_name)
        .and_then(|rest| rest.strip_prefix(" ("))
        .and_then(|rest| rest.strip_suffix(')'))
        .unwrap_or_else(|| panic!("{name} is not a tagged {file_name}"));
    assert_eq!(tag.len(), 6, "{name}");
    assert!(tag.bytes().all(|byte| byte.is_ascii_hexdigit()), "{name}");
}

#[test]
fn a_message_names_a_stored_path_by_its_file_name() {
    let posix = "/srv/invented-account/a/part.f3d";
    let windows = r"D:\invented-account\b\part.f3d";
    for path in [posix, windows, "part.f3d"] {
        assert_eq!(message_name(path, [path]), "part.f3d");
    }
    assert_eq!(message_name("other.f3d", [posix, windows]), "other.f3d");
}

#[test]
fn equal_file_names_take_a_tag_that_depends_on_the_path_alone() {
    let first = "/srv/invented-account/a/part.f3d";
    let second = r"D:\invented-account\b\part.f3d";
    let third = "part.f3d";
    let name = message_name(first, [first, second]);
    assert_tagged(&name, "part.f3d");
    assert_eq!(message_name(first, [third]), name);
    assert_eq!(message_name(first, [third, second, first]), name);
    assert_ne!(message_name(second, [first]), name);
}

#[test]
fn a_percent_encoded_separator_ends_a_folder() {
    for path in [
        "D%3A%5Cinvented-account%5Cpart.f3d",
        "D%3a%5cinvented-account%5cpart.f3d",
        "%2Fsrv%2finvented-account%2Fpart.f3d",
        "D%3Apart.f3d",
    ] {
        assert_eq!(message_name(path, [path]), "part.f3d", "{path}");
    }
}

#[test]
fn a_trailing_separator_leaves_the_last_component_that_is_not_empty() {
    for path in [
        "D:/invented-account/part.f3d/",
        r"D:\invented-account\part.f3d\\",
        "D%3A%5Cinvented-account%5Cpart.f3d%5C",
    ] {
        assert_eq!(message_name(path, [path]), "part.f3d", "{path}");
    }
    for path in ["/", r"\\", "%2F%5C"] {
        assert_eq!(message_name(path, [path]), "unnamed reference", "{path}");
    }
}

/// One of two paths with the same file name resolves to an archive member.
/// The unresolved path has the same name before and after.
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
    let before_first = table.message_name(first).into_owned();
    let before_second = table.message_name(second).into_owned();
    assert_tagged(&before_first, "part.f3d");

    crate::xref::lineage::resolve(&mut table, &members);

    assert_eq!(table.references[0].relative_path.as_str(), "part.f3d");
    assert_eq!(table.message_name(second), before_second.as_str());
    assert_eq!(table.identity_losses.len(), 1);
    let message = &table.identity_losses[0].message;
    assert!(
        message.starts_with(&format!(
            "reference {before_first}: resolved to archive member part.f3d ("
        )),
        "{message}"
    );
    assert!(!message.contains("invented-account"), "{message}");
}

#[test]
fn an_unplaced_occurrence_loss_states_the_file_name() {
    let table = XrefTable {
        references: vec![reference(0, "D:/invented-account/Cache/part.f3d")],
        ..XrefTable::default()
    };
    let components = BTreeMap::new();
    let sources = crate::design::components::LocalComponentSources {
        hidden_bodies: None,
        scopes: &[],
        occurrences: &[],
        paths: &[],
        components: &components,
        body_bindings: &[],
        bodies: None,
        limits: cadmpeg_core::decode::ResourceLimits::default(),
    };

    let projection = crate::xref_compose::project_occurrences(&table, &sources, &[]).unwrap();

    let loss = projection
        .losses
        .iter()
        .find(|loss| loss.code == F3dLossCode::XrefPlacementIdentityAssumed.kind())
        .expect("identity placement loss");
    assert!(
        loss.message
            .contains("member part.f3d occurrence placement"),
        "{}",
        loss.message
    );
    assert!(
        !loss.message.contains("invented-account"),
        "{}",
        loss.message
    );
}
