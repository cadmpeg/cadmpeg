// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::json;
use serde_json::Value;

use super::{residue, DOCUMENT};

/// The path of each difference between two designs of one feature, which
/// holds `read` in one and `stored` in the other.
fn differences(read: &Value, stored: &Value) -> Vec<String> {
    let design = |held: &Value| json!({"features": [{"id": "boss", "held": held}]});
    let stored = design(stored);
    residue(DOCUMENT, &design(read), &stored, &stored)
        .into_iter()
        .map(|(path, _)| path)
        .collect()
}

/// A comparison that visits a shared field twice visits the innermost of
/// these objects 2^40 times.
#[test]
fn deeply_nested_records_are_compared() {
    const DEPTH: usize = 40;
    let nested = |leaf: i32| (0..DEPTH).fold(json!(leaf), |inner, _| json!({"inner": inner}));
    assert_eq!(differences(&nested(1), &nested(1)), Vec::<String>::new());
    assert_eq!(
        differences(&nested(1), &nested(2)),
        [format!(
            "design.features[boss].held{}",
            ".inner".repeat(DEPTH)
        )]
    );
}

#[test]
fn a_field_that_one_record_lacks_is_a_difference() {
    let (with, without) = (json!({"name": "A", "comment": "B"}), json!({"name": "A"}));
    let path = ["design.features[boss].held.comment"];
    assert_eq!(differences(&with, &without), path);
    assert_eq!(differences(&without, &with), path);
}

#[test]
fn a_derived_field_is_no_difference() {
    let current = json!({"name": "A", "status": "current"});
    let stale = json!({"name": "A", "status": "stale"});
    let unstated = json!({"name": "A"});
    for (read, stored) in [
        (&current, &stale),
        (&current, &unstated),
        (&unstated, &current),
    ] {
        assert_eq!(differences(read, stored), Vec::<String>::new());
    }
}
