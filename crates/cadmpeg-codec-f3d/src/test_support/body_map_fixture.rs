// SPDX-License-Identifier: Apache-2.0
//! Archives whose Design body map classifies several model BREP blobs.
//!
//! Each body-map carrier names one `.smbh` blob and pairs a body selector with
//! a Design entity suffix. When the carriers classify every BREP entry exactly
//! once, every named blob contributes model bodies.

use std::io::{Cursor, Write};

use zip::CompressionMethod;

use super::manifest_fixture::write_synthetic_manifests;
use super::streams_fixture::design_metastream_with_records;
use crate::design::body::{
    BODY_MAP_CARRIER_BASE_TYPE_GUID, BODY_MAP_CARRIER_TYPE_GUID, BODY_MAP_CARRIER_TYPE_VERSION,
    GENERATED_BODY_MAP_ZERO_PREFIX_LEN,
};
use crate::records::entity_header::DESIGN_MODULE_BODY;
use crate::test_support::lp_utf16;

/// One model blob: its archive basename, its bytes, and the selector of the
/// body the Design body map binds.
pub(crate) struct ModelBlob<'a> {
    pub(crate) basename: &'a str,
    pub(crate) smbh: &'a [u8],
    pub(crate) selector: u64,
}

const FIRST_CARRIER: u32 = 899;
const FIRST_ENTITY_SUFFIX: u64 = 985;

/// A Design stream of body-map carriers, one per blob, and its `MetaStream`.
/// The carrier type is the `MetaStream`'s first type, so its class tag is 256.
/// `zero_pair_basename` adds a first carrier with zero pairs that names that
/// basename.
fn body_map_design(
    blobs: &[ModelBlob<'_>],
    zero_pair_basename: Option<&str>,
) -> (Vec<u8>, Vec<u8>) {
    let mut bulk = Vec::new();
    let mut records = Vec::new();
    let mut carriers = Vec::new();
    if let Some(basename) = zero_pair_basename {
        let carrier = FIRST_CARRIER - 1;
        records.push((u64::from(carrier), 0));
        carriers.push(u64::from(carrier));
        bulk.extend_from_slice(&3_u32.to_le_bytes());
        bulk.extend_from_slice(b"256");
        bulk.extend_from_slice(&carrier.to_le_bytes());
        bulk.extend_from_slice(&[0; GENERATED_BODY_MAP_ZERO_PREFIX_LEN]);
        bulk.extend_from_slice(&0_u32.to_le_bytes());
        bulk.extend_from_slice(&1793_u64.to_le_bytes());
        bulk.extend_from_slice(&0_u32.to_le_bytes());
        lp_utf16(&mut bulk, basename);
    }
    for ((carrier, suffix), blob) in (FIRST_CARRIER..).zip(FIRST_ENTITY_SUFFIX..).zip(blobs) {
        records.push((u64::from(carrier), u64::try_from(bulk.len()).unwrap()));
        carriers.push(u64::from(carrier));
        bulk.extend_from_slice(&3_u32.to_le_bytes());
        bulk.extend_from_slice(b"256");
        bulk.extend_from_slice(&carrier.to_le_bytes());
        bulk.extend_from_slice(&[0; GENERATED_BODY_MAP_ZERO_PREFIX_LEN]);
        bulk.extend_from_slice(&1_u32.to_le_bytes());
        bulk.extend_from_slice(&blob.selector.to_le_bytes());
        bulk.extend_from_slice(&suffix.to_le_bytes());
        bulk.extend_from_slice(&1793_u64.to_le_bytes());
        bulk.extend_from_slice(&0_u32.to_le_bytes());
        lp_utf16(&mut bulk, blob.basename);
    }
    let types: [(&str, &str, u32, &str, &[u64]); 1] = [(
        BODY_MAP_CARRIER_TYPE_GUID,
        BODY_MAP_CARRIER_BASE_TYPE_GUID,
        BODY_MAP_CARRIER_TYPE_VERSION,
        DESIGN_MODULE_BODY,
        &carriers,
    )];
    let meta = design_metastream_with_records(&types, &records);
    (bulk, meta)
}

/// An archive of `blobs`, each a model BREP that one Design body-map carrier
/// classifies.
pub(crate) fn f3d_with_model_breps(blobs: &[ModelBlob<'_>]) -> Vec<u8> {
    let (bulk, meta) = body_map_design(blobs, None);
    let breps: Vec<_> = blobs
        .iter()
        .map(|blob| (blob.basename, blob.smbh))
        .collect();
    f3d_with_breps_and_design(&breps, &bulk, &meta)
}

/// [`f3d_with_model_breps`] with one more body-map carrier that stores zero
/// pairs and names `basename`. `extra_breps` are archive entries beside the
/// model blobs.
pub(crate) fn f3d_with_model_breps_and_zero_pair_carrier(
    blobs: &[ModelBlob<'_>],
    basename: &str,
    extra_breps: &[(&str, &[u8])],
) -> Vec<u8> {
    let (bulk, meta) = body_map_design(blobs, Some(basename));
    let mut breps: Vec<_> = blobs
        .iter()
        .map(|blob| (blob.basename, blob.smbh))
        .collect();
    breps.extend_from_slice(extra_breps);
    f3d_with_breps_and_design(&breps, &bulk, &meta)
}

/// An archive of `(basename, smbh)` BREP blobs and one Design segment.
pub(crate) fn f3d_with_breps_and_design(
    breps: &[(&str, &[u8])],
    bulk: &[u8],
    meta: &[u8],
) -> Vec<u8> {
    f3d_with_breps_design_and_assets(breps, bulk, meta, &[])
}

/// [`f3d_with_breps_and_design`] with `(name, payload)` asset entries ahead
/// of the BREP blobs.
pub(crate) fn f3d_with_breps_design_and_assets(
    breps: &[(&str, &[u8])],
    bulk: &[u8],
    meta: &[u8],
    assets: &[(&str, &[u8])],
) -> Vec<u8> {
    let stored = cadmpeg_container::member_options(CompressionMethod::Stored);
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    write_synthetic_manifests(&mut zip, stored);
    for (name, payload) in assets {
        zip.start_file(*name, stored).unwrap();
        zip.write_all(payload).unwrap();
    }
    for (basename, smbh) in breps {
        zip.start_file(
            format!("FusionAssetName[Active]/Breps.BlobParts/{basename}"),
            stored,
        )
        .unwrap();
        zip.write_all(smbh).unwrap();
    }
    zip.start_file("FusionAssetName[Active]/Design1/BulkStream.dat", stored)
        .unwrap();
    zip.write_all(bulk).unwrap();
    zip.start_file("FusionAssetName[Active]/Design1/MetaStream.dat", stored)
        .unwrap();
    zip.write_all(meta).unwrap();
    zip.finish().unwrap().into_inner()
}

/// An empty modern model map and a named, zero-pair snapshot map.
pub(crate) fn f3d_with_empty_model_maps(snapshot: &[u8], targets: &[(&str, &str)]) -> Vec<u8> {
    empty_model_maps_archive(snapshot, targets, None)
}

/// The archive of [`f3d_with_empty_model_maps`] whose Design stream also holds
/// one parameter scope of a native feature name, with an owned parameter, its
/// owner and its companion, and nothing else.
pub(crate) fn f3d_with_empty_model_maps_and_parameters(
    snapshot: &[u8],
    targets: &[(&str, &str)],
) -> Vec<u8> {
    empty_model_maps_archive(snapshot, targets, Some(&[1, 1, 0]))
}

/// [`f3d_with_empty_model_maps_and_parameters`] whose parameter owner sets the
/// final byte of its compact trailer.
pub(crate) fn f3d_with_a_flagged_parameter_owner(snapshot: &[u8]) -> Vec<u8> {
    empty_model_maps_archive(snapshot, &[], Some(&[0, 1]))
}

/// `owner_trailer` holds the bytes between the scope and companion references
/// of the owner of the one parameter, or is `None` for no parameter.
fn empty_model_maps_archive(
    snapshot: &[u8],
    targets: &[(&str, &str)],
    owner_trailer: Option<&[u8]>,
) -> Vec<u8> {
    let mut bulk = Vec::new();
    bulk.extend_from_slice(&3_u32.to_le_bytes());
    bulk.extend_from_slice(b"256");
    bulk.extend_from_slice(&10_u32.to_le_bytes());
    bulk.extend_from_slice(&[0; GENERATED_BODY_MAP_ZERO_PREFIX_LEN]);
    bulk.extend_from_slice(&0_u32.to_le_bytes());
    bulk.extend_from_slice(&12_u64.to_le_bytes());
    bulk.extend_from_slice(&0_u32.to_le_bytes());
    lp_utf16(&mut bulk, "");
    let snapshot_offset = u64::try_from(bulk.len()).unwrap();
    bulk.extend_from_slice(&3_u32.to_le_bytes());
    bulk.extend_from_slice(b"257");
    bulk.extend_from_slice(&20_u64.to_le_bytes());
    bulk.extend_from_slice(&[0; 6]);
    bulk.extend(super::local_reference(21));
    bulk.extend_from_slice(&0_u32.to_le_bytes());
    bulk.extend(super::local_reference(22));
    bulk.push(0);
    lp_utf16(&mut bulk, "BREP.snapshot.smb");
    let mut types: Vec<(&str, &str, u32, &str, &[u64])> = vec![
        (
            BODY_MAP_CARRIER_TYPE_GUID,
            BODY_MAP_CARRIER_BASE_TYPE_GUID,
            BODY_MAP_CARRIER_TYPE_VERSION,
            DESIGN_MODULE_BODY,
            &[10],
        ),
        (
            "40DCC3F41D-E94F-B3B1-3E95-9B6ABE572C",
            BODY_MAP_CARRIER_BASE_TYPE_GUID,
            0,
            DESIGN_MODULE_BODY,
            &[20],
        ),
        (
            "E55D0457-898F-4A8E-B1A5-C85BDBA8794F",
            "",
            0,
            DESIGN_MODULE_BODY,
            &[21],
        ),
        (
            crate::records::presentation::BREP_CONTAINER_TYPE_GUID,
            "",
            0,
            DESIGN_MODULE_BODY,
            &[22],
        ),
    ];
    let mut records = vec![(10, 0), (20, snapshot_offset)];
    if let Some(owner_trailer) = owner_trailer {
        // Type-table rows 4 to 7 give the class tags 260 to 263.
        let scope_record = 1_100_u32;
        super::streams_fixture::append_parameter_scope(
            &mut bulk,
            &mut records,
            b"260",
            scope_record,
            1200,
            "Parameter Group",
        );
        super::streams_fixture::append_owner(
            &mut bulk,
            &mut records,
            b"261",
            [1200, 1201, 1202],
            scope_record,
            0,
        );
        let trailer = usize::try_from(records.last().unwrap().1).unwrap() + 78;
        bulk.splice(trailer..trailer + 3, owner_trailer.iter().copied());
        super::streams_fixture::append_parameter(
            &mut bulk,
            &mut records,
            b"262",
            1200,
            1201,
            "d1",
            "Linear Dimension-1",
        );
        super::streams_fixture::append_companion(&mut bulk, &mut records, b"263", 1200, 1202);
        let base = "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee";
        types.push((
            "00000000-0000-0000-0000-000000001100",
            base,
            1,
            crate::records::entity_header::DESIGN_MODULE_FUSION,
            &[1100],
        ));
        types.push((
            "D91D429C-1BB5-4640-B49F-69AF14F463E9",
            base,
            1,
            "Dimension",
            &[1200],
        ));
        types.push((
            "00000000-0000-0000-0000-000000001201",
            base,
            1,
            "Dimension",
            &[1201],
        ));
        types.push((
            "00000000-0000-0000-0000-000000001202",
            base,
            1,
            "Dimension",
            &[1202],
        ));
    }
    let meta = design_metastream_with_records(&types, &records);
    let bytes = f3d_with_breps_and_design(&[("BREP.snapshot.smb", snapshot)], &bulk, &meta);
    let mut zip = zip::ZipWriter::new_append(Cursor::new(bytes)).unwrap();
    let stored = cadmpeg_container::member_options(CompressionMethod::Stored);
    zip.start_file("RedirectionsStream.dat", stored).unwrap();
    zip.write_all(super::assembly_fixture::redirections_json("root.f3d", targets).as_bytes())
        .unwrap();
    zip.finish().unwrap().into_inner()
}

/// A body binding of `entity_suffix` that resolved to `body`.
pub(crate) fn resolved_body_binding(
    stream: &str,
    asm_key_offset: u64,
    entity_suffix: u64,
    blob_name: &str,
    body: &str,
) -> crate::records::bodies::DesignBodyBinding {
    crate::records::bodies::DesignBodyBinding::try_from(
        crate::records::bodies::DesignBodyBindingWire {
            component_owner: None,
            component_owner_unresolved: false,
            history_only: false,
            selector_ordinal: false,
            consumers: Vec::new(),
            id: crate::ids::native_design_body_binding_id(stream, asm_key_offset),
            stream: stream.into(),
            pair_count: 1,
            pair_ordinal: 0,
            asm_body_key: 7,
            asm_body_key_offset: asm_key_offset,
            entity_suffix,
            entity_suffix_offset: asm_key_offset + 8,
            blob_name: blob_name.into(),
            blob_name_offset: asm_key_offset + 32,
            body: Some(cadmpeg_ir::ids::BodyId::mint(body).expect("identity grammar")),
        },
    )
    .unwrap()
}
