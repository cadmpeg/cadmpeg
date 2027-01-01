// SPDX-License-Identifier: Apache-2.0
//! The settings record of a `PathPattern` in both spellings of its references
//! and in both type versions.

use super::super::path_pattern::exact_path_pattern_settings;
use crate::design::test_support::indexed_record_offsets_for_test;
use crate::layout::path_pattern_settings as settings;
use crate::test_support::{design_type_row, indexed_header, optional_reference};
use cadmpeg_core::decode::u64_from_index;
use cadmpeg_f3d_native::records::feature::patterns::{
    DesignPathPatternSettings, PATH_PATTERN_EARLY_SETTINGS_VERSION, PATH_PATTERN_SETTINGS_TYPE,
    PATH_PATTERN_START_TYPE,
};
use cadmpeg_f3d_native::records::feature::scope::{DesignFeatureKind, DesignParameterScope};

const SCOPE: u32 = 90;
const COUNT_OWNER: u32 = 91;
const DISTANCE_OWNER: u32 = 92;
const PATH_GROUP: u32 = 93;
const START: u32 = 94;
const SETTINGS: u32 = 95;
const TYPE: &str = "11111111-2222-3333-4444-555555555555";

fn read(version: u32, typed: bool, suppressed: &[u32]) -> Option<DesignPathPatternSettings> {
    let reference = |bytes: &mut Vec<u8>, record: u32| {
        optional_reference(bytes, u64::from(record), typed.then_some(TYPE));
    };
    let early = version == PATH_PATTERN_EARLY_SETTINGS_VERSION;
    let mut bytes = Vec::new();
    indexed_header(&mut bytes, *b"300", SCOPE);
    bytes.extend([0; 10]);
    reference(&mut bytes, SETTINGS);
    let prefix_end = bytes.len();
    bytes.extend([0; 160]);
    let paired_at = bytes.len();
    indexed_header(&mut bytes, *b"262", SCOPE);

    indexed_header(&mut bytes, *b"301", SETTINGS);
    bytes.extend([0; settings::COUNT_OWNER_REFERENCE - 11]);
    reference(&mut bytes, COUNT_OWNER);
    bytes.extend([0; settings::DISTANCE_OWNER_REFERENCE - settings::COUNT_OWNER_REFERENCE - 11]);
    reference(&mut bytes, DISTANCE_OWNER);
    bytes.extend([0; settings::SETTINGS_MARKER - settings::DISTANCE_OWNER_REFERENCE - 11]);
    bytes.extend([settings::SETTINGS_MARKER_VALUE, 1, 0, 1]);
    reference(&mut bytes, PATH_GROUP);
    bytes.extend(1.5_f64.to_le_bytes());
    reference(&mut bytes, DISTANCE_OWNER);
    reference(&mut bytes, START);
    if !early {
        bytes.extend(0.25_f64.to_le_bytes());
    }
    bytes.extend(1_u32.to_le_bytes());
    reference(&mut bytes, PATH_GROUP);
    if early {
        bytes.extend(1_u32.to_le_bytes());
        bytes.extend([0; 4]);
    } else {
        bytes.extend([0; 8]);
        bytes.extend(1_u32.to_le_bytes());
        bytes.extend([0; 4]);
        bytes.extend([0xff; 4]);
    }
    bytes.push(1);
    bytes.extend(1_u32.to_le_bytes());
    bytes.extend([0; 16]);
    bytes.extend(1_u32.to_le_bytes());
    reference(&mut bytes, PATH_GROUP);
    for record in [COUNT_OWNER, SCOPE, PATH_GROUP] {
        reference(&mut bytes, record);
    }
    bytes.extend(u32::try_from(suppressed.len()).unwrap().to_le_bytes());
    for key in suppressed {
        bytes.extend(key.to_le_bytes());
    }
    indexed_header(&mut bytes, *b"302", SETTINGS + 1);

    indexed_header(&mut bytes, *b"303", START);
    bytes.extend([0; 10]);
    for value in [0.75_f64, 0.0, 1.0, 2.0, 3.0] {
        bytes.extend(value.to_le_bytes());
    }
    bytes.extend([0; 8]);
    indexed_header(&mut bytes, *b"304", START + 20);

    let mut scope = DesignParameterScope::try_empty(
        "generated:path-pattern#90",
        DesignFeatureKind::PathPattern,
        SCOPE,
    )
    .unwrap();
    scope
        .try_edit(|draft| {
            draft.byte_offset = 0;
            draft.frame_length = u64_from_index(paired_at);
            draft.reference_count_offset = u64_from_index(prefix_end);
            draft.paired_byte_offset = u64_from_index(paired_at);
            draft.reference_members =
                cadmpeg_f3d_native::records::identity::ReferenceRun::unlocated(vec![
                    COUNT_OWNER,
                    DISTANCE_OWNER,
                    PATH_GROUP,
                    START,
                ]);
            draft.layout_fixture_references();
            draft.layout_fixture_tail();
        })
        .unwrap();
    let row = design_type_row(PATH_PATTERN_SETTINGS_TYPE.0, version, "Fusion", &[SETTINGS]);
    let start_row = design_type_row(PATH_PATTERN_START_TYPE.0, 0, "Fusion", &[START]);
    let records = indexed_record_offsets_for_test(&bytes);
    exact_path_pattern_settings(
        &bytes,
        &records,
        &scope,
        &[(301, &row), (303, &start_row)].into_iter().collect(),
    )
}

#[test]
fn path_pattern_settings_read_both_reference_forms_and_the_suppressed_instances() {
    for typed in [false, true] {
        for suppressed in [&[][..], &[2], &[2, 5]] {
            assert_settings(PATH_PATTERN_SETTINGS_TYPE.1, typed, suppressed, Some(0.25));
        }
    }
}

#[test]
fn early_path_pattern_settings_hold_no_start_fraction() {
    for typed in [false, true] {
        for suppressed in [&[][..], &[2], &[2, 5]] {
            assert_settings(PATH_PATTERN_EARLY_SETTINGS_VERSION, typed, suppressed, None);
        }
    }
}

#[track_caller]
fn assert_settings(version: u32, typed: bool, suppressed: &[u32], fraction: Option<f64>) {
    let read = read(version, typed, suppressed).expect("the settings");
    assert_eq!(read.settings_record_index, Some(SETTINGS), "typed {typed}");
    assert!(!read.assumed_frame);
    assert_eq!(
        read.first_distance.map(|value| value.value.get()),
        Some(1.5)
    );
    assert_eq!(read.start_fraction.map(|value| value.value.get()), fraction);
    assert_eq!(read.start_record_index, Some(START));
    assert_eq!(
        read.start_parameter.map(|value| value.value.get()),
        Some(0.75)
    );
    assert_eq!(read.compute_option.map(|value| value.value), Some(1));
    assert_eq!(read.total_extent.map(|value| value.value), Some(true));
    assert_eq!(read.flipped.map(|value| value.value), Some(true));
    assert_eq!(read.path_oriented.map(|value| value.value), Some(false));
    assert_eq!(read.symmetric.map(|value| value.value), Some(true));
    assert_eq!(read.path_group_record_index, Some(PATH_GROUP));
    let keys = read.suppressed.map(|keys| keys.value).unwrap_or_default();
    assert_eq!(keys, suppressed);
}
