// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::feature::loft_sweep::{LOFT_MODE_TYPE, SECTION_CONDITION_TYPE};
use crate::feature::loft_sweep::{SWEEP_ORIENTATION_TYPE, SWEEP_SCALING_TYPE};
use crate::feature::PmDcFeaturePropertyPayload;
use crate::feature::{
    PmDcFeatureEnumFamily, PmDcFeatureProperty, PmDcFeaturePropertyKind, PmDcFeatureReferenceFamily,
};
use crate::record_identity::{Located, RecordTypeId};
use cadmpeg_ir::ids::IdentityKey;

fn control(type_id: [u8; 16], type_value: i16, value: u16) -> PmDcFeatureProperty {
    Located::new(
        PmDcFeaturePropertyPayload {
            save_version_major: 29,
            header: crate::feature::tests::test_header(),
            kind: PmDcFeaturePropertyKind::Enumeration {
                family: PmDcFeatureEnumFamily::Auxiliary,
                type_value,
                value,
            },
        },
        RecordTypeId::from_bytes(type_id),
        IdentityKey::try_new("synthetic").expect("segment"),
        0,
    )
}

#[test]
fn unknown_section_conditions_and_control_discriminators_do_not_admit_defaults() {
    for type_id in [
        SECTION_CONDITION_TYPE,
        LOFT_MODE_TYPE,
        SWEEP_ORIENTATION_TYPE,
        SWEEP_SCALING_TYPE,
    ] {
        assert!(zero_control(&control(type_id, 2, 0), type_id, 2));
        assert!(!zero_control(&control(type_id, 2, 1), type_id, 2));
        assert!(!zero_control(&control(type_id, 1, 0), type_id, 2));
        assert!(!zero_control(
            &control(super::super::SECTION_LIST_TYPE, 2, 0),
            type_id,
            2
        ));
    }
}

#[test]
fn unresolved_loft_section_scalars_emit_the_pinned_native_loss() {
    use crate::feature::loft_sweep::{slots::LOFT_CLASS, SECTION_TYPE};
    use crate::feature::tests::{
        reference, reference_list, test_feature, test_label, test_projection_index, test_property,
    };
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

    let enumeration = |family, type_value, value| PmDcFeaturePropertyKind::Enumeration {
        family,
        type_value,
        value,
    };
    let boolean = PmDcFeaturePropertyKind::Boolean {
        name: String::new(),
        name_value: 0,
        value: false,
    };
    let section = |entity| PmDcFeaturePropertyKind::LoftSection {
        entity_link: reference(entity),
        value: 0,
        condition: reference(9),
        parameters: [reference(10), reference(11)],
        map_value: 0,
        source_value: 1,
        option: reference(0),
    };
    let mut properties = vec![
        test_property(
            0,
            PmDcFeaturePropertyKind::References {
                family: PmDcFeatureReferenceFamily::LoftSections,
                items: reference_list(&[7, 8]),
            },
        ),
        test_property(1, enumeration(PmDcFeatureEnumFamily::PartOperation, 5, 1)),
        test_property(2, boolean.clone()),
        test_property(3, boolean),
        test_property(4, enumeration(PmDcFeatureEnumFamily::Auxiliary, 2, 0)),
        test_property(
            5,
            PmDcFeaturePropertyKind::References {
                family: PmDcFeatureReferenceFamily::ObjectCollection,
                items: reference_list(&[100]),
            },
        ),
        test_property(6, section(100)),
        test_property(7, section(101)),
        test_property(8, enumeration(PmDcFeatureEnumFamily::Auxiliary, 2, 0)),
    ];
    for (ordinal, type_id) in [
        (4, LOFT_MODE_TYPE),
        (6, SECTION_TYPE),
        (7, SECTION_TYPE),
        (8, SECTION_CONDITION_TYPE),
    ] {
        properties[ordinal].identity.type_id = RecordTypeId::from_bytes(type_id);
    }
    let source = test_feature(20, 14, &[(0, 0), (1, 1), (2, 2), (9, 3), (10, 4), (13, 5)]);
    let label = test_label(20, 0, LOFT_CLASS, &[]);
    let index = test_projection_index(&properties, &[], &[], &[], &[], &[], &[], &[]);
    let arena = DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).expect("context");
    let mut losses = Vec::new();
    assert!(project(
        &ctx,
        &source,
        &label,
        &index,
        FeatureFamily::Loft,
        |_| None,
        &mut losses
    )
    .is_none());
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].code,
        crate::loss::InventorLossCode::FeatureLoftSectionScalarsNative.kind()
    );
}

mod surface {
    use super::*;
    use crate::feature::loft_sweep::slots::SURFACE_LOFT_CLASS;
    use crate::feature::tests::{
        reference, reference_list, test_feature, test_label, test_projection_index, test_property,
    };
    use crate::loss::InventorLossCode;
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

    /// A surface loft at record 20 whose slot 6 names the wrapper record 5.
    fn loft() -> (PmDcFeature, PmDcFeatureLabel, Vec<PmDcFeatureProperty>) {
        let wrapper = test_property(
            5,
            PmDcFeaturePropertyKind::SurfaceBody { body: reference(0) },
        );
        (
            test_feature(20, 14, &[(6, 5)]),
            test_label(20, 0, SURFACE_LOFT_CLASS, &[]),
            vec![
                wrapper,
                test_property(
                    9,
                    PmDcFeaturePropertyKind::References {
                        family: PmDcFeatureReferenceFamily::ObjectCollection,
                        items: reference_list(&[]),
                    },
                ),
            ],
        )
    }

    #[test]
    fn a_surface_loft_with_an_unshared_wrapper_is_typed_with_both_notes() {
        let (source, _, properties) = loft();
        let index = test_projection_index(&properties, &[], &[], &[], &[], &[], &[], &[]);
        let arena = DecodeArena::new();
        let (ctx, _) =
            DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).expect("context");
        let mut losses = Vec::new();
        result(
            &ctx,
            &source,
            &index,
            FeatureFamily::SurfaceLoft,
            &mut losses,
        )
        .expect("typed")
        .expect("projection");
        let codes: Vec<_> = losses.iter().map(|loss| loss.code.clone()).collect();
        assert_eq!(
            codes,
            [
                InventorLossCode::FeatureSurfaceLoftOperationAssumed.kind(),
                InventorLossCode::FeatureSurfaceLoftFaceLoopNative.kind(),
            ]
        );
    }

    #[test]
    fn a_wrapper_named_by_an_earlier_feature_keeps_the_loft_native_with_the_operation_note() {
        fn key(feature: &PmDcFeature) -> (&str, u32) {
            (
                feature.identity.segment_token.as_str(),
                feature.identity.record_ordinal,
            )
        }
        let (source, _, _) = loft();
        let earlier = test_feature(10, 14, &[(3, 5)]);
        let later = test_feature(30, 14, &[(3, 5)]);
        let features = [source.clone(), earlier.clone(), later.clone()];
        let positions: std::collections::HashMap<_, u64> = features
            .iter()
            .map(|feature| (key(feature), u64::from(feature.identity.record_ordinal)))
            .collect();
        let mut losses = Vec::new();
        // A later feature only consumes the wrapper.
        assert!(!refuse_used_wrapper(
            &source,
            &[source.clone(), later],
            &positions,
            &mut losses
        ));
        assert!(losses.is_empty());
        assert!(refuse_used_wrapper(
            &source,
            &[source.clone(), earlier],
            &positions,
            &mut losses
        ));
        assert_eq!(losses.len(), 1);
        assert_eq!(
            losses[0].code,
            InventorLossCode::FeatureSurfaceLoftOperationAssumed.kind()
        );
    }
}

#[test]
fn refused_selection_guards_keep_face_loops_and_ambiguity_unresolved() {
    use crate::feature::tests::{reference, test_property};
    use crate::feature::PmDcFeaturePropertyKind;

    let profile = |value: u8| {
        test_property(
            0,
            PmDcFeaturePropertyKind::ProfileSelection {
                entity_link: reference(5),
                value,
            },
        )
    };
    // A zero-value profile selection states its kernel-entity link.
    assert_eq!(selection_link_ordinal(&profile(0)), Some(4));
    assert!(states_sketch_wire(&profile(0)));
    // Any other value states no zero-value selection.
    assert_eq!(selection_link_ordinal(&profile(1)), None);

    let section = |source_value: u32, source_index: u32| {
        let mut record = test_property(
            0,
            PmDcFeaturePropertyKind::LoftSection {
                entity_link: reference(5),
                value: 0,
                condition: reference(8),
                parameters: [reference(9), reference(10)],
                map_value: 0,
                source_value,
                option: crate::pmdc::PmDcReference::from_packed(0),
            },
        );
        record.edit(|payload| payload.header.source_index = source_index);
        record
    };
    // A sketch wire stores source value 1 under another source index.
    let sketch_wire = section(1, 2);
    assert!(states_sketch_wire(&sketch_wire));
    assert_eq!(selection_link_ordinal(&sketch_wire), Some(4));
    // A face loop stores its own source index.
    assert!(!states_sketch_wire(&section(2, 2)));
    // Source index 1 cannot be told apart from a sketch wire.
    assert!(!states_sketch_wire(&section(1, 1)));
    // Any other source value states neither form.
    assert!(!states_sketch_wire(&section(3, 2)));
}
