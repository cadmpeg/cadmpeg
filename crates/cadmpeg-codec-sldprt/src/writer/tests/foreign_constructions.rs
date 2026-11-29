// SPDX-License-Identifier: Apache-2.0
//! Construction values of another format's features: each one the written
//! record reads back, or a note that names it.

use cadmpeg_ir::features::{
    direct_edit::{DraftAnchor, DraftPull, FaceMotion},
    extents::{ExtrudeExtent, ExtrudeSide, LinearTermination},
    geometry::FeatureDirection3,
    parameters::ParameterValue,
    selections::FaceSelection,
    Feature, FeatureDefinition, FeatureId, FeatureOperation,
};
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::scalar::{Angle, Length, NonZeroLength, SlopeAngle};

use super::foreign_carriers::{
    cube_with_foreign_history, loss, plan_losses, push_foreign_feature, push_length_parameter,
    push_parameter,
};

const BOSS: &str = "other:model:feature#boss";

fn boss() -> FeatureId {
    FeatureId::mint(BOSS).unwrap()
}

fn decoded_feature<'a>(ir: &'a cadmpeg_ir::CadIr, name: &str) -> &'a Feature {
    ir.model
        .features
        .iter()
        .find(|feature| feature.name.as_deref() == Some(name))
        .unwrap_or_else(|| panic!("{name} decodes back"))
}

fn owned_names<'a>(ir: &'a cadmpeg_ir::CadIr, feature: &Feature) -> Vec<&'a str> {
    let mut names = ir
        .model
        .parameters
        .iter()
        .filter(|parameter| parameter.owner.as_ref() == Some(&feature.id))
        .map(|parameter| parameter.name.as_str())
        .collect::<Vec<_>>();
    names.sort_unstable();
    names
}

fn set_boss_extent(ir: &mut cadmpeg_ir::CadIr, new_extent: ExtrudeExtent) {
    let boss = ir
        .model
        .features
        .iter_mut()
        .find(|feature| feature.id.as_str() == BOSS)
        .unwrap();
    boss.evaluation.edit(|definition, _| {
        let FeatureDefinition::Operation(FeatureOperation::Extrude { extent, .. }) = definition
        else {
            panic!("extrude");
        };
        *extent = new_extent;
    });
}

fn blind(length: f64) -> ExtrudeSide {
    ExtrudeSide {
        termination: LinearTermination::Blind {
            length: NonZeroLength::new(length).unwrap(),
        },
        draft: None,
    }
}

fn decoded_extent(ir: &cadmpeg_ir::CadIr) -> (&Feature, &ExtrudeExtent) {
    let boss = decoded_feature(ir, "Boss");
    let FeatureDefinition::Operation(FeatureOperation::Extrude { extent, .. }) =
        boss.evaluation.definition()
    else {
        panic!("{:?}", boss.evaluation.definition());
    };
    (boss, extent)
}

#[test]
fn an_extrude_depth_a_float_off_its_expression_decodes_back_under_d1() {
    let depth = 6.000_000_000_000_001;
    let mut ir = cube_with_foreign_history();
    set_boss_extent(&mut ir, ExtrudeExtent::OneSided { side: blind(depth) });
    push_parameter(
        &mut ir,
        &boss(),
        "d3",
        "6 mm".into(),
        ParameterValue::Length(Length::new(depth).unwrap()),
    );
    let losses = plan_losses(&ir);
    assert!(
        loss(&losses, "writer.features-omitted").is_none(),
        "{losses:#?}"
    );

    let decoded = crate::test_support::ir::encode_decode(&ir);
    let (boss, extent) = decoded_extent(&decoded);
    assert!(
        matches!(
            extent,
            ExtrudeExtent::OneSided { side: ExtrudeSide {
                termination: LinearTermination::Blind { length }, ..
            } } if (length.get() - 6.0).abs() < 1.0e-9
        ),
        "{extent:?}"
    );
    assert_eq!(owned_names(&decoded, boss), ["D1"]);
}

#[test]
fn a_draft_decodes_back_with_its_angle_under_d1() {
    let angle = 2.0_f64.to_radians();
    let mut ir = cube_with_foreign_history();
    let id = push_foreign_feature(&mut ir, "taper", "Taper", |state, face, _| {
        FeatureDefinition::Operation(FeatureOperation::Draft {
            faces: FaceSelection::historical(
                state,
                vec![face],
                "other:design:face-operand#taper".into(),
            )
            .unwrap(),
            anchor: DraftAnchor::NeutralPlane {
                plane: FaceSelection::Native("other:design:plane#taper".into()),
                pull: Some(DraftPull::new(
                    FeatureDirection3::new(Vector3::new(0.0, 0.0, 1.0)).unwrap(),
                    None,
                )),
            },
            angle: Some(SlopeAngle::new(angle).unwrap()),
            outward: Some(false),
            second_side: None,
        })
    });
    push_parameter(
        &mut ir,
        &id,
        "d8",
        "2 deg".into(),
        ParameterValue::Angle(Angle::new(angle).unwrap()),
    );

    let decoded = crate::test_support::ir::encode_decode(&ir);
    let taper = decoded_feature(&decoded, "Taper");
    assert!(
        matches!(
            taper.evaluation.definition(),
            FeatureDefinition::Operation(FeatureOperation::Draft { angle: Some(read), .. })
                if (read.get() - angle).abs() < 1.0e-9
        ),
        "{:?}",
        taper.evaluation.definition()
    );
    assert_eq!(owned_names(&decoded, taper), ["D1"]);
}

#[test]
fn a_move_face_decodes_back_with_its_distance_under_d1() {
    let mut ir = cube_with_foreign_history();
    let id = push_foreign_feature(&mut ir, "push", "Push", |state, face, _| {
        FeatureDefinition::Operation(FeatureOperation::MoveFace {
            faces: FaceSelection::historical(
                state,
                vec![face],
                "other:design:face-operand#push".into(),
            )
            .unwrap(),
            motion: FaceMotion::Offset {
                distance: Length::new(1.5).unwrap(),
            },
        })
    });
    push_length_parameter(&mut ir, &id, "d9", 1.5);

    let decoded = crate::test_support::ir::encode_decode(&ir);
    let push = decoded_feature(&decoded, "Push");
    assert!(
        matches!(
            push.evaluation.definition(),
            FeatureDefinition::Operation(FeatureOperation::MoveFace {
                motion: FaceMotion::Offset { distance },
                ..
            }) if distance.get() == 1.5
        ),
        "{:?}",
        push.evaluation.definition()
    );
    assert_eq!(owned_names(&decoded, push), ["D1"]);
}

#[test]
fn a_profile_selection_of_every_profile_of_its_sketch_is_not_named() {
    use cadmpeg_ir::features::profiles::{PlanarProfileRef, ProfileRef};

    let mut ir = cube_with_foreign_history();
    let sketch = ir.model.sketches[0].id.clone();
    assert_eq!(ir.model.sketches[0].profiles.len(), 1);
    let boss = ir
        .model
        .features
        .iter_mut()
        .find(|feature| feature.id.as_str() == BOSS)
        .unwrap();
    boss.evaluation.edit(|definition, _| {
        let FeatureDefinition::Operation(FeatureOperation::Extrude { profile, .. }) = definition
        else {
            panic!("extrude");
        };
        *profile = ProfileRef::Planar(PlanarProfileRef::SketchProfiles {
            sketch,
            profiles: cadmpeg_ir::features::selections::SelectionMembers::try_from(vec![0])
                .unwrap(),
        });
    });
    let losses = plan_losses(&ir);
    assert!(
        loss(&losses, "writer.feature-fields-omitted").is_none(),
        "{losses:#?}"
    );
}
