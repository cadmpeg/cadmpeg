// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::decode::u64_from_index;

use super::direct_joint_origin_frame;
use crate::design::test_support::indexed_record_offsets_for_test;
use crate::layout::named_parameter_scope_tail as named_tail;
use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use crate::records::identity::{Located, ReferenceRun};

const MATRIX: [[f64; 4]; 4] = [
    [0.0, -1.0, 0.0, 1.5],
    [1.0, 0.0, 0.0, -2.0],
    [0.0, 0.0, 1.0, 0.25],
    [0.0, 0.0, 0.0, 1.0],
];

#[test]
fn standalone_joint_origin_requires_the_typed_placement_and_scope_backlink() {
    const OWNER: u32 = 23;
    const CARRIER: u32 = 24;
    const CONSTRUCTION: u32 = 81;
    const EPS: f64 = 1.0e-12;
    let matrix = MATRIX;
    for (scope_length, carrier_length, construction_reference, suffix, version, admitted) in [
        (315, 369, 45, &[0, 0, 0, 0][..], 6, true),
        (398, 391, 45, &[0, 0, 0, 0][..], 6, true),
        (403, 412, 46, &[0, 0, 1, 0][..], 8, true),
        (355, 388, 49, &[0; 9][..], 16, true),
        (355, 399, 49, &[0; 9][..], 16, true),
        (403, 410, 49, &[0; 9][..], 16, true),
        (403, 421, 49, &[0; 9][..], 16, true),
        (403, 432, 49, &[0; 9][..], 16, false),
    ] {
        for (source_kind, label) in [
            ("JointOrigin", None),
            ("Ursprung der Verbindung", None),
            ("JointOrigin", Some("Pin frame")),
            ("Ursprung der Verbindung", Some("Pin frame")),
        ] {
            let kind_delta =
                2 * (source_kind.encode_utf16().count() - "JointOrigin".encode_utf16().count());
            let tail_delta = label.map_or(0, |text| {
                named_tail::LEN - 72 + 2 * text.encode_utf16().count()
            });
            let scope_length = scope_length + kind_delta + tail_delta;
            let mut scope = DesignParameterScope::empty(
                "f3d:Design/BulkStream.dat:design-parameter-scope#0",
                DesignFeatureKind::JointOrigin,
                OWNER,
            );
            scope
                .try_edit(|draft| {
                    draft.reference_members = ReferenceRun::unlocated(vec![CARRIER, CONSTRUCTION]);
                    draft.layout_fixture_references();
                    draft.frame_length = u64_from_index(scope_length);
                    draft.paired_byte_offset = draft.byte_offset + draft.frame_length;
                    draft.layout_fixture_tail();
                    if let Some(value) = label {
                        draft.feature_ordinal_offset -= u64_from_index(tail_delta);
                        draft.label = Some(Located {
                            value: value.to_owned(),
                            offset: draft.feature_ordinal_offset
                                + u64_from_index(named_tail::LABEL_LENGTH + size_of::<u32>()),
                        });
                    }
                })
                .unwrap();
            scope.source_kind = (source_kind != "JointOrigin").then(|| source_kind.to_owned());
            let types = crate::design::decode::meta::StreamTypes::from_iter([
                (
                    u64::from(OWNER),
                    ("02E8AA49-08B8-439C-A8C7-221BE20143D8", 2),
                ),
                (
                    u64::from(CARRIER),
                    ("7B6C3C2D-4096-4E6D-B225-699E8C2D9355", version),
                ),
            ]);
            let start = scope_length + 30;
            let end = start + carrier_length;
            let backlink = end - 11;
            let suffix_offset = construction_reference + 11;
            let matrix_offset = suffix_offset + suffix.len();
            let mut bytes = vec![0; end + 22];
            for (at, class_tag, record_index) in [
                (start, b"153", CARRIER),
                (end, b"249", CARRIER),
                (end + 11, b"301", CONSTRUCTION),
            ] {
                bytes[at..at + 4].copy_from_slice(&3u32.to_le_bytes());
                bytes[at + 4..at + 7].copy_from_slice(class_tag);
                bytes[at + 7..at + 11].copy_from_slice(&record_index.to_le_bytes());
            }
            for (at, record_index) in [
                (start + construction_reference, CONSTRUCTION),
                (backlink, OWNER),
            ] {
                bytes[at] = 1;
                bytes[at + 1..at + 5].copy_from_slice(&record_index.to_le_bytes());
            }
            let inputs = u32::try_from(carrier_length.saturating_sub(377) / 11).unwrap();
            let input_at = |input: u32| start + 289 + 11 * usize::try_from(input).unwrap();
            if version == 16 {
                bytes[start + 48] = 1;
                bytes[start + 285..start + 289].copy_from_slice(&inputs.to_le_bytes());
                for input in 0..inputs {
                    bytes[input_at(input)] = 1;
                    bytes[input_at(input) + 1..input_at(input) + 5]
                        .copy_from_slice(&CONSTRUCTION.to_le_bytes());
                }
            }
            bytes[start + suffix_offset..start + matrix_offset].copy_from_slice(suffix);
            for (index, value) in matrix.into_iter().flatten().enumerate() {
                let at = start + matrix_offset + index * size_of::<f64>();
                bytes[at..at + size_of::<f64>()].copy_from_slice(&value.to_le_bytes());
            }
            let records = indexed_record_offsets_for_test(&bytes);
            assert!(direct_joint_origin_frame(
                &bytes,
                &records,
                &scope,
                &crate::design::decode::meta::StreamTypes::default()
            )
            .is_none());
            let other_version = if version == 16 { 6 } else { 16 };
            let other_types = crate::design::decode::meta::StreamTypes::from_iter([
                (
                    u64::from(OWNER),
                    ("02E8AA49-08B8-439C-A8C7-221BE20143D8", 2),
                ),
                (
                    u64::from(CARRIER),
                    ("7B6C3C2D-4096-4E6D-B225-699E8C2D9355", other_version),
                ),
            ]);
            assert!(direct_joint_origin_frame(&bytes, &records, &scope, &other_types).is_none());
            if !admitted {
                assert!(direct_joint_origin_frame(&bytes, &records, &scope, &types).is_none());
                continue;
            }
            let (frame, carrier) =
                direct_joint_origin_frame(&bytes, &records, &scope, &types).unwrap();
            assert_eq!(carrier.frame_length, u64_from_index(carrier_length));
            assert_eq!(
                frame.transform_offset,
                u64_from_index(start + matrix_offset)
            );
            assert_eq!(
                frame.reference,
                Some((
                    CONSTRUCTION,
                    u64_from_index(start + construction_reference + 1)
                ))
            );
            for (actual, expected) in frame
                .transform
                .rows()
                .into_iter()
                .flatten()
                .zip(matrix.into_iter().flatten())
            {
                assert!((actual - expected).abs() < EPS);
            }

            let mut malformed = bytes.clone();
            malformed[start + matrix_offset..][..size_of::<f64>()]
                .copy_from_slice(&f64::NAN.to_le_bytes());
            let malformed_records = indexed_record_offsets_for_test(&malformed);
            assert!(
                direct_joint_origin_frame(&malformed, &malformed_records, &scope, &types).is_none()
            );
            let mut unpaired = bytes.clone();
            unpaired[end..end + 11].fill(0);
            let unpaired_records = indexed_record_offsets_for_test(&unpaired);
            assert!(
                direct_joint_origin_frame(&unpaired, &unpaired_records, &scope, &types).is_none()
            );
            if version == 16 {
                bytes[start + 48] = 0;
                assert!(direct_joint_origin_frame(&bytes, &records, &scope, &types).is_none());
                bytes[start + 48] = 1;
                let length_selected = [399, 421].contains(&carrier_length);
                for count in [0, inputs - 1, inputs + 1] {
                    bytes[start + 285..start + 289].copy_from_slice(&count.to_le_bytes());
                    assert_eq!(
                        direct_joint_origin_frame(&bytes, &records, &scope, &types).is_some(),
                        length_selected,
                        "{carrier_length} with count {count}"
                    );
                }
                bytes[start + 285..start + 289].copy_from_slice(&inputs.to_le_bytes());
                for input in 0..inputs {
                    bytes[input_at(input)] = 0;
                    assert_eq!(
                        direct_joint_origin_frame(&bytes, &records, &scope, &types).is_some(),
                        length_selected,
                        "{carrier_length} with unmarked input {input}"
                    );
                    bytes[input_at(input)] = 1;
                }
            }
            for invalid_byte in [
                start + 11,
                start + construction_reference,
                start + suffix_offset + 2,
                backlink + 1,
                end - 1,
                end + 7,
            ] {
                bytes[invalid_byte] ^= 1;
                let records = indexed_record_offsets_for_test(&bytes);
                assert!(direct_joint_origin_frame(&bytes, &records, &scope, &types).is_none());
                bytes[invalid_byte] ^= 1;
            }
        }
    }
}

const SCOPE: u32 = 23;
const CARRIER: u32 = 24;
const CONSTRUCTION: u32 = 81;
const SCOPE_LENGTH: usize = 375;
const CARRIER_START: usize = SCOPE_LENGTH + 30;
const JOINT_ORIGIN: (&str, u32) = ("02E8AA49-08B8-439C-A8C7-221BE20143D8", 2);
const COORDINATE_SYSTEM: (&str, u32) = ("4AE62DA3-1846-4C99-8B7F-41F09A397353", 0);

/// A scope of `kind` whose first reference names a carrier.
fn placed_scope(kind: DesignFeatureKind) -> DesignParameterScope {
    let mut scope = DesignParameterScope::empty(
        "f3d:Design/BulkStream.dat:design-parameter-scope#0",
        kind,
        SCOPE,
    );
    scope
        .try_edit(|draft| {
            draft.reference_members = ReferenceRun::unlocated(vec![CARRIER, CONSTRUCTION]);
            draft.layout_fixture_references();
            draft.frame_length = u64_from_index(SCOPE_LENGTH);
            draft.paired_byte_offset = draft.byte_offset + draft.frame_length;
            draft.layout_fixture_tail();
        })
        .unwrap();
    scope
}

/// A version-16 placement carrier at `CARRIER_START`, whose count of `inputs`
/// references is `input_count` bytes into the carrier.
fn counted_carrier(input_count: usize, inputs: u32) -> Vec<u8> {
    let run = 11 * usize::try_from(inputs).unwrap();
    let length = input_count + 4 + run + 77 + 11;
    let mut carrier = Vec::new();
    crate::test_support::indexed_header(&mut carrier, *b"153", CARRIER);
    carrier.resize(48, 0);
    carrier.push(1);
    crate::test_support::push_marked_reference(&mut carrier, CONSTRUCTION);
    carrier.resize(69, 0);
    for value in MATRIX.into_iter().flatten() {
        carrier.extend_from_slice(&value.to_le_bytes());
    }
    carrier.resize(input_count, 0);
    carrier.extend_from_slice(&inputs.to_le_bytes());
    for _ in 0..inputs {
        crate::test_support::push_marked_reference(&mut carrier, CONSTRUCTION);
    }
    carrier.resize(length - 11, 0);
    crate::test_support::push_marked_reference(&mut carrier, SCOPE);
    let mut bytes = vec![0; CARRIER_START];
    bytes.extend_from_slice(&carrier);
    crate::test_support::indexed_header(&mut bytes, *b"249", CARRIER);
    crate::test_support::indexed_header(&mut bytes, *b"301", CONSTRUCTION);
    bytes
}

/// The admitted matrix and the length of the carrier in `bytes`.
fn read(
    bytes: &[u8],
    scope: &DesignParameterScope,
    scope_type: (&'static str, u32),
    placement_version: u32,
) -> Option<([[f64; 4]; 4], u64)> {
    let types = crate::design::decode::meta::StreamTypes::from_iter([
        (u64::from(SCOPE), scope_type),
        (
            u64::from(CARRIER),
            ("7B6C3C2D-4096-4E6D-B225-699E8C2D9355", placement_version),
        ),
    ]);
    let records = indexed_record_offsets_for_test(bytes);
    direct_joint_origin_frame(bytes, &records, scope, &types)
        .map(|(frame, carrier)| (frame.transform.rows(), carrier.frame_length))
}

#[test]
fn a_coordinate_system_reads_its_carrier_with_one_to_four_inputs() {
    let scope = placed_scope(DesignFeatureKind::CoordinateSystem);
    for (inputs, length) in [(1, 410), (2, 421), (3, 432), (4, 443)] {
        let bytes = counted_carrier(307, inputs);
        assert_eq!(
            read(&bytes, &scope, COORDINATE_SYSTEM, 16),
            Some((MATRIX, length))
        );
        for (scope_type, version) in [
            (JOINT_ORIGIN, 16),
            ((COORDINATE_SYSTEM.0, 1), 16),
            (COORDINATE_SYSTEM, 8),
        ] {
            assert_eq!(read(&bytes, &scope, scope_type, version), None);
        }
        for count in [inputs - 1, inputs + 1] {
            let mut other = bytes.clone();
            other[CARRIER_START + 307..CARRIER_START + 311].copy_from_slice(&count.to_le_bytes());
            assert_eq!(read(&other, &scope, COORDINATE_SYSTEM, 16), None);
        }
        for at in (0..usize::try_from(inputs).unwrap()).map(|input| 311 + 11 * input) {
            let mut other = bytes.clone();
            other[CARRIER_START + at] = 0;
            assert_eq!(read(&other, &scope, COORDINATE_SYSTEM, 16), None);
        }
        for at in [48, 60, 67, 68] {
            let mut other = bytes.clone();
            other[CARRIER_START + at] ^= 1;
            assert_eq!(read(&other, &scope, COORDINATE_SYSTEM, 16), None);
        }
    }
    for inputs in [0, 5] {
        let bytes = counted_carrier(307, inputs);
        assert_eq!(read(&bytes, &scope, COORDINATE_SYSTEM, 16), None);
    }
}

#[test]
fn a_joint_origin_reads_its_carrier_with_either_flip_byte() {
    let scope = placed_scope(DesignFeatureKind::JointOrigin);
    for (inputs, length) in [(1, 388), (2, 399), (3, 410), (4, 421)] {
        for (flip, after, expected) in [
            (0, 0, Some((MATRIX, length))),
            (1, 0, Some((MATRIX, length))),
            (2, 0, None),
            (0, 1, None),
            (1, 1, None),
        ] {
            let mut bytes = counted_carrier(285, inputs);
            bytes[CARRIER_START + 67] = flip;
            bytes[CARRIER_START + 68] = after;
            assert_eq!(
                read(&bytes, &scope, JOINT_ORIGIN, 16),
                expected,
                "{inputs} inputs, flip {flip}, then {after}"
            );
        }
    }
}

const IDENTITY: [[f64; 4]; 4] = [
    [1.0, 0.0, 0.0, 0.0],
    [0.0, 1.0, 0.0, 0.0],
    [0.0, 0.0, 1.0, 0.0],
    [0.0, 0.0, 0.0, 1.0],
];

/// `counted_carrier` with the identity marker in place of the matrix.
fn identity_carrier(input_count: usize, inputs: u32) -> Vec<u8> {
    let mut bytes = counted_carrier(input_count, inputs);
    bytes.drain(CARRIER_START + 69..CARRIER_START + 197);
    bytes[CARRIER_START + 68] = 1;
    bytes
}

#[test]
fn a_joint_origin_carrier_with_the_identity_marker_reads_the_identity_frame() {
    let scope = placed_scope(DesignFeatureKind::JointOrigin);
    for (inputs, length) in [(1, 260), (2, 271), (3, 282), (4, 293)] {
        let bytes = identity_carrier(285, inputs);
        let expected = Some((IDENTITY, length));
        assert_eq!(read(&bytes, &scope, JOINT_ORIGIN, 16), expected);
        for (at, value, expected) in [
            (67, 1, expected),
            (67, 2, None),
            (68, 0, None),
            (68, 2, None),
            (48, 0, None),
            (60, 1, None),
            (157, u8::try_from(inputs + 1).unwrap(), None),
            (161, 0, None),
            (161 + 11 * (usize::try_from(inputs).unwrap() - 1), 0, None),
        ] {
            let mut other = bytes.clone();
            other[CARRIER_START + at] = value;
            assert_eq!(
                read(&other, &scope, JOINT_ORIGIN, 16),
                expected,
                "{inputs} inputs, {value} at {at}"
            );
        }
        for (scope_type, version) in [
            (COORDINATE_SYSTEM, 16),
            ((JOINT_ORIGIN.0, 1), 16),
            (JOINT_ORIGIN, 8),
        ] {
            assert_eq!(read(&bytes, &scope, scope_type, version), None);
        }
    }
    for inputs in [0, 5] {
        assert_eq!(
            read(&identity_carrier(285, inputs), &scope, JOINT_ORIGIN, 16),
            None
        );
    }
}

#[test]
fn a_coordinate_system_carrier_with_the_identity_marker_reads_the_identity_frame() {
    let scope = placed_scope(DesignFeatureKind::CoordinateSystem);
    for (inputs, length) in [(1, 282), (2, 293), (3, 304), (4, 315)] {
        let bytes = identity_carrier(307, inputs);
        assert_eq!(
            read(&bytes, &scope, COORDINATE_SYSTEM, 16),
            Some((IDENTITY, length))
        );
        for (at, value) in [
            (48, 0),
            (60, 1),
            (67, 1),
            (68, 0),
            (68, 2),
            (179, u8::try_from(inputs + 1).unwrap()),
            (183, 0),
            (183 + 11 * (usize::try_from(inputs).unwrap() - 1), 0),
        ] {
            let mut other = bytes.clone();
            other[CARRIER_START + at] = value;
            assert_eq!(
                read(&other, &scope, COORDINATE_SYSTEM, 16),
                None,
                "{inputs} inputs, {value} at {at}"
            );
        }
        for (scope_type, version) in [
            (JOINT_ORIGIN, 16),
            ((COORDINATE_SYSTEM.0, 1), 16),
            (COORDINATE_SYSTEM, 8),
        ] {
            assert_eq!(read(&bytes, &scope, scope_type, version), None);
        }
    }
    for inputs in [0, 5] {
        let bytes = identity_carrier(307, inputs);
        assert_eq!(read(&bytes, &scope, COORDINATE_SYSTEM, 16), None);
    }
}
