// SPDX-License-Identifier: Apache-2.0
//! Shell operand admission and resource limits.

use super::*;
use crate::feature::operation::{operands::FaceRead, Operation};
use crate::feature::result::FeatureResult;
use crate::feature::{
    feature_property_parser, native_kind, FeatureFamily, FACE_COLLECTION_TYPE, SELECTION_LIST_TYPE,
    SHELL_CLASS_ID,
};
use crate::test_support::reference_list::reference_list_bytes;

#[test]
fn shell_selection_lists_require_complete_versioned_frames() {
    for (type_id, family) in [
        (
            FACE_COLLECTION_TYPE,
            PmDcFeatureReferenceFamily::FaceCollection,
        ),
        (
            SELECTION_LIST_TYPE,
            PmDcFeatureReferenceFamily::SelectionList,
        ),
    ] {
        for (version, stamps) in [(16, Vec::new()), (23, vec![-1]), (28, vec![-1, 2800])] {
            for (values, expected) in [
                (&[][..], Vec::new()),
                (
                    &[2, 0x8000_0003][..],
                    vec![
                        crate::pmdc::PmDcReference::new(2, false).expect("plain reference"),
                        reference(3),
                    ],
                ),
            ] {
                let mut bytes = content_at(1, version, &stamps);
                bytes.extend_from_slice(&reference_list_bytes(values));
                let parser = feature_property_parser(type_id).expect("selection parser");
                let parsed = parse(&bytes, |ctx, view| {
                    parser(ctx, view, version).expect("selection property")
                });
                assert_eq!(parsed.header.stamps, stamps);
                assert!(matches!(
                    parsed.kind,
                    PmDcFeaturePropertyKind::References { family: actual, items }
                    if actual == family && items.references() == expected.as_slice()
                ));
                parse(&bytes[..bytes.len() - 1], |ctx, view| {
                    assert!(parser(ctx, view, version).is_err());
                });
                bytes.push(0);
                parse(&bytes, |ctx, view| {
                    assert!(parser(ctx, view, version).is_err());
                });
            }
        }
    }
}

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
    crate::feature::project_shell(&ctx, &source, &index).map(|result| {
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
fn shell_projects_thickness_native_faces_and_result_without_direction_defaults() {
    for faces in [&[20][..], &[][..]] {
        let (operation, result) = generated_shell(faces, &[], 2.0, 10, DecodePolicy::service())
            .expect("shell candidate")
            .expect("shell projection");
        let Operation::Shell {
            removed, thickness, ..
        } = operation
        else {
            panic!("shell operation")
        };
        assert_eq!(thickness.get(), 2.0);
        if faces.is_empty() {
            assert!(matches!(removed, FaceRead::Empty));
        } else {
            assert!(
                matches!(removed, FaceRead::Native(id) if id == format!("inventor:pmdc:feature-property#{}-1", segment()))
            );
        }
        assert_eq!(
            result.output_of,
            crate::feature::history_feature_id(&test_feature(100, 10, &[]).identity)
                .expect("feature id")
        );
        assert_eq!(
            result.bodies[0].as_str(),
            format!("inventor:pmdc:feature-property#{}-4", segment())
        );
        assert_eq!(
            result.native_ref,
            format!("inventor:pmdc:feature-property#{}-3", segment())
        );
        let family = FeatureFamily::Shell;
        assert_eq!(family.class_ids(), &[SHELL_CLASS_ID]);
        assert!(FeatureFamily::from_class_id(SHELL_CLASS_ID)
            .is_some_and(|actual| actual.class_ids() == family.class_ids()));
        assert_eq!(native_kind(Some(SHELL_CLASS_ID)), "Shell");
        assert_eq!(family.output_slot(&super::test_feature(100, 18, &[])), 9);
    }
}

#[test]
fn shell_rejects_local_selections_bad_thickness_and_extended_slots_before_entity_charge() {
    let mut policy = DecodePolicy::service();
    policy.limits.max_entities = 0;
    for (faces, additional, thickness, slots) in [
        (&[20][..], &[21][..], 2.0, 10),
        (&[20, 20][..], &[][..], 2.0, 10),
        (&[0][..], &[][..], 2.0, 10),
        (&[20][..], &[][..], 0.0, 10),
        (&[20][..], &[][..], -1.0, 10),
        (&[20][..], &[][..], 2.0, 12),
    ] {
        assert!(generated_shell(faces, additional, thickness, slots, policy).is_none());
    }
    assert!(generated_shell(&[20], &[], 2.0, 10, policy)
        .expect("Shell candidate")
        .is_err());
}

#[test]
fn shell_rejects_non_null_slot_four_and_incompatible_operand_slots() {
    let mut policy = DecodePolicy::service();
    policy.limits.max_entities = 0;
    for (slot, ordinal) in [(1, 2), (2, 1), (3, 1), (4, 1), (9, 1)] {
        assert!(
            generated_shell_with(&[20], &[], 2.0, 10, policy, |source, _, _| {
                let mut slots = vec![(1, 1), (2, 2), (3, 10), (9, 3)];
                slots.retain(|(actual, _)| *actual != slot);
                slots.push((slot, ordinal));
                *source = test_feature(100, 10, &slots);
            },)
            .is_none()
        );
    }
    for absent in [1, 2, 3, 9] {
        assert!(
            generated_shell_with(&[20], &[], 2.0, 10, policy, |source, _, _| {
                let slots = [(1, 1), (2, 2), (3, 10), (9, 3)]
                    .into_iter()
                    .filter(|(slot, _)| *slot != absent)
                    .collect::<Vec<_>>();
                *source = test_feature(100, 10, &slots);
            },)
            .is_none()
        );
    }
    assert!(
        generated_shell_with(&[20], &[], 2.0, 10, policy, |source, _, _| *source =
            test_feature(100, 9, &[(1, 1), (2, 2), (3, 10)]),)
        .is_none()
    );
}

#[test]
fn shell_requires_a_resolved_length_and_a_nonempty_distinct_body_result() {
    let mut policy = DecodePolicy::service();
    policy.limits.max_entities = 0;
    for value in [None, Some(ParameterValue::Angle(Angle::ZERO))] {
        assert!(
            generated_shell_with(&[20], &[], 2.0, 10, policy, |_, _, parameters| cache(
                &mut parameters[0],
                value
            ),)
            .is_none()
        );
    }
    for bodies in [&[][..], &[0][..], &[5, 5][..], &[6][..]] {
        assert!(
            generated_shell_with(&[20], &[], 2.0, 10, policy, |_, properties, _| {
                properties[2] = test_property(
                    3,
                    PmDcFeaturePropertyKind::References {
                        family: PmDcFeatureReferenceFamily::ObjectCollection,
                        items: reference_list(bodies),
                    },
                );
            },)
            .is_none()
        );
    }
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

#[test]
fn shell_direction_requires_a_complete_enumeration() {
    for value in 0..=2u16 {
        let mut bytes = content_at(1, 20, &[]);
        bytes.extend_from_slice(&2i16.to_le_bytes());
        bytes.extend_from_slice(&value.to_le_bytes());
        parse(&bytes, |ctx, view| {
            let property = crate::feature::parse_shell_direction(ctx, view, 20);
            assert!(matches!(property.expect("direction").kind,
                PmDcFeaturePropertyKind::Enumeration { family: crate::feature::PmDcFeatureEnumFamily::ShellDirection, type_value: 2, value: actual } if actual == value));
        });
        parse(&bytes[..bytes.len() - 1], |ctx, view| {
            assert!(crate::feature::parse_shell_direction(ctx, view, 20).is_err());
        });
    }
}

#[test]
fn shell_accepts_two_distinct_removed_faces() {
    assert!(
        generated_shell(&[20, 21], &[], 2.0, 10, DecodePolicy::service())
            .expect("Shell candidate")
            .is_ok()
    );
}

#[test]
fn shell_projects_override_parameters_from_the_active_list() {
    for count in 0..=2 {
        let (operation, _) = generated_shell_with(
            &[20],
            &(0..count).map(|i| 21 + i).collect::<Vec<_>>(),
            2.0,
            10,
            DecodePolicy::service(),
            |_, properties, _| {
                for ordinal in 20..20 + count {
                    properties.push(test_property(
                        ordinal,
                        PmDcFeaturePropertyKind::ThickenSelection {
                            faces: reference(2),
                            parameter: reference(11),
                        },
                    ));
                }
            },
        )
        .expect("candidate")
        .expect("projection");
        let Operation::Shell { overrides, .. } = operation else {
            panic!("Shell");
        };
        assert_eq!(overrides.len(), usize::try_from(count).expect("test count"));
        assert!(overrides.iter().all(|(_, value, _)| value.get() == 2.0));
    }
}

#[test]
fn shell_extended_vector_preserves_native_input_faces_and_thickness() {
    let (operation, _) = generated_shell(&[20], &[], 2.0, 11, DecodePolicy::service())
        .expect("extended Shell candidate")
        .expect("extended Shell projection");
    let Operation::Shell {
        removed, thickness, ..
    } = operation
    else {
        panic!("Shell operation");
    };
    assert!(matches!(removed, FaceRead::Native(_)));
    assert_eq!(thickness.get(), 2.0);
}
