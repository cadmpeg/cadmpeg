// SPDX-License-Identifier: Apache-2.0
//! Sketch-region boundaries resolved by exact conic intersection and stored tangency.
#![allow(clippy::indexing_slicing, clippy::panic)]
use cadmpeg_core::json;
use cadmpeg_ir::codec::DecodeResult;
use serde_json::Value;

use super::projection::replace_query;
use crate::loss::OnshapeLossCode;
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

// Two overlapping squares of 4 mm side. The second is offset by 2 mm along both axes. The
// faces are the square where they overlap and the part of the first square outside it. Each
// boundary edge on a line that the other square cuts carries `INTERSECT` vertices; `reach` is
// the length of the first square's right side.
fn overlap_faces(response: &mut Value, reach: f64) -> [Value; 2] {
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
    let template = query::resolved(selected(response)).unwrap();
    let operation = template["operationId"][0]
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
    let edge = |own: &str, ends: Option<[&str; 2]>, side: i64| {
        let mut edge = json!({"entityType":"EDGE","historyType":"CREATION","queryType":"IMPRINT",
        "operationId":[format!("{operation}.imprint")],"derivedFrom":source(own)});
        if let Some([first, second]) = ends {
            edge["disambiguationData"] = json!([{"disambiguationType":"TOPOLOGY",
            "entities":[vertex(own, first, -1), vertex(own, second, 1)]}]);
        }
        json!([edge, side])
    };
    let face = |edges: Vec<Value>| {
        let mut face = template.clone();
        face["disambiguationData"][0]["entities"] = json!(edges);
        face
    };
    [
        face(vec![
            edge("b_bottom", Some(["b_left", "a_right"]), 1),
            edge("a_right", Some(["b_bottom", "a_top"]), 1),
            edge("a_top", Some(["a_right", "b_left"]), 1),
            edge("b_left", Some(["a_top", "b_bottom"]), 1),
        ]),
        face(vec![
            edge("a_bottom", None, 1),
            edge("a_right", Some(["a_bottom", "b_bottom"]), 1),
            edge("b_bottom", Some(["b_left", "a_right"]), -1),
            edge("b_left", Some(["a_top", "b_bottom"]), -1),
            edge("a_top", Some(["b_left", "a_left"]), 1),
            edge("a_left", None, 1),
        ]),
    ]
}

fn assert_region_picks(result: &DecodeResult, outer_lengths: &[usize]) {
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
    let picks = pad["value"]["profile"]["picks"]["value"]
        .as_array()
        .unwrap();
    let lengths: Vec<_> = picks
        .iter()
        .map(|pick| {
            assert_eq!(pick["target"]["kind"], "sketch_region", "{pad}");
            pick["target"]["value"]["region"]["outer"]
                .as_array()
                .unwrap()
                .len()
        })
        .collect();
    assert_eq!(lengths, outer_lengths, "{pad}");
}

#[test]
fn lines_trimmed_at_intersections_bound_a_region_of_whole_pieces() {
    let bytes = changed(|response| {
        let [overlap, _] = overlap_faces(response, 0.004);
        replace_query(selected(response), &overlap);
    });
    let result = review::decode(&bytes);
    assert_region_picks(&result, &[4]);
    let pad = review::design_operation(result.ir(), "raised-plate");
    let region = &pad["value"]["profile"]["picks"]["value"][0]["target"]["value"]["region"];
    let mut entities: Vec<_> = region["outer"]
        .as_array()
        .unwrap()
        .iter()
        .map(|usage| {
            assert_eq!(usage["fragment"]["count"], 2, "{usage}");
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
    assert!(region["holes"].as_array().is_none_or(Vec::is_empty));
    review::validate(result);
}

#[test]
fn one_query_that_unions_trimmed_regions_selects_each_of_them() {
    let bytes = changed(|response| {
        let faces = overlap_faces(response, 0.004);
        let query = selected(response);
        query["deterministicIds"] = json!(["first", "second"]);
        replace_query(query, &json!({"queryType":"UNION","subqueries":faces}));
    });
    let result = review::decode(&bytes);
    assert_region_picks(&result, &[4, 6]);
    review::validate(result);
}

#[test]
fn a_union_with_fewer_deterministic_ids_than_regions_refuses_the_selection() {
    let bytes = changed(|response| {
        let faces = overlap_faces(response, 0.004);
        let query = selected(response);
        query["deterministicIds"] = json!(["first"]);
        replace_query(query, &json!({"queryType":"UNION","subqueries":faces}));
    });
    let result = review::decode(&bytes);
    assert!(
        result
            .report()
            .losses
            .iter()
            .any(
                |loss| loss.code.to_string() == "onshape/history.not-supported"
                    && loss.message.contains("one boundary description")
            ),
        "{:?}",
        result.report().losses
    );
    review::validate(result);
}

#[test]
fn a_line_trim_vertex_that_misses_its_partner_segment_refuses_the_region() {
    let bytes = changed(|response| {
        let [overlap, _] = overlap_faces(response, 0.001);
        replace_query(selected(response), &overlap);
    });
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

#[test]
fn a_line_trim_vertex_that_does_not_name_its_boundary_line_refuses_the_region() {
    let bytes = changed(|response| {
        let [mut overlap, _] = overlap_faces(response, 0.004);
        let first_vertex = &mut overlap["disambiguationData"][0]["entities"][0][0]
            ["disambiguationData"][0]["entities"][0][0];
        first_vertex["derivedFrom"][0]["sketchEntityId"] = json!("a_top");
        replace_query(selected(response), &overlap);
    });
    let result = review::decode(&bytes);
    assert!(
        result
            .report()
            .losses
            .iter()
            .any(
                |loss| loss.code.to_string() == "onshape/history.not-supported"
                    && loss
                        .message
                        .contains("intersection trimming is not supported")
            ),
        "{:?}",
        result.report().losses
    );
    review::validate(result);
}

// A square plate with a round hole. One query unions the plate face, which keeps the hole, and
// the face of the disc that fills it.
#[test]
fn one_query_that_unions_a_holed_region_and_its_island_selects_both() {
    let bytes = changed(|response| {
        response["features"][0]["constraints"] = json!([]);
        response["features"][0]["entities"] = json!([
            {"btType":"BTMSketchCurveSegment-155","entityId":"bottom","startParam":0.0,"endParam":0.01,
                "geometry":{"btType":"BTCurveGeometryLine-117","pntX":0.0,"pntY":0.0,"dirX":1.0,"dirY":0.0}},
            {"btType":"BTMSketchCurveSegment-155","entityId":"right","startParam":0.0,"endParam":0.01,
                "geometry":{"btType":"BTCurveGeometryLine-117","pntX":0.01,"pntY":0.0,"dirX":0.0,"dirY":1.0}},
            {"btType":"BTMSketchCurveSegment-155","entityId":"top","startParam":0.0,"endParam":0.01,
                "geometry":{"btType":"BTCurveGeometryLine-117","pntX":0.01,"pntY":0.01,"dirX":-1.0,"dirY":0.0}},
            {"btType":"BTMSketchCurveSegment-155","entityId":"left","startParam":0.0,"endParam":0.01,
                "geometry":{"btType":"BTCurveGeometryLine-117","pntX":0.0,"pntY":0.01,"dirX":0.0,"dirY":-1.0}},
            {"btType":"BTMSketchCurve-4","entityId":"hole","geometry":{
                "btType":"BTCurveGeometryCircle-115","xCenter":0.005,"yCenter":0.005,
                "radius":0.002,"xDir":1.0,"yDir":0.0}},
        ]);
        let template = query::resolved(selected(response)).unwrap();
        let operation = template["operationId"][0]
            .as_str()
            .unwrap()
            .strip_suffix(".imprint")
            .unwrap()
            .to_owned();
        let edge = |name: &str, side: i64| {
            json!([{"entityType":"EDGE","historyType":"CREATION","queryType":"IMPRINT",
            "operationId":[format!("{operation}.imprint")],
            "derivedFrom":{"entityType":"EDGE","historyType":"CREATION","queryType":"SKETCH_ENTITY",
            "operationId":[format!("{operation}.wireOp")],"sketchEntityId":name}},side])
        };
        let face = |edges: Vec<Value>| {
            let mut face = template.clone();
            face["disambiguationData"][0]["entities"] = json!(edges);
            face
        };
        let faces = [
            face(vec![
                edge("bottom", 1),
                edge("right", 1),
                edge("top", 1),
                edge("left", 1),
                edge("hole", -1),
            ]),
            face(vec![edge("hole", 1)]),
        ];
        let query = selected(response);
        query["deterministicIds"] = json!(["plate", "disc"]);
        replace_query(query, &json!({"queryType":"UNION","subqueries":faces}));
    });
    let result = review::decode(&bytes);
    let pad = review::design_operation(result.ir(), "raised-plate");
    assert_region_picks(&result, &[4, 1]);
    let picks = pad["value"]["profile"]["picks"]["value"]
        .as_array()
        .unwrap();
    assert_eq!(
        picks[0]["target"]["value"]["region"]["holes"]
            .as_array()
            .unwrap()
            .len(),
        1,
        "{pad}"
    );
    review::validate(result);
}

/// Makes every sketch point of the response a non-construction entity; gives their count.
fn solid_points(value: &mut Value) -> usize {
    match value {
        Value::Object(object) => {
            let point = object.get("btType").and_then(Value::as_str) == Some("BTMSketchPoint-158");
            if point {
                object.insert("isConstruction".into(), Value::Bool(false));
            }
            usize::from(point) + object.values_mut().map(solid_points).sum::<usize>()
        }
        Value::Array(items) => items.iter_mut().map(solid_points).sum(),
        _ => 0,
    }
}

#[test]
fn a_region_query_that_omits_a_boundary_edge_closes_beside_a_non_construction_point() {
    let bytes = changed(|response| {
        assert!(solid_points(response) > 0);
        let [mut overlap, _] = overlap_faces(response, 0.004);
        let entities = overlap["disambiguationData"][0]["entities"]
            .as_array_mut()
            .unwrap();
        entities.remove(2);
        replace_query(selected(response), &overlap);
    });
    let result = review::decode(&bytes);
    assert_region_picks(&result, &[4]);
    assert!(
        result
            .report()
            .losses
            .iter()
            .any(|loss| OnshapeLossCode::RegionBoundaryInferred.matches(loss)),
        "{:?}",
        result.report().losses
    );
    review::validate(result);
}

#[test]
fn a_region_query_that_omits_a_boundary_edge_closes_along_the_curve_its_vertices_name() {
    let bytes = changed(|response| {
        let [mut overlap, _] = overlap_faces(response, 0.004);
        let entities = overlap["disambiguationData"][0]["entities"]
            .as_array_mut()
            .unwrap();
        assert_eq!(entities.len(), 4);
        entities.remove(2);
        replace_query(selected(response), &overlap);
    });
    let result = review::decode(&bytes);
    assert_region_picks(&result, &[4]);
    assert!(
        result
            .report()
            .losses
            .iter()
            .any(|loss| OnshapeLossCode::RegionBoundaryInferred.matches(loss)),
        "{:?}",
        result.report().losses
    );
    let pad = review::design_operation(result.ir(), "raised-plate");
    let region = &pad["value"]["profile"]["picks"]["value"][0]["target"]["value"]["region"];
    let mut entities: Vec<_> = region["outer"]
        .as_array()
        .unwrap()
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
    review::validate(result);
}

fn plain_picks(response: &mut Value, ids: &[&str], faces: &[&Value]) {
    let template = selected(response).clone();
    let queries: Vec<Value> = ids
        .iter()
        .zip(faces)
        .map(|(id, face)| {
            let mut query = template.clone();
            query["btType"] = json!("BTMIndividualQuery-138");
            query["deterministicIds"] = json!([id]);
            super::projection::replace_query_plain(&mut query, face);
            query
        })
        .collect();
    response["features"][1]["parameters"][2]["queries"] = Value::Array(queries);
}

#[test]
fn plain_picks_of_one_sketch_select_the_regions_the_compressed_pick_selects() {
    let compressed = changed(|response| {
        let faces = overlap_faces(response, 0.004);
        let query = selected(response);
        query["deterministicIds"] = json!(["first", "second"]);
        replace_query(query, &json!({"queryType":"UNION","subqueries":faces}));
    });
    let plain = changed(|response| {
        let [first, second] = overlap_faces(response, 0.004);
        plain_picks(response, &["first", "second"], &[&first, &second]);
    });
    let (compressed, plain) = (review::decode(&compressed), review::decode(&plain));
    assert_region_picks(&plain, &[4, 6]);
    let profile = |result: &DecodeResult| {
        review::design_operation(result.ir(), "raised-plate")["value"]["profile"].clone()
    };
    assert_eq!(profile(&plain), profile(&compressed));
    review::validate(plain);
}

#[test]
fn plain_picks_that_share_an_id_agree_or_refuse() {
    let same = changed(|response| {
        let [first, _] = overlap_faces(response, 0.004);
        plain_picks(response, &["first", "first"], &[&first, &first]);
    });
    let same = review::decode(&same);
    assert_region_picks(&same, &[4]);
    review::validate(same);

    let conflicting = changed(|response| {
        let [first, second] = overlap_faces(response, 0.004);
        plain_picks(response, &["first", "first"], &[&first, &second]);
    });
    let result = review::decode(&conflicting);
    assert!(
        result.report().losses.iter().any(|loss| {
            loss.code.to_string() == "onshape/history.not-supported"
                && loss
                    .message
                    .contains("repeats a deterministic id with conflicting boundaries")
        }),
        "{:?}",
        result.report().losses
    );
    review::validate(result);
}

#[test]
fn plain_picks_of_one_region_under_two_ids_refuse() {
    let bytes = changed(|response| {
        let [first, _] = overlap_faces(response, 0.004);
        plain_picks(response, &["first", "second"], &[&first, &first]);
    });
    let result = review::decode(&bytes);
    assert!(
        result.report().losses.iter().any(|loss| loss
            .message
            .contains("different sketch-region ids describe the same boundary")),
        "{:?}",
        result.report().losses
    );
    review::validate(result);
}

// A square plate with a round hole; gives the face query of the plate that lists the one edge
// `listed` on `side`. The stored ids of the response query stay as they are.
fn plate_face(response: &mut Value, listed: &Value, side: i64) -> Value {
    let line = |name: &str, point: [f64; 2], direction: [f64; 2]| {
        json!({"btType":"BTMSketchCurveSegment-155","entityId":name,"startParam":0.0,"endParam":0.01,
        "geometry":{"btType":"BTCurveGeometryLine-117","pntX":point[0],"pntY":point[1],
        "dirX":direction[0],"dirY":direction[1]}})
    };
    response["features"][0]["constraints"] = json!([]);
    response["features"][0]["entities"] = json!([
        line("bottom", [0.0, 0.0], [1.0, 0.0]),
        line("right", [0.01, 0.0], [0.0, 1.0]),
        line("top", [0.01, 0.01], [-1.0, 0.0]),
        line("left", [0.0, 0.01], [0.0, -1.0]),
        {"btType":"BTMSketchCurve-4","entityId":"hole","geometry":{
            "btType":"BTCurveGeometryCircle-115","xCenter":0.005,"yCenter":0.005,
            "radius":0.002,"xDir":1.0,"yDir":0.0}},
    ]);
    let mut face = query::resolved(selected(response)).unwrap();
    let operation = face["operationId"][0]
        .as_str()
        .unwrap()
        .strip_suffix(".imprint")
        .unwrap()
        .to_owned();
    let mut edge = json!({"entityType":"EDGE","historyType":"CREATION","queryType":"IMPRINT",
        "operationId":[format!("{operation}.imprint")],
        "derivedFrom":{"entityType":"EDGE","historyType":"CREATION","queryType":"SKETCH_ENTITY",
        "operationId":[format!("{operation}.wireOp")],"sketchEntityId":"bottom"}});
    if let Some(name) = listed.as_str() {
        edge["derivedFrom"]["sketchEntityId"] = json!(name);
    } else {
        edge["derivedFrom"] = listed.clone();
    }
    face["disambiguationData"][0]["entities"] = json!([[edge, side]]);
    face
}

fn region_refused(result: &DecodeResult, reason: &str) -> bool {
    result.report().losses.iter().any(|l| {
        l.code.to_string() == "onshape/history.not-supported" && l.message.contains(reason)
    })
}

fn has_loss(result: &DecodeResult, code: OnshapeLossCode) -> bool {
    result.report().losses.iter().any(|loss| code.matches(loss))
}

// The query lists one whole edge of the plate outline. The face on the inner side of that edge
// is the plate with the hole; the outer side is no face.
#[test]
fn a_region_query_that_lists_one_whole_loop_edge_selects_the_face_inside_the_loop() {
    for side in [1_i64, -1] {
        let bytes = changed(|response| {
            let face = plate_face(response, &json!("bottom"), side);
            replace_query(selected(response), &face);
        });
        let result = review::decode(&bytes);
        if side < 0 {
            assert!(
                region_refused(
                    &result,
                    "the directed sketch-region side lies outside its source loop"
                ),
                "{:?}",
                result.report().losses
            );
            continue;
        }
        let pad = review::design_operation(result.ir(), "raised-plate");
        assert_region_picks(&result, &[4]);
        let region = &pad["value"]["profile"]["picks"]["value"][0]["target"]["value"]["region"];
        assert_eq!(region["holes"].as_array().unwrap().len(), 1, "{pad}");
        assert!(
            has_loss(&result, OnshapeLossCode::RegionBoundaryInferred),
            "{:?}",
            result.report().losses
        );
        review::validate(result);
    }
}

// The plate with a hole and two curves that touch nothing: a partial arc and a line, both inside
// the face. Isolated curves do not partition the face, so the whole-loop-edge query still names
// the plate with its hole.
#[test]
fn isolated_curves_inside_the_face_of_a_whole_loop_edge_query_do_not_refuse_it() {
    let bytes = changed(|response| {
        let face = plate_face(response, &json!("bottom"), 1);
        let entities = response["features"][0]["entities"].as_array_mut().unwrap();
        entities.push(
            json!({"btType":"BTMSketchCurveSegment-155","entityId":"free-arc",
            "startParam":0.0,"endParam":1.5 * std::f64::consts::PI,
            "geometry":{"btType":"BTCurveGeometryCircle-115",
            "xCenter":0.0075,"yCenter":0.0075,"radius":0.001,"xDir":1.0}}),
        );
        entities.push(
            json!({"btType":"BTMSketchCurveSegment-155","entityId":"free-line",
            "startParam":0.0,"endParam":0.002,"geometry":{"btType":"BTCurveGeometryLine-117",
            "pntX":0.001,"pntY":0.0085,"dirX":1.0,"dirY":0.0}}),
        );
        replace_query(selected(response), &face);
    });
    let result = review::decode(&bytes);
    let pad = review::design_operation(result.ir(), "raised-plate");
    let region = &pad["value"]["profile"]["picks"]["value"][0]["target"]["value"]["region"];
    assert_eq!(region["holes"].as_array().unwrap().len(), 1, "{pad}");
    assert!(
        has_loss(&result, OnshapeLossCode::RegionBoundaryInferred),
        "{:?}",
        result.report().losses
    );
    review::validate(result);
}

// Two queries of one selection: the first names the plate face by its ids, the second stores no
// id.
#[test]
fn a_region_query_without_deterministic_ids_selects_no_region() {
    for named in [true, false] {
        let bytes = changed(|response| {
            let face = plate_face(response, &json!("bottom"), 1);
            let first = selected(response);
            replace_query(first, &face);
            first["deterministicIds"] = json!(["plate"]);
            let mut empty = first.clone();
            empty["deterministicIds"] = json!([]);
            let queries = response["features"][1]["parameters"][2]["queries"]
                .as_array_mut()
                .unwrap();
            if named {
                queries.push(empty);
            } else {
                queries[0] = empty;
            }
        });
        let result = review::decode(&bytes);
        if named {
            assert_region_picks(&result, &[4]);
            assert!(
                has_loss(&result, OnshapeLossCode::RegionQueryEmpty),
                "{:?}",
                result.report().losses
            );
            review::validate(result);
        } else {
            assert!(
                region_refused(&result, "the sketch-region selection is empty"),
                "{:?}",
                result.report().losses
            );
        }
    }
}

// Two queries of one selection give the same id. The second is a script that this reader cannot
// state.
#[test]
fn a_second_description_of_a_decoded_id_that_cannot_be_read_is_not_checked() {
    for same_id in [true, false] {
        let bytes = changed(|response| {
            let face = plate_face(response, &json!("bottom"), 1);
            let first = selected(response);
            replace_query(first, &face);
            first["deterministicIds"] = json!(["plate"]);
            let mut second = first.clone();
            second["queryString"] = json!(
                "query=makeQuery(id+\"F_1.opExtrude\",\"CAP_FACE\",EntityType.FACE,{\"disambiguationData\":[originalSetDisambiguation([])]});"
            );
            second["deterministicIds"] = json!([if same_id { "plate" } else { "other" }]);
            response["features"][1]["parameters"][2]["queries"]
                .as_array_mut()
                .unwrap()
                .push(second);
        });
        let result = review::decode(&bytes);
        if same_id {
            assert_region_picks(&result, &[4]);
            assert!(
                has_loss(&result, OnshapeLossCode::RegionAlternateUnread),
                "{:?}",
                result.report().losses
            );
            review::validate(result);
        } else {
            assert!(
                region_refused(&result, "the sketch-region query is a script outside"),
                "{:?}",
                result.report().losses
            );
        }
    }
}

// A disc with an inner circle and a stub line that ends on the disc outline. The query lists the
// disc outline with the one vertex where the stub meets it. The disc outline is the whole source
// loop, so the face is the disc with the inner circle as a hole when the stub lies outside the
// disc. A stub inside the disc divides the face, and a vertex that stores order data names more
// than one crossing; both keep a refusal.
#[test]
fn a_circle_listed_with_one_intersection_vertex_names_the_face_inside_its_loop() {
    for case in ["outside", "inside", "ordered"] {
        let bytes = changed(|response| {
            let circle = |name: &str, radius: f64| {
                json!({"btType":"BTMSketchCurve-4","entityId":name,"geometry":{
                    "btType":"BTCurveGeometryCircle-115","xCenter":0.005,"yCenter":0.005,
                    "radius":radius,"xDir":1.0,"yDir":0.0}})
            };
            let direction = if case == "inside" { -1.0 } else { 1.0 };
            response["features"][0]["entities"] = json!([
                circle("disc", 0.004),
                circle("inner", 0.001),
                {"btType":"BTMSketchCurveSegment-155","entityId":"stub","startParam":0.0,"endParam":0.002,
                "geometry":{"btType":"BTCurveGeometryLine-117","pntX":0.009,"pntY":0.005,
                "dirX":direction,"dirY":0.0}},
            ]);
            response["features"][0]["constraints"] = json!([]);
            let mut face = query::resolved(selected(response)).unwrap();
            let operation = face["operationId"][0]
                .as_str()
                .unwrap()
                .strip_suffix(".imprint")
                .unwrap()
                .to_owned();
            let source = |name: &str| {
                json!({"entityType":"EDGE","historyType":"CREATION","queryType":"SKETCH_ENTITY",
                "operationId":[format!("{operation}.wireOp")],"sketchEntityId":name})
            };
            let mut vertex = json!({"entityType":"VERTEX","historyType":"CREATION",
                "queryType":"INTERSECT","operationId":[format!("{operation}.imprint")],
                "derivedFrom":[source("disc"), source("stub")]});
            if case == "ordered" {
                vertex["disambiguationData"] = json!([{"disambiguationType":"ORDER","order":0}]);
            }
            let edge = json!({"entityType":"EDGE","historyType":"CREATION","queryType":"IMPRINT",
                "operationId":[format!("{operation}.imprint")],"derivedFrom":source("disc"),
                "disambiguationData":[{"disambiguationType":"TOPOLOGY","entities":[[vertex, -1]]}]});
            face["disambiguationData"][0]["entities"] = json!([[edge, 1]]);
            replace_query(selected(response), &face);
        });
        let result = review::decode(&bytes);
        match case {
            "ordered" => assert!(
                region_refused(
                    &result,
                    "the sketch-region intersection trimming is not supported yet"
                ),
                "{:?}",
                result.report().losses
            ),
            "inside" => assert!(
                region_refused(&result, "the sketch region has an unresolved open divider"),
                "{:?}",
                result.report().losses
            ),
            _ => {
                assert_region_picks(&result, &[1]);
                let pad = review::design_operation(result.ir(), "raised-plate");
                let region =
                    &pad["value"]["profile"]["picks"]["value"][0]["target"]["value"]["region"];
                assert_eq!(region["holes"].as_array().unwrap().len(), 1, "{pad}");
                assert!(
                    has_loss(&result, OnshapeLossCode::RegionBoundaryInferred),
                    "{:?}",
                    result.report().losses
                );
                review::validate(result);
            }
        }
    }
}

// The listed edge lies on an open chain, so the rest of the face boundary is not among the sketch
// curves.
#[test]
fn a_region_query_that_lists_one_edge_of_no_closed_loop_refuses_with_its_reason() {
    let bytes = changed(|response| {
        let face = plate_face(response, &json!("bottom"), 1);
        let entities = response["features"][0]["entities"].as_array_mut().unwrap();
        entities.retain(|entity| entity["entityId"] != "left");
        replace_query(selected(response), &face);
    });
    let result = review::decode(&bytes);
    assert!(
        region_refused(&result, "lies on no closed source loop"),
        "{:?}",
        result.report().losses
    );
}
