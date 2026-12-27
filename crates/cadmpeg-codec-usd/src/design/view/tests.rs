// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::json;

use super::{point, polylines, width, Camera};
use crate::design::table::at;

fn number(record: &serde_json::Value, path: &str) -> f64 {
    at(record, path)
        .and_then(serde_json::Value::as_f64)
        .unwrap_or_else(|| panic!("no number at {path}: {record}"))
}

/// The eye is 100 mm above the target and 100 mm in front of it, and the
/// image stands upright.
#[test]
fn a_view_camera_looks_along_its_negative_z_axis() {
    let record = json!({
        "eye": { "x": 0.0, "y": -100.0, "z": 100.0 },
        "target": { "x": 0.0, "y": 0.0, "z": 0.0 },
        "up": { "x": 0.0, "y": 0.5_f64.sqrt(), "z": 0.5_f64.sqrt() },
        "projection": { "kind": "perspective", "field_of_view": std::f64::consts::FRAC_PI_2 },
    });
    let camera = Camera::of(&record, 10.0).expect("the record gives a line of sight");
    let half = 0.5_f64.sqrt();
    let expected = [
        [1.0, 0.0, 0.0],
        [0.0, half, half],
        [0.0, -half, half],
        [0.0, -10.0, 10.0],
    ];
    for (row, expected) in camera.rows.iter().zip(expected) {
        for (value, expected) in row.iter().zip(expected) {
            assert!((value - expected).abs() < 1e-12, "{camera:?}");
        }
    }
    assert!((camera.focus_distance - 200.0_f64.sqrt()).abs() < 1e-12);
    // Half of the image is as high as the focal length at a right angle.
    assert!((camera.focal_length * 2.0 - camera.vertical_aperture).abs() < 1e-12);

    let back = camera.record(10.0).expect("the camera gives a view");
    for path in ["eye", "target", "up"] {
        let (a, b) = (
            point(&back[path]).expect("a point"),
            point(&record[path]).expect("a point"),
        );
        for (a, b) in a.iter().zip(b) {
            assert!((a - b).abs() < 1e-9, "{path}: {back}");
        }
    }
    let path = "projection/field_of_view";
    assert!((number(&back, path) - number(&record, path)).abs() < 1e-12);
}

/// USD states an aperture in tenths of a stage unit.
#[test]
fn a_parallel_projection_has_the_height_of_its_aperture() {
    let record = json!({
        "eye": { "x": 0.0, "y": 0.0, "z": 50.0 },
        "target": { "x": 0.0, "y": 0.0, "z": 0.0 },
        "up": { "x": 0.0, "y": 1.0, "z": 0.0 },
        "projection": { "kind": "orthographic", "height": 80.0 },
    });
    let camera = Camera::of(&record, 1000.0).expect("the record gives a line of sight");
    assert!(!camera.perspective);
    assert!((camera.vertical_aperture - 0.8).abs() < 1e-12);
    let back = camera.record(1000.0).expect("the camera gives a view");
    assert!((number(&back, "projection/height") - 80.0).abs() < 1e-9);
}

#[test]
fn a_camera_with_no_line_of_sight_has_no_prim() {
    let at = json!({ "x": 1.0, "y": 2.0, "z": 3.0 });
    let up = json!({ "x": 0.0, "y": 0.0, "z": 1.0 });
    let projection = json!({ "kind": "orthographic", "height": 1.0 });
    let record = json!({ "eye": at, "target": at, "up": up, "projection": projection });
    assert_eq!(Camera::of(&record, 1.0), None);
}

#[test]
fn a_route_shows_the_spans_that_have_a_shape() {
    let end = |x: f64| json!({ "x": x, "y": 0.0, "z": 0.0 });
    let route = json!({
        "section": { "kind": "round", "diameter": 3.0 },
        "installed": { "spans": [
            { "length": 5.0, "points": [end(0.0), end(5.0)] },
            { "length": 1.0, "points": [end(5.0)] },
        ] },
    });
    assert_eq!(polylines(&route), [[[0.0, 0.0, 0.0], [5.0, 0.0, 0.0]]]);
    assert_eq!(width(&route), Some(3.0));
}
