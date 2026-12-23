// SPDX-License-Identifier: Apache-2.0
//! Sketch region boundaries closed over the line arrangement of synthetic bundles.
#![allow(clippy::indexing_slicing)]

use super::bundle::{changed, read};
use crate::test_support::fixture;
use crate::test_support::regions as region_fixture;
use crate::test_support::review;
use cadmpeg_core::json;
#[test]
fn trimmed_listed_line_keeps_its_interval_when_an_unlisted_line_closes_the_boundary() {
    let bytes = changed(&fixture("default-plane-regions"), |path, value| {
        if !path.ends_with("features.json") {
            return;
        }
        region_fixture::frame(value, false);
        let entities = value["features"][0]["entities"].as_array_mut().unwrap();
        entities.pop();
        entities[0]["geometry"]["pntX"] = json!(-0.01);
        entities[0]["endParam"] = json!(0.04);
        entities[3]["geometry"]["pntY"] = json!(0.03);
        entities[3]["endParam"] = json!(0.04);
        entities.push(
            json!({"btType":"BTMSketchCurveSegment-155","entityId":"stem",
            "startParam":0.0,"endParam":0.005,"geometry":{"btType":"BTCurveGeometryLine-117",
            "pntX":0.02,"pntY":0.01,"dirX":-1.0,"dirY":0.0}}),
        );
        let native = value["features"][0]["featureId"].as_str().unwrap();
        let source = |name: &str| {
            json!({"entityType":"EDGE","historyType":"CREATION",
            "queryType":"SKETCH_ENTITY","operationId":[format!("{native}.wireOp")],
            "sketchEntityId":name})
        };
        let boundary = |name: &str| {
            json!({"entityType":"EDGE","historyType":"CREATION",
            "queryType":"IMPRINT","operationId":[format!("{native}.imprint")],
            "derivedFrom":source(name)})
        };
        let vertex = |name: &str| {
            json!({"entityType":"VERTEX","historyType":"CREATION",
            "queryType":"INTERSECT","operationId":[format!("{native}.imprint")],
            "derivedFrom":[source("frame0"),source(name)]})
        };
        let mut bottom = boundary("frame0");
        bottom["disambiguationData"] = json!([{"disambiguationType":"TOPOLOGY",
            "entities":[[vertex("frame3"),-1],[vertex("frame1"),1]]}]);
        let query = json!({"entityType":"FACE","historyType":"CREATION","queryType":"IMPRINT",
            "operationId":[format!("{native}.imprint")],"disambiguationData":[{
                "disambiguationType":"TOPOLOGY","entities":[[bottom,1],
                    [boundary("frame1"),1],[boundary("frame2"),1]]}]});
        value["features"][1]["parameters"][2]["queries"][0]["queryString"] =
            json!(region_fixture::query_string(&query));
    });
    let (model, report) = read(&bytes).unwrap();
    let operation = review::design_operation(&model.ir, "raised-plate");
    assert_eq!(operation["kind"], "extrude", "{:?}", report.losses());
    assert!(report
        .losses()
        .iter()
        .any(|l| l.code.as_deref() == Some("onshape/sketch.region-boundary-inferred")));
    assert!(report
        .losses()
        .iter()
        .any(|l| l.code.as_deref() == Some("onshape/sketch.region-arrangement-assumed")));
    let outer = operation["value"]["profile"]["picks"]["value"][0]["target"]["value"]["region"]
        ["outer"]
        .as_array()
        .unwrap();
    assert_eq!(outer.len(), 4);
    let right = crate::reader::id("entity", "drawn-profile/frame1");
    let listed_right = outer
        .iter()
        .find(|edge| edge["entity"].as_str() == Some(right.as_str()))
        .unwrap();
    assert!(listed_right.get("fragment").is_none());
    assert!(outer
        .iter()
        .any(|edge| edge.get("fragment").is_some_and(|f| !f.is_null())));
}
