// SPDX-License-Identifier: Apache-2.0

use std::collections::{BTreeSet, HashSet};

use super::super::body::tests::{noted_with, picks, scope_at, Document, STREAM};
use super::super::place::tests::mirror_step;
use super::super::timeline::{item_feature_id, project, ItemRecords, Projected};
use super::{Item, Items};
use crate::design::features::Feature as Stored;
use crate::loss::F3dLossCode;
use crate::record_ids::neutral_feature_id;
use cadmpeg_f3d_native::records::configuration::{DesignConfiguration, DesignConfigurationKind};
use cadmpeg_f3d_native::records::feature::scope::{
    DesignFeatureKind, DesignParameterScope, DesignScopePayloadMut, DesignScopeTailFlags,
};
use cadmpeg_f3d_native::records::feature::timeline_group::DesignTimelineGroup;
use cadmpeg_f3d_native::records::identity::Located;
use cadmpeg_f3d_native::records::mesh::DesignOccurrenceKey;
use cadmpeg_ir::design::container::Container;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::refs::Member;
use cadmpeg_ir::design::selection::{PickContext, StepRef};
use cadmpeg_ir::ids::ProductDefinitionId;

const TURNED: [f64; 3] = [-1.0, 1.0, -1.0];
/// The item that the steps of [`mirror_step`] name.
const ITEM: u64 = 40;

/// The step at `record` that places `result`, the copy of `seed`.
fn step(record: u32, seed: Option<&str>, result: &str, at: f64) -> DesignParameterScope {
    let mut step = mirror_step(seed, result, TURNED, at);
    step.id = format!("{STREAM}:design-parameter-scope#{record}");
    step.record_index = record;
    step
}

fn document(steps: Vec<DesignParameterScope>, items: &[u64]) -> Document {
    let mut document = Document::new(steps).occurrences(&["a", "b", "c", "d"]);
    document
        .records
        .design_feature_timelines
        .push(crate::design::test_support::timeline_with(
            STREAM, 0, 1, 0, 1, items,
        ));
    document
}

fn pair(at: f64) -> Vec<DesignParameterScope> {
    vec![step(50, Some("a"), "b", 8.0), step(51, Some("c"), "d", at)]
}

fn items(document: &Document) -> Items<'_> {
    Items::new(
        &document.records,
        &document.definitions,
        &document.occurrences,
    )
}

fn grouped(document: &Document) -> bool {
    items(document).iter().next().is_some()
}

fn projected(
    document: &Document,
    stored: &[Stored<'_>],
    groups: &[DesignTimelineGroup],
) -> Projected {
    projected_with(document, &items(document), stored, groups)
}

fn projected_with(
    document: &Document,
    mirrors: &Items<'_>,
    stored: &[Stored<'_>],
    groups: &[DesignTimelineGroup],
) -> Projected {
    crate::test_support::with_decode_context(|ctx| {
        project(
            ctx,
            stored,
            &document.records.design_parameter_scopes,
            &document.records.design_feature_timelines,
            ItemRecords {
                mirrors: Some(mirrors),
                ..ItemRecords::default()
            },
            groups,
            &mut Vec::new(),
        )
    })
    .unwrap()
    .remove("")
    .expect("the document")
}

/// The group of the item 40 and its steps 50 and 51.
fn group() -> DesignTimelineGroup {
    DesignTimelineGroup::try_new(
        format!("{STREAM}:design-timeline-group#5"),
        5,
        70,
        1,
        vec![40, 50, 51],
        "Mirrored".to_owned(),
    )
    .expect("a group")
}

fn tail(suppressed: bool, rolled_back: bool) -> DesignScopeTailFlags {
    DesignScopeTailFlags {
        suppression: [suppressed, false],
        unevaluated: false,
        wide_state: None,
        state_offset: 0,
        no_result: false,
        rolled_back,
        no_result_offset: 3,
        envelope_offset: None,
    }
}

#[test]
fn an_item_states_each_seed_and_its_result_in_one_mirror() {
    const FRAME: F3dLossCode = F3dLossCode::FeatureMirrorPlaneFrameAssumed;
    for (at, one_plane) in [(8.0, true), (7.0, false)] {
        let stated = document(pair(at), &[ITEM, 50, 51]).stated();
        assert_eq!(noted_with(&stated, FRAME, "one mirror plane"), !one_plane);
        assert!(!stated.marked);
        let FeatureOperation::MirrorComponents(mirror) = stated.operation else {
            panic!("expected a component mirror")
        };
        let seeds = picks(&mirror.seeds)
            .iter()
            .map(|seed| {
                let Some(PickContext::Occurrence(path)) = &seed.context else {
                    panic!("a seed names an occurrence")
                };
                let StepRef::Occurrence(last) = &path.0.last().unwrap().occurrence else {
                    panic!("a step names an occurrence")
                };
                last.clone()
            })
            .collect::<Vec<_>>();
        let results = mirror
            .results
            .iter()
            .map(|result| result.occurrence.clone())
            .collect::<Vec<_>>();
        let named = |keys: [&str; 2]| keys.map(super::super::body::tests::occurrence);
        assert_eq!(seeds, named(["a", "c"]));
        assert_eq!(results, named(["b", "d"]));
        let plane = mirror.plane.resolved.expect("the mirror plane");
        assert_eq!(
            plane.origin.get(),
            cadmpeg_ir::math::Point3::new(50.0, 0.0, 0.0)
        );
    }
}

/// The occurrence `foreign` is not part of the design.
#[test]
fn an_item_states_the_steps_whose_copies_are_read() {
    for first in [true, false] {
        let unread = |record| step(record, Some("c"), "foreign", 8.0);
        let read = |record| step(record, Some("a"), "b", 8.0);
        let steps = if first {
            vec![unread(50), read(51)]
        } else {
            vec![read(50), unread(51)]
        };
        let stated = document(steps, &[ITEM, 50, 51]).stated();
        assert!(stated.lost("a placed component"), "{first}");
        assert_mirrors_a_to_b(stated.operation);
    }
}

fn assert_mirrors_a_to_b(operation: FeatureOperation) {
    let named = super::super::body::tests::occurrence;
    let FeatureOperation::MirrorComponents(mirror) = operation else {
        panic!("expected a component mirror")
    };
    let [seed] = picks(&mirror.seeds) else {
        panic!("expected one seed")
    };
    let Some(PickContext::Occurrence(path)) = &seed.context else {
        panic!("a seed names an occurrence")
    };
    assert_eq!(
        path.0.last().unwrap().occurrence,
        StepRef::Occurrence(named("a"))
    );
    let [result] = mirror.results.as_slice() else {
        panic!("expected one result")
    };
    assert_eq!(result.occurrence, named("b"));
    assert!(mirror.plane.resolved.is_some());
}

/// The occurrence `lost` is not part of the design. Its copy `d` keeps a feature
/// that names it.
#[test]
fn a_seed_without_a_path_leaves_each_step_a_feature() {
    let lost = |record| step(record, Some("lost"), "d", 8.0);
    let read = |record| step(record, Some("a"), "b", 8.0);

    let before = document(vec![lost(50), read(51)], &[ITEM, 50, 51]);
    assert!(!grouped(&before));
    let stated = before.stated();
    assert!(stated.lost("the mirrored component"));
    let FeatureOperation::Place(place) = stated.operation else {
        panic!("expected a placement")
    };
    assert_eq!(place.occurrence, super::super::body::tests::occurrence("d"));

    let after = document(vec![read(50), lost(51)], &[ITEM, 50, 51]);
    assert!(!grouped(&after));
    let stated = after.stated();
    assert!(!stated.lost("the mirrored component"));
    assert_mirrors_a_to_b(stated.operation);
}

#[test]
fn an_item_and_its_steps_are_one_member_of_the_timeline() {
    let mut steps = pair(8.0);
    for step in &mut steps {
        step.tail_flags = Some(tail(true, false));
    }
    let document = document(steps, &[30, ITEM, 50, 51, 60]);
    let projected = projected(&document, &[], &[group()]);
    let ids = [30, ITEM, 60].map(|record| item_feature_id(STREAM, record));
    let features = projected
        .features
        .iter()
        .map(|feature| feature.id.clone())
        .collect::<Vec<_>>();
    assert_eq!(features, ids);
    let [Container::Ordered {
        members, folders, ..
    }] = projected.containers.as_slice()
    else {
        panic!("one timeline")
    };
    assert_eq!(*members, ids.clone().map(Member::Feature));
    let [folder] = folders.as_slice() else {
        panic!("one folder: {folders:?}")
    };
    assert_eq!((folder.first, folder.last), (1, 1));
    assert_eq!(projected.items[&ids[1]], (STREAM.to_owned(), ITEM));
    let item = &projected.features[1];
    assert_eq!(item.suppressed, Some(Dimension::Literal(true)));
    assert_eq!(
        item.native_ref
            .as_ref()
            .map(cadmpeg_ir::ids::Identity::as_str),
        Some(document.records.design_parameter_scopes[0].id.as_str())
    );
}

#[test]
fn steps_that_copy_nested_or_removed_components_belong_to_the_item() {
    let keys = |keys: &[&str]| {
        keys.iter()
            .map(|key| DesignOccurrenceKey::try_from((*key).to_owned()).unwrap())
            .collect::<Vec<_>>()
    };
    let along = |mut step: DesignParameterScope, path: &[&str], placed: bool| {
        if let DesignScopePayloadMut::DerivedInstance(Some(stored)) = step.payload_mut() {
            stored.component_mirror.as_mut().unwrap().seed_path = keys(path);
            if !placed {
                stored.placements.clear();
            }
        }
        step
    };
    let outer = || along(step(50, Some("a"), "b", 8.0), &["1"], true);
    for (path, placed, expected) in [
        (&["1", "2"][..], true, true),
        (&[], false, true),
        (&["3", "2"], true, false),
    ] {
        let inner = along(step(51, None, "d", 8.0), path, placed);
        let document = document(vec![outer(), inner], &[ITEM, 50, 51]);
        assert_eq!(grouped(&document), expected, "{path:?} {placed}");
    }
}

/// The occurrence `d` lies beside the copy `b` and not in it, so the mirror of
/// `a` does not state it.
#[test]
fn a_nested_copy_outside_the_result_keeps_its_step() {
    let mut document = document(
        vec![step(50, Some("a"), "b", 8.0), step(51, None, "d", 8.0)],
        &[ITEM, 50, 51],
    );
    if let DesignScopePayloadMut::DerivedInstance(Some(stored)) =
        document.records.design_parameter_scopes[1].payload_mut()
    {
        stored.placements.clear();
    }
    assert!(grouped(&document));
    let part = ProductDefinitionId::mint("f3d:model:component#part").unwrap();
    for occurrence in &mut document.occurrences {
        occurrence.prototype = part.clone();
    }
    assert!(!grouped(&document));
}

/// The scope 45 is no item and has the position of the item.
#[test]
fn a_scope_at_the_position_of_the_item_stands_before_the_mirror() {
    let mut scopes = pair(8.0);
    scopes.push(scope_at(DesignFeatureKind::BaseFeature, 45));
    let document = document(scopes, &[ITEM, 50, 51]);
    let [first, second, base] = document.records.design_parameter_scopes.as_slice() else {
        panic!("three scopes")
    };
    let stored = [(base, 0), (first, 1), (second, 2)].map(|(scope, ordinal)| Stored {
        scope,
        id: neutral_feature_id(scope),
        ordinal,
        name: "Feature".to_owned(),
        suppressed: false,
        sketch: None,
    });
    let projected = projected(&document, &stored, &[group()]);
    let [Container::Ordered {
        members, folders, ..
    }] = projected.containers.as_slice()
    else {
        panic!("one timeline")
    };
    let ids = [base, first].map(neutral_feature_id);
    assert_eq!(*members, ids.clone().map(Member::Feature));
    assert_eq!((folders[0].first, folders[0].last), (0, 1));
    assert_eq!(projected.items[&ids[0]], (STREAM.to_owned(), 45));
    assert_eq!(projected.items[&ids[1]], (STREAM.to_owned(), 50));
}

/// The item has no scope tail, so its state is that of the derived base scope
/// whose position it takes. A scope that is a timeline item keeps its position.
#[test]
fn an_item_has_the_state_of_the_derived_base_scope_whose_position_it_takes() {
    const DERIVED: u32 = 45;
    for (listed, record) in [(false, u64::from(DERIVED)), (true, ITEM)] {
        let mut scopes = pair(8.0);
        let mut derived = scope_at(DesignFeatureKind::native("Derived Base Feature"), DERIVED);
        derived.derived_base_bodiless_owner = Some(Located {
            value: u32::try_from(ITEM).unwrap(),
            offset: 0,
        });
        scopes.push(derived);
        let document = document(scopes, &[ITEM, 50, 51]);
        let derived = &document.records.design_parameter_scopes[2];
        let mut stored = vec![Stored {
            scope: derived,
            id: neutral_feature_id(derived),
            ordinal: 0,
            name: "Feature".to_owned(),
            suppressed: false,
            sketch: None,
        }];
        let timeline_items = listed
            .then_some((STREAM, u64::from(DERIVED)))
            .into_iter()
            .collect::<HashSet<_>>();
        let mut mirrors = items(&document);
        mirrors.take_positions(&mut stored, &timeline_items);
        assert_eq!(stored.len(), usize::from(listed));
        let projected = projected_with(&document, &mirrors, &[], &[group()]);
        let item = item_feature_id(STREAM, ITEM);
        assert_eq!(projected.items[&item], (STREAM.to_owned(), record));
    }
}

#[test]
fn an_item_with_a_step_that_is_not_part_of_it_is_no_operation() {
    assert!(grouped(&document(pair(8.0), &[ITEM, 50, 51])));
    for items in [&[ITEM, 50, 60, 51][..], &[ITEM, 50], &[50, 51, ITEM]] {
        assert!(!grouped(&document(pair(8.0), items)), "{items:?}");
    }
    let mut linking = pair(8.0);
    linking[1].linked_scopes = vec![51, 80];
    assert!(!grouped(&document(linking, &[ITEM, 50, 51])));
    let mut suppressed = pair(8.0);
    suppressed[0].tail_flags = Some(tail(false, false));
    suppressed[1].tail_flags = Some(tail(true, false));
    assert!(!grouped(&document(suppressed, &[ITEM, 50, 51])));
}

#[test]
fn an_item_has_the_suppression_and_the_rolled_back_flag_of_its_steps() {
    let mut steps = pair(8.0);
    for step in &mut steps {
        step.tail_flags = Some(tail(true, false));
    }
    for (suppressed, rolled_back, expected) in [
        (true, false, true),
        (false, false, false),
        (true, true, false),
    ] {
        let item = Item::of(
            (STREAM, ITEM),
            Some(&tail(suppressed, rolled_back)),
            steps.iter().collect(),
        );
        assert_eq!(item.is_some(), expected, "{suppressed} {rolled_back}");
    }
}

/// A configuration cell can suppress one step alone, so its steps stay
/// features of their own.
#[test]
fn an_item_whose_step_a_configuration_cell_names_is_no_operation() {
    use crate::test_support::configuration_table::{bool_cell, object_target, table_document};
    for (target, expected) in [("51", false), ("90", true)] {
        let mut document = document(pair(8.0), &[ITEM, 50, 51]);
        let payload = table_document(
            "1",
            &[("F", object_target(target, "DcFeature"))],
            &[("wide", "Wide", vec![("F", bool_cell(true))])],
            &["wide"],
        );
        document.records.design_configurations.push(
            DesignConfiguration::try_new(
                "Table.dsgcfg".to_owned(),
                DesignConfigurationKind::Table,
                payload.as_object().unwrap().clone(),
            )
            .unwrap(),
        );
        assert_eq!(
            super::configured(&document.records),
            BTreeSet::from([(String::new(), target.parse().unwrap())])
        );
        assert_eq!(grouped(&document), expected);
    }
}
