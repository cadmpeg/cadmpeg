// SPDX-License-Identifier: Apache-2.0

use super::*;
use cadmpeg_f3d_native::records::feature::extrude::DesignExtrudeOperation;
use cadmpeg_f3d_native::records::feature::path_features::{
    DesignSweepConstruction, DesignSweepOrientation, DesignSweepProfileScaling,
};
use cadmpeg_f3d_native::records::feature::scope::DesignSweepScope;
use cadmpeg_ir::design::ops::swept::ScalingLaw;

#[test]
fn a_guide_rail_sweep_states_its_scaling_or_charges_it() {
    let native = |name| Some(ScalingLaw::Native(name));
    let scale = || native(cadmpeg_core::nonblank_literal!("f3d:sweep_rail_scale"));
    let stretch = || native(cadmpeg_core::nonblank_literal!("f3d:sweep_rail_stretch"));
    let scaling = "the profile scaling of the guide rail";
    for (orientation, stored, taper, rails, expected, lost) in [
        (
            3,
            Some(DesignSweepProfileScaling::Scale),
            0.0,
            1,
            scale(),
            None,
        ),
        (
            4,
            Some(DesignSweepProfileScaling::Stretch),
            0.0,
            1,
            stretch(),
            None,
        ),
        (3, Some(DesignSweepProfileScaling::None), 0.0, 1, None, None),
        (3, None, 0.0, 1, None, Some(scaling)),
        (
            3,
            Some(DesignSweepProfileScaling::Scale),
            0.0,
            0,
            scale(),
            Some("the guide rail"),
        ),
        (
            3,
            Some(DesignSweepProfileScaling::Scale),
            0.1,
            1,
            cadmpeg_ir::scalar::Angle::new(0.1)
                .map(Dimension::Literal)
                .map(ScalingLaw::Taper),
            Some(scaling),
        ),
    ] {
        let mut scope = scope(DesignFeatureKind::Sweep);
        let DesignScopePayloadMut::Sweep(slot) = scope.payload_mut() else {
            panic!("sweep scope")
        };
        *slot = Some(DesignSweepScope {
            construction: Some(DesignSweepConstruction {
                operation: DesignExtrudeOperation::Join,
                operation_offset: 0,
                values: crate::test_support::reals([1.0, 0.0, 1.0, 0.0, 0.0, taper]).to_vec(),
                record_indexes: (30..36).collect(),
                value_offsets: Vec::new(),
                orientation: Some(DesignSweepOrientation {
                    value: orientation,
                    offset: 138,
                }),
                profile_scaling: stored,
                guide_faces: None,
                chain_selection: None,
                solid_flag: None,
            }),
            sweep_profile: None,
        });
        let rail = group(2, 104, &[105], DesignOperandRole::ROLE_0X5);
        let stated = Document::new([scope])
            .groups(
                [
                    group(0, 100, &[101], DesignOperandRole::PROFILE),
                    group(1, 102, &[103], DesignOperandRole::ROLE_0X5),
                ]
                .into_iter()
                .chain((rails == 1).then_some(rail)),
            )
            .stated();
        let case = format!("{orientation} {stored:?} {taper} {rails}");
        assert!(
            stated.noted(F3dLossCode::FeatureSweepRailTurnAssumed),
            "{case}"
        );
        assert_eq!(stated.marked, lost.is_some(), "{case}");
        assert!(lost.is_none_or(|lost| stated.lost(lost)), "{case}");
        let FeatureOperation::Sweep(sweep) = stated.operation else {
            panic!("expected a sweep")
        };
        assert_eq!(
            sweep.controls.orientation,
            Some(SweepOrientation::FollowPath)
        );
        assert_eq!(sweep.controls.scaling, expected, "{case}");
        assert_eq!(sweep.guides.len(), rails, "{case}");
        assert_eq!(
            sweep
                .native_options
                .keys()
                .map(ToString::to_string)
                .collect::<Vec<_>>(),
            if orientation == 4 {
                &["f3d:sweep_rail_full_extent"][..]
            } else {
                &[]
            },
            "{case}"
        );
    }
}

fn joining_sweep(bodies: &[(u32, u32)]) -> Stated {
    let mut scope = scope(DesignFeatureKind::Sweep);
    let DesignScopePayloadMut::Sweep(slot) = scope.payload_mut() else {
        panic!("sweep scope")
    };
    *slot = Some(DesignSweepScope {
        construction: Some(DesignSweepConstruction {
            profile_scaling: None,
            guide_faces: None,
            operation: DesignExtrudeOperation::Join,
            operation_offset: 0,
            values: crate::test_support::reals([1.0, 0.0, 1.0, 0.0, 0.0, 0.0]).to_vec(),
            record_indexes: (30..36).collect(),
            value_offsets: Vec::new(),
            orientation: None,
            chain_selection: None,
            solid_flag: None,
        }),
        sweep_profile: None,
    });
    let groups = [
        group(0, 100, &[101], DesignOperandRole::PROFILE),
        group(1, 102, &[103], DesignOperandRole::ROLE_0X5),
    ];
    let roles = [DesignOperandRole::BODIES_A, DesignOperandRole::BODIES_B];
    let bodies = bodies
        .iter()
        .zip(roles)
        .zip(2..)
        .map(|((&(record, member), role), ordinal)| group(ordinal, record, &[member], role));
    Document::new([scope])
        .groups(groups.into_iter().chain(bodies))
        .stated()
}

#[test]
fn a_boolean_sweep_names_the_bodies_of_its_one_body_group() {
    use cadmpeg_ir::design::options::Targets;
    let targets = |stated: Stated| {
        let FeatureOperation::Sweep(sweep) = stated.operation else {
            panic!("expected a sweep")
        };
        let Some(Boolean::Apply {
            targets: Some(Targets::Selected(targets)),
            ..
        }) = sweep.output.boolean
        else {
            panic!("expected selected target bodies")
        };
        targets
    };
    let stated = joining_sweep(&[(104, 105)]);
    assert!(!stated.lost("the target bodies"));
    assert_eq!(names(&targets(stated)), [105]);

    let stated = joining_sweep(&[(104, 105), (106, 107)]);
    assert!(stated.lost("the target bodies"));
    assert!(matches!(
        targets(stated).picks,
        cadmpeg_ir::design::selection::Picks::Unread
    ));
}

fn railed(values: [f64; 6]) -> Document {
    let mut scope = scope(DesignFeatureKind::Sweep);
    let DesignScopePayloadMut::Sweep(slot) = scope.payload_mut() else {
        panic!("sweep scope")
    };
    *slot = Some(DesignSweepScope {
        construction: Some(DesignSweepConstruction {
            operation: DesignExtrudeOperation::Join,
            operation_offset: 0,
            values: crate::test_support::reals(values).to_vec(),
            record_indexes: (30..36).collect(),
            value_offsets: Vec::new(),
            orientation: Some(DesignSweepOrientation {
                value: 3,
                offset: 138,
            }),
            profile_scaling: Some(DesignSweepProfileScaling::None),
            guide_faces: None,
            chain_selection: None,
            solid_flag: None,
        }),
        sweep_profile: None,
    });
    Document::new([scope]).groups([
        group(0, 100, &[101], DesignOperandRole::PROFILE),
        group(1, 102, &[103], DesignOperandRole::ROLE_0X5),
        group(2, 104, &[105], DesignOperandRole::ROLE_0X5),
    ])
}

#[test]
fn a_fraction_out_of_range_is_charged() {
    let path = "a fraction of the path";
    let rail = "a fraction of the guide rail";
    for (values, on_path, on_rail) in [
        ([1.0, 0.0, 1.0, 0.0, 0.0, 0.0], false, false),
        ([1.5, 0.0, 1.0, 0.0, 0.0, 0.0], true, false),
        ([1.0, 0.0, 1.0, -0.5, 0.0, 0.0], false, true),
    ] {
        let stated = railed(values).stated();
        assert_eq!(stated.lost(path), on_path, "{values:?}");
        assert_eq!(stated.lost(rail), on_rail, "{values:?}");
        let FeatureOperation::Sweep(sweep) = stated.operation else {
            panic!("expected a sweep")
        };
        assert_eq!(sweep.extent.unwrap().along.is_none(), on_path, "{values:?}");
        let guide = sweep.guides[0].extent.as_ref().unwrap();
        assert_eq!(guide.against.is_none(), on_rail, "{values:?}");
    }
}

#[test]
fn a_parameter_states_an_end_past_the_path() {
    for (value, stated_past) in [(1.5, true), (-0.5, false)] {
        let document = railed([value, 0.0, 1.0, 0.0, 0.0, 0.0]).parameter(
            "AlongDistance",
            ValueKind::Quantity(Quantity::REAL),
            ParameterValue::Number(real(value)),
        );
        let stated = place_last_parameter(document, 30, value).stated();
        assert_eq!(stated.lost("a fraction of the path"), !stated_past);
        let FeatureOperation::Sweep(sweep) = stated.operation else {
            panic!("expected a sweep")
        };
        let along = sweep.extent.unwrap().along;
        assert_eq!(
            matches!(along, Some(Dimension::Parameter(_))),
            stated_past,
            "{along:?}"
        );
        assert_eq!(along.is_none(), !stated_past);
    }
}

#[test]
fn a_computed_twist_or_taper_of_zero_charges_its_parameter() {
    use cadmpeg_ir::design::expr::{AddOp, Expression, Neutral, Node};

    let angle = ValueKind::Quantity(Quantity::ANGLE);
    for (record, taper) in [(34, None), (35, None), (34, Some(0.0)), (34, Some(0.2))] {
        for (text, count) in [("0 deg", 0), ("360 deg", 1)] {
            let document = railed([1.0, 0.0, 1.0, 0.0, 0.0, taper.unwrap_or(0.0)]).parameter(
                "Angle",
                angle.clone(),
                ParameterValue::Number(real(0.0)),
            );
            let mut document = place_last_parameter(document, record, 0.0);
            if taper.is_some() {
                let DesignScopePayloadMut::Sweep(Some(sweep)) =
                    document.records.design_parameter_scopes[0].payload_mut()
                else {
                    panic!("expected a sweep")
                };
                sweep.construction.as_mut().unwrap().record_indexes[5] = record;
            }
            let node = crate::design_v11::parameters::literal(text, Some(&angle)).unwrap();
            let node = if count == 0 {
                node
            } else {
                Node::add(node.clone(), AddOp::Subtract, node)
            };
            document.parameters[0].definition =
                ParameterDefinition::Expression(Expression::Neutral(Neutral(node)));
            let stated = document.stated();
            assert_eq!(
                stated
                    .losses
                    .iter()
                    .filter(|loss| {
                        loss.code == F3dLossCode::FeatureParameterValueUnbound.kind()
                    })
                    .count(),
                usize::from(count != 0 || taper.is_some_and(|value| value != 0.0))
            );
            let FeatureOperation::Sweep(sweep) = stated.operation else {
                panic!("expected a sweep")
            };
            assert_eq!(sweep.controls.twist, None);
            let taper = taper.filter(|value| *value != 0.0).map(|value| {
                ScalingLaw::Taper(Dimension::Literal(
                    cadmpeg_ir::scalar::Angle::new(value).unwrap(),
                ))
            });
            assert_eq!(sweep.controls.scaling, taper);
        }
    }
}

#[test]
fn a_path_role_group_that_the_scope_names_as_guide_faces_is_the_guide_surface() {
    let mut scope = scope(DesignFeatureKind::Sweep);
    let DesignScopePayloadMut::Sweep(slot) = scope.payload_mut() else {
        panic!("sweep scope")
    };
    *slot = Some(DesignSweepScope {
        construction: Some(DesignSweepConstruction {
            operation: DesignExtrudeOperation::Join,
            operation_offset: 0,
            values: crate::test_support::reals([1.0, 0.0, 1.0, 0.0, 0.0, 0.0]).to_vec(),
            record_indexes: (30..36).collect(),
            value_offsets: Vec::new(),
            orientation: None,
            profile_scaling: None,
            guide_faces: Some(104),
            chain_selection: None,
            solid_flag: None,
        }),
        sweep_profile: None,
    });
    let stated = Document::new([scope])
        .groups([
            group(0, 100, &[101], DesignOperandRole::PROFILE),
            group(1, 102, &[103], DesignOperandRole::ROLE_0X5),
            group(2, 104, &[105, 106], DesignOperandRole::ROLE_0X5),
        ])
        .stated();
    assert!(!stated.lost("the orientation"));
    assert!(!stated.lost("the profile scaling of the guide rail"));
    let FeatureOperation::Sweep(sweep) = stated.operation else {
        panic!("expected a sweep")
    };
    assert!(sweep.guides.is_empty());
    assert_eq!(names(&sweep.path), [103]);
    let Some(SweepOrientation::Surface(faces)) = &sweep.controls.orientation else {
        panic!("expected a guide surface")
    };
    assert_eq!(names(faces), [105, 106]);
}
