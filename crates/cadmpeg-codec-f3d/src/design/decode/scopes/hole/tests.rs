// SPDX-License-Identifier: Apache-2.0

use super::exact_hole_construction as exact_hole_construction_with_ctx;
use crate::design::decode::meta::StreamTypes;
use crate::test_support::{indexed_header, lp_utf16};
use cadmpeg_core::serde_erase::json;
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
use cadmpeg_f3d_native::records::feature::work_geometry::POINT_DIRECTION_TYPE_GUID;

const EPS_HOLE_TEST_VALUE: f64 = 1.0e-12;

fn exact_hole_construction(
    bytes: &[u8],
    records: &crate::metastream::IndexedRecordOffsets,
    scope: &DesignParameterScope,
    stream_types: &crate::design::decode::meta::StreamTypes<'_>,
) -> Option<cadmpeg_f3d_native::records::feature::hole::DesignHoleConstruction> {
    crate::test_support::with_decode_context(|ctx| {
        exact_hole_construction_with_ctx(
            ctx,
            bytes,
            records,
            scope,
            stream_types,
            &cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind::Hole,
        )
    })
    .unwrap()
    .map(|hole| hole.construction)
}

fn assert_f64_array<const N: usize>(actual: [f64; N], expected: [f64; N]) {
    for (actual, expected) in actual.into_iter().zip(expected) {
        assert!((actual - expected).abs() < EPS_HOLE_TEST_VALUE);
    }
}

fn hole_point_stream_version(version: u32) -> (Vec<u8>, DesignParameterScope, usize, usize) {
    hole_point_stream_tail(version, if version == 1 { &[0x55; 13] } else { &[] })
}

fn hole_point_stream_tail(
    version: u32,
    class_tail: &[u8],
) -> (Vec<u8>, DesignParameterScope, usize, usize) {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&3u32.to_le_bytes());
    bytes.extend_from_slice(b"282");
    bytes.extend_from_slice(&55u32.to_le_bytes());
    bytes.extend_from_slice(&[0; 8]);
    bytes.extend_from_slice(&[0, 0]);
    bytes.extend_from_slice(&7u32.to_le_bytes());
    let position_at = bytes.len();
    for value in [1.25_f64, -2.5, 3.75] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    for value in [0.0_f64, 0.0, 1.0] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    for value in [0.125_f64, -0.25] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes.extend_from_slice(&19u32.to_le_bytes());
    if version == 4 {
        bytes.push(0x7f);
    }
    if matches!(version, 2 | 4) {
        for value in [-1.0_f64, -1.0, -1.0] {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
    }
    bytes.extend_from_slice(&1u32.to_le_bytes());
    let input_reference_at = bytes.len();
    bytes.push(1);
    bytes.extend_from_slice(&378u64.to_le_bytes());
    bytes.extend_from_slice(&[0; 2]);
    bytes.extend_from_slice(class_tail);
    bytes.extend_from_slice(&3u32.to_le_bytes());
    bytes.extend_from_slice(b"259");
    bytes.extend_from_slice(&55u32.to_le_bytes());

    let mut scope = DesignParameterScope::try_empty(
        "generated:hole#0",
        cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind::Hole,
        12,
    )
    .unwrap();
    scope
        .try_edit(|draft| {
            draft.reference_members = {
                let mut values: Vec<u32> = draft.reference_members.values().copied().collect();
                values.push(55);
                cadmpeg_f3d_native::records::identity::ReferenceRun::unlocated(values)
            };
            draft.layout_fixture_frame();
        })
        .unwrap();
    (bytes, scope, position_at, input_reference_at)
}

fn point_data_frame(
    bytes: &mut Vec<u8>,
    record_index: u32,
    position: [f64; 3],
    reference_type: u32,
) {
    indexed_header(bytes, *b"325", record_index);
    bytes.extend_from_slice(&[0; 10]);
    bytes.extend_from_slice(&0i32.to_le_bytes());
    bytes.extend_from_slice(&[0; 16]);
    bytes.push(0);
    for value in position {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes.extend_from_slice(&reference_type.to_le_bytes());
    for _ in 0..3 {
        bytes.extend_from_slice(&(-1.0_f64).to_le_bytes());
    }
    bytes.extend_from_slice(&1u32.to_le_bytes());
    bytes.push(1);
    bytes.extend_from_slice(&90u64.to_le_bytes());
    bytes.extend_from_slice(&[0; 2]);
    indexed_header(bytes, *b"259", record_index);
}

fn with_point_records(
    scope: &mut DesignParameterScope,
    bytes: &mut Vec<u8>,
    frames: &[(u32, [f64; 3], u32)],
) {
    for (record_index, position, reference_type) in frames {
        point_data_frame(bytes, *record_index, *position, *reference_type);
    }
    scope
        .try_edit(|draft| {
            let mut values: Vec<u32> = draft.reference_members.values().copied().collect();
            values.extend(frames.iter().map(|frame| frame.0));
            draft.reference_members =
                cadmpeg_f3d_native::records::identity::ReferenceRun::unlocated(values);
            draft.layout_fixture_frame();
        })
        .unwrap();
}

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

const LOCATOR_TYPE: &str = "2E3AC990-483D-4A55-8662-C064B976A957";
const OWNER_LOCATOR: u32 = 140;
const SOURCE_LOCATOR: u32 = 141;

/// A sketch-point Hole whose carrier of type version `version` and version-3
/// point record name the locators `references` after their inputs. The locators
/// have the poses of [`crate::test_support::direction_frame::located_direction`].
/// `repeated` is a further locator record.
fn located_hole(
    version: u32,
    references: [Option<u32>; 2],
    repeated: Option<(u32, [[f64; 4]; 4])>,
) -> cadmpeg_f3d_native::records::feature::hole::DesignHoleConstruction {
    use crate::test_support::direction_frame::{push_locator, Locator};
    let mut pair = Vec::new();
    for reference in references {
        match reference {
            Some(record) => {
                crate::test_support::push_reference_u64(&mut pair, u64::from(record));
            }
            None => pair.push(0),
        }
    }
    let (mut bytes, mut scope, position_at, _) = hole_point_stream_tail(version, &pair);
    bytes[position_at..position_at + 24].fill(0);
    bytes[position_at + 64..position_at + 68].copy_from_slice(&13_u32.to_le_bytes());
    with_point_records(&mut scope, &mut bytes, &[(70, [0.3, 0.5, 0.7], 10)]);
    let paired_header = bytes.len() - 11;
    bytes.splice(paired_header..paired_header, pair);
    for (record, rows) in [
        (
            OWNER_LOCATOR,
            [
                [1.0, 0.0, 0.0, 5.0],
                [0.0, 0.0, -1.0, 0.0],
                [0.0, 1.0, 0.0, 0.0],
                [0.0, 0.0, 0.0, 1.0],
            ],
        ),
        (
            SOURCE_LOCATOR,
            [
                [0.0, 0.0, 1.0, 10.0],
                [0.0, 1.0, 0.0, 0.0],
                [-1.0, 0.0, 0.0, 0.0],
                [0.0, 0.0, 0.0, 1.0],
            ],
        ),
    ]
    .into_iter()
    .chain(repeated)
    {
        let locator = Locator {
            prefix: Some(3),
            table: Some(20),
            pose: Some(rows),
        };
        push_locator(&mut bytes, record, 12, locator);
    }
    indexed_header(&mut bytes, *b"257", SOURCE_LOCATOR + 1);
    let records = crate::design::test_support::indexed_record_offsets_for_test(&bytes);
    exact_hole_construction(
        &bytes,
        &records,
        &scope,
        &StreamTypes::from_iter([
            (55_u64, (POINT_DIRECTION_TYPE_GUID, version)),
            (70_u64, (super::POINT_DATA_TYPE_GUID, 3)),
            (u64::from(OWNER_LOCATOR), (LOCATOR_TYPE, 5)),
            (u64::from(SOURCE_LOCATOR), (LOCATOR_TYPE, 5)),
        ]),
    )
    .expect("a hole with its point record")
}

#[test]
fn a_hole_and_its_point_record_name_the_frames_of_their_numbers() {
    use crate::test_support::direction_frame::{assumed_direction, located_direction};
    use cadmpeg_f3d_native::records::feature::direction_frame::DesignDirectionFrame;
    let both = [Some(OWNER_LOCATOR), Some(SOURCE_LOCATOR)];
    for (version, references, frame, point_frame) in [
        (4, both, located_direction(), located_direction()),
        (1, both, assumed_direction(), located_direction()),
        (
            4,
            [None, None],
            DesignDirectionFrame::Owner,
            DesignDirectionFrame::Owner,
        ),
        (
            4,
            [Some(OWNER_LOCATOR), None],
            DesignDirectionFrame::Unread,
            DesignDirectionFrame::Unread,
        ),
    ] {
        let hole = located_hole(version, references, None);
        assert_eq!(hole.frame, frame);
        let [location] = hole.locations.as_slice() else {
            panic!("one point record")
        };
        assert_eq!(location.frame, point_frame);
        // The native record keeps the stored numbers.
        assert_f64_array(
            location.position.map(cadmpeg_ir::scalar::FiniteReal::get),
            [0.3, 0.5, 0.7],
        );
        let points = hole.entry_points().unwrap();
        let expected = if references == both {
            [5.7, -0.3, -0.5]
        } else {
            [0.3, 0.5, 0.7]
        };
        assert_f64_array(points[0].map(cadmpeg_ir::scalar::FiniteReal::get), expected);
    }
}

/// Two records with the index of the first locator state two poses.
#[test]
fn a_locator_with_two_frames_gives_no_pose() {
    use cadmpeg_f3d_native::records::feature::direction_frame::DesignDirectionFrame;
    let other = [
        [1.0, 0.0, 0.0, 8.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ];
    let both = [Some(OWNER_LOCATOR), Some(SOURCE_LOCATOR)];
    let hole = located_hole(4, both, Some((OWNER_LOCATOR, other)));
    assert_eq!(hole.frame, DesignDirectionFrame::Unread);
    let [location] = hole.locations.as_slice() else {
        panic!("one point record")
    };
    assert_eq!(location.frame, DesignDirectionFrame::Unread);
}

#[test]
fn an_older_carrier_without_a_reference_pair_names_no_locators() {
    let (bytes, scope, _, _) = hole_point_stream_version(1);
    let records = crate::design::test_support::indexed_record_offsets_for_test(&bytes);
    let types = StreamTypes::from_iter([(55_u64, (POINT_DIRECTION_TYPE_GUID, 1))]);
    let hole = exact_hole_construction(&bytes, &records, &scope, &types).unwrap();
    assert_eq!(
        hole.frame,
        cadmpeg_f3d_native::records::feature::direction_frame::DesignDirectionFrame::Unstated
    );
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

#[test]
fn a_hole_accepts_a_lowercase_point_direction_type_guid() {
    let (bytes, scope, _, _) = hole_point_stream_version(4);
    let records = crate::design::test_support::indexed_record_offsets_for_test(&bytes);
    let mut types = StreamTypes::default();
    let lower = POINT_DIRECTION_TYPE_GUID.to_ascii_lowercase();
    types.insert(55, (lower.as_str(), 4));
    assert!(exact_hole_construction(&bytes, &records, &scope, &types).is_some());
}

#[test]
fn a_hole_keeps_the_places_beside_an_unread_point_record_only_for_sketch_points() {
    // The carrier reference type at this offset: 13 places one Hole on each
    // sketch point, 19 is a face point whose rules read every location.
    for (carrier, kept_records) in [(13_u32, &[70_u32][..]), (19, &[])] {
        let (mut bytes, mut scope, position_at, _) = hole_point_stream_version(4);
        bytes[position_at + 64..position_at + 68].copy_from_slice(&carrier.to_le_bytes());
        // Record 71 is registered as point data and has no frame.
        with_point_records(&mut scope, &mut bytes, &[(70, [0.3, 0.5, 0.7], 10)]);
        scope
            .try_edit(|draft| {
                let mut values: Vec<u32> = draft.reference_members.values().copied().collect();
                values.push(71);
                draft.reference_members =
                    cadmpeg_f3d_native::records::identity::ReferenceRun::unlocated(values);
                draft.layout_fixture_frame();
            })
            .unwrap();
        let records = crate::design::test_support::indexed_record_offsets_for_test(&bytes);
        let types = StreamTypes::from_iter([
            (55_u64, (POINT_DIRECTION_TYPE_GUID, 4)),
            (70_u64, (super::POINT_DATA_TYPE_GUID, 3)),
            (71_u64, (super::POINT_DATA_TYPE_GUID, 3)),
        ]);
        let hole = exact_hole_construction(&bytes, &records, &scope, &types).unwrap();
        let kept = hole.locations.iter().map(|location| location.record_index);
        assert_eq!(kept.collect::<Vec<_>>(), kept_records, "carrier {carrier}");
    }
}

#[test]
fn a_vertex_input_with_a_tracked_identity_names_a_design_record() {
    const TRACKED: &str =
        crate::design::decode::operands::work_constructions::TRACKED_ENTITY_IDENTITY_TYPE_GUID;
    const SELECTION: u32 = 90;
    const IDENTITY: u32 = 92;
    const POINT: u32 = 640;
    let null_pair = [0; 2];
    let (mut bytes, mut scope, position_at, _) = hole_point_stream_tail(4, &null_pair);
    bytes[position_at..position_at + 24].fill(0);
    bytes[position_at + 64..position_at + 68].copy_from_slice(&13_u32.to_le_bytes());
    with_point_records(&mut scope, &mut bytes, &[(70, [0.3, 0.5, 0.7], 10)]);
    let paired_header = bytes.len() - 11;
    bytes.splice(paired_header..paired_header, null_pair);
    indexed_header(&mut bytes, *b"379", SELECTION);
    bytes.extend_from_slice(&[0; 10]);
    crate::test_support::push_reference_u64(&mut bytes, u64::from(IDENTITY));
    indexed_header(&mut bytes, *b"259", SELECTION);
    indexed_header(&mut bytes, *b"261", IDENTITY);
    bytes.extend_from_slice(&[0; 10]);
    bytes.extend_from_slice(&u64::from(POINT).to_le_bytes());
    indexed_header(&mut bytes, *b"257", IDENTITY + 1);
    let records = crate::design::test_support::indexed_record_offsets_for_test(&bytes);
    let named = |identity_type: &str| {
        let hole = exact_hole_construction(
            &bytes,
            &records,
            &scope,
            &StreamTypes::from_iter([
                (55_u64, (POINT_DIRECTION_TYPE_GUID, 4)),
                (70_u64, (super::POINT_DATA_TYPE_GUID, 3)),
                (u64::from(SELECTION), (super::FACE_SELECTION_TYPE_GUID, 1)),
                (u64::from(IDENTITY), (identity_type, 0)),
            ]),
        )
        .expect("a hole with its point record");
        let [location] = hole.locations.as_slice() else {
            panic!("one location")
        };
        location.vertex_record
    };
    assert_eq!(named(TRACKED), Some(POINT));
    assert_eq!(named("11111111-2222-3333-4444-555555555555"), None);
}
