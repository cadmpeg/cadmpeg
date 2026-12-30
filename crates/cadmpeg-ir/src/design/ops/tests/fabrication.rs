// SPDX-License-Identifier: Apache-2.0
//! The wire forms of cell fields, living hinges, and plate joints (§6.5).

use cadmpeg_core::json;
use cadmpeg_core::serde_erase::json;
use serde_json::Value;

use crate::design::feature::FeatureOperation;
use crate::test_support::round_trip::read_desktop;

fn assert_written_as_read(kind: &str, value: &Value) {
    let wire = json!({"kind": kind, "value": value});
    let read: FeatureOperation = read_desktop(&wire.to_string()).unwrap();
    let written: Value = json::to_value(&read).unwrap();
    assert_eq!(written, wire);
}

fn literal(value: f64) -> Value {
    json!({"kind": "literal", "value": value})
}

fn count(value: u32) -> Value {
    json!({"kind": "literal", "value": value})
}

fn picks() -> Value {
    json!({"at": {"kind": "input"}, "picks": {"kind": "unread"}})
}

#[test]
fn a_cell_field_is_written_as_it_is_read() {
    let field = |cells: Value| {
        json!({
            "region": picks(), "cells": cells, "web": literal(2.0), "angle": literal(0.5),
            "boundary": {"kind": "snapped", "inset": literal(1.0)},
            "keep_out_boundary": {"kind": "whole"}, "margin": literal(0.0),
            "form": "raised", "native_options": {}, "source_settings": {},
        })
    };
    for cells in [
        json!({"kind": "hexagon", "size": literal(8.0)}),
        json!({"kind": "square"}),
        json!({"kind": "triangle", "size": literal(8.0)}),
        json!({"kind": "circle", "size": literal(8.0), "lattice": "square"}),
        json!({
            "kind": "polygon", "size": literal(8.0), "sides": count(5),
            "lattice": "hexagonal",
        }),
        json!({
            "kind": "voronoi", "size": literal(8.0), "seed": literal(3.0),
            "irregularity": literal(0.5), "corner_radius": literal(1.0),
        }),
        json!({
            "kind": "profile", "profile": picks(), "origin": [literal(1.0), null],
            "pitch": [literal(10.0), literal(12.0)], "stagger": literal(0.5),
            "angle": literal(0.25), "alternate_mirrored": true,
        }),
    ] {
        assert_written_as_read("cell_field", &field(cells));
    }
}

#[test]
fn a_living_hinge_is_written_as_it_is_read() {
    assert_written_as_read(
        "living_hinge",
        &json!({
            "region": picks(), "slot_length": literal(20.0), "bridge": literal(3.0),
            "row_spacing": literal(2.0), "slot_width": literal(0.5), "angle": literal(0.0),
            "boundary": "run_out", "margin": literal(1.0),
            "native_options": {}, "source_settings": {},
        }),
    );
}

#[test]
fn a_plate_joint_is_written_as_it_is_read() {
    for kind in [
        json!({
            "kind": "finger", "plates": picks(), "count": count(5), "inverted": true,
            "edge_offset": literal(2.0),
        }),
        json!({
            "kind": "tab_slot", "tabbed": picks(), "slotted": picks(), "count": count(3),
            "spacing": literal(30.0), "tab_width": literal(10.0), "end_distance": literal(5.0),
            "thickness_clearance": literal(0.1), "protrusion": literal(0.0),
            "tip_chamfer": literal(0.5),
            "variation": {"width": literal(2.0), "seed": literal(7.0)},
            "relief": {"style": "dogbone", "diameter": literal(3.0), "tab_roots": true},
        }),
    ] {
        assert_written_as_read(
            "plate_joint",
            &json!({
                "kind": kind, "clearance": literal(0.2),
                "native_options": {}, "source_settings": {},
            }),
        );
    }
}
