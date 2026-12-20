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

#[test]
fn class_suffix_reads_the_longest_name_and_rejects_an_unequal_word() {
    let mut bytes = vec![0xea, 1, 0, 0, 0, 0x81, 0xfd, 0x97, 0xfe];
    class_tail(&mut bytes, "EdgeFillet", 0x1b1d);
    assert_eq!(class_suffix(&bytes).as_deref(), Some("EdgeFillet"));

    let mut dotted = vec![0xea, 1, 0, 0, 0, 0x81];
    class_tail(&mut dotted, "Formula.1", 0x10);
    assert_eq!(class_suffix(&dotted).as_deref(), Some("Formula.1"));

    let mut rejected = vec![0xea, 1, 0, 0, 0, 0x81];
    rejected.extend([0x04, b'P', b'a', b'd', 0x80]);
    rejected.extend(0x1932_u32.to_le_bytes());
    rejected.extend([0x80]);
    rejected.extend(1_u32.to_le_bytes());
    rejected.extend([0x80]);
    rejected.extend(2_u32.to_le_bytes());
    rejected.extend([0x80]);
    rejected.extend(3_u32.to_le_bytes());
    rejected.extend([0x00, 0x01, 0x00, 0x82]);
    assert_eq!(class_suffix(&rejected), None);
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
