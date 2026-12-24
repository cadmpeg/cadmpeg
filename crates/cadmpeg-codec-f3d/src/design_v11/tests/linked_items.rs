// SPDX-License-Identifier: Apache-2.0
//! The linked scopes that repeat a timeline item in other components.

use cadmpeg_ir::design::feature::Feature;

use super::*;
use crate::loss::F3dLossCode;
use crate::records::feature::timeline_group::DesignTimelineGroup;

/// The scope `record` of `kind`, which changes its history from the first
/// state of `states` to the second one.
fn stated(
    kind: DesignFeatureKind,
    record: u32,
    states: Option<(i64, i64)>,
) -> DesignParameterScope {
    let mut scope = scope(STREAM, kind, record);
    if let Some((before, after)) = states {
        scope
            .try_edit(|draft| {
                draft.previous_history_state_id = Some(before);
                draft.history_state_id = Some(after);
                draft.layout_fixture_tail();
            })
            .expect("the history states");
    }
    scope
}

/// The item 10, an Extrude named `Pocket` that links `linked`.
fn item(states: Option<(i64, i64)>, linked: &[u32]) -> DesignParameterScope {
    let mut item = stated(DesignFeatureKind::Extrude, 10, states);
    item.display_name = Some("Pocket".to_owned());
    item.linked_scopes = [10].into_iter().chain(linked.iter().copied()).collect();
    item
}

fn records(features: &[Feature], scopes: &[DesignParameterScope]) -> Vec<u32> {
    features
        .iter()
        .map(|feature| {
            scopes
                .iter()
                .find(|scope| crate::record_ids::neutral_feature_id(scope) == feature.id)
                .expect("a feature of a scope")
                .record_index
        })
        .collect()
}

#[test]
fn a_linked_scope_of_the_kind_of_its_item_is_the_next_feature() {
    let mut linked = stated(DesignFeatureKind::Extrude, 11, Some((3, 4)));
    linked.display_name = Some("Other".to_owned());
    let scopes = [
        linked,
        item(Some((7, 8)), &[12, 11, 13]),
        // A scope of another kind, and one that changes no state.
        stated(DesignFeatureKind::RemoveBody, 12, Some((4, 5))),
        stated(DesignFeatureKind::Extrude, 13, Some((5, 5))),
        stated(DesignFeatureKind::Fillet, 20, Some((8, 9))),
    ];
    let (documents, _) = documents(&scopes, &[timeline(STREAM, 0, &[10, 20])], &[]);
    let projected = &documents[""];
    assert_eq!(records(&projected.features, &scopes), [10, 11, 20]);
    let names = projected
        .features
        .iter()
        .map(|feature| feature.name.as_deref())
        .collect::<Vec<_>>();
    assert_eq!(names[..2], [Some("Pocket"); 2]);
    assert_eq!(
        projected.items[&projected.features[1].id],
        (STREAM.to_owned(), 11)
    );
}

#[test]
fn a_linked_scope_that_is_an_item_keeps_its_position() {
    let scopes = [
        item(Some((7, 8)), &[11]),
        stated(DesignFeatureKind::Fillet, 20, Some((8, 9))),
        stated(DesignFeatureKind::Extrude, 11, Some((3, 4))),
    ];
    let (documents, _) = documents(&scopes, &[timeline(STREAM, 0, &[10, 20, 11])], &[]);
    assert_eq!(records(&documents[""].features, &scopes), [10, 20, 11]);
}

#[test]
fn a_linked_scope_takes_the_suppression_and_the_rolled_back_flag_of_its_item() {
    let mut item = item(None, &[11]);
    item.tail_flags = Some(tail_flags([true, false], false, true));
    let mut linked = stated(DesignFeatureKind::Extrude, 11, None);
    linked.tail_flags = Some(tail_flags([false; 2], false, false));
    let scopes = [item, linked];
    let (documents, losses) = documents(&scopes, &[timeline(STREAM, 0, &[10])], &[]);
    let projected = &documents[""];
    assert_eq!(records(&projected.features, &scopes), [10, 11]);
    for feature in &projected.features {
        assert_eq!(feature.suppressed, Some(Dimension::Literal(true)));
    }
    let Container::Ordered { rollback, .. } = &projected.containers[0] else {
        panic!("ordered container")
    };
    assert_eq!(
        *rollback,
        Some(Rollback::Before(Member::Feature(
            projected.features[0].id.clone()
        )))
    );
    assert!(losses.is_empty(), "{losses:?}");
}

#[test]
fn a_group_folder_holds_the_linked_scopes_of_its_items() {
    let scopes = [
        item(Some((7, 8)), &[11]),
        stated(DesignFeatureKind::Extrude, 11, Some((3, 4))),
        stated(DesignFeatureKind::Fillet, 20, Some((8, 9))),
        stated(DesignFeatureKind::Fillet, 30, Some((9, 10))),
    ];
    let timelines = [timeline(STREAM, 0, &[10, 20, 30])];
    let stored = crate::design::features::read(
        &scopes,
        &crate::design::features::ordinals(&scopes, &timelines),
        &[],
        &mut Vec::new(),
    );
    for (members, run) in [
        (vec![10, 20], (0, 2)),
        (vec![10], (0, 1)),
        (vec![20, 30], (2, 3)),
    ] {
        let group = DesignTimelineGroup::try_new(
            format!("{STREAM}:design-timeline-group#5"),
            5,
            40,
            1,
            members,
            "Cuts".to_owned(),
        )
        .expect("a group");
        let documents = crate::test_support::with_decode_context(|ctx| {
            crate::design_v11::timeline::project(
                ctx,
                &stored,
                &scopes,
                &timelines,
                &[],
                &[group],
                &mut Vec::new(),
            )
        })
        .unwrap();
        let Container::Ordered { folders, .. } = &documents[""].containers[0] else {
            panic!("ordered container")
        };
        let [folder] = folders.as_slice() else {
            panic!("one folder: {folders:?}")
        };
        assert_eq!((folder.first, folder.last), run);
    }
}

#[test]
fn several_linked_scopes_of_one_item_charge_their_order() {
    let scopes = [
        item(Some((7, 8)), &[12, 11]),
        stated(DesignFeatureKind::Extrude, 11, Some((3, 4))),
        stated(DesignFeatureKind::Extrude, 12, Some((5, 6))),
    ];
    let timelines = [timeline(STREAM, 0, &[10])];
    let ordered = |scopes: &[DesignParameterScope]| {
        let mut losses = Vec::new();
        let ordinals = crate::design::features::ordinals(scopes, &timelines);
        let mut stored = crate::design::features::read(scopes, &ordinals, &[], &mut losses);
        stored.sort_by_key(|feature| feature.ordinal);
        let records = stored
            .iter()
            .map(|feature| feature.scope.record_index)
            .collect::<Vec<_>>();
        let charged = losses
            .iter()
            .filter(|loss| loss.code == F3dLossCode::FeatureLinkedScopeOrderAssumed.kind())
            .count();
        (records, charged)
    };
    assert_eq!(ordered(&scopes), (vec![10, 12, 11], 2));
    assert_eq!(ordered(&scopes[..2]), (vec![10, 11], 0));
}

#[test]
fn a_configuration_cell_of_an_item_names_its_linked_features() {
    let scopes = [
        item(Some((7, 8)), &[11]),
        stated(DesignFeatureKind::Extrude, 11, Some((3, 4))),
    ];
    let [item, linked] = [0, 1].map(|at| crate::record_ids::neutral_feature_id(&scopes[at]));
    let timelines = [timeline(STREAM, 0, &[10])];
    let ordinals = crate::design::features::ordinals(&scopes, &timelines);
    let features = crate::design::features::linked_features(&scopes, &ordinals);
    assert_eq!(
        features,
        BTreeMap::from([(item.clone(), BTreeSet::from([linked.clone()]))])
    );
    let row = |key: &str, active: bool| Configuration {
        features: BTreeMap::from([(item.clone(), false)]),
        ..configuration("", key, active, &[])
    };
    let unstated = crate::design_v11::configurations::linked_features_unstated;
    assert!(unstated(&[row("wide", true)], &features).is_none());
    let loss = unstated(&[row("wide", true), row("narrow", false)], &features).expect("a loss");
    assert_eq!(loss.code, F3dLossCode::ConfigurationOverrideUnstated.kind());
    assert!(loss.message.contains(linked.as_str()), "{}", loss.message);
    assert!(loss.message.contains("#narrow"), "{}", loss.message);
    assert!(!loss.message.contains("#wide"), "{}", loss.message);
}
