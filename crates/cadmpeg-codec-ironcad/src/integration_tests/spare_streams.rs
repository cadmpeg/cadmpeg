// SPDX-License-Identifier: Apache-2.0
//! What a scene keeps when a stream that it can spare does not read, and when
//! it holds no body.

use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions, DecodeResult};
use cadmpeg_ir::design::units::UnitSymbol;
use cadmpeg_ir::unknown::part::record_undecoded_kind;

use crate::container::{BREP_DATA, DOCUMENT_DATA, SHAPE_CONTENTS, SHAPE_DATA};
use crate::loss::IronCadLossCode;
use crate::test_support::{framed, node, plane_face_body, record, scene_cfb};
use crate::IronCadCodec;

const ACIS: u32 = 0x8000_0001;

fn decode(streams: &[(&str, &[u8])], options: &DecodeOptions) -> DecodeResult {
    IronCadCodec
        .decode(&mut Cursor::new(scene_cfb(streams)), options)
        .unwrap()
}

fn one_part() -> Vec<u8> {
    let body = plane_face_body();
    framed(&node(&[node(&[
        node(&[node(&[node(&[])]), record(ACIS, &body)]),
        record(ACIS, &body),
    ])]))
}

fn pending<'a>(result: &'a DecodeResult, stream: &str) -> Vec<&'a str> {
    let code = IronCadLossCode::SceneStreamsPending.note("").code;
    result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == code && loss.message.contains(&format!("`{stream}`")))
        .map(|loss| loss.message.as_str())
        .collect()
}

/// A frame whose one block is no zlib stream.
fn damaged_frame() -> Vec<u8> {
    let mut stream = framed(b"payload");
    let block = stream.len() - 4;
    stream[20..block].fill(0xff);
    stream
}

#[test]
fn a_scene_without_a_body_states_its_root_product_and_units() {
    let entry = |scale: f64, unit: &str, short: &str| {
        [
            vec![0, 0],
            scale.to_le_bytes().to_vec(),
            crate::test_support::name(unit),
            crate::test_support::name(short),
            crate::test_support::name("2,5"),
        ]
        .concat()
    };
    let document = [
        crate::test_support::name("scene.ics"),
        entry(0.0254, "Inches", "in"),
        entry(std::f64::consts::PI / 180.0, "Degrees", "deg"),
        entry(1.0, "Centimeters", "cm"),
        entry(1.0, "Kilograms", "kg"),
    ]
    .concat();
    let result = decode(
        &[
            (DOCUMENT_DATA, &document),
            (SHAPE_CONTENTS, &framed(&[0; 16])),
            (SHAPE_DATA, &framed(&[0; 16])),
        ],
        &DecodeOptions::default(),
    );
    assert!(result.ir().geometry.bodies.is_empty());
    assert!(!result.report().geometry_transferred());
    let root = result
        .ir()
        .model
        .product_definitions
        .iter()
        .find(|definition| definition.is_root())
        .expect("a root product");
    assert_eq!(root.units.as_ref().unwrap().length, UnitSymbol::In);
}

fn assert_a_stream_that_does_not_unframe_states_the_reason(stream: &str) {
    let result = decode(
        &[
            (BREP_DATA, &one_part()),
            (DOCUMENT_DATA, &[]),
            (SHAPE_DATA, &framed(&[0; 16])),
            (stream, &damaged_frame()),
        ],
        &DecodeOptions::default(),
    );
    assert_eq!(result.ir().geometry.bodies.len(), 1);
    let messages = pending(&result, stream);
    let [message] = messages.as_slice() else {
        panic!("one loss of `{stream}`: {messages:?}");
    };
    let (_, reason) = message
        .split_once(" is not decoded: ")
        .unwrap_or_else(|| panic!("{message}"));
    assert!(!reason.is_empty());
}

#[test]
fn an_appearance_stream_that_does_not_unframe_states_the_reason() {
    assert_a_stream_that_does_not_unframe_states_the_reason("Public Access Data");
}

#[test]
fn a_layer_stream_that_does_not_unframe_states_the_reason() {
    assert_a_stream_that_does_not_unframe_states_the_reason("Shared Objects");
}

#[test]
fn framed_acis_body_without_carriers_charges_blocking_loss() {
    use crate::test_support::{acis_stream, Sab};
    use cadmpeg_ir::report::Severity;

    let body = acis_stream(&[
        Sab::Name("body"),
        Sab::Ref(-1),
        Sab::Ref(-1),
        Sab::Ref(-1),
        Sab::Ref(-1),
        Sab::Ref(-1),
        Sab::Ref(-1),
        Sab::End,
    ]);
    let brep = framed(&node(&[node(&[
        node(&[node(&[node(&[])]), record(ACIS, &body)]),
        record(ACIS, &body),
    ])]));
    let result = decode(
        &[
            (BREP_DATA, &brep),
            (DOCUMENT_DATA, &[]),
            (SHAPE_DATA, &framed(&[0; 16])),
        ],
        &DecodeOptions::default(),
    );
    assert!(!result.report().geometry_transferred());
    let found = result
        .report()
        .losses
        .iter()
        .find(|loss| loss.code.local_code() == "geometry.framed-without-carriers")
        .unwrap_or_else(|| {
            panic!(
                "expected geometry.framed-without-carriers loss, got {:?}",
                result.report().losses
            )
        });
    assert_eq!(found.severity, Severity::Blocking);
}

#[test]
fn empty_parasolid_transmit_does_not_charge_framed_without_carriers() {
    const PARASOLID: u32 = 0x8000_0002;
    let empty = crate::test_support::parasolid_record(
        ": TRANSMIT FILE created by modeller version 3401176",
        0,
    );
    let brep = framed(&node(&[node(&[
        node(&[node(&[node(&[])]), record(PARASOLID, &empty)]),
        record(PARASOLID, &empty),
    ])]));
    let result = decode(
        &[
            (BREP_DATA, &brep),
            (DOCUMENT_DATA, &[]),
            (SHAPE_DATA, &framed(&[0; 16])),
        ],
        &DecodeOptions::default(),
    );
    assert!(!result.report().geometry_transferred());
    assert!(result
        .report()
        .losses
        .iter()
        .all(|loss| loss.code.local_code() != "geometry.framed-without-carriers"));
}

/// `bytes` with the first two data sectors of the stream of `length` bytes
/// exchanged in place and in the table, so that its chain is not contiguous.
fn fragmented(mut bytes: Vec<u8>, content: &[u8]) -> Vec<u8> {
    const SECTOR: usize = 512;
    let word = |bytes: &[u8], at: usize| u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
    let at = bytes
        .windows(content.len())
        .position(|window| window == content)
        .expect("the stream lies in one run");
    let second = u32::try_from(at / SECTOR).unwrap();
    let [first, second, third] = [second - 1, second, second + 1];
    let fat = SECTOR * (usize::try_from(word(&bytes, 76)).unwrap() + 1);
    let entry = |sector: u32| fat + 4 * usize::try_from(sector).unwrap();
    assert_eq!(word(&bytes, entry(first)), second);
    let after = word(&bytes, entry(third));
    for (sector, next) in [(first, third), (third, second), (second, after)] {
        bytes[entry(sector)..entry(sector) + 4].copy_from_slice(&next.to_le_bytes());
    }
    let (left, right) = bytes[at + SECTOR..at + 3 * SECTOR].split_at_mut(SECTOR);
    left.swap_with_slice(right);
    bytes
}

#[test]
fn a_spare_stream_whose_joined_copy_has_no_budget_is_given_up_with_its_digest() {
    let animation: Vec<u8> = (0..10_240_u32).flat_map(u32::to_le_bytes).collect();
    let bytes = fragmented(
        scene_cfb(&[
            (BREP_DATA, &one_part()),
            (DOCUMENT_DATA, &[]),
            (SHAPE_DATA, &framed(&[0; 16])),
            ("Animation", &animation),
        ]),
        &animation,
    );
    let mut options = DecodeOptions::default();
    options.policy.limits.max_retained_bytes = u64::try_from(animation.len()).unwrap() - 1;
    let result = IronCadCodec
        .decode(&mut Cursor::new(&bytes), &options)
        .unwrap();
    assert_eq!(result.ir().geometry.bodies.len(), 1);
    let losses = &result.report().losses;
    assert!(
        losses
            .iter()
            .any(|loss| loss.code == record_undecoded_kind() && loss.message.contains("Animation")),
        "{losses:?}"
    );
    let digest = cadmpeg_ir::hash::sha256_hex(&animation);
    assert!(result
        .source_fidelity()
        .retained_records()
        .values()
        .any(|record| record.sha256() == digest && record.data().is_none()));
}

#[test]
fn malformed_view_metainfo_and_hsf_streams_stay_pending_with_reason() {
    for (stream, bad) in [
        ("View", &[1_u8, 6, 0, 0][..]),
        ("MetaInfo", &[45_u8, 0, 0, 0][..]),
        ("HSF", &[11_u8, 0, 0, 0][..]),
    ] {
        let result = decode(
            &[
                (BREP_DATA, &one_part()),
                (DOCUMENT_DATA, &[]),
                (SHAPE_DATA, &framed(&[0; 16])),
                (stream, bad),
            ],
            &DecodeOptions::default(),
        );
        assert_eq!(result.ir().geometry.bodies.len(), 1);
        let messages = pending(&result, stream);
        let [message] = messages.as_slice() else {
            panic!("expected one loss for `{stream}`: {messages:?}");
        };
        assert!(
            message.contains(" is not decoded: "),
            "expected fail-closed reason for `{stream}`, got: {message}"
        );
    }
}
