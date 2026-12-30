// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::feature::loft_sweep::tests::edited;
use crate::feature::tests::{
    raw_parameter, reference, reference_list, test_feature, test_property,
};
use crate::record_identity::{Located, RecordTypeId};
use crate::test_support::property_by_reference;
use cadmpeg_ir::scalar::{Angle, FiniteReal};

struct Fixture {
    source: PmDcFeature,
    properties: Vec<PmDcFeatureProperty>,
    parameter: PmDcParameter,
    value: ParameterValue,
    dimension: crate::feature::revolve::Dimension,
}

impl Fixture {
    fn new() -> Self {
        let refs = |family, items| PmDcFeaturePropertyKind::References {
            family,
            items: reference_list(items),
        };
        let enumeration = |family, type_value, value| PmDcFeaturePropertyKind::Enumeration {
            family,
            type_value,
            value,
        };
        let selection = |entity_link| PmDcFeaturePropertyKind::ProfileSelection {
            entity_link: reference(entity_link),
            value: 0,
        };
        let mut properties = vec![
            test_property(0, refs(PmDcFeatureReferenceFamily::BoundaryPatch, &[12])),
            test_property(1, selection(101)),
            test_property(2, enumeration(PmDcFeatureEnumFamily::PartOperation, 5, 1)),
            test_property(4, enumeration(PmDcFeatureEnumFamily::Extent, 11, 3)),
            test_property(
                7,
                refs(PmDcFeatureReferenceFamily::FeatureDimensions, &[21]),
            ),
            test_property(8, enumeration(PmDcFeatureEnumFamily::Auxiliary, 3, 0)),
            test_property(9, enumeration(PmDcFeatureEnumFamily::Auxiliary, 1, 0)),
            test_property(10, enumeration(PmDcFeatureEnumFamily::Auxiliary, 2, 0)),
            test_property(
                15,
                refs(PmDcFeatureReferenceFamily::ObjectCollection, &[100]),
            ),
            test_property(11, selection(102)),
        ];
        for (i, type_id) in [
            (0, crate::pmdc::class_offsets::BOUNDARY_PATCH_TYPE),
            (1, crate::pmdc::class_offsets::PROFILE_SELECTION_TYPE),
            (2, crate::pmdc::class_offsets::PART_OPERATION_TYPE),
            (3, crate::feature::EXTENT_TYPE),
            (4, crate::pmdc::class_offsets::FEATURE_DIMENSIONS_TYPE),
            (5, SWEEP_MODE_TYPE),
            (6, SWEEP_ORIENTATION_TYPE),
            (7, SWEEP_SCALING_TYPE),
            (8, crate::feature::OBJECT_COLLECTION_TYPE),
            (9, crate::pmdc::class_offsets::PROFILE_SELECTION_TYPE),
        ] {
            properties[i].identity.type_id = RecordTypeId::from_bytes(type_id);
        }
        let parameter = raw_parameter(3);
        let dimension = Located::new(
            crate::feature::revolve::DimensionPayload {
                parameter: reference(4),
                ..Default::default()
            },
            RecordTypeId::from_bytes(crate::pmdc::class_offsets::DIMENSION_TYPE),
            parameter.identity.segment_token.clone(),
            20,
        );
        let mut fixture = Self {
            source: test_feature(
                30,
                16,
                &[
                    (0, 0),
                    (1, 1),
                    (2, 2),
                    (3, 3),
                    (4, 4),
                    (7, 7),
                    (8, 8),
                    (9, 9),
                    (10, 10),
                    (15, 15),
                ],
            ),
            properties,
            parameter,
            dimension,
            value: ParameterValue::Angle(Angle::from_assigned_real(FiniteReal::ZERO)),
        };
        fixture.source = edited(&fixture.source, |s| s.save_version_major = 19);
        fixture
    }

    fn admitted(&self) -> Result<Operands, NativeReason> {
        operands(
            &self.source,
            property_by_reference(&self.properties),
            |r| (r.record_ordinal() == Some(3)).then_some((&self.parameter, &self.value)),
            |r| (r.record_ordinal() == Some(20)).then_some(&self.dimension),
        )
    }

    fn change_kind(&mut self, i: usize, edit: impl FnOnce(&mut PmDcFeaturePropertyKind)) {
        self.properties[i] = edited(&self.properties[i], |p| edit(&mut p.kind));
    }
}

#[test]
fn angle_and_dimension_refusals_check_nominal_model_units_and_reference() {
    for control in 0..5 {
        let mut f = Fixture::new();
        let one = FiniteReal::new(1.0).expect("one");
        match control {
            0 => f.parameter = edited(&f.parameter, |p| p.nominal_value = one),
            1 => f.parameter = edited(&f.parameter, |p| p.model_value = one),
            2 => f.value = ParameterValue::Real(FiniteReal::ZERO),
            3 => f.value = ParameterValue::Angle(Angle::from_assigned_real(one)),
            _ => f.parameter.identity.type_id = RecordTypeId::from_bytes(SWEEP_MODE_TYPE),
        }
        assert_eq!(f.admitted(), Err(NativeReason::Angle));
    }
    let mut f = Fixture::new();
    f.dimension = edited(&f.dimension, |d| d.parameter = reference(5));
    assert_eq!(f.admitted(), Err(NativeReason::Dimension));
    let mut f = Fixture::new();
    f.change_kind(4, |kind| {
        *kind = PmDcFeaturePropertyKind::References {
            family: PmDcFeatureReferenceFamily::FeatureDimensions,
            items: reference_list(&[21, 22]),
        }
    });
    assert_eq!(f.admitted(), Err(NativeReason::Dimension));
}

#[test]
fn projection_emits_the_first_refused_sweep_check() {
    use crate::feature::tests::{test_label, test_projection_index};
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
    let source = test_feature(30, 16, &[]);
    let label = test_label(30, 0, super::super::slots::SWEEP_CLASS, &[]);
    let index = test_projection_index(&[], &[], &[], &[], &[], &[], &[], &[]);
    let arena = DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).expect("context");
    let mut losses = Vec::new();
    assert!(projection::project(
        &ctx,
        &source,
        &label,
        &index,
        crate::feature::FeatureFamily::Sweep,
        |_| None,
        &mut losses
    )
    .is_none());
    assert_eq!(losses, vec![NativeReason::ResultCollection.note()]);
}

#[test]
fn versioned_extent_and_absent_dimension_keep_the_same_predicate() {
    let mut f = Fixture::new();
    f.source = edited(&f.source, |s| {
        s.save_version_major = 25;
    });
    f.change_kind(6, |kind| {
        let PmDcFeaturePropertyKind::Enumeration { type_value, .. } = kind else {
            panic!("orientation")
        };
        *type_value = 2;
    });
    const { assert!(25 >= crate::feature::EXTENT_TYPE_12_FIRST_MAJOR) };
    assert_eq!(f.admitted(), Err(NativeReason::Slot(4)));
    f.change_kind(3, |kind| {
        let PmDcFeaturePropertyKind::Enumeration { type_value, .. } = kind else {
            panic!("extent")
        };
        *type_value = 12;
    });
    assert!(f.admitted().is_ok());
    f.source = edited(&f.source, |s| {
        let mut items = s.properties.references().to_vec();
        items[7] = reference(0);
        items.extend([reference(0), reference(0)]);
        s.properties = crate::pmdc::PmDcReferenceList::new(
            2,
            Some(crate::pmdc::PmDcListMetadata::U32([18, 0])),
            items,
        )
        .expect("property vector");
    });
    assert!(f.admitted().is_ok());
}

fn at_major(f: &mut Fixture, major: u8, orientation: (i16, u16)) {
    f.source = edited(&f.source, |s| s.save_version_major = major);
    f.change_kind(3, |kind| {
        let PmDcFeaturePropertyKind::Enumeration { type_value, .. } = kind else {
            panic!("extent")
        };
        *type_value = if major >= 22 { 12 } else { 11 };
    });
    f.change_kind(6, |kind| {
        let PmDcFeaturePropertyKind::Enumeration {
            type_value, value, ..
        } = kind
        else {
            panic!("orientation")
        };
        (*type_value, *value) = orientation;
    });
}

#[test]
fn orientation_type_follows_the_segment_major_and_value_zero() {
    for (major, orientation, admitted) in [
        (19, (1, 0), true),
        (23, (1, 0), true),
        (25, (2, 0), true),
        (29, (2, 0), true),
        (30, (2, 0), true),
        (31, (2, 0), true),
        (29, (1, 0), false),
        (30, (1, 0), false),
        (19, (2, 0), false),
        (23, (2, 0), false),
        (25, (1, 0), false),
        (31, (1, 0), false),
        (24, (1, 0), false),
        (24, (2, 0), false),
        (16, (1, 0), false),
        (16, (2, 0), false),
        (18, (1, 0), false),
        (18, (2, 0), false),
        (20, (1, 0), false),
        (20, (2, 0), false),
        (28, (1, 0), true),
        (28, (2, 0), false),
        (32, (1, 0), false),
        (32, (2, 0), false),
        (19, (1, 1), false),
        (31, (2, 1), false),
    ] {
        let mut f = Fixture::new();
        at_major(&mut f, major, orientation);
        assert_eq!(
            f.admitted().is_ok(),
            admitted,
            "major {major} orientation {orientation:?}"
        );
        if !admitted {
            let reason = if [19, 23, 25, 28, 29, 30, 31].contains(&major) {
                NativeReason::Slot(9)
            } else {
                NativeReason::OrientationMajor(major)
            };
            assert_eq!(f.admitted(), Err(reason));
        }
    }
}

mod proof {
    use super::*;
    use crate::feature::loft_sweep::projection::evidence::tests::model;
    use crate::feature::operation::PathRead;
    use crate::feature::profile::selection::{PathSpan, SectionWire, SweepCurve};
    use cadmpeg_ir::math::{Point3, Vector3};

    const GENERATOR: u32 = 17;
    const RADIUS: f64 = 2.0;
    const SECTION: i64 = 8;
    const EDGE: i64 = 9;

    fn path(joined: bool, tangent: bool) -> SelectedPath {
        let ends = [Point3::new(0.0, 0.0, 0.0), Point3::new(0.0, 0.0, 5.0)];
        let line = SweepCurve::Line {
            start: ends[0],
            end: ends[1],
        };
        SelectedPath {
            reference: PathRead::Native("test:pmdc:path#native".to_owned()),
            names: vec![EDGE],
            endpoints: ends,
            spans: if joined {
                vec![PathSpan {
                    name: EDGE,
                    curve: line,
                    from: ends[0],
                    to: ends[1],
                    middle: None,
                }]
            } else {
                Vec::new()
            },
            tangent,
        }
    }

    fn section() -> SectionWire {
        SectionWire {
            curves: Vec::new(),
            plane: (Point3::new(0.0, 0.0, 0.0), Vector3::new(0.0, 0.0, 1.0)),
        }
    }

    fn circular(op: BodyBoolean, path: &SelectedPath) -> Result<(), NativeReason> {
        prove(&model(), GENERATOR, op, Some((RADIUS, SECTION)), path, None)
    }

    #[test]
    fn a_circular_new_body_stays_typed_along_a_native_path() {
        let native = path(false, false);
        assert!(native.spans.is_empty());
        assert_eq!(circular(BodyBoolean::NewBody, &native), Ok(()));
        let operation = crate::feature::operation::Operation::Sweep {
            profile: crate::feature::maps::ProfileRead::Native("synthetic:profile#p".into()),
            path: crate::feature::operation::PathRead::Native("synthetic:path#p".into()),
            op: BodyBoolean::NewBody,
        };
        let losses = super::super::super::native_path_losses([&operation]);
        assert_eq!(losses.len(), 1);
        assert_eq!(
            losses[0].code,
            crate::loss::InventorLossCode::FeatureSweepPathNative.kind()
        );
        assert_eq!(
            prove(
                &model(),
                GENERATOR,
                BodyBoolean::NewBody,
                Some((3.0, SECTION)),
                &native,
                None
            ),
            Err(NativeReason::ResultTopology)
        );
    }

    #[test]
    fn a_circular_join_stays_typed_and_a_circular_cut_stays_native() {
        let native = path(false, false);
        assert_eq!(circular(BodyBoolean::Join, &native), Ok(()));
        assert_eq!(
            prove(
                &model(),
                GENERATOR,
                BodyBoolean::Join,
                Some((3.0, SECTION)),
                &native,
                None
            ),
            Err(NativeReason::ResultTopology)
        );
        assert_eq!(
            circular(BodyBoolean::Cut, &native),
            Err(NativeReason::ResultTopology)
        );
    }

    #[test]
    fn the_line_and_arc_partition_needs_resolved_spans_and_a_tangent_path() {
        let partition = |path: &SelectedPath| {
            prove(
                &model(),
                GENERATOR,
                BodyBoolean::Cut,
                None,
                path,
                Some(&section()),
            )
        };
        assert_eq!(partition(&path(false, false)), Err(NativeReason::Path));
        assert_eq!(partition(&path(true, false)), Err(NativeReason::PathCorner));
        assert_eq!(
            prove(
                &model(),
                GENERATOR,
                BodyBoolean::Cut,
                None,
                &path(true, true),
                None
            ),
            Err(NativeReason::Section)
        );
    }

    #[test]
    fn sweep_falls_back_to_history_state_when_final_model_misses_cap_face() {
        use crate::feature::history_views::{ResultStates, StateModel};
        use cadmpeg_ir::CadIr;
        use std::rc::Rc;

        struct OneState(CadIr);
        impl ResultStates for OneState {
            fn after(
                &self,
                _: &cadmpeg_core::decode::DecodeContext<'_>,
                _: u32,
            ) -> Result<Rc<StateModel>, cadmpeg_core::CodecError> {
                Ok(Rc::new(StateModel::Model(
                    crate::test_support::history_carrier::state_evidence(&self.0),
                )))
            }

            fn introduces(&self, _: u32, _: i64) -> bool {
                false
            }
        }

        struct OutcomeState(fn() -> Result<Rc<StateModel>, cadmpeg_core::CodecError>);
        impl ResultStates for OutcomeState {
            fn after(
                &self,
                _: &cadmpeg_core::decode::DecodeContext<'_>,
                _: u32,
            ) -> Result<Rc<StateModel>, cadmpeg_core::CodecError> {
                (self.0)()
            }

            fn introduces(&self, _: u32, _: i64) -> bool {
                false
            }
        }

        let complete = model();
        let mut incomplete = complete.clone();
        incomplete.model.attributes.remove(0);
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
            &[],
            &arena,
            &cadmpeg_core::decode::DecodePolicy::service(),
        )
        .expect("context");
        let native = path(false, false);
        assert!(matches!(
            prove_with_fallback(
                &ctx,
                (Some(&incomplete), None),
                GENERATOR,
                BodyBoolean::NewBody,
                Some((RADIUS, SECTION)),
                &native,
                None,
            ),
            Err(Refusal::Native(NativeReason::ResultTopology))
        ));
        let states = OneState(complete);
        assert!(matches!(
            prove_with_fallback(
                &ctx,
                (Some(&incomplete), Some(&states)),
                GENERATOR,
                BodyBoolean::NewBody,
                Some((RADIUS, SECTION)),
                &native,
                None,
            ),
            Ok(())
        ));

        let failed = OutcomeState(|| Ok(Rc::new(StateModel::Failed)));
        assert!(matches!(
            prove_with_fallback(
                &ctx,
                (Some(&incomplete), Some(&failed)),
                GENERATOR,
                BodyBoolean::NewBody,
                Some((RADIUS, SECTION)),
                &native,
                None,
            ),
            Err(Refusal::Native(NativeReason::ResultStateFailed))
        ));

        let bounded = OutcomeState(|| {
            Ok(Rc::new(StateModel::Bounded(
                crate::feature::history_views::StateLimit::Work,
            )))
        });
        assert!(matches!(
            prove_with_fallback(
                &ctx,
                (Some(&incomplete), Some(&bounded)),
                GENERATOR,
                BodyBoolean::NewBody,
                Some((RADIUS, SECTION)),
                &native,
                None,
            ),
            Err(Refusal::Native(NativeReason::ResultStateBounded(
                crate::feature::history_views::StateLimit::Work
            )))
        ));

        let limited = OutcomeState(|| {
            let arena = cadmpeg_core::decode::DecodeArena::new();
            let mut policy = cadmpeg_core::decode::DecodePolicy::service();
            policy.limits.max_retained_bytes = 0;
            let (ctx, _) =
                cadmpeg_core::decode::DecodeContext::from_root_bytes(&[], &arena, &policy)?;
            ctx.retain_bytes(1, "sweep state fallback")?;
            Ok(Rc::new(StateModel::Unavailable))
        });
        assert!(matches!(
            prove_with_fallback(
                &ctx,
                (Some(&incomplete), Some(&limited)),
                GENERATOR,
                BodyBoolean::NewBody,
                Some((RADIUS, SECTION)),
                &native,
                None,
            ),
            Err(Refusal::Codec(cadmpeg_core::CodecError::ResourceLimit(_)))
        ));
    }
}
