// SPDX-License-Identifier: Apache-2.0
//! Synthetic Design streams with local component definitions, with and
//! without their occurrence placement records.

use cadmpeg_core::decode::u64_from_index;

use crate::metastream::MODERN_SERIALIZER_MAGIC;
use crate::test_support::component_body_fixture::{append_body_owners, body_type, container_type};
use crate::test_support::record_archive::with_secondary_records;
use crate::test_support::remove_instance::{
    item_tail, paired, relation_record, removal, retagged, RelationForm, State, Tail, MARKED,
    RELATION, REMOVE, SLOTTED,
};
use crate::test_support::streams_fixture::design_metastream_with_magic;
use crate::test_support::timeline_fixture::{append_timeline, TIMELINE_TYPE};
use crate::test_support::{indexed_header, local_reference, lp_utf16, push_reference_u64};
use cadmpeg_test_support::bytes::push_lp;

/// The owner collection of a Remove and its occurrence relation.
const OWNER_COLLECTION: u64 = 700;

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

impl<'a> ComponentBody<'a> {
    fn modern(payload: &'a [u8]) -> Self {
        Self {
            map: BodyMapForm::Modern,
            version: body_type().2,
            payload,
        }
    }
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
    nested_local_component_design_with_body(body_owners, ComponentBody::modern(body_payload), extra)
}

pub(crate) fn nested_local_component_design_with_body(
    body_owners: &[u64],
    body: ComponentBody<'_>,
    extra: &[ExtraRecord],
) -> (Vec<u8>, Vec<u8>) {
    component_design(body_owners, true, body, extra, None, 1234)
}

pub(crate) fn removed_component_design(
    carrier: u64,
    state: State,
    magic: u32,
    extra: &[ExtraRecord],
) -> (Vec<u8>, Vec<u8>) {
    let body = ComponentBody::modern(&[]);
    component_design(&[300], true, body, extra, Some((carrier, state)), magic)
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
    remove: Option<(u64, State)>,
    magic: u32,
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
        push_lp(&mut bulk, "rootInstance");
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
            push_lp(&mut bulk, "SelfGated");
            push_lp(&mut bulk, "IntrinsicMetaTypebool");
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
            push_lp(&mut bulk, "258");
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
    let removal_records = [u64::from(RELATION), u64::from(REMOVE)];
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
    let mut paired_records = Vec::new();
    if let Some((carrier, state)) = remove {
        let owner = local_reference(OWNER_COLLECTION);
        let class_tag =
            |row: usize| -> [u8; 3] { (256 + row).to_string().as_bytes().try_into().unwrap() };
        let relation_tag = class_tag(types.len());
        let remove_tag = class_tag(types.len() + 1);
        let (tail, relation, base_rows) = if magic == MODERN_SERIALIZER_MAGIC {
            (Tail::Plain78, RelationForm::Plain58, MARKED)
        } else {
            (Tail::Plain77, RelationForm::Plain57, SLOTTED)
        };
        let relation = relation_record(relation, carrier);
        let removal = removal(
            &[0; 22],
            &local_reference(u64::from(RELATION)),
            "00000000-0000-0000-0000-000000000000",
            "RemoveInstance",
            &item_tail(tail, state),
        );
        for (record, body, tag) in [
            (RELATION, relation, relation_tag),
            (REMOVE, removal, remove_tag),
        ] {
            records.push((u64::from(record), u64_from_index(bulk.len())));
            bulk.extend(retagged(body, tag));
            paired_records.push((u64::from(record), u64_from_index(bulk.len())));
            bulk.extend(paired(tag, record, &owner));
        }
        types.extend([
            (
                cadmpeg_f3d_native::records::feature::assembly_features::DERIVED_INSTANCE_RELATION_TYPE_GUID,
                "D0D7E795-ECF7-48A8-A7A3-F983C5A29F8B",
                0,
                "Fusion",
                &removal_records[..1],
            ),
            (
                "D3DC9613-9714-4DBE-99C4-0A76DB3327F1",
                "BADF6309-013D-48F0-9AB0-0C05FB086CF4",
                3,
                "Fusion",
                &removal_records[1..],
            ),
            (
                cadmpeg_f3d_native::records::feature::occurrence_transfer::OWNER_TYPE,
                "",
                0,
                "Fusion",
                &[OWNER_COLLECTION],
            ),
        ]);
        append_timeline(&mut bulk, &mut records, types.len(), u64::from(REMOVE));
        types.push(TIMELINE_TYPE);
        let no_entities: &[u64] = &[];
        types.extend(
            base_rows
                .iter()
                .map(|&(guid, version, add_in)| (guid, "", version, add_in, no_entities)),
        );
    }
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
    let meta = with_secondary_records(
        design_metastream_with_magic(&types, &records, magic),
        &paired_records,
    );
    (bulk, meta)
}
