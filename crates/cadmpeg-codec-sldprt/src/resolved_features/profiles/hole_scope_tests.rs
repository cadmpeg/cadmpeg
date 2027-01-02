use super::ExactProfiles;
use crate::carchive::reader::{WalkedEntity, WalkedFaceHop};
use crate::test_support::carchive::{stop_walk, walk_of};

/// The number of the feature that makes the face that names `body`.
fn producer(body: &WalkedEntity) -> u32 {
    match body {
        WalkedEntity::Body(Some(list)) => list[1],
        WalkedEntity::BodyBy(hop) => hop.fid,
        other => panic!("a body, got {other:?}"),
    }
}

/// A body by a face of the feature `producer` that has no list.
fn unlisted(producer: u32) -> WalkedEntity {
    WalkedEntity::BodyBy(Box::new(WalkedFaceHop {
        class: "moDerivedSurfIdRep_c".to_owned(),
        fid: producer,
        ts: 7,
        own: Vec::new(),
        wraps: None,
    }))
}

fn reference(start: usize, fid: u32) -> crate::carchive::reader::WalkedFaceReference {
    crate::carchive::reader::WalkedFaceReference {
        start,
        end: start + 40,
        marker: start + 20,
        hops: vec![crate::carchive::reader::WalkedFaceHop {
            class: "moEndFaceSurfIdRep_c".to_owned(),
            fid,
            ts: 3,
            own: vec![0; 8],
            wraps: None,
        }],
    }
}

#[test]
fn a_span_gives_the_one_face_of_this_part_that_its_references_name() {
    let mut exact = ExactProfiles::default();
    let refs = vec![
        reference(10, 5),
        reference(60, 5),
        reference(200, 6),
        reference(400, 7),
    ];
    walk_of(&mut exact, "lane").face_refs = refs;
    let place = |at, own, instance: &str| crate::carchive::reader::WalkedContext {
        at,
        own,
        path: std::sync::Arc::new(crate::carchive::reader::ComponentPath {
            assembly: "Rig.SLDASM".to_owned(),
            instances: vec![instance.to_owned()],
            configuration: None,
        }),
    };
    let contexts = vec![place(405, false, "Frame-1"), place(450, true, "Plate-1")];
    walk_of(&mut exact, "lane").contexts = contexts;
    let list = exact.sole_face("lane", &(0..100)).expect("one face");
    assert_eq!(list[1..3], [5, 3]);
    assert_eq!(exact.sole_face("lane", &(0..300)), None);
    assert_eq!(exact.sole_face("lane", &(100..180)), None);
    assert_eq!(exact.sole_face("lane", &(390..500)), None);
    let foreign = exact
        .sole_foreign_face("lane", &(390..500))
        .expect("one face");
    assert_eq!(foreign.list[1..3], [7, 3]);
    let foreign = foreign.foreign.expect("a place");
    assert_eq!(foreign.target.expect("a target").instances, ["Frame-1"]);
    assert_eq!(foreign.own.expect("the part").instances, ["Plate-1"]);
    assert_eq!(exact.sole_foreign_face("lane", &(0..100)), None);

    stop_walk(&mut exact, "lane", 480);
    assert!(exact.sole_face("lane", &(0..100)).is_some());
    assert_eq!(exact.sole_foreign_face("lane", &(390..500)), None);
    stop_walk(&mut exact, "lane", 80);
    assert_eq!(exact.sole_face("lane", &(0..100)), None);
}

#[test]
fn a_span_gives_the_first_run_of_its_bodies() {
    let body = |producer: u32| Some(WalkedEntity::Body(Some(vec![81, producer, 7, 0])));
    let mut exact = ExactProfiles::default();
    walk_of(&mut exact, "lane").entities = vec![
        (20, Some(WalkedEntity::Face(vec![81, 1, 7, 0]))),
        (25, None),
        (30, body(5)),
        (40, body(6)),
        (45, body(5)),
        (50, Some(WalkedEntity::Datum(3))),
        (60, body(8)),
        (120, body(9)),
        (130, Some(WalkedEntity::Body(None))),
        (210, body(3)),
        (220, Some(unlisted(4))),
    ];
    let producers = |span: std::ops::Range<usize>| {
        let bodies = exact.bodies("lane", &span)?;
        Some(bodies.into_iter().map(producer).collect::<Vec<_>>())
    };
    assert_eq!(producers(10..100), Some(vec![5, 6]));
    assert_eq!(producers(50..100), Some(vec![8]));
    // A face without a list names its body by its feature.
    assert_eq!(producers(200..300), Some(vec![3, 4]));
    assert_eq!(producers(10..29), None);
    assert_eq!(producers(100..200), None);

    stop_walk(&mut exact, "lane", 48);
    assert!(exact.bodies("lane", &(10..100)).is_none());
    stop_walk(&mut exact, "lane", 100);
    assert_eq!(
        exact.bodies("lane", &(10..100)).map(|run| run.len()),
        Some(2)
    );
}

#[test]
fn a_walk_that_stops_inside_a_span_states_no_list_and_no_one_value_of_it() {
    let mut exact = ExactProfiles::default();
    let walk = walk_of(&mut exact, "lane");
    walk.edge_radii = vec![crate::carchive::reader::WalkedRadius {
        at: 10,
        form: crate::carchive::reader::RadiusForm::Edge,
        name: "D1".to_owned(),
        edge: None,
    }];
    walk.reference_lists = vec![crate::carchive::references::ReferenceList {
        at: 10,
        items: None,
    }];
    walk.point_references = vec![crate::carchive::reader::WalkedPoint {
        end: 20,
        place: crate::carchive::reader::PointPlace::EdgeCenter,
        entity: None,
    }];
    walk.thin_walls = vec![(10, 1)];
    walk.combine_words = vec![(10, 2)];
    let span = 0..100;
    stop_walk(&mut exact, "lane", 100);
    assert_eq!(exact.edge_radii("lane", &span).len(), 1);
    assert_eq!(exact.reference_lists("lane", &span).len(), 1);
    assert!(exact.point_reference("lane", &span).is_some());
    assert_eq!(exact.thin_wall("lane", &span), Some(1));
    assert_eq!(exact.combine_word("lane", &span), Some(2));
    stop_walk(&mut exact, "lane", 50);
    assert!(exact.edge_radii("lane", &span).is_empty());
    assert!(exact.reference_lists("lane", &span).is_empty());
    assert_eq!(exact.point_reference("lane", &span), None);
    assert_eq!(exact.thin_wall("lane", &span), None);
    assert_eq!(exact.combine_word("lane", &span), None);
}
