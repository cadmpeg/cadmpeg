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
    exact.insert_contexts("lane", vec![450]);
    let list = exact.sole_face("lane", &(0..100)).expect("one face");
    assert_eq!(list[1..3], [5, 3]);
    // Two faces, no face, and the face of another part.
    assert_eq!(exact.sole_face("lane", &(0..300)), None);
    assert_eq!(exact.sole_face("lane", &(100..180)), None);
    assert_eq!(exact.sole_face("lane", &(390..500)), None);
}
