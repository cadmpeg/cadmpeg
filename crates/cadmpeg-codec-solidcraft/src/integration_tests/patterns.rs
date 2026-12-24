// SPDX-License-Identifier: Apache-2.0
//! The patterns that a document states.

use super::{features, literal};
use cadmpeg_core::json;

/// A circular pattern stores its total angle. The axis carries the direction
/// of the copies, and a bound angle keeps its parameter at a full turn too.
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
