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
