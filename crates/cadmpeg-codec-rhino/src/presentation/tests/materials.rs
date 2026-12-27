// SPDX-License-Identifier: Apache-2.0

use super::anonymous;
use crate::chunks::ArchiveVersion;
use crate::loss::RhinoLossCode;
use crate::presentation::{parse_material, MaterialParseInput};
use crate::test_support::test_dump::utf16_bytes;

/// One legacy (outer version 2.0) material whose transparent color is the
/// bogus [128, 128, 128] that the pre-2009 rule replaces with `diffuse`.
fn legacy_material_bytes(diffuse: [u8; 4], channels: &[([u8; 16], i32)]) -> Vec<u8> {
    let mut body = [[0x11; 16].as_slice(), 2_i32.to_le_bytes().as_slice()].concat();
    body.extend(utf16_bytes("steel"));
    body.extend([0x22; 16]);
    for color in [
        [1, 2, 3, 4],
        diffuse,
        [9, 10, 11, 12],
        [13, 14, 15, 16],
        [17, 18, 19, 20],
        [128, 128, 128, 24],
    ] {
        body.extend(color);
    }
    for value in [1.5_f64, 0.25, 64.0, 0.1] {
        body.extend(value.to_le_bytes());
    }
    body.extend(anonymous(0, &0_i32.to_le_bytes()));
    body.extend(utf16_bytes(""));
    body.extend(
        i32::try_from(channels.len())
            .expect("fixture value fits i32")
            .to_le_bytes(),
    );
    for (uuid, channel) in channels {
        body.extend(uuid);
        body.extend(channel.to_le_bytes());
    }
    body.extend([1, 0]);
    body.push(1);
    for value in [0.9_f64, 0.8, 1.4] {
        body.extend(value.to_le_bytes());
    }
    body.extend([0x33; 16]);
    body.push(1);
    body.extend([0xaa, 0xbb]);
    let inner = anonymous(7, &body);
    let mut bytes = vec![0x20];
    bytes.extend(inner);
    bytes
}

#[test]
fn unstamped_legacy_material_charges_the_transparency_stamp_loss() {
    let bytes = legacy_material_bytes([5, 6, 7, 8], &[]);
    let mut losses = Vec::new();
    let material = parse_material(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &bytes,
        MaterialParseInput {
            range: 0..bytes.len(),
            archive: ArchiveVersion::V5,
            writer_version: None,
            source_offset: 0,
            physically_based: None,
        },
        &mut losses,
    )
    .expect("legacy material without a writer stamp");
    assert_eq!(material.transparent, [128, 128, 128, 24]);
    assert_eq!(losses.len(), 1, "{losses:?}");
    assert_eq!(
        losses[0].code.local_code(),
        RhinoLossCode::SourceWriterStampUnverified.code()
    );

    let mut stamped_losses = Vec::new();
    let stamped = parse_material(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &bytes,
        MaterialParseInput {
            range: 0..bytes.len(),
            archive: ArchiveVersion::V5,
            writer_version: Some(200_912_010),
            source_offset: 0,
            physically_based: None,
        },
        &mut stamped_losses,
    )
    .expect("legacy material with a modern writer stamp");
    assert_eq!(stamped.transparent, [128, 128, 128, 24]);
    assert!(stamped_losses.is_empty(), "{stamped_losses:?}");

    let agreeing = legacy_material_bytes([128, 128, 128, 24], &[]);
    let mut agreeing_losses = Vec::new();
    let material = parse_material(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &agreeing,
        MaterialParseInput {
            range: 0..agreeing.len(),
            archive: ArchiveVersion::V5,
            writer_version: None,
            source_offset: 0,
            physically_based: None,
        },
        &mut agreeing_losses,
    )
    .expect("legacy material whose diffuse equals its transparent color");
    assert_eq!(material.transparent, material.diffuse);
    assert!(agreeing_losses.is_empty(), "{agreeing_losses:?}");
}

#[test]
fn a_material_keeps_the_channel_of_each_uuid() {
    let bytes = legacy_material_bytes([5, 6, 7, 8], &[([0x44; 16], 7)]);
    let material = parse_material(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &bytes,
        MaterialParseInput {
            range: 0..bytes.len(),
            archive: ArchiveVersion::V5,
            writer_version: Some(200_912_010),
            source_offset: 0,
            physically_based: None,
        },
        &mut Vec::new(),
    )
    .expect("a material with one channel");
    let record = cadmpeg_core::serde_erase::json::to_value(&material).expect("a native record");
    assert_eq!(
        record["channels"],
        cadmpeg_core::json!([{
            "source_uuid": "44444444-4444-4444-4444-444444444444",
            "channel": 7,
        }])
    );
}
