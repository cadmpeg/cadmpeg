// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::test_support::assembly_fixture::{
    f3d_with_identity_xrefs, f3d_with_redirections_json, f3z_archive_with_design_description,
    redirections_json,
};
use cadmpeg_core::serde_erase::json;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::products::{ExternalDocument, Storage};
use std::io::Write;

fn assert_identity(document: &ExternalDocument, key: &str) {
    assert_eq!(
        document.document_id.as_ref().map(NonBlankString::as_str),
        Some(format!("urn:adsk.wipprod:dm.lineage:{key}").as_str())
    );
    assert_eq!(
        document.version.as_ref().map(NonBlankString::as_str),
        Some(format!("urn:adsk.wipprod:fs.file:vf.{key}?version=1").as_str())
    );
}

#[test]
fn redirections_state_self_and_linked_document_urns() {
    let bytes = f3d_with_identity_xrefs("assembly-design", "root.f3d", &[("child.f3d", XREF_ROLE)]);
    let decoded = crate::test_support::native_fixture::decode_full(&bytes);
    let definitions = &decoded.ir().model.product_definitions;
    let root = definitions.iter().find(|row| row.is_root()).unwrap();
    let Storage::File { document, .. } = &root.storage else {
        panic!("file root")
    };
    assert_identity(document, "RootKey");
    let external = definitions
        .iter()
        .find_map(|row| match &row.storage {
            Storage::External(document) => Some(document),
            _ => None,
        })
        .unwrap();
    assert_identity(external, "Key0");
    assert_eq!(
        external.path.as_ref().map(NonBlankString::as_str),
        Some("child.f3d")
    );
    assert_eq!(
        crate::test_support::native_fixture::f3d_native(decoded.ir())
            .xref_designs
            .len(),
        2
    );
}

#[test]
fn archive_description_supplies_member_and_unresolved_link_identities() {
    let mut table: serde_json::Value = serde_json::from_str(&redirections_json(
        "root.f3d",
        &[("child.f3d", XREF_ROLE), ("missing.f3d", "missing-role")],
    ))
    .unwrap();
    for design in table["designs"].as_array_mut().unwrap() {
        design["lineageUrn"] = "".into();
        design["versionUrn"] = "".into();
    }
    let root = f3d_with_redirections_json("assembly-design", &json::to_vec(&table).unwrap());
    let child = include_bytes!("../../tests/golden/fixtures/generated_unit_cube.f3d");
    let objects: Vec<_> = [
        ("root.f3d", "Root"),
        ("child.f3d", "Child"),
        ("missing.f3d", "Missing"),
        ("embedded.f3d", "Embedded"),
    ]
    .iter()
    .map(|(path, key)| {
        cadmpeg_core::json!({
            "relativePath": path,
            "lineage": format!("urn:adsk.wipprod:dm.lineage:{key}"),
            "about": format!("urn:adsk.wipprod:fs.file:vf.{key}?version=1")
        })
    })
    .collect();
    let description =
        cadmpeg_core::json!({"designDescription":{"designGraphs":[{"designObjects":objects}]}});
    let bytes = f3z_archive_with_design_description(
        "root.f3d",
        &[("root.f3d", &root), ("child.f3d", child)],
        &json::to_vec(&description).unwrap(),
    );
    let decoded = crate::test_support::archive_session::decode(
        &mut Cursor::new(bytes),
        &DecodeOptions::default(),
    )
    .unwrap();
    let definitions = &decoded.ir().model.product_definitions;
    for (key, path) in [
        ("Root", None),
        ("Child", Some("child.f3d")),
        ("Missing", Some("missing.f3d")),
    ] {
        let document = definitions
            .iter()
            .find_map(|row| match &row.storage {
                Storage::File { document, .. } if path.is_none() && row.is_root() => Some(document),
                Storage::File { document, .. } | Storage::External(document)
                    if path.is_some()
                        && document.path.as_ref().map(NonBlankString::as_str) == path =>
                {
                    Some(document)
                }
                _ => None,
            })
            .unwrap();
        assert_identity(document, key);
    }
    assert_eq!(decoded.ir().geometry.bodies.len(), 1);
    assert_eq!(decoded.ir().geometry.faces.len(), 6);
    assert_eq!(
        definitions
            .iter()
            .filter(|row| matches!(row.storage, Storage::External(_)))
            .count(),
        1
    );
}

fn api_export_with_placements(linked: bool, terminal: Option<(u8, &str)>) -> Vec<u8> {
    api_export_with_identity_fields(linked, terminal, None)
}

/// A manifest reference extension that states an empty reference run, with
/// no Redirections entry, gives up the extension's bytes in `Manifest.dat`;
/// no loss names an id that no record carries.
#[test]
fn an_unreadable_manifest_reference_extension_is_given_up_in_the_manifest() {
    // A reference role that is no GUID: the extension does not read.
    let bytes = api_export_archive(
        &[("child-role", "ChildKey", "child.f3d")],
        None,
        None,
        false,
    );
    let head = "part manifest-references stream=\"Manifest.dat\" offset=";
    let decoded =
        EditableDecodeResult::from(crate::test_support::native_fixture::decode_full(&bytes));
    crate::test_support::charged_part(
        decoded.ir(),
        &decoded.report().losses,
        (cadmpeg_ir::unknown::part::Cause::Unreadable, head),
        "",
    );
    assert!(
        !decoded
            .report()
            .losses
            .iter()
            .any(|loss| loss.message.contains("f3d:archive:entry#")),
        "{:#?}",
        decoded.report().losses
    );
    crate::test_support::assert_pinned_refusal(bytes, head);
}

fn api_export_with_identity_fields(
    linked: bool,
    terminal: Option<(u8, &str)>,
    blank: Option<&str>,
) -> Vec<u8> {
    api_export_build(linked, terminal, blank, false)
}

fn api_export_build(
    linked: bool,
    terminal: Option<(u8, &str)>,
    blank: Option<&str>,
    keep_redirections: bool,
) -> Vec<u8> {
    let references: &[(&str, &str, &str)] = if linked {
        &[(XREF_ROLE, "ChildKey", "child.f3d")]
    } else {
        &[]
    };
    api_export_archive(references, terminal, blank, keep_redirections)
}

fn api_export_build_placed(
    linked: bool,
    terminal: Option<(u8, &str)>,
    blank: Option<&str>,
    keep_redirections: bool,
    child_path: &str,
    placement: [[f64; 4]; 4],
) -> Vec<u8> {
    let target = [(XREF_ROLE, "ChildKey", child_path)];
    let references: &[(&str, &str, &str)] = if linked { &target } else { &[] };
    api_export_archive_placed(references, terminal, blank, keep_redirections, placement)
}

/// The identity-xref archive whose `Manifest.dat` reference extension states
/// `references`, without `RedirectionsStream.dat` unless `keep_redirections`.
fn api_export_archive(
    references: &[(&str, &str, &str)],
    terminal: Option<(u8, &str)>,
    blank: Option<&str>,
    keep_redirections: bool,
) -> Vec<u8> {
    let bytes = f3d_with_identity_xrefs("assembly-design", "root.f3d", &[("child.f3d", XREF_ROLE)]);
    api_export_rewrite(bytes, references, terminal, blank, keep_redirections)
}

/// `api_export_archive` over an archive whose child is `child_path` and whose
/// occurrence carries `placement`.
fn api_export_archive_placed(
    references: &[(&str, &str, &str)],
    terminal: Option<(u8, &str)>,
    blank: Option<&str>,
    keep_redirections: bool,
    placement: [[f64; 4]; 4],
) -> Vec<u8> {
    let bytes = crate::test_support::assembly_fixture::f3d_without_brep_with_xref_placement(
        "assembly-design",
        "root.f3d",
        "child.f3d",
        XREF_ROLE,
        placement,
    );
    api_export_rewrite(bytes, references, terminal, blank, keep_redirections)
}

fn api_export_rewrite(
    bytes: Vec<u8>,
    references: &[(&str, &str, &str)],
    terminal: Option<(u8, &str)>,
    blank: Option<&str>,
    keep_redirections: bool,
) -> Vec<u8> {
    use std::io::Read;
    let mut source = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let options = cadmpeg_container::member_options(zip::CompressionMethod::Stored);
    for index in 0..source.len() {
        let mut entry = source.by_index(index).unwrap();
        let name = entry.name().unwrap().into_owned();
        if name == "RedirectionsStream.dat" && !keep_redirections {
            continue;
        }
        let mut bytes = Vec::new();
        entry.read_to_end(&mut bytes).unwrap();
        if name == "Manifest.dat" {
            let manifest = crate::manifest::parse_top_level(&bytes).unwrap();
            let mut extension =
                crate::test_support::manifest_fixture::api_reference_extension(references);
            if let Some(field) = blank {
                let mut key = Vec::new();
                crate::test_support::lp_utf16(&mut key, field);
                let at = extension
                    .windows(key.len())
                    .position(|window| window == key)
                    .unwrap()
                    + key.len();
                let count = cadmpeg_core::decode::View::u32_le_at(&extension, at).unwrap();
                extension.splice(at..at + 4 + usize::try_from(count).unwrap() * 2, [0; 4]);
            }
            bytes.splice(manifest.reference_extension, extension);
            if let Some((flag, lineage)) = terminal {
                let mut marker = vec![1];
                crate::test_support::lp_utf16(&mut marker, "NA_EXPORT");
                assert!(bytes.ends_with(&marker));
                bytes.truncate(bytes.len() - marker.len());
                bytes.push(flag);
                if flag == 0 {
                    crate::test_support::lp_utf16(&mut bytes, "Root");
                }
                crate::test_support::lp_utf16(&mut bytes, lineage);
            }
        }
        zip.start_file(name, options).unwrap();
        zip.write_all(&bytes).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

#[test]
fn api_export_manifest_export_marker_keeps_root_lineage_unassigned() {
    let decoded = crate::test_support::native_fixture::decode_full_with_options(
        &api_export_with_placements(true, None),
        &DecodeOptions::default(),
    )
    .unwrap();
    let definitions = &decoded.ir().model.product_definitions;
    let child = definitions
        .iter()
        .find_map(|row| match &row.storage {
            Storage::External(document) => Some(document),
            _ => None,
        })
        .unwrap();
    assert_eq!(child.path.as_ref().unwrap().as_str(), "child.f3d");
    assert_eq!(
        child.document_id.as_ref().unwrap().as_str(),
        "urn:adsk.wipprod:dm.lineage:ChildKey"
    );
    assert_eq!(
        child.version.as_ref().unwrap().as_str(),
        "urn:adsk.wipprod:fs.file:vf.ChildKey?version=7"
    );
    let Storage::File { document, .. } = &definitions
        .iter()
        .find(|row| row.is_root())
        .unwrap()
        .storage
    else {
        panic!("file root")
    };
    assert_eq!(document.path.as_ref().unwrap().as_str(), "root.f3d");
    assert!(document.document_id.is_none());
    assert!(document.version.is_none());
    assert_eq!(decoded.ir().model.occurrences.len(), 1);
    assert_eq!(f3d_native(decoded.ir()).xref_references.len(), 1);
    assert!(f3d_native(decoded.ir()).xref_designs.is_empty());
}

#[test]
fn api_export_terminal_lineage_wins_over_design_zero_and_charges_loss() {
    const TERMINAL: &str = "urn:adsk.wipprod:dm.lineage:TerminalKey";
    let bytes = api_export_build(false, Some((1, TERMINAL)), None, true);
    let decoded = crate::test_support::native_fixture::decode_full(&bytes);
    let root = decoded
        .ir()
        .model
        .product_definitions
        .iter()
        .find(|row| row.is_root())
        .unwrap();
    let Storage::File { document, .. } = &root.storage else {
        panic!("file root")
    };
    assert_eq!(
        document.document_id.as_ref().map(NonBlankString::as_str),
        Some(TERMINAL)
    );
    assert!(decoded.report().losses.iter().any(|loss| {
        loss.code.local_code() == "xref.lineage-disagrees"
            && loss.message.contains(TERMINAL)
            && loss.message.contains("urn:adsk.wipprod:dm.lineage:RootKey")
    }));
}

#[test]
fn api_export_blank_document_identity_keeps_placements_and_occurrences() {
    for field in ["LineageUrn", "URL"] {
        let bytes = api_export_with_identity_fields(true, None, Some(field));
        let decoded = crate::test_support::native_fixture::decode_full(&bytes);
        assert_eq!(decoded.ir().model.occurrences.len(), 1);
        assert_eq!(f3d_native(decoded.ir()).xref_references.len(), 1);
        let child = decoded
            .ir()
            .model
            .product_definitions
            .iter()
            .find_map(|row| match &row.storage {
                Storage::External(document) => Some(document),
                _ => None,
            })
            .unwrap();
        assert_eq!(child.document_id.is_none(), field == "LineageUrn");
        assert_eq!(child.version.is_none(), field == "URL");
        assert!(decoded
            .report()
            .losses
            .iter()
            .any(|loss| loss.code.local_code() == "xref.identity-blank"
                && loss.message.contains(field)));
    }
}

#[test]
fn f3z_conflicting_description_identity_keeps_member_geometry_and_identity() {
    let targets = [
        ("child.f3d", XREF_ROLE),
        ("missing.f3d", "66666666-7777-4888-8999-aaaaaaaaaaaa"),
    ];
    let mut table: serde_json::Value =
        serde_json::from_str(&redirections_json("root.f3d", &targets)).unwrap();
    table["designs"][2]["lineageUrn"] = "".into();
    table["designs"][2]["versionUrn"] = "".into();
    let root = crate::test_support::assembly_fixture::f3d_with_reference_table_and_identity_xrefs(
        "assembly-design",
        "root.f3d",
        &targets,
        &json::to_vec(&table).unwrap(),
    );
    let child = include_bytes!("../../tests/golden/fixtures/generated_unit_cube.f3d");
    let description = cadmpeg_core::json!({"designDescription":{"designGraphs":[{"designObjects":[
        {"relativePath":"root.f3d", "lineage":"urn:first", "about":"urn:version:first"},
        {"relativePath":"root.f3d", "lineage":"urn:second", "about":"urn:version:second"},
        {"relativePath":"missing.f3d", "lineage":"", "about":""},
        {"relativePath":"missing.f3d", "lineage":"urn:present", "about":"urn:version:present"}
    ]}]}});
    let bytes = f3z_archive_with_design_description(
        "root.f3d",
        &[("root.f3d", &root), ("child.f3d", child)],
        &json::to_vec(&description).unwrap(),
    );
    let decoded = crate::test_support::archive_session::decode(
        &mut Cursor::new(bytes),
        &DecodeOptions::default(),
    )
    .unwrap();
    let root = decoded
        .ir()
        .model
        .product_definitions
        .iter()
        .find(|row| row.is_root())
        .unwrap();
    let Storage::File { document, .. } = &root.storage else {
        panic!("file root")
    };
    assert_identity(document, "RootKey");
    let missing = decoded
        .ir()
        .model
        .product_definitions
        .iter()
        .find_map(|row| match &row.storage {
            Storage::External(document)
                if document.path.as_ref().map(NonBlankString::as_str) == Some("missing.f3d") =>
            {
                Some(document)
            }
            _ => None,
        })
        .unwrap();
    assert_eq!(
        missing.document_id.as_ref().unwrap().as_str(),
        "urn:present"
    );
    assert_eq!(
        missing.version.as_ref().unwrap().as_str(),
        "urn:version:present"
    );
    assert_eq!(decoded.ir().geometry.bodies.len(), 1);
    assert_eq!(decoded.ir().geometry.faces.len(), 6);
    assert_eq!(
        decoded
            .report()
            .losses
            .iter()
            .filter(|loss| loss.code.local_code() == "xref.archive-identity-disagrees")
            .count(),
        2
    );
}

const CHILD_LINEAGE: &str = "urn:adsk.wipprod:dm.lineage:ChildKey";
const CHILD_VERSION: &str = "urn:adsk.wipprod:fs.file:vf.ChildKey?version=7";

/// Translation of the placement that the lineage bundles carry.
const LINEAGE_PLACEMENT_X: f64 = 7.0;

fn lineage_placement() -> [[f64; 4]; 4] {
    let mut rows = crate::xref::IDENTITY_ROWS;
    rows[0][3] = LINEAGE_PLACEMENT_X;
    rows
}

/// A reference of an F3Z root, named `reference_path` and without
/// `RedirectionsStream.dat` unless `keep_redirections`, decoded against a
/// description that states `objects`. `extra_members` are further archive
/// members.
fn decode_lineage_bundle_with(
    reference_path: &str,
    keep_redirections: bool,
    objects: &[(&str, &str, &str)],
    extra_members: &[&str],
) -> cadmpeg_ir::codec::DecodeResult {
    let root = api_export_build_placed(
        true,
        None,
        None,
        keep_redirections,
        reference_path,
        lineage_placement(),
    );
    let child = include_bytes!("../../tests/golden/fixtures/generated_unit_cube.f3d");
    let objects: Vec<_> = objects
        .iter()
        .map(|(path, lineage, version)| {
            cadmpeg_core::json!({"relativePath": path, "lineage": lineage, "about": version})
        })
        .collect();
    let description =
        cadmpeg_core::json!({"designDescription":{"designGraphs":[{"designObjects":objects}]}});
    let mut members: Vec<(&str, &[u8])> = vec![
        ("root.f3d", &root),
        ("child.f3d", child),
        ("other.f3d", child),
    ];
    members.extend(extra_members.iter().map(|name| (*name, &child[..])));
    let bytes = f3z_archive_with_design_description(
        "root.f3d",
        &members,
        &serde_json::to_vec(&description).unwrap(),
    );
    crate::test_support::archive_session::decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .unwrap()
}

/// A cache-path-named reference of an F3Z root without `RedirectionsStream.dat`,
/// decoded against a description that states `objects`.
fn decode_lineage_bundle(objects: &[(&str, &str, &str)]) -> cadmpeg_ir::codec::DecodeResult {
    decode_lineage_bundle_with("cache/original-child.f3d", false, objects, &[])
}

/// The occurrence transform rows of the only external occurrence.
fn only_occurrence_rows(decoded: &cadmpeg_ir::codec::DecodeResult) -> [[f64; 4]; 4] {
    let occurrences = &decoded.ir().model.occurrences;
    assert_eq!(occurrences.len(), 1);
    occurrences[0].transform.unwrap().rows()
}

fn loss_count(decoded: &cadmpeg_ir::codec::DecodeResult, code: &str) -> usize {
    decoded
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code.local_code() == code)
        .count()
}

#[test]
fn f3z_reference_without_redirections_resolves_by_lineage_and_version() {
    let decoded = decode_lineage_bundle(&[
        ("root.f3d", "urn:lineage:root", "urn:version:root"),
        ("child.f3d", CHILD_LINEAGE, CHILD_VERSION),
    ]);
    assert_eq!(decoded.ir().geometry.bodies.len(), 1);
    assert_eq!(decoded.ir().geometry.faces.len(), 6);
    assert_eq!(loss_count(&decoded, "xref.redirection-from-lineage"), 1);
    assert_eq!(loss_count(&decoded, "xref.member-missing"), 0);
    let references = &f3d_native(decoded.ir()).xref_references;
    assert_eq!(references.len(), 1);
    assert_eq!(references[0].relative_path.as_str(), "child.f3d");
    // The resolved child carries the stored placement, as the same reference
    // does when a RedirectionsStream.dat names the member.
    let rows = only_occurrence_rows(&decoded);
    let by_table = decode_lineage_bundle_with(
        "child.f3d",
        true,
        &[("child.f3d", CHILD_LINEAGE, CHILD_VERSION)],
        &[],
    );
    let expected = only_occurrence_rows(&by_table);
    assert!(expected[0][3].abs() > 1.0e-9, "{expected:?}");
    for (row, expected_row) in rows.iter().zip(&expected) {
        for (value, expected_value) in row.iter().zip(expected_row) {
            assert!((value - expected_value).abs() <= 1.0e-9, "{rows:?}");
        }
    }
}

#[test]
fn f3z_reference_without_unique_lineage_match_keeps_the_path() {
    let cases: [&[(&str, &str, &str)]; 4] = [
        // No entry states the reference's lineage.
        &[("child.f3d", "urn:lineage:other", CHILD_VERSION)],
        // The lineage matches, the version differs.
        &[("child.f3d", CHILD_LINEAGE, "urn:version:other")],
        // Two members state the same pair.
        &[
            ("child.f3d", CHILD_LINEAGE, CHILD_VERSION),
            ("other.f3d", CHILD_LINEAGE, CHILD_VERSION),
        ],
        // The one match names no archive member.
        &[("absent.f3d", CHILD_LINEAGE, CHILD_VERSION)],
    ];
    for objects in cases {
        let decoded = decode_lineage_bundle(objects);
        assert_eq!(loss_count(&decoded, "xref.redirection-from-lineage"), 0);
        assert_eq!(loss_count(&decoded, "xref.member-missing"), 1);
        assert_eq!(decoded.ir().geometry.bodies.len(), 0);
        let ambiguous = usize::from(objects.len() == 2 && objects[0].1 == objects[1].1);
        assert_eq!(loss_count(&decoded, "xref.lineage-ambiguous"), ambiguous);
        let references = &f3d_native(decoded.ir()).xref_references;
        assert_eq!(
            references[0].relative_path.as_str(),
            "cache/original-child.f3d"
        );
    }
}

/// `archive` with the entry `name` replaced by an entry whose deflate payload
/// is invalid. The entry is the first in the archive.
fn with_unreadable_entry(archive: &[u8], name: &str) -> Vec<u8> {
    use std::io::Read;
    let mut source = zip::ZipArchive::new(Cursor::new(archive.to_vec())).unwrap();
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let deflated = cadmpeg_container::member_options(zip::CompressionMethod::Deflated);
    zip.start_file(name, deflated).unwrap();
    zip.write_all(&[b'x'; 64]).unwrap();
    let stored = cadmpeg_container::member_options(zip::CompressionMethod::Stored);
    for index in 0..source.len() {
        let mut entry = source.by_index(index).unwrap();
        let entry_name = entry.name().unwrap().into_owned();
        if entry_name == name {
            continue;
        }
        let mut bytes = Vec::new();
        entry.read_to_end(&mut bytes).unwrap();
        zip.start_file(entry_name, stored).unwrap();
        zip.write_all(&bytes).unwrap();
    }
    let mut bytes = zip.finish().unwrap().into_inner();
    let local_header = 30;
    let extra = usize::from(u16::from_le_bytes([bytes[28], bytes[29]]));
    assert_eq!(&bytes[local_header..][..name.len()], name.as_bytes());
    // Block type 3 is reserved.
    bytes[local_header + name.len() + extra] = 0x07;
    bytes
}

/// A placed root whose child reference names a cache path that no member has.
fn root_with_a_cached_child_path() -> Vec<u8> {
    api_export_build_placed(
        true,
        None,
        None,
        false,
        "cache/original-child.f3d",
        lineage_placement(),
    )
}

#[test]
fn f3z_lineage_candidate_with_an_unreadable_payload_keeps_the_ambiguity() {
    // Two listed members state the pair. One payload fails to inflate, so the
    // archive has two candidates and the reference keeps its path.
    let root = root_with_a_cached_child_path();
    let child = include_bytes!("../../tests/golden/fixtures/generated_unit_cube.f3d");
    let description = cadmpeg_core::json!({"designDescription":{"designGraphs":[{"designObjects":[
        {"relativePath":"child.f3d","lineage":CHILD_LINEAGE,"about":CHILD_VERSION},
        {"relativePath":"other.f3d","lineage":CHILD_LINEAGE,"about":CHILD_VERSION}
    ]}]}});
    let bytes = f3z_archive_with_design_description(
        "root.f3d",
        &[
            ("root.f3d", &root),
            ("child.f3d", child),
            ("other.f3d", child),
        ],
        &serde_json::to_vec(&description).unwrap(),
    );
    let bytes = with_unreadable_entry(&bytes, "other.f3d");
    let decoded = crate::test_support::archive_session::decode(
        &mut Cursor::new(bytes),
        &DecodeOptions::default(),
    )
    .unwrap();
    assert_eq!(loss_count(&decoded, "xref.redirection-from-lineage"), 0);
    assert_eq!(loss_count(&decoded, "xref.lineage-ambiguous"), 1);
    let references = &f3d_native(decoded.ir()).xref_references;
    assert_eq!(
        references[0].relative_path.as_str(),
        "cache/original-child.f3d"
    );
}
