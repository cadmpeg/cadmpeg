//! Where the sketch owners that no timeline item lists take their place.

use super::super::timeline;
use super::super::{group_id, hold, listed, project, Listed, Sketches};
use super::*;

const FIRST: &str = "f3d:model:feature#extrude:1";
const SECOND: &str = "f3d:model:feature#extrude:2";
const HISTORY: &str = "history-a";

fn tail(state: i64, history: Option<&'static str>) -> Tail<'static> {
    Tail {
        state: Some(state),
        previous: Some(state - 1),
        flags: None,
        history,
        linked: &[],
    }
}

/// A timeline of two items, whose tails store the states 10 and 20 of one
/// history, and the tails of those items and of the owner `owner`.
fn two_items(owner: Option<Tail<'static>>) -> (timeline::Projected, Tails<'static>) {
    let mut projected = timeline::Projected::default();
    projected.containers.push(Container::Ordered {
        name: None,
        id: ContainerId::mint("f3d:design:container#timeline").unwrap(),
        kind: OrderedKind::Timeline,
        members: [FIRST, SECOND]
            .into_iter()
            .map(|id| Member::Feature(FeatureId::mint(id).unwrap()))
            .collect(),
        folders: Vec::new(),
        rollback: None,
        placement: None,
    });
    let mut tails = Tails::new();
    for (record, id, state) in [(1, FIRST, 10), (2, SECOND, 20)] {
        projected
            .items
            .insert(FeatureId::mint(id).unwrap(), (STREAM.to_owned(), record));
        projected.features.push(unresolved_sketch(id));
        tails.insert((STREAM, record), tail(state, Some(HISTORY)));
    }
    tails.extend(owner.map(|owner| ((STREAM, 20), owner)));
    (projected, tails)
}

fn held(tail: Option<Tail<'static>>) -> (Vec<String>, Vec<LossNote>) {
    let (mut projected, tails) = two_items(tail);
    let mut losses = Vec::new();
    crate::test_support::with_decode_context(|ctx| {
        hold(
            ctx,
            "",
            vec![unresolved_sketch(OWNER)],
            &[sketch_feature()],
            (&tails, &Listed::new()),
            &mut projected,
            &mut losses,
        )
    })
    .unwrap();
    let Container::Ordered { members, .. } = &projected.containers[0] else {
        panic!("expected timeline")
    };
    let order = members
        .iter()
        .map(|member| match member {
            Member::Feature(id) => id.as_str().to_owned(),
            Member::Container(id) => id.as_str().to_owned(),
        })
        .collect();
    (order, losses)
}

#[test]
fn a_sketch_whose_owner_has_no_timeline_item_is_owned_by_its_feature_or_a_minted_one() {
    let mut model = model();
    let mut loose = model.planar[0].clone();
    loose.id = SketchId::mint("f3d:model:sketch#21").unwrap();
    loose.name = Some("Loose".to_owned());
    model.planar.push(loose);

    let stored = [sketch_feature()];
    let outside = super::super::outside(&model, &stored, &BTreeSet::new(), &BTreeSet::new());
    let owners = outside.get("").unwrap();
    let [owned, minted] = owners.as_slice() else {
        panic!("two owners: {owners:#?}");
    };
    assert_eq!(owned.id.as_str(), OWNER);
    assert_eq!(
        owned.definition.operation,
        FeatureOperation::Sketch(SketchId::mint(SKETCH).unwrap())
    );
    assert!(minted.id.as_str().starts_with("f3d:design:sketch-owner#"));
    assert_eq!(minted.name.as_deref(), Some("Loose"));
    assert_eq!(
        minted.definition.operation,
        FeatureOperation::Sketch(SketchId::mint("f3d:model:sketch#21").unwrap())
    );

    let timeline = BTreeSet::from([FeatureId::mint(OWNER).unwrap()]);
    let outside = super::super::outside(&model, &stored, &timeline, &BTreeSet::new());
    let [minted] = outside.get("").unwrap().as_slice() else {
        panic!("one owner: {outside:#?}");
    };
    assert_eq!(minted.name.as_deref(), Some("Loose"));
}

#[test]
fn the_group_and_a_minted_owner_of_an_archive_member_take_the_member_key() {
    assert_eq!(group_id("").as_str(), "f3d:design:container#sketches");
    assert_eq!(
        group_id("member.f3d@").as_str(),
        "f3d:member.f3d@design:container#sketches"
    );

    let mut model = model();
    model.planar[0].id = SketchId::mint("f3d:member.f3d@model:sketch#21").unwrap();
    let outside = super::super::outside(&model, &[], &BTreeSet::new(), &BTreeSet::new());
    let [minted] = outside.values().flatten().collect::<Vec<_>>()[..] else {
        panic!("one owner: {outside:#?}");
    };
    assert!(minted
        .id
        .as_str()
        .starts_with("f3d:member.f3d@design:sketch-owner#"));
}

#[test]
fn unlisted_owners_join_the_first_timeline_or_stay_in_a_root_group() {
    const GROUP: &str = "f3d:design:container#sketches";
    let hold = |into: &mut timeline::Projected| {
        crate::test_support::with_decode_context(|ctx| {
            hold(
                ctx,
                "",
                vec![unresolved_sketch(OWNER)],
                &[],
                (&Tails::new(), &Listed::new()),
                into,
                &mut Vec::new(),
            )
        })
        .unwrap();
    };
    let group = |into: &timeline::Projected| {
        into.containers
            .iter()
            .find_map(|container| match container {
                Container::Unordered {
                    id, kind, members, ..
                } if id.as_str() == GROUP => Some((*kind, members.clone())),
                _ => None,
            })
    };
    let owner = Member::Feature(FeatureId::mint(OWNER).unwrap());

    let mut alone = timeline::Projected::default();
    hold(&mut alone);
    assert_eq!(
        group(&alone),
        Some((UnorderedKind::Group, BTreeSet::from([owner.clone()])))
    );
    assert_eq!(alone.features.len(), 1);

    let mut beside = timeline::Projected::default();
    beside.containers.push(Container::Ordered {
        name: None,
        id: ContainerId::mint("f3d:design:container#timeline").unwrap(),
        kind: OrderedKind::Timeline,
        members: Vec::new(),
        folders: Vec::new(),
        rollback: None,
        placement: None,
    });
    hold(&mut beside);
    assert_eq!(group(&beside), None);
    assert_eq!(beside.containers.len(), 1);
    let Container::Ordered { id, members, .. } = &beside.containers[0] else {
        panic!("timeline")
    };
    assert_eq!(members, &[owner]);
    assert_eq!(beside.roots(), vec![id.clone()]);
}

#[test]
fn an_unlisted_owner_takes_its_place_from_the_state_its_scope_tail_stores() {
    let (order, losses) = held(Some(tail(15, Some(HISTORY))));
    assert_eq!(order, [FIRST, OWNER, SECOND]);
    assert!(losses.is_empty(), "{losses:#?}");

    let (order, losses) = held(Some(tail(5, Some(HISTORY))));
    assert_eq!(order, [OWNER, FIRST, SECOND]);
    assert!(losses.is_empty(), "{losses:#?}");

    let (order, losses) = held(Some(tail(25, Some(HISTORY))));
    assert_eq!(order, [FIRST, SECOND, OWNER]);
    assert!(losses.is_empty(), "{losses:#?}");
}

#[test]
fn a_synthesized_owner_beside_timeline_items_is_a_member_of_the_timeline_not_a_nested_group() {
    let (mut projected, tails) = two_items(None);
    let mut losses = Vec::new();
    crate::test_support::with_decode_context(|ctx| {
        hold(
            ctx,
            "",
            vec![unresolved_sketch(OWNER)],
            &[],
            (&tails, &Listed::new()),
            &mut projected,
            &mut losses,
        )
    })
    .unwrap();
    let [Container::Ordered { id, members, .. }] = projected.containers.as_slice() else {
        panic!("one ordered container: {:#?}", projected.containers);
    };
    assert_eq!(
        members,
        &[OWNER, FIRST, SECOND].map(|id| Member::Feature(FeatureId::mint(id).unwrap()))
    );
    assert_eq!(projected.roots(), vec![id.clone()]);
    assert!(projected.features.iter().any(|f| f.id.as_str() == OWNER));
    assert_eq!(losses.len(), 1, "{losses:#?}");
}

#[test]
fn an_unlisted_owner_whose_tail_names_no_listed_state_takes_the_first_place_with_a_loss() {
    for owner in [
        None,
        Some(tail(15, Some("history-b"))),
        Some(tail(15, None)),
    ] {
        let (order, losses) = held(owner);
        assert_eq!(order, [OWNER, FIRST, SECOND]);
        let [loss] = losses.as_slice() else {
            panic!("one loss: {losses:#?}");
        };
        assert_eq!(loss.code, F3dLossCode::HistorySketchOwnerAssumed.kind());
        assert!(loss.message.contains(OWNER), "{loss:#?}");
    }
}

#[test]
fn an_unlisted_sketch_owner_precedes_an_extrude_profile_pick() {
    use cadmpeg_ir::design::ops::swept::Extrude;
    use cadmpeg_ir::design::options::SolidOutput;
    use cadmpeg_ir::design::selection::{Members, PickTarget, Picked, Picks, Selection};

    let model = model();
    let consumer = FeatureId::mint("f3d:model:feature#extrude").unwrap();
    let mut projected = timeline::Projected::default();
    let timeline = ContainerId::mint("f3d:design:container#profile-test").unwrap();
    projected.containers.push(Container::Ordered {
        name: None,
        id: timeline.clone(),
        kind: OrderedKind::Timeline,
        members: vec![Member::Feature(consumer.clone())],
        folders: Vec::new(),
        rollback: None,
        placement: None,
    });
    let mut feature = unresolved_sketch(consumer.as_str());
    feature.definition.operation = FeatureOperation::Extrude(Box::new(Extrude {
        profile: Selection {
            at: Anchor::Input,
            picks: Picks::Named(
                Members::new(vec![Picked {
                    target: PickTarget::Sketch(SketchId::mint(SKETCH).unwrap()),
                    context: None,
                    native: None,
                    domain: None,
                    witness: None,
                    resolved: None,
                    resolution: None,
                }])
                .unwrap(),
            ),
            native: None,
        },
        loops: None,
        direction: None,
        origin: None,
        span: None,
        draft: None,
        fit: None,
        outside: None,
        sheet_cut: None,
        output: SolidOutput {
            body: None,
            boolean: None,
        },
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
    }));
    projected.features.push(feature);
    crate::test_support::with_decode_context(|ctx| {
        hold(
            ctx,
            "",
            vec![unresolved_sketch(OWNER)],
            &[],
            (&Tails::new(), &Listed::new()),
            &mut projected,
            &mut Vec::new(),
        )
    })
    .unwrap();
    let mut sketches = Sketches::default();
    project(
        &scope(&model, &BTreeSet::new(), &[]),
        &mut projected.features,
        &mut sketches,
        &mut Vec::new(),
    )
    .unwrap();
    let mut ir = cadmpeg_ir::CadIr::empty();
    ir.design.features = projected.features;
    ir.design.containers = projected.containers;
    ir.design.sketches = sketches.records;
    ir.design.sketch_entities = sketches.entities;
    ir.design
        .scopes
        .push(cadmpeg_ir::design::scope::DesignScope {
            definition: ROOT.clone(),
            roots: vec![timeline],
            active_configuration: None,
            active_arrangements: BTreeSet::new(),
            occurrences: BTreeMap::new(),
            current: Vec::new(),
            unproduced: BTreeSet::new(),
            unstated: None,
        });
    let mut unordered = ir.clone();
    let Container::Ordered { members, .. } = &mut unordered.design.containers[0] else {
        panic!("expected timeline")
    };
    let owner = members.remove(0);
    let group = ContainerId::mint("f3d:design:container#unlisted-test").unwrap();
    unordered.design.containers.push(Container::Unordered {
        name: None,
        id: group.clone(),
        kind: UnorderedKind::Group,
        members: BTreeSet::from([owner]),
    });
    unordered.design.scopes[0].roots.push(group);
    let findings_of = |ir: &cadmpeg_ir::CadIr| {
        cadmpeg_ir::validate::validate_neutral(ir)
            .unwrap()
            .findings
            .iter()
            .filter(|finding| finding.rule.as_str() == "design.pick-names-feature-does-not-depend")
            .count()
    };
    assert_eq!(findings_of(&unordered), 1);
    assert_eq!(findings_of(&ir), 0);
}

/// The order of the timeline of [`two_items`] after it takes the owner of the
/// sketch, whose scope stores no tail, and the losses, where the item at the
/// record `item` lists the sketch.
fn listed_by(item: u64) -> (Vec<String>, usize) {
    let (mut projected, tails) = two_items(None);
    let mut owner = unresolved_sketch(OWNER);
    owner.definition.operation = FeatureOperation::Sketch(SketchId::mint(SKETCH).unwrap());
    let mut losses = Vec::new();
    crate::test_support::with_decode_context(|ctx| {
        hold(
            ctx,
            "",
            vec![owner],
            &[sketch_feature()],
            (&tails, &Listed::from([(SKETCH.to_owned(), (STREAM, item))])),
            &mut projected,
            &mut losses,
        )
    })
    .unwrap();
    let Container::Ordered { members, .. } = &projected.containers[0] else {
        panic!("expected timeline")
    };
    let order = members
        .iter()
        .map(|member| match member {
            Member::Feature(id) => id.as_str().to_owned(),
            Member::Container(id) => id.as_str().to_owned(),
        })
        .collect();
    (order, losses.len())
}

#[test]
fn a_sketch_without_a_state_lies_before_the_item_whose_result_owner_lists_it() {
    let order = |ids: [&str; 3]| ids.map(str::to_owned).to_vec();
    assert_eq!(listed_by(2), (order([FIRST, OWNER, SECOND]), 0));
    assert_eq!(listed_by(1), (order([OWNER, FIRST, SECOND]), 0));
    // No item of the timeline has this record.
    assert_eq!(listed_by(9), (order([OWNER, FIRST, SECOND]), 1));
}

#[test]
fn the_sketch_of_a_placement_is_listed_by_the_result_owner_of_its_container() {
    use crate::records::references::DesignClassTag;
    use crate::records::sketch_placement::DesignSketchPlacement;
    let placement = DesignSketchPlacement {
        frame: crate::records::sketch_placement::DesignSketchFrame::new(
            0,
            crate::records::sketch_placement::DesignSketchFrameForm::ScopeCompact,
        )
        .unwrap(),
        id: format!("{STREAM}:sketch-placement#0"),
        scope_record_index: Some(20),
        entity_id: crate::records::identity::DesignEntityId::try_from("Sketch_33".to_owned())
            .unwrap(),
        visibility: None,
        display_name: None,
        class_tag: DesignClassTag::try_from("000".to_owned()).unwrap(),
        record_index: 20,
        paired_class_tag: DesignClassTag::try_from("001".to_owned()).unwrap(),
    };
    let mut scope = work_point();
    let planar = crate::record_ids::neutral_sketch_id(&placement).to_string();
    let spatial = crate::record_ids::neutral_spatial_sketch_id(&placement).to_string();
    let placements = [placement];
    assert!(listed(std::slice::from_ref(&scope), &placements).is_empty());
    scope.result_sketches = vec![33];
    assert_eq!(
        listed(std::slice::from_ref(&scope), &placements),
        Listed::from([(planar, (STREAM, 21)), (spatial, (STREAM, 21))])
    );
    scope.result_sketches = vec![34];
    assert!(listed(std::slice::from_ref(&scope), &placements).is_empty());
}

#[test]
fn the_feature_that_holds_a_sketch_is_found_by_the_entity_of_the_sketch() {
    use super::super::owners;
    let placement = crate::test_support::region_selection::sketch_placement();
    let planar = crate::record_ids::neutral_sketch_id(&placement);
    let spatial = crate::record_ids::neutral_spatial_sketch_id(&placement);
    let placements = [placement];
    let stream = crate::ids::native_stream(&placements[0].id).unwrap();
    let holder = |operation| bare_feature(FeatureId::mint(FIRST).unwrap(), operation);
    let of_first = |stored: &[Stored<'_>], feature: Feature| {
        owners(&placements, stored, std::iter::once(&feature))
            == HashMap::from([((stream, 42), &feature.id)])
    };
    assert!(of_first(
        &[],
        holder(FeatureOperation::Sketch(planar.clone()))
    ));
    assert!(of_first(
        &[],
        holder(FeatureOperation::SpatialSketch(spatial.clone()))
    ));
    // A listed Sketch feature takes its sketch as its operation later.
    let listed = Stored {
        id: FeatureId::mint(FIRST).unwrap(),
        sketch: Some((planar, spatial)),
        ..sketch_feature()
    };
    assert!(of_first(&[listed], unresolved_sketch(FIRST)));
    assert!(!of_first(&[sketch_feature()], unresolved_sketch(FIRST)));
}
