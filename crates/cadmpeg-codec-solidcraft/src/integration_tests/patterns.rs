// SPDX-License-Identifier: Apache-2.0
//! The patterns that a document states.

use super::{bound, features, literal};
use cadmpeg_core::json;

#[test]
fn a_circular_pattern_spans_its_total_angle() {
    use std::f64::consts::{FRAC_PI_2, TAU};

    let pattern = |id: u64, extra: serde_json::Value| {
        let mut layout = json!({"type": "circular", "origin": [0.0, 0.0, 0.0],
            "axis": [0.0, 0.0, 1.0], "count": "4"});
        for (key, value) in extra.as_object().unwrap() {
            layout[key] = value.clone();
        }
        json!({"id": id, "name": format!("Ring{id}"), "suppressed": false, "type": "pattern",
            "features": [1], "pattern": layout})
    };
    let document = json!({
        "format": "solidcraft/57", "name": "Rings", "units": "mm",
        "params": [{"name": "turn", "expr": "360 deg", "unit": "deg", "model": false}],
        "features": [
            {"id": 1, "name": "Pin1", "suppressed": false, "type": "cylinder",
             "base": [22, 0, 0], "axis": [0.0, 0.0, 1.0], "radius": "3", "height": "5",
             "operation": "new_body"},
            pattern(2, json!({"angle": "360 deg"})),
            pattern(3, json!({"angle": "turn", "alignment": "left"})),
            pattern(4, json!({"angle": "-90 deg"})),
            pattern(5, json!({"angle": "90 deg", "alignment": "center", "reversed": true})),
        ]
    });
    let features = features(&serde_json::to_vec(&document).unwrap());
    let angular = |index: usize| {
        features[index]["definition"]["operation"]["value"]["layout"]["value"].clone()
    };
    let one = json!({"kind": "one"});
    let center = json!({"kind": "symmetric", "value": {"count": "total", "extent": "total"}});
    for (index, span, z, sides) in [
        (1, literal(TAU), 1.0, &one),
        (
            2,
            json!({"kind": "parameter", "value": "solidcraft:design:parameter#turn"}),
            -1.0,
            &one,
        ),
        (3, literal(FRAC_PI_2), -1.0, &one),
        (4, literal(FRAC_PI_2), -1.0, &center),
    ] {
        let layout = angular(index);
        assert_eq!(
            layout["angular"]["spacing"],
            json!({"kind": "span", "value": {"count": literal(4), "span": span}})
        );
        assert_eq!(layout["axis"]["resolved"]["direction"]["z"], z);
        assert_eq!(&layout["angular"]["sides"], sides);
    }
}

#[test]
fn a_linear_run_that_states_its_extent_spans_it() {
    let document = json!({
        "format": "solidcraft/57", "name": "Row", "units": "mm",
        "params": [{"name": "reach", "expr": "20 mm", "unit": "mm", "model": false}],
        "features": [
            {"id": 1, "name": "Pin1", "suppressed": false, "type": "cylinder",
             "base": [0, 0, 0], "axis": [0.0, 0.0, 1.0], "radius": "3", "height": "5",
             "operation": "new_body"},
            {"id": 2, "name": "Row1", "suppressed": false, "type": "pattern", "features": [1],
             "pattern": {"type": "rectangular", "dir1": [1.0, 0.0, 0.0], "count1": "3",
                "spacing1": "0 mm", "distance1": "count_extent", "extent1": "reach",
                "dir2": [0.0, 1.0, 0.0], "count2": "2", "spacing2": "7 mm",
                "distance2": "count_extent", "extent2": "-12 mm"}},
        ]
    });
    let features = features(&serde_json::to_vec(&document).unwrap());
    let layout = &features[1]["definition"]["operation"]["value"]["layout"]["value"];
    for (run, count, span, axis, direction) in [
        ("first", 3, bound("reach"), "x", 1.0),
        ("second", 2, literal(12.0), "y", -1.0),
    ] {
        assert_eq!(
            layout[run]["run"]["spacing"],
            json!({"kind": "span", "value": {"count": literal(count), "span": span}})
        );
        assert_eq!(layout[run]["direction"]["resolved"][axis], direction);
    }
}
