// SPDX-License-Identifier: Apache-2.0

use crate::loss::F3dLossCode;
use crate::test_support::native_fixture::f3d_native;
use crate::test_support::smbh_geometry_fixture::synthetic_geometry_smbh;
use crate::test_support::zip_fixture::{f3d_with_smbh_and_protein, with_scan};
use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::codec::DecodeOptions;
use std::io::{Cursor, Write};

#[test]
fn decode_transfers_generated_protein_appearance() {
    let f3d = f3d_with_smbh_and_protein(&synthetic_geometry_smbh());
    let result = crate::test_support::native_fixture::decode_full(&f3d);

    assert_eq!(result.ir().model.appearances.len(), 1);
    let appearance = &result.ir().model.appearances[0];
    assert_eq!(appearance.name.as_deref(), Some("Prism-001"));
    assert_eq!(
        appearance.visual_guid.as_deref(),
        Some("11111111-2222-3333-4444-555555555555")
    );
    let color = appearance.base_color.expect("decoded diffuse color");
    assert_eq!((color.r(), color.g(), color.b()), (0.1, 0.2, 0.3));
    assert_eq!(
        appearance.physical_token.as_deref(),
        Some("PrismMaterial-018")
    );
    assert_eq!(appearance.schema.as_deref(), Some("GenericSchema"));
    assert_eq!(
        appearance.category.as_deref(),
        Some("Plastic/Thermoplastic")
    );
    assert_eq!(result.ir().model.appearance_bindings.len(), 1);
    assert_eq!(f3d_native(result.ir()).act_entities.len(), 1);
    assert_eq!(f3d_native(result.ir()).act_entities[0].record_index(), 7);
    assert_eq!(f3d_native(result.ir()).act_entities[0].entity_id(), "0_985");
    assert_eq!(f3d_native(result.ir()).act_guids.len(), 1);
    assert_eq!(
        f3d_native(result.ir()).act_guids[0].guid.as_str(),
        "eeeeeeee-1111-2222-3333-ffffffffffff"
    );
    assert_eq!(f3d_native(result.ir()).act_registry_channels.len(), 2);
    assert_eq!(f3d_native(result.ir()).act_table_references.len(), 1);
    assert_eq!(
        f3d_native(result.ir()).act_table_references[0].target_record,
        9
    );
    assert_eq!(
        f3d_native(result.ir()).act_registry_channels[0].name(),
        "Appearance"
    );
    assert_eq!(
        f3d_native(result.ir()).act_registry_channels[1].name(),
        "PhysicalMaterial"
    );
    assert!(f3d_native(result.ir()).act_entities[0].in_table());
    assert_eq!(f3d_native(result.ir()).act_component_links.len(), 1);
    assert_eq!(
        f3d_native(result.ir()).act_component_links[0]
            .layout()
            .entity_id(),
        "0_3"
    );
    assert_eq!(
        f3d_native(result.ir()).act_component_links[0]
            .layout()
            .display_name(),
        "(Unsaved)"
    );
    assert_eq!(
        f3d_native(result.ir()).act_component_links[0]
            .references
            .instance_root,
        12
    );
    assert_eq!(
        json::to_value(&f3d_native(result.ir()).act_component_links[0]).unwrap()
            ["tracked_entity_record"],
        3
    );
    assert_eq!(
        f3d_native(result.ir()).act_component_links[0]
            .references
            .components_root,
        7
    );
    assert_eq!(
        f3d_native(result.ir()).act_component_links[0].registry_flag,
        crate::records::act::ActRegistryFlag::On
    );
    assert_eq!(
        Some(f3d_native(result.ir()).act_entities[0].channel_class_tag()),
        Some("261")
    );
    assert_eq!(
        result.ir().model.appearance_bindings[0].appearance,
        appearance.id
    );
    assert!(matches!(
        &result.ir().model.appearance_bindings[0].target.entity,
        cadmpeg_ir::appearance::AppearanceTarget::Body(body) if body == &result.ir().geometry.bodies[0].id
    ));
    assert_eq!(
        result.ir().model.appearance_bindings[0]
            .channels
            .get("Appearance")
            .map(String::as_str),
        Some("aaaaaaaa-1111-2222-3333-bbbbbbbbbbbb")
    );
    assert_eq!(
        result.ir().model.appearance_bindings[0]
            .source_entity_id
            .as_deref(),
        Some("0_985")
    );
    assert_eq!(f3d_native(result.ir()).construction_recipes.len(), 1);
    assert_eq!(
        f3d_native(result.ir()).construction_recipes[0].kind,
        crate::records::recipes::ConstructionRecipeKind::Body
    );
    assert_eq!(
        f3d_native(result.ir()).construction_recipes[0]
            .design
            .as_ref()
            .map(|design| design.id.value.as_str()),
        Some("322")
    );
    assert_eq!(
        f3d_native(result.ir()).construction_recipes[0]
            .record_index
            .map(|index| index.value),
        Some(123)
    );
    assert_eq!(f3d_native(result.ir()).persistent_references.len(), 10);
    assert!(f3d_native(result.ir())
        .persistent_references
        .iter()
        .any(|reference| reference.value == 439));
    assert!(f3d_native(result.ir())
        .persistent_references
        .iter()
        .any(|reference| {
            reference.value == 440
                && reference.kind
                    == crate::records::references::PersistentReferenceKind::CurvePrimary
        }));
    assert_eq!(f3d_native(result.ir()).lost_edge_references.len(), 1);
    assert_eq!(
        f3d_native(result.ir()).lost_edge_references[0]
            .class_tag
            .as_str(),
        "419"
    );
    assert_eq!(
        f3d_native(result.ir()).lost_edge_references[0].record_index,
        4645
    );
    assert_eq!(
        f3d_native(result.ir()).lost_edge_references[0].next_record_index,
        4646
    );
    assert!(result.report().losses.iter().any(|loss| loss
        .message
        .contains("source parametric edge reference(s) were marked")));
    assert_eq!(f3d_native(result.ir()).design_types.len(), 12);
    let sketch = f3d_native(result.ir())
        .design_types
        .iter()
        .find(|design_type| {
            design_type
                .entities
                .values()
                .any(|registered| *registered == 277)
        })
        .cloned()
        .unwrap();
    assert_eq!(
        sketch.entities.values().copied().collect::<Vec<_>>(),
        vec![277]
    );
    assert_eq!(sketch.version, 4);
    assert_eq!(f3d_native(result.ir()).design_entity_headers.len(), 2);
    let sketch_header = f3d_native(result.ir())
        .design_entity_headers
        .iter()
        .find(|header| header.entity_id.suffix() == 277)
        .cloned()
        .expect("generated sketch entity header");
    assert_eq!(sketch_header.entity_id.as_str(), "0_277");
    assert_eq!(sketch_header.class_tag.as_str(), "257");
    assert!(sketch_header.optional_slot_present);
    assert_eq!(
        sketch_header.module(),
        Some(crate::records::entity_header::DESIGN_MODULE_SKETCH)
    );
    assert_eq!(
        sketch_header
            .sketch_references()
            .and_then(|list| list.record_reference),
        Some(584)
    );
    assert_eq!(sketch_header.declared_reference_count(), Some(2));
    assert_eq!(
        sketch_header
            .reference_values()
            .copied()
            .collect::<Vec<_>>(),
        [33, 44]
    );
    assert_eq!(f3d_native(result.ir()).design_record_headers.len(), 6);
    let record_33 = f3d_native(result.ir())
        .design_record_headers
        .iter()
        .find(|record| record.record_index == 33)
        .cloned()
        .expect("record 33");
    assert_eq!(record_33.class_tag.as_str(), "259");
    assert_eq!(f3d_native(result.ir()).sketch_relations.len(), 2);
    assert_eq!(
        f3d_native(result.ir()).sketch_relations[0].member_indices(),
        vec![100, 200]
    );
    assert_eq!(
        f3d_native(result.ir()).sketch_relations[0].return_member_indices(),
        vec![200, 100]
    );
    assert_eq!(
        f3d_native(result.ir()).sketch_relations[0].owner_reference,
        277
    );
    assert_eq!(
        f3d_native(result.ir()).sketch_relations[0].constraint_kinds(),
        [crate::records::sketch_relations::SketchConstraintKind::Parallel]
    );
    assert_eq!(
        f3d_native(result.ir()).sketch_relations[0].unknown_constraint_bits(),
        0
    );
    assert!(f3d_native(result.ir()).sketch_relations[1]
        .auxiliary_references()
        .is_empty());
    assert_eq!(
        f3d_native(result.ir()).sketch_relations[0]
            .raw_bytes()
            .len(),
        101
    );
    assert_eq!(f3d_native(result.ir()).sketch_points.len(), 5);
    let point_500 = f3d_native(result.ir())
        .sketch_points
        .iter()
        .find(|point| point.persistent_id() == Some(500))
        .cloned()
        .expect("point 500");
    assert_eq!(point_500.coordinates().u, 12.5);
    assert_eq!(point_500.coordinates().v, -25.0);
    let point_600 = f3d_native(result.ir())
        .sketch_points
        .iter()
        .find(|point| point.persistent_id() == Some(600))
        .cloned()
        .expect("point 600");
    assert_eq!(point_600.coordinates().u, -40.0);
    assert_eq!(point_600.entity_genesis(), Some(9));
    assert_eq!(f3d_native(result.ir()).sketch_curve_identities.len(), 2);
    assert_eq!(
        f3d_native(result.ir()).sketch_curve_identities[0]
            .primary_id
            .get(),
        440
    );
    assert_eq!(
        f3d_native(result.ir()).sketch_curve_identities[0].secondary_id,
        0
    );
    assert_eq!(
        f3d_native(result.ir()).sketch_curve_identities[1].entity_genesis,
        Some(10)
    );
    assert!(matches!(
        f3d_native(result.ir()).sketch_curve_identities[0].geometry,
        Some(crate::records::sketch_geometry::SketchCurveGeometry::Arc { radius, .. })
            if radius.get() == 30.0
    ));
    assert!(matches!(
        &f3d_native(result.ir()).sketch_curve_identities[1].geometry,
        Some(crate::records::sketch_geometry::SketchCurveGeometry::Nurbs {
            carrier_reference: Some(42),
            geometry,
            ..
        }) if geometry.degree() == 2
            && geometry.poles().weights().next().is_none()
            && geometry.poles().point_count() == 3
    ));
    assert_eq!(f3d_native(result.ir()).design_body_members.len(), 2);
    assert_eq!(
        f3d_native(result.ir()).design_body_members[0].entity_suffix,
        985
    );
    assert_eq!(
        f3d_native(result.ir()).design_body_members[1].entity_suffix,
        8422
    );
    assert!(f3d_native(result.ir())
        .design_body_members
        .iter()
        .all(|member| member.flags == 0));
    assert!(crate::test_support::with_decode_context(|ctx| {
        crate::validate::validate_native(ctx, result.ir()).expect("validate the native namespace")
    })
    .is_empty());
}

fn page_protein_records(records: &[&[u8]]) -> Vec<u8> {
    let page_size = cadmpeg_protein::PAGE_SIZE;
    let body_cap = page_size - 8;
    let mut out = Vec::new();
    out.extend_from_slice(&u32::try_from(page_size).unwrap().to_le_bytes());
    out.extend_from_slice(&[0xff; 8]);
    out.extend_from_slice(&0u32.to_le_bytes());
    for record in records {
        if record.len() <= body_cap {
            let page_start = out.len();
            out.extend_from_slice(cadmpeg_protein::TERMINAL_MARKER);
            out.extend_from_slice(&u16::try_from(record.len()).unwrap().to_le_bytes());
            out.extend_from_slice(&1_u16.to_le_bytes());
            out.extend_from_slice(record);
            out.resize(page_start + page_size, 0);
            continue;
        }
        out.extend_from_slice(&0_u32.to_le_bytes());
        out.extend_from_slice(cadmpeg_protein::RECORD_MARKER);
        out.extend_from_slice(&record[..body_cap]);
        let mut rest = &record[body_cap..];
        while rest.len() > body_cap {
            out.extend_from_slice(&0_u32.to_le_bytes());
            out.extend_from_slice(cadmpeg_protein::CONTINUATION_MARKER);
            out.extend_from_slice(&rest[..body_cap]);
            rest = &rest[body_cap..];
        }
        let page_start = out.len();
        out.extend_from_slice(cadmpeg_protein::TERMINAL_MARKER);
        out.extend_from_slice(&u16::try_from(rest.len()).unwrap().to_le_bytes());
        out.extend_from_slice(&0_u16.to_le_bytes());
        out.extend_from_slice(rest);
        out.resize(page_start + page_size, 0);
    }
    out
}

fn push_protein_lp(out: &mut Vec<u8>, value: &str) {
    out.extend_from_slice(&u32::try_from(value.len()).unwrap().to_le_bytes());
    out.extend_from_slice(value.as_bytes());
}

fn synthetic_rgba_protein_zip(
    appearances: &[(&str, &str, [f64; 4])],
    materials: &[(&str, &str, &str, &str, f64)],
) -> Vec<u8> {
    let stored = crate::zip_write::file_options(zip::CompressionMethod::Stored);
    let mut records: Vec<Vec<u8>> = Vec::new();
    for (guid, name, rgba) in appearances {
        let mut rec = Vec::new();
        for field in ["GenericSchema", *guid, *name, ""] {
            push_protein_lp(&mut rec, field);
        }
        for c in rgba {
            rec.extend_from_slice(&c.to_le_bytes());
        }
        records.push(rec);
    }
    for (phys_guid, token, label, aspect_guid, density_kg_m3) in materials {
        let mut aspect = Vec::new();
        for field in ["StructuralMetalSchema", *aspect_guid, token, ""] {
            push_protein_lp(&mut aspect, field);
        }
        aspect.extend_from_slice(&0x11001_u32.to_le_bytes());
        aspect.extend_from_slice(&density_kg_m3.to_le_bytes());
        records.push(aspect);

        let mut phys = Vec::new();
        for field in ["PhysMatSchema", *phys_guid, token, ""] {
            push_protein_lp(&mut phys, field);
        }
        push_protein_lp(&mut phys, label);
        phys.extend_from_slice(&[1, 1]);
        phys.extend_from_slice(&1_u32.to_le_bytes());
        push_protein_lp(&mut phys, aspect_guid);
        records.push(phys);
    }
    let refs = records.iter().map(Vec::as_slice).collect::<Vec<_>>();
    let instance_bin = page_protein_records(&refs);

    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (path, body) in [
        (
            "Schemas/GenericSchema.xml",
            r#"<AssetSchema><UID val="GenericSchema"/><Color id="generic_diffuse" val="0 0 0 1"/></AssetSchema>"#.as_bytes(),
        ),
        (
            "Schemas/StructuralMetalSchema.xml",
            r#"<AssetSchema><UID val="StructuralMetalSchema"/><Float id="structural_Density" unit="KilogramPerCubicMeter" val="100"/></AssetSchema>"#.as_bytes(),
        ),
        (
            "Schemas/PhysMatSchema.xml",
            r#"<AssetSchema><UID val="PhysMatSchema"/><String id="physmat_Label" val=""/><Reference id="physmat_aspects" allowconnectedassets="multiple" val=""/></AssetSchema>"#.as_bytes(),
        ),
    ] {
        zip.start_file(path, stored).unwrap();
        zip.write_all(body).unwrap();
    }
    zip.start_file("AssetData/InstanceProperties.bin", stored)
        .unwrap();
    zip.write_all(&instance_bin).unwrap();
    zip.finish().unwrap().into_inner()
}

struct RgbaOwnerSpec<'a> {
    entity: u64,
    rgba: [f32; 4],
    phys_guid: &'a str,
    phys_token: &'a str,
    body_name: &'a str,
    visual_guid: &'a str,
}

/// The body maps of a synthetic Design stream. Each map that is present names
/// its own two-body blob, and a modern map without pairs names none.
struct RgbaBodyMaps<'a> {
    modern: Option<&'a [(u64, u64)]>,
    snapshot: Option<&'a [(u64, u64)]>,
    /// The bodies of a Base Feature that stores the result-run flag `1`.
    edited_base_feature: Option<[u32; 2]>,
    /// A body with a hidden browser node, and the bodies that the one Body
    /// container of the stream lists.
    hidden: Option<(u64, &'a [u64])>,
}

fn synthetic_rgba_f3d(
    body_map_pairs: &[(u64, u64)],
    owners: &[RgbaOwnerSpec<'_>],
    protein_zip: &[u8],
) -> Vec<u8> {
    synthetic_rgba_f3d_with_maps(
        &RgbaBodyMaps {
            modern: Some(body_map_pairs),
            snapshot: None,
            edited_base_feature: None,
            hidden: None,
        },
        owners,
        protein_zip,
    )
}

fn push_map_pairs(bulk: &mut Vec<u8>, pairs: &[(u64, u64)]) {
    bulk.extend_from_slice(&u32::try_from(pairs.len()).unwrap().to_le_bytes());
    for (selector, entity_suffix) in pairs {
        bulk.extend_from_slice(&selector.to_le_bytes());
        bulk.extend_from_slice(&entity_suffix.to_le_bytes());
    }
}

fn synthetic_rgba_f3d_with_maps(
    maps: &RgbaBodyMaps<'_>,
    owners: &[RgbaOwnerSpec<'_>],
    protein_zip: &[u8],
) -> Vec<u8> {
    let version = crate::records::presentation::BODY_PRESENTATION_TYPE_VERSION;
    synthetic_rgba_f3d_with_owner_version(version, maps, owners, protein_zip)
}

fn synthetic_rgba_f3d_with_owner_version(
    owner_version: u32,
    maps: &RgbaBodyMaps<'_>,
    owners: &[RgbaOwnerSpec<'_>],
    protein_zip: &[u8],
) -> Vec<u8> {
    synthetic_rgba_f3d_with_owner_members(owner_version, &[], maps, owners, protein_zip)
}

/// Each owner record stores `members` after its entity header.
fn synthetic_rgba_f3d_with_owner_members(
    owner_version: u32,
    members: &[u8],
    maps: &RgbaBodyMaps<'_>,
    owners: &[RgbaOwnerSpec<'_>],
    protein_zip: &[u8],
) -> Vec<u8> {
    use crate::design::body::{
        BODY_MAP_CARRIER_BASE_TYPE_GUID, BODY_MAP_CARRIER_TYPE_GUID, BODY_MAP_CARRIER_TYPE_VERSION,
        GENERATED_BODY_MAP_ZERO_PREFIX_LEN, SNAPSHOT_BODY_LIST_TYPE_GUID,
        SNAPSHOT_BODY_MAP_CARRIER_TYPE_GUID,
    };
    use crate::records::entity_header::DESIGN_MODULE_BODY;
    use crate::records::presentation::{
        APPEARANCE_LIBRARY_ID, BODY_PRESENTATION_BASE_TYPE_GUID, BODY_PRESENTATION_TYPE_GUID,
        BODY_SCENE_NODE_TYPE_GUID, BODY_SCENE_NODE_TYPE_VERSION, BREP_CONTAINER_TYPE_GUID,
        BREP_CONTAINER_TYPE_VERSION, PHYSICAL_MATERIAL_LIBRARY_ID,
    };
    use crate::test_support::{indexed_header, lp_ascii, lp_utf16, push_reference_u64};

    let mut bulk = Vec::new();
    let mut records = Vec::new();
    let mut modern_entities = Vec::new();
    let mut snapshot_entities = Vec::new();
    let mut snapshot_lists = Vec::new();
    let mut blobs = Vec::new();
    if let Some(pairs) = maps.modern {
        let blob = if pairs.is_empty() {
            ""
        } else {
            blobs.push("BREP.synthetic.smbh");
            "BREP.synthetic.smbh"
        };
        modern_entities.push(899_u64);
        records.push((899_u64, u64::try_from(bulk.len()).unwrap()));
        lp_ascii(&mut bulk, "257");
        bulk.extend_from_slice(&899_u32.to_le_bytes());
        bulk.extend_from_slice(&[0; GENERATED_BODY_MAP_ZERO_PREFIX_LEN]);
        push_map_pairs(&mut bulk, pairs);
        bulk.extend_from_slice(&1793_u64.to_le_bytes());
        bulk.extend_from_slice(&0_u32.to_le_bytes());
        lp_utf16(&mut bulk, blob);
    }
    if let Some(pairs) = maps.snapshot {
        snapshot_entities.push(890_u64);
        snapshot_lists.push(891_u64);
        blobs.push("BREP.snapshot.smb");
        records.push((890_u64, u64::try_from(bulk.len()).unwrap()));
        lp_ascii(&mut bulk, "260");
        bulk.extend_from_slice(&890_u64.to_le_bytes());
        bulk.extend_from_slice(&[0; 6]);
        push_reference_u64(&mut bulk, 891);
        push_map_pairs(&mut bulk, pairs);
        push_reference_u64(&mut bulk, 7);
        bulk.push(0);
        lp_utf16(&mut bulk, "BREP.snapshot.smb");
    }

    let mut owner_entities = Vec::new();
    let mut scene_nodes = Vec::new();
    for owner in owners {
        owner_entities.push(owner.entity);
        scene_nodes.push(owner.entity + 1);
        records.push((owner.entity, u64::try_from(bulk.len()).unwrap()));
        lp_ascii(&mut bulk, "256");
        bulk.extend_from_slice(&owner.entity.to_le_bytes());
        bulk.extend_from_slice(&[0; 6]);
        lp_utf16(&mut bulk, &format!("0_{}", owner.entity));
        bulk.extend_from_slice(members);
        for c in owner.rgba {
            bulk.extend_from_slice(&c.to_le_bytes());
        }
        bulk.extend_from_slice(&[1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        lp_utf16(&mut bulk, owner.phys_guid);
        lp_utf16(&mut bulk, PHYSICAL_MATERIAL_LIBRARY_ID);
        lp_utf16(&mut bulk, owner.phys_token);
        push_reference_u64(&mut bulk, 7);
        bulk.push(0);
        push_reference_u64(&mut bulk, owner.entity + 1);
        lp_utf16(&mut bulk, owner.body_name);
        bulk.extend_from_slice(&1.0_f32.to_le_bytes());
        bulk.extend_from_slice(&[1, 1]);
        lp_utf16(&mut bulk, owner.visual_guid);
        lp_utf16(&mut bulk, APPEARANCE_LIBRARY_ID);
    }

    let mut scope_entities = Vec::new();
    let mut metadata_entities = Vec::new();
    if let Some(bodies) = maps.edited_base_feature {
        scope_entities.push(1_400_u64);
        records.push((1_400_u64, u64::try_from(bulk.len()).unwrap()));
        bulk.extend_from_slice(
            &crate::test_support::typed_reference_scopes::flagged_base_feature_scope(
                "262", 1_400, bodies,
            ),
        );
        // The one member of the reference table of the scope.
        metadata_entities.push(342_u64);
        records.push((342, u64::try_from(bulk.len()).unwrap()));
        indexed_header(&mut bulk, *b"265", 342);
        bulk.extend_from_slice(&[0; 10]);
    }

    let mut node_entities = Vec::new();
    let mut component_entities = Vec::new();
    if let Some((body, listed)) = maps.hidden {
        node_entities.push(100_u64);
        records.push((100, u64::try_from(bulk.len()).unwrap()));
        indexed_header(&mut bulk, *b"263", 100);
        bulk.extend_from_slice(&[0; 10]);
        lp_utf16(&mut bulk, "11111111-2222-8333-A444-000000000100");
        bulk.extend_from_slice(&[1, 1, 1]);
        bulk.extend_from_slice(&body.to_le_bytes());
        // A listed body without an owner spec stores no presentation fields.
        for body in listed {
            if !owner_entities.contains(body) {
                owner_entities.push(*body);
                records.push((*body, u64::try_from(bulk.len()).unwrap()));
                lp_ascii(&mut bulk, "256");
                bulk.extend_from_slice(&body.to_le_bytes());
                bulk.extend_from_slice(&[0; 6]);
            }
        }
        component_entities.push(40_u64);
        records.push((7, u64::try_from(bulk.len()).unwrap()));
        indexed_header(&mut bulk, *b"258", 7);
        bulk.extend_from_slice(&u32::try_from(listed.len()).unwrap().to_le_bytes());
        for (target, guid) in listed
            .iter()
            .map(|body| (*body, BODY_PRESENTATION_TYPE_GUID))
            .chain([(40, crate::records::body_ownership::COMPONENT_GUID)])
        {
            bulk.push(1);
            bulk.extend_from_slice(&target.to_le_bytes());
            lp_ascii(&mut bulk, guid);
            bulk.extend_from_slice(&[0, 0]);
        }
    }

    let meta = crate::test_support::streams_fixture::design_metastream_with_records(
        &[
            (
                BODY_PRESENTATION_TYPE_GUID,
                BODY_PRESENTATION_BASE_TYPE_GUID,
                owner_version,
                DESIGN_MODULE_BODY,
                &owner_entities,
            ),
            (
                BODY_MAP_CARRIER_TYPE_GUID,
                BODY_MAP_CARRIER_BASE_TYPE_GUID,
                BODY_MAP_CARRIER_TYPE_VERSION,
                DESIGN_MODULE_BODY,
                &modern_entities,
            ),
            if maps.hidden.is_some() {
                crate::test_support::component_body_fixture::container_type(&[7])
            } else {
                (
                    BREP_CONTAINER_TYPE_GUID,
                    "",
                    BREP_CONTAINER_TYPE_VERSION,
                    "",
                    &[7],
                )
            },
            (
                BODY_SCENE_NODE_TYPE_GUID,
                "",
                BODY_SCENE_NODE_TYPE_VERSION,
                "",
                &scene_nodes,
            ),
            (
                SNAPSHOT_BODY_MAP_CARRIER_TYPE_GUID,
                BODY_MAP_CARRIER_BASE_TYPE_GUID,
                1,
                DESIGN_MODULE_BODY,
                &snapshot_entities,
            ),
            (
                SNAPSHOT_BODY_LIST_TYPE_GUID,
                "",
                0,
                DESIGN_MODULE_BODY,
                &snapshot_lists,
            ),
            (
                "11111111-2222-3333-4444-555555555555",
                "",
                0,
                "",
                &scope_entities,
            ),
            (
                crate::records::presentation::BROWSER_NODE_TYPE_GUID,
                crate::records::presentation::BROWSER_NODE_BASE_TYPE_GUID,
                crate::records::presentation::BROWSER_NODE_TYPE_VERSION,
                "Fusion",
                &node_entities,
            ),
            (
                crate::records::body_ownership::COMPONENT_GUID,
                crate::records::body_ownership::CONTAINER_BASE_GUID,
                1,
                DESIGN_MODULE_BODY,
                &component_entities,
            ),
            (
                "11111111-2222-3333-4444-666666666666",
                "",
                0,
                "",
                &metadata_entities,
            ),
        ],
        &records,
    );

    let stored = crate::zip_write::file_options(zip::CompressionMethod::Stored);
    let smbh = crate::test_support::smbh_geometry_fixture::synthetic_two_body_smbh([42, 43]);
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    crate::test_support::manifest_fixture::write_synthetic_manifests(&mut zip, stored);
    for blob in blobs {
        zip.start_file(
            format!("FusionAssetName[Active]/Breps.BlobParts/{blob}"),
            stored,
        )
        .unwrap();
        zip.write_all(&smbh).unwrap();
    }
    zip.start_file(
        "FusionAssetName[Active]/ProteinAssets.BlobParts/ProteinAsset.0.protein",
        stored,
    )
    .unwrap();
    zip.write_all(protein_zip).unwrap();
    zip.start_file("FusionAssetName[Active]/Design1/BulkStream.dat", stored)
        .unwrap();
    zip.write_all(&bulk).unwrap();
    zip.start_file("FusionAssetName[Active]/Design1/MetaStream.dat", stored)
        .unwrap();
    zip.write_all(&meta).unwrap();
    zip.finish().unwrap().into_inner()
}

fn assert_two_rgba_owners_bind(maps: &RgbaBodyMaps<'_>) {
    let vis1 = "11111111-2222-3333-4444-555555555501";
    let vis2 = "11111111-2222-3333-4444-555555555502";
    let phys1 = "22222222-2222-3333-4444-555555555501";
    let phys2 = "22222222-2222-3333-4444-555555555502";
    let aspect1 = "33333333-2222-3333-4444-555555555501";
    let aspect2 = "33333333-2222-3333-4444-555555555502";

    let protein = synthetic_rgba_protein_zip(
        &[
            (vis1, "Steel Satin", [0.2, 0.4, 0.6, 1.0]),
            (vis2, "Aluminum Blue", [0.8, 0.3, 0.1, 1.0]),
        ],
        &[
            (phys1, "PrismMaterial-018", "Tool Steel", aspect1, 7850.0),
            (phys2, "PrismMaterial-033", "Aluminum 6061", aspect2, 2700.0),
        ],
    );
    let f3d = synthetic_rgba_f3d_with_maps(
        maps,
        &[
            RgbaOwnerSpec {
                entity: 985,
                rgba: [0.2, 0.4, 0.6, 1.0],
                phys_guid: phys1,
                phys_token: "PrismMaterial-018",
                body_name: "LeftPlate",
                visual_guid: vis1,
            },
            RgbaOwnerSpec {
                entity: 987,
                rgba: [0.8, 0.3, 0.1, 1.0],
                phys_guid: phys2,
                phys_token: "PrismMaterial-033",
                body_name: "RightPlate",
                visual_guid: vis2,
            },
        ],
        &protein,
    );

    let result = crate::test_support::native_fixture::decode_full(&f3d);
    let validation = cadmpeg_ir::validate_neutral(result.ir()).unwrap();
    assert!(validation.is_ok(), "{validation:#?}");
    let native = crate::test_support::with_decode_context(|ctx| {
        crate::validate::validate_native(ctx, result.ir()).expect("validate the native namespace")
    });
    assert!(
        !native
            .iter()
            .any(|finding| finding.severity == cadmpeg_ir::report::Severity::Error),
        "{native:#?}"
    );
    assert_eq!(owner_losses(&result), 0);
    let model = &result.ir().model;
    assert_eq!(result.ir().geometry.bodies.len(), 2);
    assert_eq!(model.appearance_bindings.len(), 2);
    assert_eq!(model.physical_materials.len(), 2);
    assert_eq!(model.mass_properties.len(), 2);

    let mut body_names = result
        .ir()
        .geometry
        .bodies
        .iter()
        .map(|body| body.name.as_deref())
        .collect::<Vec<_>>();
    body_names.sort();
    assert_eq!(body_names, vec![Some("LeftPlate"), Some("RightPlate")]);

    for body in &result.ir().geometry.bodies {
        assert!(model.appearance_bindings.iter().any(|binding| {
            matches!(
                &binding.target.entity,
                cadmpeg_ir::appearance::AppearanceTarget::Body(id) if id == &body.id
            )
        }));
        let mass = model
            .mass_properties
            .iter()
            .find(|mass| {
                matches!(
                    &mass.target.entity,
                    cadmpeg_ir::physics::PhysicsTarget::Body { body: id } if id == &body.id
                )
            })
            .expect("body mass properties");
        let mat_id = mass.material.as_ref().expect("bound physical material");
        let mat = model
            .physical_materials
            .iter()
            .find(|m| &m.id == mat_id)
            .expect("material record");
        match body.name.as_deref() {
            Some("LeftPlate") => {
                assert_eq!(mat.name.as_deref(), Some("Tool Steel"));
                assert!((mat.density.unwrap().get() - 7.85e-6).abs() < 1e-18);
            }
            Some("RightPlate") => {
                assert_eq!(mat.name.as_deref(), Some("Aluminum 6061"));
                assert!((mat.density.unwrap().get() - 2.7e-6).abs() < 1e-18);
            }
            other => panic!("unexpected body name: {other:?}"),
        }
    }
    assert_eq!(f3d_native(result.ir()).design_material_assignments.len(), 2);
}

#[test]
fn rgba_body_presentation_owners_bind_two_bodies_appearances_and_physical_materials() {
    assert_two_rgba_owners_bind(&RgbaBodyMaps {
        modern: Some(&[(42, 985), (43, 987)]),
        snapshot: None,
        edited_base_feature: None,
        hidden: None,
    });
}

#[test]
fn presentation_owners_bind_through_the_snapshot_maps_of_a_stream_without_a_modern_map() {
    assert_two_rgba_owners_bind(&RgbaBodyMaps {
        modern: None,
        snapshot: Some(&[(42, 985), (43, 987)]),
        edited_base_feature: None,
        hidden: None,
    });
}

#[test]
fn presentation_owners_bind_through_the_snapshot_maps_of_an_edited_base_feature() {
    assert_two_rgba_owners_bind(&RgbaBodyMaps {
        modern: Some(&[]),
        snapshot: Some(&[(42, 985), (43, 987)]),
        edited_base_feature: Some([985, 987]),
        hidden: None,
    });
}

#[test]
fn the_opacity_of_a_body_fades_the_appearance_that_a_snapshot_map_joins() {
    let visual = "11111111-2222-3333-4444-555555555551";
    let protein = synthetic_rgba_protein_zip(&[(visual, "Steel Satin", [0.2, 0.4, 0.6, 1.0])], &[]);
    let decode = |opacity| {
        let archive = synthetic_rgba_f3d_with_owner_members(
            crate::records::presentation::BODY_PRESENTATION_TYPE_VERSION,
            &crate::test_support::body_display_fixture::display_members(1, opacity),
            &RgbaBodyMaps {
                modern: None,
                snapshot: Some(&[(42, 985)]),
                edited_base_feature: None,
                hidden: Some((985, &[985])),
            },
            &[RgbaOwnerSpec {
                entity: 985,
                rgba: [0.2, 0.4, 0.6, 1.0],
                phys_guid: "22222222-2222-3333-4444-555555555551",
                phys_token: "PrismMaterial-018",
                body_name: "Plate",
                visual_guid: visual,
            }],
            &protein,
        );
        crate::test_support::native_fixture::decode_full(&archive)
    };
    let color = |result: &Decoded| {
        let mut colors = result
            .ir()
            .geometry
            .bodies
            .iter()
            .filter_map(|body| body.color);
        let color = colors.next().expect("a joined body with a colour");
        assert_eq!(colors.next(), None);
        color
    };
    let opaque = color(&decode(1.0));
    let translucent = decode(0.5);
    assert_eq!(
        Some(color(&translucent)),
        opaque.with_alpha(opaque.a() * 0.5)
    );
    assert!(!translucent
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == F3dLossCode::BodyOpacityNative.kind()));
}

#[test]
fn a_snapshot_map_beside_a_modern_map_joins_no_presentation_owner() {
    let result = decode_one_rgba_owner(&RgbaBodyMaps {
        modern: Some(&[(42, 987)]),
        snapshot: Some(&[(42, 985)]),
        edited_base_feature: None,
        hidden: None,
    });
    assert_binds_nothing(&result);
    assert_eq!(owner_losses(&result), 1);
}

#[test]
fn a_suffix_in_two_snapshot_pairs_binds_nothing_and_keeps_the_bodies() {
    let result = decode_one_rgba_owner(&RgbaBodyMaps {
        modern: None,
        snapshot: Some(&[(42, 985), (43, 985)]),
        edited_base_feature: None,
        hidden: None,
    });
    assert_eq!(result.ir().geometry.bodies.len(), 2);
    assert_binds_nothing(&result);
    assert_eq!(owner_losses(&result), 1);
}

#[test]
fn an_owner_of_a_history_only_pair_is_reported_as_outside_the_model_at_each_depth() {
    use cadmpeg_core::decode::DecodeDepth;

    // One pair of two, and the only pair.
    for (pairs, listed, bodies) in [
        (&[(42, 985), (43, 987)][..], &[987_u64][..], 1),
        (&[(42, 985)][..], &[][..], 0),
    ] {
        let archive = one_rgba_owner_archive(&RgbaBodyMaps {
            modern: Some(pairs),
            snapshot: None,
            edited_base_feature: None,
            hidden: Some((985, listed)),
        });
        for depth in [DecodeDepth::Geometry, DecodeDepth::Design] {
            let result = crate::test_support::archive_session::decode(
                &mut Cursor::new(archive.clone()),
                &DecodeOptions {
                    demand: depth.into(),
                    ..DecodeOptions::default()
                },
            )
            .unwrap();
            assert_eq!(result.ir().geometry.bodies.len(), bodies, "{depth:?}");
            assert_binds_nothing(&result);
            assert_eq!(owner_losses(&result), 0, "{depth:?}");
            let named = result
                .report()
                .losses
                .iter()
                .filter(|loss| {
                    loss.code == F3dLossCode::HistoryOnlyBodyOmitted.kind()
                        && loss.message.contains("Body-presentation owner")
                        && loss.message.contains("ASM body key 42")
                })
                .count();
            assert_eq!(named, 1, "{depth:?} {:#?}", result.report().losses);
        }
    }
}

#[test]
fn an_owner_of_a_pair_without_a_body_stays_unresolved() {
    let archive = one_rgba_owner_archive(&RgbaBodyMaps {
        modern: Some(&[(44, 985)]),
        snapshot: None,
        edited_base_feature: None,
        hidden: None,
    });
    for depth in [
        cadmpeg_core::decode::DecodeDepth::Geometry,
        cadmpeg_core::decode::DecodeDepth::Design,
    ] {
        let result = crate::test_support::archive_session::decode(
            &mut Cursor::new(archive.clone()),
            &DecodeOptions {
                demand: depth.into(),
                ..DecodeOptions::default()
            },
        )
        .unwrap();
        assert_binds_nothing(&result);
        assert_eq!(
            owner_losses(&result),
            1,
            "{depth:?} {:#?}",
            result.report().losses
        );
    }
}

/// An earlier record joins its body through a snapshot pair, so its visual
/// token without a decoded appearance is reported for the body. In two pairs
/// the record names no body, which is reported in its place.
#[test]
fn an_owner_of_an_earlier_type_version_joins_through_the_snapshot_maps() {
    let protein = synthetic_rgba_protein_zip(
        &[(
            "11111111-2222-3333-4444-555555555522",
            "Steel Satin",
            [0.2, 0.4, 0.6, 1.0],
        )],
        &[],
    );
    for (pairs, unread, unresolved) in [
        (&[(42, 985)][..], 1, 0),
        (&[(42, 985), (43, 985)][..], 0, 1),
    ] {
        let archive = synthetic_rgba_f3d_with_owner_version(
            crate::records::presentation::BODY_PRESENTATION_TYPE_VERSION - 1,
            &RgbaBodyMaps {
                modern: None,
                snapshot: Some(pairs),
                edited_base_feature: None,
                hidden: None,
            },
            &[RgbaOwnerSpec {
                entity: 985,
                rgba: [0.2, 0.4, 0.6, 1.0],
                phys_guid: "22222222-2222-3333-4444-555555555521",
                phys_token: "PrismMaterial-018",
                body_name: "Plate",
                visual_guid: "11111111-2222-3333-4444-555555555521",
            }],
            &protein,
        );
        let result = crate::test_support::native_fixture::decode_full(&archive);
        assert_binds_nothing(&result);
        let losses = &result.report().losses;
        assert_eq!(unread_losses(losses), unread, "{pairs:?} {losses:#?}");
        assert_eq!(owner_losses(&result), unresolved, "{pairs:?} {losses:#?}");
    }
}

/// The presentation reader does not read the first physical-material token, so
/// no material envelope joins that owner.
#[test]
fn an_owner_without_a_read_envelope_in_two_snapshot_pairs_is_unresolved() {
    let decode = |pairs: &[(u64, u64)], phys_token| {
        crate::test_support::native_fixture::decode_full(&synthetic_rgba_f3d_with_maps(
            &RgbaBodyMaps {
                modern: None,
                snapshot: Some(pairs),
                edited_base_feature: None,
                hidden: None,
            },
            &[RgbaOwnerSpec {
                entity: 985,
                rgba: [0.2, 0.4, 0.6, 1.0],
                phys_guid: "22222222-2222-3333-4444-555555555521",
                phys_token,
                body_name: "Plate",
                visual_guid: "11111111-2222-3333-4444-555555555521",
            }],
            &synthetic_rgba_protein_zip(&[], &[]),
        ))
    };
    let single = decode(&[(42, 985)], "Material-018");
    assert!(f3d_native(single.ir())
        .design_material_assignments
        .is_empty());
    assert_eq!(owner_losses(&single), 0);
    for phys_token in ["Material-018", "PrismMaterial-018"] {
        assert_eq!(
            owner_losses(&decode(&[(42, 985), (43, 985)], phys_token)),
            1,
            "{phys_token}"
        );
    }
}

/// Two appearance records have the visual token of the owner when the case of
/// its letters is left out.
#[test]
fn of_two_records_that_differ_in_case_the_token_selects_the_one_of_its_case() {
    let lower = "aaaaaaaa-2222-3333-4444-555555555541";
    let upper = "AAAAAAAA-2222-3333-4444-555555555541";
    let mixed = "AAAAaaaa-2222-3333-4444-555555555541";
    let protein = synthetic_rgba_protein_zip(
        &[
            (lower, "Steel Satin", [0.2, 0.4, 0.6, 1.0]),
            (upper, "Aluminum Blue", [0.8, 0.3, 0.1, 1.0]),
        ],
        &[],
    );
    for (visual, selected) in [
        (lower, Some("Steel Satin")),
        (upper, Some("Aluminum Blue")),
        (mixed, None),
    ] {
        let archive = synthetic_rgba_f3d_with_maps(
            &RgbaBodyMaps {
                modern: None,
                snapshot: Some(&[(42, 985)]),
                edited_base_feature: None,
                hidden: None,
            },
            &[RgbaOwnerSpec {
                entity: 985,
                rgba: [0.2, 0.4, 0.6, 1.0],
                phys_guid: "22222222-2222-3333-4444-555555555541",
                phys_token: "PrismMaterial-018",
                body_name: "Plate",
                visual_guid: visual,
            }],
            &protein,
        );
        let result = crate::test_support::native_fixture::decode_full(&archive);
        let model = &result.ir().model;
        let shown = model.appearance_bindings.first().map(|binding| {
            model
                .appearances
                .iter()
                .find(|appearance| appearance.id == binding.appearance)
                .and_then(|appearance| appearance.name.as_deref())
                .unwrap()
        });
        assert_eq!(shown, selected, "{visual}");
        assert_eq!(
            unread_losses(&result.report().losses),
            usize::from(selected.is_none()),
            "{visual}"
        );
    }
}

fn unread_losses(losses: &[cadmpeg_ir::report::loss::LossNote]) -> usize {
    losses
        .iter()
        .filter(|loss| loss.code == F3dLossCode::BodyAppearanceUnread.kind())
        .count()
}

#[test]
fn a_preset_of_two_records_with_different_content_selects_neither() {
    let materials = materials_with_a_preset_of_two_records([0.8, 0.3, 0.1, 1.0], &[(42, 985)]);
    assert_eq!(materials.bindings.len(), 1);
    let bound = bound_appearance(&materials);
    assert_eq!(bound.visual_guid.as_deref(), Some(PRESET_VISUAL));
    assert_eq!(bound.base_color, None);
    assert_eq!(unread_losses(&materials.losses), 1);
}

#[test]
fn a_preset_of_two_equal_records_selects_the_first() {
    let materials = materials_with_a_preset_of_two_records([0.2, 0.4, 0.6, 1.0], &[(42, 985)]);
    assert_eq!(materials.bindings.len(), 1);
    assert!(bound_appearance(&materials).base_color.is_some());
    assert_eq!(unread_losses(&materials.losses), 0);
}

#[test]
fn an_ambiguous_preset_of_an_owner_without_a_body_charges_no_unread_appearance() {
    let materials = materials_with_a_preset_of_two_records([0.8, 0.3, 0.1, 1.0], &[(44, 985)]);
    assert!(materials.bindings.is_empty());
    assert_eq!(unread_losses(&materials.losses), 0);
}

#[test]
fn a_face_entry_with_an_ambiguous_preset_and_no_colour_charges_the_unread_appearance() {
    let red = cadmpeg_ir::topology::Color::new(1.0, 0.0, 0.0, 1.0);
    for (color, unread) in [(None, 1), (red, 0)] {
        let face = crate::materials::FaceAppearanceAssignment {
            face_guid: "33333333-2222-3333-4444-555555555531".to_owned(),
            visual_guid: PRESET_VISUAL.to_owned().try_into().unwrap(),
            color,
        };
        let materials =
            materials_with_a_preset_and_faces([0.8, 0.3, 0.1, 1.0], &[(44, 985)], &[face]);
        assert!(materials.bindings.is_empty());
        assert_eq!(unread_losses(&materials.losses), unread);
    }
}

const PRESET_VISUAL: &str = "11111111-2222-3333-4444-555555555531";

fn bound_appearance(
    materials: &crate::materials::DecodedMaterials,
) -> &cadmpeg_ir::appearance::Appearance {
    materials
        .appearances
        .iter()
        .find(|appearance| appearance.id == materials.bindings[0].appearance)
        .unwrap()
}

/// The materials of one owner whose visual token has no record and whose
/// preset name two records have, the second with the colour `second`.
fn materials_with_a_preset_of_two_records(
    second: [f64; 4],
    pairs: &[(u64, u64)],
) -> crate::materials::DecodedMaterials {
    materials_with_a_preset_and_faces(second, pairs, &[])
}

fn materials_with_a_preset_and_faces(
    second: [f64; 4],
    pairs: &[(u64, u64)],
    faces: &[crate::materials::FaceAppearanceAssignment],
) -> crate::materials::DecodedMaterials {
    let visual = PRESET_VISUAL;
    let protein = synthetic_rgba_protein_zip(
        &[
            (
                "11111111-2222-3333-4444-555555555532",
                "Prism-018",
                [0.2, 0.4, 0.6, 1.0],
            ),
            ("11111111-2222-3333-4444-555555555533", "Prism-018", second),
        ],
        &[],
    );
    let archive = synthetic_rgba_f3d_with_maps(
        &RgbaBodyMaps {
            modern: None,
            snapshot: Some(pairs),
            edited_base_feature: None,
            hidden: None,
        },
        &[RgbaOwnerSpec {
            entity: 985,
            rgba: [0.2, 0.4, 0.6, 1.0],
            phys_guid: "22222222-2222-3333-4444-555555555531",
            phys_token: "PrismMaterial-018",
            body_name: "Plate",
            visual_guid: visual,
        }],
        &protein,
    );
    let decoded = crate::test_support::native_fixture::decode_full(&archive);
    let bindings = f3d_native(decoded.ir()).design_body_bindings.clone();
    with_scan(&archive, |scan| {
        let ctx = cadmpeg_core::decode::test_support::service_decode_context();
        let mut assets = crate::materials::decode_assets(&ctx, scan).unwrap();
        assets.face_assignments.extend_from_slice(faces);
        let mut assignments = assets.design_assignments().unwrap();
        assert_eq!(assignments.len(), 1);
        assignments[0].visual_preset = Some(crate::records::identity::RecordedValue {
            value: "Prism-018".to_owned(),
            offset: 0,
        });
        crate::materials::bind_with_body_bindings(&ctx, scan, assets, &assignments, &bindings)
            .unwrap()
    })
}

type Decoded = cadmpeg_ir::codec::DecodeResult;

fn owner_losses(result: &Decoded) -> usize {
    result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == F3dLossCode::BodyPresentationOwnerUnresolved.kind())
        .count()
}

fn assert_binds_nothing(result: &Decoded) {
    let model = &result.ir().model;
    assert!(model.appearance_bindings.is_empty());
    assert!(model.physical_materials.is_empty());
    assert!(model.mass_properties.is_empty());
    assert!(result
        .ir()
        .geometry
        .bodies
        .iter()
        .all(|body| body.name.is_none()));
}

/// Decode the design of [`one_rgba_owner_archive`].
fn decode_one_rgba_owner(maps: &RgbaBodyMaps<'_>) -> Decoded {
    crate::test_support::native_fixture::decode_full(&one_rgba_owner_archive(maps))
}

/// A design whose one presentation owner has the entity suffix 985.
fn one_rgba_owner_archive(maps: &RgbaBodyMaps<'_>) -> Vec<u8> {
    let vis = "11111111-2222-3333-4444-555555555521";
    let phys = "22222222-2222-3333-4444-555555555521";
    let aspect = "33333333-2222-3333-4444-555555555521";
    let protein = synthetic_rgba_protein_zip(
        &[(vis, "Steel Satin", [0.2, 0.4, 0.6, 1.0])],
        &[(phys, "PrismMaterial-018", "Tool Steel", aspect, 7850.0)],
    );
    synthetic_rgba_f3d_with_maps(
        maps,
        &[RgbaOwnerSpec {
            entity: 985,
            rgba: [0.2, 0.4, 0.6, 1.0],
            phys_guid: phys,
            phys_token: "PrismMaterial-018",
            body_name: "Plate",
            visual_guid: vis,
        }],
        &protein,
    )
}

#[test]
fn rgba_body_presentation_owner_unresolved_charges_loss_and_binds_nothing() {
    let vis = "11111111-2222-3333-4444-555555555511";
    let phys = "22222222-2222-3333-4444-555555555511";
    let aspect = "33333333-2222-3333-4444-555555555511";
    let protein = synthetic_rgba_protein_zip(
        &[(vis, "Steel Satin", [0.2, 0.4, 0.6, 1.0])],
        &[(phys, "PrismMaterial-018", "Tool Steel", aspect, 7850.0)],
    );

    // Case 1: owner has a BodyMap entry pointing to missing ASM body key 999
    // (native assignment is kept, nothing is bound, and loss is charged).
    let f3d_missing_body = synthetic_rgba_f3d(
        &[(999, 985)],
        &[RgbaOwnerSpec {
            entity: 985,
            rgba: [0.2, 0.4, 0.6, 1.0],
            phys_guid: phys,
            phys_token: "PrismMaterial-018",
            body_name: "GhostPlate",
            visual_guid: vis,
        }],
        &protein,
    );
    let result = crate::test_support::native_fixture::decode_full_with_options(
        &f3d_missing_body,
        &DecodeOptions::default(),
    )
    .expect("decode unresolved RGBA owner archive");
    assert!(result.ir().model.appearance_bindings.is_empty());
    assert!(result.ir().model.physical_materials.is_empty());
    assert!(result.ir().model.mass_properties.is_empty());
    assert!(result
        .ir()
        .geometry
        .bodies
        .iter()
        .all(|body| body.name.is_none()));
    assert_eq!(f3d_native(result.ir()).design_material_assignments.len(), 1);
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == F3dLossCode::BodyPresentationOwnerUnresolved.kind()));

    // Case 2: owner has no BodyMap entry at all.
    let f3d_no_map = synthetic_rgba_f3d(
        &[],
        &[RgbaOwnerSpec {
            entity: 985,
            rgba: [0.2, 0.4, 0.6, 1.0],
            phys_guid: phys,
            phys_token: "PrismMaterial-018",
            body_name: "GhostPlate",
            visual_guid: vis,
        }],
        &protein,
    );
    let result_no_map = crate::test_support::native_fixture::decode_full(&f3d_no_map);
    assert!(result_no_map.ir().model.appearance_bindings.is_empty());
    assert!(result_no_map.ir().model.physical_materials.is_empty());
    assert!(result_no_map.ir().model.mass_properties.is_empty());
    assert!(result_no_map
        .ir()
        .geometry
        .bodies
        .iter()
        .all(|body| body.name.is_none()));
    assert!(result_no_map
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == F3dLossCode::BodyPresentationOwnerUnresolved.kind()));
}
