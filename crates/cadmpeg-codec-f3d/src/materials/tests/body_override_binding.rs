// SPDX-License-Identifier: Apache-2.0

use crate::materials::bind_body_overrides;
use cadmpeg_ir::appearance::{AppearanceBinding, AppearanceTarget};
use cadmpeg_ir::codec::Codec;
use cadmpeg_ir::ids::{AppearanceId, BodyId};
use std::collections::BTreeSet;

fn body(name: &str) -> BodyId {
    BodyId::mint(format!("f3d:brep/a.smbh/brep:entity#{name}")).expect("identity grammar")
}

fn binding(id: &str, body: &BodyId, appearance: &str) -> AppearanceBinding {
    AppearanceBinding {
        id: format!("f3d:appearance:body#{id}")
            .try_into()
            .expect("valid identity"),
        target: AppearanceTarget::Body(body.clone()).into(),
        appearance: AppearanceId::mint(format!("f3d:test:appearance#{appearance}"))
            .expect("identity grammar"),
        precedence: None,
        source_entity_id: None,
        visible: None,
        channels: Default::default(),
        native_ref: None,
    }
}

#[test]
fn a_repeat_of_the_assigned_appearance_does_not_consume_the_override() {
    let first = body("1");
    let assigned = binding("assigned-1", &first, "material");
    let repeat = binding("override-0", &first, "material");
    let over = binding("override-1", &first, "override");
    let mut bindings = vec![assigned];
    let mut overridden = Default::default();
    let mut losses = Vec::new();

    let none = BTreeSet::new();
    bind_body_overrides(&mut bindings, &mut overridden, &mut losses, [repeat], &none);
    bind_body_overrides(
        &mut bindings,
        &mut overridden,
        &mut losses,
        [over.clone()],
        &none,
    );

    assert_eq!(bindings, vec![over]);
    assert_eq!(losses.len(), 1);
}

/// `identifiers` is an appearance without a look. The first override of a body
/// counts, also where it replaces nothing.
#[test]
fn an_override_without_a_look_replaces_no_decoded_appearance() {
    let first = body("1");
    let placeholders = BTreeSet::from([
        binding("-", &first, "identifiers").appearance,
        binding("-", &first, "own-identifiers").appearance,
    ]);
    let (none, look) = ("identifiers", "look");
    for (assigned, overrides, bound, undecoded, losses_charged) in [
        ("material", &[none][..], "material", true, 0),
        ("own-identifiers", &[none][..], none, false, 1),
        ("material", &[look, none][..], look, false, 2),
        ("material", &[none, look][..], "material", true, 1),
        ("material", &[none, none][..], "material", true, 0),
    ] {
        let mut bindings = vec![binding("assigned", &first, assigned)];
        let mut losses = Vec::new();
        let yielding = bind_body_overrides(
            &mut bindings,
            &mut BTreeSet::new(),
            &mut losses,
            overrides.iter().map(|name| binding(name, &first, name)),
            &placeholders,
        );
        let [kept] = bindings.as_slice() else {
            panic!("one binding: {bindings:?}")
        };
        assert_eq!(kept.appearance, binding("-", &first, bound).appearance);
        assert_eq!(!yielding.is_empty(), undecoded, "{assigned} {overrides:?}");
        assert_eq!(losses.len(), losses_charged, "{assigned} {overrides:?}");
    }
}

#[test]
fn decode_binds_the_override_appearance_over_a_different_assignment_and_charges_the_assumption() {
    use crate::test_support::appearance_fixture::{
        f3d_with_appearance_record, BODY_VISUAL, EARLIER_BODY_PRESENTATION,
    };

    let assigned = BODY_VISUAL;
    let overriding = "00000000-2222-3333-4444-555555555555";
    let f3d = f3d_with_appearance_record(
        &crate::test_support::smbh_geometry_fixture::synthetic_geometry_smbh(),
        EARLIER_BODY_PRESENTATION,
        overriding,
    );
    let result = crate::F3dCodec
        .decode(
            &mut std::io::Cursor::new(f3d),
            &cadmpeg_ir::codec::DecodeOptions::default(),
        )
        .expect("override decode");
    let model = &result.ir().model;
    let appearance = |guid: &str| {
        model
            .appearances
            .iter()
            .find(|appearance| appearance.visual_guid.as_deref() == Some(guid))
            .unwrap_or_else(|| panic!("appearance {guid} decoded"))
            .id
            .clone()
    };
    assert_eq!(model.appearance_bindings.len(), 1);
    assert_eq!(
        model.appearance_bindings[0].appearance,
        appearance(overriding)
    );
    assert_ne!(
        model.appearance_bindings[0].appearance,
        appearance(assigned)
    );
    let charged = result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == crate::loss::F3dLossCode::BodyOverridePrecedenceAssumed.kind())
        .count();
    assert_eq!(charged, 1);
}

#[test]
fn fixed_record_reads_surface_roughness_for_prism_metal_schema() {
    use cadmpeg_ir::appearance::Appearance;
    use cadmpeg_ir::scalar::FiniteReal;
    use cadmpeg_ir::topology::Color;

    let id = cadmpeg_ir::ids::AppearanceId::mint("f3d:test:appearance#metal").unwrap();
    let appearance = Appearance {
        name: Some("Steel".to_owned()),
        asset_guid: Some("11111111-2222-3333-4444-555555555555".to_owned()),
        visual_guid: Some("11111111-2222-3333-4444-555555555555".to_owned()),
        schema: Some("PrismMetalSchema".to_owned()),
        base_color: Color::new(0.5, 0.5, 0.5, 1.0),
        properties: [(
            cadmpeg_core::text::NonBlankString::new("surface_roughness".to_owned()).unwrap(),
            FiniteReal::new(0.25).unwrap(),
        )]
        .into_iter()
        .collect(),
        ..Appearance::new(id)
    };
    let protein_zip = crate::materials::encode_protein(&appearance).expect("encode metal protein");
    let mut archive =
        zip::ZipArchive::new(std::io::Cursor::new(&protein_zip)).expect("open encoded protein zip");
    let mut instance = Vec::new();
    std::io::Read::read_to_end(
        &mut archive
            .by_name("AssetData/InstanceProperties.bin")
            .expect("instance properties"),
        &mut instance,
    )
    .expect("read instance properties");
    let frames = cadmpeg_protein::framing::record_frames(&instance).expect("frame protein");
    let decoded = crate::materials::decode_fixed_record(frames[0].bytes())
        .expect("decode fixed record")
        .expect("metal record decoded");
    assert_eq!(
        decoded
            .0
            .properties
            .get("surface_roughness")
            .map(|v| v.get()),
        Some(0.25)
    );
}

#[test]
fn decode_body_appearance_overrides_dedups_and_orders_deterministically() {
    use crate::design::decode::body::BodyBinding;
    use crate::materials::{
        decode_body_appearance_overrides, BodyAppearances, ScannedDesignBulkStream,
    };
    use cadmpeg_f3d_native::records::bodies::{DesignBodyBinding, DesignBodyBindingWire};
    use cadmpeg_f3d_native::records::references::DesignVisualToken;

    let first_body = body("1");
    let visual_b =
        DesignVisualToken::try_from("bbbbbbbb-0000-0000-0000-000000000001".to_owned()).unwrap();
    let visual_a =
        DesignVisualToken::try_from("aaaaaaaa-0000-0000-0000-000000000001".to_owned()).unwrap();
    let stream_name = "Design/BulkStream.dat".to_owned();
    let map_entry = BodyBinding {
        asm_key: 10,
        asm_key_offset: 10,
        entity_suffix: 7,
        entity_suffix_offset: 18,
    };
    let design_binding = DesignBodyBinding::try_from(DesignBodyBindingWire {
        id: "f3d:Design/BulkStream.dat:design-body-binding#10".to_owned(),
        stream: stream_name.clone(),
        pair_count: 1,
        pair_ordinal: 0,
        asm_body_key: 10,
        asm_body_key_offset: 10,
        entity_suffix: 7,
        entity_suffix_offset: 18,
        blob_name: "BREP.body".to_owned(),
        blob_name_offset: 30,
        body: Some(first_body),
        component_owner: None,
        component_owner_unresolved: false,
        history_only: false,
        selector_ordinal: false,
        consumers: Vec::new(),
    })
    .expect("design body binding");
    let stream = ScannedDesignBulkStream {
        stream: stream_name,
        body_map: vec![map_entry],
        presentations: Vec::new(),
        names_without_material: Vec::new(),
        body_appearances: BodyAppearances {
            set: vec![
                (7, visual_b.clone()),
                (7, visual_a.clone()),
                (7, visual_b.clone()),
            ],
            ..BodyAppearances::default()
        },
        occurrence_appearances: Default::default(),
    };
    let map_copy = stream.body_map.clone();
    let body_maps = vec![crate::materials::index_body_map(&map_copy)];
    let body_bindings = vec![design_binding];
    let body_index = crate::materials::index_body_bindings(&body_bindings);
    let overrides =
        decode_body_appearance_overrides(&[stream], &body_maps, &body_index).expect("overrides");
    let tokens: Vec<&str> = overrides.iter().map(|o| &*o.visual_guid).collect();
    assert_eq!(tokens, [&*visual_a, &*visual_b]);
}

#[test]
fn resolve_body_physical_materials_reports_conflicting_body_assignments() {
    use crate::design::decode::body::BodyBinding;
    use crate::design::decode::presentation::{
        BodyPresentation, BodyPresentationOwner, PresentationMaterial,
    };
    use crate::materials::{
        index_body_bindings, index_body_map, resolve_body_physical_materials,
        ScannedDesignBulkStream,
    };
    use cadmpeg_f3d_native::records::bodies::{DesignBodyBinding, DesignBodyBindingWire};
    use cadmpeg_f3d_native::records::references::DesignVisualToken;
    use cadmpeg_protein::physics::DecodedPhysicalMaterial;
    use std::collections::BTreeMap;

    let first_body = body("1");
    let stream_name = "Design/BulkStream.dat".to_owned();
    let map_entry = BodyBinding {
        asm_key: 10,
        asm_key_offset: 10,
        entity_suffix: 7,
        entity_suffix_offset: 18,
    };
    let design_binding = DesignBodyBinding::try_from(DesignBodyBindingWire {
        id: "f3d:Design/BulkStream.dat:design-body-binding#10".to_owned(),
        stream: stream_name.clone(),
        pair_count: 1,
        pair_ordinal: 0,
        asm_body_key: 10,
        asm_body_key_offset: 10,
        entity_suffix: 7,
        entity_suffix_offset: 18,
        blob_name: "BREP.body".to_owned(),
        blob_name_offset: 30,
        body: Some(first_body),
        component_owner: None,
        component_owner_unresolved: false,
        history_only: false,
        selector_ordinal: false,
        consumers: Vec::new(),
    })
    .expect("design body binding");
    let make_pres = |offset: u64, guid: &str, token: &str| BodyPresentation {
        entity_suffix: 7,
        byte_offset: offset,
        name: Some("B".to_owned()),
        owner: BodyPresentationOwner::Named {
            entity_id: cadmpeg_f3d_native::records::identity::DesignEntityId::try_from(
                "0_7".to_owned(),
            )
            .unwrap(),
            entity_id_offset: 0,
        },
        browser_node: None,
        material: Some(PresentationMaterial {
            node_guid: None,
            visual_guid: DesignVisualToken::try_from(
                "11111111-1111-1111-1111-111111111111".to_owned(),
            )
            .unwrap(),
            visual_guid_offset: 0,
            visual_preset: None,
            physical_token: token.to_owned(),
            physical_token_offset: 0,
            physical_guid: Some(guid.to_owned()),
            body_name: None,
            rgba: None,
        }),
    };
    let stream = ScannedDesignBulkStream {
        stream: stream_name,
        body_map: vec![map_entry],
        presentations: vec![
            make_pres(100, "aaaaaaaa-0000-0000-0000-000000000001", "Steel"),
            make_pres(200, "bbbbbbbb-0000-0000-0000-000000000002", "Aluminum"),
        ],
        names_without_material: Vec::new(),
        body_appearances: Default::default(),
        occurrence_appearances: Default::default(),
    };
    let phys_defs = BTreeMap::from([
        (
            "aaaaaaaa-0000-0000-0000-000000000001".to_owned(),
            DecodedPhysicalMaterial {
                guid: "aaaaaaaa-0000-0000-0000-000000000001".to_owned(),
                token: "Steel".to_owned(),
                name: Some("Steel".to_owned()),
                density: None,
            },
        ),
        (
            "bbbbbbbb-0000-0000-0000-000000000002".to_owned(),
            DecodedPhysicalMaterial {
                guid: "bbbbbbbb-0000-0000-0000-000000000002".to_owned(),
                token: "Aluminum".to_owned(),
                name: Some("Aluminum".to_owned()),
                density: None,
            },
        ),
    ]);
    let map_copy = stream.body_map.clone();
    let body_maps = vec![index_body_map(&map_copy)];
    let body_bindings = vec![design_binding];
    let body_index = index_body_bindings(&body_bindings);
    let mut losses = Vec::new();
    let (_, mass) = resolve_body_physical_materials(
        &[stream],
        &body_maps,
        &body_index,
        &phys_defs,
        &mut losses,
    )
    .expect("resolve physical materials");
    assert_eq!(mass.len(), 1);
    assert!(losses
        .iter()
        .any(|l| l.code == crate::loss::F3dLossCode::BodyPhysicalMaterialConflict.kind()));
}

#[test]
fn bind_with_body_bindings_keeps_last_act_entity_and_reports_conflict_only_when_differing() {
    use crate::test_support::appearance_fixture::{
        f3d_with_appearance_record_and_assets, BODY_VISUAL, EARLIER_BODY_PRESENTATION,
    };
    use crate::test_support::protein_fixture::GENERATED_COLOR;
    use cadmpeg_f3d_native::records::act::{ActChannelGroup, ActEntity, ActTableRow};
    use cadmpeg_f3d_native::records::identity::Located;
    use std::collections::BTreeMap;

    const GUID_A: &str = "11111111-2222-3333-4444-555555555555";
    const GUID_B: &str = "22222222-3333-4444-5555-666666666666";

    let make_act = |record: u32, entity_id: &str, guid: &str| {
        ActEntity::try_new(
            format!("f3d:ACT1/BulkStream.dat:act-entity#{record}"),
            record,
            entity_id.to_owned(),
            Some(ActTableRow::new(0).unwrap()),
            ActChannelGroup::try_new(
                100,
                Some(200),
                "261".to_owned().try_into().unwrap(),
                BTreeMap::from([(
                    "Appearance".into(),
                    Located {
                        value: guid.to_owned().try_into().unwrap(),
                        offset: 120,
                    },
                )]),
                None,
            )
            .unwrap(),
        )
        .unwrap()
    };

    let f3d = f3d_with_appearance_record_and_assets(
        &crate::test_support::smbh_geometry_fixture::synthetic_geometry_smbh(),
        EARLIER_BODY_PRESENTATION,
        BODY_VISUAL,
        &[(BODY_VISUAL, GENERATED_COLOR)],
    );
    let result = crate::test_support::native_fixture::decode_full(&f3d);
    let bindings =
        crate::test_support::native_fixture::f3d_native(result.ir()).design_body_bindings;
    crate::test_support::zip_fixture::with_scan(&f3d, |scan| {
        let ctx = cadmpeg_core::decode::test_support::service_decode_context();
        let assets = crate::materials::decode_assets(&ctx, scan).unwrap();
        let assignments = assets.design_assignments();
        let entity_id = assignments[0].entity_id.as_str().to_owned();

        // Identical channels: no loss, value kept.
        let equal = crate::materials::bind_with_body_bindings(
            crate::materials::decode_assets(&ctx, scan).unwrap(),
            &[
                make_act(1, &entity_id, GUID_A),
                make_act(2, &entity_id, GUID_A),
            ],
            &assignments,
            &bindings,
        )
        .unwrap();
        assert!(equal
            .losses
            .iter()
            .all(|l| l.code != crate::loss::F3dLossCode::ActEntityAmbiguous.kind()));
        assert_eq!(
            equal.bindings[0]
                .channels
                .get("Appearance")
                .map(String::as_str),
            Some(GUID_A)
        );

        // Differing channels: last wins and ActEntityAmbiguous is charged.
        let differing = crate::materials::bind_with_body_bindings(
            assets,
            &[
                make_act(1, &entity_id, GUID_A),
                make_act(2, &entity_id, GUID_B),
            ],
            &assignments,
            &bindings,
        )
        .unwrap();
        assert!(differing
            .losses
            .iter()
            .any(|l| l.code == crate::loss::F3dLossCode::ActEntityAmbiguous.kind()));
        assert_eq!(
            differing.bindings[0]
                .channels
                .get("Appearance")
                .map(String::as_str),
            Some(GUID_B)
        );
    });
}

#[test]
fn browser_node_entities_ignores_untyped_guid_patterns_and_reports_conflict() {
    use crate::design::decode::meta::DesignPrimaryFrame;
    use crate::metastream::MetaStream;
    use cadmpeg_f3d_native::bytes::lp_utf16_bytes;
    use cadmpeg_f3d_native::records::entity_header::SegmentTypeData;
    use cadmpeg_f3d_native::records::presentation::{
        BROWSER_NODE_BASE_TYPE_GUID, BROWSER_NODE_TYPE_GUID, BROWSER_NODE_TYPE_VERSION,
    };

    let guid = "1b5e92d0-eade-40d5-ab4d-35af2eb411b4";
    let mut bytes = Vec::new();
    let push_node = |bytes: &mut Vec<u8>, entity_id: u32, suffix: u64| {
        let start = bytes.len();
        bytes.extend_from_slice(&3_u32.to_le_bytes());
        bytes.extend_from_slice(b"001");
        bytes.extend_from_slice(&entity_id.to_le_bytes());
        bytes.extend_from_slice(&[0; 10]);
        bytes.extend(lp_utf16_bytes(guid).unwrap());
        bytes.extend([0, 1, 1]);
        bytes.extend_from_slice(&suffix.to_le_bytes());
        let end = bytes.len();
        (start, end)
    };
    let (f1_start, f1_end) = push_node(&mut bytes, 1, 42);
    let (f2_start, f2_end) = push_node(&mut bytes, 2, 99);
    let (f3_start, f3_end) = push_node(&mut bytes, 3, 77);

    let meta = MetaStream {
        types: vec![SegmentTypeData {
            byte_offset: 0,
            type_guid: cadmpeg_f3d_native::records::mesh::DesignRelaxedGuidText::try_from(
                BROWSER_NODE_TYPE_GUID.to_owned(),
            )
            .unwrap(),
            type_guid_offset: 0,
            base_type_guid: cadmpeg_f3d_native::records::entity_header::BaseTypeGuid::Guid {
                value: cadmpeg_f3d_native::records::mesh::DesignRelaxedGuidText::try_from(
                    BROWSER_NODE_BASE_TYPE_GUID.to_owned(),
                )
                .unwrap(),
                offset: 0,
            },
            module: "Fusion".to_owned(),
            version: BROWSER_NODE_TYPE_VERSION,
            version_offset: 0,
            entities: cadmpeg_f3d_native::records::identity::ReferenceRun::unlocated(vec![1]),
        }],
        records: Vec::new(),
        secondary_records: Vec::new(),
    };
    let frame = |entity_id, start, end| DesignPrimaryFrame {
        entity_id,
        class_tag: "001".to_owned().try_into().unwrap(),
        start,
        member_end: end,
        end,
        design_type: &meta.types[0],
    };
    let mut losses = Vec::new();
    let nodes = crate::design::decode::presentation::browser_node_entities(
        &bytes,
        &meta,
        &[frame(1, f1_start, f1_end), frame(2, f2_start, f2_end)],
        &mut losses,
    )
    .expect("browser nodes");
    assert_eq!(nodes.get(guid), Some(&42));
    assert!(losses.is_empty());

    let mut conflict_meta = meta.clone();
    conflict_meta.types[0].entities =
        cadmpeg_f3d_native::records::identity::ReferenceRun::unlocated(vec![1, 3]);
    let frame_c = |entity_id, start, end| DesignPrimaryFrame {
        entity_id,
        class_tag: "001".to_owned().try_into().unwrap(),
        start,
        member_end: end,
        end,
        design_type: &conflict_meta.types[0],
    };
    let mut conflict_losses = Vec::new();
    let conflict_nodes = crate::design::decode::presentation::browser_node_entities(
        &bytes,
        &conflict_meta,
        &[frame_c(1, f1_start, f1_end), frame_c(3, f3_start, f3_end)],
        &mut conflict_losses,
    )
    .expect("conflicting browser nodes");
    assert!(!conflict_nodes.contains_key(guid));
    assert!(conflict_losses
        .iter()
        .any(|l| l.code == crate::loss::F3dLossCode::BodyVisibilityAmbiguous.kind()));
}

#[test]
fn decode_protein_without_schema_catalog_gives_up_unknown_record() {
    use cadmpeg_test_support::bytes::push_lp;
    use std::io::{Cursor, Write};
    use zip::CompressionMethod;

    let mut logical = cadmpeg_protein::RECORD_MARKER.to_vec();
    push_lp(&mut logical, "UnknownSchema");
    push_lp(&mut logical, "11111111-2222-3333-4444-555555555555");
    push_lp(&mut logical, "Mystery");
    push_lp(&mut logical, "NO_LIB");
    let paged = cadmpeg_protein::framing::page_logical(&logical).expect("page unknown record");

    let stored = cadmpeg_container::member_options(CompressionMethod::Stored);
    let mut inner = zip::ZipWriter::new(Cursor::new(Vec::new()));
    inner
        .start_file("AssetData/InstanceProperties.bin", stored)
        .unwrap();
    inner.write_all(&paged).unwrap();
    let protein_zip = inner.finish().unwrap().into_inner();

    let mut outer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    crate::test_support::manifest_fixture::write_synthetic_manifests(&mut outer, stored);
    outer
        .start_file("FusionAssetName[Active]/Material.protein", stored)
        .unwrap();
    outer.write_all(&protein_zip).unwrap();
    let f3d = outer.finish().unwrap().into_inner();

    crate::test_support::zip_fixture::with_scan(&f3d, |scan| {
        let ctx = cadmpeg_core::decode::test_support::service_decode_context();
        let assets = crate::materials::decode_assets(&ctx, scan).expect("decode assets");
        assert!(
            assets.given_up.iter().any(|part| {
                part.kind() == "protein-record"
                    && part.loss().code == cadmpeg_ir::unknown::part::record_undecoded_kind()
            }),
            "expected protein-record GivenUpPart, got {:?}",
            assets.given_up
        );
    });
}
