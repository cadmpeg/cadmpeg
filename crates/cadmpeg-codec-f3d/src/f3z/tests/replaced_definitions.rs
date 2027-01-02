// SPDX-License-Identifier: Apache-2.0
//! References to a definition that the merge of an archive replaces.

use super::recovery::damage_local_frame;
use crate::test_support::assembly_fixture::{
    f3d_with_redirections_json, f3d_without_brep, f3z_archive, properties_payload,
    redirections_json, XREF_ROLE,
};
use crate::test_support::native_fixture::f3d_native;
use crate::test_support::smbh_geometry_fixture::synthetic_geometry_smbh;
use crate::test_support::zip_fixture::{f3d_with_smbh, manifest_archive};
use crate::F3dLossCode;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::annotations::AnnotationBuilder;
use cadmpeg_ir::codec::Decoded;
use cadmpeg_ir::ids::{Identity, ProductDefinitionId, TessellationId};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::products::Storage;
use cadmpeg_ir::tessellation::{Meshed, Tessellation, TessellationMesh};
use cadmpeg_ir::{DecodeOptions, Exactness};
use cadmpeg_test_support::EditableDecodeResult;
use std::io::Cursor;

const PREVIEW: &str = "FusionAssetName[Active]/Previews/thumbnail.png";
const CHILD_ROLE: &str = "11112222-3333-4444-5555-666677778888";
const FILE_ROOT: &str = "f3d:model:product-definition#root";

fn assembly_with_damaged_preview(own_name: &str, targets: &[(&str, &str)]) -> Vec<u8> {
    let redirections = redirections_json(own_name, targets);
    let properties = properties_payload(
        br#"{"docstruct":{"version":"1.0.0","type":"assembly-design","subtype":"synthetic","attributes":{}}}"#,
    );
    let mut assembly = manifest_archive(&[
        ("Properties.dat", &properties),
        ("ComponentReferenceData.json", b"{}"),
        ("RedirectionsStream.dat", redirections.as_bytes()),
        (PREVIEW, b"preview"),
    ]);
    damage_local_frame(&mut assembly, PREVIEW);
    assembly
}

fn decode(bytes: &[u8]) -> EditableDecodeResult {
    EditableDecodeResult::from(
        crate::test_support::archive_session::decode(
            &mut Cursor::new(bytes),
            &DecodeOptions::default(),
        )
        .unwrap(),
    )
}

fn assert_valid(decoded: &EditableDecodeResult) {
    let findings = cadmpeg_check::validate::validate_neutral(decoded.ir())
        .unwrap()
        .findings;
    assert!(findings.is_empty(), "{findings:#?}");
}

fn part_links(decoded: &EditableDecodeResult) -> Vec<(String, Vec<String>)> {
    decoded
        .ir()
        .native_unknowns("f3d")
        .unwrap()
        .into_iter()
        .filter(|stub| stub.id.as_str().contains("source:part#"))
        .map(|stub| {
            let links = stub.links.iter().map(|link| link.as_str().to_owned());
            (stub.id.as_str().to_owned(), links.collect())
        })
        .collect()
}

fn definitions(decoded: &EditableDecodeResult) -> Vec<&str> {
    let mut ids = decoded
        .ir()
        .model
        .product_definitions
        .iter()
        .map(|definition| definition.id.as_str())
        .collect::<Vec<_>>();
    ids.sort_unstable();
    ids
}

// CADIR §3.3: a stub links to the innermost record that contains its part. A
// linked document does not contain an entry of the document that links it.
#[test]
fn a_part_of_an_assembly_of_linked_documents_links_to_the_root_of_its_file() {
    let root = |targets| assembly_with_damaged_preview("root.f3d", targets);
    let one = root(&[("first.f3d", XREF_ROLE)]);
    let two = root(&[("first.f3d", XREF_ROLE), ("second.f3d", CHILD_ROLE)]);
    let part = f3d_with_smbh(&synthetic_geometry_smbh());
    let members = [("first.f3d", part.as_slice()), ("second.f3d", &part)];
    let archive = |root: &[u8], linked: usize| {
        let mut entries = vec![("root.f3d", root)];
        entries.extend(&members[..linked]);
        f3z_archive("root.f3d", &entries)
    };
    for (name, bytes) in [
        ("one link, alone", one.clone()),
        ("two links, alone", two.clone()),
        ("one link, archive", archive(&one, 1)),
        ("two links, archive", archive(&two, 2)),
    ] {
        let decoded = decode(&bytes);
        let parts = part_links(&decoded);
        assert_eq!(parts.len(), 1, "{name}: {parts:?}");
        assert_eq!(parts[0].1, [FILE_ROOT], "{name}");
        assert_valid(&decoded);
    }
}

/// States a reference of each kind to `target` in `decoded`.
fn refer(decoded: &mut Decoded, target: &str) {
    let definition = ProductDefinitionId::mint(target).unwrap();
    let mesh = TessellationMesh::List {
        vertices: vec![
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(1.0, 0.0, 0.0),
            Point3::new(0.0, 1.0, 0.0),
        ],
        triangles: vec![[0, 1, 2]],
    };
    let ordinal = decoded.ir.model.tessellations.len();
    let id = TessellationId::mint(format!("f3d:test:mesh#{ordinal}")).unwrap();
    decoded
        .ir
        .model
        .tessellations
        .push(
            Tessellation::new(id, mesh, Vec::new())
                .unwrap()
                .with_of(Meshed::Display {
                    definition: definition.clone(),
                }),
        );
    decoded.body.losses.push(
        F3dLossCode::XrefPlacementUndecoded
            .note(format!("{target} is open, and so is {target}."))
            .with_entity(target)
            .about(target),
    );
    let mut annotations =
        AnnotationBuilder::resume(std::mem::take(&mut decoded.source_fidelity.annotations));
    annotations.exactness(Identity::from(definition.clone()), Exactness::Derived);
    decoded.source_fidelity.annotations = annotations.build();
    let stub = decoded
        .ir
        .native_unknowns("f3d")
        .unwrap()
        .into_iter()
        .find(|stub| stub.id.as_str().contains("source:part#"))
        .unwrap();
    assert!(cadmpeg_ir::unknown::part::link_committed(
        &mut decoded.ir,
        "f3d",
        stub.id.as_str(),
        Identity::from(definition),
    )
    .unwrap());
}

// CADIR §3.2: a removed record takes its annotations with it. Every other
// reference to the record goes to the definition that took its place.
#[test]
fn each_kind_of_reference_goes_to_the_definition_that_took_the_place() {
    const MIDDLE: &str = "f3d:xref:product-definition#middle.f3d";
    const PART: &str = "f3d:middle.f3d@xref:product-definition#part.f3d";
    let root = assembly_with_damaged_preview("root.f3d", &[("middle.f3d", XREF_ROLE)]);
    let middle = assembly_with_damaged_preview("middle.f3d", &[("part.f3d", CHILD_ROLE)]);
    let part = f3d_with_smbh(&synthetic_geometry_smbh());
    let archive = f3z_archive(
        "root.f3d",
        &[
            ("root.f3d", root.as_slice()),
            ("middle.f3d", middle.as_slice()),
            ("part.f3d", part.as_slice()),
        ],
    );
    for (member, target, replacement) in [
        ("root.f3d", "f3d:xref:document#middle.f3d", MIDDLE),
        ("middle.f3d", "f3d:xref:document#part.f3d", PART),
        ("middle.f3d", FILE_ROOT, MIDDLE),
    ] {
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let (ctx, view) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
            &archive,
            &arena,
            &cadmpeg_core::decode::DecodePolicy::default(),
        )
        .unwrap();
        let session = crate::F3dCodec.open_archive(&ctx, view).unwrap();
        let mut members = session
            .members()
            .iter()
            .map(|member| session.decode_member(member.id()).unwrap())
            .collect::<Vec<_>>();
        let held = members
            .iter_mut()
            .find(|held| held.id() == member)
            .and_then(|held| held.decoded.as_mut())
            .unwrap()
            .as_mut()
            .unwrap();
        refer(held, target);
        let decoded =
            EditableDecodeResult::from(session.compose(members, &Default::default()).unwrap());

        assert_eq!(definitions(&decoded), [PART, FILE_ROOT, MIDDLE]);
        let [mesh] = decoded.ir().model.tessellations.as_slice() else {
            panic!("one mesh");
        };
        assert_eq!(
            mesh.of,
            Meshed::Display {
                definition: ProductDefinitionId::mint(replacement).unwrap()
            }
        );
        let prefix = if member == "root.f3d" {
            "f3d:source:"
        } else {
            "f3d:middle.f3d@"
        };
        let parts = part_links(&decoded);
        let (_, links) = parts.iter().find(|(id, _)| id.starts_with(prefix)).unwrap();
        // The merge states the container of a part of a member itself.
        let container = if member == "root.f3d" {
            replacement
        } else {
            MIDDLE
        };
        assert_eq!(links.as_slice(), [container], "{member}: {target}");
        let loss = decoded
            .report()
            .losses
            .iter()
            .find(|loss| {
                loss.code == F3dLossCode::XrefPlacementUndecoded.kind() && loss.entity.is_some()
            })
            .unwrap();
        assert!(
            loss.message
                .ends_with(&format!("{replacement} is open, and so is {replacement}.")),
            "{}",
            loss.message
        );
        assert_eq!(loss.entity.as_deref(), Some(replacement));
        assert_eq!(loss.subjects().collect::<Vec<_>>(), [replacement; 2]);
        let annotated = &decoded.source_fidelity().annotations;
        assert!(annotated
            .exactness()
            .keys()
            .all(|key| !key.owner().contains("product-definition#")
                && !key.owner().contains("document#")));
        assert_valid(&decoded);
    }
}

#[test]
fn a_document_that_an_occurrence_still_places_keeps_its_definition() {
    let root = f3d_without_brep("assembly-design", "root.f3d", &[("middle.f3d", XREF_ROLE)]);
    let middle = f3d_without_brep("assembly-design", "middle.f3d", &[("root.f3d", CHILD_ROLE)]);
    let decoded = decode(&f3z_archive(
        "root.f3d",
        &[
            ("root.f3d", root.as_slice()),
            ("middle.f3d", middle.as_slice()),
        ],
    ));
    assert_eq!(
        definitions(&decoded),
        [
            "f3d:middle.f3d@xref:document#root.f3d",
            FILE_ROOT,
            "f3d:xref:product-definition#middle.f3d",
        ]
    );
    assert_valid(&decoded);
}

fn version_urn(version: u32) -> String {
    format!("urn:adsk.wipprod:fs.file:vf.Key0?version={version}")
}

/// A document that places `part.f3d` and states `version` of it.
fn placing_part(own_name: &str, version: u32) -> Vec<u8> {
    let redirections = redirections_json(own_name, &[("part.f3d", CHILD_ROLE)])
        .replace(&version_urn(1), &version_urn(version));
    f3d_with_redirections_json("assembly-design", redirections.as_bytes())
}

// F3D §1.4: each document has a table of design entries. Entry 0 states the
// document itself, and each other entry states a document that it places.
#[test]
fn each_document_keeps_what_its_table_states_for_a_member() {
    let root = f3d_without_brep("assembly-design", "root.f3d", &[("middle.f3d", XREF_ROLE)]);
    let part = redirections_json("part.f3d", &[])
        .replace("RootKey", "Key0")
        .replace(r#""file-version":1"#, r#""file-version":3"#)
        .replace(r#""displayName":"root""#, r#""displayName":"own name""#)
        .replace(&version_urn(1), &version_urn(2));
    let part = f3d_with_redirections_json("part-design", part.as_bytes());
    let nested = |version| {
        let middle = placing_part("middle.f3d", version);
        f3z_archive(
            "root.f3d",
            &[
                ("root.f3d", root.as_slice()),
                ("middle.f3d", middle.as_slice()),
                ("part.f3d", part.as_slice()),
            ],
        )
    };
    let direct = |version| {
        let root = placing_part("root.f3d", version);
        f3z_archive(
            "root.f3d",
            &[("root.f3d", root.as_slice()), ("part.f3d", part.as_slice())],
        )
    };
    for (name, archive, scope, stated) in [
        ("nested, another version", nested(7), "middle.f3d@", 7),
        ("nested, the same version", nested(2), "middle.f3d@", 2),
        ("root, another version", direct(7), "", 7),
    ] {
        let decoded = decode(&archive);
        let definitions = &decoded.ir().model.product_definitions;
        assert!(
            definitions
                .iter()
                .all(|held| !matches!(held.storage, Storage::External(_))),
            "{name}"
        );
        let definition = format!("f3d:{scope}xref:product-definition#part.f3d");
        let Some(Storage::File { document, .. }) = definitions
            .iter()
            .find(|held| held.id.as_str() == definition)
            .map(|held| &held.storage)
        else {
            panic!("{name}: no file definition {definition}");
        };
        let own = document.version.as_ref().map(NonBlankString::as_str);
        assert_eq!(own, Some(version_urn(2).as_str()), "{name}");
        let designs = f3d_native(decoded.ir()).xref_designs;
        let rows = designs
            .iter()
            .filter(|design| design.target_file_name.as_str() == "part.f3d")
            .map(|design| {
                let version = design.version_urn.clone();
                let display_name = design.display_name.as_str();
                (
                    design.id.clone(),
                    version,
                    design.file_version,
                    display_name,
                )
            })
            .collect::<std::collections::BTreeSet<_>>();
        let placing = format!("f3d:{scope}xref:design#1");
        let own = "f3d:part.f3d@xref:design#0".to_owned();
        assert_eq!(
            rows,
            [
                (placing, version_urn(stated), 1, "component0"),
                (own, version_urn(2), 3, "own name"),
            ]
            .into(),
            "{name}"
        );
        assert_valid(&decoded);
    }
}
