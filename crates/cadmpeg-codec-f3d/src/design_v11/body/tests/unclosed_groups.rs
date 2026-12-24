// SPDX-License-Identifier: Apache-2.0
//! Scopes that name a construction-operand group whose frame does not close.

use super::*;
use crate::records::feature::extrude::DesignExtrudeOperation;
use crate::records::feature::path_features::DesignSweepConstruction;
use crate::records::feature::scope::DesignSweepScope;

/// `scope` with the ordered references `records`, where the groups at
/// `unclosed` do not close.
pub(in crate::design_v11) fn with_unclosed(
    scope: DesignParameterScope,
    records: &[u32],
    unclosed: &[u32],
) -> DesignParameterScope {
    let mut scope = referring(scope, records);
    scope.unclosed_construction_operand_groups = unclosed.to_vec();
    scope
}

#[test]
fn an_operation_keeps_the_groups_that_close_and_names_the_others_once() {
    for unclosed in [&[][..], &[104, 102, 104]] {
        let scope = with_unclosed(
            scope(DesignFeatureKind::DeleteFace),
            &[100, 101, 102, 104],
            unclosed,
        );
        let stated = Document::new([scope])
            .groups([group(0, 100, &[101], DesignOperandRole::ROLE_0X10)])
            .stated();
        assert_eq!(stated.marked, !unclosed.is_empty());
        assert_eq!(stated.complete(), unclosed.is_empty());
        assert_eq!(
            stated.lost(
                "the operands of each construction group that does not close, at the records {102, 104}"
            ),
            !unclosed.is_empty()
        );
        let FeatureOperation::DeleteFaces(delete) = stated.operation else {
            panic!("expected a face deletion")
        };
        assert_eq!(names(&delete.faces), [101]);
    }
}

/// A sweep of the groups `roles`, each with one member after it, and of a
/// group at 90 that does not close and is the reference at `place`.
fn sweep(
    operation: DesignExtrudeOperation,
    roles: &[DesignOperandRole],
    place: usize,
) -> Box<cadmpeg_ir::design::ops::swept::Sweep> {
    let mut records = (100..).take(2 * roles.len()).collect::<Vec<u32>>();
    records.insert(place, 90);
    let mut scope = with_unclosed(scope(DesignFeatureKind::Sweep), &records, &[90]);
    let DesignScopePayloadMut::Sweep(slot) = scope.payload_mut() else {
        panic!("sweep scope")
    };
    *slot = Some(DesignSweepScope {
        construction: Some(DesignSweepConstruction {
            operation,
            operation_offset: 0,
            values: crate::test_support::reals([1.0, 0.0, 1.0, 0.0, 0.0, 0.0]).to_vec(),
            record_indexes: (30..36).collect(),
            value_offsets: Vec::new(),
            orientation: None,
            profile_scaling: None,
            solid_flag: None,
        }),
        sweep_profile: None,
    });
    let groups = roles.iter().zip((100..).step_by(2)).map(|(role, record)| {
        let ordinal = records.iter().position(|other| *other == record).unwrap();
        group(
            u32::try_from(ordinal).unwrap(),
            record,
            &[record + 1],
            *role,
        )
    });
    let stated = Document::new([scope]).groups(groups).stated();
    assert!(stated.lost("each construction group that does not close, at the records {90}"));
    let FeatureOperation::Sweep(sweep) = stated.operation else {
        panic!("expected a sweep")
    };
    sweep
}

#[test]
fn a_guide_rail_does_not_take_the_place_of_an_unclosed_path_group() {
    use DesignExtrudeOperation::{Join, NewBody};
    const PROFILE: DesignOperandRole = DesignOperandRole::PROFILE;
    const PATH: DesignOperandRole = DesignOperandRole::ROLE_0X5;
    const BODIES: DesignOperandRole = DesignOperandRole::BODIES_A;
    for (operation, roles, place) in [
        (NewBody, &[PROFILE, PATH][..], 2),
        (Join, &[BODIES, PROFILE, PATH][..], 4),
    ] {
        let sweep = sweep(operation, roles, place);
        assert!(matches!(sweep.path.picks, Picks::Unread));
        assert_eq!(sweep.guides.len(), 1);
        assert_eq!(names(&sweep.guides[0].path).len(), 1);
    }
    // The group that does not close follows the path, or it can be the profile
    // or the body group.
    for (operation, roles, place) in [
        (NewBody, &[PROFILE, PATH][..], 4),
        (NewBody, &[PATH][..], 0),
        (Join, &[PROFILE, PATH][..], 0),
    ] {
        let sweep = sweep(operation, roles, place);
        assert_eq!(names(&sweep.path).len(), 1);
        assert!(sweep.guides.is_empty());
    }
}

#[test]
fn a_target_group_does_not_take_the_place_of_an_unclosed_split_tool_group() {
    for (unclosed, split) in [(90, false), (120, true)] {
        let mut scope = with_unclosed(
            scope(DesignFeatureKind::Split),
            &[90, 100, 101, 110, 111, 120],
            &[unclosed],
        );
        let DesignScopePayloadMut::Split(stored) = scope.payload_mut() else {
            panic!("split scope")
        };
        stored.extend_tool = Some(Located {
            value: false,
            offset: 0,
        });
        let stated = Document::new([scope])
            .groups([
                group(1, 100, &[101], DesignOperandRole::BODIES_A),
                group(3, 110, &[111], DesignOperandRole::BODIES_A),
            ])
            .stated();
        assert_eq!(
            matches!(stated.operation, FeatureOperation::Split(_)),
            split
        );
        assert!(stated.lost("does not close, at the records"));
        assert_eq!(stated.noted(F3dLossCode::FeatureNativeValueOmitted), !split);
    }
}
