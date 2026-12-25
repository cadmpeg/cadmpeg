use super::SurfacePrefix;

fn expected(count: u16, token: u16, class: Option<&str>) -> SurfacePrefix<'_> {
    SurfacePrefix {
        count,
        token: u32::from(token),
        class,
        identity_words: None,
    }
}

#[test]
fn lanes_that_read_different_prefixes_drop_the_fields_they_disagree_on() {
    let (values, conflicting) = super::merge_prefixes([
        (
            "split".to_owned(),
            Some(expected(2, 0x8123, Some("moFaceRef_c"))),
        ),
        (
            "split".to_owned(),
            Some(expected(3, 0x8123, Some("moFaceRef_c"))),
        ),
    ]);
    let value = &values["split"];
    assert_eq!(value.count, None);
    assert_eq!(value.token, Some(0x8123));
    assert!(conflicting.contains("split"));
}
