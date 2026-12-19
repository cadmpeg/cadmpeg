//! Tests of the save-bodies feature.

use crate::carchive::rules::rule;

/// A save-bodies feature has a rule, so the walk reads its framed block.
#[test]
fn a_save_bodies_feature_has_a_rule() {
    assert!(rule("moCreateAssemFeat_c").is_some());
}
