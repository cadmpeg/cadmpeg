// SPDX-License-Identifier: Apache-2.0
use cadmpeg_core::serde_erase::json;
const WORDED: super::ExtentLayout = super::ExtentLayout {
    leading_word: true,
    control: true,
};
/// The block after the extent controls of type versions 5 and 7: u32 `1`,
/// four counted UTF-16 names, and the u32 hole type.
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
fn hole_type_metadata_roundtrips_and_rejects_an_unknown_type() {
    use crate::records::feature::hole::DesignHoleExtent;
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
