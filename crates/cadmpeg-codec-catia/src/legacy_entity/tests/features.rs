// SPDX-License-Identifier: Apache-2.0
//! Legacy class-suffix features.

use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::design::feature::{FeatureOperation, OperationFamily};
use cadmpeg_ir::design::options::{Boolean, BooleanOp, Targets};
use cadmpeg_ir::design::parameter::ParameterOwner;
use cadmpeg_ir::design::selection::Anchor;
use cadmpeg_ir::topology::Unstated;
use cadmpeg_test_support::wire;

use crate::legacy_entity::class_suffix;
use crate::test_support::test_container::outer_container_catpart;
use crate::test_support::test_parameters::name;
use crate::CatiaCodec;

fn class_tail(bytes: &mut Vec<u8>, class_name: &str, selector: u32) {
    bytes.push(u8::try_from(class_name.len() + 1).expect("short class"));
    bytes.extend(class_name.as_bytes());
    bytes.push(0x80);
    bytes.extend(selector.to_le_bytes());
    let word = 0x3739_82e7_u32;
    bytes.push(0x80);
    bytes.extend(word.to_le_bytes());
    bytes.push(0x80);
    bytes.extend(word.to_le_bytes());
    bytes.push(0x80);
    bytes.extend(0x62f1_99f1_u32.to_le_bytes());
    bytes.extend([0x00, 0x01, 0x00, 0x82]);
}

fn identity(bytes: &mut Vec<u8>, entity_id: u32) {
    bytes.push(0xea);
    bytes.extend(entity_id.to_le_bytes());
    bytes.push(0x81);
}

fn inline_value(bytes: &mut Vec<u8>, role: &str, value: f64) {
    bytes.push(u8::try_from(role.len() + 1).expect("short role"));
    bytes.extend(role.as_bytes());
    bytes.push(0x80);
    bytes.extend(1_u32.to_le_bytes());
    bytes.extend([0xe8, 0x01, 0x00, 0x01]);
    bytes.push(0xe6);
    bytes.extend(value.to_bits().to_le_bytes());
    bytes.push(0xfe);
}

fn catalog(bytes: &mut Vec<u8>) {
    bytes.extend(b"\xde\x04\xfe\xfe\x12CATCatalogManager");
}

/// One part run: a sketch, a pad that owns `Depth`, and a separate `Diameter`.
fn part_run() -> Vec<u8> {
    let mut bytes = Vec::new();
    identity(&mut bytes, 1);
    class_tail(&mut bytes, "Sketch", 0x192f);
    identity(&mut bytes, 2);
    inline_value(&mut bytes, "Depth", 12.5);
    class_tail(&mut bytes, "Pad", 0x1932);
    identity(&mut bytes, 3);
    inline_value(&mut bytes, "Diameter", 8.0);
    catalog(&mut bytes);
    bytes
}

fn unequal_class_tail(bytes: &mut Vec<u8>, class_name: &str) {
    bytes.push(u8::try_from(class_name.len() + 1).expect("short class"));
    bytes.extend(class_name.as_bytes());
    for word in [0x1932_u32, 1, 2, 3] {
        bytes.push(0x80);
        bytes.extend(word.to_le_bytes());
    }
    bytes.extend([0x00, 0x01, 0x00, 0x82]);
}

#[test]
fn class_suffix_reads_equal_page_and_unequal_four_word_names() {
    let mut bytes = vec![0xea, 1, 0, 0, 0, 0x81, 0xfd, 0x97, 0xfe];
    class_tail(&mut bytes, "EdgeFillet", 0x1b1d);
    assert_eq!(class_suffix(&bytes).as_deref(), Some("EdgeFillet"));

    let mut dotted = vec![0xea, 1, 0, 0, 0, 0x81];
    class_tail(&mut dotted, "Formula.1", 0x10);
    assert_eq!(class_suffix(&dotted).as_deref(), Some("Formula.1"));

    let mut unequal = vec![0xea, 1, 0, 0, 0, 0x81];
    unequal_class_tail(&mut unequal, "Pad");
    assert_eq!(class_suffix(&unequal).as_deref(), Some("Pad"));

    let word = 0x3739_82e7_u32;
    let mut paged = vec![0xea, 1, 0, 0, 0, 0x81, 0x04, b'P', b'a', b'd', 0xd1, 0x01];
    for value in [word, word, 0x62f1_99f1] {
        paged.push(0x80);
        paged.extend(value.to_le_bytes());
    }
    paged.extend([0x00, 0x01, 0x00, 0x82]);
    assert_eq!(class_suffix(&paged).as_deref(), Some("Pad"));

    let mut page_unequal = vec![0xea, 1, 0, 0, 0, 0x81, 0x04, b'P', b'a', b'd', 0xd1, 0x01];
    for value in [1_u32, 2, 3] {
        page_unequal.push(0x80);
        page_unequal.extend(value.to_le_bytes());
    }
    page_unequal.extend([0x00, 0x01, 0x00, 0x82]);
    assert_eq!(class_suffix(&page_unequal), None);

    let mut zero_selector = vec![0xea, 1, 0, 0, 0, 0x81, 0x04, b'P', b'a', b'd'];
    for value in [0_u32, 1, 2, 3] {
        zero_selector.push(0x80);
        zero_selector.extend(value.to_le_bytes());
    }
    zero_selector.extend([0x00, 0x01, 0x00, 0x82]);
    assert_eq!(class_suffix(&zero_selector), None);
}

#[test]
fn an_unequal_four_word_suffix_transfers_in_identity_order() {
    let mut bytes = Vec::new();
    identity(&mut bytes, 1);
    unequal_class_tail(&mut bytes, "Sketch");
    identity(&mut bytes, 2);
    unequal_class_tail(&mut bytes, "Pad");
    catalog(&mut bytes);
    let (framed, _) = outer_container_catpart(&bytes);
    let decoded = CatiaCodec
        .decode(&mut Cursor::new(framed), &DecodeOptions::default())
        .expect("decode unequal class suffix");
    let [sketch, pad] = decoded.ir().design.features.as_slice() else {
        panic!(
            "sketch then pad, got {:?}",
            decoded
                .ir()
                .design
                .features
                .iter()
                .map(|feature| feature.name.clone())
                .collect::<Vec<_>>()
        );
    };
    assert_eq!(sketch.name.as_deref(), Some("Sketch"));
    assert_eq!(
        sketch.definition.operation,
        FeatureOperation::unresolved(OperationFamily::Sketch)
    );
    assert_eq!(pad.name.as_deref(), Some("Pad"));
    assert!(matches!(
        pad.definition.operation,
        FeatureOperation::Extrude(_)
    ));
    assert!(sketch.id < pad.id);
}

#[test]
fn an_unresolved_part_run_transfers_class_suffix_features_in_source_order() {
    let (bytes, _) = outer_container_catpart(&part_run());
    let decoded = CatiaCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode legacy class suffix");
    assert_eq!(
        wire::coverage_count(
            decoded.report(),
            crate::coverage::DECODED_LEGACY_ENTITY_RUN_COUNT.as_str()
        ),
        1
    );
    let [sketch, pad] = decoded.ir().design.features.as_slice() else {
        panic!(
            "sketch then pad, got {:?}",
            decoded
                .ir()
                .design
                .features
                .iter()
                .map(|feature| feature.name.clone())
                .collect::<Vec<_>>()
        );
    };
    assert_eq!(sketch.name.as_deref(), Some("Sketch"));
    assert_eq!(
        sketch.definition.operation,
        FeatureOperation::unresolved(OperationFamily::Sketch)
    );
    assert_eq!(sketch.unstated, Some(Unstated::Members));
    assert_eq!(pad.name.as_deref(), Some("Pad"));
    let FeatureOperation::Extrude(extrude) = &pad.definition.operation else {
        panic!("pad is an extrude");
    };
    assert_eq!(
        extrude.output.boolean,
        Some(Boolean::Apply {
            op: BooleanOp::Join,
            targets: Some(Targets::unread(Anchor::Current)),
        })
    );
    assert_eq!(pad.unstated, Some(Unstated::Members));
    assert!(sketch.id < pad.id);

    let depth = decoded
        .ir()
        .design
        .parameters
        .iter()
        .find(|parameter| name(parameter) == "Depth")
        .expect("pad depth");
    assert_eq!(depth.owner, Some(ParameterOwner::Feature(pad.id.clone())));
    let diameter = decoded
        .ir()
        .design
        .parameters
        .iter()
        .find(|parameter| name(parameter) == "Diameter")
        .expect("unrelated diameter");
    assert_eq!(diameter.owner, None);
    let validation =
        cadmpeg_ir::validate::validate_neutral(decoded.ir()).expect("validate the neutral model");
    assert!(validation.is_ok(), "{:?}", validation.findings);
}

#[test]
fn two_part_runs_transfer_no_class_suffix_feature() {
    let mut stream = part_run();
    stream.extend(part_run());
    let (bytes, _) = outer_container_catpart(&stream);
    let decoded = CatiaCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode two part runs");
    assert!(decoded.ir().design.features.is_empty());
}
