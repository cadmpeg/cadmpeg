// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::feature::maps::BodyForm;
use crate::feature::operation::Operation;
use crate::feature::tests::{reference, test_feature, test_projection_index, test_property};
use crate::feature::PmDcFeatureEnumFamily;
use crate::test_support::reference_list::packed_list;
use cadmpeg_core::CodecError;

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
                items: packed_list(1, targets),
            },
        ),
        test_property(
            2,
            PmDcFeaturePropertyKind::References {
                family: PmDcFeatureReferenceFamily::ObjectCollection,
                items: packed_list(1, tools),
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
            Ok(Err(CodecError::ResourceLimit(limit)))
                if limit.dimension == ResourceDimension::Entities && limit.operation == operation
        ));
    }
}

#[test]
fn combine_refuses_empty_tools_collection() {
    let source = test_feature(0, 4, &[(0, 1), (1, 2), (2, 3), (3, 4)]);
    let properties = properties(&[6], &[], 3, false);
    assert!(stated(&source, |index| {
        properties
            .iter()
            .find(|p| p.identity.record_ordinal + 1 == index)
    })
    .is_err());
}
