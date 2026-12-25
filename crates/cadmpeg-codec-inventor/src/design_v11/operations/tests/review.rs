// SPDX-License-Identifier: Apache-2.0

use super::*;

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
