// SPDX-License-Identifier: Apache-2.0
//! Archives whose body-presentation owners lead with an RGBA colour.

use std::io::{Cursor, Write};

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

pub(crate) fn synthetic_rgba_protein_zip(
    appearances: &[(&str, &str, [f64; 4])],
    materials: &[(&str, &str, &str, &str, f64)],
) -> Vec<u8> {
    let stored = cadmpeg_container::member_options(zip::CompressionMethod::Stored);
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

pub(crate) struct RgbaOwnerSpec<'a> {
    pub(crate) entity: u64,
    pub(crate) rgba: [f32; 4],
    pub(crate) phys_guid: &'a str,
    pub(crate) phys_token: &'a str,
    pub(crate) body_name: &'a str,
    pub(crate) visual_guid: &'a str,
}

/// The body maps of a synthetic Design stream. Each map that is present names
/// its own two-body blob, except the modern map of an edited Base Feature: it
/// has no pairs and names none.
pub(crate) struct RgbaBodyMaps<'a> {
    pub(crate) modern: Option<&'a [(u64, u64)]>,
    pub(crate) snapshot: Option<&'a [(u64, u64)]>,
    /// The bodies of a Base Feature that stores the result-run flag `1`.
    pub(crate) edited_base_feature: Option<[u32; 2]>,
    /// A body with a hidden browser node, and the bodies that the one Body
    /// container of the stream lists.
    pub(crate) hidden: Option<(u64, &'a [u64])>,
}

pub(crate) fn synthetic_rgba_f3d(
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

pub(crate) fn synthetic_rgba_f3d_with_maps(
    maps: &RgbaBodyMaps<'_>,
    owners: &[RgbaOwnerSpec<'_>],
    protein_zip: &[u8],
) -> Vec<u8> {
    let version = cadmpeg_f3d_native::records::presentation::BODY_PRESENTATION_TYPE_VERSION;
    synthetic_rgba_f3d_with_owner_version(version, maps, owners, protein_zip)
}

pub(crate) fn synthetic_rgba_f3d_with_owner_version(
    owner_version: u32,
    maps: &RgbaBodyMaps<'_>,
    owners: &[RgbaOwnerSpec<'_>],
    protein_zip: &[u8],
) -> Vec<u8> {
    synthetic_rgba_f3d_with_owner_members(owner_version, &[], maps, owners, protein_zip)
}

/// Each owner record stores `members` after its entity header.
pub(crate) fn synthetic_rgba_f3d_with_owner_members(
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
    use crate::test_support::{indexed_header, lp_utf16, push_reference_u64};
    use cadmpeg_f3d_native::records::entity_header::DESIGN_MODULE_BODY;
    use cadmpeg_f3d_native::records::presentation::{
        APPEARANCE_LIBRARY_ID, BODY_PRESENTATION_BASE_TYPE_GUID, BODY_PRESENTATION_TYPE_GUID,
        BODY_SCENE_NODE_TYPE_GUID, BODY_SCENE_NODE_TYPE_VERSION, BREP_CONTAINER_TYPE_GUID,
        BREP_CONTAINER_TYPE_VERSION, PHYSICAL_MATERIAL_LIBRARY_ID,
    };
    use cadmpeg_test_support::bytes::push_lp;

    let mut bulk = Vec::new();
    let mut records = Vec::new();
    let mut modern_entities = Vec::new();
    let mut snapshot_entities = Vec::new();
    let mut snapshot_lists = Vec::new();
    let mut blobs = Vec::new();
    if let Some(pairs) = maps.modern {
        let blob = if maps.edited_base_feature.is_some() {
            ""
        } else {
            blobs.push("BREP.synthetic.smbh");
            "BREP.synthetic.smbh"
        };
        modern_entities.push(899_u64);
        records.push((899_u64, u64::try_from(bulk.len()).unwrap()));
        push_lp(&mut bulk, "257");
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
        push_lp(&mut bulk, "260");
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
        push_lp(&mut bulk, "256");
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
                push_lp(&mut bulk, "256");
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
            .chain([(
                40,
                cadmpeg_f3d_native::records::body_ownership::COMPONENT_GUID,
            )])
        {
            bulk.push(1);
            bulk.extend_from_slice(&target.to_le_bytes());
            push_lp(&mut bulk, guid);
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
                cadmpeg_f3d_native::records::presentation::BROWSER_NODE_TYPE_GUID,
                cadmpeg_f3d_native::records::presentation::BROWSER_NODE_BASE_TYPE_GUID,
                cadmpeg_f3d_native::records::presentation::BROWSER_NODE_TYPE_VERSION,
                "Fusion",
                &node_entities,
            ),
            (
                cadmpeg_f3d_native::records::body_ownership::COMPONENT_GUID,
                cadmpeg_f3d_native::records::body_ownership::CONTAINER_BASE_GUID,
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

    let stored = cadmpeg_container::member_options(zip::CompressionMethod::Stored);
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
