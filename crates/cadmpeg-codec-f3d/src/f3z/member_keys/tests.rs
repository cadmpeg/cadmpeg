// SPDX-License-Identifier: Apache-2.0

use std::collections::BTreeSet;
use std::io::Cursor;

use cadmpeg_ir::codec::DecodeOptions;
use cadmpeg_ir::hash::digest::Sha256Digest;
use cadmpeg_ir::products::Storage;
use cadmpeg_test_support::EditableDecodeResult;

use crate::test_support::assembly_fixture::{f3d_without_brep, f3z_archive, XREF_ROLE};
use crate::test_support::smbh_geometry_fixture::synthetic_geometry_smbh;
use crate::test_support::zip_fixture::f3d_with_smbh;

fn decode(bytes: Vec<u8>) -> EditableDecodeResult {
    EditableDecodeResult::from(
        crate::test_support::archive_session::decode(
            &mut Cursor::new(bytes),
            &DecodeOptions::default(),
        )
        .unwrap(),
    )
}

fn qualified_bodies(alone: &EditableDecodeResult, key: &str) -> BTreeSet<String> {
    body_ids(alone)
        .iter()
        .map(|id| format!("f3d:{key}@{}", id.strip_prefix("f3d:").unwrap()))
        .collect()
}

fn body_ids(decoded: &EditableDecodeResult) -> BTreeSet<String> {
    decoded
        .ir()
        .geometry
        .bodies
        .iter()
        .map(|body| body.id.as_str().to_owned())
        .collect()
}

fn member_definitions(decoded: &EditableDecodeResult) -> Vec<&str> {
    decoded
        .ir()
        .model
        .product_definitions
        .iter()
        .filter(|definition| {
            matches!(
                definition.storage,
                Storage::File {
                    source: Some(_),
                    ..
                }
            )
        })
        .map(|definition| definition.id.as_str())
        .collect()
}

fn scope_findings(decoded: &EditableDecodeResult) -> Vec<String> {
    cadmpeg_check::validate::validate_neutral_with_source_fidelity(
        decoded.ir(),
        decoded.source_fidelity(),
    )
    .unwrap()
    .findings
    .into_iter()
    .filter(|finding| {
        matches!(
            finding.rule.as_str(),
            "products.component-record-scope-unqualified"
                | "products.entity-id-scope-key-names-no-file"
                | "identity_order.entity-id-does-not-match-format"
                | "identity_order.entity-id-not-globally-unique"
        ) || finding.rule.as_str().starts_with("products.file-digest")
    })
    .map(|finding| finding.message)
    .collect()
}

#[test]
fn records_of_each_member_take_its_definition_key() {
    let component = f3d_with_smbh(&synthetic_geometry_smbh());
    let alone = decode(component.clone());
    let root = f3d_without_brep(
        "assembly-design",
        "root.f3d",
        &[("first.f3d", XREF_ROLE), ("second.f3d", XREF_ROLE)],
    );
    let decoded = decode(f3z_archive(
        "root.f3d",
        &[
            ("root.f3d", root.as_slice()),
            ("first.f3d", component.as_slice()),
            ("second.f3d", component.as_slice()),
        ],
    ));

    let bodies = body_ids(&decoded);
    let mut expected = qualified_bodies(&alone, "first.f3d");
    expected.extend(qualified_bodies(&alone, "second.f3d"));
    assert_eq!(bodies, expected);

    assert_eq!(
        member_definitions(&decoded),
        [
            "f3d:xref:product-definition#first.f3d",
            "f3d:xref:product-definition#second.f3d"
        ]
    );
    let digest = Sha256Digest::digest(&component);
    assert_eq!(
        decoded
            .source_fidelity()
            .file_digests
            .iter()
            .map(|(definition, digest)| (definition.as_str(), digest))
            .collect::<Vec<_>>(),
        [
            ("f3d:xref:product-definition#first.f3d", &digest),
            ("f3d:xref:product-definition#second.f3d", &digest)
        ]
    );
    for key in ["first.f3d", "second.f3d"] {
        let image = decoded
            .source_fidelity()
            .retained_record(&format!("f3d:{key}@file:source-image#0"))
            .expect("each member retains its source image under its key");
        assert_eq!(image.data(), Some(component.as_slice()));
        assert!(image.stream().starts_with(&format!("f3d:{key}@")));
    }
    assert!(decoded.ir().model.occurrences.iter().all(|occurrence| {
        cadmpeg_f3d_native::ids::member_key(occurrence.id.as_str())
            .is_none_or(|key| ["first.f3d", "second.f3d"].contains(&key))
    }));
    assert_eq!(scope_findings(&decoded), Vec::<String>::new());
}

#[test]
fn a_path_key_escapes_each_byte_outside_the_kept_set() {
    let component = f3d_with_smbh(&synthetic_geometry_smbh());
    let alone = decode(component.clone());
    let path = "sub dir/p@rt%.f3d";
    let key = "sub%20dir/p%40rt%25.f3d";
    let root = f3d_without_brep("assembly-design", "root.f3d", &[(path, XREF_ROLE)]);
    let decoded = decode(f3z_archive(
        "root.f3d",
        &[("root.f3d", root.as_slice()), (path, component.as_slice())],
    ));

    assert_eq!(
        member_definitions(&decoded),
        [format!("f3d:xref:product-definition#{key}")]
    );
    assert_eq!(body_ids(&decoded), qualified_bodies(&alone, key));
    assert_eq!(scope_findings(&decoded), Vec::<String>::new());
}

#[test]
fn the_placer_of_a_member_does_not_depend_on_reference_order() {
    let component = f3d_with_smbh(&synthetic_geometry_smbh());
    let first = f3d_without_brep("assembly-design", "a.f3d", &[("leaf.f3d", XREF_ROLE)]);
    let second = f3d_without_brep("assembly-design", "b.f3d", &[("leaf.f3d", XREF_ROLE)]);
    for order in [["a.f3d", "b.f3d"], ["b.f3d", "a.f3d"]] {
        let root = f3d_without_brep(
            "assembly-design",
            "root.f3d",
            &[(order[0], XREF_ROLE), (order[1], XREF_ROLE)],
        );
        let decoded = decode(f3z_archive(
            "root.f3d",
            &[
                ("root.f3d", root.as_slice()),
                ("a.f3d", first.as_slice()),
                ("b.f3d", second.as_slice()),
                ("leaf.f3d", component.as_slice()),
            ],
        ));

        assert_eq!(
            member_definitions(&decoded),
            [
                "f3d:a.f3d@xref:product-definition#leaf.f3d",
                "f3d:xref:product-definition#a.f3d",
                "f3d:xref:product-definition#b.f3d"
            ],
            "reference order {order:?}"
        );
        assert_eq!(scope_findings(&decoded), Vec::<String>::new());
    }
}

#[test]
fn root_parameter_scope_rescopes_member_scoped_placed_occurrences() {
    use cadmpeg_ir::ids::{Identity, OccurrenceId, ProductDefinitionId};
    use cadmpeg_ir::products::{Occurrence, ProductDefinition};
    use cadmpeg_ir::ExternalDocument;
    use std::collections::BTreeMap;

    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let token = cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec);
    let mut ir = cadmpeg_ir::CadIr::empty();
    let mut fidelity = cadmpeg_ir::SourceFidelity::new(Sha256Digest::digest(b""));
    let mut joints = Vec::new();
    let mut losses = Vec::new();

    let source = cadmpeg_ir::SourceMeta::classified(
        cadmpeg_core::dialect::DialectLayers::of(cadmpeg_core::dialect::DialectMatch::admitted(
            cadmpeg_core::dialect::DialectId::parse("f3d:manifest-3-2-0-0").unwrap(),
        )),
        BTreeMap::new(),
    );
    let part_def_id = ProductDefinitionId::mint("f3d:xref:product-definition#occ-0").unwrap();
    ir.model.product_definitions.push(ProductDefinition::new(
        part_def_id.clone(),
        Storage::File {
            document: ExternalDocument::path("part.f3d"),
            source: Some(source),
        },
    ));
    let placing_id = OccurrenceId::mint("f3d:model:occurrence#place-0").unwrap();
    let child_id = OccurrenceId::mint("f3d:occ-0@model:occurrence#child").unwrap();
    ir.model.occurrences.push(Occurrence::new(
        placing_id.clone(),
        part_def_id.clone(),
        None,
    ));
    ir.model
        .occurrences
        .push(Occurrence::new(child_id.clone(), part_def_id, None));

    let mut scope_fields = serde_json::Map::new();
    scope_fields.insert(
        "placed_occurrences".to_owned(),
        cadmpeg_core::json!({
            "occurrences": [child_id.as_str()],
        }),
    );
    let root_scope = cadmpeg_ir::NativeRecord::new(
        Identity::new("f3d:Design.dat:design-parameter-scope#1").unwrap(),
        scope_fields,
    )
    .unwrap();
    ir.native.own_mut(token).arenas_mut().insert(
        cadmpeg_core::text::NonBlankString::new("design_parameter_scopes").unwrap(),
        vec![root_scope],
    );

    let instance_scopes = BTreeMap::from([(placing_id, "f3d:occ-0".to_owned())]);
    let keys = super::MemberKeys::new(&ir.model, &instance_scopes, &BTreeMap::new());
    keys.apply(
        &ctx,
        token,
        &mut ir,
        &mut joints,
        &mut fidelity,
        &mut losses,
    )
    .unwrap();

    let scope =
        &ir.native.own(token).expect("f3d namespace").arenas()["design_parameter_scopes"][0];
    let json = scope.canonical_json_view();
    assert!(
        json.contains("f3d:part.f3d@model:occurrence#child"),
        "root scope kept stale member-scoped occurrence: {json}"
    );
}
