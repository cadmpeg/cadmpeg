// SPDX-License-Identifier: Apache-2.0
//! Sketch regions that ellipses and elliptical arcs bound.
#![allow(clippy::indexing_slicing, clippy::panic)]
use cadmpeg_core::json;
use serde_json::Value;

use super::bundle::{design_kinds, read};
use super::projection::replace_query;
use crate::reader::query;
use crate::test_support::projection::{changed, selected};
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::sketch::{EntityDefinition, PlanarCurve};
use cadmpeg_ir::design::selection::{BoundaryUse, PickTarget, Picks, SketchRegion};

fn extrude_region(model: &crate::reader::Model) -> &SketchRegion {
    let FeatureOperation::Extrude(extrude) = &model.ir.design.features[1].definition.operation
    else {
        panic!("expected extrude feature");
    };
    let Picks::Named(picks) = &extrude.profile.picks else {
        panic!("expected named picks");
    };
    let [pick] = picks.as_slice() else {
        panic!("expected one pick, got {}", picks.as_slice().len());
    };
    match &pick.target {
        PickTarget::SketchRegion { region, .. } => region,
        other => panic!("expected SketchRegion, got {other:?}"),
    }
}

fn assert_resolved_ellipse_region(
    model: &crate::reader::Model,
    report: &crate::test_support::Report,
) {
    assert_eq!(
        design_kinds(model),
        ["sketch", "extrude"],
        "{:?}",
        report.losses()
    );
    assert!(
        !report
            .losses()
            .iter()
            .any(|loss| loss.code.as_deref() == Some("onshape/history.design-operation-unresolved")),
        "{:?}",
        report.losses()
    );
}

#[test]
fn ellipse_regions_keep_both_curves_and_report_unresolved() {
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
    let (model, report) = read(&bytes).unwrap();
    assert_resolved_ellipse_region(&model, &report);
    let region = extrude_region(&model);
    assert_eq!(region.outer.len(), 1);
    assert!(region.outer[0].entity.as_str().ends_with("/outer"));
    assert_eq!(region.outer[0].fragment, None);
    assert_eq!(region.holes.len(), 1);
    assert_eq!(region.holes[0].len(), 1);
    assert!(region.holes[0][0].entity.as_str().ends_with("/inner"));
    assert_eq!(region.holes[0][0].fragment, None);
    let ellipses = model
        .ir
        .design
        .sketch_entities
        .iter()
        .filter(|entity| {
            matches!(
                entity.definition,
                EntityDefinition::Free(PlanarCurve::Ellipse { .. })
            )
        })
        .count();
    assert_eq!(ellipses, 2);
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
    let (model, report) = read(&bytes).unwrap();
    assert_resolved_ellipse_region(&model, &report);
    let region = extrude_region(&model);
    assert!(region.holes.is_empty());
    assert_eq!(region.outer.len(), 2);
    assert!(region
        .outer
        .iter()
        .all(|u| u.fragment.is_none() && u.reversed == Some(false)));
    assert!(region
        .outer
        .iter()
        .any(|u| u.entity.as_str().ends_with("/outer")));
    assert!(region
        .outer
        .iter()
        .any(|u| u.entity.as_str().ends_with("/chord")));
    assert!(model
        .ir
        .design
        .sketch_entities
        .iter()
        .any(|entity| match &entity.definition {
            EntityDefinition::Free(PlanarCurve::Ellipse {
                range: Some(range), ..
            }) => [range[0].get(), range[1].get()] == [0.0, span],
            _ => false,
        }));
    assert!(model
        .ir
        .design
        .sketch_entities
        .iter()
        .any(|entity| entity.id.as_str().ends_with("/chord")));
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
fn an_ellipse_stored_smaller_radius_first_keeps_its_geometry() {
    for (oval, left, right) in [
        (
            json!({"btType":"BTCurveGeometryEllipse-1189","radius":0.010,"minorRadius":0.005,"xDir":1.0}),
            [1, 0],
            [1, 0],
        ),
        (
            json!({"btType":"BTCurveGeometryEllipse-1189","radius":0.005,"minorRadius":0.010,"xDir":0.0,"yDir":-1.0}),
            [1, 1],
            [0, 0],
        ),
    ] {
        let (model, report) = read(&changed(|response| {
            cut_ellipse_region(response, &oval, left, right);
        }))
        .unwrap();
        assert_resolved_ellipse_region(&model, &report);
        let ellipse = model
            .ir
            .design
            .sketch_entities
            .iter()
            .find_map(|entity| match &entity.definition {
                EntityDefinition::Free(PlanarCurve::Ellipse { radii, .. }) => Some(radii),
                _ => None,
            })
            .unwrap();
        assert_eq!(
            ellipse.map(cadmpeg_ir::scalar::PositiveLength::get),
            [10.0, 5.0]
        );
    }
}

#[test]
fn repeated_ellipse_carrier_keeps_its_curves_and_reports_unresolved() {
    let bytes = changed(repeated_ellipse_region);
    let (model, report) = read(&bytes).unwrap();
    assert_resolved_ellipse_region(&model, &report);
    let region = extrude_region(&model);
    assert!(region.holes.is_empty());
    let oval_uses: Vec<&BoundaryUse> = region
        .outer
        .iter()
        .filter(|u| u.entity.as_str().ends_with("/oval"))
        .collect();
    assert_eq!(oval_uses.len(), 2);
    let mut fragments: Vec<(u32, u32)> = oval_uses
        .iter()
        .map(|u| {
            let f = u.fragment.expect("cut ellipse fragment");
            (f.index, f.count)
        })
        .collect();
    fragments.sort_unstable();
    assert_eq!(fragments, [(1, 4), (3, 4)]);
    for name in ["/oval", "/upper", "/lower"] {
        assert!(model
            .ir
            .design
            .sketch_entities
            .iter()
            .any(|entity| entity.id.as_str().ends_with(name)));
    }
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
        let (model, report) = super::bundle::read(&bytes).unwrap();
        assert_eq!(
            super::bundle::design_kinds(&model),
            ["sketch", "unresolved:extrude"]
        );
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
