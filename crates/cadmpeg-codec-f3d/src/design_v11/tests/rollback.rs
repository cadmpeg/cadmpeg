// SPDX-License-Identifier: Apache-2.0

use super::*;

#[test]
fn rollback_marker_handles_unread_runs_and_contradictions() {
    let (marker, members, losses) = rollback_of(&[10, 20, 30], &[(10, true), (30, true)]);
    assert_eq!(marker, Rollback::Before(members[0].clone()));
    assert!(losses.is_empty());
    let (marker, _, losses) = rollback_of(&[10, 20, 30], &[(10, true), (30, false)]);
    assert_eq!(marker, Rollback::End);
    assert_eq!(
        losses,
        [crate::loss::F3dLossCode::HistoryRollbackUnread.kind()]
    );
    let (marker, members, losses) =
        rollback_of(&[10, 20, 30], &[(10, true), (20, false), (30, true)]);
    assert_eq!(marker, Rollback::Before(members[2].clone()));
    assert_eq!(
        losses,
        [crate::loss::F3dLossCode::HistoryRollbackUnread.kind()]
    );
    let (marker, members, losses) = rollback_of(&[10, 20, 30, 40, 50], &[(10, false), (50, true)]);
    assert_eq!(marker, Rollback::Before(members[4].clone()));
    assert_eq!(
        losses,
        [crate::loss::F3dLossCode::HistoryRollbackBoundUnread.kind()]
    );
}

#[test]
fn rollback_marker_resets_per_timeline_and_keeps_suppression() {
    let scopes = [
        (10, tail_flags([true, false], true, false)),
        (20, tail_flags([false, true], true, true)),
        (30, tail_flags([false; 2], false, false)),
    ]
    .map(|(record, flags)| {
        let mut scope = scope(STREAM, DesignFeatureKind::Extrude, record);
        scope.tail_flags = Some(flags);
        scope
    });
    let mut losses = Vec::new();
    let mut documents = crate::test_support::with_decode_context(|ctx| {
        super::super::timeline::project(
            ctx,
            &[],
            &scopes,
            &[timeline(STREAM, 0, &[10, 20]), timeline(STREAM, 1, &[30])],
            &[],
            &[],
            &mut losses,
        )
    })
    .unwrap();
    let document = documents.remove("").unwrap();
    let Container::Ordered {
        members, rollback, ..
    } = &document.containers[0]
    else {
        panic!("ordered")
    };
    assert_eq!(*rollback, Some(Rollback::Before(members[1].clone())));
    let Container::Ordered { rollback, .. } = &document.containers[1] else {
        panic!("ordered")
    };
    assert_eq!(*rollback, Some(Rollback::End));
    assert_eq!(
        document.features[0].suppressed,
        Some(Dimension::Literal(true))
    );
    assert_eq!(
        document.features[1].suppressed,
        Some(Dimension::Literal(true))
    );
    assert!(losses.is_empty());
}

/// The suppression of each feature, the marker and the losses of one timeline
/// whose items store the tails `tails`.
fn features_of(
    scopes: &[DesignParameterScope],
    items: &[u64],
    tails: &[(u64, DesignScopeTailFlags)],
) -> (
    Vec<Option<bool>>,
    Option<Rollback>,
    Vec<cadmpeg_ir::report::loss::LossKind>,
) {
    let timeline = timeline(STREAM, 0, items)
        .with_item_tails(
            tails
                .iter()
                .map(|&(record_index, flags)| DesignTimelineItemTail {
                    record_index,
                    flags,
                    parameter_owner_record_indices: Vec::new(),
                    unlinked_derive: false,
                })
                .collect(),
        )
        .expect("the tails name items in order");
    let (mut documents, losses) = documents(scopes, &[timeline], &[]);
    let document = documents.remove("").expect("the root document");
    let Container::Ordered { rollback, .. } = &document.containers[0] else {
        panic!("ordered container")
    };
    (
        document
            .features
            .iter()
            .map(|feature| match feature.suppressed {
                Some(Dimension::Literal(state)) => Some(state),
                _ => None,
            })
            .collect(),
        rollback.clone(),
        losses.into_iter().map(|loss| loss.code).collect(),
    )
}

#[test]
fn an_item_without_a_scope_takes_the_suppression_of_its_own_tail() {
    let (suppressed, rollback, losses) = features_of(
        &[],
        &[10, 20, 30],
        &[
            (10, tail_flags([false; 2], false, false)),
            (20, tail_flags([false, true], true, false)),
        ],
    );
    assert_eq!(suppressed, [Some(false), Some(true), None]);
    assert_eq!(rollback, Some(Rollback::End));
    assert_eq!(
        losses,
        [crate::loss::F3dLossCode::HistoryRollbackUnread.kind()]
    );
}

#[test]
fn an_item_tail_fills_the_state_that_its_scope_does_not_store() {
    let mut stated = scope(STREAM, DesignFeatureKind::Extrude, 30);
    stated.tail_flags = Some(tail_flags([true, false], true, false));
    let scopes = [
        scope(STREAM, DesignFeatureKind::Extrude, 10),
        scope(STREAM, DesignFeatureKind::Sketch, 20),
        stated,
    ];
    let (suppressed, rollback, losses) = features_of(
        &scopes,
        &[10, 20, 30],
        &[
            (10, tail_flags([false; 2], false, false)),
            (20, tail_flags([true, false], true, false)),
            (30, tail_flags([false; 2], false, false)),
        ],
    );
    assert_eq!(suppressed, [false, true, true].map(Some));
    assert_eq!(rollback, Some(Rollback::End));
    assert!(losses.is_empty(), "{losses:?}");
}
