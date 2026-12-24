// SPDX-License-Identifier: Apache-2.0
//! Synthetic local occurrence carriers with empty or typed attributes.

use crate::test_support::component_body_fixture::{append_body_owners, body_type, container_type};
use crate::test_support::occurrence_pin::{self, Extension, Pin, PinRecord};
use crate::test_support::streams_fixture::design_metastream_with_records;
use crate::test_support::{indexed_header, lp_ascii, lp_utf16, push_reference_u64};
use cadmpeg_core::decode::u64_from_index;

pub(crate) fn empty_attribute_local_component_design(body_owners: &[u64]) -> (Vec<u8>, Vec<u8>) {
    nested_local_component_design_form(body_owners, false, false, None)
}

pub(crate) fn later_identity_local_component_design() -> (Vec<u8>, Vec<u8>) {
    nested_local_component_design_form(&[300], true, false, None)
}

pub(crate) fn attributed_local_component_design() -> (Vec<u8>, Vec<u8>) {
    nested_local_component_design_form(&[300], false, true, None)
}

/// The grounding of an attributed design.
#[derive(Clone, Copy)]
pub(crate) struct Grounding {
    /// The occurrence records among 401 to 404 that are grounded to their
    /// parent.
    pub(crate) to_parent: &'static [u32],
    /// The type of the one timeline item.
    pub(crate) item_type: &'static str,
    /// The pin that the item is, whose type is then the type of a pin.
    pub(crate) pin: Option<Pin>,
}

/// The attributed design with `grounding` and a timeline of one item.
pub(crate) fn grounded_local_component_design(grounding: Grounding) -> (Vec<u8>, Vec<u8>) {
    nested_local_component_design_form(&[300], false, true, Some(grounding))
}

fn nested_local_component_design_form(
    body_owners: &[u64],
    later_identity: bool,
    attributed: bool,
    grounding: Option<Grounding>,
) -> (Vec<u8>, Vec<u8>) {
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
    records.push((400, u64_from_index(bulk.len())));
    indexed_header(&mut bulk, *b"257", 400);
    bulk.extend_from_slice(&0_u32.to_le_bytes());
    lp_ascii(&mut bulk, "rootInstance");
    bulk.push(1);
    bulk.extend_from_slice(&1_u32.to_le_bytes());
    bulk.push(1);
    bulk.extend_from_slice(&100_u64.to_le_bytes());
    bulk.extend_from_slice(&[0; 6]);
    bulk.push(1);
    bulk.extend_from_slice(&0_u32.to_le_bytes());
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
        (404, 200, 101, if !later_identity { 1 } else { 2 }, None),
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
        if later_identity && record == 404 {
            bulk.push(0);
        } else {
            bulk.push(1);
            bulk.extend_from_slice(&(if attributed { 3_u32 } else { 0 }).to_le_bytes());
            if attributed {
                for name in ["GatedByParent", "ResolutionTime", "SelfGated"] {
                    lp_ascii(&mut bulk, name);
                    if name == "ResolutionTime" {
                        lp_ascii(&mut bulk, "IntrinsicMetaTypeHString");
                        lp_utf16(&mut bulk, "");
                    } else {
                        lp_ascii(&mut bulk, "IntrinsicMetaTypebool");
                        bulk.push(0);
                    }
                }
                let grounded = grounding.is_some_and(|state| state.to_parent.contains(&record));
                bulk.extend_from_slice(&[u8::from(grounded), 0]);
            }
        }
        bulk.extend_from_slice(&ordinal.to_le_bytes());
        if attributed {
            bulk.push(1);
        }
        lp_utf16(&mut bulk, "00000000-0000-4000-8000-000000000999");
        lp_utf16(&mut bulk, &format!("00000000-0000-4000-8001-{record:012}"));
        bulk.push(0);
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
    records.push((500, u64_from_index(bulk.len())));
    indexed_header(&mut bulk, *b"258", 500);
    bulk.extend_from_slice(&[0; crate::design::body::GENERATED_BODY_MAP_ZERO_PREFIX_LEN]);
    bulk.extend_from_slice(&1_u32.to_le_bytes());
    bulk.extend_from_slice(&42_u64.to_le_bytes());
    bulk.extend_from_slice(&350_u64.to_le_bytes());
    bulk.extend_from_slice(&1793_u64.to_le_bytes());
    bulk.extend_from_slice(&0_u32.to_le_bytes());
    lp_utf16(&mut bulk, "BREP.module.smbh");
    let containers = append_body_owners(&mut bulk, &mut records, body_owners);
    let pin_records: Vec<PinRecord> = grounding
        .and_then(|grounding| grounding.pin)
        .map(|pin| occurrence_pin::records(pin, Extension::Null, 5))
        .unwrap_or_default();
    let mut types = vec![
        (
            crate::records::body_ownership::COMPONENT_GUID,
            "",
            2,
            "Component",
            &[100, 200, 300][..],
        ),
        (
            crate::records::feature::assembly_features::OCCURRENCE_PLACEMENT_TYPE_GUID,
            "",
            2,
            "Component",
            &[400, 401, 402, 403, 404],
        ),
        (
            crate::design::body::BODY_MAP_CARRIER_TYPE_GUID,
            crate::design::body::BODY_MAP_CARRIER_BASE_TYPE_GUID,
            crate::design::body::BODY_MAP_CARRIER_TYPE_VERSION,
            "Body",
            &[500],
        ),
        (
            "00000000-0000-4000-8000-000000000011",
            "21F379C8-CAFD-4985-B461-767673A4C502",
            2,
            "Component",
            &[101, 201, 301],
        ),
        container_type(&containers),
        body_type(),
    ];
    if let Some(grounding) = grounding {
        let tag = 256 + types.len();
        types.push((grounding.item_type, "", 1, "Fusion", &[900][..]));
        types.push((
            "2F4C1849-1A5A-4F6C-A086-8DD445CBF94B",
            "98542EB9-A4F2-4137-A808-DBB5B3CD6159",
            2,
            "Fusion",
            &[35][..],
        ));
        let timeline_tag = (255 + types.len()).to_string();
        records.push((900, u64_from_index(bulk.len())));
        if let Some((_, _, _, bytes)) = pin_records.first() {
            bulk.extend_from_slice(&occurrence_pin::tagged(tag, bytes));
        } else {
            lp_ascii(&mut bulk, &tag.to_string());
            bulk.extend_from_slice(&900_u64.to_le_bytes());
            bulk.extend_from_slice(&[0; 4]);
        }
        records.push((35, u64_from_index(bulk.len())));
        lp_ascii(&mut bulk, &timeline_tag);
        bulk.extend_from_slice(&35_u64.to_le_bytes());
        lp_ascii(&mut bulk, "Timeline");
        bulk.extend_from_slice(&[0; 2]);
        push_reference_u64(&mut bulk, 900);
        bulk.extend_from_slice(&1_u32.to_le_bytes());
        push_reference_u64(&mut bulk, 900);
        for (type_guid, version, index, bytes) in pin_records.iter().skip(1) {
            records.push((*index, u64_from_index(bulk.len())));
            bulk.extend_from_slice(&occurrence_pin::tagged(256 + types.len(), bytes));
            types.push((
                *type_guid,
                "",
                *version,
                "Fusion",
                std::slice::from_ref(index),
            ));
        }
    }
    let meta = design_metastream_with_records(&types, &records);
    (bulk, meta)
}
