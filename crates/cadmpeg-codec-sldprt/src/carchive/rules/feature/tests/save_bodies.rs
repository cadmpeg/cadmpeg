//! Tests of the save-bodies feature.

use crate::carchive::rules::rule;

#[test]
fn a_save_bodies_feature_has_a_rule() {
    assert!(rule("moCreateAssemFeat_c").is_some());
}
