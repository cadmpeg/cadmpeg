// SPDX-License-Identifier: Apache-2.0

use std::collections::HashMap;

use cadmpeg_ir::scalar::{Angle, FiniteReal};

use super::losses;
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
use crate::test_support::test_fixtures::parse;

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
