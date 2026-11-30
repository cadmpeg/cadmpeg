// SPDX-License-Identifier: Apache-2.0
//! Hatch-owned class-userdata admission and retention contracts.

use super::fixtures::{assert_hatch_basepoint, retained_hatch};
use super::{assert_valid, decode};
use crate::chunks::{ArchiveVersion, TCODE_CRC};
use crate::test_support::test_archive as support;
use crate::test_support::{
    finite_array, integer_option, native_option, option_picks, real_option, text_option,
};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::features::geometry::FinitePoint3;
use cadmpeg_ir::scalar::Angle;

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
        [
            1.0_f64, 2.0, 3.0, // gradient start
            4.0, 5.0, 6.0, // gradient end
        ]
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
    let object_type =
        crate::test_support::test_dump::short_chunk(archive, 0x8200_0071, HATCH_OBJECT_TYPE);
    let class_uuid = crate::hatch::CLASS.to_wire();
    let mut uuid_body = class_uuid.to_vec();
    uuid_body.extend(crc32fast::hash(&class_uuid).to_le_bytes());
    let class_uuid = crate::test_support::test_dump::long_chunk(archive, 0x0002_fffb, &uuid_body);
    let class_data = crate::test_support::test_dump::crc_chunk(
        archive,
        0x0002_fffc,
        &crate::hatch::tests::version_two_hatch_payload(),
    );
    let class_end = crate::test_support::test_dump::short_chunk(archive, 0x8002_7fff, 0);
    let class = crate::test_support::test_dump::long_chunk(
        archive,
        0x0002_7ffa,
        &[class_uuid, class_data, userdata.to_vec(), class_end].concat(),
    );
    let object_end = crate::test_support::test_dump::short_chunk(archive, 0x8200_007f, 0);
    crate::test_support::test_dump::nested_crc_chunk(
        archive,
        0x2000_8070 | TCODE_CRC,
        &[object_type, class, object_end].concat(),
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
    // The malformed extension leaves the base point of the record.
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
fn valid_hatch_basepoint_reports_malformed_gradient() {
    assert_mixed_hatch_extensions(true, false, 1);
}

#[test]
fn valid_hatch_gradient_reports_malformed_basepoint() {
    assert_mixed_hatch_extensions(false, true, 1);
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
        ("gradient.type_name", text_option("linear")),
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
fn future_gradient_userdata_retains_typed_hatch_and_complete_object_record() {
    let archive = ArchiveVersion::V8;
    let hatch = hatch_record(archive, &gradient_userdata(archive, 2));
    let result = decode(support::archive_writer(
        "80",
        202_608_010,
        std::slice::from_ref(&hatch),
    ));

    let feature = retained_hatch(&result);
    assert_eq!(native_option(feature, "gradient.type"), None);
    assert_eq!(result.ir().geometry.curves.len(), 1);
    assert!(result.report().losses.iter().any(|loss| {
        loss.message.contains("hatch userdata extension failed")
            && loss
                .message
                .contains("unsupported gradient userdata version 2")
    }));
    let retained = result
        .source_fidelity()
        .retained_record("rhino:object:record#000000")
        .expect("future gradient userdata object record is retained");
    assert_eq!(retained.data(), Some(hatch.as_slice()));
    assert_valid(&result);
}

#[test]
fn malformed_gradient_userdata_retains_typed_hatch_and_complete_object_record() {
    let archive = ArchiveVersion::V8;
    let malformed =
        crate::test_support::test_dump::anonymous_chunk(archive, 0, &5_i32.to_le_bytes());
    let hatch = hatch_record(
        archive,
        &gradient_userdata_with_payload(archive, &malformed),
    );
    let result = decode(support::archive_writer(
        "80",
        202_608_010,
        std::slice::from_ref(&hatch),
    ));

    let feature = retained_hatch(&result);
    assert_eq!(native_option(feature, "gradient.type"), None);
    assert_eq!(result.ir().geometry.curves.len(), 1);
    assert!(result.report().losses.iter().any(|loss| {
        loss.message.contains("hatch userdata extension failed")
            && loss.message.contains("invalid gradient type")
    }));
    let retained = result
        .source_fidelity()
        .retained_record("rhino:object:record#000000")
        .expect("malformed gradient userdata object record is retained");
    assert_eq!(retained.data(), Some(hatch.as_slice()));
    assert_valid(&result);
}
