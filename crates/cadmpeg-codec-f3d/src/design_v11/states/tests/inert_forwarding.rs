// SPDX-License-Identifier: Apache-2.0
//! Forwarding stored states across non-stateless inert timeline items.

use super::*;
use cadmpeg_ir::design::feature::TimelineMarker;
use cadmpeg_ir::design::ops::dressup::Decal;
use cadmpeg_ir::design::selection::{Anchor, Picks, Selection};

fn native_inert(kind: &str, marker: Option<TimelineMarker>) -> FeatureOperation {
    FeatureOperation::Native {
        kind: CodecName::new(&cadmpeg_ir::codec_id!("f3d"), kind).expect("a codec name"),
        marker,
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
    }
}

fn set_op(design: &mut Design, name: &str, operation: FeatureOperation) {
    let target = feature_id(name);
    design
        .ir
        .design
        .features
        .iter_mut()
        .find(|feature| feature.id == target)
        .expect("feature")
        .definition
        .operation = operation;
}

fn two_state_fixture() -> (Vec<Stored>, Vec<Result<HistoryRead, String>>) {
    let stored = vec![Stored {
        name: "BREP.x",
        states: &[1, 2],
    }];
    let reads = vec![Ok(read(
        2,
        points(vec![point("p", 2.0)]),
        vec![(want(1, &[]), Ok(records(points(vec![point("p", 1.0)]))))],
    ))];
    (stored, reads)
}

#[test]
fn rigid_group_before_current_feature_forwards_preceding_state_and_native_ref() {
    let design = design(&["a", "group", "b"], "b", Vec::new());
    let (stored, reads) = two_state_fixture();
    let outcome = run(
        &design,
        vec![bound(0, 1, None), Kind::NoState, bound(0, 2, Some(1))],
        &stored,
        &reads,
        &[Consumed::default()],
        &no_fidelity(),
    );
    assert!(outcome.losses.is_empty(), "{:#?}", outcome.losses);
    let [group, a] = outcome.evaluations.as_slice() else {
        panic!("expected group and a: {:#?}", outcome.evaluations);
    };
    assert_eq!(group.of, after("group"));
    assert_eq!(a.of, after("a"));
    assert_eq!(
        content(group).0,
        &StateBase::Current(design.scope.at.clone())
    );
    assert_eq!(content(group).1.records.points.len(), 1);
    assert_eq!(content(a).0, &StateBase::Evaluation(group.id.clone()));
    assert!(content(a).1.records.points.is_empty());
    assert!(content(a).1.removed.is_empty());
    assert!(group.native_ref.is_none());
    assert!(a.native_ref.is_some());
}

#[test]
fn rigid_group_between_non_current_features_forwards_through_chain() {
    let stored = vec![Stored {
        name: "BREP.x",
        states: &[1, 2, 3],
    }];
    let reads = vec![Ok(read(
        3,
        points(vec![point("p", 3.0)]),
        vec![
            (want(2, &[]), Ok(records(points(vec![point("p", 2.0)])))),
            (want(1, &[]), Ok(records(points(vec![point("p", 1.0)])))),
        ],
    ))];
    let design = design(&["a", "group", "b", "c"], "c", Vec::new());
    let outcome = run(
        &design,
        vec![
            bound(0, 1, None),
            Kind::NoState,
            bound(0, 2, Some(1)),
            bound(0, 3, Some(2)),
        ],
        &stored,
        &reads,
        &[Consumed::default()],
        &no_fidelity(),
    );
    assert!(outcome.losses.is_empty(), "{:#?}", outcome.losses);
    let [b, group, a] = outcome.evaluations.as_slice() else {
        panic!("expected b, group, and a: {:#?}", outcome.evaluations);
    };
    assert_eq!(
        [&b.of, &group.of, &a.of],
        [&after("b"), &after("group"), &after("a")]
    );
    assert_eq!(content(b).0, &StateBase::Current(design.scope.at.clone()));
    assert_eq!(content(group).0, &StateBase::Evaluation(b.id.clone()));
    assert_eq!(content(group).1.records.points.len(), 1);
    assert_eq!(content(a).0, &StateBase::Evaluation(group.id.clone()));
    assert!(content(a).1.records.points.is_empty());
    assert!(group.native_ref.is_none());
    assert!(a.native_ref.is_some());
}

#[test]
fn consecutive_ground_canvas_motion_link_forward_in_descending_order() {
    let mut design = design(&["a", "g", "c", "m", "b"], "b", Vec::new());
    set_op(
        &mut design,
        "g",
        native_inert("Ground", Some(TimelineMarker::Grounding)),
    );
    set_op(
        &mut design,
        "c",
        native_inert("Canvas", Some(TimelineMarker::ReferenceImage)),
    );
    set_op(&mut design, "m", native_inert("MotionLink", None));
    let (stored, reads) = two_state_fixture();
    let outcome = run(
        &design,
        vec![
            bound(0, 1, None),
            Kind::NoState,
            Kind::NoState,
            Kind::NoState,
            bound(0, 2, Some(1)),
        ],
        &stored,
        &reads,
        &[Consumed::default()],
        &no_fidelity(),
    );
    assert!(outcome.losses.is_empty(), "{:#?}", outcome.losses);
    let [m, c, g, a] = outcome.evaluations.as_slice() else {
        panic!("expected m, c, g, and a: {:#?}", outcome.evaluations);
    };
    assert_eq!(
        [&m.of, &c.of, &g.of, &a.of],
        [&after("m"), &after("c"), &after("g"), &after("a")]
    );
    assert_eq!(content(m).0, &StateBase::Current(design.scope.at.clone()));
    assert_eq!(content(m).1.records.points.len(), 1);
    assert_eq!(content(c).0, &StateBase::Evaluation(m.id.clone()));
    assert!(content(c).1.records.points.is_empty());
    assert_eq!(content(g).0, &StateBase::Evaluation(c.id.clone()));
    assert!(content(g).1.records.points.is_empty());
    assert_eq!(content(a).0, &StateBase::Evaluation(g.id.clone()));
    assert!(content(a).1.records.points.is_empty());
    assert!(m.native_ref.is_none() && c.native_ref.is_none() && g.native_ref.is_none());
    assert!(a.native_ref.is_some());
}

#[test]
fn suppressed_decal_and_leading_inert_items_emit_no_evaluation() {
    let mut design = design(
        &["group_lead", "a", "group_sup", "decal", "b"],
        "b",
        Vec::new(),
    );
    design
        .ir
        .design
        .features
        .iter_mut()
        .find(|feature| feature.id == feature_id("group_sup"))
        .unwrap()
        .suppressed = Some(cadmpeg_ir::design::dimension::Dimension::Literal(true));
    set_op(
        &mut design,
        "decal",
        FeatureOperation::Decal(Box::new(Decal {
            image: cadmpeg_ir::assets::AssetId::mint("f3d:model:asset#image").expect("asset id"),
            faces: Selection {
                at: Anchor::Input,
                picks: Picks::Unread,
                native: None,
            },
            chain_faces: None,
            opacity: None,
            placement: None,
            native_options: BTreeMap::new(),
            source_settings: BTreeMap::new(),
        })),
    );
    let (stored, reads) = two_state_fixture();
    let outcome = run(
        &design,
        vec![
            Kind::NoState,
            bound(0, 1, None),
            Kind::NoState,
            Kind::NoState,
            bound(0, 2, Some(1)),
        ],
        &stored,
        &reads,
        &[Consumed::default()],
        &no_fidelity(),
    );
    assert!(outcome.losses.is_empty(), "{:#?}", outcome.losses);
    let [a] = outcome.evaluations.as_slice() else {
        panic!("expected only a: {:#?}", outcome.evaluations);
    };
    assert_eq!(a.of, after("a"));
    assert_eq!(content(a).0, &StateBase::Current(design.scope.at.clone()));
}

#[test]
fn trailing_current_and_unresolved_inert_items_emit_no_evaluation() {
    let design = design(
        &["a", "group_bad", "b", "group_end"],
        "group_end",
        Vec::new(),
    );
    let (stored, reads) = two_state_fixture();
    let outcome = run(
        &design,
        vec![
            bound(0, 1, None),
            Kind::Unresolved("its timeline item lies in another document".to_owned()),
            bound(0, 2, Some(1)),
            Kind::NoState,
        ],
        &stored,
        &reads,
        &[Consumed::default()],
        &no_fidelity(),
    );
    assert!(outcome.losses.is_empty(), "{:#?}", outcome.losses);
    let [b, a] = outcome.evaluations.as_slice() else {
        panic!("expected only b and a: {:#?}", outcome.evaluations);
    };
    assert_eq!([&b.of, &a.of], [&after("b"), &after("a")]);
}

#[test]
fn coordinate_system_forwards_only_the_preceding_stored_state() {
    let mut design = design(&["a", "frame", "b"], "b", Vec::new());
    set_op(&mut design, "frame", native_inert("CoordinateSystem", None));
    let (stored, reads) = two_state_fixture();
    let outcome = run(
        &design,
        vec![bound(0, 1, None), Kind::NoState, bound(0, 2, Some(1))],
        &stored,
        &reads,
        &[Consumed::default()],
        &no_fidelity(),
    );
    assert!(outcome.losses.is_empty(), "{:#?}", outcome.losses);
    let [frame, a] = outcome.evaluations.as_slice() else {
        panic!("expected frame and a: {:#?}", outcome.evaluations);
    };
    assert_eq!(frame.of, after("frame"));
    assert_eq!(content(frame).1.records.points, vec![point("p", 1.0)]);
    assert_eq!(content(a).0, &StateBase::Evaluation(frame.id.clone()));
    assert!(content(a).1.records.points.is_empty());
    assert!(content(a).1.removed.is_empty());
    assert!(frame.native_ref.is_none());
}

#[test]
fn coordinate_system_bound_to_the_preceding_state_keeps_its_evaluation() {
    let mut design = design(&["a", "frame", "b"], "b", Vec::new());
    set_op(&mut design, "frame", native_inert("CoordinateSystem", None));
    let (stored, reads) = two_state_fixture();
    let outcome = run(
        &design,
        vec![
            bound(0, 1, None),
            bound(0, 1, Some(1)),
            bound(0, 2, Some(1)),
        ],
        &stored,
        &reads,
        &[Consumed::default()],
        &no_fidelity(),
    );
    assert!(outcome.losses.is_empty(), "{:#?}", outcome.losses);
    let [frame, a] = outcome.evaluations.as_slice() else {
        panic!("expected frame and a: {:#?}", outcome.evaluations);
    };
    assert_eq!([&frame.of, &a.of], [&after("frame"), &after("a")]);
    assert_eq!(content(frame).1.records.points, vec![point("p", 1.0)]);
    assert_eq!(content(a).0, &StateBase::Evaluation(frame.id.clone()));
    assert!(content(a).1.records.points.is_empty());
    assert!(frame.native_ref.is_some());
}

#[test]
fn coordinate_system_bound_to_a_distinct_state_keeps_the_delta_of_that_state() {
    let stored = vec![Stored {
        name: "BREP.x",
        states: &[1, 2, 3],
    }];
    let reads = vec![Ok(read(
        3,
        points(vec![point("p", 3.0)]),
        vec![
            (want(2, &[]), Ok(records(points(vec![point("p", 2.0)])))),
            (want(1, &[]), Ok(records(points(vec![point("p", 1.0)])))),
        ],
    ))];
    let mut design = design(&["a", "frame", "b"], "b", Vec::new());
    set_op(&mut design, "frame", native_inert("CoordinateSystem", None));
    let outcome = run(
        &design,
        vec![
            bound(0, 1, None),
            bound(0, 2, Some(1)),
            bound(0, 3, Some(2)),
        ],
        &stored,
        &reads,
        &[Consumed::default()],
        &no_fidelity(),
    );
    assert!(outcome.losses.is_empty(), "{:#?}", outcome.losses);
    let [frame, a] = outcome.evaluations.as_slice() else {
        panic!("expected frame and a: {:#?}", outcome.evaluations);
    };
    assert_eq!([&frame.of, &a.of], [&after("frame"), &after("a")]);
    assert_eq!(content(frame).1.records.points, vec![point("p", 2.0)]);
    assert_eq!(content(a).1.records.points, vec![point("p", 1.0)]);
    assert!(frame.native_ref.is_some() && a.native_ref.is_some());
}
