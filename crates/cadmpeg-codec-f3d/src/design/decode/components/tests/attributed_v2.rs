// SPDX-License-Identifier: Apache-2.0
use super::*;
use crate::records::feature::assembly_features::{
    DesignComponentOccurrence, DesignOccurrenceAttributeValue,
};
use cadmpeg_core::serde_erase::json;

fn frame(attributes: &[(&str, &str, &str)], separator: bool) -> Vec<u8> {
    let plain = attributed(OCCURRENCE, 0, 1);
    let mut bytes = plain[..40].to_vec();
    bytes.extend_from_slice(&u32::try_from(attributes.len()).unwrap().to_le_bytes());
    for (name, kind, value) in attributes {
        push_ascii(&mut bytes, name);
        push_ascii(&mut bytes, kind);
        if *kind == "IntrinsicMetaTypebool" {
            bytes.push(u8::from(*value == "true"));
        } else if *kind == "IntrinsicMetaTypeHString" {
            push_ascii(&mut bytes, value);
        } else {
            push_utf16(&mut bytes, value);
        }
    }
    bytes.extend_from_slice(&[0; 2]);
    bytes.extend_from_slice(&1_u32.to_le_bytes());
    if separator {
        bytes.push(1);
    }
    let original_guid = plain
        .windows(4)
        .position(|b| b == 36_u32.to_le_bytes())
        .unwrap();
    bytes.extend_from_slice(&plain[original_guid..plain.len() - 11]);
    bytes
}

fn decode(bytes: &[u8]) -> Option<DesignComponentOccurrence> {
    crate::test_support::with_decode_context(|ctx| {
        super::super::attributed_component_occurrence_frame(
            ctx,
            bytes,
            0,
            bytes.len(),
            "f3d:Design/BulkStream.dat",
        )
    })
}

fn source_matrix_frame(local_matrix: bool) -> (Vec<u8>, usize) {
    let mut bytes = frame(
        &[
            ("GatedByParent", "IntrinsicMetaTypebool", "false"),
            ("ResolutionTime", "IntrinsicMetaTypeHString", ""),
            ("SelfGated", "IntrinsicMetaTypebool", "false"),
        ],
        true,
    );
    let guid_at = bytes
        .windows(4)
        .position(|value| value == 36_u32.to_le_bytes())
        .unwrap();
    bytes[guid_at - 1] = 0;
    let source: [[f64; 4]; 4] = [
        [0.0, -1.0, 0.0, 7.0],
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ];
    bytes.splice(
        guid_at..guid_at,
        source.into_iter().flatten().flat_map(f64::to_le_bytes),
    );
    if !local_matrix {
        let local_at = bytes.len() - 128 - 20;
        bytes[local_at - 1] = 1;
        bytes.drain(local_at..local_at + 128);
    }
    (bytes, guid_at)
}

#[test]
fn attributed_source_matrix_keeps_the_independent_closing_placement() {
    for local_matrix in [false, true] {
        let (bytes, source_at) = source_matrix_frame(local_matrix);
        let occurrence = decode(&bytes).unwrap();
        assert_eq!(occurrence.occurrence_ordinal(), 1);
        assert_eq!(occurrence.transform().is_some(), local_matrix);
        if let Some(transform) = occurrence.transform() {
            assert_eq!(transform.value.rows()[0][3], 2.0);
            assert_eq!(transform.value.rows()[0][0], 1.0);
        }
        let wire = json::to_value(&occurrence).unwrap();
        assert_eq!(wire["attributed"]["guid_marker"], 0);
        assert_eq!(wire["attributed"]["source_transform"][0][3], 7.0);
        assert_eq!(wire["attributed"]["source_transform"][0][1], -1.0);
        assert_eq!(wire["component_guid_offset"], source_at + 128 + 4);
        let restored: DesignComponentOccurrence = json::from_value(wire.clone()).unwrap();
        assert_eq!(restored, occurrence);
        for field in ["guid_marker", "source_transform"] {
            let mut incomplete = wire.clone();
            incomplete["attributed"]
                .as_object_mut()
                .unwrap()
                .remove(field);
            assert!(json::from_value::<DesignComponentOccurrence>(incomplete).is_err());
        }
        for length in 0..bytes.len() {
            assert!(decode(&bytes[..length]).is_none(), "truncated at {length}");
        }
    }
}

#[test]
fn attributed_source_matrix_requires_a_rigid_frame_and_complete_envelope() {
    let (bytes, source_at) = source_matrix_frame(true);
    for (offset, value) in [(source_at - 1, 2), (24, 0)] {
        let mut changed = bytes.clone();
        changed[offset] = value;
        assert!(decode(&changed).is_none());
    }
    let mut nonrigid = bytes.clone();
    nonrigid[source_at..source_at + 8].copy_from_slice(&2.0_f64.to_le_bytes());
    assert!(decode(&nonrigid).is_none());
    let mut extra = bytes;
    extra.push(0);
    assert!(decode(&extra).is_none());
}

#[test]
fn empty_attributes_retain_the_identity_namespace_and_closing_pose() {
    let bytes = frame(&[], false);
    let occurrence = decode(&bytes).unwrap();
    assert_eq!(occurrence.component_record_index, 187);
    assert_eq!(occurrence.owner_entity, 6);
    assert_eq!(occurrence.occurrence_ordinal(), 1);
    assert_eq!(occurrence.transform().unwrap().value.rows()[0][3], 2.0);
    let wire = json::to_value(&occurrence).unwrap();
    assert_eq!(wire["attributed"]["attributes"], cadmpeg_core::json!([]));
    assert_eq!(wire["attributed"]["key_record_index"], 139);
    assert_eq!(wire["attributed"]["key_segment_index"], 1);
}

#[test]
fn three_attributes_and_guid_separator_retain_the_component_pose() {
    let bytes = frame(
        &[
            ("GatedByParent", "IntrinsicMetaTypebool", "false"),
            ("ResolutionTime", "IntrinsicMetaTypeHString", ""),
            ("SelfGated", "IntrinsicMetaTypebool", "false"),
        ],
        true,
    );
    let occurrence = decode(&bytes).unwrap();
    assert_eq!(occurrence.component_guid.as_str(), COMPONENT);
    assert_eq!(occurrence.occurrence_guid.as_str(), OCCURRENCE);
    assert_eq!(occurrence.occurrence_ordinal(), 1);
    assert_eq!(occurrence.transform().unwrap().value.rows()[2][3], 4.0);
    let wire = json::to_value(&occurrence).unwrap();
    assert_eq!(wire["attributed"]["guid_marker"], 1);
    assert_eq!(
        wire["attributed"]["attributes"].as_array().unwrap().len(),
        3
    );
    let restored: DesignComponentOccurrence = json::from_value(wire).unwrap();
    assert_eq!(restored, occurrence);
    for len in 0..bytes.len() {
        assert!(decode(&bytes[..len]).is_none(), "truncated at {len}");
    }
}

#[test]
fn interned_text_keeps_its_type_and_full_record_extent() {
    let text = "a".repeat(512) + "\u{3}\0\u{3833}2\0\0";
    let bytes = frame(
        &[("FusionArrangeProperties", "IntrinsicMetaTypeIString", &text)],
        false,
    );
    let occurrence = decode(&bytes).unwrap();
    let wire = json::to_value(&occurrence).unwrap();
    assert_eq!(
        wire["attributed"]["attributes"][0]["value"],
        json::to_value(DesignOccurrenceAttributeValue::InternedText(text)).unwrap()
    );
    let restored: DesignComponentOccurrence = json::from_value(wire).unwrap();
    assert_eq!(restored, occurrence);
}

#[test]
fn an_unknown_attribute_type_or_different_component_stays_native() {
    let mut bytes = frame(&[("Property", "UnknownType", "value")], true);
    assert!(decode(&bytes).is_none());
    bytes = frame(&[], true);
    let repeated = bytes
        .windows(9)
        .rposition(|b| b[0] == 1 && b[1..] == 187_u64.to_le_bytes())
        .unwrap();
    bytes[repeated + 1..repeated + 9].copy_from_slice(&188_u64.to_le_bytes());
    assert!(decode(&bytes).is_none());
}

#[test]
fn a_single_prefix_byte_and_null_identity_reference_close_exactly() {
    let mut bytes = frame(&[], false);
    bytes.remove(44);
    let guid_end = 49 + 76 + 76;
    let mut at = guid_end;
    crate::bytes::take_owned_reference(&bytes, &mut at).unwrap();
    bytes.splice(guid_end..=at, [0]);
    let occurrence = decode(&bytes).unwrap();
    assert_eq!(occurrence.occurrence_ordinal(), 1);
    assert_eq!(occurrence.component_guid.as_str(), COMPONENT);
    assert_eq!(occurrence.transform().unwrap().value.rows()[1][3], 3.0);
    let wire = json::to_value(&occurrence).unwrap();
    assert_eq!(wire["attributed"]["ordinal_prefix"], 0);
    assert_eq!(wire["attributed"]["ordinal_prefix_bytes"], 1);
    assert_eq!(wire["attributed"]["key_record_index"], 0);
    assert_eq!(wire["attributed"]["key_segment_index"], 0);
    let restored: DesignComponentOccurrence = json::from_value(wire).unwrap();
    assert_eq!(restored, occurrence);
    bytes[44] = 2;
    assert!(decode(&bytes).is_none());
}

#[test]
fn a_single_prefix_byte_of_one_keeps_the_zero_prefix_frame_and_placement() {
    let mut bytes = frame(&[], false);
    bytes.remove(44);
    let guid_end = 49 + 76 + 76;
    let mut at = guid_end;
    crate::bytes::take_owned_reference(&bytes, &mut at).unwrap();
    bytes.splice(guid_end..=at, [0]);
    let zero = decode(&bytes).unwrap();
    bytes[44] = 1;
    let occurrence = decode(&bytes).unwrap();
    assert_eq!(occurrence.occurrence_ordinal(), 1);
    assert_eq!(occurrence.component_guid.as_str(), COMPONENT);
    assert_eq!(occurrence.owner_entity, zero.owner_entity);
    assert_eq!(
        occurrence.transform().unwrap().value.rows(),
        zero.transform().unwrap().value.rows()
    );
    let wire = json::to_value(&occurrence).unwrap();
    assert_eq!(wire["attributed"]["ordinal_prefix"], 1);
    let restored: DesignComponentOccurrence = json::from_value(wire).unwrap();
    assert_eq!(restored, occurrence);
    bytes[44] = 2;
    assert!(decode(&bytes).is_none());
}

const PRELUDE_NAMES: [&str; 6] = [
    "Appearance",
    "Geometry",
    "PhysicalMaterial",
    "Properties",
    "StructureChange",
    "Transform",
];

/// A frame with an object prelude whose property-map reference is null or
/// names `map`, and the offset of its one-byte ordinal prefix.
fn prelude_frame(map: Option<u64>) -> (Vec<u8>, usize) {
    let mut bytes = frame(&[], false);
    bytes.remove(44);
    let mut prelude = vec![0];
    prelude.extend_from_slice(&6_u32.to_le_bytes());
    for name in PRELUDE_NAMES {
        push_ascii(&mut prelude, name);
    }
    prelude.push(0);
    for reference in [Some(20), map, Some(187)] {
        let Some(target) = reference else {
            prelude.push(0);
            continue;
        };
        prelude.push(1);
        prelude.extend_from_slice(&u64::to_le_bytes(target));
        prelude.extend_from_slice(&[0; 2]);
    }
    push_utf16(&mut prelude, "1_20");
    let ordinal_prefix_at = 44 + prelude.len();
    bytes.splice(44..44, prelude);
    (bytes, ordinal_prefix_at)
}

#[test]
fn property_prelude_retains_its_property_map_reference() {
    let plain = decode(&prelude_frame(None).0).unwrap();
    let wire = json::to_value(&plain).unwrap();
    assert!(wire["attributed"]
        .get("property_map_record_index")
        .is_none());
    let (bytes, _) = prelude_frame(Some(21));
    let mapped = decode(&bytes).unwrap();
    assert_eq!(
        mapped.transform().unwrap().value,
        plain.transform().unwrap().value
    );
    let wire = json::to_value(&mapped).unwrap();
    assert_eq!(wire["attributed"]["property_map_record_index"], 21);
    let restored: DesignComponentOccurrence = json::from_value(wire.clone()).unwrap();
    assert_eq!(restored, mapped);
    let mut zero = wire;
    zero["attributed"]["property_map_record_index"] = cadmpeg_core::json!(0);
    assert!(json::from_value::<DesignComponentOccurrence>(zero).is_err());
    assert!(decode(&prelude_frame(Some(0)).0).is_none());
    for length in 0..bytes.len() {
        assert!(decode(&bytes[..length]).is_none(), "truncated at {length}");
    }
}

#[test]
fn property_prelude_retains_names_key_and_equal_component_references() {
    let (mut bytes, ordinal_prefix_at) = prelude_frame(None);
    let occurrence = decode(&bytes).unwrap();
    let wire = json::to_value(&occurrence).unwrap();
    assert_eq!(
        wire["attributed"]["property_names"],
        cadmpeg_core::json!(PRELUDE_NAMES)
    );
    assert_eq!(wire["attributed"]["persistent_key"], "1_20");
    assert_eq!(occurrence.occurrence_ordinal(), 1);
    assert_eq!(occurrence.transform().unwrap().value.rows()[0][3], 2.0);
    let restored: DesignComponentOccurrence = json::from_value(wire).unwrap();
    assert_eq!(restored, occurrence);
    let mut one_prefix = bytes.clone();
    one_prefix[ordinal_prefix_at] = 1;
    let placed = decode(&one_prefix).unwrap();
    assert_eq!(placed.component_guid, occurrence.component_guid);
    assert_eq!(placed.occurrence_guid, occurrence.occurrence_guid);
    assert_eq!(placed.owner_entity, occurrence.owner_entity);
    assert_eq!(placed.transform(), occurrence.transform());
    let wire = json::to_value(&placed).unwrap();
    assert_eq!(wire["attributed"]["ordinal_prefix"], 1);
    assert_eq!(wire["attributed"]["ordinal_prefix_bytes"], 1);
    let restored: DesignComponentOccurrence = json::from_value(wire).unwrap();
    assert_eq!(restored, placed);
    let mut identity = one_prefix.clone();
    let matrix_at = identity.len() - 128 - 20;
    identity[matrix_at - 1] = 1;
    identity.drain(matrix_at..matrix_at + 128);
    let placed = decode(&identity).unwrap();
    assert_eq!(placed.occurrence_ordinal(), 1);
    assert!(placed.transform().is_none());
    one_prefix[ordinal_prefix_at] = 2;
    assert!(decode(&one_prefix).is_none());
    bytes[24 + 1..24 + 9].copy_from_slice(&188_u64.to_le_bytes());
    assert!(decode(&bytes).is_none());
}

fn decode_with_prefix_bytes(
    bytes: &[u8],
    prefix_bytes: usize,
) -> Option<DesignComponentOccurrence> {
    crate::test_support::with_decode_context(|ctx| {
        super::super::parse_attributed_component_occurrence_frame(
            ctx,
            bytes,
            0,
            bytes.len(),
            "f3d:Design/BulkStream.dat",
            prefix_bytes,
        )
    })
}

/// A frame with one prefix byte at offset 44 and no object prelude.
fn one_byte_prefix_frame() -> Vec<u8> {
    let mut bytes = frame(&[], false);
    bytes.remove(44);
    bytes
}

/// A frame with an object prelude, and the offset of its one prefix byte.
fn object_prelude_frame() -> (Vec<u8>, usize) {
    let mut bytes = one_byte_prefix_frame();
    let mut prelude = vec![0];
    prelude.extend_from_slice(&1_u32.to_le_bytes());
    push_ascii(&mut prelude, "Transform");
    prelude.push(0);
    prelude.push(1);
    prelude.extend_from_slice(&20_u64.to_le_bytes());
    prelude.extend_from_slice(&[0; 2]);
    prelude.push(0);
    prelude.push(1);
    prelude.extend_from_slice(&187_u64.to_le_bytes());
    prelude.extend_from_slice(&[0; 2]);
    push_utf16(&mut prelude, "1_20");
    let prefix_at = 44 + prelude.len();
    bytes.splice(44..44, prelude);
    (bytes, prefix_at)
}

#[test]
fn the_one_byte_prefix_form_reads_zero_and_one_with_and_without_an_object_prelude() {
    let mut bare = one_byte_prefix_frame();
    let (mut keyed, prefix_at) = object_prelude_frame();
    for (value, reads) in [(0, true), (1, true), (2, false)] {
        bare[44] = value;
        keyed[prefix_at] = value;
        for bytes in [&bare, &keyed] {
            let occurrence = decode_with_prefix_bytes(bytes, 1);
            assert_eq!(occurrence.is_some(), reads, "prefix {value}");
            if let Some(occurrence) = occurrence {
                let wire = json::to_value(&occurrence).unwrap();
                assert_eq!(wire["attributed"]["ordinal_prefix"], value);
                assert_eq!(wire["attributed"]["ordinal_prefix_bytes"], 1);
                assert_eq!(occurrence.has_one_byte_ordinal_prefix_one(), value == 1);
                assert_eq!(occurrence.grounded_to_parent(), None);
            }
        }
    }
}

#[test]
fn the_record_admits_a_one_byte_prefix_only_as_the_decoder_reads_it() {
    let bare = decode(&one_byte_prefix_frame()).unwrap();
    let wire = json::to_value(&bare).unwrap();
    let with = |prefix: u16, bytes: u8| {
        let mut wire = wire.clone();
        wire["attributed"]["ordinal_prefix"] = cadmpeg_core::json!(prefix);
        wire["attributed"]["ordinal_prefix_bytes"] = cadmpeg_core::json!(bytes);
        json::from_value::<DesignComponentOccurrence>(wire)
    };
    assert!(with(0, 1).is_ok());
    assert!(with(1, 1).is_ok());
    assert!(with(2, 1).is_err());
    assert!(with(1, 2).is_ok());
    for bytes in [0, 3] {
        assert!(with(0, bytes).is_err());
    }
    let mut missing = wire.clone();
    missing["attributed"]
        .as_object_mut()
        .unwrap()
        .remove("ordinal_prefix_bytes");
    assert!(json::from_value::<DesignComponentOccurrence>(missing).is_err());

    let (mut keyed, prefix_at) = object_prelude_frame();
    keyed[prefix_at] = 1;
    let keyed = decode(&keyed).unwrap();
    assert!(keyed.has_one_byte_ordinal_prefix_one());
    let wire = json::to_value(&keyed).unwrap();
    assert_eq!(
        json::from_value::<DesignComponentOccurrence>(wire.clone()).unwrap(),
        keyed
    );
    let mut marked = wire;
    marked["attributed"]["guid_marker"] = cadmpeg_core::json!(1);
    assert!(json::from_value::<DesignComponentOccurrence>(marked).is_err());
}

/// `frame` with the occurrence key `key` in place of the GUID key.
fn keyed_frame(attributes: &[(&str, &str, &str)], key: &str) -> Vec<u8> {
    let mut stored = Vec::new();
    push_utf16(&mut stored, OCCURRENCE);
    let mut replacement = Vec::new();
    push_utf16(&mut replacement, key);
    let mut bytes = frame(attributes, false);
    let at = bytes
        .windows(stored.len())
        .rposition(|window| window == stored)
        .unwrap();
    bytes.splice(at..at + stored.len(), replacement);
    bytes
}

#[test]
fn a_hashed_string_attribute_is_ascii_text() {
    let bytes = frame(
        &[
            ("GatedByParent", "IntrinsicMetaTypebool", "false"),
            ("LOCKED", "IntrinsicMetaTypeHString", "false"),
        ],
        false,
    );
    let occurrence = decode(&bytes).unwrap();
    assert_eq!(occurrence.transform().unwrap().value.rows()[0][3], 2.0);
    let wire = json::to_value(&occurrence).unwrap();
    assert_eq!(
        wire["attributed"]["attributes"][1]["value"],
        json::to_value(DesignOccurrenceAttributeValue::Text("false".to_owned())).unwrap()
    );
}

#[test]
fn a_library_component_key_identifies_the_occurrence() {
    const KEY: &str = "library||PACKAGE_4|1234|vf.identityU7";
    let locked = [("LOCKED", "IntrinsicMetaTypeHString", "false")];
    let bytes = keyed_frame(&locked, KEY);
    let occurrence = decode(&bytes).unwrap();
    assert_eq!(occurrence.occurrence_guid.as_str(), KEY);
    assert_eq!(occurrence.transform().unwrap().value.rows()[2][3], 4.0);
    let wire = json::to_value(&occurrence).unwrap();
    let restored: DesignComponentOccurrence = json::from_value(wire).unwrap();
    assert_eq!(restored, occurrence);
    for length in 0..bytes.len() {
        assert!(decode(&bytes[..length]).is_none(), "truncated at {length}");
    }
    for unread in [
        "library|PACKAGE_4|1234|U7",
        "library||PACKAGE_4|1234|U7|extra",
        "library|||1234|U7",
        "library||PACKAGE_4|1234|",
        "||PACKAGE_4|1234|U7",
        "library||PACKAGE 4|1234|U7",
        "PACKAGE_4",
    ] {
        assert!(decode(&keyed_frame(&locked, unread)).is_none(), "{unread}");
    }
}
