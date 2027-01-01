// SPDX-License-Identifier: Apache-2.0
//! Unit tests for the outer `CATPropertySets` typed grammar (§3.3).

use super::{parse_property_sets, parse_save_version, parse_summary, PropertyValue, SaveVersion};

fn push_u16(out: &mut Vec<u8>, big_endian: bool, value: u16) {
    out.extend_from_slice(&if big_endian {
        value.to_be_bytes()
    } else {
        value.to_le_bytes()
    });
}

fn push_u32(out: &mut Vec<u8>, big_endian: bool, value: u32) {
    out.extend_from_slice(&if big_endian {
        value.to_be_bytes()
    } else {
        value.to_le_bytes()
    });
}

fn push_str(out: &mut Vec<u8>, big_endian: bool, text: &str) {
    push_u16(
        out,
        big_endian,
        u16::try_from(text.len()).expect("fixture string fits u16"),
    );
    out.extend_from_slice(text.as_bytes());
}

fn push_prop(out: &mut Vec<u8>, big_endian: bool, key: &str, type_code: u32, payload: &[u8]) {
    push_str(out, big_endian, key);
    push_u32(out, big_endian, type_code);
    out.extend_from_slice(payload);
}

fn len_prefixed(big_endian: bool, bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    push_u32(
        &mut out,
        big_endian,
        u32::try_from(bytes.len()).expect("fixture bytes fit u32"),
    );
    out.extend_from_slice(bytes);
    out
}

fn header(big_endian: bool, set_count: u32) -> Vec<u8> {
    let mut out = if big_endian {
        vec![0x00, 0x00, 0x01]
    } else {
        vec![0x01, 0x01, 0x00]
    };
    push_u32(&mut out, big_endian, set_count);
    out
}

#[test]
fn parses_all_value_types_in_little_and_big_endian() {
    for big_endian in [false, true] {
        let mut stream = header(big_endian, 3);
        // Marker set first.
        push_str(&mut stream, big_endian, "CATPreview");

        // Set covering every type code, each followed by a sentinel entry so
        // walking the wrong width shifts the next key.
        push_str(&mut stream, big_endian, "CATSummaryInformation");
        push_u32(&mut stream, big_endian, 11);
        let u16_bytes = if big_endian {
            1300u16.to_be_bytes()
        } else {
            1300u16.to_le_bytes()
        };
        let u32_bytes = if big_endian {
            1_700_000_000u32.to_be_bytes()
        } else {
            1_700_000_000u32.to_le_bytes()
        };
        let flag16_bytes = if big_endian {
            2u16.to_be_bytes()
        } else {
            2u16.to_le_bytes()
        };
        push_prop(&mut stream, big_endian, "LastDUALevel", 2, &u16_bytes);
        push_prop(
            &mut stream,
            big_endian,
            "After2",
            14,
            &len_prefixed(big_endian, b"ok2"),
        );
        push_prop(&mut stream, big_endian, "OMBDocument_0001", 3, &u32_bytes);
        push_prop(&mut stream, big_endian, "Protection", 4, &flag16_bytes);
        push_prop(
            &mut stream,
            big_endian,
            "After4",
            14,
            &len_prefixed(big_endian, b"ok4"),
        );
        push_prop(&mut stream, big_endian, "IsPublished", 7, &[1]);
        push_prop(
            &mut stream,
            big_endian,
            "After7",
            14,
            &len_prefixed(big_endian, b"ok7"),
        );
        push_prop(
            &mut stream,
            big_endian,
            "RawId",
            13,
            &len_prefixed(big_endian, &[0xde, 0xad]),
        );
        push_prop(
            &mut stream,
            big_endian,
            "After13",
            14,
            &len_prefixed(big_endian, b"ok13"),
        );
        let mut nested = Vec::new();
        push_u32(&mut nested, big_endian, 1);
        push_u32(&mut nested, big_endian, 13);
        nested.extend(len_prefixed(big_endian, &[0xaa]));
        let mut list = Vec::new();
        push_u32(&mut list, big_endian, 3);
        push_u32(&mut list, big_endian, 13);
        list.extend(len_prefixed(big_endian, &[1, 2, 3]));
        push_u32(&mut list, big_endian, 14);
        list.extend(len_prefixed(big_endian, b"CGMGeom"));
        push_u32(&mut list, big_endian, 12);
        list.extend(nested);
        push_prop(&mut stream, big_endian, "Items", 12, &list);
        push_prop(
            &mut stream,
            big_endian,
            "Author",
            14,
            &len_prefixed(big_endian, b"Designer"),
        );

        // User-defined property set with UTF-8 key.
        push_str(&mut stream, big_endian, "CATUserProperties");
        push_u32(&mut stream, big_endian, 1);
        push_prop(
            &mut stream,
            big_endian,
            "Prop\u{00e9}",
            14,
            &len_prefixed(big_endian, b"val"),
        );

        let sets = parse_property_sets(&stream).expect("valid property sets");
        assert_eq!(sets.len(), 3);
        assert_eq!(sets[0].name, "CATPreview");
        assert!(sets[0].properties.is_empty());
        assert_eq!(sets[1].name, "CATSummaryInformation");
        assert_eq!(sets[1].properties.len(), 11);
        assert_eq!(sets[1].properties[0].value, PropertyValue::Skipped);
        assert_eq!(sets[1].properties[1].key, "After2");
        assert_eq!(sets[1].properties[1].value, PropertyValue::Text(b"ok2"));
        assert_eq!(
            sets[1].properties[2].value,
            PropertyValue::U32(1_700_000_000)
        );
        assert_eq!(sets[1].properties[3].key, "Protection");
        assert_eq!(sets[1].properties[3].value, PropertyValue::Skipped);
        assert_eq!(sets[1].properties[4].key, "After4");
        assert_eq!(sets[1].properties[4].value, PropertyValue::Text(b"ok4"));
        assert_eq!(sets[1].properties[5].value, PropertyValue::Skipped);
        assert_eq!(sets[1].properties[6].key, "After7");
        assert_eq!(sets[1].properties[6].value, PropertyValue::Text(b"ok7"));
        assert_eq!(sets[1].properties[7].value, PropertyValue::Skipped);
        assert_eq!(sets[1].properties[8].key, "After13");
        assert_eq!(sets[1].properties[8].value, PropertyValue::Text(b"ok13"));
        assert_eq!(sets[1].properties[9].key, "Items");
        assert_eq!(sets[1].properties[9].value, PropertyValue::Skipped);
        assert_eq!(sets[1].properties[10].key, "Author");
        assert_eq!(
            sets[1].properties[10].value,
            PropertyValue::Text(b"Designer")
        );
        assert_eq!(sets[2].name, "CATUserProperties");
        assert_eq!(sets[2].properties[0].key, "Prop\u{00e9}");

        let summary = parse_summary(&stream).expect("summary information");
        assert_eq!(summary.saved_unix_seconds, Some(1_700_000_000));
        assert_eq!(summary.author.as_deref(), Some("Designer"));
        assert_eq!(
            summary.user_properties,
            std::collections::BTreeMap::from([("Prop\u{00e9}".to_owned(), "val".to_owned())])
        );
    }
}

#[test]
fn accepts_trailing_bytes_and_eof_before_declared_set() {
    let mut with_tail = header(false, 2);
    push_str(&mut with_tail, false, "CATSummaryInformation");
    push_u32(&mut with_tail, false, 1);
    push_prop(
        &mut with_tail,
        false,
        "MinimalVersionToRead",
        14,
        &len_prefixed(false, b"CATIAV5R24"),
    );
    push_str(&mut with_tail, false, "CATPreview");
    with_tail.extend_from_slice(b"wiew");
    let summary = parse_summary(&with_tail).expect("trailing stale bytes do not drop summary");
    assert_eq!(
        summary.minimal_version_to_read.as_deref(),
        Some("CATIAV5R24")
    );

    let mut short_count = header(false, 3);
    push_str(&mut short_count, false, "CATSummaryInformation");
    push_u32(&mut short_count, false, 1);
    push_prop(
        &mut short_count,
        false,
        "CATBuildLevel",
        14,
        &len_prefixed(false, b"06-11-2008.20.00"),
    );
    push_str(&mut short_count, false, "CATPreview");
    let summary = parse_summary(&short_count).expect("clean EOF before omitted set keeps summary");
    assert_eq!(summary.build_level.as_deref(), Some("06-11-2008.20.00"));
}

#[test]
fn stops_cleanly_on_unknown_type_and_rejects_bad_header() {
    assert!(parse_property_sets(b"").is_none());
    assert!(parse_property_sets(&[0x02, 0x00, 0x00, 0, 0, 0, 0]).is_none());

    let mut stream = header(false, 1);
    push_str(&mut stream, false, "CATSummaryInformation");
    push_u32(&mut stream, false, 2);
    push_prop(
        &mut stream,
        false,
        "CATBuildLevel",
        14,
        &len_prefixed(false, b"10-29-2009.20.00"),
    );
    push_prop(&mut stream, false, "FutureField", 99, &[1, 2, 3, 4]);
    let summary = parse_summary(&stream).expect("completed property before unknown type survives");
    assert_eq!(summary.build_level.as_deref(), Some("10-29-2009.20.00"));

    let mut container_only = header(false, 1);
    push_str(&mut container_only, false, "CATProjectFlags");
    push_u32(&mut container_only, false, 1);
    let mut list = Vec::new();
    push_u32(&mut list, false, 1);
    push_u32(&mut list, false, 13);
    list.extend(len_prefixed(false, &[0xaa, 0xbb]));
    push_prop(&mut container_only, false, "ProjectFlags", 12, &list);
    assert!(parse_summary(&container_only).is_none());
}

#[test]
fn parses_tagged_optional_hotfix_extended_releases_and_raw_versions() {
    let full = b"<Version>5/<Version><Release>27/<Release><ServicePack>2/<ServicePack>\
                 <BuildDate>03-10-2017.22.00/<BuildDate><HotFix>0/<HotFix>";
    assert_eq!(
        parse_save_version(full),
        Some(SaveVersion::Tagged {
            version: 5,
            release: 27,
            service_pack: 2,
            hot_fix: Some(0),
            build_date: "03-10-2017.22.00".to_owned(),
        })
    );
    assert_eq!(parse_save_version(full).unwrap().summary(), "V5R27 SP2 HF0");

    let no_hf = b"<Version>5/<Version><Release>12/<Release><ServicePack>0/<ServicePack>\
                  <BuildDate>04-14-2003.20.00/<BuildDate>";
    assert_eq!(
        parse_save_version(no_hf),
        Some(SaveVersion::Tagged {
            version: 5,
            release: 12,
            service_pack: 0,
            hot_fix: None,
            build_date: "04-14-2003.20.00".to_owned(),
        })
    );
    assert_eq!(parse_save_version(no_hf).unwrap().summary(), "V5R12 SP0");

    let v6 = b"<Version>6/<Version><Release>420/<Release><ServicePack>0/<ServicePack>\
               <BuildDate>06-29-2017.20.00/<BuildDate><HotFix>0/<HotFix>";
    assert_eq!(parse_save_version(v6).unwrap().summary(), "V6R420 SP0 HF0");

    let raw = b"CXR10 GA";
    assert_eq!(
        parse_save_version(raw),
        Some(SaveVersion::Raw("CXR10 GA".to_owned()))
    );
    assert_eq!(parse_save_version(raw).unwrap().summary(), "CXR10 GA");
    assert!(parse_save_version(b"   ").is_none());
}
