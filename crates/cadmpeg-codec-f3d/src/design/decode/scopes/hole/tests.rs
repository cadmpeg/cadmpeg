// SPDX-License-Identifier: Apache-2.0
use crate::test_support::{indexed_header, lp_utf16};
use cadmpeg_core::serde_erase::json;
const LEGACY: super::ExtentLayout = super::ExtentLayout {
    leading_word: false,
    control: false,
};
const BARE: super::ExtentLayout = super::ExtentLayout {
    leading_word: false,
    control: true,
};
const WORDED: super::ExtentLayout = super::ExtentLayout {
    leading_word: true,
    control: true,
};
fn standard_block(names: [&str; 4], hole_type: u32) -> Vec<u8> {
    let mut bytes = 1_u32.to_le_bytes().to_vec();
    for name in names {
        let units: Vec<u16> = name.encode_utf16().collect();
        bytes.extend_from_slice(&u32::try_from(units.len()).unwrap().to_le_bytes());
        for unit in units {
            bytes.extend_from_slice(&unit.to_le_bytes());
        }
    }
    bytes.extend_from_slice(&hole_type.to_le_bytes());
    bytes
}
fn extent_payload(controls: &[u8], saved: bool) -> Vec<u8> {
    let mut bytes = vec![0, 1];
    bytes.extend_from_slice(&u32::from(saved).to_le_bytes());
    if saved {
        for text in [
            "SavedHoleDepthInNonDistanceExtentsCase",
            "IntrinsicMetaTypedouble",
        ] {
            bytes.extend_from_slice(&u32::try_from(text.len()).unwrap().to_le_bytes());
            bytes.extend_from_slice(text.as_bytes());
        }
        bytes.extend_from_slice(&1.0_f64.to_le_bytes());
    }
    bytes.extend_from_slice(controls);
    bytes
}

#[test]
fn an_older_hole_reads_its_type_and_its_direction_control() {
    let block = |controls: &[u8], names: &[u8], hole_type: u32, control: u8| {
        let mut bytes = controls.to_vec();
        bytes.extend_from_slice(&1_u32.to_le_bytes());
        bytes.extend_from_slice(names);
        bytes.extend_from_slice(&hole_type.to_le_bytes());
        bytes.push(control);
        extent_payload(&bytes, false)
    };
    for (hole_type, control) in [(0, 0), (1, 0), (2, 1)] {
        for (bytes, layout) in [
            (block(&[1, 1, 0], &[], hole_type, control), LEGACY),
            (block(&[1, 1, 0, 0], &[0; 16], hole_type, control), BARE),
        ] {
            let extent = super::hole_extent_payload(&bytes, 0, layout).unwrap();
            let read = extent.hole_type.unwrap();
            assert_eq!(read.value, hole_type);
            assert_eq!(usize::try_from(read.offset).unwrap(), bytes.len() - 5);
            let read = extent.direction_control.unwrap();
            assert_eq!(read.value, control);
            assert_eq!(usize::try_from(read.offset).unwrap(), bytes.len() - 1);
        }
    }
    for (bytes, layout) in [
        (block(&[1, 1, 0], &[], 3, 0), LEGACY),
        (block(&[1, 1, 0, 0], &[0; 16], 3, 0), BARE),
    ] {
        let extent = super::hole_extent_payload(&bytes, 0, layout).unwrap();
        assert!(extent.hole_type.is_none() && extent.direction_control.is_none());
    }
}
#[test]
fn hole_type_metadata_roundtrips_and_rejects_an_unknown_type() {
    use cadmpeg_f3d_native::records::feature::hole::DesignHoleExtent;
    let legacy: DesignHoleExtent =
        json::from_value(cadmpeg_core::json!({"extent_control":0})).unwrap();
    assert_eq!(legacy.hole_type, None);
    for value in [0, 1, 2] {
        let encoded =
            cadmpeg_core::json!({"extent_control":0,"hole_type":{"value":value,"offset":17}});
        let extent: DesignHoleExtent = json::from_value(encoded.clone()).unwrap();
        assert_eq!(extent.hole_type.as_ref().unwrap().value, value);
        assert_eq!(json::to_value(extent).unwrap(), encoded);
    }
    assert!(json::from_value::<DesignHoleExtent>(
        cadmpeg_core::json!({"hole_type":{"value":3,"offset":17}})
    )
    .is_err());
}
#[test]
fn a_sizing_name_longer_than_the_bound_reads_no_direction() {
    let long = "M".repeat(super::MAX_HOLE_STANDARD_NAME + 1);
    for (names, read) in [
        (["Ansi", "Normal", &long[1..], "Screw"], true),
        (["Ansi", "Normal", long.as_str(), "Screw"], false),
    ] {
        let mut controls = vec![0, 0, 0, 0, 1, 1, 0, 1];
        controls.extend_from_slice(&standard_block(names, 0));
        controls.push(1);
        let extent =
            super::hole_extent_payload(&extent_payload(&controls, false), 0, WORDED).unwrap();
        assert_eq!(extent.direction_control.is_some(), read);
    }
}

#[test]
fn type_versions_5_to_7_store_a_word_before_the_extent_controls() {
    for worded in 5..=7 {
        assert_eq!(super::extent_layout(worded), Some(WORDED), "{worded}");
    }
    for unread in [2, 8] {
        assert_eq!(super::extent_layout(unread), None, "{unread}");
    }
}

#[test]
fn a_hole_of_type_version_6_reads_its_extent_after_a_nonzero_word() {
    let mut bytes = Vec::new();
    indexed_header(&mut bytes, *b"256", 1);
    bytes.extend_from_slice(&[0; 8]);
    bytes.extend_from_slice(&extent_payload(&[9, 8, 7, 6, 1, 1, 1, 0], true));
    bytes.extend_from_slice(&1u32.to_le_bytes());
    bytes.push(1);
    bytes.extend_from_slice(&3u32.to_le_bytes());
    bytes.extend_from_slice(&[0; 6]);
    bytes.extend_from_slice(&u32::MAX.to_le_bytes());
    lp_utf16(&mut bytes, "Hole");
    let mut tail = [0; 78];
    tail[..4].copy_from_slice(&1u32.to_le_bytes());
    tail[31..35].copy_from_slice(&u32::MAX.to_le_bytes());
    bytes.extend_from_slice(&tail);
    indexed_header(&mut bytes, *b"257", 1);
    let records = crate::design::test_support::indexed_record_offsets_for_test(&bytes);
    let scope = crate::design::decode::scopes::parameter_scope::parse_parameter_scope(
        &bytes,
        &records,
        1,
        &"256".to_owned().try_into().unwrap(),
        0,
    )
    .unwrap()
    .unwrap();
    let extent = super::hole_extent(&bytes, &scope, Some(6)).unwrap();
    assert_eq!(
        extent.leading_word.map(|word| word.value),
        Some(0x0607_0809)
    );
    assert_eq!(extent.extent_control, Some(1));
    assert_eq!(
        extent
            .saved_non_distance_depth
            .map(|depth| depth.value.get()),
        Some(1.0)
    );
    assert_eq!(super::hole_extent(&bytes, &scope, Some(8)), None);
}
