// SPDX-License-Identifier: Apache-2.0
//! Sketch-region boundaries resolved by exact conic intersection and stored tangency.
#![allow(clippy::indexing_slicing, clippy::panic)]
use cadmpeg_core::json;

use super::projection::replace_query;
use crate::reader::query;
use crate::test_support::projection::{changed, selected};
use crate::test_support::review;

#[test]
fn exact_conic_intersections_map_closed_lenses_and_refuse_missing_intervals() {
    for elliptical in [false, true] {
        for missing in [false, true] {
            let bytes = changed(|response| {
                response["features"][0]["constraints"] = json!([]);
                let angle = if elliptical {
                    (1.0_f64 / 3.0).acos()
                } else {
                    std::f64::consts::PI / 3.0
                };
                let geometry = |x| {
                    if elliptical {
                        json!({"btType":"BTCurveGeometryEllipse-1189","xCenter":x,"yCenter":0.0,"radius":0.003,"minorRadius":0.002,"xDir":1.0,"yDir":0.0,"clockwise":false})
                    } else {
                        json!({"btType":"BTCurveGeometryCircle-115","xCenter":x,"yCenter":0.0,"radius":0.002,"xDir":1.0,"yDir":0.0,"clockwise":false})
                    }
                };
                response["features"][0]["entities"] = json!([
                    {"btType":"BTMSketchCurveSegment-155","entityId":"left","startParam":-angle,"endParam":angle,"geometry":geometry(-0.001)},
                    {"btType":"BTMSketchCurveSegment-155","entityId":"right","startParam":std::f64::consts::PI-angle,"endParam":std::f64::consts::PI+angle,"geometry":geometry(0.001)}]);
                if missing {
                    response["features"][0]["entities"][1]
                        .as_object_mut()
                        .unwrap()
                        .remove("endParam");
                }
                let mut query = query::resolved(selected(response)).unwrap();
                let edge = query["disambiguationData"][0]["entities"][0][0].clone();
                let edges: Vec<_> = ["left", "right"]
                    .into_iter()
                    .map(|name| {
                        let mut edge = edge.clone();
                        edge["derivedFrom"]["sketchEntityId"] = json!(name);
                        json!([edge, 1])
                    })
                    .collect();
                query["disambiguationData"][0]["entities"] = json!(edges);
                replace_query(selected(response), &query);
            });
            let result = review::decode(&bytes);
            let _ = review::design_operation(result.ir(), "raised-plate");
            if !missing {
                assert!(
                    !result
                        .report()
                        .losses
                        .iter()
                        .any(|loss| loss.code.to_string() == "onshape/history.not-supported"),
                    "{:?}",
                    result.report().losses
                );
            }
            if missing {
                let reason = if elliptical {
                    "the sketch-region source curve has no resolved boundary parameter range"
                } else {
                    "the directed sketch-region boundary is open or ambiguous"
                };
                assert!(
                    result
                        .report()
                        .losses
                        .iter()
                        .any(|l| l.code.to_string() == "onshape/history.not-supported"
                            && l.message.contains(reason)),
                    "{:?}",
                    result.report().losses
                );
            }
            review::validate(result);
        }
    }
}

#[test]
fn stored_tangency_resolves_adjacent_roundoff_contacts_and_missing_or_conflicting_data_refuses() {
    for datum in ["present", "absent", "contradictory"] {
        let bytes = changed(|response| {
            let top = if datum == "contradictory" {
                0.0011
            } else {
                0.001 + 8e-18
            };
            response["features"][0]["entities"] = json!([
                {"btType":"BTMSketchCurveSegment-155","entityId":"right","startParam":-std::f64::consts::FRAC_PI_2,"endParam":std::f64::consts::FRAC_PI_2,"geometry":{"btType":"BTCurveGeometryCircle-115","xCenter":0.001,"yCenter":0.0,"radius":0.001,"xDir":1.0,"yDir":0.0}},
                {"btType":"BTMSketchCurveSegment-155","entityId":"top","startParam":0.0,"endParam":0.002,"geometry":{"btType":"BTCurveGeometryLine-117","pntX":0.001,"pntY":top,"dirX":-1.0,"dirY":0.0}},
                {"btType":"BTMSketchCurveSegment-155","entityId":"left","startParam":std::f64::consts::FRAC_PI_2,"endParam":3.0*std::f64::consts::FRAC_PI_2,"geometry":{"btType":"BTCurveGeometryCircle-115","xCenter":-0.001,"yCenter":0.0,"radius":0.001,"xDir":1.0,"yDir":0.0}},
                {"btType":"BTMSketchCurveSegment-155","entityId":"bottom","startParam":0.0,"endParam":0.002,"geometry":{"btType":"BTCurveGeometryLine-117","pntX":-0.001,"pntY":-0.001,"dirX":1.0,"dirY":0.0}}
            ]);
            response["features"][0]["constraints"] = if datum == "absent" {
                json!([])
            } else {
                json!([("right","top"),("right","bottom"),("left","top"),("left","bottom")].into_iter().enumerate().map(|(i,(a,b))| json!({"entityId":format!("tangent-{i}"),"constraintType":"TANGENT","parameters":[{"parameterId":"localFirst","value":a},{"parameterId":"localSecond","value":b}]})).collect::<Vec<_>>())
            };
            let mut query = query::resolved(selected(response)).unwrap();
            let template = query["disambiguationData"][0]["entities"][0][0].clone();
            query["disambiguationData"][0]["entities"] = json!(["right", "top", "left", "bottom"]
                .into_iter()
                .map(|name| {
                    let mut edge = template.clone();
                    edge["derivedFrom"]["sketchEntityId"] = json!(name);
                    json!([edge, 1])
                })
                .collect::<Vec<_>>());
            replace_query(selected(response), &query);
        });
        let result = review::decode(&bytes);
        let _ = review::design_operation(result.ir(), "raised-plate");
        if datum == "present" {
            assert!(
                !result
                    .report()
                    .losses
                    .iter()
                    .any(|loss| loss.code.to_string() == "onshape/history.not-supported"),
                "{:?}",
                result.report().losses
            );
        }
        if datum != "present" {
            assert!(result
                .report()
                .losses
                .iter()
                .any(|l| l.code.to_string() == "onshape/history.not-supported"));
        }
        review::validate(result);
    }
}

#[test]
fn an_arc_whose_end_angle_is_below_its_start_bounds_a_region() {
    let bytes = changed(|response| {
        let angle = std::f64::consts::FRAC_PI_3;
        let arc = |name: &str, x: f64, start: f64, end: f64| {
            json!({"btType":"BTMSketchCurveSegment-155","entityId":name,"startParam":start,"endParam":end,
            "geometry":{"btType":"BTCurveGeometryCircle-115","xCenter":x,"yCenter":0.0,"radius":0.002,"xDir":1.0,"yDir":0.0}})
        };
        response["features"][0]["constraints"] = json!([]);
        response["features"][0]["entities"] = json!([
            arc("left", -0.001, -angle, angle),
            arc(
                "right",
                0.001,
                std::f64::consts::PI - angle,
                angle - std::f64::consts::PI
            ),
        ]);
        let mut query = query::resolved(selected(response)).unwrap();
        let template = query["disambiguationData"][0]["entities"][0][0].clone();
        query["disambiguationData"][0]["entities"] = json!(["left", "right"]
            .into_iter()
            .map(|name| {
                let mut edge = template.clone();
                edge["derivedFrom"]["sketchEntityId"] = json!(name);
                json!([edge, 1])
            })
            .collect::<Vec<_>>());
        replace_query(selected(response), &query);
    });
    let result = review::decode(&bytes);
    let pad = review::design_operation(result.ir(), "raised-plate");
    let target = &pad["value"]["profile"]["picks"]["value"][0]["target"];
    assert_eq!(
        target["kind"],
        "sketch_region",
        "{pad} {:?}",
        result.report().losses
    );
    let outer = target["value"]["region"]["outer"].as_array().unwrap();
    assert_eq!(outer.len(), 2);
    assert!(outer.iter().all(|usage| usage.get("fragment").is_none()));
    review::validate(result);
}

// Two overlapping squares of 4 mm side. The second is offset by 2 mm along both axes, and the
// selected region is the square where they overlap. Each boundary edge of that region is a line
// of one square that the other square trims at an `INTERSECT` vertex.
fn overlap_square(response: &mut serde_json::Value, reach: f64) {
    let line = |name: &str, point: [f64; 2], direction: [f64; 2], length: f64| {
        json!({"btType":"BTMSketchCurveSegment-155","entityId":name,"startParam":0.0,"endParam":length,
        "geometry":{"btType":"BTCurveGeometryLine-117","pntX":point[0],"pntY":point[1],
        "dirX":direction[0],"dirY":direction[1]}})
    };
    response["features"][0]["constraints"] = json!([]);
    response["features"][0]["entities"] = json!([
        line("a_bottom", [0.0, 0.0], [1.0, 0.0], 0.004),
        line("a_right", [0.004, 0.0], [0.0, 1.0], reach),
        line("a_top", [0.004, 0.004], [-1.0, 0.0], 0.004),
        line("a_left", [0.0, 0.004], [0.0, -1.0], 0.004),
        line("b_bottom", [0.002, 0.002], [1.0, 0.0], 0.004),
        line("b_right", [0.006, 0.002], [0.0, 1.0], 0.004),
        line("b_top", [0.006, 0.006], [-1.0, 0.0], 0.004),
        line("b_left", [0.002, 0.006], [0.0, -1.0], 0.004),
    ]);
    let mut query = query::resolved(selected(response)).unwrap();
    let operation = query["operationId"][0]
        .as_str()
        .unwrap()
        .strip_suffix(".imprint")
        .unwrap()
        .to_owned();
    let source = |name: &str| {
        json!({"entityType":"EDGE","historyType":"CREATION","queryType":"SKETCH_ENTITY",
        "operationId":[format!("{operation}.wireOp")],"sketchEntityId":name})
    };
    let vertex = |own: &str, other: &str, side: i64| {
        json!([{"entityType":"VERTEX","historyType":"CREATION","queryType":"INTERSECT",
        "operationId":[format!("{operation}.imprint")],
        "derivedFrom":[source(own),source(other)]},side])
    };
    let edge = |own: &str, first: &str, second: &str| {
        json!([{"entityType":"EDGE","historyType":"CREATION","queryType":"IMPRINT",
        "operationId":[format!("{operation}.imprint")],"derivedFrom":source(own),
        "disambiguationData":[{"disambiguationType":"TOPOLOGY",
        "entities":[vertex(own, first, -1), vertex(own, second, 1)]}]},1])
    };
    query["disambiguationData"][0]["entities"] = json!([
        edge("b_bottom", "b_left", "a_right"),
        edge("a_right", "b_bottom", "a_top"),
        edge("a_top", "a_right", "b_left"),
        edge("b_left", "a_top", "b_bottom"),
    ]);
    replace_query(selected(response), &query);
}

#[test]
fn lines_trimmed_at_intersections_bound_a_region_of_whole_pieces() {
    let bytes = changed(|response| overlap_square(response, 0.004));
    let result = review::decode(&bytes);
    assert!(
        !result
            .report()
            .losses
            .iter()
            .any(|loss| loss.code.to_string() == "onshape/history.not-supported"),
        "{:?}",
        result.report().losses
    );
    let pad = review::design_operation(result.ir(), "raised-plate");
    let target = &pad["value"]["profile"]["picks"]["value"][0]["target"];
    assert_eq!(
        target["kind"],
        "sketch_region",
        "{pad} {:?}",
        result.report().losses
    );
    let outer = target["value"]["region"]["outer"].as_array().unwrap();
    assert_eq!(outer.len(), 4);
    for usage in outer {
        assert_eq!(usage["fragment"]["count"], 2, "{usage}");
    }
    let mut entities: Vec<_> = outer
        .iter()
        .map(|usage| {
            usage["entity"]
                .as_str()
                .unwrap()
                .rsplit('/')
                .next()
                .unwrap()
        })
        .collect();
    entities.sort_unstable();
    assert_eq!(entities, ["a_right", "a_top", "b_bottom", "b_left"]);
    assert!(target["value"]["region"]["holes"]
        .as_array()
        .is_none_or(Vec::is_empty));
    review::validate(result);
}

#[test]
fn a_line_trim_vertex_that_misses_its_partner_segment_refuses_the_region() {
    // The first square's right side stops short of the line that trims the second square.
    let bytes = changed(|response| overlap_square(response, 0.001));
    let result = review::decode(&bytes);
    assert!(
        result
            .report()
            .losses
            .iter()
            .any(
                |loss| loss.code.to_string() == "onshape/history.not-supported"
                    && loss.message.contains("solved line crossing")
            ),
        "{:?}",
        result.report().losses
    );
    review::validate(result);
}
