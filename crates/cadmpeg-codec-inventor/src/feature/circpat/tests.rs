// SPDX-License-Identifier: Apache-2.0

use std::collections::HashMap;

use cadmpeg_ir::scalar::{Angle, FiniteReal};

use super::{losses, read_suppression, tail, tail_slots};
use crate::design::ParameterValue;
use crate::feature::node::{Node, Nodes};
use crate::feature::operation::{Operation, PatternLaw};
use crate::feature::tests::{
    neutral_parameter, raw_parameter, reference, reference_list, segment, test_header,
    test_projection_index, test_property,
};
use crate::feature::{
    history, pattern, PmDcFeaturePropertyKind, PmDcFeatureReferenceFamily, PmDcPatternFamily,
    PmDcPatternFeature, PmDcPatternFeaturePayload, CIRCULAR_PATTERN_FEATURE_TYPE,
};
use crate::record_identity::{Located, RecordTypeId};
use crate::test_support::reference_list::reference_list_bytes;
use crate::test_support::test_fixtures::{content_at, parse};

fn circular(slots: Vec<crate::pmdc::PmDcReference>) -> PmDcPatternFeature {
    Located::new(
        PmDcPatternFeaturePayload {
            save_version_major: 20,
            header: test_header(),
            state: -1,
            outline_value: 0,
            properties: reference_list(&[]),
            value: 0,
            participants: reference_list(&[5]),
            family: PmDcPatternFamily::Circular,
            property_slots: slots,
            control: 0,
            extension_values: Vec::new(),
        },
        RecordTypeId::from_bytes(CIRCULAR_PATTERN_FEATURE_TYPE),
        segment(),
        20,
    )
}

#[test]
fn a_circular_record_reads_six_lead_references_before_its_tail() {
    let slots = [9, 10, 11, 12, 13, 14, 15, 16, 17]
        .into_iter()
        .map(reference)
        .collect::<Vec<_>>();
    let source = circular(slots);
    assert_eq!(tail(&source).len(), 3);
    assert_eq!(tail(&source)[0].index(), 15);
    assert_eq!(tail_slots(&source).collect::<Vec<_>>(), vec![6, 7, 8]);
}

fn suppression(count: u32, pairs: &[[u32; 2]]) -> Vec<u8> {
    let mut bytes = content_at(4, 20, &[]);
    bytes.extend_from_slice(&4u16.to_le_bytes());
    bytes.extend_from_slice(&0x3000u16.to_le_bytes());
    bytes.extend_from_slice(&count.to_le_bytes());
    if count != 0 {
        bytes.extend_from_slice(&0u32.to_le_bytes());
        bytes.extend_from_slice(&0u32.to_le_bytes());
    }
    for pair in pairs {
        bytes.extend_from_slice(&pair[0].to_le_bytes());
        bytes.extend_from_slice(&pair[1].to_le_bytes());
    }
    bytes
}

#[test]
fn an_empty_suppression_record_states_no_left_out_copy() {
    let pairs = parse(&suppression(0, &[]), |ctx, source| {
        read_suppression(ctx, source, 20)
    })
    .expect("read the suppression record");
    assert!(pairs.is_empty());
}

#[test]
fn a_suppression_record_reads_its_place_along_the_ring() {
    let pairs = parse(&suppression(2, &[[2, 1], [4, 1]]), |ctx, source| {
        read_suppression(ctx, source, 20)
    })
    .expect("read the suppression record");
    assert_eq!(pairs, vec![[2, 1], [4, 1]]);
}

#[test]
fn a_suppression_record_refuses_the_original_as_a_left_out_copy() {
    assert!(
        parse(&suppression(1, &[[1, 1]]), |ctx, source| read_suppression(
            ctx, source, 20
        ))
        .is_err()
    );
}

/// A list of references, as a record body states it.
fn list(values: &[u32]) -> Vec<u8> {
    let qualified: Vec<_> = values.iter().map(|value| value | 0x8000_0000).collect();
    reference_list_bytes(&qualified)
}

#[test]
fn a_circular_record_parses_its_tail_to_the_end_of_the_payload() {
    let mut bytes = content_at(9, 20, &[]);
    bytes.extend_from_slice(&(-1i32).to_le_bytes());
    bytes.extend_from_slice(&0u32.to_le_bytes());
    bytes.extend_from_slice(&list(&[]));
    bytes.extend_from_slice(&0u32.to_le_bytes());
    bytes.extend_from_slice(&list(&[3]));
    for index in [21u32, 22, 23, 24, 25, 26] {
        bytes.extend_from_slice(&(index | 0x8000_0000).to_le_bytes());
    }
    bytes.push(0);
    for index in [31u32, 0, 32] {
        bytes.extend_from_slice(&(index | 0x8000_0000).to_le_bytes());
    }
    let record = parse(&bytes, |_, source| {
        crate::feature::parse_pattern_feature(source, 20, PmDcPatternFamily::Circular)
    })
    .expect("read the circular record");
    assert_eq!(record.family, PmDcPatternFamily::Circular);
    assert_eq!(record.control, 0);
    assert_eq!(record.participants.references().len(), 1);
    assert_eq!(
        record
            .property_slots
            .iter()
            .map(|reference| reference.index())
            .collect::<Vec<_>>(),
        vec![21, 22, 23, 24, 25, 26, 31, 0, 32]
    );
}

#[test]
fn a_circular_mode_record_reads_its_value_and_the_values_after_it() {
    let mut bytes = content_at(7, 20, &[]);
    bytes.extend_from_slice(&3i16.to_le_bytes());
    bytes.extend_from_slice(&2u16.to_le_bytes());
    bytes.extend_from_slice(&0xffff_ffffu32.to_le_bytes());
    let record = parse(&bytes, |ctx, source| {
        crate::feature::parse_circular_pattern_mode(ctx, source, 20)
    })
    .expect("read the mode record");
    assert!(matches!(
        record.kind,
        crate::feature::PmDcFeaturePropertyKind::CircularPatternMode {
            type_value: 3,
            value: 2,
            ref values,
        } if values == &[0xffff_ffff]
    ));
}

#[test]
fn a_native_pattern_reports_the_missing_axis_boundary() {
    let source = circular(Vec::new());
    assert_eq!(
        super::native_reason(&source, |_| None),
        "its tail states no resolved work axis"
    );
}

#[test]
fn a_native_pattern_reports_the_control_guard_first() {
    let mut source = circular(Vec::new());
    source.edit(|payload| payload.control = 1);
    assert_eq!(
        super::native_reason(&source, |_| None),
        "its control byte states no field layout"
    );
}

#[test]
fn unqualified_tail_count_copies_are_checked_as_values() {
    let mut slots = vec![reference(0); 6];
    slots.push(crate::pmdc::PmDcReference::new(8, false).expect("count word"));
    slots.push(reference(19));
    let source = circular(slots);
    assert_eq!(tail_slots(&source).collect::<Vec<_>>(), vec![7]);
    assert!(super::count_copies_match(&source, 8));
    assert!(!super::count_copies_match(&source, 7));
}

/// A circular pattern of three instances whose last tail word is the
/// unqualified `word`, projected with the losses of the result.
fn project_with_count_word(word: u32) -> (bool, Vec<String>) {
    let (operation, losses) = project_with(word, &pattern::Operands::default());
    (operation.is_some(), losses)
}

/// The operation and the losses of that pattern. Record 60 holds a
/// dimensionless parameter of value 3.
fn project_with(word: u32, operands: &pattern::Operands) -> (Option<Operation>, Vec<String>) {
    let mut slots = vec![reference(0); 6];
    slots.extend([87, 71, 72, 86].map(reference));
    slots.push(crate::pmdc::PmDcReference::new(word, false).expect("count word"));
    let source = circular(slots);
    let properties = [
        test_property(
            86,
            PmDcFeaturePropertyKind::RdxVariable {
                name: String::new(),
                name_value: 0,
                nominal_value: 3,
                model_value: 3,
            },
        ),
        test_property(
            71,
            PmDcFeaturePropertyKind::WorkAxis {
                entity_flags: 0,
                values: Vec::new(),
                references: reference_list(&[]),
                marker: false,
                origin: [FiniteReal::ZERO; 3],
                span: [
                    FiniteReal::ZERO,
                    FiniteReal::ZERO,
                    FiniteReal::new(1.0).expect("finite"),
                ],
                state: 0,
            },
        ),
        test_property(
            85,
            PmDcFeaturePropertyKind::References {
                family: PmDcFeatureReferenceFamily::ObjectCollection,
                items: reference_list(&[96]),
            },
        ),
        test_property(
            95,
            PmDcFeaturePropertyKind::SurfaceBody {
                body: reference(97),
            },
        ),
    ];
    let raw = [raw_parameter(70), raw_parameter(60)];
    let read = [
        neutral_parameter(&raw[0], ParameterValue::Angle(Angle::HALF_TURN)),
        neutral_parameter(
            &raw[1],
            ParameterValue::Real(FiniteReal::new(3.0).expect("finite")),
        ),
    ];
    let index = test_projection_index(&properties, &raw, &read, &[], &[], &[], &[], &[]);
    let mut history = history::History::default();
    for (record, ordinal) in [(4, 2), (20, 7)] {
        history.placements.insert(
            record,
            history::HistoryPlacement {
                ordinal,
                kind: history::HistoryNodeKind::Feature,
                below_end_of_part: false,
                model_history: true,
                model_root: 0,
                holder: history::WorkGeometryHolder::User,
            },
        );
    }
    let projected = parse(&[], |ctx, _| {
        super::project(ctx, &source, &index, operands, &history, &HashMap::new())
    })
    .map(|result| result.expect("synthetic circular projection"));
    let operations = index.operations.borrow().clone();
    let nodes = [Node::feature(&source.identity, source.id(), 0, None).expect("node")];
    let losses = losses(
        std::iter::once(&source),
        Nodes {
            nodes: &nodes,
            operations: &operations,
        },
        &properties,
        &HashMap::new(),
    )
    .iter()
    .map(|note| note.code.local_code().to_owned())
    .collect();
    let operation = projected.and_then(|_| operations.get(&source.id()).cloned());
    (operation, losses)
}

#[test]
fn a_circular_count_keeps_the_parameter_that_drives_it() {
    let driver = |operands: &pattern::Operands| match project_with(0, operands).0 {
        Some(Operation::Pattern {
            law:
                PatternLaw::Circular {
                    count: 3,
                    count_parameter,
                    ..
                },
            ..
        }) => count_parameter,
        _ => panic!("circular pattern"),
    };
    assert_eq!(driver(&pattern::Operands::default()), None);
    let mut operands = pattern::Operands::default();
    let source = circular(vec![reference(0); 6]);
    operands.count_bindings.insert(
        (source.identity.segment_token.as_str().to_owned(), 86),
        Some(reference(61)),
    );
    assert_eq!(
        driver(&operands),
        Some(cadmpeg_ir::design::ids::ParameterId::compose(
            &cadmpeg_ir::identity_namespace!("inventor", "design", "parameter"),
            raw_parameter(60).identity.key().expect("identity key"),
        ))
    );
}

#[test]
fn a_pattern_with_a_matching_count_word_projects_and_charges_the_assumption() {
    let (projected, losses) = project_with_count_word(3);
    assert!(projected);
    assert_eq!(losses, ["feature.circular-pattern-count-copy-assumed"]);
}

#[test]
fn a_pattern_with_a_null_tail_word_charges_no_count_assumption() {
    let (projected, losses) = project_with_count_word(0);
    assert!(projected);
    assert!(losses.is_empty());
}

#[test]
fn a_pattern_with_a_differing_count_word_stays_native() {
    let (projected, losses) = project_with_count_word(4);
    assert!(!projected);
    assert_eq!(losses, ["feature.circular-pattern-operands-native"]);
}
