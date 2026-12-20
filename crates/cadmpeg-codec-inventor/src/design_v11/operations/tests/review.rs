// SPDX-License-Identifier: Apache-2.0

use super::*;
use cadmpeg_ir::design::selection::Picks;

#[test]
fn opaque_collections_keep_unread_members_and_group_identity() {
    let operation = admit(&operation::Operation::Combine {
        target: body_name(SELECTION),
        tools: body_name("inventor:pmdc:selection#tools"),
        op: operation::CombineOp::Join,
        keep_tools: false,
    });
    let FeatureOperation::Combine(value) = operation else {
        panic!("combine")
    };
    let target = value.target.expect("target");
    assert!(matches!(target.picks, Picks::Unread));
    assert_eq!(
        target.native.expect("group")[0],
        "inventor:pmdc:selection#synthetic"
    );
    assert!(matches!(value.tools.picks, Picks::Unread));
    assert_eq!(
        value.tools.native.expect("group")[0],
        "inventor:pmdc:selection#tools"
    );
}

#[test]
fn one_sided_profile_plane_distance_states_the_negated_draft() {
    for stored in [-0.2, 0.2] {
        let mut recorded = extrude_record();
        let operation::Operation::Extrude { extent, .. } = &mut recorded else {
            panic!("extrude")
        };
        **extent = operation::Extent::One(operation::Side {
            termination: operation::Termination::Blind(
                cadmpeg_ir::scalar::NonZeroLength::new(8.0).expect("length"),
            ),
            draft: Some(cadmpeg_ir::scalar::SlopeAngle::new(stored).expect("draft")),
        });
        let FeatureOperation::Extrude(value) = admit(&recorded) else {
            panic!("extrude")
        };
        let draft = value.draft.expect("draft");
        let cadmpeg_ir::design::dimension::Dimension::Literal(angle) = draft.end.expect("end")
        else {
            panic!("literal end draft")
        };
        assert_eq!(angle.get(), -stored);
        assert!(draft.start.is_none());
        assert_eq!(
            draft.neutral,
            Some(cadmpeg_ir::design::ops::swept::DraftNeutral::Origin)
        );
        assert!(draft.holes.is_none());
    }
}

#[test]
fn sheet_distance_extrude_keeps_a_draft_native() {
    let mut recorded = extrude_record();
    let operation::Operation::Extrude { extent, solid, .. } = &mut recorded else {
        panic!("extrude")
    };
    *solid = false;
    **extent = operation::Extent::One(operation::Side {
        termination: operation::Termination::Blind(
            cadmpeg_ir::scalar::NonZeroLength::new(8.0).expect("length"),
        ),
        draft: Some(cadmpeg_ir::scalar::SlopeAngle::new(-0.2).expect("draft")),
    });
    let mut ir = part(&extrude_record());
    let losses = project_noted(&mut ir, recorded);
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].code,
        InventorLossCode::FeatureDesignOperationNative.kind()
    );
    let FeatureOperation::Extrude(value) = &ir.design.features[0].definition.operation else {
        panic!("extrude");
    };
    assert!(value.draft.is_none());
}

#[test]
fn extrusion_draft_keeps_unread_sign_and_neutral_plane_native() {
    for angle in [-0.2, 0.2] {
        let mut recorded = extrude_record();
        let operation::Operation::Extrude { extent, .. } = &mut recorded else {
            panic!("extrude")
        };
        let operation::Extent::Two { first, .. } = extent.as_mut() else {
            panic!("extent")
        };
        first.draft = Some(cadmpeg_ir::scalar::SlopeAngle::new(angle).expect("draft"));
        let mut ir = part(&extrude_record());
        let losses = project_noted(&mut ir, recorded);
        assert_eq!(losses.len(), 1);
        let FeatureOperation::Extrude(value) = &ir.design.features[0].definition.operation else {
            panic!("extrude");
        };
        assert!(value.draft.is_none());
    }
}

#[test]
fn loft_and_sweep_defaults_do_not_state_source_controls() {
    let FeatureOperation::Extrude(value) = admit(&extrude_record()) else {
        panic!("extrude")
    };
    let Some(cadmpeg_ir::design::ops::swept::ExtrudeDirection::Along { direction, .. }) =
        value.direction
    else {
        panic!("direction")
    };
    assert!(direction.mode.is_none());

    let FeatureOperation::Loft(loft) = admit(&operation::Operation::Loft {
        sections: vec![
            native_profile(PROFILE_NAME),
            native_profile("inventor:pmdc:profile#second"),
        ],
        op: operation::BodyBoolean::NewBody,
        solid: true,
    }) else {
        panic!("loft")
    };
    assert_eq!(loft.shape.ruled, None);
    assert_eq!(loft.shape.closed, None);
    assert!(!loft
        .source_settings
        .contains_key(&cadmpeg_ir::codec_name!("inventor:linearize")));
    let FeatureOperation::Sweep(sweep) = admit(&operation::Operation::Sweep {
        op: crate::feature::operation::BodyBoolean::NewBody,
        profile: native_profile(PROFILE_NAME),
        path: operation::PathRead::Native("inventor:pmdc:path#synthetic".to_owned()),
    }) else {
        panic!("sweep")
    };
    assert!(!sweep
        .source_settings
        .contains_key(&cadmpeg_ir::codec_name!("inventor:linearize")));
}

#[test]
fn native_draft_operands_validate_after_canonical_zero_round_trip() {
    let mut recorded = extrude_record();
    let operation::Operation::Extrude {
        profile, extent, ..
    } = &mut recorded
    else {
        panic!("extrude")
    };
    *profile = native_profile("inventor:pmdc:profile#text-0.0");
    let operation::Extent::Two { first, .. } = extent.as_mut() else {
        panic!("extent")
    };
    first.draft = Some(cadmpeg_ir::scalar::SlopeAngle::new(0.2).expect("draft"));
    let (ir, losses) = projected(&recorded);
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].code,
        InventorLossCode::FeatureDesignOperationNative.kind()
    );
    assert!(validate(&ir).is_empty());
    let wire = ir.to_canonical_json().expect("canonical document");
    let restored = CadIr::from_json(&wire).expect("restored document");
    assert!(validate(&restored).is_empty());
}
