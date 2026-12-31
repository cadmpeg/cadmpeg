// SPDX-License-Identifier: Apache-2.0
//! Materials-module unit tests and appearance suites.
#![allow(
    clippy::cloned_ref_to_slice_refs,
    clippy::default_trait_access,
    clippy::if_not_else,
    clippy::needless_pass_by_value,
    clippy::range_plus_one,
    clippy::semicolon_if_nothing_returned,
    clippy::trivially_copy_pass_by_ref
)]

use cadmpeg_ir::codec::write::EncodeInput;
use std::io::{Cursor, Write};

use cadmpeg_ir::codec::write::Encoder;
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use zip::CompressionMethod;

use crate::loss::F3dLossCode;
use crate::test_support::body_map_fixture::resolved_body_binding;
use crate::test_support::lp_utf16;
use crate::test_support::manifest_fixture::write_synthetic_manifests;
use crate::test_support::native_fixture::{
    f3d_native, f3d_native_mut, update_f3d_native, TestEncode,
};
use crate::test_support::protein_fixture::generated_instance_properties_for;
use crate::test_support::round_trip::{decode_full_smbh, rewrite_and_decode_full};
use crate::test_support::smbh_geometry_fixture::{
    synthetic_geometry_smbh, synthetic_geometry_with_attribute_smbh,
    synthetic_geometry_with_sketch_link_smbh, synthetic_mixed_smbh, SketchLinkForm,
};
use crate::test_support::streams_fixture::design_metastream_with_records;
use crate::test_support::zip_fixture::{
    f3d_with_smbh, f3d_with_smbh_and_instance_properties, f3d_with_smbh_and_protein, with_scan,
};
use crate::F3dCodec;

use super::{RECORD_MARKER, STREAM_HEADER_LEN};

fn three_record_instance() -> Vec<u8> {
    instance_of(&[
        ("KnownSchema", "first-guid", &[]),
        ("MissingSchema", "rejected-guid", &[]),
        ("KnownSchema", "third-guid", &[]),
    ])
}

/// An instance stream with one page for each record: its schema, its GUID, and
/// its property values.
fn instance_of(records: &[(&str, &str, &[u8])]) -> Vec<u8> {
    let mut instance = Vec::new();
    for (schema, guid, values) in records {
        let mut logical = RECORD_MARKER.to_vec();
        for value in [schema, guid, "base", ""] {
            super::push_lp_text(&mut logical, value).unwrap();
        }
        logical.extend_from_slice(values);
        if instance.is_empty() {
            instance.extend_from_slice(
                &(u32::try_from(super::PAGE_SIZE).expect("fixture value fits u32")).to_le_bytes(),
            );
            instance.extend_from_slice(&[0; STREAM_HEADER_LEN - 4]);
        }
        let body = &logical[RECORD_MARKER.len()..];
        let mut page = super::TERMINAL_MARKER.to_vec();
        page.extend_from_slice(&u16::try_from(body.len()).unwrap().to_le_bytes());
        page.extend_from_slice(&[0; 2]);
        page.extend_from_slice(body);
        page.resize(super::PAGE_SIZE, 0);
        instance.extend_from_slice(&page);
    }
    instance
}

#[test]
fn protein_rejections_preserve_valid_records_and_give_up_the_rejected_record() {
    let instance = three_record_instance();
    let stored = cadmpeg_container::member_options(CompressionMethod::Stored);
    let mut archive = zip::ZipWriter::new(Cursor::new(Vec::new()));
    archive
        .start_file("Schemas/KnownSchema.xml", stored)
        .unwrap();
    archive
        .write_all(br#"<Schema><UID val="KnownSchema"/></Schema>"#)
        .unwrap();
    archive
        .start_file("AssetData/InstanceProperties.bin", stored)
        .unwrap();
    archive.write_all(&instance).unwrap();
    let protein = archive.finish().unwrap().into_inner();
    let edits = ["first-guid", "third-guid"]
        .into_iter()
        .map(|guid| (guid.to_owned(), super::ProteinAppearanceEdit::default()))
        .collect();
    let mut notes = Vec::new();
    let (patched, guids) = super::patch_protein_appearances(
        &protein,
        &edits,
        &mut notes,
        &cadmpeg_core::decode::test_support::desktop_decode_context(),
    )
    .unwrap();
    assert_eq!(
        guids.into_iter().collect::<Vec<_>>(),
        ["first-guid", "third-guid"]
    );
    assert_eq!(notes.len(), 1);
    assert!(notes[0].contains("record 1 rejected") && notes[0].contains("MissingSchema"));
    let mut patched_archive = zip::ZipArchive::new(Cursor::new(patched)).unwrap();
    let mut retained = Vec::new();
    std::io::Read::read_to_end(
        &mut patched_archive
            .by_name("AssetData/InstanceProperties.bin")
            .unwrap(),
        &mut retained,
    )
    .unwrap();
    assert_eq!(retained, instance);

    let mut archive = zip::ZipWriter::new(Cursor::new(Vec::new()));
    write_synthetic_manifests(&mut archive, stored);
    archive
        .start_file(
            "FusionAssetName[Active]/ProteinAssets.BlobParts/ProteinAsset.0.protein",
            stored,
        )
        .unwrap();
    archive.write_all(&protein).unwrap();
    let bytes = archive.finish().unwrap().into_inner();
    let decoded = crate::test_support::native_fixture::decode_full(&bytes.clone());
    assert_eq!(
        decoded
            .ir()
            .model
            .appearances
            .iter()
            .map(|appearance| appearance.asset_guid.as_deref())
            .collect::<Vec<_>>(),
        [Some("first-guid"), Some("third-guid")]
    );
    let head = "part protein-record stream=\"FusionAssetName[Active]/ProteinAssets.BlobParts/\
        ProteinAsset.0.protein/AssetData/InstanceProperties.bin\" offset=";
    let charge = crate::test_support::charged_part(
        decoded.ir(),
        &decoded.report().losses,
        (cadmpeg_ir::unknown::part::Cause::Undecoded, head),
        "",
    );
    assert!(
        charge.message.contains("MissingSchema"),
        "{}",
        charge.message
    );
    assert!(!decoded
        .report()
        .notes
        .iter()
        .any(|note| note.contains("rejected")));
    crate::test_support::assert_pinned_acceptance(bytes);
}

#[test]
fn protein_members_recovered_from_local_headers_are_charged() {
    use cadmpeg_test_support::zip_fixture::{local_members, stored_archive};
    const MEMBER: &str = "FusionAssetName[Active]/ProteinAssets.BlobParts/ProteinAsset.0.protein";
    let protein = stored_archive(&[
        (
            "Schemas/KnownSchema.xml",
            br#"<Schema><UID val="KnownSchema"/></Schema>"#,
        ),
        ("AssetData/InstanceProperties.bin", &three_record_instance()),
    ]);
    let stored = cadmpeg_container::member_options(CompressionMethod::Stored);
    let mut archive = zip::ZipWriter::new(Cursor::new(Vec::new()));
    write_synthetic_manifests(&mut archive, stored);
    archive.start_file(MEMBER, stored).unwrap();
    archive.write_all(local_members(&protein)).unwrap();
    let bytes = archive.finish().unwrap().into_inner();
    let decoded = crate::test_support::native_fixture::decode_full(&bytes);
    assert_eq!(decoded.ir().model.appearances.len(), 2);
    let recovered: Vec<_> = decoded
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == F3dLossCode::ContainerDirectoryRecovered.kind())
        .collect();
    assert_eq!(recovered.len(), 1);
    assert!(recovered[0].message.starts_with(MEMBER));
}

/// A Protein ZIP whose members are Zstandard (method 93) is decoded and patched.
///
/// `zip` cannot expand or write method 93. The schema member is expanded by
/// `cadmpeg-protein` on decode, and on patch both members, which the default edit
/// leaves unchanged, are copied as stored.
#[test]
fn a_zstandard_protein_archive_decodes_and_patches() {
    use cadmpeg_test_support::zip_fixture::{self, RawEntry};
    let schema = br#"<Schema><UID val="KnownSchema"/></Schema>"#;
    let instance = three_record_instance();
    let zstd = |name: &str, plain: &[u8]| {
        RawEntry::compressed(
            name,
            zip_fixture::ZSTD,
            &zip_fixture::zstd_stored_frame(plain),
            plain,
        )
    };
    let protein = zip_fixture::archive(&[
        zstd("Schemas/KnownSchema.xml", schema),
        zstd("AssetData/InstanceProperties.bin", &instance),
    ]);

    let edits = ["first-guid", "third-guid"]
        .into_iter()
        .map(|guid| (guid.to_owned(), super::ProteinAppearanceEdit::default()))
        .collect();
    let mut notes = Vec::new();
    let (patched, guids) = super::patch_protein_appearances(
        &protein,
        &edits,
        &mut notes,
        &cadmpeg_core::decode::test_support::desktop_decode_context(),
    )
    .expect("patch a Zstandard Protein archive");
    assert_eq!(
        guids.into_iter().collect::<Vec<_>>(),
        ["first-guid", "third-guid"]
    );
    assert!(
        notes.iter().all(|note| !note.contains("Deflate")),
        "an unchanged member was re-encoded: {notes:?}"
    );
    let stored = |archive: &[u8]| {
        let mut archive = zip::ZipArchive::new(Cursor::new(archive)).unwrap();
        (0..archive.len())
            .map(|index| {
                let mut entry = archive.by_index_raw(index).unwrap();
                let mut bytes = Vec::new();
                std::io::Read::read_to_end(&mut entry, &mut bytes).unwrap();
                (
                    entry.name().expect("entry name").into_owned(),
                    entry.compression(),
                    bytes,
                )
            })
            .collect::<Vec<_>>()
    };
    let copied = stored(&patched);
    assert!(copied
        .iter()
        .all(|(_, method, _)| *method == CompressionMethod::ZSTD));
    assert_eq!(
        copied,
        stored(&protein),
        "both members are copied as stored"
    );

    let stored_options = cadmpeg_container::member_options(CompressionMethod::Stored);
    let mut archive = zip::ZipWriter::new(Cursor::new(Vec::new()));
    write_synthetic_manifests(&mut archive, stored_options);
    archive
        .start_file(
            "FusionAssetName[Active]/ProteinAssets.BlobParts/ProteinAsset.0.protein",
            stored_options,
        )
        .unwrap();
    archive.write_all(&protein).unwrap();
    let bytes = archive.finish().unwrap().into_inner();
    let decoded = crate::test_support::native_fixture::decode_full(&bytes);
    assert_eq!(
        decoded
            .ir()
            .model
            .appearances
            .iter()
            .map(|appearance| appearance.asset_guid.as_deref())
            .collect::<Vec<_>>(),
        [Some("first-guid"), Some("third-guid")]
    );
}

#[test]
fn equal_keys_in_different_brep_namespaces_resolve_by_exact_map_pair() {
    let stream = "FusionAssetName[Active]/Design1/BulkStream.dat";
    let first = resolved_body_binding(
        stream,
        25,
        100,
        "BREP.first.smbh",
        "f3d:brep/first/brep:entity#1",
    );
    let second_body =
        cadmpeg_ir::ids::BodyId::mint("f3d:brep/second/brep:entity#1").expect("identity grammar");
    let second = resolved_body_binding(stream, 125, 200, "BREP.second.smbh", second_body.as_str());
    let owner = cadmpeg_f3d_native::ids::native_scoped_id(stream, "material-assignment", 500);
    let visual_guid = "11111111-2222-3333-4444-555555555555";
    let appearance = cadmpeg_ir::appearance::Appearance {
        id: cadmpeg_ir::ids::AppearanceId::mint("f3d:test:appearance#second")
            .expect("identity grammar"),
        name: None,
        asset_guid: Some(visual_guid.into()),
        library_id: None,
        visual_guid: Some(visual_guid.into()),
        physical_token: None,
        schema: None,
        category: None,
        base_color: None,
        properties: std::collections::BTreeMap::new(),
        textures: Vec::new(),
    };
    let assignment = cadmpeg_f3d_native::records::references::DesignMaterialAssignment {
        id: owner,
        asm_body_key: 7,
        asm_body_key_offset: 125,

        entity_suffix_offset: 133,
        entity_id: cadmpeg_f3d_native::records::identity::DesignEntityId::try_from(
            "0_200".to_owned(),
        )
        .expect("valid entity ID"),
        entity_id_offset: 500,
        visual_guid: cadmpeg_f3d_native::records::references::DesignVisualToken::try_from(
            visual_guid.to_owned(),
        )
        .unwrap(),
        visual_guid_offset: 600,
        physical_token: None,
        visual_preset: None,
    };
    let projected = super::bind_bodies(
        &[appearance],
        &[assignment],
        &std::collections::HashMap::new(),
        &super::index_body_bindings(&[first, second]),
        &mut super::BodySelections::default(),
        &mut Vec::new(),
    )
    .expect("blob-qualified material binding");
    let [binding] = projected.as_slice() else {
        panic!("one appearance binding expected")
    };
    assert_eq!(
        binding.target,
        cadmpeg_ir::appearance::AppearanceTarget::Body(second_body).into()
    );
}

fn color_property(
    id: &str,
    color: [f64; 4],
) -> (String, cadmpeg_protein::property::DecodedProperty) {
    (
        id.to_owned(),
        cadmpeg_protein::property::DecodedProperty {
            value_offset: 0,
            content: cadmpeg_protein::property::PropertyContent::Value {
                value: cadmpeg_protein::property::PropertyValue::Color(
                    color.map(|value| cadmpeg_ir::scalar::FiniteReal::new(value).expect("finite")),
                ),
                connections: Vec::new(),
            },
        },
    )
}

fn appearance_record(
    schema: &str,
    properties: std::collections::BTreeMap<String, cadmpeg_protein::property::DecodedProperty>,
) -> cadmpeg_protein::DecodedRecord {
    cadmpeg_protein::DecodedRecord {
        ordinal: 0,
        logical_offset: 0,
        schema: schema.to_owned(),
        guid: "11111111-2222-3333-4444-555555555555".to_owned(),
        base: "Prism-001".to_owned(),
        asset_lib_id: String::new(),
        properties,
    }
}

fn texture_record(guid: &str, path: &str) -> cadmpeg_protein::DecodedRecord {
    cadmpeg_protein::DecodedRecord {
        ordinal: 0,
        logical_offset: 0,
        schema: "UnifiedBitmapSchema".to_owned(),
        guid: guid.to_owned(),
        base: "Texture-001".to_owned(),
        asset_lib_id: String::new(),
        properties: std::collections::BTreeMap::from([(
            "unifiedbitmap_Bitmap".to_owned(),
            cadmpeg_protein::property::DecodedProperty {
                value_offset: 0,
                content: cadmpeg_protein::property::PropertyContent::Value {
                    value: cadmpeg_protein::property::PropertyValue::TextureUri(vec![
                        path.to_owned()
                    ]),
                    connections: Vec::new(),
                },
            },
        )]),
    }
}

fn appearance_connected_to(texture_guid: &str) -> cadmpeg_protein::DecodedRecord {
    appearance_record(
        "GenericSchema",
        std::collections::BTreeMap::from([(
            "generic_diffuse".to_owned(),
            cadmpeg_protein::property::DecodedProperty {
                value_offset: 0,
                content: cadmpeg_protein::property::PropertyContent::Value {
                    value: cadmpeg_protein::property::PropertyValue::Color(
                        [0.25, 0.5, 0.75, 1.0].map(|value| {
                            cadmpeg_ir::scalar::FiniteReal::new(value).expect("finite")
                        }),
                    ),
                    connections: vec![texture_guid.to_owned()],
                },
            },
        )]),
    )
}

#[test]
fn the_first_of_the_textures_that_share_a_guid_is_used() {
    let guid = "aaaaaaaa-1111-2222-3333-bbbbbbbbbbbb";
    let catalog = super::appearances_from_schema_records(&[
        appearance_connected_to(guid),
        texture_record(guid, "textures/first.png"),
        texture_record(guid, "textures/second.png"),
    ])
    .expect("a shared GUID does not cost the other appearances");
    assert_eq!(
        catalog.appearances[0].textures[0].paths,
        ["textures/first.png"]
    );
    assert_eq!(catalog.ambiguous_textures, [guid]);
}

/// The values of a `GenericSchema` record whose colour `texture` drives.
fn connected_color(texture: &str) -> Vec<u8> {
    let mut values = Vec::new();
    for channel in [0.25_f64, 0.5, 0.75, 1.0] {
        values.extend_from_slice(&channel.to_le_bytes());
    }
    values.extend_from_slice(&[1, 1]);
    values.extend_from_slice(&1_u32.to_le_bytes());
    super::push_lp_text(&mut values, texture).unwrap();
    values
}

/// A Protein archive with `records`, whose `UnifiedBitmapSchema` declares the
/// property `texture`.
fn textured_protein(texture: &str, records: &[(&str, &str, &[u8])]) -> Vec<u8> {
    let bitmap = format!(r#"<Schema><UID val="UnifiedBitmapSchema"/>{texture}</Schema>"#);
    let generic: &[u8] = br#"<Schema><UID val="GenericSchema"/><Color id="generic_diffuse" allowconnectedassets="single"/></Schema>"#;
    let instance = instance_of(records);
    let stored = cadmpeg_container::member_options(CompressionMethod::Stored);
    let mut protein = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, content) in [
        ("Schemas/GenericSchema.xml", generic),
        ("Schemas/UnifiedBitmapSchema.xml", bitmap.as_bytes()),
        ("AssetData/InstanceProperties.bin", instance.as_slice()),
    ] {
        protein.start_file(name, stored).unwrap();
        protein.write_all(content).unwrap();
    }
    protein.finish().unwrap().into_inner()
}

#[test]
fn an_untyped_texture_distance_is_charged_in_a_file_with_bodies() {
    let mut distance = 0x0002_1008_u32.to_le_bytes().to_vec();
    distance.extend_from_slice(&3.0_f64.to_le_bytes());
    let protein = textured_protein(
        r#"<Distance id="unifiedbitmap_RealWorldScaleX"/>"#,
        &[
            ("GenericSchema", "first", &connected_color("texture")),
            ("UnifiedBitmapSchema", "texture", &distance),
        ],
    );
    let bodies = Cursor::new(f3d_with_smbh(&synthetic_geometry_smbh()));
    let mut archive = zip::ZipWriter::new_append(bodies).unwrap();
    archive
        .start_file(
            "FusionAssetName[Active]/ProteinAssets.BlobParts/ProteinAsset.9.protein",
            cadmpeg_container::member_options(CompressionMethod::Stored),
        )
        .unwrap();
    archive.write_all(&protein).unwrap();
    let decoded =
        crate::test_support::native_fixture::decode_full(&archive.finish().unwrap().into_inner());
    assert!(!decoded.ir().geometry.bodies.is_empty());
    assert!(!decoded.ir().model.appearances.is_empty());
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == F3dLossCode::MaterialDistanceUnitUntyped.kind()));
}

#[test]
fn the_aspects_of_a_physical_material_are_not_missing_textures() {
    let decoded = crate::test_support::native_fixture::decode_full(include_bytes!(
        "../../../../corpus/f3d/box_edited.f3d"
    ));
    assert!(decoded
        .ir()
        .model
        .appearances
        .iter()
        .any(|appearance| appearance.schema.as_deref() == Some("PhysMatSchema")));
    assert!(!decoded
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == F3dLossCode::MaterialTextureUnresolved.kind()));
}

#[test]
fn a_missing_and_a_contested_texture_are_charged() {
    let bitmap = |path: &str| {
        let mut values = vec![0];
        values.extend_from_slice(&1_u32.to_le_bytes());
        super::push_lp_text(&mut values, path).unwrap();
        values
    };
    let protein = textured_protein(
        r#"<TextureURI id="unifiedbitmap_Bitmap"/>"#,
        &[
            ("GenericSchema", "first", &connected_color("shared-texture")),
            (
                "GenericSchema",
                "second",
                &connected_color("absent-texture"),
            ),
            (
                "UnifiedBitmapSchema",
                "shared-texture",
                &bitmap("textures/first.png"),
            ),
            (
                "UnifiedBitmapSchema",
                "shared-texture",
                &bitmap("textures/second.png"),
            ),
        ],
    );
    let stored = cadmpeg_container::member_options(CompressionMethod::Stored);
    let mut archive = zip::ZipWriter::new(Cursor::new(Vec::new()));
    write_synthetic_manifests(&mut archive, stored);
    archive
        .start_file(
            "FusionAssetName[Active]/ProteinAssets.BlobParts/ProteinAsset.0.protein",
            stored,
        )
        .unwrap();
    archive.write_all(&protein).unwrap();
    let decoded =
        crate::test_support::native_fixture::decode_full(&archive.finish().unwrap().into_inner());
    let paths: Vec<_> = decoded
        .ir()
        .model
        .appearances
        .iter()
        .flat_map(|appearance| &appearance.textures)
        .flat_map(|texture| &texture.paths)
        .collect();
    assert_eq!(paths, ["textures/first.png"]);
    for code in [
        F3dLossCode::MaterialTextureUnresolved,
        F3dLossCode::MaterialTextureAmbiguous,
    ] {
        let charges = decoded.report().losses.iter();
        assert_eq!(charges.filter(|loss| loss.code == code.kind()).count(), 1);
    }
}

#[test]
fn unknown_texture_distance_unit_omits_typed_texture_and_counts_loss() {
    let guid = "aaaaaaaa-1111-2222-3333-bbbbbbbbbbbb";
    let mut texture = texture_record(guid, "textures/albedo.png");
    texture.properties.insert(
        "unifiedbitmap_RealWorldScaleX".into(),
        cadmpeg_protein::property::DecodedProperty {
            value_offset: 0,
            content: cadmpeg_protein::property::PropertyContent::Value {
                value: cadmpeg_protein::property::PropertyValue::Distance {
                    unit: 0x0002_1008,
                    value: cadmpeg_ir::scalar::FiniteReal::new(3.0).expect("finite"),
                },
                connections: Vec::new(),
            },
        },
    );

    let property = texture
        .properties
        .get("unifiedbitmap_RealWorldScaleX")
        .unwrap()
        .clone();
    texture
        .properties
        .insert("unifiedbitmap_RealWorldScaleY".into(), property);
    let catalog = super::appearances_from_schema_records(&[appearance_connected_to(guid), texture])
        .expect("unknown unit is retained as a typed-projection loss");

    assert_eq!(catalog.untyped_distances, 2);
    assert_eq!(catalog.untyped_distance_textures, [guid]);
    assert_eq!(catalog.appearances[0].textures.len(), 1);
}

#[test]
fn face_appearance_bindings_stay_unique_when_one_appearance_binds_many_faces() {
    use cadmpeg_ir::appearance::{Appearance, AppearanceTarget};
    use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue, SourceAttribute};

    let face_guid = "aaaaaaaa-1111-2222-3333-bbbbbbbbbbbb";
    let visual_family = "11111111-2222-3333-4444-555555555555";
    let visual_guid = "11111111-2222-3333-4444-555555555555_Post2015";
    let mut ir = cadmpeg_ir::CadIr::empty();
    for face in [
        "test:model:face#1",
        "test:model:face#2",
        "test:model:face#3",
    ] {
        ir.model.attributes.push(SourceAttribute {
            values: vec![
                Some(AttributeValue::String("NEUTRON_Material_attrib_def".into())),
                Some(AttributeValue::String(face_guid.into())),
            ],
            ..SourceAttribute::new(
                format!("test:model:attribute#{}", face.rsplit_once('#').unwrap().1)
                    .try_into()
                    .expect("valid identity"),
                AttributeTarget::Face(face.try_into().expect("valid identity")).into(),
                "ATTRIB_CUSTOM-attrib".into(),
            )
        });
    }
    let appearance = |id: &str, token: &str| Appearance {
        id: id.try_into().expect("valid identity"),
        name: None,
        asset_guid: None,
        library_id: None,
        visual_guid: Some(token.into()),
        physical_token: None,
        schema: None,
        category: None,
        base_color: None,
        properties: std::collections::BTreeMap::new(),
        textures: Vec::new(),
    };
    ir.model.appearances.extend([
        appearance("test:model:appearance#base", visual_family),
        appearance("test:model:appearance#revision", visual_guid),
    ]);

    crate::decode::resolve_face_appearance_bindings(
        &mut ir,
        &[crate::materials::FaceAppearanceAssignment {
            face_guid: face_guid.into(),
            visual_guid: cadmpeg_f3d_native::records::references::DesignVisualToken::try_from(
                visual_guid.to_owned(),
            )
            .unwrap(),
            color: None,
            owner: crate::materials::EntryOwner::Unknown,
            common_form: true,
        }],
        &std::collections::BTreeSet::new(),
    )
    .expect("unique face appearance");

    assert_eq!(ir.model.appearance_bindings.len(), 3);
    let ids = ir
        .model
        .appearance_bindings
        .iter()
        .map(|binding| binding.id.clone())
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(ids.len(), 3);
    assert!(ir
        .model
        .appearance_bindings
        .iter()
        .all(|binding| binding.appearance.as_str() == "test:model:appearance#revision"));
    let targets = ir
        .model
        .appearance_bindings
        .iter()
        .map(|binding| binding.target.entity.clone())
        .collect::<Vec<_>>();
    assert_eq!(
        targets,
        vec![
            AppearanceTarget::Face("test:model:face#1".try_into().expect("valid identity")),
            AppearanceTarget::Face("test:model:face#2".try_into().expect("valid identity")),
            AppearanceTarget::Face("test:model:face#3".try_into().expect("valid identity")),
        ]
    );

    ir.model.appearance_bindings.sort_by(|a, b| a.id.cmp(&b.id));
    assert!(ir
        .model
        .appearance_bindings
        .windows(2)
        .all(|pair| pair[0].id < pair[1].id));

    ir.model.attributes[0]
        .values
        .push(Some(AttributeValue::String(
            "cccccccc-1111-2222-3333-dddddddddddd".into(),
        )));
    let losses = crate::decode::resolve_face_appearance_bindings(
        &mut ir,
        &[crate::materials::FaceAppearanceAssignment {
            face_guid: face_guid.into(),
            visual_guid: cadmpeg_f3d_native::records::references::DesignVisualToken::try_from(
                visual_guid.to_owned(),
            )
            .unwrap(),
            color: None,
            owner: crate::materials::EntryOwner::Unknown,
            common_form: true,
        }],
        &std::collections::BTreeSet::new(),
    )
    .expect("a face material attribute with two GUID operands selects none");
    let [loss] = losses.as_slice() else {
        panic!("one loss: {losses:?}")
    };
    assert_eq!(
        loss.code,
        crate::loss::F3dLossCode::FaceAppearanceUnresolved.kind()
    );
}

#[test]
fn legacy_face_assignment_color_precedes_appearance_base_but_not_brep_color() {
    use cadmpeg_ir::appearance::Appearance;
    use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue, SourceAttribute};
    use cadmpeg_ir::topology::Color;

    let face_guid = "aaaaaaaa-1111-2222-3333-bbbbbbbbbbbb";
    let visual_guid = "11111111-2222-3333-4444-555555555555_Post2015";
    let assignment_color = Color::new(0.75, 0.25, 0.125, 1.0).expect("valid color");
    let explicit_color = Color::new(0.1, 0.8, 0.2, 1.0).expect("valid color");
    let make_ir = || {
        let mut ir = cadmpeg_ir::examples::unit_cube().expect("unit cube fixture is admitted");
        let face = ir.geometry.faces[0].id.clone();
        ir.model.attributes.push(SourceAttribute {
            values: vec![
                Some(AttributeValue::String("NEUTRON_Material_attrib_def".into())),
                Some(AttributeValue::String(face_guid.into())),
            ],
            ..SourceAttribute::new(
                "f3d:test:attribute#face-material"
                    .try_into()
                    .expect("valid identity"),
                AttributeTarget::Face(face).into(),
                "ATTRIB_CUSTOM-attrib".into(),
            )
        });
        ir.model.appearances.push(Appearance {
            id: "test:model:appearance#face"
                .try_into()
                .expect("valid identity"),
            name: None,
            asset_guid: None,
            library_id: None,
            visual_guid: Some(visual_guid.into()),
            physical_token: None,
            schema: None,
            category: None,
            base_color: Some(Color::new(0.0, 0.0, 1.0, 1.0).expect("valid color")),
            properties: std::collections::BTreeMap::new(),
            textures: Vec::new(),
        });
        ir
    };
    let assignment = crate::materials::FaceAppearanceAssignment {
        face_guid: face_guid.into(),
        visual_guid: cadmpeg_f3d_native::records::references::DesignVisualToken::try_from(
            visual_guid.to_owned(),
        )
        .unwrap(),
        color: Some(assignment_color),
        owner: crate::materials::EntryOwner::Unknown,
        common_form: true,
    };

    let mut ir = make_ir();
    crate::decode::resolve_face_appearance_bindings(
        &mut ir,
        std::slice::from_ref(&assignment),
        &std::collections::BTreeSet::new(),
    )
    .expect("legacy face assignment");
    assert_eq!(ir.geometry.faces[0].color, Some(assignment_color));
    assert_eq!(ir.model.appearance_bindings.len(), 1);

    let mut explicit = make_ir();
    explicit.geometry.faces[0].color = Some(explicit_color);
    crate::decode::resolve_face_appearance_bindings(
        &mut explicit,
        std::slice::from_ref(&assignment),
        &std::collections::BTreeSet::new(),
    )
    .expect("explicit face color");
    assert_eq!(explicit.geometry.faces[0].color, Some(explicit_color));

    let mut no_asset = make_ir();
    no_asset.model.appearances.clear();
    crate::decode::resolve_face_appearance_bindings(
        &mut no_asset,
        std::slice::from_ref(&assignment),
        &std::collections::BTreeSet::new(),
    )
    .expect("face color independent of appearance lookup");
    assert_eq!(no_asset.geometry.faces[0].color, Some(assignment_color));
    assert!(no_asset.model.appearance_bindings.is_empty());
}

#[test]
fn duplicate_face_assignments_with_conflicting_colors_state_none() {
    use cadmpeg_ir::topology::Color;

    let face_guid = "aaaaaaaa-1111-2222-3333-bbbbbbbbbbbb";
    let visual_guid = "11111111-2222-3333-4444-555555555555_Post2015";
    let assignment = |r| crate::materials::FaceAppearanceAssignment {
        face_guid: face_guid.into(),
        visual_guid: cadmpeg_f3d_native::records::references::DesignVisualToken::try_from(
            visual_guid.to_owned(),
        )
        .unwrap(),
        color: Some(Color::new(r, 0.25, 0.5, 1.0).expect("valid color")),
        owner: crate::materials::EntryOwner::Unknown,
        common_form: true,
    };
    let mut ir = cadmpeg_ir::examples::unit_cube().expect("unit cube fixture is admitted");
    ir.model
        .attributes
        .push(cadmpeg_ir::attributes::SourceAttribute {
            values: ["NEUTRON_Material_attrib_def", face_guid]
                .map(|value| Some(cadmpeg_ir::attributes::AttributeValue::String(value.into())))
                .into(),
            ..cadmpeg_ir::attributes::SourceAttribute::new(
                "test:model:attribute#0"
                    .to_owned()
                    .try_into()
                    .expect("identity grammar"),
                cadmpeg_ir::attributes::AttributeTarget::Face(ir.geometry.faces[0].id.clone())
                    .into(),
                "ATTRIB_CUSTOM-attrib".into(),
            )
        });
    ir.geometry.faces[0].color = None;
    let losses = crate::decode::resolve_face_appearance_bindings(
        &mut ir,
        &[assignment(0.25), assignment(0.75)],
        &std::collections::BTreeSet::new(),
    )
    .expect("the face states no colour");
    assert_eq!(ir.geometry.faces[0].color, None);
    let ambiguous = crate::loss::F3dLossCode::FaceAppearanceAmbiguous.kind();
    assert!(losses
        .iter()
        .any(|loss| loss.code == ambiguous && loss.message.contains("different colours")));
}

mod generated_appearance;

const PROTEIN_ENTRY_HEAD: &str =
    "part archive-entry \"FusionAssetName[Active]/ProteinAssets.BlobParts/ProteinAsset.0.protein\" ";

#[test]
fn invalid_instance_property_page_framing_gives_up_the_protein_entry() {
    let mut properties = generated_instance_properties_for("11111111-2222-3333-4444-555555555555");
    properties[STREAM_HEADER_LEN + 4] ^= 1;
    let f3d = f3d_with_smbh_and_instance_properties(&synthetic_geometry_smbh(), &[properties]);

    let decoded = crate::test_support::native_fixture::decode_full(&f3d.clone());
    crate::test_support::charged_part(
        decoded.ir(),
        &decoded.report().losses,
        (
            cadmpeg_ir::unknown::part::Cause::Unreadable,
            PROTEIN_ENTRY_HEAD,
        ),
        "",
    );
    assert!(decoded.ir().model.appearances.iter().all(|appearance| {
        appearance.base_color.is_none()
            && appearance.properties.is_empty()
            && appearance.textures.is_empty()
    }));
    crate::test_support::assert_pinned_refusal(f3d, PROTEIN_ENTRY_HEAD);
}

#[test]
fn a_damaged_catalog_or_schema_member_keeps_the_instance_records() {
    let instance = generated_instance_properties_for("11111111-2222-3333-4444-555555555555");
    for (member, bytes) in [
        (
            "AssetData/DefinitionIteratorProperties.bin",
            &b"no page framing"[..],
        ),
        ("Schemas/KnownSchema.xml", &b"<Schema><UID val=\"Known"[..]),
    ] {
        let stored = cadmpeg_container::member_options(CompressionMethod::Stored);
        let mut protein = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, content) in [
            ("AssetData/InstanceProperties.bin", instance.as_slice()),
            (member, bytes),
        ] {
            protein.start_file(name, stored).unwrap();
            protein.write_all(content).unwrap();
        }
        let protein = protein.finish().unwrap().into_inner();
        let mut archive = zip::ZipWriter::new(Cursor::new(Vec::new()));
        write_synthetic_manifests(&mut archive, stored);
        archive
            .start_file(
                "FusionAssetName[Active]/ProteinAssets.BlobParts/ProteinAsset.0.protein",
                stored,
            )
            .unwrap();
        archive.write_all(&protein).unwrap();
        let decoded = crate::test_support::native_fixture::decode_full(
            &archive.finish().unwrap().into_inner(),
        );
        crate::test_support::charged_part(
            decoded.ir(),
            &decoded.report().losses,
            (
                cadmpeg_ir::unknown::part::Cause::Unreadable,
                PROTEIN_ENTRY_HEAD,
            ),
            "",
        );
        assert_eq!(decoded.ir().model.appearances.len(), 1, "{member}");
    }
}

#[test]
fn generated_act_native_validation_rejects_structural_drift() {
    let source = f3d_with_smbh_and_protein(&synthetic_geometry_smbh());
    let decoded = crate::test_support::native_fixture::decode_full(&source);

    let mut colliding_root = decoded.ir().clone();
    update_f3d_native(&mut colliding_root, |native| {
        native.act_component_links[0].record_index = native.act_entities[0].record_index();
    });
    assert!(crate::test_support::with_decode_context(|ctx| {
        crate::validate::validate_native(ctx, &colliding_root)
            .expect("validate the native namespace")
    })
    .iter()
    .any(|finding| finding.message.contains("ACT component link")));

    let (mut wrong_registry, _, _) = decoded.into_parts();
    update_f3d_native(&mut wrong_registry, |native| {
        native.act_registry_channels[1].ordinal = 0;
    });
    assert!(crate::test_support::with_decode_context(|ctx| {
        crate::validate::validate_native(ctx, &wrong_registry)
            .expect("validate the native namespace")
    })
    .iter()
    .any(|finding| finding.message.contains("ACT channel-registry entry")));
}

#[test]
fn decode_transfers_generated_custom_attribute() {
    let result = decode_full_smbh(&synthetic_geometry_with_attribute_smbh());

    assert_eq!(result.ir().model.attributes.len(), 2);
    let attribute = result
        .ir()
        .model
        .attributes
        .iter()
        .find(|attribute| {
            attribute.values.iter().any(|value| {
                matches!(
                    value,
                    Some(cadmpeg_ir::attributes::AttributeValue::String(text))
                        if text == "generic_tag_attrib_def"
                )
            })
        })
        .expect("generic tag attribute");
    assert_eq!(attribute.name, "ATTRIB_CUSTOM-attrib");
    assert!(matches!(
        &attribute.target.entity,
        cadmpeg_ir::attributes::AttributeTarget::Body(body) if body == &result.ir().geometry.bodies[0].id
    ));
    assert!(attribute.values.iter().any(|value| matches!(
        value,
        Some(cadmpeg_ir::attributes::AttributeValue::String(text)) if text == "322"
    )));
    assert_eq!(f3d_native(result.ir()).persistent_design_links.len(), 3);
    assert_eq!(
        result
            .report()
            .losses
            .iter()
            .filter(|loss| loss.code == crate::loss::F3dLossCode::BodyLinkLengthAssumed.kind())
            .count(),
        1
    );
    assert_eq!(
        f3d_native(result.ir()).persistent_design_links[2]
            .design_id
            .as_str(),
        "322"
    );
    assert_eq!(
        f3d_native(result.ir()).persistent_design_links[2].design_reference,
        7
    );
    let native = f3d_native(result.ir());
    let current = cadmpeg_f3d_native::records::sketch_links::current_persistent_design_links(
        &native.persistent_design_links,
    );
    assert_eq!(
        current
            .values()
            .map(|link| link.ordinal)
            .collect::<Vec<_>>(),
        [native.persistent_design_links[2].ordinal]
    );
    assert!(attribute.values.iter().any(|value| matches!(
        value,
        Some(cadmpeg_ir::attributes::AttributeValue::String(text)) if text == "900"
    )));
    assert_eq!(f3d_native(result.ir()).creation_timestamps.len(), 1);
    assert_eq!(
        f3d_native(result.ir()).creation_timestamps[0]
            .unix_microseconds
            .get(),
        1_579_392_000_000_007.0
    );
}

#[test]
fn source_less_tolerant_vertex_retains_custom_attribute_ownership() {
    use cadmpeg_ir::attributes::AttributeTarget;

    let mut source = cadmpeg_ir::examples::unit_cube().expect("unit cube fixture is admitted");
    source.source = None;
    source
        .set_native_unknowns(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            "f3d",
            &[],
        )
        .unwrap();
    let vertex = source.geometry.vertices[0].id.clone();
    source.geometry.vertices[0].tolerance =
        Some(cadmpeg_ir::scalar::PositiveLength::new(0.025).expect("positive finite tolerance"));
    f3d_native_mut(&mut source).creation_timestamps =
        vec![cadmpeg_f3d_native::records::recipes::CreationTimestamp {
            id: "f3d:asm:creation-timestamp#generated".into(),
            target: AttributeTarget::Vertex(vertex),
            record_index: 0,
            unix_microseconds: cadmpeg_ir::scalar::FiniteReal::new(1_579_392_000_000_037.0)
                .unwrap(),
        }];

    let mut encoded = Vec::new();
    F3dCodec
        .plan(EncodeInput::new(&source, None))
        .and_then(|plan| plan.write_to(&mut encoded))
        .expect("source-less tolerant vertex encode");
    let round_trip = crate::test_support::native_fixture::decode_full(&encoded);

    let tolerant_vertex = round_trip
        .ir()
        .geometry
        .vertices
        .iter()
        .find(|vertex| {
            vertex
                .tolerance
                .map(cadmpeg_ir::scalar::PositiveLength::get)
                == Some(0.025)
        })
        .expect("tolerant vertex");
    let attribute = round_trip
        .ir()
        .model
        .attributes
        .iter()
        .find(|attribute| {
            attribute.name == "ATTRIB_CUSTOM-attrib"
                && attribute.target == AttributeTarget::Vertex(tolerant_vertex.id.clone()).into()
        })
        .expect("tolerant vertex attribute");
    assert_eq!(
        attribute.target,
        AttributeTarget::Vertex(tolerant_vertex.id.clone()).into()
    );
    assert_eq!(
        f3d_native(round_trip.ir()).creation_timestamps[0]
            .unix_microseconds
            .get(),
        1_579_392_000_000_037.0
    );
}

#[test]
fn generated_f3d_rewrites_creation_timestamp() {
    let decoded = decode_full_smbh(&synthetic_geometry_with_attribute_smbh());
    let (mut edited, _, fidelity) = decoded.into_parts();
    let expected = 1_704_067_200_000_009.0;
    update_f3d_native(&mut edited, |native| {
        assert_eq!(native.creation_timestamps[0].record_index, 20);
        native.creation_timestamps[0].unix_microseconds =
            cadmpeg_ir::scalar::FiniteReal::new(expected).unwrap();
    });

    let round_trip = rewrite_and_decode_full(&edited, &fidelity, "timestamp regeneration");
    assert_eq!(
        f3d_native(round_trip.ir()).creation_timestamps[0]
            .unix_microseconds
            .get(),
        expected
    );
}

fn decoded_sketch_link(
    form: SketchLinkForm<'_>,
) -> Option<cadmpeg_f3d_native::records::sketch_links::SketchCurveLink> {
    let result = decode_full_smbh(&synthetic_geometry_with_sketch_link_smbh(form));
    f3d_native(result.ir()).sketch_curve_links.first().cloned()
}

#[test]
fn a_sketch_link_keeps_the_second_tuple_member_the_source_writes() {
    let link = decoded_sketch_link(SketchLinkForm::Tagged("113 4550 1 0 2 3"))
        .expect("a non-zero second member does not refuse the link");
    assert_eq!((link.sketch_curve_id, link.ref_b), (113, 4550));
    assert_eq!(
        (link.sense.map(i64::from), link.role, link.closure),
        (Some(1), 2, 3)
    );
    let link = decoded_sketch_link(SketchLinkForm::Tagged("113 18446744073709551615 1 0 2 3"))
        .expect("a second member above i64::MAX does not refuse the link");
    assert_eq!(link.ref_b, u64::MAX);
}

#[test]
fn a_sketch_link_decodes_in_every_payload_form() {
    for form in [
        SketchLinkForm::Integers(2, &[113, 4550, 1, 2, 3, 0]),
        SketchLinkForm::Integers(0, &[113, 4550, 1, 2, 3]),
    ] {
        let link = decoded_sketch_link(form).expect("integer-form sketch link");
        assert_eq!((link.sketch_curve_id, link.ref_b), (113, 4550));
        assert_eq!(
            (link.sense.map(i64::from), link.role, link.closure),
            (Some(1), 2, 3)
        );
    }
    assert_eq!(
        decoded_sketch_link(SketchLinkForm::Integers(2, &[113, 0, -1, 2, 3, 0]))
            .expect("integer-form sketch link")
            .sense,
        None
    );
    assert!(decoded_sketch_link(SketchLinkForm::Integers(2, &[113, 0, 1, 2, 3])).is_none());
    assert!(decoded_sketch_link(SketchLinkForm::Integers(0, &[113, 0, 1, 2, 3, 0])).is_none());
}

#[test]
fn an_unconstrained_sketch_link_sense_round_trips_in_its_source_spelling() {
    use cadmpeg_f3d_native::records::sketch_links::SketchCurveLink;

    let f3d = f3d_with_smbh(&synthetic_geometry_with_sketch_link_smbh(
        SketchLinkForm::Tagged("113 0 4294967295 0 2 3"),
    ));
    let decoded = crate::test_support::native_fixture::decode_full(&f3d);
    assert_eq!(
        f3d_native(decoded.ir()).sketch_curve_links[0]
            .sense
            .map(i64::from),
        None,
        "4294967295 is the disabled sense, not a stored one"
    );

    let mut source_less = cadmpeg_ir::examples::unit_cube().expect("unit cube fixture is admitted");
    let coedge = source_less.geometry.coedges[0].id.clone();
    f3d_native_mut(&mut source_less).sketch_curve_links = vec![SketchCurveLink {
        id: "f3d:generated:sketch-curve-link#0".into(),
        target: cadmpeg_ir::attributes::AttributeTarget::Coedge(coedge),
        sketch_curve_id: 113,
        ref_b: 0,
        sense: None,
        role: 2,
        closure: 3,
    }];
    let mut encoded = Vec::new();
    F3dCodec
        .encode(&source_less, &mut encoded)
        .expect("source-less sketch-link encode");
    assert!(
        encoded
            .windows(b"113 0 4294967295 0 2 3".len())
            .any(|window| window == b"113 0 4294967295 0 2 3"),
        "the writer must re-emit the disabled sense in its source spelling"
    );
    let round_trip = crate::test_support::native_fixture::decode_full(&encoded);
    let link = &f3d_native(round_trip.ir()).sketch_curve_links[0];
    assert_eq!(
        (link.sketch_curve_id, link.sense.map(i64::from)),
        (113, None)
    );
    assert_eq!((link.role, link.closure), (2, 3));
}

#[test]
fn decode_mixed_analytic_and_unknown_faces_sharing_an_edge() {
    use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};

    let f3d = f3d_with_smbh(&synthetic_mixed_smbh());
    let mut cur = Cursor::new(f3d);
    let result = F3dCodec
        .decode(&mut cur, &DecodeOptions::default())
        .unwrap();

    assert!(result.report().geometry_transferred());
    assert_eq!(
        cadmpeg_test_support::EditableDecodeResult::from(result.clone())
            .source_fidelity()
            .retained_record(cadmpeg_f3d_native::ids::FILE_SOURCE_IMAGE_ID)
            .unwrap()
            .untyped()
            .iter()
            .copied()
            .collect::<Vec<_>>(),
        [cadmpeg_core::decode::ArenaClass::Model]
    );
    assert_eq!(result.ir().geometry.faces.len(), 2);
    assert_eq!(result.ir().geometry.edges.len(), 5);
    assert_eq!(result.ir().geometry.vertices.len(), 4);
    assert_eq!(result.ir().geometry.coedges.len(), 6);

    let planes = result
        .ir()
        .geometry
        .surfaces
        .iter()
        .filter(|s| {
            matches!(
                s.geometry,
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(_))
            )
        })
        .count();
    let unknowns = result
        .ir()
        .geometry
        .surfaces
        .iter()
        .filter(|s| {
            matches!(
                s.geometry,
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { .. })
            )
        })
        .count();
    assert_eq!((planes, unknowns), (1, 1));

    let paired = result
        .ir()
        .geometry
        .coedges
        .iter()
        .filter(|c| c.radial_next != c.id)
        .count();
    assert_eq!(paired, 2);

    let report =
        cadmpeg_check::validate::validate_neutral(result.ir()).expect("validate the neutral model");
    assert!(report.is_ok(), "findings: {:?}", report.findings);
    assert_eq!(result.ir().geometry.surfaces.len(), 2);
}

#[test]
fn body_visibility_maps_asm_keys_through_member_nodes() {
    let mut bulk = Vec::new();
    let mut primary_records = vec![(899u64, 0u64)];
    bulk.extend_from_slice(&3u32.to_le_bytes());
    bulk.extend_from_slice(b"256");
    bulk.extend_from_slice(&899u32.to_le_bytes());
    bulk.extend_from_slice(&[0; crate::design::body::GENERATED_BODY_MAP_ZERO_PREFIX_LEN]);
    bulk.extend_from_slice(&2u32.to_le_bytes());
    for (key, member) in [(3u64, 269u64), (6, 533)] {
        bulk.extend_from_slice(&key.to_le_bytes());
        bulk.extend_from_slice(&member.to_le_bytes());
    }
    bulk.extend_from_slice(&1793u64.to_le_bytes());
    bulk.extend_from_slice(&0u32.to_le_bytes());
    lp_utf16(&mut bulk, "BREP.synthetic.smbh");
    for (record_index, guid, hidden, member) in [
        (900u32, "b412e170-dc0c-4932-b699-43fc72cc8b13", 0u8, 269u64),
        (901, "d4b1078c-43bf-4f6d-a50a-963f94273901", 1, 533),
    ] {
        primary_records.push((
            u64::from(record_index),
            u64::try_from(bulk.len()).expect("synthetic BulkStream offset"),
        ));
        bulk.extend_from_slice(&3u32.to_le_bytes());
        bulk.extend_from_slice(b"257");
        bulk.extend_from_slice(&record_index.to_le_bytes());
        bulk.extend_from_slice(&[0; 10]);
        lp_utf16(&mut bulk, guid);
        bulk.push(hidden);
        bulk.extend_from_slice(&[0x01, 0x01]);
        bulk.extend_from_slice(&member.to_le_bytes());
        bulk.extend_from_slice(&[0x00, 0x00]);
    }

    let stored = cadmpeg_container::member_options(CompressionMethod::Stored);
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    write_synthetic_manifests(&mut zip, stored);
    zip.start_file("FusionAssetName[Active]/Design1/BulkStream.dat", stored)
        .unwrap();
    zip.write_all(&bulk).unwrap();
    zip.start_file("FusionAssetName[Active]/Design1/MetaStream.dat", stored)
        .unwrap();
    zip.write_all(&design_metastream_with_records(
        &[
            (
                crate::design::body::BODY_MAP_CARRIER_TYPE_GUID,
                crate::design::body::BODY_MAP_CARRIER_BASE_TYPE_GUID,
                crate::design::body::BODY_MAP_CARRIER_TYPE_VERSION,
                cadmpeg_f3d_native::records::entity_header::DESIGN_MODULE_BODY,
                &[899],
            ),
            (
                cadmpeg_f3d_native::records::presentation::BROWSER_NODE_TYPE_GUID,
                cadmpeg_f3d_native::records::presentation::BROWSER_NODE_BASE_TYPE_GUID,
                cadmpeg_f3d_native::records::presentation::BROWSER_NODE_TYPE_VERSION,
                cadmpeg_f3d_native::records::entity_header::DESIGN_MODULE_FUSION,
                &[900, 901],
            ),
        ],
        &primary_records,
    ))
    .unwrap();
    let bytes = zip.finish().unwrap().into_inner();

    with_scan(&bytes, |scan| {
        let visibility = crate::design::decode::body::decode_all_body_visibility(scan).unwrap();
        assert_eq!(
            visibility
                .get(&("BREP.synthetic.smbh".into(), 3))
                .map(|item| item.visible),
            Some(true),
            "flag 0 decodes visible"
        );
        assert_eq!(
            visibility
                .get(&("BREP.synthetic.smbh".into(), 6))
                .map(|item| item.visible),
            Some(false),
            "flag 1 decodes hidden"
        );

        assert!(!visibility.contains_key(&("BREP.other.smbh".into(), 3)));
    });
}

#[test]
fn a_protein_appearance_record_truncated_past_its_guid_is_refused() {
    let guid = "11111111-2222-3333-4444-555555555555";
    let mut logical = RECORD_MARKER.to_vec();
    super::push_lp_text(&mut logical, "GenericSchema").unwrap();
    super::push_lp_text(&mut logical, guid).unwrap();
    logical.extend_from_slice(&u32::MAX.to_le_bytes());
    let instance = cadmpeg_protein::framing::page_logical(&logical).unwrap();

    let options = cadmpeg_container::member_options(CompressionMethod::Stored);
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    zip.start_file("AssetData/InstanceProperties.bin", options)
        .unwrap();
    zip.write_all(&instance).unwrap();
    let protein = zip.finish().unwrap().into_inner();

    let edits = std::collections::BTreeMap::from([(
        guid.to_string(),
        crate::materials::ProteinAppearanceEdit {
            color: Some(
                cadmpeg_ir::topology::Color::new(0.5, 0.25, 0.125, 1.0).expect("valid color"),
            ),
            properties: std::collections::BTreeMap::new(),
        },
    )]);
    let error = crate::materials::patch_protein_appearances(
        &protein,
        &edits,
        &mut Vec::new(),
        &cadmpeg_core::decode::test_support::desktop_decode_context(),
    )
    .expect_err("a record that ends at its GUID places no colour carrier");
    assert!(
        error
            .to_string()
            .contains("truncated at the string after its GUID"),
        "{error}"
    );
}

mod body_override_binding;

mod appearance_assignments;

fn transparent_generic_record(transparency: f64) -> cadmpeg_protein::DecodedRecord {
    use cadmpeg_protein::property::{DecodedProperty, PropertyContent, PropertyValue};
    appearance_record(
        "GenericSchema",
        std::collections::BTreeMap::from([
            color_property("generic_diffuse", [0.125, 0.25, 0.375, 1.0]),
            (
                "generic_transparency".to_owned(),
                DecodedProperty {
                    value_offset: 0,
                    content: PropertyContent::Value {
                        value: PropertyValue::Float(
                            cadmpeg_ir::scalar::FiniteReal::new(transparency).unwrap(),
                        ),
                        connections: Vec::new(),
                    },
                },
            ),
        ]),
    )
}

#[test]
fn generic_transparency_outside_unit_interval_is_reported_without_applying() {
    for transparency in [-0.25, 1.25] {
        let record = transparent_generic_record(transparency);
        let catalog = super::appearances_from_schema_records(&[record])
            .expect("invalid transparency does not drop the catalog");
        assert_eq!(
            catalog.appearances[0]
                .base_color
                .map(cadmpeg_ir::topology::Color::a),
            Some(1.0)
        );
        assert_eq!(
            catalog.invalid_transparencies,
            ["11111111-2222-3333-4444-555555555555"]
        );
    }
}

#[test]
fn a_corrupt_schema_does_not_abort_healthy_schema_decoding() {
    let mut color = Vec::new();
    for channel in [0.25_f64, 0.5, 0.75, 1.0] {
        color.extend_from_slice(&channel.to_le_bytes());
    }
    color.push(0);
    let instance = instance_of(&[("GenericSchema", "healthy-guid", &color)]);
    let stored = cadmpeg_container::member_options(CompressionMethod::Stored);
    let mut protein = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, content) in [
        ("Schemas/BadSchema.xml", &b"<Schema><UID val=\"Bad"[..]),
        (
            "Schemas/GenericSchema.xml",
            &br#"<Schema><UID val="GenericSchema"/><Color id="generic_diffuse" allowconnectedassets="single"/></Schema>"#[..],
        ),
        ("AssetData/InstanceProperties.bin", instance.as_slice()),
    ] {
        protein.start_file(name, stored).unwrap();
        protein.write_all(content).unwrap();
    }
    let protein = protein.finish().unwrap().into_inner();
    let mut archive = zip::ZipWriter::new(Cursor::new(Vec::new()));
    write_synthetic_manifests(&mut archive, stored);
    archive
        .start_file(
            "FusionAssetName[Active]/ProteinAssets.BlobParts/ProteinAsset.0.protein",
            stored,
        )
        .unwrap();
    archive.write_all(&protein).unwrap();
    let decoded =
        crate::test_support::native_fixture::decode_full(&archive.finish().unwrap().into_inner());
    let [appearance] = decoded.ir().model.appearances.as_slice() else {
        panic!(
            "expected one decoded appearance, got {}",
            decoded.ir().model.appearances.len()
        );
    };
    assert_eq!(
        appearance.base_color,
        cadmpeg_ir::topology::Color::new(0.25, 0.5, 0.75, 1.0),
        "healthy schema must decode even when another schema entry is corrupt"
    );
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == cadmpeg_ir::unknown::part::Cause::Unreadable.kind()));
}

#[test]
fn invalid_transparency_keeps_valid_appearances_and_charges_loss() {
    let generic_record = |transparency: f64| {
        let mut values = Vec::new();
        for channel in [0.25_f64, 0.5, 0.75, 1.0] {
            values.extend_from_slice(&channel.to_le_bytes());
        }
        values.extend_from_slice(&transparency.to_le_bytes());
        values
    };
    let bad = generic_record(1.25);
    let good = generic_record(0.25);
    let instance = instance_of(&[
        ("GenericSchema", "bad-transparency-guid", &bad),
        ("GenericSchema", "good-transparency-guid", &good),
    ]);
    let stored = cadmpeg_container::member_options(CompressionMethod::Stored);
    let mut protein = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, content) in [
        (
            "Schemas/GenericSchema.xml",
            &br#"<Schema><UID val="GenericSchema"/><Color id="generic_diffuse"/><Float id="generic_transparency"/></Schema>"#[..],
        ),
        ("AssetData/InstanceProperties.bin", instance.as_slice()),
    ] {
        protein.start_file(name, stored).unwrap();
        protein.write_all(content).unwrap();
    }
    let protein = protein.finish().unwrap().into_inner();
    let mut archive = zip::ZipWriter::new(Cursor::new(Vec::new()));
    write_synthetic_manifests(&mut archive, stored);
    archive
        .start_file(
            "FusionAssetName[Active]/ProteinAssets.BlobParts/ProteinAsset.0.protein",
            stored,
        )
        .unwrap();
    archive.write_all(&protein).unwrap();
    let decoded =
        crate::test_support::native_fixture::decode_full(&archive.finish().unwrap().into_inner());
    let appearances = &decoded.ir().model.appearances;
    assert_eq!(appearances.len(), 2, "both appearances must survive");
    let invalid = appearances
        .iter()
        .find(|appearance| appearance.asset_guid.as_deref() == Some("bad-transparency-guid"))
        .expect("invalid appearance kept");
    assert_eq!(
        invalid.base_color,
        cadmpeg_ir::topology::Color::new(0.25, 0.5, 0.75, 1.0)
    );
    let valid = appearances
        .iter()
        .find(|appearance| appearance.asset_guid.as_deref() == Some("good-transparency-guid"))
        .expect("valid appearance kept");
    assert_eq!(
        valid.base_color,
        cadmpeg_ir::topology::Color::new(0.25, 0.5, 0.75, 0.75)
    );
    assert_eq!(
        decoded
            .report()
            .losses
            .iter()
            .filter(|loss| loss.code.local_code() == "material.transparency-invalid")
            .count(),
        1
    );
}

#[test]
fn odd_guid_and_conflicting_appearances_keep_first_reading_and_charge_loss() {
    let instance = instance_of(&[
        ("GenericSchema", "phys #1: bad", &[]),
        ("GenericSchema", "dup-guid", &[]),
        ("PrismOpaqueSchema", "dup-guid", &[]),
    ]);
    let stored = cadmpeg_container::member_options(CompressionMethod::Stored);
    let mut protein = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, content) in [
        (
            "Schemas/GenericSchema.xml",
            &br#"<Schema><UID val="GenericSchema"/></Schema>"#[..],
        ),
        (
            "Schemas/PrismOpaqueSchema.xml",
            &br#"<Schema><UID val="PrismOpaqueSchema"/></Schema>"#[..],
        ),
        ("AssetData/InstanceProperties.bin", instance.as_slice()),
    ] {
        protein.start_file(name, stored).unwrap();
        protein.write_all(content).unwrap();
    }
    let protein = protein.finish().unwrap().into_inner();
    let mut archive = zip::ZipWriter::new(Cursor::new(Vec::new()));
    write_synthetic_manifests(&mut archive, stored);
    archive
        .start_file(
            "FusionAssetName[Active]/ProteinAssets.BlobParts/ProteinAsset.0.protein",
            stored,
        )
        .unwrap();
    archive.write_all(&protein).unwrap();
    let decoded =
        crate::test_support::native_fixture::decode_full(&archive.finish().unwrap().into_inner());
    let appearances = &decoded.ir().model.appearances;
    assert_eq!(appearances.len(), 2);
    assert!(appearances
        .iter()
        .any(|appearance| appearance.asset_guid.as_deref() == Some("phys #1: bad")));
    let dup = appearances
        .iter()
        .find(|appearance| appearance.asset_guid.as_deref() == Some("dup-guid"))
        .expect("first reading kept");
    assert_eq!(dup.schema.as_deref(), Some("GenericSchema"));
    assert_eq!(
        decoded
            .report()
            .losses
            .iter()
            .filter(|loss| loss.code == F3dLossCode::MaterialGuidAmbiguous.kind())
            .count(),
        1
    );
}

#[test]
fn conflicting_physical_materials_keep_first_and_description_names_material() {
    fn phys_record<'a>(guid: &'a str, base: &'a str, label: &str) -> (&'a str, &'a str, Vec<u8>) {
        let mut values = Vec::new();
        super::push_lp_text(&mut values, label).unwrap();
        (guid, base, values)
    }
    let make_protein = |records: &[(&str, &str, Vec<u8>)], description: &str| {
        let mut instance = Vec::new();
        for (guid, base, values) in records {
            let mut logical = RECORD_MARKER.to_vec();
            for field in ["PhysMatSchema", guid, base, ""] {
                super::push_lp_text(&mut logical, field).unwrap();
            }
            logical.extend_from_slice(values);
            if instance.is_empty() {
                instance
                    .extend_from_slice(&(u32::try_from(super::PAGE_SIZE).unwrap()).to_le_bytes());
                instance.extend_from_slice(&[0; STREAM_HEADER_LEN - 4]);
            }
            let body = &logical[RECORD_MARKER.len()..];
            let mut page = super::TERMINAL_MARKER.to_vec();
            page.extend_from_slice(&u16::try_from(body.len()).unwrap().to_le_bytes());
            page.extend_from_slice(&[0; 2]);
            page.extend_from_slice(body);
            page.resize(super::PAGE_SIZE, 0);
            instance.extend_from_slice(&page);
        }
        let mut def = RECORD_MARKER.to_vec();
        super::push_lp_text(&mut def, "PhysMatSchema").unwrap();
        def.push(0);
        super::push_lp_text(&mut def, "SteelBase").unwrap();
        super::push_lp_text(&mut def, "SteelBase").unwrap();
        def.extend_from_slice(&2_u32.to_le_bytes());
        super::push_lp_text(&mut def, "Metal/Steel").unwrap();
        super::push_lp_text(&mut def, "Default").unwrap();
        super::push_lp_text(&mut def, description).unwrap();
        def.extend_from_slice(&0_u32.to_le_bytes());
        def.extend_from_slice(&0_u32.to_le_bytes());
        let catalog = cadmpeg_protein::framing::page_logical(&def).unwrap();
        let stored = cadmpeg_container::member_options(CompressionMethod::Stored);
        let mut protein = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, content) in [
            (
                "Schemas/PhysMatSchema.xml",
                &br#"<Schema><UID val="PhysMatSchema"/><String id="physmat_Label"/></Schema>"#[..],
            ),
            ("AssetData/InstanceProperties.bin", instance.as_slice()),
            (
                "AssetData/DefinitionIteratorProperties.bin",
                catalog.as_slice(),
            ),
        ] {
            protein.start_file(name, stored).unwrap();
            protein.write_all(content).unwrap();
        }
        protein.finish().unwrap().into_inner()
    };
    let stored = cadmpeg_container::member_options(CompressionMethod::Stored);
    let mut archive = zip::ZipWriter::new(Cursor::new(Vec::new()));
    write_synthetic_manifests(&mut archive, stored);
    archive
        .start_file(
            "FusionAssetName[Active]/ProteinAssets.BlobParts/ProteinAsset.0.protein",
            stored,
        )
        .unwrap();
    archive
        .write_all(&make_protein(
            &[phys_record("PHYS-1", "SteelBase", "")],
            "Carbon steel",
        ))
        .unwrap();
    archive
        .start_file(
            "FusionAssetName[Active]/ProteinAssets.BlobParts/ProteinAsset.1.protein",
            stored,
        )
        .unwrap();
    archive
        .write_all(&make_protein(
            &[phys_record("phys-1", "SteelBase", "Other Steel")],
            "Carbon steel",
        ))
        .unwrap();
    let bytes = archive.finish().unwrap().into_inner();
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, root) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &bytes,
        &arena,
        &cadmpeg_core::decode::DecodePolicy::default(),
    )
    .unwrap();
    let scan = crate::container::scan(&ctx, root).unwrap();
    let assets = super::decode_assets(&ctx, &scan).unwrap();
    assert_eq!(
        assets
            .phys_defs
            .get("phys-1")
            .and_then(|m| m.name.as_deref()),
        Some("Carbon steel")
    );
    assert_eq!(
        assets
            .losses
            .iter()
            .filter(|loss| loss.code == F3dLossCode::MaterialGuidAmbiguous.kind())
            .count(),
        1
    );
}

#[test]
fn generic_connection_delta_rejects_u32_max_length_and_advances_valid_entries() {
    let mut overflowing = vec![0_u8; 112];
    overflowing[102] = 1;
    overflowing[104..108].copy_from_slice(&1_u32.to_le_bytes());
    overflowing[108..112].copy_from_slice(&u32::MAX.to_le_bytes());
    assert_eq!(super::generic_connection_delta(&overflowing, 0), None);

    let mut one_entry = vec![0_u8; 115];
    one_entry[102] = 1;
    one_entry[104..108].copy_from_slice(&1_u32.to_le_bytes());
    one_entry[108..112].copy_from_slice(&3_u32.to_le_bytes());
    assert_eq!(super::generic_connection_delta(&one_entry, 0), Some(12));

    let mut two_entries = vec![0_u8; 123];
    two_entries[102] = 1;
    two_entries[104..108].copy_from_slice(&2_u32.to_le_bytes());
    two_entries[108..112].copy_from_slice(&2_u32.to_le_bytes());
    two_entries[114..118].copy_from_slice(&5_u32.to_le_bytes());
    assert_eq!(super::generic_connection_delta(&two_entries, 0), Some(20));

    let mut zero_entries = vec![0_u8; 103];
    zero_entries[102] = 0;
    assert_eq!(super::generic_connection_delta(&zero_entries, 0), Some(0));
}
