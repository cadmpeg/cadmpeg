// SPDX-License-Identifier: Apache-2.0
use super::*;
use cadmpeg_core::serde_erase::json;
use cadmpeg_f3d_native::records::feature::assembly_features::{
    DesignComponentOccurrence, DesignOccurrenceAttribute, DesignOccurrenceAttributeValue,
};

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
            lp_utf16(&mut bytes, value);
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

const PRELUDE_NAMES: [&str; 6] = [
    "Appearance",
    "Geometry",
    "PhysicalMaterial",
    "Properties",
    "StructureChange",
    "Transform",
];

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
    lp_utf16(&mut prelude, "1_20");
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

fn one_byte_prefix_frame() -> Vec<u8> {
    let mut bytes = frame(&[], false);
    bytes.remove(44);
    bytes
}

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
    lp_utf16(&mut prelude, "1_20");
    let prefix_at = 44 + prelude.len();
    bytes.splice(44..44, prelude);
    (bytes, prefix_at)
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

fn keyed_frame(attributes: &[(&str, &str, &str)], key: &str) -> Vec<u8> {
    let mut stored = Vec::new();
    lp_utf16(&mut stored, OCCURRENCE);
    let mut replacement = Vec::new();
    lp_utf16(&mut replacement, key);
    let mut bytes = frame(attributes, false);
    let at = bytes
        .windows(stored.len())
        .rposition(|window| window == stored)
        .unwrap();
    bytes.splice(at..at + stored.len(), replacement);
    bytes
}

#[test]
fn an_attribute_run_of_any_length_and_value_type_keeps_the_occurrence() {
    use cadmpeg_ir::scalar::FiniteReal;
    let names = (0..17).map(|name| name.to_string()).collect::<Vec<_>>();
    let texts = names
        .iter()
        .map(|name| (name.as_str(), "IntrinsicMetaTypeHString", "x"))
        .collect::<Vec<_>>();
    let attributes = |bytes: &[u8]| {
        let occurrence = decode(bytes).unwrap();
        assert!(occurrence.transform().is_some());
        let mut wire = json::to_value(&occurrence).unwrap();
        json::from_value::<Vec<DesignOccurrenceAttribute>>(wire["attributed"]["attributes"].take())
            .unwrap()
    };
    assert_eq!(attributes(&frame(&texts, false)).len(), 17);

    let one = |kind: &str, value: &[u8]| {
        let mut bytes = frame(&[], false);
        bytes[40..44].copy_from_slice(&1_u32.to_le_bytes());
        let mut attribute = Vec::new();
        push_ascii(&mut attribute, "A");
        push_ascii(&mut attribute, kind);
        attribute.extend_from_slice(value);
        bytes.splice(44..44, attribute);
        attributes(&bytes)[0].value.clone()
    };
    assert_eq!(
        one("IntrinsicMetaTypeuint64", &5_u64.to_le_bytes()),
        DesignOccurrenceAttributeValue::Unsigned(5)
    );
    assert_eq!(
        one("IntrinsicMetaTypedouble", &1.5_f64.to_le_bytes()),
        DesignOccurrenceAttributeValue::Real(FiniteReal::new(1.5).unwrap())
    );
    assert_eq!(
        one("IntrinsicMetaTypedouble", &f64::NAN.to_le_bytes()),
        DesignOccurrenceAttributeValue::Unread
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

#[test]
fn occurrence_property_prelude_accepts_nonzero_cross_segment_ref() {
    let mut bytes = Vec::new();
    // CrossSegment { target: 5, inline_type_guid: None, segment: 1, asset_guid: None }
    bytes.push(1);
    bytes.extend_from_slice(&5u64.to_le_bytes());
    bytes.push(0);
    bytes.push(1);
    bytes.extend_from_slice(&1u32.to_le_bytes());
    bytes.extend_from_slice(&1u32.to_le_bytes());
    push_ascii(&mut bytes, "Prop");
    bytes.push(1);
    // self local ref (record_index = 42)
    bytes.push(1);
    bytes.extend_from_slice(&42u64.to_le_bytes());
    bytes.extend_from_slice(&[0, 0]);
    // map ref = null
    bytes.push(0);
    // component local ref = (7, None)
    bytes.push(1);
    bytes.extend_from_slice(&7u64.to_le_bytes());
    bytes.extend_from_slice(&[0, 0]);
    lp_utf16(&mut bytes, "k");
    let parsed = crate::test_support::with_decode_context(|ctx| {
        super::super::occurrence_property_prelude(ctx, &bytes, 0, 42, (7, None))
    });
    assert!(
        parsed.is_some(),
        "CrossSegment leading reference with flag 1 must parse"
    );
}
