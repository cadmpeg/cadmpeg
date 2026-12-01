// SPDX-License-Identifier: Apache-2.0
//! Sketch regions that ellipses and elliptical arcs bound.
#![allow(clippy::indexing_slicing, clippy::panic)]
use cadmpeg_core::json;
use serde_json::Value;

use super::projection::{kinds, read, replace_query};
use crate::reader::query;
use crate::test_support::projection::{changed, selected};

#[test]
fn ellipse_regions_keep_exact_angular_boundaries_and_holes() {
    let bytes = changed(|response| {
        response["features"][0]["entities"] = json!([
            {"btType":"BTMSketchCurve-4","entityId":"outer","geometry":{
                "btType":"BTCurveGeometryEllipse-1189","xCenter":0.01,"yCenter":0.01,
                "xDir":0.0,"yDir":1.0,"radius":0.009,"minorRadius":0.006}},
            {"btType":"BTMSketchCurve-4","entityId":"inner","geometry":{
                "btType":"BTCurveGeometryEllipse-1189","xCenter":0.01,"yCenter":0.01,
                "xDir":0.0,"yDir":1.0,"radius":0.003,"minorRadius":0.002}}
        ]);
        let query = selected(response);
        let mut value = query::resolved(query).unwrap();
        let mut outer = value["disambiguationData"][0]["entities"][0].clone();
        outer[0]["derivedFrom"]["sketchEntityId"] = json!("outer");
        let mut inner = outer.clone();
        inner[0]["derivedFrom"]["sketchEntityId"] = json!("inner");
        inner[1] = json!(-1);
        value["disambiguationData"][0]["entities"] = json!([inner, outer]);
        replace_query(query, &value);
    });
    let (wire, report) = read(&bytes);
    assert_eq!(kinds(&wire), ["sketch", "extrude"], "{:?}", report.losses());
    let region = &wire["features"][1]["definition"]["value"]["value"]["profile"]["value"]["value"]
        ["regions"][0];
    assert_eq!(
        region["outer_boundary"][0]["parameter_range"],
        json!([0.0, std::f64::consts::TAU])
    );
    assert!(region["outer_boundary"][0]["entity"]
        .as_str()
        .unwrap()
        .ends_with("outer"));
    assert_eq!(region["hole_boundaries"].as_array().unwrap().len(), 1);
}

#[test]
fn elliptical_arc_regions_keep_the_source_interval_and_closing_chord() {
    let span = 4.0_f64;
    let bytes = changed(|response| {
        let start = [0.006, 0.0];
        let end = [0.006 * span.cos(), 0.002 * span.sin()];
        let (dx, dy) = (start[0] - end[0], start[1] - end[1]);
        let length = dx.hypot(dy);
        response["features"][0]["entities"] = json!([
            {"btType":"BTMSketchCurveSegment-155","entityId":"outer","startParam":0.0,"endParam":span,
                "geometry":{"btType":"BTCurveGeometryEllipse-1189","xDir":1.0,"radius":0.006,"minorRadius":0.002}},
            {"btType":"BTMSketchCurveSegment-155","entityId":"chord","startParam":0.0,"endParam":length,
                "geometry":{"btType":"BTCurveGeometryLine-117","pntX":end[0],"pntY":end[1],"dirX":dx/length,"dirY":dy/length}}
        ]);
        let query = selected(response);
        let mut value = query::resolved(query).unwrap();
        let mut outer = value["disambiguationData"][0]["entities"][0].clone();
        outer[0]["derivedFrom"]["sketchEntityId"] = json!("outer");
        let mut chord = outer.clone();
        chord[0]["derivedFrom"]["sketchEntityId"] = json!("chord");
        value["disambiguationData"][0]["entities"] = json!([outer, chord]);
        replace_query(query, &value);
    });
    let (wire, report) = read(&bytes);
    assert_eq!(kinds(&wire), ["sketch", "extrude"], "{:?}", report.losses());
    let boundary = wire["features"][1]["definition"]["value"]["value"]["profile"]["value"]["value"]
        ["regions"][0]["outer_boundary"]
        .as_array()
        .unwrap();
    assert_eq!(boundary.len(), 2);
    assert!(boundary
        .iter()
        .any(|b| b["parameter_range"] == json!([0.0, span])));
}

// Synthetic ellipse cut by two solved chords. Both sides of the middle region
// use the same ellipse carrier, with distinct imprint intervals across its seam.
pub(super) fn repeated_ellipse_region(response: &mut Value) {
    cut_ellipse_region(
        response,
        &json!({"btType":"BTCurveGeometryEllipse-1189","radius":0.010,"minorRadius":0.005,"xDir":1.0}),
        [1, 0],
        [1, 0],
    );
}

// `left` and `right` are the orders of the start and the end of that side.
fn cut_ellipse_region(response: &mut Value, oval: &Value, left: [u8; 2], right: [u8; 2]) {
    response["features"][0]["entities"] = json!([
        {"btType":"BTMSketchCurve-4","entityId":"oval","geometry":oval},
        {"btType":"BTMSketchCurveSegment-155","entityId":"upper","startParam":0.0,"endParam":0.016,
            "geometry":{"btType":"BTCurveGeometryLine-117","pntX":-0.008,"pntY":0.003,"dirX":1.0}},
        {"btType":"BTMSketchCurveSegment-155","entityId":"lower","startParam":0.0,"endParam":0.016,
            "geometry":{"btType":"BTCurveGeometryLine-117","pntX":-0.008,"pntY":-0.003,"dirX":1.0}}
    ]);
    response["features"][0]["constraints"] = json!([]);
    let query = selected(response);
    let mut value = query::resolved(query).unwrap();
    let operation = value["operationId"][0]
        .as_str()
        .unwrap()
        .strip_suffix(".imprint")
        .unwrap()
        .to_owned();
    let source = |name| {
        json!({"entityType":"EDGE","historyType":"CREATION","queryType":"SKETCH_ENTITY",
        "operationId":[format!("{operation}.wireOp")],"sketchEntityId":name})
    };
    let vertex = |line, order, side| {
        json!([
        {"entityType":"VERTEX","historyType":"CREATION","queryType":"INTERSECT",
            "operationId":[format!("{operation}.imprint")],"derivedFrom":[source("oval"),source(line)],
            "disambiguationData":[{"disambiguationType":"ORDER","order":order}]},side])
    };
    let ellipse = |vertices| {
        json!([
        {"entityType":"EDGE","historyType":"CREATION","queryType":"IMPRINT",
            "operationId":[format!("{operation}.imprint")],"derivedFrom":source("oval"),
            "disambiguationData":[{"disambiguationType":"TOPOLOGY","entities":vertices}]},1])
    };
    let line = |name, side| {
        json!([
        {"entityType":"EDGE","historyType":"CREATION","queryType":"IMPRINT",
            "operationId":[format!("{operation}.imprint")],"derivedFrom":source(name)},side])
    };
    value["disambiguationData"][0]["entities"] = json!([
        ellipse(json!([
            vertex("upper", left[0], 1),
            vertex("lower", left[1], -1)
        ])),
        ellipse(json!([
            vertex("lower", right[0], 1),
            vertex("upper", right[1], -1)
        ])),
        line("upper", -1),
        line("lower", 1)
    ]);
    replace_query(query, &value);
}

#[test]
fn an_ellipse_stored_smaller_radius_first_bounds_the_same_region() {
    let region = |wire: &Value| {
        wire["features"][1]["definition"]["value"]["value"]["profile"]["value"]["value"]["regions"]
            [0]["outer_boundary"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|edge| edge["entity"].as_str().unwrap().ends_with("/oval"))
            .map(|edge| {
                let range = [0, 1].map(|end| edge["parameter_range"][end].as_f64().unwrap());
                range.map(|end| (end.cos(), end.sin()))
            })
            .collect::<Vec<_>>()
    };
    let (ordered, _) = read(&changed(repeated_ellipse_region));
    let (turned, report) = read(&changed(|response| {
        cut_ellipse_region(
            response,
            &json!({"btType":"BTCurveGeometryEllipse-1189","radius":0.005,"minorRadius":0.010,
                "xDir":0.0,"yDir":-1.0}),
            [1, 1],
            [0, 0],
        );
    }));
    assert_eq!(
        kinds(&turned),
        ["sketch", "extrude"],
        "{:?}",
        report.losses()
    );
    let (ordered, turned) = (region(&ordered), region(&turned));
    assert_eq!(turned.len(), 2);
    for side in turned {
        assert!(
            ordered.iter().any(|expected| expected
                .iter()
                .zip(&side)
                .all(|(a, b)| (a.0 - b.0).abs() < 1e-12 && (a.1 - b.1).abs() < 1e-12)),
            "{side:?} {ordered:?}"
        );
    }
}

#[test]
fn repeated_ellipse_carrier_uses_the_solved_chords_and_intersection_order() {
    let bytes = changed(repeated_ellipse_region);
    let (wire, report) = read(&bytes);
    assert_eq!(kinds(&wire), ["sketch", "extrude"], "{:?}", report.losses());
    let boundary = wire["features"][1]["definition"]["value"]["value"]["profile"]["value"]["value"]
        ["regions"][0]["outer_boundary"]
        .as_array()
        .unwrap();
    assert_eq!(boundary.len(), 4);
    let ranges: Vec<_> = boundary
        .iter()
        .filter(|e| e["entity"].as_str().unwrap().ends_with("/oval"))
        .map(|e| {
            (
                e["parameter_range"][0].as_f64().unwrap(),
                e["parameter_range"][1].as_f64().unwrap(),
            )
        })
        .collect();
    assert_eq!(ranges.len(), 2, "{boundary:?}");
    let sweep: f64 = ranges.iter().map(|(a, b)| b - a).sum();
    assert!((sweep - 4.0 * 0.6_f64.asin()).abs() < 1e-12);
    assert!(ranges.iter().any(|(_, b)| *b > std::f64::consts::TAU));
}

#[test]
fn repeated_ellipse_intersections_refuse_ties_and_unsolved_endpoints() {
    for tie in [false, true] {
        let bytes = changed(|response| {
            repeated_ellipse_region(response);
            let chord = &mut response["features"][0]["entities"][1];
            if tie {
                chord["endParam"] = json!(0.0);
            } else {
                chord["geometry"]["pntY"] = json!(0.004);
            }
        });
        let (wire, report) = read(&bytes);
        assert_eq!(kinds(&wire), ["sketch", "native"]);
        assert!(
            report.losses().iter().any(|l| l.code.as_deref()
                == Some("onshape/history.not-supported")
                && l.detail.contains(if tie {
                    "order is ambiguous"
                } else {
                    "not a solved ellipse endpoint"
                })),
            "{:?}",
            report.losses()
        );
    }
}
