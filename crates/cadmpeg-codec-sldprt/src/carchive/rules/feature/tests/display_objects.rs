//! The display objects that a feature's block holds.

use crate::carchive::rules::feature::dimension::display_object_at;
use crate::carchive::rules::feature::DISPLAY_LEAD_MARKS;
use crate::test_support::carchive::read_with_classes;
use cadmpeg_test_support::bytes::push_fields;
use std::collections::HashMap;

#[test]
fn a_display_object_can_have_a_long_tag() {
    for tag in ["01 80", "ff 7f 01 00 00 80"] {
        let mut bytes = Vec::new();
        push_fields(&mut bytes, &format!("{tag} 00*16"));
        bytes.extend(DISPLAY_LEAD_MARKS);
        let classes = HashMap::from([(1, "moDisplayDistanceDim_c".into())]);
        let found = read_with_classes(&bytes, classes, 2, None, |reader| {
            display_object_at(reader, 0)
        });
        assert!(found.expect("the bytes are there"), "{tag}");
    }
}
