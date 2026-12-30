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

#[test]
fn circular_pattern_with_extra_axis_reference_marks_axis_unread() {
    let document = json!({
        "format": "solidcraft/57", "name": "RingRef", "units": "mm", "params": [],
        "features": [
            {"id": 1, "name": "Pin1", "suppressed": false, "type": "cylinder",
             "base": [22, 0, 0], "axis": [0.0, 0.0, 1.0], "radius": "3", "height": "5",
             "operation": "new_body"},
            {"id": 2, "name": "Ring1", "suppressed": false, "type": "pattern",
             "features": [1], "pattern": {
                "type": "circular", "origin": [0.0, 0.0, 0.0], "axis": [0.0, 0.0, 1.0],
                "axis_ref": {"type": "edge", "name": "F1:side"}, "count": "4", "angle": "360 deg"
             }}
        ]
    });
    let result = cadmpeg_ir::codec::Codec::decode(
        &crate::SolidcraftCodec,
        &mut std::io::Cursor::new(serde_json::to_vec(&document).unwrap()),
        &cadmpeg_ir::codec::DecodeOptions::default(),
    )
    .unwrap();
    let ops: Vec<_> = result
        .ir()
        .design
        .features
        .iter()
        .map(|f| cadmpeg_core::serde_erase::json::to_value(&f.definition.operation).unwrap())
        .collect();
    let inputs = &ops[1]["value"]["layout"]["value"]["axis"]["inputs"];
    assert!(
        inputs.as_array().is_some_and(|items| !items.is_empty()),
        "{inputs}"
    );
    assert!(
        result
            .report()
            .losses
            .iter()
            .any(|loss| { loss.code == crate::loss::SolidcraftLossCode::SelectionUnread.kind() }),
        "{:?}",
        result.report().losses
    );

    let non_axis = json!({
        "format": "solidcraft/57", "name": "RingMode", "units": "mm", "params": [],
        "features": [
            {"id": 1, "name": "Pin1", "suppressed": false, "type": "cylinder",
             "base": [22, 0, 0], "axis": [0.0, 0.0, 1.0], "radius": "3", "height": "5",
             "operation": "new_body"},
            {"id": 2, "name": "Ring1", "suppressed": false, "type": "pattern",
             "features": [1], "pattern": {
                "type": "circular", "origin": [0.0, 0.0, 0.0], "axis": [0.0, 0.0, 1.0],
                "future_mode": "even", "count": "4", "angle": "360 deg"
             }}
        ]
    });
    let non_axis_result = cadmpeg_ir::codec::Codec::decode(
        &crate::SolidcraftCodec,
        &mut std::io::Cursor::new(serde_json::to_vec(&non_axis).unwrap()),
        &cadmpeg_ir::codec::DecodeOptions::default(),
    )
    .unwrap();
    let op = cadmpeg_core::serde_erase::json::to_value(
        &non_axis_result.ir().design.features[1].definition.operation,
    )
    .unwrap();
    assert_eq!(op["value"]["layout"]["value"]["axis"]["inputs"], json!([]));
    assert!(
        non_axis_result.report().losses.iter().any(|loss| {
            loss.code == crate::loss::SolidcraftLossCode::NativeValueOmitted.kind()
        }),
        "{:?}",
        non_axis_result.report().losses
    );
}

#[test]
fn non_whole_pattern_count_rounds_and_charges_loss() {
    let make = |count: &str| {
        json!({
            "format": "solidcraft/57", "name": "Row", "units": "mm", "params": [],
            "features": [
                {"id": 1, "name": "Pin1", "suppressed": false, "type": "cylinder",
                 "base": [0, 0, 0], "axis": [0.0, 0.0, 1.0], "radius": "3", "height": "5",
                 "operation": "new_body"},
                {"id": 2, "name": "Row1", "suppressed": false, "type": "pattern",
                 "features": [1], "pattern": {
                    "type": "rectangular", "dir1": [1.0, 0.0, 0.0], "count1": count,
                    "spacing1": "10 mm"
                 }}
            ]
        })
    };
    let rounded = cadmpeg_ir::codec::Codec::decode(
        &crate::SolidcraftCodec,
        &mut std::io::Cursor::new(serde_json::to_vec(&make("2.4")).unwrap()),
        &cadmpeg_ir::codec::DecodeOptions::default(),
    )
    .unwrap();
    let op = cadmpeg_core::serde_erase::json::to_value(
        &rounded.ir().design.features[1].definition.operation,
    )
    .unwrap();
    assert_eq!(
        op["value"]["layout"]["value"]["first"]["run"]["spacing"]["value"]["count"],
        literal(2)
    );
    assert!(rounded.report().losses.iter().any(|loss| {
        loss.code == crate::loss::SolidcraftLossCode::HistoryPatternCountRounded.kind()
    }));

    let exact = cadmpeg_ir::codec::Codec::decode(
        &crate::SolidcraftCodec,
        &mut std::io::Cursor::new(serde_json::to_vec(&make("2.0")).unwrap()),
        &cadmpeg_ir::codec::DecodeOptions::default(),
    )
    .unwrap();
    assert!(exact.report().losses.iter().all(|loss| {
        loss.code != crate::loss::SolidcraftLossCode::HistoryPatternCountRounded.kind()
    }));
}
