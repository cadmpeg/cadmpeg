// SPDX-License-Identifier: Apache-2.0
//! Synthetic Design streams with local component definitions, with and
//! without their occurrence placement records.

use cadmpeg_core::decode::u64_from_index;

use crate::test_support::component_body_fixture::{append_body_owners, body_type, container_type};
use crate::test_support::streams_fixture::design_metastream_with_records;
use crate::test_support::{indexed_header, lp_ascii, lp_utf16, push_reference_u64};

pub(crate) fn nested_local_component_design(body_owners: &[u64]) -> (Vec<u8>, Vec<u8>) {
    nested_local_component_design_with(body_owners, &[], &[])
}

/// The carrier of the body map of a component design.
#[derive(Clone, Copy, Debug)]
pub(crate) enum BodyMapForm {
    Modern,
    Snapshot,
}

impl BodyMapForm {
    /// The basename of the BREP blob that the body map names.
    pub(crate) fn blob_name(self) -> &'static str {
        match self {
            Self::Modern => "BREP.module.smbh",
            Self::Snapshot => "BREP.module.smb",
        }
    }
}

/// The body-presentation record of a component design, and its body map.
#[derive(Clone, Copy)]
pub(crate) struct ComponentBody<'a> {
    pub(crate) map: BodyMapForm,
    /// The version of the record type.
    pub(crate) version: u32,
    /// The bytes after the indexed header of the record.
    pub(crate) payload: &'a [u8],
}

pub(crate) struct ExtraRecord {
    pub(crate) type_guid: &'static str,
    pub(crate) version: u32,
    pub(crate) module: &'static str,
    pub(crate) entity: u32,
    pub(crate) payload: Vec<u8>,
}

pub(crate) fn nested_local_component_design_with(
    body_owners: &[u64],
    body_payload: &[u8],
    extra: &[ExtraRecord],
) -> (Vec<u8>, Vec<u8>) {
    let body = ComponentBody {
        map: BodyMapForm::Modern,
        version: body_type().2,
        payload: body_payload,
    };
    nested_local_component_design_with_body(body_owners, body, extra)
}

pub(crate) fn nested_local_component_design_with_body(
    body_owners: &[u64],
    body: ComponentBody<'_>,
    extra: &[ExtraRecord],
) -> (Vec<u8>, Vec<u8>) {
    component_design(body_owners, true, body, extra)
}

fn component_design(
    body_owners: &[u64],
    placements: bool,
    ComponentBody {
        map,
        version,
        payload: body_payload,
    }: ComponentBody<'_>,
    extra: &[ExtraRecord],
) -> (Vec<u8>, Vec<u8>) {
    let mut body_row = body_type();
    body_row.2 = version;
    let mut bulk = Vec::new();
    let mut records = Vec::new();
    for (record, root, context) in [
        (100, 101_u64, "00000000-0000-4000-8000-000000000100"),
        (200, 201, "00000000-0000-4000-8000-000000000200"),
        (300, 301, "00000000-0000-4000-8000-000000000300"),
    ] {
        records.push((u64::from(record), u64_from_index(bulk.len())));
        indexed_header(&mut bulk, *b"256", record);
        bulk.push(1);
        bulk.extend_from_slice(&root.to_le_bytes());
        bulk.extend_from_slice(&[0; 2]);
        lp_utf16(&mut bulk, context);
    }
    let placement_records: Vec<u64> = if placements {
        (400..=404).collect()
    } else {
        Vec::new()
    };
    if placements {
        records.push((400, u64_from_index(bulk.len())));
        indexed_header(&mut bulk, *b"257", 400);
        bulk.extend_from_slice(&0_u32.to_le_bytes());
        lp_ascii(&mut bulk, "rootInstance");
        bulk.push(1);
        bulk.extend_from_slice(&1_u32.to_le_bytes());
        bulk.push(1);
        bulk.extend_from_slice(&100_u64.to_le_bytes());
        bulk.extend_from_slice(&[0; 7]);
        let parent = [
            [0.0, -1.0, 0.0, 3.0],
            [1.0, 0.0, 0.0, 4.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ];
        let translated = [
            [1.0, 0.0, 0.0, 1.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ];
        for (record, definition, owner, ordinal, transform) in [
            (401, 200_u64, 101_u64, 1_u32, Some(parent)),
            (402, 300, 201, 1, None),
            (403, 300, 201, 2, Some(translated)),
            (404, 200, 101, 2, Some(parent)),
        ] {
            records.push((u64::from(record), u64_from_index(bulk.len())));
            indexed_header(&mut bulk, *b"257", record);
            bulk.extend_from_slice(&[0; 8]);
            bulk.push(1);
            bulk.extend_from_slice(&1_u32.to_le_bytes());
            bulk.push(1);
            bulk.extend_from_slice(&definition.to_le_bytes());
            bulk.extend_from_slice(&[0; 2]);
            bulk.extend_from_slice(&0_u32.to_le_bytes());
            bulk.push(1);
            bulk.extend_from_slice(&1_u32.to_le_bytes());
            lp_ascii(&mut bulk, "SelfGated");
            lp_ascii(&mut bulk, "IntrinsicMetaTypebool");
            bulk.push(0);
            bulk.extend_from_slice(&[0; 2]);
            bulk.extend_from_slice(&ordinal.to_le_bytes());
            lp_utf16(&mut bulk, "00000000-0000-4000-8000-000000000999");
            lp_utf16(&mut bulk, &format!("00000000-0000-4000-8001-{record:012}"));
            bulk.push(1);
            bulk.extend_from_slice(&500_u64.to_le_bytes());
            bulk.extend_from_slice(&[0, 1, 1, 0, 0, 0, 0]);
            bulk.push(1);
            bulk.extend_from_slice(&definition.to_le_bytes());
            bulk.extend_from_slice(&[0; 2]);
            bulk.push(u8::from(transform.is_none()));
            if let Some(transform) = transform {
                for value in transform.into_iter().flatten() {
                    bulk.extend_from_slice(&f64::to_le_bytes(value));
                }
            }
            bulk.extend_from_slice(&[0; 9]);
            bulk.push(1);
            bulk.extend_from_slice(&owner.to_le_bytes());
            bulk.extend_from_slice(&[0; 2]);
        }
    }
    let carrier_entity = match map {
        BodyMapForm::Modern => 500_u64,
        BodyMapForm::Snapshot => 498,
    };
    records.push((carrier_entity, u64_from_index(bulk.len())));
    match map {
        BodyMapForm::Modern => {
            indexed_header(&mut bulk, *b"258", 500);
            bulk.extend_from_slice(&[0; crate::design::body::GENERATED_BODY_MAP_ZERO_PREFIX_LEN]);
        }
        BodyMapForm::Snapshot => {
            lp_ascii(&mut bulk, "258");
            bulk.extend_from_slice(&carrier_entity.to_le_bytes());
            bulk.extend_from_slice(&[0; 6]);
            push_reference_u64(&mut bulk, carrier_entity + 1);
        }
    }
    bulk.extend_from_slice(&1_u32.to_le_bytes());
    bulk.extend_from_slice(&42_u64.to_le_bytes());
    bulk.extend_from_slice(&350_u64.to_le_bytes());
    match map {
        BodyMapForm::Modern => {
            bulk.extend_from_slice(&1793_u64.to_le_bytes());
            bulk.extend_from_slice(&0_u32.to_le_bytes());
        }
        BodyMapForm::Snapshot => {
            push_reference_u64(&mut bulk, 501);
            bulk.push(0);
        }
    }
    lp_utf16(&mut bulk, map.blob_name());
    let body_start = bulk.len();
    let mut body_header = Vec::new();
    indexed_header(&mut body_header, *b"261", 350);
    let containers = append_body_owners(&mut bulk, &mut records, body_owners);
    let body_end = body_start + body_header.len();
    bulk.splice(body_end..body_end, body_payload.iter().copied());
    for (_, offset) in &mut records {
        if *offset >= u64_from_index(body_end) {
            *offset += u64_from_index(body_payload.len());
        }
    }
    let entities = extra
        .iter()
        .map(|record| [u64::from(record.entity)])
        .collect::<Vec<_>>();
    let carriers = [carrier_entity];
    // The list entity of a snapshot map follows its carrier.
    let lists = [carrier_entity + 1];
    let (carrier, carrier_version) = match map {
        BodyMapForm::Modern => (
            crate::design::body::BODY_MAP_CARRIER_TYPE_GUID,
            crate::design::body::BODY_MAP_CARRIER_TYPE_VERSION,
        ),
        BodyMapForm::Snapshot => (crate::design::body::SNAPSHOT_BODY_MAP_CARRIER_TYPE_GUID, 1),
    };
    let mut types: Vec<(&str, &str, u32, &str, &[u64])> = vec![
        (
            cadmpeg_f3d_native::records::body_ownership::COMPONENT_GUID,
            "",
            2,
            "Component",
            &[100, 200, 300],
        ),
        (
            cadmpeg_f3d_native::records::feature::assembly_features::OCCURRENCE_PLACEMENT_TYPE_GUID,
            "",
            2,
            "Component",
            &placement_records,
        ),
        (
            carrier,
            crate::design::body::BODY_MAP_CARRIER_BASE_TYPE_GUID,
            carrier_version,
            "Body",
            &carriers,
        ),
        (
            "00000000-0000-4000-8000-000000000011",
            "21F379C8-CAFD-4985-B461-767673A4C502",
            2,
            "Component",
            &[101, 201, 301],
        ),
        container_type(&containers),
        body_row,
    ];
    for (record, entities) in extra.iter().zip(&entities) {
        records.push((entities[0], u64_from_index(bulk.len())));
        let tag = format!("{}", 256 + types.len());
        indexed_header(
            &mut bulk,
            tag.as_bytes().try_into().expect("a three-digit class tag"),
            record.entity,
        );
        bulk.extend_from_slice(&record.payload);
        types.push((
            record.type_guid,
            "",
            record.version,
            record.module,
            entities.as_slice(),
        ));
    }
    if matches!(map, BodyMapForm::Snapshot) {
        types.push((
            crate::design::body::SNAPSHOT_BODY_LIST_TYPE_GUID,
            "",
            0,
            "Body",
            &lists,
        ));
    }
    let meta = design_metastream_with_records(&types, &records);
    (bulk, meta)
}
