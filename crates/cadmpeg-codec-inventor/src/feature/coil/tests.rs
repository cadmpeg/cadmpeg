// SPDX-License-Identifier: Apache-2.0

use super::{admission, native_losses, NativeReason, CLASS_ID};
use crate::feature::node::{Node, Nodes};
use crate::feature::operation::NO_OPERATIONS;
use crate::feature::tests::{test_feature, test_label, test_property};
use crate::feature::{
    FeatureInventory, PmDcFeature, PmDcFeatureEnumFamily, PmDcFeatureProperty,
    PmDcFeaturePropertyKind, PmDcFeatureReferenceFamily,
};
use crate::pmdc::{PmDcListMetadata, PmDcReference, PmDcReferenceList};
use crate::record_identity::{Located, RecordTypeId};

pub(crate) fn source() -> PmDcFeature {
    test_feature(0, 20, &[(0, 1), (1, 2), (2, 3)])
}

pub(crate) fn properties() -> Vec<PmDcFeatureProperty> {
    let patch = PmDcReferenceList::new(
        2,
        Some(PmDcListMetadata::U32([1, 0])),
        vec![PmDcReference::from_packed(0x8000_0005)],
    )
    .expect("patch");
    [
        (
            1,
            super::super::PART_OPERATION_TYPE,
            PmDcFeaturePropertyKind::Enumeration {
                family: PmDcFeatureEnumFamily::PartOperation,
                type_value: 5,
                value: 1,
            },
        ),
        (
            2,
            super::super::BOUNDARY_PATCH_TYPE,
            PmDcFeaturePropertyKind::References {
                family: PmDcFeatureReferenceFamily::BoundaryPatch,
                items: patch,
            },
        ),
        (
            3,
            super::super::WORK_AXIS_TYPE,
            PmDcFeaturePropertyKind::WorkAxis {
                entity_flags: 0,
                values: vec![0, 0],
                references: PmDcReferenceList::new(2, None, vec![]).expect("axis list"),
                marker: false,
                origin: [cadmpeg_ir::scalar::FiniteReal::ZERO; 3],
                span: [
                    cadmpeg_ir::scalar::FiniteReal::ZERO,
                    cadmpeg_ir::scalar::FiniteReal::ZERO,
                    cadmpeg_ir::scalar::FiniteReal::new(1.0).expect("span"),
                ],
                state: 1,
            },
        ),
    ]
    .into_iter()
    .map(|(ordinal, type_id, kind)| {
        let mut record = test_property(ordinal, kind);
        record.identity.type_id = RecordTypeId::from_bytes(type_id);
        record
    })
    .collect()
}

fn edit_property(
    record: &mut PmDcFeatureProperty,
    edit: impl FnOnce(&mut crate::feature::PmDcFeaturePropertyPayload),
) {
    let mut payload = (**record).clone();
    edit(&mut payload);
    *record = Located::new(
        payload,
        record.identity.type_id.clone(),
        record.identity.segment_token.clone(),
        record.identity.record_ordinal,
    );
}

fn reason(source: &PmDcFeature, properties: &[PmDcFeatureProperty]) -> NativeReason {
    admission(source, |ordinal| {
        properties
            .iter()
            .find(|p| p.identity.record_ordinal == ordinal)
    })
    .expect_err("Coil remains native")
}

#[test]
fn coil_refusals_pin_the_loss_code_and_first_unresolved_operand() {
    let source = source();
    let mut payload = (*source).clone();
    payload.properties = PmDcReferenceList::new(
        8,
        Some(PmDcListMetadata::U16([20, 0])),
        source.properties.references().to_vec(),
    )
    .expect("synthetic list");
    let marker = Located::new(
        payload,
        source.identity.type_id.clone(),
        source.identity.segment_token.clone(),
        0,
    );
    let mut operation = properties();
    edit_property(&mut operation[0], |payload| {
        payload.kind = PmDcFeaturePropertyKind::Enumeration {
            family: PmDcFeatureEnumFamily::PartOperation,
            type_value: 5,
            value: 2,
        };
    });
    for (source, properties, expected) in [
        (marker, properties(), NativeReason::Marker),
        (test_feature(0, 19, &[]), properties(), NativeReason::Slots),
        (test_feature(0, 21, &[]), properties(), NativeReason::Slots),
        (source.clone(), operation, NativeReason::Operation),
        (
            source.clone(),
            properties()[..1].to_vec(),
            NativeReason::Profile,
        ),
        (
            source.clone(),
            properties()[..2].to_vec(),
            NativeReason::Axis,
        ),
        (source, properties(), NativeReason::Polarity),
    ] {
        assert_eq!(reason(&source, &properties), expected);
        let label = test_label(0, 1, CLASS_ID, &[]);
        let feature = Node::feature(&source.identity, source.id(), 0, Some(&label)).expect("node");
        let inventory = FeatureInventory {
            features: vec![source],
            properties,
            labels: vec![label],
            ..Default::default()
        };
        assert!(native_losses(&inventory, Nodes::EMPTY).is_empty());
        let losses = native_losses(
            &inventory,
            Nodes {
                nodes: std::slice::from_ref(&feature),
                operations: &NO_OPERATIONS,
            },
        );
        assert_eq!(losses.len(), 1);
        assert_eq!(losses[0].code.namespace(), "inventor");
        assert_eq!(losses[0].code.local_code(), "feature.coil-operands-native");
        assert_eq!(
            losses[0].message,
            format!("Retained Inventor Coil natively: {}.", expected.detail())
        );
    }
    for (reason, detail) in [
        (
            NativeReason::Operation,
            "slot 0 requires its Coil operation and input/result body joins",
        ),
        (
            NativeReason::Profile,
            "slot 1 requires its Coil profile selection",
        ),
        (
            NativeReason::Axis,
            "slot 2 requires its Coil axis controls and orientation",
        ),
        (
            NativeReason::Polarity,
            "slot 3 Boolean construction role and polarity are unresolved",
        ),
    ] {
        assert_eq!(reason.detail(), detail);
    }
}

#[test]
fn coil_prefix_checks_record_identity_type_version_and_controls() {
    let source = source();
    for slot in 0..3 {
        for change in 0..4 {
            let mut properties = properties();
            match change {
                0 => properties[slot].identity.segment_token = cadmpeg_ir::identity_key!("other"),
                1 => properties[slot].identity.record_ordinal += 10,
                2 => properties[slot].identity.type_id = RecordTypeId::from_bytes([0x42; 16]),
                _ => edit_property(&mut properties[slot], |payload| {
                    payload.save_version_major += 1;
                }),
            }
            assert_eq!(
                reason(&source, &properties),
                [
                    NativeReason::Operation,
                    NativeReason::Profile,
                    NativeReason::Axis
                ][slot]
            );
        }
    }
    for state in [0, 1] {
        let mut properties = properties();
        edit_property(&mut properties[2], |payload| {
            let PmDcFeaturePropertyKind::WorkAxis { state: actual, .. } = &mut payload.kind else {
                panic!("axis")
            };
            *actual = state;
        });
        assert_eq!(reason(&source, &properties), NativeReason::Polarity);
    }
    for change in 0..8 {
        let mut properties = properties();
        edit_property(&mut properties[2], |payload| {
            let PmDcFeaturePropertyKind::WorkAxis {
                entity_flags,
                values,
                marker,
                state,
                references,
                span,
                ..
            } = &mut payload.kind
            else {
                panic!("axis")
            };
            match change {
                0 => *entity_flags = 1,
                1 => values[0] = 1,
                2 => *marker = true,
                3 => *state = 2,
                4 => *span = [cadmpeg_ir::scalar::FiniteReal::ZERO; 3],
                5 => {
                    values.pop();
                }
                6 => *references = PmDcReferenceList::new(8, None, vec![]).expect("axis marker"),
                _ => {
                    *references = PmDcReferenceList::new(
                        2,
                        Some(PmDcListMetadata::U32([1, 0])),
                        vec![PmDcReference::from_packed(0x8000_0005)],
                    )
                    .expect("axis list");
                }
            }
        });
        assert_eq!(reason(&source, &properties), NativeReason::Axis);
    }
}

#[test]
fn coil_loss_uses_class_owner_segment_and_placed_native_record() {
    let source = source();
    let label = test_label(0, 1, CLASS_ID, &[]);
    let feature = Node::feature(&source.identity, source.id(), 0, Some(&label)).expect("node");
    let mut inventory = FeatureInventory {
        features: vec![source],
        properties: properties(),
        labels: vec![label],
        ..Default::default()
    };
    for change in 0..3 {
        let original = inventory.labels[0].clone();
        inventory.labels[0] = match change {
            0 => test_label(1, 1, CLASS_ID, &[]),
            1 => test_label(0, 1, super::super::THREAD_CLASS_ID, &[]),
            _ => {
                let mut label = original.clone();
                label.identity.segment_token = cadmpeg_ir::identity_key!("other");
                label
            }
        };
        assert!(native_losses(
            &inventory,
            Nodes {
                nodes: std::slice::from_ref(&feature),
                operations: &NO_OPERATIONS
            }
        )
        .is_empty());
        inventory.labels[0] = original;
    }
    inventory.labels.push(inventory.labels[0].clone());
    assert_eq!(
        native_losses(
            &inventory,
            Nodes {
                nodes: std::slice::from_ref(&feature),
                operations: &NO_OPERATIONS
            }
        )
        .len(),
        1
    );
}

#[test]
fn coil_prefix_checks_reference_qualifiers_and_parameter_forms() {
    let source = source();
    for slot in 0..3 {
        for packed in [0, 0x8000_0000, 2] {
            let mut payload = (*source).clone();
            let mut references = source.properties.references().to_vec();
            references[slot] = PmDcReference::from_packed(packed);
            payload.properties =
                PmDcReferenceList::new(2, Some(PmDcListMetadata::U32([20, 0])), references)
                    .expect("vector");
            let source = Located::new(
                payload,
                source.identity.type_id.clone(),
                source.identity.segment_token.clone(),
                source.identity.record_ordinal,
            );
            assert_eq!(
                reason(&source, &properties()),
                [
                    NativeReason::Operation,
                    NativeReason::Profile,
                    NativeReason::Axis
                ][slot]
            );
        }
        let mut properties = properties();
        edit_property(&mut properties[slot], |payload| {
            payload.kind = PmDcFeaturePropertyKind::Boolean {
                name: String::new(),
                name_value: 0,
                value: false,
            }
        });
        assert_eq!(
            reason(&source, &properties),
            [
                NativeReason::Operation,
                NativeReason::Profile,
                NativeReason::Axis
            ][slot]
        );
    }
    for (family, type_value, value) in [
        (PmDcFeatureEnumFamily::Hole, 5, 1),
        (PmDcFeatureEnumFamily::PartOperation, 4, 1),
        (PmDcFeatureEnumFamily::PartOperation, 5, 0),
        (PmDcFeatureEnumFamily::PartOperation, 5, 2),
        (PmDcFeatureEnumFamily::PartOperation, 5, 3),
        (PmDcFeatureEnumFamily::PartOperation, 5, 4),
    ] {
        let mut properties = properties();
        edit_property(&mut properties[0], |payload| {
            payload.kind = PmDcFeaturePropertyKind::Enumeration {
                family,
                type_value,
                value,
            }
        });
        assert_eq!(reason(&source, &properties), NativeReason::Operation);
    }
}

#[test]
fn coil_prefix_checks_patch_marker_count_and_member_references() {
    let source = source();
    for (marker, packed) in [
        (8, vec![0x8000_0005]),
        (2, vec![]),
        (2, vec![0x8000_0005, 0x8000_0006]),
        (2, vec![5]),
        (2, vec![0]),
        (2, vec![0x8000_0000]),
    ] {
        let mut properties = properties();
        let metadata = if packed.is_empty() {
            None
        } else if marker == 8 {
            Some(PmDcListMetadata::U16([
                u16::try_from(packed.len()).expect("count"),
                0,
            ]))
        } else {
            Some(PmDcListMetadata::U32([
                u32::try_from(packed.len()).expect("count"),
                0,
            ]))
        };
        let items = PmDcReferenceList::new(
            marker,
            metadata,
            packed.into_iter().map(PmDcReference::from_packed).collect(),
        )
        .expect("patch");
        edit_property(&mut properties[1], |payload| {
            payload.kind = PmDcFeaturePropertyKind::References {
                family: PmDcFeatureReferenceFamily::BoundaryPatch,
                items,
            }
        });
        assert_eq!(reason(&source, &properties), NativeReason::Profile);
    }
}

fn law(extent: u16) -> cadmpeg_ir::design::ops::swept::HelixShape {
    super::shape(
        extent,
        Some(7.0),
        Some(21.0),
        Some(3.0),
        cadmpeg_ir::scalar::Angle::ZERO,
    )
    .expect("synthetic law")
}

#[test]
fn pitch_turns_selects_driving_parameters() {
    use cadmpeg_ir::design::ops::swept::{HelixLaw, HelixShape};
    assert!(matches!(
        law(0),
        HelixShape::Helix {
            law: Some(HelixLaw::PitchTurns { .. }),
            ..
        }
    ));
}

#[test]
fn height_turns_selects_driving_parameters() {
    use cadmpeg_ir::design::ops::swept::{HelixLaw, HelixShape};
    assert!(matches!(
        law(1),
        HelixShape::Helix {
            law: Some(HelixLaw::HeightTurns { .. }),
            ..
        }
    ));
}

#[test]
fn pitch_height_selects_driving_parameters() {
    use cadmpeg_ir::design::ops::swept::{HelixLaw, HelixShape};
    assert!(matches!(
        law(2),
        HelixShape::Helix {
            law: Some(HelixLaw::PitchHeight { .. }),
            ..
        }
    ));
}

#[test]
fn spiral_has_radial_pitch() {
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::ops::swept::{HelixShape, SpiralLaw};
    let HelixShape::Spiral {
        law:
            Some(SpiralLaw::PitchTurns {
                pitch: Some(Dimension::Literal(pitch)),
                ..
            }),
    } = law(3)
    else {
        panic!("spiral law")
    };
    assert_eq!(pitch.get(), 7.0);
}

#[test]
fn taper_angle_is_retained() {
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::ops::swept::{HelixShape, HelixTaper};
    let angle = cadmpeg_ir::scalar::Angle::new(0.2).expect("angle");
    let value = super::shape(0, Some(7.0), None, Some(3.0), angle).expect("shape");
    assert!(
        matches!(value, HelixShape::Helix { taper: Some(HelixTaper::Angle(Dimension::Literal(value))), .. } if value == angle)
    );
}

#[test]
fn unresolved_law_and_missing_drivers_are_refused() {
    use cadmpeg_ir::scalar::Angle;
    assert!(super::shape(4, Some(7.0), Some(21.0), Some(3.0), Angle::ZERO).is_none());
    assert!(super::shape(0, Some(7.0), None, None, Angle::ZERO).is_none());
    assert!(super::shape(0, Some(0.0), None, Some(3.0), Angle::ZERO).is_none());
}

#[test]
fn rotation_boolean_selects_hand() {
    use cadmpeg_ir::design::options::Hand;
    assert_eq!(super::hand(true), Hand::Right);
    assert_eq!(super::hand(false), Hand::Left);
}

#[test]
fn operation_enum_selects_body_effect() {
    use crate::feature::operation::BodyBoolean;
    for (value, operation) in [
        (1, BodyBoolean::NewBody),
        (2, BodyBoolean::Cut),
        (3, BodyBoolean::Join),
        (4, BodyBoolean::Intersect),
    ] {
        assert_eq!(super::output_operation(value), Some(operation));
    }
    assert!(super::output_operation(0).is_none());
}

#[test]
fn work_axis_placement_converts_units_and_reverses_span() {
    use cadmpeg_ir::scalar::FiniteReal;
    let real = |v| FiniteReal::new(v).expect("finite");
    let origin = [real(1.0), real(2.0), real(3.0)];
    let span = [real(0.0), real(0.0), real(2.0)];
    for (reversed, direction) in [(false, 1.0), (true, -1.0)] {
        let frame = super::axis_frame(origin, span, reversed)
            .expect("axis")
            .resolved
            .expect("frame");
        assert_eq!(frame.origin.as_raw().z, 30.0);
        assert_eq!(frame.z_axis.as_raw().z, direction);
    }
    assert!(super::axis_frame(origin, [FiniteReal::ZERO; 3], false).is_none());
}

#[test]
fn flat_end_options_keep_flags_and_distinct_angular_spans() {
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::options::NativeOption;
    use cadmpeg_ir::scalar::Angle;
    let options = super::end_options(
        |slot| Some(slot == 10),
        |slot| Angle::new(f64::from(u32::try_from(slot).expect("slot index")) / 10.0),
    )
    .expect("ends");
    assert!(matches!(
        options.get(&cadmpeg_ir::codec_name!("inventor:flat_start")),
        Some(NativeOption::Bool(Dimension::Literal(true)))
    ));
    assert!(matches!(
        options.get(&cadmpeg_ir::codec_name!("inventor:flat_end")),
        Some(NativeOption::Bool(Dimension::Literal(false)))
    ));
    for (key, expected) in [
        (
            cadmpeg_ir::codec_name!("inventor:start_transition_angle"),
            1.1,
        ),
        (cadmpeg_ir::codec_name!("inventor:start_flat_angle"), 1.2),
        (
            cadmpeg_ir::codec_name!("inventor:end_transition_angle"),
            1.4,
        ),
        (cadmpeg_ir::codec_name!("inventor:end_flat_angle"), 1.5),
    ] {
        assert!(
            matches!(options.get(&key), Some(NativeOption::Angle(Dimension::Literal(value))) if value.get() == expected)
        );
    }
}
