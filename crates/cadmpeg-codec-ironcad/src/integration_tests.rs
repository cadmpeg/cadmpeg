// SPDX-License-Identifier: Apache-2.0

use cadmpeg_test_support::detection::confidence;
use std::io::Cursor;

use cadmpeg_core::decode::{ArenaClass, DecodeArena, DecodeContext, DecodePolicy, InspectOptions};
use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue};
use cadmpeg_ir::codec::{Codec, Confidence, DecodeFailure, DecodeOptions, DecodeResult};

use cadmpeg_ir::unknown::part::{gives_up, record_unreadable_kind};

use crate::container::{BREP_DATA, DOCUMENT_DATA, PUBLIC_ACCESS};
use crate::loss::IronCadLossCode;
use crate::test_support::{corpus, scene_cfb};
use crate::IronCadCodec;

mod legacy_damage;
mod spare_streams;
mod step_twins;

const BOX: &str = "Box_50x40x25.ics";
const CYLINDER: &str = "Cylinder_50x50.ics";
const SCENE: &str = "Ironcad_2025_simple_test_parts.ics";
const ACIS_BLOCK: &str = "Block_ACIS_100x50x20.ics";
const EPS_POINT_MM: f64 = 1.0e-9;
const EPS_ROTATION: f64 = 1.0e-12;
const EPS_DENSITY_KG_PER_MM3: f64 = 1.0e-15;

fn decode(name: &str) -> DecodeResult {
    IronCadCodec
        .decode(&mut Cursor::new(corpus(name)), &DecodeOptions::default())
        .unwrap()
}

fn given_up(result: &DecodeResult) -> usize {
    result
        .report()
        .losses
        .iter()
        .filter(|loss| gives_up(&loss.code))
        .count()
}

fn count(result: &DecodeResult, code: IronCadLossCode) -> usize {
    let code = code.note("").code;
    result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == code)
        .count()
}

fn layer_formats(result: &DecodeResult) -> Vec<String> {
    result
        .report()
        .dialects()
        .unwrap()
        .iter()
        .map(|layer| layer.format().to_owned())
        .collect()
}

#[test]
fn scenes_are_detected() {
    for name in [BOX, CYLINDER, SCENE] {
        assert_eq!(
            confidence(&IronCadCodec, &corpus(name)),
            Confidence::High,
            "{name}"
        );
    }
}

#[test]
fn compound_file_without_scene_identity_is_refused() {
    let bytes = cadmpeg_test_support::compound::compound_fixture();
    assert_eq!(confidence(&IronCadCodec, &bytes), Confidence::No);
    assert!(IronCadCodec
        .decode(&mut Cursor::new(bytes.clone()), &DecodeOptions::default())
        .is_err());
    assert!(IronCadCodec
        .inspect(&mut Cursor::new(bytes), &InspectOptions::default())
        .is_err());
}

#[test]
fn inspect_lists_scene_streams() {
    let summary = IronCadCodec
        .inspect(&mut Cursor::new(corpus(BOX)), &InspectOptions::default())
        .unwrap();
    let names: Vec<_> = summary
        .entries
        .iter()
        .map(|entry| entry.name.as_str())
        .collect();
    for stream in ["Brep Data", "Shape Data", "Document Data", "Preview", "HSF"] {
        assert!(names.contains(&stream), "{stream} in {names:?}");
    }
}

#[test]
fn single_part_scenes_hold_two_parasolid_records() {
    for name in [BOX, CYLINDER] {
        let result = decode(name);
        assert_eq!(
            count(&result, IronCadLossCode::FeatureShapeRetained),
            0,
            "{name}"
        );
        assert_eq!(given_up(&result), 0, "{name}");
        assert_eq!(
            count(&result, IronCadLossCode::ParasolidBodyPartial),
            0,
            "{name}"
        );
        assert_eq!(
            count(&result, IronCadLossCode::ParasolidAttributeUnresolved),
            0,
            "{name}"
        );
        assert_eq!(result.ir().geometry.bodies.len(), 1, "{name}");
        assert_eq!(count(&result, IronCadLossCode::KernelPrologueUnreadable), 0);
        assert_eq!(count(&result, IronCadLossCode::RecordHeaderUnrecognized), 0);
        let formats = layer_formats(&result);
        assert_eq!(formats[0], "ironcad");
        assert_eq!(
            formats
                .iter()
                .filter(|format| *format == "parasolid")
                .count(),
            2,
            "{name}"
        );
    }
}

#[test]
fn mixed_kernel_scene_holds_parasolid_and_acis_records() {
    let result = decode(SCENE);
    assert_eq!(count(&result, IronCadLossCode::FeatureShapeRetained), 0);
    assert_eq!(given_up(&result), 0);
    let mut faces: Vec<_> = result
        .ir()
        .geometry
        .bodies
        .iter()
        .map(|body| {
            result
                .ir()
                .geometry
                .faces
                .iter()
                .filter(|face| face.id.as_str().starts_with(body_scope(body.id.as_str())))
                .count()
        })
        .collect();
    faces.sort_unstable();
    assert_eq!(faces, [3, 3, 6, 6, 10]);
    assert_eq!(count(&result, IronCadLossCode::KernelPrologueUnreadable), 0);
    assert_eq!(count(&result, IronCadLossCode::KernelUnrecognized), 0);
    let formats = layer_formats(&result);
    assert_eq!(
        formats
            .iter()
            .filter(|format| *format == "parasolid")
            .count(),
        10
    );
    assert_eq!(formats.iter().filter(|format| *format == "acis").count(), 2);
}

#[test]
fn parasolid_layers_carry_the_schema_token() {
    let result = decode(BOX);
    let layers = result.report().dialects().unwrap();
    for layer in layers.iter().filter(|layer| layer.format() == "parasolid") {
        let schema = layer
            .declared()
            .iter()
            .find(|(key, _)| key.as_str() == cadmpeg_parasolid::DECLARED_SCHEMA)
            .map(|(_, value)| value.as_str());
        assert_eq!(schema, Some("SCH_3401176_34101_13006"));
    }
}

#[test]
fn format_13006_parasolid_layers_are_verified() {
    let result = decode(BOX);
    let layers = result.report().dialects().unwrap();
    let parasolid: Vec<_> = layers
        .iter()
        .filter(|layer| layer.format() == "parasolid")
        .collect();
    assert!(!parasolid.is_empty());
    for layer in parasolid {
        assert_eq!(layer.dialect().as_str(), "parasolid:format-13006");
        assert_eq!(
            layer.admission(),
            &cadmpeg_core::dialect::Admission::Admitted
        );
    }
    assert_eq!(count(&result, IronCadLossCode::KernelDialectUnverified), 0);
}

#[test]
fn undecoded_scene_streams_are_named() {
    let result = decode(BOX);
    let pending: Vec<_> = result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == IronCadLossCode::SceneStreamsPending.note("").code)
        .map(|loss| loss.message.as_str())
        .collect();
    assert!(pending
        .iter()
        .any(|message| message.contains("`Shape Data`")));
    assert!(pending
        .iter()
        .any(|message| message.contains("`HSF`") && message.contains("decoded in part")));
    assert!(!pending.iter().any(|message| message.contains("`View`")));
    assert!(!pending.iter().any(|message| message.contains("`MetaInfo`")));
    assert!(!pending
        .iter()
        .any(|message| message.contains("`Brep Data`")));
    assert!(!pending.iter().any(|message| message.contains("`HSF_LIB`")));

    let attrs = &result.ir().source.as_ref().expect("source").attributes;
    for key in [
        "view_version",
        "view_header_words",
        "view_display_flags",
        "view_parameters",
        "view_trailer",
        "metainfo_version",
        "metainfo_word_1",
        "metainfo_format",
        "metainfo_flag",
        "metainfo_word_4",
        "hsf_version",
        "hsf_bounds_min_m",
        "hsf_bounds_max_m",
    ] {
        assert!(attrs.contains_key(key), "missing source attribute `{key}`");
    }
    assert_eq!(
        attrs.get("metainfo_version").map(String::as_str),
        Some("46")
    );
    assert_eq!(attrs.get("metainfo_format").map(String::as_str), Some("2"));
    assert_eq!(attrs.get("hsf_version").map(String::as_str), Some("V21.00"));
}

#[test]
fn the_preview_bitmaps_are_document_preview_assets() {
    for name in [BOX, CYLINDER] {
        let result = decode(name);
        let [preview] = result.ir().model.assets.as_slice() else {
            panic!("{name} states one asset");
        };
        assert_eq!(
            preview
                .name
                .as_ref()
                .map(cadmpeg_core::text::NonBlankString::as_str),
            Some("document preview")
        );
        assert_eq!(
            preview
                .media_type
                .as_ref()
                .map(cadmpeg_core::text::NonBlankString::as_str),
            Some("image/bmp")
        );
        let cadmpeg_ir::assets::AssetContent::Embedded { data } = &preview.content else {
            panic!("the preview asset embeds its bytes");
        };
        assert!(data.as_bytes().starts_with(b"BM"));
        let pending = IronCadLossCode::SceneStreamsPending.note("").code;
        assert!(!result
            .report()
            .losses
            .iter()
            .any(|loss| loss.code == pending && loss.message.contains("`Preview`")));
    }
}

#[track_caller]
fn least_limit(mut high: u64, holds: impl Fn(u64) -> bool) -> u64 {
    assert!(holds(high));
    let mut low = 0;
    while high - low > 1 {
        let middle = low + (high - low) / 2;
        if holds(middle) {
            high = middle;
        } else {
            low = middle;
        }
    }
    high
}

#[track_caller]
fn assert_same_bodies_and_faces(left: &DecodeResult, right: &DecodeResult) {
    assert_eq!(
        left.ir().geometry.bodies.len(),
        right.ir().geometry.bodies.len()
    );
    assert_eq!(
        left.ir().geometry.faces.len(),
        right.ir().geometry.faces.len()
    );
}

#[test]
fn a_scene_whose_entity_budget_has_no_room_for_the_preview_decodes_without_it() {
    let decode_with = |max_entities| {
        let mut options = DecodeOptions::default();
        options.policy.limits.max_entities = max_entities;
        IronCadCodec.decode(&mut Cursor::new(corpus(BOX)), &options)
    };
    let has_preview = |max_entities| {
        decode_with(max_entities).is_ok_and(|result| result.ir().model.assets.len() == 1)
    };
    let high = least_limit(
        u64::try_from(decode(BOX).ir().entity_count()).unwrap() * 4,
        has_preview,
    );
    let fits = decode_with(high).expect("the scene and its preview fit");
    let short = decode_with(high - 1).expect("the scene decodes without its preview");
    assert!(short.ir().model.assets.is_empty());
    assert_same_bodies_and_faces(&short, &fits);
    let pending = IronCadLossCode::SceneStreamsPending.note("").code;
    assert!(short.report().losses.iter().any(|loss| loss.code == pending
        && loss.message.contains("`Preview`")
        && loss
            .message
            .ends_with("the entities budget left by the scene cannot hold the preview asset")));
}

#[test]
fn a_scene_whose_retained_byte_budget_has_no_room_for_its_properties_decodes_without_them() {
    let decode_with = |max_retained_bytes| {
        let mut options = DecodeOptions::default();
        options.policy.limits.max_retained_bytes = max_retained_bytes;
        IronCadCodec.decode(&mut Cursor::new(corpus(BOX)), &options)
    };
    let attributes = |result: &DecodeResult| {
        result
            .ir()
            .source
            .as_ref()
            .map_or(0, |source| source.attributes.len())
    };
    let full = attributes(&decode(BOX));
    let has_properties = |limit| decode_with(limit).is_ok_and(|result| attributes(&result) == full);
    let high = least_limit(
        DecodeOptions::default().policy.limits.max_retained_bytes,
        has_properties,
    );
    let fits = decode_with(high).expect("the scene and its properties fit");
    let short = decode_with(high - 1).expect("the scene decodes without its properties");
    assert!(attributes(&short) < full);
    assert_same_bodies_and_faces(&short, &fits);
    let pending = IronCadLossCode::SceneStreamsPending.note("").code;
    assert!(short.report().losses.iter().any(|loss| loss.code == pending
        && loss
            .message
            .ends_with("the retained_bytes budget left by the scene cannot hold its properties")));
}

#[test]
fn container_depth_reads_no_records() {
    let options = DecodeOptions {
        demand: cadmpeg_core::decode::DecodeDepth::Container.into(),
        ..DecodeOptions::default()
    };
    let result = IronCadCodec
        .decode(&mut Cursor::new(corpus(SCENE)), &options)
        .unwrap();
    assert!(result.ir().geometry.bodies.is_empty());
    assert_eq!(count(&result, IronCadLossCode::FeatureShapeRetained), 0);
}

#[test]
fn acis_block_decodes_one_closed_box_in_the_part_frame() {
    let result = decode(ACIS_BLOCK);
    assert!(result
        .report()
        .losses
        .iter()
        .all(|loss| !gives_up(&loss.code)));
    assert_eq!(count(&result, IronCadLossCode::FeatureShapeRetained), 0);
    assert_eq!(count(&result, IronCadLossCode::BodyExtensionsRetained), 0);
    assert_eq!(
        result.source_fidelity().unrepresented(),
        [ArenaClass::Model].into()
    );
    let geometry = &result.ir().geometry;
    assert_eq!(geometry.bodies.len(), 1);
    assert_eq!(geometry.faces.len(), 6);
    assert_eq!(geometry.edges.len(), 12);
    assert_point_box(&result, [-50.0, -25.0, 0.0, 50.0, 25.0, 20.0]);
}

#[test]
fn parasolid_box_decodes_one_closed_box_in_the_part_frame() {
    let result = decode(BOX);
    let geometry = &result.ir().geometry;
    assert_eq!(geometry.bodies.len(), 1);
    assert_eq!(geometry.faces.len(), 6);
    assert_eq!(geometry.edges.len(), 12);
    assert_point_box(&result, [-25.0, -20.0, 0.0, 25.0, 20.0, 25.0]);
}

fn body_scope(body: &str) -> &str {
    body.find("/brep:").map_or(body, |end| &body[..=end])
}

fn assert_point_box(result: &DecodeResult, expected: [f64; 6]) {
    let mut low = [f64::INFINITY; 3];
    let mut high = [f64::NEG_INFINITY; 3];
    for point in &result.ir().geometry.points {
        let position = point.position().get();
        for (axis, value) in [position.x, position.y, position.z].into_iter().enumerate() {
            low[axis] = low[axis].min(value);
            high[axis] = high[axis].max(value);
        }
    }
    for (value, expected) in low.iter().chain(&high).zip(expected) {
        assert!((value - expected).abs() <= EPS_POINT_MM, "{low:?} {high:?}");
    }
}

#[test]
fn a_brep_data_frame_that_does_not_read_is_one_unreadable_give_up() {
    let access = crate::test_support::framed_with(&[], 1024, 0);
    let mut bytes = scene_with_public_access(&access);
    bytes[4 * SECTOR..4 * SECTOR + 4].fill(0);
    let result = IronCadCodec
        .decode(&mut Cursor::new(bytes.clone()), &DecodeOptions::default())
        .unwrap();
    assert_eq!(count(&result, IronCadLossCode::FrameUnreadable), 0);
    let given_up: Vec<_> = result
        .report()
        .losses
        .iter()
        .filter(|loss| gives_up(&loss.code))
        .collect();
    let [loss] = given_up.as_slice() else {
        panic!("one give-up loss: {given_up:?}");
    };
    assert_eq!(loss.code, record_unreadable_kind());
    assert!(loss.message.contains("Brep Data"), "{}", loss.message);
    assert_eq!(result.ir().native_unknowns("ironcad").unwrap().len(), 1);

    let mut options = DecodeOptions::default();
    options.strictness.pinned = true;
    IronCadCodec
        .decode(&mut Cursor::new(bytes), &options)
        .expect_err("a pinned decode refuses an unreadable frame");
}

fn box_with_broken_chain(stream: &str) -> Vec<u8> {
    let mut bytes = corpus(BOX);
    cadmpeg_test_support::compound::break_stream_chain(&mut bytes, stream);
    bytes
}

fn losses(result: &DecodeResult) -> Vec<(String, String)> {
    result
        .report()
        .losses
        .iter()
        .map(|loss| (loss.code.to_string(), loss.message.clone()))
        .collect()
}

fn assert_one_unreadable_give_up(bytes: &[u8], stream: &str) -> DecodeResult {
    let result = IronCadCodec
        .decode(&mut Cursor::new(bytes.to_vec()), &DecodeOptions::default())
        .unwrap();
    assert_eq!(count(&result, IronCadLossCode::ContainerNoncanonical), 0);
    let given_up: Vec<_> = result
        .report()
        .losses
        .iter()
        .filter(|loss| gives_up(&loss.code))
        .collect();
    let [loss] = given_up.as_slice() else {
        panic!("one give-up loss: {given_up:?}");
    };
    assert_eq!(loss.code, record_unreadable_kind());
    assert!(loss.message.contains(stream), "{}", loss.message);

    let mut options = DecodeOptions::default();
    options.strictness.pinned = true;
    match IronCadCodec.decode(&mut Cursor::new(bytes.to_vec()), &options) {
        Err(DecodeFailure::StrictRejected { rejection }) => {
            assert_eq!(rejection.loss().code, record_unreadable_kind());
        }
        other => panic!("a pinned decode refuses the give-up: {:?}", other.err()),
    }
    result
}

#[test]
fn a_document_data_stream_that_does_not_open_is_one_unreadable_give_up() {
    let intact = decode(BOX);
    assert!(intact
        .ir()
        .model
        .product_definitions
        .iter()
        .any(|definition| definition.is_root() && definition.units.is_some()));

    let result =
        assert_one_unreadable_give_up(&box_with_broken_chain(DOCUMENT_DATA), DOCUMENT_DATA);
    let mut kept = losses(&result);
    kept.retain(|(code, _)| *code != record_unreadable_kind().to_string());
    assert_eq!(kept, losses(&intact));
    assert_eq!(result.ir().geometry.bodies.len(), 1);
    let root = result
        .ir()
        .model
        .product_definitions
        .iter()
        .find(|definition| definition.is_root())
        .unwrap();
    assert!(root.units.is_none());
}

#[test]
fn a_brep_data_stream_that_does_not_open_is_one_unreadable_give_up() {
    let result = assert_one_unreadable_give_up(&box_with_broken_chain(BREP_DATA), BREP_DATA);
    assert!(result.ir().geometry.bodies.is_empty());
    let mut expected = losses(&decode(BOX));
    expected.retain(|(code, _)| {
        ![
            IronCadLossCode::KernelDialectUnverified,
            IronCadLossCode::PlacementBoundByOrder,
            IronCadLossCode::PlacementBoundByIdentity,
            IronCadLossCode::FeatureShapeRetained,
            IronCadLossCode::BodyExtensionsRetained,
        ]
        .iter()
        .any(|loss| loss.note("").code.to_string() == *code)
    });
    let mut actual = losses(&result);
    actual.retain(|(code, _)| *code != record_unreadable_kind().to_string());
    // Without decoded bodies, SmartPaint appearances in `Public Access Data` are not bound.
    for (_, message) in &mut expected {
        if message.starts_with("stream `Public Access Data` of ") {
            if let Some(prefix) = message.strip_suffix(" is decoded in part") {
                *message = format!(
                    "{prefix} is not decoded: no part result has a body for its appearances"
                );
            }
        }
    }
    assert_eq!(actual, expected);
}

const SECTOR: usize = 512;
const END_CHAIN: u32 = 0xffff_fffe;
const PUBLIC_START: usize = 11;

fn scene_with_public_access(access: &[u8]) -> Vec<u8> {
    use cadmpeg_test_support::bytes::{put_u16, put_u32};

    let access_sectors = access.len().div_ceil(SECTOR).max(8);
    let mut bytes = vec![0_u8; (PUBLIC_START + access_sectors + 1) * SECTOR];
    bytes[..8].copy_from_slice(&[0xd0, 0xcf, 0x11, 0xe0, 0xa1, 0xb1, 0x1a, 0xe1]);
    for (offset, value) in [(24, 0x003e), (26, 3), (28, 0xfffe), (30, 9), (32, 6)] {
        put_u16(&mut bytes, offset, value);
    }
    for (offset, value) in [
        (44, 1),
        (48, 0),
        (56, 4096),
        (60, END_CHAIN),
        (68, END_CHAIN),
    ] {
        put_u32(&mut bytes, offset, value);
    }
    bytes[76..SECTOR].fill(0xff);
    put_u32(&mut bytes, 76, 2);

    for (ordinal, (name, start, size)) in [
        ("Root Entry", END_CHAIN, 0),
        (BREP_DATA, 3, 4096),
        (DOCUMENT_DATA, END_CHAIN, 0),
        (
            PUBLIC_ACCESS,
            u32::try_from(PUBLIC_START).unwrap(),
            access_sectors * SECTOR,
        ),
        ("Shape Data", END_CHAIN, 0),
    ]
    .into_iter()
    .enumerate()
    {
        let entry = &mut bytes[SECTOR + ordinal * 128..][..128];
        let name = name.encode_utf16().collect::<Vec<_>>();
        for (index, unit) in name.iter().enumerate() {
            put_u16(entry, index * 2, *unit);
        }
        put_u16(entry, 64, u16::try_from((name.len() + 1) * 2).unwrap());
        entry[66] = if ordinal == 0 { 5 } else { 2 };
        entry[67] = 1;
        entry[68..80].fill(0xff);
        if ordinal == 0 {
            put_u32(entry, 76, 1);
            entry[80..96].copy_from_slice(&[
                0x2b, 0xc5, 0x02, 0, 0, 0, 0, 0, 0xc0, 0, 0, 0, 0, 0, 0, 0x46,
            ]);
        }
        let right = match ordinal {
            1 => 4,
            4 => 2,
            2 => 3,
            _ => u32::MAX,
        };
        put_u32(entry, 72, right);
        put_u32(entry, 116, start);
        put_u32(entry, 120, u32::try_from(size).unwrap());
    }
    let fat = &mut bytes[3 * SECTOR..4 * SECTOR];
    fat.fill(0xff);
    put_u32(fat, 0, 1);
    put_u32(fat, 4, END_CHAIN);
    put_u32(fat, 8, 0xffff_fffd);
    for chain in [3..PUBLIC_START, PUBLIC_START..PUBLIC_START + access_sectors] {
        let end = chain.end;
        for sector in chain {
            let next = sector + 1;
            put_u32(
                fat,
                sector * 4,
                if next == end {
                    END_CHAIN
                } else {
                    u32::try_from(next).unwrap()
                },
            );
        }
    }
    let brep = crate::test_support::framed_with(&[], 256, 0);
    bytes[4 * SECTOR..][..brep.len()].copy_from_slice(&brep);
    bytes[(PUBLIC_START + 1) * SECTOR..][..access.len()].copy_from_slice(access);
    bytes
}

#[test]
fn public_access_damage_is_one_give_up_with_its_pinned_floor() {
    use cadmpeg_test_support::bytes::put_u32;

    let valid = scene_with_public_access(&crate::test_support::framed_with(&[], 1024, 0));
    let mut expected = valid.clone();
    let start = (PUBLIC_START + 1) * SECTOR;
    expected[start..start + 4].fill(0);
    let mut off_table = valid.clone();
    put_u32(&mut off_table, SECTOR + 3 * 128 + 116, 128);
    let mut cycle = valid.clone();
    put_u32(
        &mut cycle,
        3 * SECTOR + PUBLIC_START * 4,
        u32::try_from(PUBLIC_START).unwrap(),
    );
    let mut outside = valid[..valid.len() - SECTOR].to_vec();
    let missing_sector = PUBLIC_START + 7;
    put_u32(&mut outside, 3 * SECTOR + missing_sector * 4, u32::MAX);
    let intact = IronCadCodec
        .decode(&mut Cursor::new(&valid), &DecodeOptions::default())
        .unwrap();
    for bytes in [
        expected.as_slice(),
        &off_table,
        &cycle,
        &valid[..valid.len() - 1],
        &outside,
    ] {
        let result = assert_one_unreadable_give_up(bytes, PUBLIC_ACCESS);
        let mut remaining = losses(&result);
        remaining.retain(|(code, _)| *code != record_unreadable_kind().to_string());
        assert_eq!(
            without_trailing(remaining),
            without_trailing(losses(&intact))
        );
    }
    let mut container_options = DecodeOptions {
        demand: cadmpeg_core::decode::DecodeDepth::Container.into(),
        ..DecodeOptions::default()
    };
    container_options.strictness.pinned = true;
    let result = IronCadCodec
        .decode(&mut Cursor::new(outside), &container_options)
        .unwrap();
    let [loss] = result.report().losses.as_slice() else {
        panic!(
            "one container-depth stream charge: {:?}",
            result.report().losses
        );
    };
    assert_eq!(loss.code, record_unreadable_kind());
    assert!(loss.message.contains(PUBLIC_ACCESS));
}

fn without_trailing(mut entries: Vec<(String, String)>) -> Vec<(String, String)> {
    let trailing = IronCadLossCode::FrameTrailingBytes
        .note("")
        .code
        .to_string();
    entries.retain(|(code, _)| *code != trailing);
    entries
}

fn public_access_limit_charge(result: &DecodeResult) -> &cadmpeg_ir::report::loss::LossNote {
    let trailing = IronCadLossCode::FrameTrailingBytes.note("").code;
    let entries: Vec<_> = result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code != trailing)
        .collect();
    let [units, limit] = entries.as_slice() else {
        panic!("one unit note and one Public Access charge: {entries:?}");
    };
    assert_eq!(units.code, IronCadLossCode::UnitsUnrecognized.note("").code);
    assert_eq!(
        limit.code,
        cadmpeg_ir::unknown::part::record_undecoded_kind()
    );
    assert!(limit.message.contains(PUBLIC_ACCESS));
    limit
}

#[test]
fn public_access_above_one_inflate_allowance_is_undecoded() {
    let bytes = scene_with_public_access(&crate::test_support::framed_with(&[], 1024, 0));
    let mut options = DecodeOptions::default();
    options.policy.limits.max_decompressed_bytes_per_expand = 512;
    options.strictness.pinned = true;
    let result = IronCadCodec
        .decode(&mut Cursor::new(bytes), &options)
        .unwrap();
    assert!(public_access_limit_charge(&result)
        .message
        .contains("resource limit"));
}

#[test]
fn a_public_access_copy_above_available_retention_is_undecoded() {
    use cadmpeg_test_support::bytes::put_u32;

    let frame = crate::test_support::framed_with(&[], 1024, 0);
    let mut access = vec![0; 32 * 1024];
    access[..frame.len()].copy_from_slice(&frame);
    let mut bytes = scene_with_public_access(&access);
    let fat = &mut bytes[3 * SECTOR..4 * SECTOR];
    let start = u32::try_from(PUBLIC_START).unwrap();
    for (sector, next) in [
        (PUBLIC_START, start + 2),
        (PUBLIC_START + 2, start + 1),
        (PUBLIC_START + 1, start + 3),
    ] {
        put_u32(fat, sector * 4, next);
    }
    let mut options = DecodeOptions::default();
    options.policy.limits.max_retained_bytes = 16 * 1024;
    options.strictness.pinned = true;
    let result = IronCadCodec
        .decode(&mut Cursor::new(bytes), &options)
        .unwrap();
    assert!(public_access_limit_charge(&result)
        .message
        .contains("joining CFB stream"));
}

#[test]
fn inventory_only_brep_leaves_room_for_a_damaged_sibling() {
    use cadmpeg_core::decode::{DecodeDepth, InspectOptions};
    use cadmpeg_test_support::bytes::put_u32;

    let mut bytes = scene_with_public_access(&[]);
    put_u32(&mut bytes, SECTOR + 128 + 120, 4097);
    put_u32(&mut bytes, SECTOR + 3 * 128 + 116, 128);
    let fat = &mut bytes[3 * SECTOR..4 * SECTOR];
    put_u32(fat, 10 * 4, 12);
    put_u32(fat, 12 * 4, END_CHAIN);

    let mut options = DecodeOptions {
        demand: DecodeDepth::Container.into(),
        ..DecodeOptions::default()
    };
    let arena = DecodeArena::new();
    let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &options.policy)
        .expect("build the exact-budget fixture context");
    let before = ctx.retained_bytes_available();
    let snapshot = crate::container::open(&ctx, root).expect("the fixture is an IronCAD CFB");
    assert_eq!(
        snapshot
            .stream(BREP_DATA)
            .expect("the fragmented Brep stream")
            .logical_size(),
        4097
    );
    assert!(snapshot
        .stream(PUBLIC_ACCESS)
        .expect("the sibling Access stream")
        .chain_error()
        .is_some());
    options.policy.limits.max_retained_bytes = before - ctx.retained_bytes_available() + 4097;

    let decoded = IronCadCodec
        .decode(&mut Cursor::new(&bytes), &options)
        .expect("inventory fits alongside its report");
    let [loss] = decoded.report().losses.as_slice() else {
        panic!("one loss: {:?}", decoded.report().losses);
    };
    assert_eq!(loss.code, record_unreadable_kind());
    assert!(loss.message.contains(PUBLIC_ACCESS));
    let mut inspect = InspectOptions::default();
    inspect.limits.max_retained_bytes = options.policy.limits.max_retained_bytes;
    let summary = IronCadCodec
        .inspect(&mut Cursor::new(&bytes), &inspect)
        .expect("the inventory report fits the caller budget");
    assert_eq!(summary.losses, decoded.report().losses);
}

#[test]
fn a_broken_access_prefix_leaves_the_budget_for_the_scene_and_its_report() {
    use cadmpeg_core::decode::{u64_from_index, DecodeDepth};
    use cadmpeg_test_support::bytes::put_u32;

    let mut prefix = (0..64_u8)
        .flat_map(|sector| [sector; SECTOR])
        .collect::<Vec<_>>();
    let mut bytes = scene_with_public_access(&prefix);
    let fat = &mut bytes[3 * SECTOR..4 * SECTOR];
    put_u32(fat, PUBLIC_START * 4, 13);
    put_u32(fat, (PUBLIC_START + 2) * 4, 12);
    put_u32(fat, (PUBLIC_START + 1) * 4, 14);
    prefix[SECTOR..3 * SECTOR].rotate_left(SECTOR);
    put_u32(&mut bytes, SECTOR + 3 * 128 + 120, 65 * 512);
    let mut options = DecodeOptions {
        demand: DecodeDepth::Container.into(),
        ..DecodeOptions::default()
    };
    options.policy.limits.max_retained_bytes = 64 * 1024;
    let arena = DecodeArena::new();
    let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &options.policy).unwrap();
    let before = ctx.retained_bytes_available();
    let snapshot = crate::container::open(&ctx, root).unwrap();
    assert!(snapshot
        .stream(PUBLIC_ACCESS)
        .unwrap()
        .chain_error()
        .is_some());
    options.policy.limits.max_retained_bytes =
        before - ctx.retained_bytes_available() + u64_from_index(prefix.len());

    let result = IronCadCodec
        .decode(&mut Cursor::new(&bytes), &options)
        .unwrap();
    let [loss] = result.report().losses.as_slice() else {
        panic!("one broken stream charge: {:?}", result.report().losses);
    };
    assert_eq!(loss.code, record_unreadable_kind());
    assert!(loss.message.contains(PUBLIC_ACCESS));
    let record = result
        .source_fidelity()
        .retained_records()
        .values()
        .find(|record| record.stream().ends_with(PUBLIC_ACCESS))
        .expect("located prefix digest");
    assert_eq!(record.byte_len(), u64_from_index(prefix.len()));
    assert_eq!(record.sha256(), cadmpeg_ir::hash::sha256_hex(&prefix));
    assert!(record.data().is_none());
}

#[test]
fn parasolid_records_rewrite_into_framed_neutral_transmits() {
    for name in [BOX, CYLINDER, SCENE, "Block_Parasolid_100x50x20.ics"] {
        let bytes = corpus(name);
        let arena = DecodeArena::new();
        let policy = DecodePolicy::default();
        let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).unwrap();
        let snapshot = crate::container::open(&ctx, root).unwrap();
        let entry = snapshot.stream(crate::container::BREP_DATA).unwrap();
        let stream = snapshot.open(&ctx, entry).unwrap();
        let payload = crate::frame::payload(&ctx, stream).unwrap().payload;
        let records = crate::tree::read(payload).unwrap().records;
        for record in records
            .iter()
            .filter(|record| record.kernel == crate::tree::Kernel::Parasolid)
        {
            let native = cadmpeg_parasolid::native::read(record.bytes.window()).unwrap();
            assert_eq!(native.stop, None, "{name}");
            let neutral = native.binary;
            let framed = cadmpeg_parasolid::records::PrimaryRecords::read(&neutral)
                .unwrap()
                .unwrap();
            assert!(
                framed.is_terminated(),
                "{name}: stopped at {:?}",
                framed.stop_offset()
            );
            assert!(!framed.records().is_empty(), "{name}");
        }
        drop(snapshot);
        ctx.finish_session().unwrap();
    }
}

#[test]
fn scene_parts_are_placed_by_their_public_access_matrices() {
    let result = decode(SCENE);
    assert_eq!(count(&result, IronCadLossCode::PlacementBoundByIdentity), 0);
    assert_eq!(count(&result, IronCadLossCode::PlacementBoundByOrder), 0);
    assert_eq!(count(&result, IronCadLossCode::PlacementUnbound), 0);
    assert_eq!(count(&result, IronCadLossCode::AssemblyFlattened), 0);
    let model = &result.ir().model;
    let mut names: Vec<_> = model
        .occurrences
        .iter()
        .map(|occurrence| occurrence.name.as_deref().unwrap())
        .collect();
    names.sort_unstable();
    assert_eq!(
        names,
        [
            "Assembly",
            "Box_Parasolid",
            "Compound_part",
            "Cylinder_ACIS",
            "Part4",
            "Part6"
        ]
    );
    let translation = |name: &str| {
        let occurrence = model
            .occurrences
            .iter()
            .find(|occurrence| occurrence.name.as_deref() == Some(name))
            .unwrap();
        let rows = occurrence.transform.unwrap().affine_rows();
        for (axis, row) in rows.iter().enumerate() {
            for (column, value) in row[..3].iter().enumerate() {
                let expected = if axis == column { 1.0 } else { 0.0 };
                assert!((value - expected).abs() <= EPS_POINT_MM, "{name}: {rows:?}");
            }
        }
        rows.map(|row| row[3])
    };
    assert_eq!(translation("Box_Parasolid"), [0.0; 3]);
    let block = translation("Part6");
    let cylinder = translation("Part4");
    assert!((block[2] - (cylinder[2] + 50.0)).abs() <= EPS_POINT_MM);
    let root = model
        .product_definitions
        .iter()
        .find(|definition| definition.is_root())
        .unwrap();
    assert_eq!(root.occurrences.len(), 4);
    assert!(root.bodies.is_empty());
}

#[test]
fn part_properties_mass_and_scene_units_are_transferred() {
    let result = decode(SCENE);
    let model = &result.ir().model;
    let part = model
        .product_definitions
        .iter()
        .find(|definition| definition.source_name.as_deref() == Some("Compound_part"))
        .unwrap();
    assert_eq!(part.native_ref, None);
    assert!(part.bom_properties.is_empty());
    let value = |name: &str| {
        model
            .attributes
            .iter()
            .find(|attribute| {
                attribute.name == name
                    && attribute.target.entity
                        == AttributeTarget::ProductDefinition(part.id.clone())
            })
            .map(|attribute| attribute.values.clone())
    };
    assert_eq!(
        value("ModelGUID"),
        Some(vec![Some(AttributeValue::String(
            "{D511A408-89F1-4138-8BAE-FC2721E6DBAE}".to_owned()
        ))])
    );
    let height = value("SizeboxHeight");
    let Some([Some(AttributeValue::Float(height))]) = height.as_deref() else {
        panic!("the box height is a number");
    };
    assert!((height.get() - 0.075).abs() <= EPS_POINT_MM);
    assert_eq!(value("PartMass"), None);
    assert_eq!(value("MassDensity"), None);
    assert_eq!(model.mass_properties.len(), 6);
    let density = model.mass_properties[0].density.unwrap().get();
    assert!((density - 7.8e-6).abs() <= EPS_DENSITY_KG_PER_MM3);
    assert!(model.mass_properties[0].mass.is_none());
    let root = model
        .product_definitions
        .iter()
        .find(|definition| definition.is_root())
        .unwrap();
    let units = root.units.as_ref().unwrap();
    assert_eq!(units.length, cadmpeg_ir::design::units::UnitSymbol::Mm);
    assert_eq!(
        units.angle,
        Some(cadmpeg_ir::design::units::UnitSymbol::Deg)
    );
    assert_eq!(units.mass, Some(cadmpeg_ir::design::units::UnitSymbol::Kg));
}

#[test]
fn every_face_carries_its_kernel_colour() {
    let result = decode(SCENE);
    let faces = &result.ir().geometry.faces;
    assert!(faces.iter().all(|face| face.color.is_some()));
    let beige = cadmpeg_ir::topology::Color::new(230.0 / 255.0, 211.0 / 255.0, 198.0 / 255.0, 1.0);
    let parasolid_faces = faces
        .iter()
        .filter(|face| face.id.as_str().contains("/brep:face#"))
        .count();
    assert_eq!(
        faces.iter().filter(|face| face.color == beige).count(),
        parasolid_faces
    );
}

fn placement(result: &DecodeResult, name: &str) -> [[f64; 4]; 3] {
    result
        .ir()
        .model
        .occurrences
        .iter()
        .find(|occurrence| occurrence.name.as_deref() == Some(name))
        .unwrap()
        .transform
        .unwrap()
        .affine_rows()
}

fn assert_placement(rows: [[f64; 4]; 3], rotation: [[f64; 3]; 3], translation: [f64; 3]) {
    for (row, expected) in rows.iter().zip(rotation) {
        for (value, expected) in row[..3].iter().zip(expected) {
            assert!((value - expected).abs() <= EPS_ROTATION, "{rows:?}");
        }
    }
    for (row, expected) in rows.iter().zip(translation) {
        assert!((row[3] - expected).abs() <= EPS_POINT_MM, "{rows:?}");
    }
}

const IDENTITY: [[f64; 3]; 3] = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];

#[test]
fn a_moved_block_is_placed_at_its_translation() {
    let result = decode("Block_moved.ics");
    assert_placement(
        placement(&result, "Block_Parasolid_100x50x20"),
        IDENTITY,
        [30.0, -20.0, 10.0],
    );
    assert_point_box(&result, [-50.0, -25.0, 0.0, 50.0, 25.0, 20.0]);
}

#[test]
fn a_rotated_block_is_turned_30_degrees_about_z() {
    let result = decode("Block_rotated.ics");
    let (sin, cos) = 30.0_f64.to_radians().sin_cos();
    assert_placement(
        placement(&result, "Block_Parasolid_100x50x20"),
        [[cos, -sin, 0.0], [sin, cos, 0.0], [0.0, 0.0, 1.0]],
        [0.0; 3],
    );
}

#[test]
fn an_assembly_matrix_places_its_member_parts() {
    let result = decode("Assembly_moved.ics");
    assert_eq!(count(&result, IronCadLossCode::PlacementBoundByIdentity), 0);
    assert_eq!(count(&result, IronCadLossCode::AssemblyFlattened), 0);
    assert_placement(
        placement(&result, "Assembly1"),
        IDENTITY,
        [30.0, -20.0, 10.0],
    );
    assert_placement(placement(&result, "Part1"), IDENTITY, [0.0; 3]);
    assert_placement(placement(&result, "Part2"), IDENTITY, [0.0, 0.0, 25.0]);
    let model = &result.ir().model;
    let definition = |name: &str| {
        model
            .product_definitions
            .iter()
            .find(|definition| definition.source_name.as_deref() == Some(name))
            .unwrap()
    };
    let members: Vec<_> = definition("Assembly1")
        .occurrences
        .iter()
        .map(|id| {
            let occurrence = model.occurrences.iter().find(|o| &o.id == id).unwrap();
            occurrence.name.as_deref().unwrap()
        })
        .collect();
    assert_eq!(members, ["Part1", "Part2"]);
    let root = model
        .product_definitions
        .iter()
        .find(|definition| definition.is_root())
        .unwrap();
    assert_eq!(root.occurrences.len(), 1);
}

fn members(result: &DecodeResult, name: Option<&str>) -> Vec<String> {
    let model = &result.ir().model;
    let definition = model
        .product_definitions
        .iter()
        .find(|definition| match name {
            Some(name) => definition.source_name.as_deref() == Some(name),
            None => definition.is_root(),
        })
        .unwrap();
    definition
        .occurrences
        .iter()
        .map(|id| {
            let occurrence = model.occurrences.iter().find(|o| &o.id == id).unwrap();
            occurrence.name.clone().unwrap()
        })
        .collect()
}

#[test]
fn a_member_assembly_is_placed_in_the_assembly_that_holds_it() {
    for (name, outer_rotation, outer_translation) in [
        ("Assembly_nested.ics", IDENTITY, [30.0, -20.0, 10.0]),
        (
            "Assembly_nested_moved.ics",
            [[0.0, -1.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]],
            [100.0, 50.0, 10.0],
        ),
    ] {
        let result = decode(name);
        assert_eq!(count(&result, IronCadLossCode::PlacementBoundByIdentity), 0);
        assert_eq!(count(&result, IronCadLossCode::AssemblyFlattened), 0);
        assert_eq!(members(&result, None), ["Outer"]);
        assert_eq!(members(&result, Some("Outer")), ["PartC", "Inner"]);
        assert_eq!(members(&result, Some("Inner")), ["PartA", "PartB"]);
        assert_placement(
            placement(&result, "Outer"),
            outer_rotation,
            outer_translation,
        );
        assert_placement(placement(&result, "Inner"), IDENTITY, [0.0, 0.0, 10.0]);
        assert_placement(placement(&result, "PartA"), IDENTITY, [0.0; 3]);
        assert_placement(placement(&result, "PartB"), IDENTITY, [0.0, 0.0, 25.0]);
        assert_placement(placement(&result, "PartC"), IDENTITY, [0.0; 3]);
    }
}

#[test]
fn an_inch_scene_states_inch_units() {
    let result = decode("Block_inch.ics");
    let root = result
        .ir()
        .model
        .product_definitions
        .iter()
        .find(|definition| definition.is_root())
        .unwrap();
    let units = root.units.as_ref().unwrap();
    assert_eq!(units.length, cadmpeg_ir::design::units::UnitSymbol::In);
    assert_point_box(&result, [-50.8, -25.4, 0.0, 50.8, 25.4, 25.4]);
}

fn minimal_sat_plane() -> Vec<u8> {
    concat!(
        "500 0 1 0           \r\n",
        "7 Unknown 11 ACIS 5.0 NT 24 Wed May 05 23:15:13 1999 \r\n",
        "1 1e-006 1e-010 \r\n",
        "body $-1 $1 $-1 $-1 #\r\n",
        "lump $-1 $-1 $2 $0 #\r\n",
        "shell $-1 $-1 $-1 $3 $-1 $1 #\r\n",
        "face $-1 $-1 $-1 $2 $-1 $4 forward single #\r\n",
        "plane-surface $-1 0 0 0 0 0 1 1 0 0 forward_v I I I I #\r\n",
        "End-of-ACIS-data ",
    )
    .as_bytes()
    .to_vec()
}

fn legacy_doc_data(version: u32, length_scale: f64, length_name: &str, abbrev: &str) -> Vec<u8> {
    let mut out = version.to_le_bytes().to_vec();
    out.resize(48, 0);
    for (scale, name, short, prec) in [
        (length_scale, length_name, abbrev, "2,5"),
        (std::f64::consts::PI / 180.0, "Degrees", "deg", ""),
        (1.0, "Centimeters", "cm", "2,5,2,5"),
        (1.0, "Kilograms", "kg", ""),
    ] {
        out.extend_from_slice(&scale.to_le_bytes());
        for s in [name, short, prec] {
            out.push(u8::try_from(s.len()).unwrap());
            out.extend_from_slice(s.as_bytes());
        }
    }
    out
}

fn legacy_access_one_part(tag: u16, part_id: u32) -> Vec<u8> {
    let trailer = if tag == 0xfffb { 17 } else { 16 };
    let mut part = Vec::new();
    part.extend_from_slice(&tag.to_le_bytes());
    part.extend_from_slice(&part_id.to_le_bytes());
    part.extend_from_slice(&0_u32.to_le_bytes());
    part.extend_from_slice(&0_u32.to_le_bytes());
    part.extend_from_slice(&0_u32.to_le_bytes());
    part.resize(part.len() + trailer, 0);

    let mut root = Vec::new();
    root.extend_from_slice(&tag.to_le_bytes());
    root.extend_from_slice(&0_u32.to_le_bytes());
    root.extend_from_slice(&0_u32.to_le_bytes());
    root.extend_from_slice(&1_u32.to_le_bytes());
    root.extend_from_slice(&0_u32.to_le_bytes());
    root.extend_from_slice(&1_u32.to_le_bytes());
    root.extend_from_slice(&part);
    root.extend_from_slice(&0_u32.to_le_bytes());
    root.resize(root.len() + trailer, 0);
    root
}

fn legacy_sc_one_part(
    version: u32,
    flags: u16,
    part_id: u32,
    name: &str,
    brep_span: (u64, u64),
    place_span: (u64, u64),
) -> Vec<u8> {
    let item = |kind: u16, flg: u16, off: u64| {
        let mut b = Vec::with_capacity(24);
        b.extend_from_slice(&kind.to_le_bytes());
        b.extend_from_slice(&flg.to_le_bytes());
        b.extend_from_slice(&1_u32.to_le_bytes());
        b.extend_from_slice(&0_u64.to_le_bytes());
        b.extend_from_slice(&off.to_le_bytes());
        b
    };
    let end = |off: u64| {
        let mut b = vec![0u8; 16];
        b.extend_from_slice(&off.to_le_bytes());
        b
    };
    let mut out = version.to_le_bytes().to_vec();
    out.resize(16, 0);
    out.extend_from_slice(&item(0x0c, flags, brep_span.0));
    out.extend_from_slice(&end(brep_span.1));
    out.extend_from_slice(&part_id.to_le_bytes());
    out.push(u8::try_from(name.len()).unwrap());
    out.extend_from_slice(name.as_bytes());
    out.extend_from_slice(&0_u32.to_le_bytes());
    out.extend_from_slice(&item(0x04, flags, place_span.0));
    out.extend_from_slice(&end(place_span.1));
    out
}

fn legacy_placement_sd(tx: f64, ty: f64, tz: f64) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&0x4d_u32.to_le_bytes());
    out.extend_from_slice(&(-3_i32).to_le_bytes());
    out.extend_from_slice(&4_u32.to_le_bytes());
    out.extend_from_slice(&6_u32.to_le_bytes());
    out.extend_from_slice(&0_u32.to_le_bytes());
    out.extend_from_slice(&3_u32.to_le_bytes());
    for (slot, val) in [(1_u32, tx), (2, ty), (3, tz)] {
        out.extend_from_slice(&0_u32.to_le_bytes());
        out.extend_from_slice(&slot.to_le_bytes());
        out.extend_from_slice(&1_u32.to_le_bytes());
        out.extend_from_slice(&0_u32.to_le_bytes());
        out.extend_from_slice(&1_u16.to_le_bytes());
        out.extend_from_slice(&1_u16.to_le_bytes());
        out.extend_from_slice(&0_u16.to_le_bytes());
        out.extend_from_slice(&val.to_le_bytes());
    }
    out
}

#[test]
fn legacy_v11_scene_without_brep_data_detects_and_decodes_embedded_sat() {
    let sat = minimal_sat_plane();
    let mut sd = vec![0u8; 32];
    let brep_start = u64::try_from(sd.len()).unwrap();
    sd.extend_from_slice(&[0u8; 16]);
    sd.extend_from_slice(&1_u32.to_le_bytes());
    sd.extend_from_slice(&1_u32.to_le_bytes());
    sd.extend_from_slice(&u32::try_from(sat.len()).unwrap().to_le_bytes());
    sd.extend_from_slice(&sat);
    sd.extend_from_slice(&[0u8; 32]);
    let brep_end = u64::try_from(sd.len()).unwrap();
    let place = legacy_placement_sd(2.5, -1.0, 0.5);
    let place_start = brep_end;
    sd.extend_from_slice(&place);
    let place_end = u64::try_from(sd.len()).unwrap();
    // Ensure stream is >= 4096 bytes for regular FAT storage in scene_cfb.
    sd.resize(sd.len().max(4096), 0);

    let sc = legacy_sc_one_part(
        0x88,
        0x8003,
        9,
        "Bracket",
        (brep_start, brep_end),
        (place_start, place_end),
    );
    let mut pa = legacy_access_one_part(0xfffd, 9);
    pa.resize(pa.len().max(4096), 0);
    let mut sc_padded = sc;
    sc_padded.resize(sc_padded.len().max(4096), 0);
    let mut dd = legacy_doc_data(0x11, 0.1, "Millimeters", "mm");
    dd.resize(dd.len().max(4096), 0);

    let bytes = scene_cfb(&[
        (crate::container::DOCUMENT_DATA, &dd),
        (crate::container::PUBLIC_ACCESS, &pa),
        (crate::container::SHAPE_CONTENTS, &sc_padded),
        (crate::container::SHAPE_DATA, &sd),
    ]);
    assert_eq!(confidence(&IronCadCodec, &bytes), Confidence::High);

    let result = IronCadCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .unwrap();
    assert_eq!(given_up(&result), 0);
    assert_eq!(count(&result, IronCadLossCode::FrameUnreadable), 0);
    assert_eq!(count(&result, IronCadLossCode::UnitsUnrecognized), 0);
    assert_eq!(result.ir().geometry.bodies.len(), 1);
    assert_eq!(result.ir().geometry.faces.len(), 1);
    let root = result
        .ir()
        .model
        .product_definitions
        .iter()
        .find(|d| d.is_root())
        .unwrap();
    assert_eq!(
        root.units.as_ref().unwrap().length,
        cadmpeg_ir::design::units::UnitSymbol::Mm
    );
    assert_placement(placement(&result, "Bracket"), IDENTITY, [25.0, -10.0, 5.0]);
}

#[test]
fn legacy_v14_short_block_scene_decodes_sat_units_and_placement() {
    let sat = minimal_sat_plane();
    let sat_rec = |s: &[u8]| {
        let mut body = Vec::new();
        body.extend_from_slice(&1_u32.to_le_bytes());
        body.extend_from_slice(&1_u32.to_le_bytes());
        body.extend_from_slice(&1_u32.to_le_bytes());
        body.extend_from_slice(&u32::try_from(s.len()).unwrap().to_le_bytes());
        body.extend_from_slice(s);
        let mut out = u32::try_from(body.len()).unwrap().to_le_bytes().to_vec();
        out.extend_from_slice(&body);
        out
    };
    let mut brep_raw = Vec::new();
    // 4-byte placeholder + 1 feature shape + 1 part result + stale trailing bytes
    brep_raw.extend_from_slice(&4_u32.to_le_bytes());
    brep_raw.extend_from_slice(&1_u32.to_le_bytes());
    brep_raw.extend_from_slice(&sat_rec(&sat));
    let part_off = u32::try_from(brep_raw.len()).unwrap();
    brep_raw.extend_from_slice(&sat_rec(&sat));
    brep_raw.extend_from_slice(b"STALE_BYTES");
    let brep_framed =
        crate::test_support::framed_with(&brep_raw, crate::frame::LEGACY_BLOCK_SIZE, 0x3_0000);
    let mut sd_raw = Vec::new();
    let brep_start = 0_u64;
    sd_raw.extend_from_slice(&1_u32.to_le_bytes());
    sd_raw.extend_from_slice(&1_u32.to_le_bytes());
    sd_raw.extend_from_slice(&part_off.to_le_bytes());
    let brep_end = u64::try_from(sd_raw.len()).unwrap();
    let place = legacy_placement_sd(0.03, -0.02, 0.01);
    sd_raw.extend_from_slice(&place);
    let place_end = u64::try_from(sd_raw.len()).unwrap();
    let sd_framed =
        crate::test_support::framed_with(&sd_raw, crate::frame::LEGACY_BLOCK_SIZE, 0x2_0000);
    let sc_raw = legacy_sc_one_part(
        0x9d,
        0x0014,
        43,
        "SamplePart",
        (brep_start, brep_end),
        (brep_end, place_end),
    );
    let sc_framed = crate::test_support::framed_with(
        &sc_raw,
        crate::frame::LEGACY_BLOCK_SIZE,
        u64::try_from(sc_raw.len()).unwrap(),
    );
    let mut pa = legacy_access_one_part(0xfffb, 43);
    pa.extend_from_slice(&[0xfb, 0xff, 0x99, 0x00, 0x00, 0x00]);
    let dd = legacy_doc_data(0x14, 0.0254, "Inches", "in");

    let bytes = scene_cfb(&[
        (BREP_DATA, &brep_framed),
        (DOCUMENT_DATA, &dd),
        (PUBLIC_ACCESS, &pa),
        (crate::container::SHAPE_CONTENTS, &sc_framed),
        (crate::container::SHAPE_DATA, &sd_framed),
    ]);
    let result = IronCadCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .unwrap();
    assert_eq!(given_up(&result), 0);
    assert_eq!(count(&result, IronCadLossCode::RecordHeaderUnrecognized), 0);
    assert_eq!(count(&result, IronCadLossCode::KernelUnrecognized), 0);
    assert_eq!(count(&result, IronCadLossCode::UnitsUnrecognized), 0);
    assert_eq!(count(&result, IronCadLossCode::FeatureShapeRetained), 1);
    assert_eq!(result.ir().geometry.bodies.len(), 1);
    assert_eq!(result.ir().geometry.faces.len(), 1);
    let root = result
        .ir()
        .model
        .product_definitions
        .iter()
        .find(|d| d.is_root())
        .unwrap();
    assert_eq!(
        root.units.as_ref().unwrap().length,
        cadmpeg_ir::design::units::UnitSymbol::In
    );
    assert_placement(
        placement(&result, "SamplePart"),
        IDENTITY,
        [30.0, -20.0, 10.0],
    );
}

#[test]
fn smartpaint_appearances_layers_and_empty_auxiliary_streams_project_cleanly() {
    let result = decode(SCENE);
    let model = &result.ir().model;
    assert_eq!(model.appearances.len(), 2);
    assert_eq!(model.appearance_bindings.len(), 5);
    assert_eq!(model.tessellations.len(), 5);
    assert_eq!(model.presentation_layers.len(), 3);
    let layer_summary: Vec<_> = model
        .presentation_layers
        .iter()
        .map(|layer| (layer.name.as_str(), layer.visible))
        .collect();
    assert_eq!(
        layer_summary,
        [
            ("Base", Some(true)),
            ("BOM", Some(true)),
            ("HiddenAnnotations", Some(false)),
        ]
    );
    let pending = IronCadLossCode::SceneStreamsPending.note("").code;
    for cleared in ["`PMIDraftDb`", "`Image Data`"] {
        assert!(!result
            .report()
            .losses
            .iter()
            .any(|loss| loss.code == pending && loss.message.contains(cleared)));
    }
    assert!(
        cadmpeg_check::validate::validate_neutral(result.ir())
            .unwrap()
            .is_ok(),
        "decoded scene with SmartPaint appearances and layers validates neutrally"
    );
}

#[test]
fn legacy_scene_decodes_embedded_image_assets_and_layers() {
    let sat = minimal_sat_plane();
    let mut sd = vec![0u8; 32];
    let brep_start = u64::try_from(sd.len()).unwrap();
    sd.extend_from_slice(&[0u8; 16]);
    sd.extend_from_slice(&1_u32.to_le_bytes());
    sd.extend_from_slice(&1_u32.to_le_bytes());
    sd.extend_from_slice(&u32::try_from(sat.len()).unwrap().to_le_bytes());
    sd.extend_from_slice(&sat);
    let brep_end = u64::try_from(sd.len()).unwrap();
    let place = legacy_placement_sd(0.0, 0.0, 0.0);
    sd.extend_from_slice(&place);
    let place_end = u64::try_from(sd.len()).unwrap();
    sd.resize(sd.len().max(4096), 0);

    let mut sc = legacy_sc_one_part(
        0x88,
        0x8003,
        9,
        "Plate",
        (brep_start, brep_end),
        (brep_end, place_end),
    );
    sc.resize(sc.len().max(4096), 0);
    let mut pa = legacy_access_one_part(0xfffd, 9);
    pa.resize(pa.len().max(4096), 0);
    let mut dd = legacy_doc_data(0x11, 0.1, "Millimeters", "mm");
    dd.resize(dd.len().max(4096), 0);

    // Raw version 3 Image Data holding one 2x1 RGB swatch.
    let mut img = 3_u16.to_le_bytes().to_vec();
    let img_path = b"C:\\textures\\swatch.tif";
    img.push(u8::try_from(img_path.len()).unwrap());
    img.extend_from_slice(img_path);
    img.extend_from_slice(&2_u32.to_le_bytes());
    img.extend_from_slice(&1_u32.to_le_bytes());
    img.extend_from_slice(&3_u32.to_le_bytes());
    img.extend_from_slice(&[10, 20, 30]);
    img.extend_from_slice(&0_u32.to_le_bytes());
    img.extend_from_slice(&[200, 100, 50, 10, 20, 30]);

    // Raw legacy Shared Objects holding one layer.
    let mut so = vec![0x0b, 0x00, 0x08, 0x00];
    so.extend_from_slice(&[
        0x3f, 0xd0, 0xe2, 0x3d, 0x2d, 0x92, 0xcf, 0x11, 0xac, 0x2e, 0x00, 0xa0, 0x24, 0x58, 0x1e,
        0x5c,
    ]);
    so.extend_from_slice(&1_u32.to_le_bytes());
    so.extend_from_slice(&0_u32.to_le_bytes());
    so.push(4);
    so.extend_from_slice(b"Base");
    so.push(7);
    so.extend_from_slice(b"Primary");
    so.extend_from_slice(&4_u32.to_le_bytes());
    so.extend_from_slice(&1_u32.to_le_bytes());
    so.extend_from_slice(&0_u32.to_le_bytes());
    so.extend_from_slice(&[0, 0, 255, 0]);

    let bytes = scene_cfb(&[
        (crate::container::DOCUMENT_DATA, &dd),
        (crate::container::PUBLIC_ACCESS, &pa),
        (crate::container::SHAPE_CONTENTS, &sc),
        (crate::container::SHAPE_DATA, &sd),
        ("Image Data", &img),
        ("Shared Objects", &so),
    ]);
    let result = IronCadCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .unwrap();
    assert_eq!(result.ir().model.assets.len(), 1);
    assert_eq!(
        result.ir().model.assets[0]
            .name
            .as_ref()
            .map(cadmpeg_core::text::NonBlankString::as_str),
        Some("swatch.tif")
    );
    assert_eq!(result.ir().model.presentation_layers.len(), 1);
    assert_eq!(result.ir().model.presentation_layers[0].name, "Base");
    assert!(result.report().losses.iter().any(|loss| {
        loss.message
            == format!(
                "stream `Shared Objects` of {} bytes is decoded in part",
                so.len()
            )
    }));
    assert!(cadmpeg_check::validate::validate_neutral(result.ir())
        .unwrap()
        .is_ok());
}

#[test]
fn legacy_scene_decodes_smartpaint_item_seven_appearance() {
    let sat = minimal_sat_plane();
    let mut sd = vec![0u8; 32];
    let brep_start = u64::try_from(sd.len()).unwrap();
    sd.extend_from_slice(&[0u8; 16]);
    sd.extend_from_slice(&1_u32.to_le_bytes());
    sd.extend_from_slice(&1_u32.to_le_bytes());
    sd.extend_from_slice(&u32::try_from(sat.len()).unwrap().to_le_bytes());
    sd.extend_from_slice(&sat);
    let paint_start = u64::try_from(sd.len()).unwrap();
    let mut paint = vec![0_u8; 185];
    paint[..16].copy_from_slice(&[
        0x53, 0x8f, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0xc0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x46,
    ]);
    paint[20..28].copy_from_slice(&0.75_f64.to_le_bytes());
    paint[28..36].copy_from_slice(&0.25_f64.to_le_bytes());
    paint[36..44].copy_from_slice(&0.5_f64.to_le_bytes());
    paint[92..100].copy_from_slice(&150.0_f64.to_le_bytes());
    paint[140..148].copy_from_slice(&1.5_f64.to_le_bytes());
    sd.extend_from_slice(&paint);
    let paint_end = u64::try_from(sd.len()).unwrap();
    let place = legacy_placement_sd(0.0, 0.0, 0.0);
    sd.extend_from_slice(&place);
    let place_end = u64::try_from(sd.len()).unwrap();
    sd.resize(sd.len().max(4096), 0);

    let item = |kind: u16, off: u64| {
        let mut b = Vec::with_capacity(24);
        b.extend_from_slice(&kind.to_le_bytes());
        b.extend_from_slice(&0x8003_u16.to_le_bytes());
        b.extend_from_slice(&1_u32.to_le_bytes());
        b.extend_from_slice(&0_u64.to_le_bytes());
        b.extend_from_slice(&off.to_le_bytes());
        b
    };
    let end = |off: u64| {
        let mut b = vec![0u8; 16];
        b.extend_from_slice(&off.to_le_bytes());
        b
    };
    let mut sc = 0x88_u32.to_le_bytes().to_vec();
    sc.resize(16, 0);
    sc.extend_from_slice(&item(0x0c, brep_start));
    sc.extend_from_slice(&item(0x07, paint_start));
    sc.extend_from_slice(&end(paint_end));
    sc.extend_from_slice(&9_u32.to_le_bytes());
    sc.push(5);
    sc.extend_from_slice(b"Plate");
    sc.extend_from_slice(&0_u32.to_le_bytes());
    sc.extend_from_slice(&item(0x04, paint_end));
    sc.extend_from_slice(&end(place_end));
    sc.resize(sc.len().max(4096), 0);

    let mut pa = legacy_access_one_part(0xfffd, 9);
    pa.resize(pa.len().max(4096), 0);
    let mut dd = legacy_doc_data(0x11, 0.1, "Millimeters", "mm");
    dd.resize(dd.len().max(4096), 0);

    let bytes = scene_cfb(&[
        (crate::container::DOCUMENT_DATA, &dd),
        (crate::container::PUBLIC_ACCESS, &pa),
        (crate::container::SHAPE_CONTENTS, &sc),
        (crate::container::SHAPE_DATA, &sd),
    ]);
    let result = IronCadCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .unwrap();
    let model = &result.ir().model;
    assert_eq!(model.appearances.len(), 1);
    assert_eq!(model.appearance_bindings.len(), 1);
    assert_eq!(
        model.appearances[0].schema.as_deref(),
        Some("IronCAD SmartPaint")
    );
    assert!(cadmpeg_check::validate::validate_neutral(result.ir())
        .unwrap()
        .is_ok());
}

/// Decodes a legacy scene whose part has one display facet polygon through
/// `corners`.
fn decode_legacy_facet(corners: &[[f32; 2]]) -> cadmpeg_ir::codec::DecodeResult {
    let mut facet = Vec::new();
    facet.extend_from_slice(&(-3_i32).to_le_bytes());
    for word in [7_u32, 10, 0, 0, 1, 1, 1, 1, 1, 0, 0] {
        facet.extend_from_slice(&word.to_le_bytes());
    }
    facet.extend_from_slice(&[
        0x47, 0x8f, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0xc0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x46,
    ]);
    let arity = u16::try_from(corners.len()).unwrap();
    let words = arity + 1;
    for word in [
        1_u32,
        0x0500,
        3,
        u32::from(arity),
        1,
        u32::from(words),
        3,
        0,
    ] {
        facet.extend_from_slice(&word.to_le_bytes());
    }
    for [x, y] in corners {
        for c in [*x, *y, 0.0, 0.0, 0.0, 1.0] {
            facet.extend_from_slice(&c.to_le_bytes());
        }
    }
    for word in std::iter::once(0xc000 | arity).chain((0..arity).map(|at| 0x8000 | at)) {
        facet.extend_from_slice(&word.to_le_bytes());
    }
    facet.extend_from_slice(&vec![0_u8; usize::from(words)]);
    for triple in [[0_u16, 0, 0], [words, words, 0]] {
        for word in triple {
            facet.extend_from_slice(&word.to_le_bytes());
        }
    }
    facet.extend_from_slice(&0_u32.to_le_bytes());
    IronCadCodec
        .decode(
            &mut Cursor::new(legacy_facet_scene(&facet)),
            &DecodeOptions::default(),
        )
        .unwrap()
}

/// A version `0x11` scene whose one part has `facet` as its `kind = 10` record.
fn legacy_facet_scene(facet: &[u8]) -> Vec<u8> {
    let sat = minimal_sat_plane();
    let mut sd = vec![0u8; 32];
    let facet_start = u64::try_from(sd.len()).unwrap();
    sd.extend_from_slice(facet);

    let brep_start = u64::try_from(sd.len()).unwrap();
    sd.extend_from_slice(&[0u8; 16]);
    sd.extend_from_slice(&1_u32.to_le_bytes());
    sd.extend_from_slice(&1_u32.to_le_bytes());
    sd.extend_from_slice(&u32::try_from(sat.len()).unwrap().to_le_bytes());
    sd.extend_from_slice(&sat);
    let brep_end = u64::try_from(sd.len()).unwrap();

    let place = legacy_placement_sd(0.0, 0.0, 0.0);
    sd.extend_from_slice(&place);
    let place_end = u64::try_from(sd.len()).unwrap();
    sd.resize(sd.len().max(4096), 0);

    let item = |kind: u16, off: u64| {
        let mut b = Vec::with_capacity(24);
        b.extend_from_slice(&kind.to_le_bytes());
        b.extend_from_slice(&0x8003_u16.to_le_bytes());
        b.extend_from_slice(&1_u32.to_le_bytes());
        b.extend_from_slice(&0_u64.to_le_bytes());
        b.extend_from_slice(&off.to_le_bytes());
        b
    };
    let end = |off: u64| {
        let mut b = vec![0u8; 16];
        b.extend_from_slice(&off.to_le_bytes());
        b
    };
    let mut sc = 0x88_u32.to_le_bytes().to_vec();
    sc.resize(16, 0);
    sc.extend_from_slice(&item(0x0a, facet_start));
    sc.extend_from_slice(&item(0x0c, brep_start));
    sc.extend_from_slice(&end(brep_end));
    sc.extend_from_slice(&9_u32.to_le_bytes());
    sc.push(5);
    sc.extend_from_slice(b"Plate");
    sc.extend_from_slice(&0_u32.to_le_bytes());
    sc.extend_from_slice(&item(0x04, brep_end));
    sc.extend_from_slice(&end(place_end));
    sc.resize(sc.len().max(4096), 0);

    let mut pa = legacy_access_one_part(0xfffd, 9);
    pa.resize(pa.len().max(4096), 0);
    let mut dd = legacy_doc_data(0x11, 0.1, "Millimeters", "mm");
    dd.resize(dd.len().max(4096), 0);

    scene_cfb(&[
        (crate::container::DOCUMENT_DATA, &dd),
        (crate::container::PUBLIC_ACCESS, &pa),
        (crate::container::SHAPE_CONTENTS, &sc),
        (crate::container::SHAPE_DATA, &sd),
    ])
}

#[test]
fn a_self_crossing_display_facet_keeps_its_triangles_and_is_reported() {
    let result = decode_legacy_facet(&[[0.0, 0.0], [0.04, 0.04], [0.04, 0.0], [0.0, 0.02]]);
    let cadmpeg_ir::tessellation::TessellationMesh::ShadedList { triangles, .. } =
        result.ir().model.tessellations[0].mesh()
    else {
        panic!("expected ShadedList mesh");
    };
    assert_eq!(triangles.len(), 2);
    assert_eq!(count(&result, IronCadLossCode::FaceCutApproximated), 1);
}

#[test]
fn legacy_scene_decodes_display_facet_mesh_item_ten() {
    let result = decode_legacy_facet(&[[0.0, 0.0], [0.01, 0.0], [0.0, 0.01]]);
    let model = &result.ir().model;
    assert_eq!(model.tessellations.len(), 1);
    match model.tessellations[0].mesh() {
        cadmpeg_ir::tessellation::TessellationMesh::ShadedList {
            vertices,
            triangles,
        } => {
            assert_eq!(vertices.len(), 3);
            assert_eq!(triangles.as_slice(), &[[0, 1, 2]]);
        }
        other => panic!("expected ShadedList mesh, got {other:?}"),
    }
    assert!(cadmpeg_check::validate::validate_neutral(result.ir())
        .unwrap()
        .is_ok());
}

#[test]
fn a_legacy_face_table_without_facets_costs_no_loss() {
    let mut table = (-2_i32).to_le_bytes().to_vec();
    for word in [7_u32, 10, 0, 0, 1, 0, 2, 9, 9, 8] {
        table.extend_from_slice(&word.to_le_bytes());
    }
    let unread = |record: &[u8]| {
        let result = IronCadCodec
            .decode(
                &mut Cursor::new(legacy_facet_scene(record)),
                &DecodeOptions::default(),
            )
            .unwrap();
        assert!(result.ir().model.tessellations.is_empty());
        count(&result, IronCadLossCode::FrameUnreadable)
    };
    assert_eq!(unread(&table), 0);
    assert_eq!(unread(&table[..table.len() - 4]), 1);
}
