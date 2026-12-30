// SPDX-License-Identifier: Apache-2.0
//! Shell operand admission and resource limits.

use super::*;
use crate::feature::operation::Operation;
use crate::feature::result::FeatureResult;

fn generated_shell(
    faces: &[u32],
    additional: &[u32],
    thickness: f64,
    slot_count: usize,
    policy: DecodePolicy,
) -> Option<Result<(Operation, FeatureResult), CodecError>> {
    generated_shell_with(
        faces,
        additional,
        thickness,
        slot_count,
        policy,
        |_, _, _| {},
    )
}

fn generated_shell_with(
    faces: &[u32],
    additional: &[u32],
    thickness: f64,
    slot_count: usize,
    policy: DecodePolicy,
    configure: impl FnOnce(&mut PmDcFeature, &mut Vec<PmDcFeatureProperty>, &mut [ReadParameter]),
) -> Option<Result<(Operation, FeatureResult), CodecError>> {
    let mut properties = vec![
        test_property(
            1,
            PmDcFeaturePropertyKind::References {
                family: PmDcFeatureReferenceFamily::FaceCollection,
                items: reference_list(faces),
            },
        ),
        test_property(
            2,
            PmDcFeaturePropertyKind::References {
                family: PmDcFeatureReferenceFamily::SelectionList,
                items: reference_list(additional),
            },
        ),
        test_property(
            3,
            PmDcFeaturePropertyKind::References {
                family: PmDcFeatureReferenceFamily::ObjectCollection,
                items: reference_list(&[5]),
            },
        ),
        test_property(
            4,
            PmDcFeaturePropertyKind::SurfaceBody { body: reference(0) },
        ),
    ];
    let raw = [raw_parameter(10)];
    let mut neutral = [neutral_parameter(
        &raw[0],
        ParameterValue::Length(Length::new(thickness).expect("finite test thickness")),
    )];
    let mut source = test_feature(100, slot_count, &[(1, 1), (2, 2), (3, 10), (9, 3)]);
    configure(&mut source, &mut properties, &mut neutral);
    let index = test_projection_index(&properties, &raw, &neutral, &[], &[], &[], &[], &[]);
    let arena = DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(&[], &arena, &policy).expect("test decode context");
    crate::feature::project_shell(&ctx, &source, &index)
        .ok()
        .map(|result| {
            let result = result?;
            let operation = index
                .operations
                .borrow()
                .get(&source.id())
                .cloned()
                .expect("shell operation");
            Ok((operation, result))
        })
}

#[test]
fn shell_rejects_face_duplicates_with_different_reference_qualifiers() {
    let mut policy = DecodePolicy::service();
    policy.limits.max_entities = 0;
    assert!(
        generated_shell_with(&[20], &[], 2.0, 10, policy, |_, properties, _| {
            properties[0] = test_property(
                1,
                PmDcFeaturePropertyKind::References {
                    family: PmDcFeatureReferenceFamily::FaceCollection,
                    items: PmDcReferenceList::new(
                        2,
                        Some(crate::pmdc::PmDcListMetadata::U32([2, 0])),
                        vec![
                            crate::pmdc::PmDcReference::new(20, false)
                                .expect("plain face reference"),
                            crate::pmdc::PmDcReference::new(20, true)
                                .expect("qualified face reference"),
                        ],
                    )
                    .expect("type-2 reference list"),
                },
            );
        },)
        .is_none()
    );
}

#[test]
fn shell_charges_both_the_feature_and_its_result() {
    for (max_entities, operation) in [
        (0, "project Inventor feature result topology"),
        (1, "project Inventor feature"),
    ] {
        let mut policy = DecodePolicy::service();
        policy.limits.max_entities = max_entities;
        assert!(matches!(
            generated_shell(&[20], &[], 2.0, 10, policy),
            Some(Err(CodecError::ResourceLimit(limit)))
                if limit.dimension == ResourceDimension::Entities && limit.operation == operation
        ));
    }
    let mut policy = DecodePolicy::service();
    policy.limits.max_entities = 2;
    assert!(matches!(
        generated_shell(&[20], &[], 2.0, 10, policy),
        Some(Ok(_))
    ));
}
