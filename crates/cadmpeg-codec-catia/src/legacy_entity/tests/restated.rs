// SPDX-License-Identifier: Apache-2.0
//! The design of a part whose store is a legacy run.

use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions, DecodeResult};
use cadmpeg_ir::design::container::{Container, OrderedKind};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::shared::{Limit, Span};
use cadmpeg_ir::design::parameter::ParameterOwner;
use cadmpeg_ir::design::refs::Member;

use crate::native::CatiaNative;
use crate::test_support::test_container::{fragmented_catpart, outer_container_catpart};
use crate::test_support::test_legacy_run::{class_link, Run};
use crate::test_support::test_parameters::{name, text};
use crate::CatiaCodec;

const PART: [u8; 16] = [
    0x09, 0xdc, 0x64, 0x11, 0, 0, 1, 0x1e, 0x35, 0xdc, 0x47, 0xa1, 0, 0, 0, 0x01,
];

/// One object record with a name, an owner, and entity fields.
fn object(run: &mut Run, name: &str, owner: u32, fields: &[(&str, &[u32], bool)]) {
    run.raw(&[0x04, 0xfe, 0xfe])
        .name(name)
        .selector(owner)
        .raw(&[0xfe]);
    for (role, entities, list) in fields {
        run.name(role);
        if *list {
            run.selector(u32::try_from(entities.len()).expect("a short list"))
                .selector(0);
        }
        for entity in *entities {
            run.selector(*entity);
        }
    }
    run.raw(&[0xfe]);
}

/// A part whose body has the user's name `Block` and lists one pad.
fn part_with_a_pad() -> Run {
    let mut run = Run::new(&[]);
    run.identity(1).head("MechanicalPart", 7);
    run.typed_identity(2, &[0x81])
        .object("MainTool", 8, 0xd4)
        .object("_FtrList", 8, 0xf4)
        .head("Block", 7);
    run.typed_identity(3, &class_link(&PART, 62))
        .object("_FtrList", 8, 0xf4)
        .head("Pad", 7);
    run.typed_identity(4, &[0x81])
        .object("EndLimit", 8, 0xd4)
        .object("StartLimit", 8, 0xd4)
        .field_real("Prism_ThickThin1", 1.5)
        .head("Limit", 7);
    for (limit, length) in [(5, 12.5), (8, 2.5)] {
        run.typed_identity(limit, &[0x81])
            .object("Length", 8, 0xd4)
            .object("Type", 8, 0xd4)
            .value_head("Length", 7);
        run.typed_identity(limit + 1, &[0x81])
            .real_value("LENGTH", length)
            .value_head("Type", 7);
        run.typed_identity(limit + 2, &[0x81])
            .integer_value("PrismLimitType", 0);
        if limit == 5 {
            run.head("Limit", 7);
        }
    }
    run.open_objects();
    object(
        &mut run,
        "MechanicalPart",
        1,
        &[("MainTool", &[3], false), ("_FtrList", &[3], true)],
    );
    run.raw(&[0x04, 0xfe])
        .raw(&class_link(&PART, 62))
        .raw(&[0x81])
        .name("Block")
        .selector(2)
        .raw(&[0xfe])
        .name("_FtrList")
        .raw(&[0x82, 0x81, 0x85, 0xfe]);
    object(
        &mut run,
        "Pad",
        3,
        &[("EndLimit", &[5], false), ("StartLimit", &[8], false)],
    );
    for limit in [5, 8] {
        object(
            &mut run,
            "Limit",
            4,
            &[
                ("Length", &[limit + 1], false),
                ("Type", &[limit + 2], false),
            ],
        );
        object(&mut run, "Length", limit, &[]);
        object(&mut run, "Type", limit, &[]);
    }
    run
}

fn decode(file: Vec<u8>) -> DecodeResult {
    let decoded = CatiaCodec
        .decode(&mut Cursor::new(file), &DecodeOptions::default())
        .expect("decode a legacy part");
    let validation =
        cadmpeg_ir::validate::validate_neutral(decoded.ir()).expect("validate the neutral model");
    assert!(validation.is_ok(), "{:?}", validation.findings);
    decoded
}

fn has_loss(decoded: &DecodeResult, detail: &str) -> bool {
    let losses = &decoded.report().losses;
    losses.iter().any(|loss| loss.code.local_code() == detail)
}

fn assert_states_the_pad(decoded: &DecodeResult) {
    let design = &decoded.ir().design;
    let [pad] = design.features.as_slice() else {
        panic!("one feature, got {:?}", design.features);
    };
    let [Container::Ordered {
        name: body,
        kind: OrderedKind::Body,
        members,
        ..
    }] = design.containers.as_slice()
    else {
        panic!("one body, got {:?}", design.containers);
    };
    assert_eq!(body.as_deref(), Some("Block"));
    assert_eq!(*members, [Member::Feature(pad.id.clone())]);
    let FeatureOperation::Extrude(extrude) = &pad.definition.operation else {
        panic!("an extrude");
    };
    let Some(Span::Between { start, end }) = &extrude.span else {
        panic!("a span, got {:?}", extrude.span);
    };
    for (limit, stated) in [(start, "2.5[mm]"), (end, "12.5[mm]")] {
        let Limit::Amount(Dimension::Parameter(id)) = &**limit else {
            panic!("a length");
        };
        let length = design
            .parameters
            .iter()
            .find(|parameter| parameter.id == *id)
            .expect("the parameter of a limit");
        assert_eq!(text(length), stated);
        assert_eq!(length.owner, Some(ParameterOwner::Feature(pad.id.clone())));
    }
    let inline = design
        .parameters
        .iter()
        .find(|parameter| name(parameter) == "Prism_ThickThin1")
        .expect("the inline value");
    assert_eq!(inline.owner, Some(ParameterOwner::Feature(pad.id.clone())));
    assert_eq!(design.parameters.len(), 3);
}

#[test]
fn a_legacy_part_states_its_body_and_the_operands_of_its_features() {
    let (file, _) = outer_container_catpart(&part_with_a_pad().bytes);
    let length = u64::try_from(file.len()).expect("a file length");
    let decoded = decode(file);
    assert_states_the_pad(&decoded);
    assert!(!has_loss(&decoded, "history.modeling-scope-unresolved"));
    assert!(!has_loss(&decoded, "history.legacy-runs-unresolved"));
    let namespace = decoded
        .ir()
        .native
        .namespace_any("catia")
        .expect("the native namespace");
    let native = CatiaNative::load(namespace).expect("load the native records");
    let [graph] = native.object_graphs.as_slice() else {
        panic!("one graph");
    };
    let [run] = native.legacy_entity_runs.as_slice() else {
        panic!("one run");
    };
    assert_eq!(graph.legacy_run, Some(run.catalog_offset));
    assert_eq!(graph.outer_container, run.outer_container);
    assert!(graph.byte_offset >= length);
}

/// No container of the file declares the stream of the run.
#[test]
fn a_run_with_the_root_of_a_part_is_the_part_without_a_container() {
    let stream = part_with_a_pad().bytes;
    let (head, tail) = stream.split_at(stream.len() / 2);
    assert_states_the_pad(&decode(fragmented_catpart(&[head, tail]).0));
}

#[test]
fn two_runs_of_a_part_state_no_feature() {
    let mut stream = part_with_a_pad().bytes;
    stream.extend(part_with_a_pad().bytes);
    let decoded = decode(outer_container_catpart(&stream).0);
    assert!(decoded.ir().design.features.is_empty());
    assert!(has_loss(&decoded, "history.legacy-runs-unresolved"));
}
