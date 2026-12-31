// SPDX-License-Identifier: Apache-2.0
//! Hatch-owned class-userdata admission and retention contracts.

use super::fixtures::{assert_hatch_basepoint, retained_hatch};
use super::{assert_valid, decode};
use crate::chunks::ArchiveVersion;
use crate::test_support::test_archive as support;
use crate::test_support::{
    finite_array, integer_option, native_option, option_picks, real_option, text_option,
};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::scalar::Angle;
use cadmpeg_ir::scalar::FinitePoint3;

const HATCH_OBJECT_TYPE: i64 = 0x0001_0000;
const GRADIENT_APPLICATION: [u8; 16] = [
    0x5d, 0x58, 0x0b, 0x7b, 0x31, 0x7a, 0xd0, 0x45, 0x92, 0x5e, 0xbd, 0xd7, 0xdd, 0xf3, 0xe4, 0xe3,
];

fn gradient_payload(archive: ArchiveVersion, major: i32) -> Vec<u8> {
    if major != 1 {
        return crate::test_support::test_dump::crc_chunk(
            archive,
            0x4000_8000,
            &[
                major.to_le_bytes().as_slice(),
                0_i32.to_le_bytes().as_slice(),
                [0xde, 0xad].as_slice(),
            ]
            .concat(),
        );
    }

    let first_stop = crate::test_support::test_dump::anonymous_chunk(
        archive,
        0,
        &[
            [255, 0, 0, 255].as_slice(),
            0.0_f64.to_le_bytes().as_slice(),
        ]
        .concat(),
    );
    let second_stop = crate::test_support::test_dump::anonymous_chunk(
        archive,
        0,
        &[
            [0, 0, 255, 255].as_slice(),
            1.0_f64.to_le_bytes().as_slice(),
        ]
        .concat(),
    );
    let mut body = 1_i32.to_le_bytes().to_vec();
    body.extend(
        [1.0_f64, 2.0, 3.0, 4.0, 5.0, 6.0]
            .into_iter()
            .flat_map(f64::to_le_bytes),
    );
    body.extend(1.5_f64.to_le_bytes());
    body.extend(2_i32.to_le_bytes());
    body.extend(first_stop);
    body.extend(second_stop);
    crate::test_support::test_dump::anonymous_chunk(archive, 0, &body)
}

fn hatch_record(archive: ArchiveVersion, userdata: &[u8]) -> Vec<u8> {
    crate::test_support::test_dump::object_record_with_class_userdata(
        archive,
        HATCH_OBJECT_TYPE,
        crate::hatch::CLASS.to_wire(),
        &crate::hatch::tests::version_two_hatch_payload(),
        userdata,
    )
}

fn gradient_userdata(archive: ArchiveVersion, major: i32) -> Vec<u8> {
    let payload = gradient_payload(archive, major);
    gradient_userdata_with_payload(archive, &payload)
}

fn gradient_userdata_with_payload(archive: ArchiveVersion, payload: &[u8]) -> Vec<u8> {
    crate::test_support::test_dump::class_userdata_v2_with_class_and_item_direct_payload(
        archive,
        crate::hatch::GRADIENT_COLOR_DATA.to_wire(),
        crate::hatch::GRADIENT_COLOR_DATA.to_wire(),
        GRADIENT_APPLICATION,
        60,
        202_608_010,
        payload,
    )
}

fn basepoint_userdata(archive: ArchiveVersion, complete: bool) -> Vec<u8> {
    let mut body = [0_u8; 16].to_vec();
    body.extend(2.5_f64.to_le_bytes());
    if complete {
        body.extend(3.5_f64.to_le_bytes());
    }
    let payload = crate::test_support::test_dump::anonymous_chunk(archive, 0, &body);
    crate::test_support::test_dump::class_userdata_v2_with_class_and_item_direct_payload(
        archive,
        crate::hatch::V5_HATCH_EXTRA.to_wire(),
        crate::hatch::V5_HATCH_EXTRA.to_wire(),
        [
            0xc8, 0xcd, 0xa5, 0x97, 0xd9, 0x57, 0x46, 0x25, 0xa4, 0xb3, 0xa0, 0xb5, 0x10, 0xfc,
            0x30, 0xd4,
        ],
        50,
        202_608_010,
        &payload,
    )
}

fn angle_option(radians: f64) -> NativeOption {
    NativeOption::Angle(Dimension::Literal(
        Angle::new(radians).expect("fixture angle"),
    ))
}

fn point_option(coordinates: [f64; 3]) -> NativeOption {
    let [x, y, z] = finite_array(coordinates);
    NativeOption::Point(FinitePoint3::from_coordinates(x, y, z))
}

fn color_option(channels: [u8; 4]) -> NativeOption {
    NativeOption::List(
        channels
            .into_iter()
            .map(|channel| integer_option(channel.into()))
            .collect(),
    )
}

fn assert_mixed_hatch_extensions(basepoint_complete: bool, gradient_valid: bool, losses: usize) {
    let archive = ArchiveVersion::V8;
    let malformed_gradient =
        crate::test_support::test_dump::anonymous_chunk(archive, 0, &5_i32.to_le_bytes());
    let gradient = if gradient_valid {
        gradient_userdata(archive, 1)
    } else {
        gradient_userdata_with_payload(archive, &malformed_gradient)
    };
    let hatch = hatch_record(
        archive,
        &[basepoint_userdata(archive, basepoint_complete), gradient].concat(),
    );
    let result = decode(support::archive_writer("80", 202_608_010, &[hatch]));
    let hatch = retained_hatch(&result);
    let basepoint = if basepoint_complete {
        [2.5, 3.5]
    } else {
        [3.0, 4.0]
    };
    assert_hatch_basepoint(hatch, Some(basepoint));
    assert_eq!(
        native_option(hatch, "gradient.type").is_some(),
        gradient_valid
    );
    let messages = result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.message.contains("hatch userdata extension failed"))
        .map(|loss| loss.message.as_str())
        .collect::<Vec<_>>();
    assert_eq!(messages.len(), losses, "{messages:?}");
    if !basepoint_complete {
        assert!(messages
            .iter()
            .any(|message| message.contains("exceeds bound")));
    }
    if !gradient_valid {
        assert!(messages
            .iter()
            .any(|message| message.contains("gradient type")));
    }
    assert_valid(&result);
}

#[test]
fn two_malformed_hatch_extension_families_are_both_reported() {
    assert_mixed_hatch_extensions(false, false, 2);
}

#[test]
fn current_gradient_userdata_retains_the_hatch_loop() {
    let archive = ArchiveVersion::V8;
    let hatch = hatch_record(archive, &gradient_userdata(archive, 1));
    let result = decode(support::archive_writer("80", 202_608_010, &[hatch]));

    let hatch = retained_hatch(&result);
    for (key, value) in [
        ("pattern_index", integer_option(7)),
        ("pattern_scale", real_option(2.5)),
        ("pattern_rotation", angle_option(0.25)),
        ("gradient.type", integer_option(1)),
        ("gradient.start", point_option([1.0, 2.0, 3.0])),
        ("gradient.end", point_option([4.0, 5.0, 6.0])),
        ("gradient.repeat", real_option(1.5)),
        ("gradient.stop.count", integer_option(2)),
        ("gradient.stop.0.color", color_option([255, 0, 0, 255])),
        ("gradient.stop.0.position", real_option(0.0)),
        ("gradient.stop.1.color", color_option([0, 0, 255, 255])),
        ("gradient.stop.1.position", real_option(1.0)),
        ("loop.count", integer_option(1)),
        ("loop.0.role", text_option("outer")),
    ] {
        assert_eq!(native_option(hatch, key), Some(&value), "{key}");
    }
    assert_hatch_basepoint(hatch, Some([3.0, 4.0]));
    let NativeOption::Frame(_) = native_option(hatch, "plane").expect("plane") else {
        panic!("the hatch plane is a frame");
    };
    assert_eq!(
        result.ir().geometry.curves[0].id.as_str(),
        format!(
            "rhino:object:curve#{}",
            option_picks(native_option(hatch, "loop.0.curve"))[0]
        )
    );
    assert_eq!(result.ir().geometry.curves.len(), 1);
    assert_valid(&result);
}

#[test]
fn repeated_gradient_userdata_charges_duplicate_record_resolved() {
    let archive = ArchiveVersion::V8;
    let first = gradient_userdata(archive, 1);
    let second = gradient_userdata(archive, 1);
    let hatch = hatch_record(archive, &[first, second].concat());
    let result = decode(support::archive_writer("80", 202_608_010, &[hatch]));
    assert!(
        result
            .report()
            .losses
            .iter()
            .any(|loss| loss.code == crate::loss::RhinoLossCode::DuplicateRecordResolved.kind()),
        "expected DuplicateRecordResolved for repeated GRADIENT_COLOR_DATA: {:?}",
        result.report().losses
    );
    assert_valid(&result);
}

#[test]
fn hatch_polycurve_loop_preserves_nested_class_wrapper_crc_warning() {
    let archive = ArchiveVersion::V8;
    let mut line_payload = support::polyline_payload(
        &[
            [0.0, 0.0, 0.0],
            [2.0, 0.0, 0.0],
            [2.0, 1.0, 0.0],
            [0.0, 0.0, 0.0],
        ],
        &[0.0, 1.0, 2.0, 3.0],
    );
    let end = line_payload.len();
    line_payload[end - 4..].copy_from_slice(&2_i32.to_le_bytes());
    let mut child_wrapper = crate::test_support::test_dump::class_wrapper(
        archive,
        support::POLYLINE_CLASS,
        &line_payload,
    );
    // Flip the child class-UUID chunk CRC byte (outer 12B + uuid chunk 12B hdr + 16B uuid + 4B crc - 1).
    child_wrapper[43] ^= 1;

    let mut polycurve = vec![0x10];
    polycurve.extend_from_slice(&1_i32.to_le_bytes()); // segment count
    polycurve.extend_from_slice(&0_i32.to_le_bytes()); // m_dim? / reserved
    polycurve.extend_from_slice(&0_i32.to_le_bytes());
    polycurve.extend_from_slice(&[0_u8; 48]);
    polycurve.extend_from_slice(&2_i32.to_le_bytes()); // param count (segment_count + 1)
    polycurve.extend_from_slice(&0.0_f64.to_le_bytes());
    polycurve.extend_from_slice(&1.0_f64.to_le_bytes());
    polycurve.extend_from_slice(&child_wrapper);

    let mut payload = vec![0x12];
    payload.extend_from_slice(&crate::hatch::tests::plane_bytes());
    payload.extend_from_slice(&2.5_f64.to_le_bytes());
    payload.extend_from_slice(&0.25_f64.to_le_bytes());
    payload.extend_from_slice(&7_i32.to_le_bytes());
    payload.extend_from_slice(&1_i32.to_le_bytes());
    payload.push(0x11);
    payload.extend_from_slice(&0_i32.to_le_bytes());
    payload.extend_from_slice(&crate::test_support::test_dump::class_wrapper(
        archive,
        crate::curves::POLYCURVE.to_wire(),
        &polycurve,
    ));
    payload.extend_from_slice(&3.0_f64.to_le_bytes());
    payload.extend_from_slice(&4.0_f64.to_le_bytes());

    let hatch = crate::test_support::test_dump::object_record_with_class_userdata(
        archive,
        HATCH_OBJECT_TYPE,
        crate::hatch::CLASS.to_wire(),
        &payload,
        &[],
    );
    let result = decode(support::archive_writer("80", 202_608_011, &[hatch]));
    assert_eq!(result.ir().geometry.curves.len(), 2);
    assert!(
        result
            .report()
            .losses
            .iter()
            .any(|loss| loss.code == crate::loss::RhinoLossCode::IntegrityFailure.kind()),
        "expected IntegrityFailure for nested polycurve child wrapper CRC mismatch: {:?}",
        result.report().losses
    );
    assert_valid(&result);
}
