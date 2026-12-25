use super::ExactProfiles;

#[test]
fn a_hole_scope_requires_one_walked_record_for_the_object() {
    let mut exact = ExactProfiles::default();
    exact.insert_hole_scopes(
        "lane",
        vec![(7, vec![103, 107]), (9, vec![1]), (9, vec![2])],
    );

    assert_eq!(exact.hole_scope("lane", 7), Some([103, 107].as_slice()));
    assert_eq!(exact.hole_scope("lane", 8), None);
    assert_eq!(exact.hole_scope("lane", 9), None);
    assert_eq!(exact.hole_scope("other", 7), None);
}

#[test]
fn a_span_gives_the_sketch_lines_whose_references_start_in_it() {
    let line = |at| crate::carchive::reader::WalkedLine {
        at,
        sketch: 8,
        slot: 2,
        held: crate::axis_tail::AxisTail::of([0.01, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0]),
    };
    let mut exact = ExactProfiles::default();
    exact.insert_lines("lane", vec![line(10), line(40), line(90)]);

    assert_eq!(exact.lines("lane", &(10..90)), [line(10), line(40)]);
    assert!(exact.lines("lane", &(11..40)).is_empty());
    assert!(exact.lines("other", &(0..100)).is_empty());

    // A walk that stopped before the end of the span can lack lines of it.
    let stop = crate::carchive::WalkStop { at: 50, counter: 1 };
    exact.insert_walk_stop("lane", Some(stop));
    assert!(exact.lines("lane", &(10..90)).is_empty());
    assert_eq!(exact.lines("lane", &(10..50)), [line(10), line(40)]);
}

/// A hole scope names its bodies by the components of its list. A list with a
/// component that names no body gives none, and so do two holes of one number.
#[test]
fn a_hole_scope_gives_the_bodies_of_its_list() {
    use crate::carchive::reader::WalkedEntity;

    let body = |producer: u32| Some(WalkedEntity::Body(Some(vec![81, producer, 7, 0])));
    let mut exact = ExactProfiles::default();
    exact.insert_entities(
        "lane",
        vec![(20, body(4)), (30, body(5)), (40, body(6)), (50, None)],
    );
    exact.insert_hole_targets(
        "lane",
        vec![(7, 25, 2), (8, 35, 2), (9, 25, 1), (9, 35, 1), (10, 45, 3)],
    );
    let producers = |hole| {
        let bodies = exact.hole_target("lane", hole)?;
        Some(bodies.iter().map(|list| list[1]).collect::<Vec<_>>())
    };
    assert_eq!(producers(7), Some(vec![5, 6]));
    for hole in [8, 9, 10, 11] {
        assert_eq!(producers(hole), None);
    }
}

/// A face reference that starts at `start` and whose first hop has the producer `fid`.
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
    let (planes, tags) = (
        std::collections::HashMap::new(),
        std::collections::HashMap::new(),
    );
    exact.insert_face_details("lane", refs, planes, tags);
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
    exact.insert_contexts("lane", contexts);
    let list = exact.sole_face("lane", &(0..100)).expect("one face");
    assert_eq!(list[1..3], [5, 3]);
    // Two faces, no face, and the face of another part.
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
    // A face of this part has no place.
    assert_eq!(exact.sole_foreign_face("lane", &(0..100)), None);
}

/// The bodies of a feature are the first run of body components in its object, each once.
#[test]
fn a_span_gives_the_first_run_of_its_bodies() {
    use crate::carchive::reader::WalkedEntity;

    let body = |producer: u32| Some(WalkedEntity::Body(Some(vec![81, producer, 7, 0])));
    let mut exact = ExactProfiles::default();
    exact.insert_entities(
        "lane",
        vec![
            (20, Some(WalkedEntity::Face(vec![81, 1, 7, 0]))),
            (25, None),
            (30, body(5)),
            (40, body(6)),
            (45, body(5)),
            (50, Some(WalkedEntity::Datum(3))),
            (60, body(8)),
            (120, body(9)),
            (130, Some(WalkedEntity::Body(None))),
        ],
    );
    let producers = |span: std::ops::Range<usize>| {
        let bodies = exact.bodies("lane", &span)?;
        Some(bodies.iter().map(|list| list[1]).collect::<Vec<_>>())
    };
    assert_eq!(producers(10..100), Some(vec![5, 6]));
    assert_eq!(producers(50..100), Some(vec![8]));
    // A span with no body, and one with a body that the walk does not name.
    assert_eq!(producers(10..29), None);
    assert_eq!(producers(100..200), None);

    // A walk that stopped before the end of the span can lack bodies of it.
    let stop = |at| Some(crate::carchive::WalkStop { at, counter: 1 });
    exact.insert_walk_stop("lane", stop(48));
    assert!(exact.bodies("lane", &(10..100)).is_none());
    exact.insert_walk_stop("lane", stop(100));
    assert_eq!(
        exact.bodies("lane", &(10..100)).map(|run| run.len()),
        Some(2)
    );
}

#[test]
fn a_span_gives_the_wall_type_of_its_one_thin_wall_spec() {
    let mut exact = ExactProfiles::default();
    exact.insert_thin_walls("lane", vec![(20, 1), (60, 0), (90, 2)]);
    assert_eq!(exact.thin_wall("lane", &(10..50)), Some(1));
    assert_eq!(exact.thin_wall("lane", &(50..80)), Some(0));
    assert_eq!(exact.thin_wall("lane", &(50..100)), None);
    assert_eq!(exact.thin_wall("lane", &(21..50)), None);
}

#[test]
fn a_span_gives_the_closing_word_of_its_one_combine() {
    let mut exact = ExactProfiles::default();
    exact.insert_combine_words("lane", vec![(20, 1), (60, 0)]);
    assert_eq!(exact.combine_word("lane", &(10..50)), Some(1));
    assert_eq!(exact.combine_word("lane", &(50..80)), Some(0));
    assert_eq!(exact.combine_word("lane", &(10..80)), None);
    assert_eq!(exact.combine_word("other", &(10..50)), None);
}

#[test]
fn a_macro_feature_takes_the_mesh_of_one_feature_or_holds_its_own() {
    use crate::carchive::reader::MeshSource;

    let mut exact = ExactProfiles::default();
    let sources = vec![
        (30, MeshSource::Feature(25)),
        (25, MeshSource::Held),
        (31, MeshSource::Feature(25)),
        (31, MeshSource::Feature(26)),
    ];
    exact.insert_mesh_sources("lane", sources);
    assert_eq!(exact.mesh_source("lane", 30), Some(MeshSource::Feature(25)));
    assert_eq!(exact.mesh_source("lane", 25), Some(MeshSource::Held));
    assert_eq!(exact.mesh_source("lane", 31), None);
    assert_eq!(exact.mesh_source("lane", 32), None);
}

#[test]
fn a_mirror_plane_requires_one_walked_mirror_of_the_name() {
    use crate::carchive::reader::{WalkedEntity, WalkedMirror};

    let mirror = |name: &str, number| WalkedMirror {
        name: name.into(),
        plane: WalkedEntity::Datum(number),
    };
    let mut exact = ExactProfiles::default();
    exact.insert_mirrors("lane", vec![mirror("A", 3), mirror("B", 4), mirror("B", 5)]);
    assert_eq!(
        exact.mirror_plane("lane", "A"),
        Some(&WalkedEntity::Datum(3))
    );
    assert_eq!(exact.mirror_plane("lane", "B"), None);
    assert_eq!(exact.mirror_plane("other", "A"), None);
}

#[test]
fn a_flat_pattern_gives_the_one_face_that_its_objects_name() {
    let mut exact = ExactProfiles::default();
    let face = |name: &str, producer| (name.to_owned(), vec![40, producer, 7, 0, 0, 0]);
    let faces = vec![face("A", 5), face("A", 5), face("B", 6), face("B", 7)];
    exact.insert_flat_faces("lane", faces);
    assert_eq!(exact.flat_face("lane", "A"), Some(&vec![40, 5, 7, 0, 0, 0]));
    assert_eq!(exact.flat_face("lane", "B"), None);
    assert_eq!(exact.flat_face("other", "A"), None);
}
