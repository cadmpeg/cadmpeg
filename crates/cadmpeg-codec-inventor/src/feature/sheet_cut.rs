// SPDX-License-Identifier: Apache-2.0
//! Sheet-metal Cut operand interpretation.

use super::{ClassId, PmDcFeature, PmDcFeatureEnumFamily, ProjectionIndex};

pub(super) const CLASS_ID: ClassId = ClassId(cadmpeg_ir::native::bytes::NativeBytes::new([
    0x55, 0xdb, 0xdf, 0x16, 0xd3, 0x11, 0x8c, 0x9b, 0x60, 0x00, 0xf2, 0xb2, 0x1d, 0x6e, 0xef, 0xb0,
]));

/// The slots that a 34-property Cut leaves null (section 13.5).
const LONG_FORM_NULL_SLOTS: [std::ops::RangeInclusive<usize>; 4] =
    [8..=14, 16..=25, 27..=30, 32..=32];

pub(super) fn accepts(source: &PmDcFeature, index: &ProjectionIndex<'_>) -> bool {
    let slots = source.properties.references();
    matches!(slots.len(), 20 | 34)
        && (slots.len() == 20
            || LONG_FORM_NULL_SLOTS
                .iter()
                .cloned()
                .flatten()
                .all(|slot| slots[slot].index() == 0))
        && super::enum16(source, 0, PmDcFeatureEnumFamily::PartOperation, index) == Some(2)
}

pub(super) fn losses() -> [cadmpeg_ir::report::loss::LossNote; 2] {
    use crate::loss::InventorLossCode;
    [
        InventorLossCode::FeatureSheetMetalCutLayoutAssumed.note(
            "Sheet-metal Cut assumes the extrusion profile, direction polarity, distance, extent, origin, and result slots.",
        ),
        InventorLossCode::FeatureSheetMetalCutControlsNative.note(
            "Sheet-metal Cut retains cut_across_bends and cut_normal_to_flat in native options; the neutral extrusion drops these controls.",
        ),
    ]
}

/// The cut-across-bends and cut-normal-to-flat Boolean slots.
pub(super) fn control_slots(source: &PmDcFeature) -> [usize; 2] {
    if source.properties.references().len() == 34 {
        [31, 33]
    } else {
        [16, 18]
    }
}

pub(super) fn extent(source: &PmDcFeature, index: &ProjectionIndex<'_>) -> Option<u16> {
    if super::boolean(source, control_slots(source)[0], index) == Some(true) {
        Some(super::EXTENT_THROUGH_ALL)
    } else {
        super::enum16(source, 6, PmDcFeatureEnumFamily::Extent, index)
    }
}

pub(super) fn controls(
    source: &PmDcFeature,
    index: &ProjectionIndex<'_>,
) -> cadmpeg_ir::design::options::NativeOptions {
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
    let mut options = NativeOptions::new();
    let [across, normal] = control_slots(source);
    for (slot, key) in [
        (across, cadmpeg_ir::codec_name!("inventor:cut_across_bends")),
        (
            normal,
            cadmpeg_ir::codec_name!("inventor:cut_normal_to_flat"),
        ),
    ] {
        if let Some(value) = super::boolean(source, slot, index) {
            options.insert(key, NativeOption::Bool(Dimension::Literal(value)));
        }
    }
    options
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distance_extent_and_across_bends_termination() {
        use super::super::tests::{test_feature, test_projection_index, test_property};
        for (value, across, expected) in [(1, false, 1), (5, false, 5), (1, true, 5)] {
            let properties = [
                test_property(
                    7,
                    super::super::PmDcFeaturePropertyKind::Enumeration {
                        family: PmDcFeatureEnumFamily::Extent,
                        type_value: 11,
                        value,
                    },
                ),
                test_property(
                    8,
                    super::super::PmDcFeaturePropertyKind::Boolean {
                        name: String::new(),
                        name_value: 0,
                        value: across,
                    },
                ),
            ];
            let source = test_feature(100, 20, &[(6, 7), (16, 8)]);
            let index = test_projection_index(&properties, &[], &[], &[], &[], &[], &[], &[]);
            assert_eq!(extent(&source, &index), Some(expected));
        }
    }

    #[test]
    fn long_cut_reads_controls_from_slots_31_and_33() {
        use super::super::tests::{test_feature, test_projection_index, test_property};
        use cadmpeg_ir::design::dimension::Dimension;
        use cadmpeg_ir::design::options::NativeOption;
        let boolean = |ordinal, value| {
            test_property(
                ordinal,
                super::super::PmDcFeaturePropertyKind::Boolean {
                    name: String::new(),
                    name_value: 0,
                    value,
                },
            )
        };
        let termination = test_property(
            9,
            super::super::PmDcFeaturePropertyKind::Enumeration {
                family: PmDcFeatureEnumFamily::Extent,
                type_value: 12,
                value: 1,
            },
        );
        let properties = [boolean(7, true), boolean(8, false), termination];
        let source = test_feature(100, 34, &[(6, 9), (31, 7), (33, 8)]);
        let index = test_projection_index(&properties, &[], &[], &[], &[], &[], &[], &[]);
        let options = controls(&source, &index);
        assert_eq!(
            options.get(&cadmpeg_ir::codec_name!("inventor:cut_across_bends")),
            Some(&NativeOption::Bool(Dimension::Literal(true)))
        );
        assert_eq!(
            options.get(&cadmpeg_ir::codec_name!("inventor:cut_normal_to_flat")),
            Some(&NativeOption::Bool(Dimension::Literal(false)))
        );
        assert_eq!(
            extent(&source, &index),
            Some(super::super::EXTENT_THROUGH_ALL)
        );
    }

    #[test]
    fn cut_controls_keep_both_boolean_states() {
        use super::super::tests::{test_feature, test_projection_index, test_property};
        use cadmpeg_ir::design::dimension::Dimension;
        use cadmpeg_ir::design::options::NativeOption;
        for across in [false, true] {
            for normal in [false, true] {
                let properties = [
                    test_property(
                        7,
                        super::super::PmDcFeaturePropertyKind::Boolean {
                            name: String::new(),
                            name_value: 0,
                            value: across,
                        },
                    ),
                    test_property(
                        8,
                        super::super::PmDcFeaturePropertyKind::Boolean {
                            name: String::new(),
                            name_value: 0,
                            value: normal,
                        },
                    ),
                ];
                let source = test_feature(100, 20, &[(16, 7), (18, 8)]);
                let index = test_projection_index(&properties, &[], &[], &[], &[], &[], &[], &[]);
                let options = controls(&source, &index);
                assert_eq!(
                    options.get(&cadmpeg_ir::codec_name!("inventor:cut_across_bends")),
                    Some(&NativeOption::Bool(Dimension::Literal(across)))
                );
                assert_eq!(
                    options.get(&cadmpeg_ir::codec_name!("inventor:cut_normal_to_flat")),
                    Some(&NativeOption::Bool(Dimension::Literal(normal)))
                );
            }
        }
    }

    #[test]
    fn long_cut_requires_its_null_slots() {
        use super::super::tests::{test_feature, test_projection_index, test_property};
        let operation = test_property(
            1,
            super::super::PmDcFeaturePropertyKind::Enumeration {
                family: PmDcFeatureEnumFamily::PartOperation,
                type_value: 5,
                value: 2,
            },
        );
        let index = test_projection_index(
            std::slice::from_ref(&operation),
            &[],
            &[],
            &[],
            &[],
            &[],
            &[],
            &[],
        );
        assert!(accepts(&test_feature(100, 34, &[(0, 1)]), &index));
        assert!(accepts(&test_feature(100, 20, &[(0, 1), (16, 2)]), &index));
        for slot in LONG_FORM_NULL_SLOTS.iter().cloned().flatten() {
            assert!(
                !accepts(&test_feature(100, 34, &[(0, 1), (slot, 2)]), &index),
                "slot {slot}"
            );
        }
        for slot in [1, 26, 31, 33] {
            assert!(accepts(
                &test_feature(100, 34, &[(0, 1), (slot, 2)]),
                &index
            ));
        }
    }

    #[test]
    fn cut_projects_profile_direction_extent_and_remove() {
        use super::super::operation::{BodyBoolean, Extent, Operation, Termination};
        for count in [20, 34] {
            let (operation, _) = super::super::tests::generated_extrusion_with_class(
                &[4],
                cadmpeg_core::decode::DecodePolicy::service(),
                CLASS_ID,
                count,
            )
            .expect("Cut operands")
            .expect("Cut projection");
            let Operation::Extrude {
                direction,
                extent,
                op: BodyBoolean::Cut,
                solid: true,
                ..
            } = operation
            else {
                panic!("solid Cut extrusion");
            };
            assert_eq!(
                *direction.as_raw(),
                cadmpeg_ir::math::Vector3::new(0.0, 0.0, -1.0)
            );
            let Extent::One(side) = *extent else {
                panic!("one extent")
            };
            assert!(matches!(side.termination, Termination::Blind(length) if length.get() == 12.0));
        }
    }

    #[test]
    fn missing_operands_keep_native_cut_with_operand_loss() {
        use super::super::tests::{test_feature, test_label, test_projection_index};
        let source = test_feature(100, 34, &[]);
        let label = test_label(100, 1, CLASS_ID, &[42]);
        let index = test_projection_index(&[], &[], &[], &[], &[], &[], &[], &[]);
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let policy = cadmpeg_core::decode::DecodePolicy::default();
        let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(&[], &arena, &policy)
            .expect("context");
        let mut notes = Vec::new();
        assert!(
            super::super::extrusion::project(&ctx, &source, &label, &index, &mut notes).is_none()
        );
        assert!(index.operations.borrow().is_empty());
        assert_eq!(
            notes[0].code.local_code(),
            "feature.extrusion-operands-native"
        );
    }

    #[test]
    fn cut_requires_remove_operation_and_complete_property_vector() {
        use super::super::tests::{test_feature, test_projection_index, test_property};
        for (count, operation, expected) in [
            (34, 2, true),
            (33, 2, false),
            (20, 2, true),
            (34, 1, false),
            (34, 3, false),
        ] {
            let properties = [test_property(
                7,
                super::super::PmDcFeaturePropertyKind::Enumeration {
                    family: PmDcFeatureEnumFamily::PartOperation,
                    type_value: 5,
                    value: operation,
                },
            )];
            let index = test_projection_index(&properties, &[], &[], &[], &[], &[], &[], &[]);
            let source = test_feature(100, count, &[(0, 7)]);
            assert_eq!(accepts(&source, &index), expected);
        }
    }

    #[test]
    fn cut_class_selects_extrusion_and_pins_assumption_losses() {
        assert!(matches!(
            super::super::FeatureFamily::from_class_id(CLASS_ID),
            Some(super::super::FeatureFamily::Extrusion)
        ));
        let notes = losses();
        assert_eq!(
            notes[0].code.local_code(),
            "feature.sheet-metal-cut-layout-assumed"
        );
        assert_eq!(
            notes[1].code.local_code(),
            "feature.sheet-metal-cut-controls-native"
        );
    }
}
