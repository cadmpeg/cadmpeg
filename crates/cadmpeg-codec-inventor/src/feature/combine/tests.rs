// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::feature::maps::BodyForm;
use crate::feature::operation::{CombineOp, Operation};
use crate::feature::tests::{reference, test_feature, test_projection_index, test_property};
use crate::test_support::test_fixtures::parse;

fn packed_reference_list(values: &[u32]) -> crate::pmdc::PmDcReferenceList {
    crate::pmdc::PmDcReferenceList::new(
        2,
        (!values.is_empty()).then_some(crate::pmdc::PmDcListMetadata::U32([1, 0])),
        values
            .iter()
            .copied()
            .map(crate::pmdc::PmDcReference::from_packed)
            .collect(),
    )
    .expect("synthetic packed reference list")
}

fn properties(
    targets: &[u32],
    tools: &[u32],
    operation: u16,
    keep: bool,
) -> Vec<PmDcFeatureProperty> {
    vec![
        test_property(
            1,
            PmDcFeaturePropertyKind::References {
                family: PmDcFeatureReferenceFamily::BodySelection,
                items: packed_reference_list(targets),
            },
        ),
        test_property(
            2,
            PmDcFeaturePropertyKind::References {
                family: PmDcFeatureReferenceFamily::ObjectCollection,
                items: packed_reference_list(tools),
            },
        ),
        test_property(
            3,
            PmDcFeaturePropertyKind::Enumeration {
                family: PmDcFeatureEnumFamily::PartOperation,
                type_value: 5,
                value: operation,
            },
        ),
        test_property(
            4,
            PmDcFeaturePropertyKind::Boolean {
                name: String::new(),
                name_value: 0,
                value: keep,
            },
        ),
        test_property(
            5,
            PmDcFeaturePropertyKind::SurfaceBody { body: reference(0) },
        ),
        test_property(
            6,
            PmDcFeaturePropertyKind::SurfaceBody { body: reference(0) },
        ),
        test_property(
            7,
            PmDcFeaturePropertyKind::SurfaceBody { body: reference(0) },
        ),
    ]
}

#[test]
fn combine_projects_boolean_modes_tools_and_retained_target() {
    let source = test_feature(0, 4, &[(0, 1), (1, 2), (2, 3), (3, 4)]);
    for (value, expected) in [(2, 0), (3, 1), (4, 2)] {
        for keep in [false, true] {
            for tools in [vec![7], vec![8, 7]] {
                let properties = properties(&[6], &tools, value, keep);
                let index = test_projection_index(&properties, &[], &[], &[], &[], &[], &[], &[]);
                parse(&[], |ctx, _| {
                    let result = project(ctx, &source, &index)
                        .expect("supported Combine")
                        .expect("project Combine");
                    let operation = index.operations.borrow();
                    let Operation::Combine {
                        target,
                        tools: actual_tools,
                        op,
                        keep_tools,
                    } = operation.get(&source.id()).expect("combine operation")
                    else {
                        panic!("combine")
                    };
                    let expected_tools = tools
                        .iter()
                        .map(|index| properties[usize::try_from(index - 2).expect("index")].id())
                        .collect::<Vec<_>>();
                    assert!(
                        matches!(&target.form, BodyForm::One(native) if *native == properties[4].id())
                    );
                    match (&actual_tools.form, expected_tools.as_slice()) {
                        (BodyForm::One(actual), [expected]) => assert_eq!(actual, expected),
                        (BodyForm::Set { names }, expected) => assert_eq!(names, expected),
                        _ => panic!("tool selection"),
                    }
                    assert!(matches!(
                        (op, expected),
                        (CombineOp::Cut, 0) | (CombineOp::Join, 1) | (CombineOp::Intersect, 2)
                    ));
                    assert_eq!(*keep_tools, keep);
                    assert_eq!(
                        result.output_of,
                        crate::feature::history_feature_id(&source.identity).expect("feature id")
                    );
                    assert_eq!(result.native_ref, properties[0].id());
                    assert_eq!(
                        result
                            .bodies
                            .iter()
                            .map(cadmpeg_core::text::NonBlankString::as_str)
                            .collect::<Vec<_>>(),
                        vec![properties[4].id()]
                    );
                });
            }
        }
    }
}

#[test]
fn combine_refuses_missing_ambiguous_or_overlapping_operands() {
    let source = test_feature(0, 4, &[(0, 1), (1, 2), (2, 3), (3, 4)]);
    for (targets, tools, operation) in [
        (vec![], vec![7], 3),
        (vec![6, 8], vec![7], 3),
        (vec![6], vec![6], 3),
        (vec![6], vec![7, 6], 3),
        (vec![6], vec![0x8000_0006], 3),
        (vec![6], vec![99], 3),
        (vec![0], vec![7], 3),
        (vec![6], vec![7], 1),
    ] {
        let properties = properties(&targets, &tools, operation, false);
        let projected = stated(&source, |index| {
            properties
                .iter()
                .find(|p| p.identity.record_ordinal + 1 == index)
        });
        assert!(projected.is_none());
    }
    for corrupt in 0..7 {
        let mut properties = properties(&[6], &[7], 3, false);
        properties[corrupt] = test_property(
            u32::try_from(corrupt + 1).expect("synthetic property ordinal"),
            PmDcFeaturePropertyKind::TerminationFlag { value: 1 },
        );
        let projected = stated(&source, |index| {
            properties
                .iter()
                .find(|p| p.identity.record_ordinal + 1 == index)
        });
        assert_eq!(projected.is_none(), corrupt != 6);
    }
    let properties = properties(&[6], &[7], 3, false);
    for count in [3, 5] {
        let source = test_feature(0, count, &[(0, 1), (1, 2), (2, 3)]);
        let projected = stated(&source, |index| {
            properties
                .iter()
                .find(|p| p.identity.record_ordinal + 1 == index)
        });
        assert!(projected.is_none());
    }
}

#[test]
fn an_empty_tool_collection_is_no_tool() {
    let source = test_feature(0, 4, &[(0, 1), (1, 2), (2, 3), (3, 4)]);
    let (targets, tools, operation) = (vec![6], vec![], 3);
    let properties = properties(&targets, &tools, operation, false);
    let mut operation = stated(&source, |index| {
        properties
            .iter()
            .find(|p| p.identity.record_ordinal + 1 == index)
    })
    .expect("record");
    operation.resolve(
        &std::collections::HashMap::new(),
        &std::collections::HashSet::new(),
        Some(&properties[1].id()),
        false,
    );
    let super::super::operation::Operation::Combine { tools, .. } = operation else {
        panic!("combine");
    };
    assert!(matches!(
        tools.decision,
        super::super::maps::BodyDecision::Set { names } if names.is_empty()
    ));
}

#[test]
fn a_combine_preserves_repeated_tool_records() {
    let source = test_feature(0, 4, &[(0, 1), (1, 2), (2, 3), (3, 4)]);
    for tools in [&[7, 7], &[7, 0x8000_0007]] {
        let properties = properties(&[6], tools, 3, false);
        let operation = stated(&source, |index| {
            properties
                .iter()
                .find(|p| p.identity.record_ordinal + 1 == index)
        })
        .expect("record");
        let Operation::Combine { tools, .. } = operation else {
            panic!("combine")
        };
        assert!(
            matches!(tools.form, BodyForm::Set { names } if names.len() == 2 && names[0] == names[1])
        );
    }
}

#[test]
fn combine_propagates_result_and_feature_entity_refusals() {
    use cadmpeg_core::decode::{DecodeArena, DecodePolicy, ResourceDimension};

    let source = test_feature(0, 4, &[(0, 1), (1, 2), (2, 3), (3, 4)]);
    let properties = properties(&[6], &[7], 3, false);
    let index = test_projection_index(&properties, &[], &[], &[], &[], &[], &[], &[]);
    let arena = DecodeArena::new();
    for (budget, operation) in [
        (0, "project Inventor feature result topology"),
        (1, "project Inventor feature"),
    ] {
        let mut policy = DecodePolicy::service();
        policy.limits.max_entities = budget;
        let (ctx, _) =
            DecodeContext::from_root_bytes(&[], &arena, &policy).expect("decode context");
        assert!(matches!(
            project(&ctx, &source, &index),
            Some(Err(CodecError::ResourceLimit(limit)))
                if limit.dimension == ResourceDimension::Entities && limit.operation == operation
        ));
    }
}
