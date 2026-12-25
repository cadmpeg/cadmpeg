// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::indexing_slicing)]
use super::*;
use cadmpeg_core::json;
use std::f64::consts::{FRAC_PI_2, PI};

fn point(id: &str, x: f64, y: f64) -> Value {
    json!({"jsonType":"BTSketchPointInfo","sketchEntityType":"skPoint","sketchEntityId":id,
        "isConstruction":false,"entitySolveStatus":"WELL_DEFINED",
        "position2d":{"btType":"BTVector2d-1812","x":x,"y":y}})
}

fn segment(shape: &str, start: f64, end: f64, geometry: &Value) -> Value {
    json!({"jsonType":"BTSketchCurveSegmentInfo","sketchEntityType":shape,"sketchEntityId":"curve",
        "startPointId":"curve.start","endPointId":"curve.end","startParameter":start,
        "endParameter":end,"geometry":geometry})
}

fn listed_segment(start: f64, end: f64, geometry: &Value) -> Value {
    json!({"btType":"BTMSketchCurveSegment-155","entityId":"curve","startPointId":"curve.start",
        "endPointId":"curve.end","startParam":start,"endParam":end,"isConstruction":true,
        "geometry":geometry})
}

fn applied(listed: &Value, solved: &[Value], suppressed: bool) -> (Value, Report) {
    let mut history = json!({"features":[{"btType":"BTMSketch-151","featureId":"sketch",
        "suppressed":suppressed,"entities":[listed]}]});
    let response = json!({"sketches":[{"featureId":"sketch","entities":solved}]});
    let mut report = Report::default();
    apply(&mut history, &response, &mut report);
    (history["features"][0]["entities"][0].clone(), report)
}

fn close(value: &Value, expected: f64) -> bool {
    (value.as_f64().unwrap() - expected).abs() < 1e-12
}

fn charged(report: &Report) -> usize {
    report
        .notes
        .iter()
        .filter(|note| OnshapeLossCode::SketchSolutionUnread.matches(note))
        .count()
}

#[test]
fn a_circle_takes_the_solved_center_and_radius_and_keeps_its_role() {
    let listed = json!({"btType":"BTMSketchCurve-4","entityId":"curve","centerId":"curve.center",
        "isConstruction":true,"geometry":{"btType":"BTCurveGeometryCircle-115","clockwise":false,
        "radius":0.0,"xCenter":0.0,"yCenter":0.041,"xDir":1.0,"yDir":0.0}});
    let solved = json!({"jsonType":"BTSketchCurveInfo","sketchEntityType":"skCircle",
        "sketchEntityId":"curve","centerId":"curve.center","isConstruction":false,
        "geometry":{"clockWise":false,"center2d":{"x":0.01,"y":0.03},"radius":0.002}});
    let (entity, report) = applied(&listed, &[solved], false);
    assert!(close(&entity["geometry"]["radius"], 0.002));
    assert!(close(&entity["geometry"]["xCenter"], 0.01));
    assert!(close(&entity["geometry"]["yCenter"], 0.03));
    assert_eq!(entity["isConstruction"], true);
    assert_eq!(charged(&report), 0);
}

#[test]
fn a_line_and_a_point_take_the_solved_position() {
    let (entity, _) = applied(
        &listed_segment(
            0.0,
            0.02,
            &json!({"btType":"BTCurveGeometryLine-117","pntX":0.0,"pntY":0.0,"dirX":1.0,"dirY":0.0}),
        ),
        &[segment(
            "skLineSegment",
            -0.01,
            0.03,
            &json!({"position2d":{"x":0.001,"y":0.002},"direction2d":{"x":0.0,"y":1.0}}),
        )],
        false,
    );
    for (key, expected) in [
        ("pntX", 0.001),
        ("pntY", 0.002),
        ("dirX", 0.0),
        ("dirY", 1.0),
    ] {
        assert!(close(&entity["geometry"][key], expected), "{key}");
    }
    assert!(close(&entity["startParam"], -0.01) && close(&entity["endParam"], 0.03));

    let listed = json!({"btType":"BTMSketchPoint-158","entityId":"curve","x":0.0,"y":0.0});
    let (entity, _) = applied(&listed, &[point("curve", 0.004, -0.005)], false);
    assert!(close(&entity["x"], 0.004) && close(&entity["y"], -0.005));
}

#[test]
fn an_arc_takes_its_angles_from_the_solved_ends_in_both_senses() {
    for clockwise in [false, true] {
        let sense = if clockwise { -1.0 } else { 1.0 };
        let axis = FRAC_PI_2;
        let (center, radius) = ([0.01, 0.02], 0.005);
        // Solved: from 200 degrees through 230 degrees, counted from the listed axis.
        let angles = [200.0_f64, 430.0].map(f64::to_radians);
        let end = |angle: f64| {
            let angle = axis + sense * angle;
            [
                center[0] + radius * angle.cos(),
                center[1] + radius * angle.sin(),
            ]
        };
        let [[ax, ay], [bx, by]] = angles.map(end);
        let (entity, report) = applied(
            &listed_segment(
                190.0_f64.to_radians(),
                400.0_f64.to_radians(),
                &json!({"btType":"BTCurveGeometryCircle-115","clockwise":clockwise,"radius":0.004,
                    "xCenter":0.0,"yCenter":0.0,"xDir":0.0,"yDir":1.0}),
            ),
            &[
                point("curve.start", ax, ay),
                point("curve.end", bx, by),
                // The solved parameters count from another axis.
                segment(
                    "skArc",
                    0.0,
                    angles[1] - angles[0],
                    &json!({"center2d":{"x":center[0],"y":center[1]},"radius":radius,"clockWise":clockwise}),
                ),
            ],
            false,
        );
        assert!(close(&entity["startParam"], angles[0]), "{entity}");
        assert!(close(&entity["endParam"], angles[1]), "{entity}");
        assert!(close(&entity["geometry"]["radius"], radius));
        assert_eq!(charged(&report), 0);
    }
}

#[test]
fn an_arc_without_solved_ends_or_with_the_other_sense_keeps_the_listed_geometry() {
    for (sense, ends) in [(true, true), (false, false)] {
        let listed = listed_segment(
            0.0,
            1.0,
            &json!({"btType":"BTCurveGeometryCircle-115","clockwise":false,"radius":0.004,
                "xCenter":0.0,"yCenter":0.0,"xDir":1.0,"yDir":0.0}),
        );
        let mut solved = vec![segment(
            "skArc",
            0.0,
            1.0,
            &json!({"center2d":{"x":0.0,"y":0.0},"radius":0.009,"clockWise":sense}),
        )];
        if ends {
            solved.extend([
                point("curve.start", 0.009, 0.0),
                point("curve.end", 0.0, 0.009),
            ]);
        }
        let (entity, report) = applied(&listed, &solved, false);
        assert_eq!(entity, listed);
        assert_eq!(charged(&report), 1);
    }
}

#[test]
fn an_elliptical_arc_moves_only_while_the_listed_radii_reach_its_solved_ends() {
    for (minor, moves) in [(0.002, true), (0.0025, false)] {
        let listed = listed_segment(
            0.0,
            1.0,
            &json!({"btType":"BTCurveGeometryEllipse-1189","clockwise":false,"radius":0.004,
                "minorRadius":minor,"xCenter":0.0,"yCenter":0.0,"xDir":1.0,"yDir":0.0}),
        );
        let solved = [
            point("curve.start", 0.014, 0.02),
            point("curve.end", 0.01, 0.022),
            segment(
                "skEllipticalArc",
                0.0,
                FRAC_PI_2,
                &json!({"center2d":{"x":0.01,"y":0.02},"majorAxis2d":{"x":1.0,"y":0.0}}),
            ),
        ];
        let (entity, report) = applied(&listed, &solved, false);
        if moves {
            assert!(close(&entity["geometry"]["xCenter"], 0.01));
            assert!(close(&entity["endParam"], FRAC_PI_2));
        } else {
            assert_eq!(entity, listed);
        }
        assert_eq!(charged(&report), usize::from(!moves));
    }
}

#[test]
fn a_spline_keeps_its_control_points_with_a_loss_whether_or_not_its_ends_agree() {
    for end in [0.01, 0.011] {
        let listed = listed_segment(
            0.0,
            1.0,
            &json!({"btType":"BTCurveGeometrySpline-118","controlPoints":[0.0,0.0,0.005,0.004,0.01,0.0]}),
        );
        let solved = [
            point("curve.start", 0.0, 0.0),
            point("curve.end", end, 0.0),
            json!({"jsonType":"BTSketchCurveSegmentInfo","sketchEntityType":"skSplineSegment",
                "sketchEntityId":"curve","startPointId":"curve.start","endPointId":"curve.end"}),
        ];
        let (entity, report) = applied(&listed, &solved, false);
        assert_eq!(entity, listed);
        assert_eq!(charged(&report), 1);
    }
}

#[test]
fn a_half_ellipse_moves_and_charges_the_radius_that_its_ends_do_not_reach() {
    let listed = listed_segment(
        0.0,
        1.0,
        &json!({"btType":"BTCurveGeometryEllipse-1189","clockwise":false,"radius":0.004,
            "minorRadius":0.002,"xCenter":0.0,"yCenter":0.0,"xDir":1.0,"yDir":0.0}),
    );
    let solved = [
        point("curve.start", 0.014, 0.02),
        point("curve.end", 0.006, 0.02),
        segment(
            "skEllipticalArc",
            0.0,
            PI,
            &json!({"center2d":{"x":0.01,"y":0.02},"majorAxis2d":{"x":1.0,"y":0.0}}),
        ),
    ];
    let (entity, report) = applied(&listed, &solved, false);
    assert!(close(&entity["geometry"]["xCenter"], 0.01));
    assert!(close(&entity["endParam"], PI));
    assert_eq!(charged(&report), 1);
}

#[test]
fn text_takes_the_solved_baseline_and_height() {
    let listed = json!({"btType":"BTMSketchTextEntity-1761","entityId":"curve","text":"A",
        "baselineStartX":0.0,"baselineStartY":0.0237,"baselineDirectionX":0.0176,
        "baselineDirectionY":0.0,"ascent":0.01});
    let solved = json!({"sketchEntityType":"skText","sketchEntityId":"curve","height":0.011,
        "textString":"A","lowerLeftCornerPosition2d":{"x":0.0,"y":0.0287},
        "baselineDirection2d":{"x":0.0176,"y":0.0}});
    let (entity, report) = applied(&listed, &[solved], false);
    assert!(close(&entity["baselineStartY"], 0.0287) && close(&entity["ascent"], 0.011));
    assert_eq!(charged(&report), 0);
}

#[test]
fn a_missing_solved_entity_charges_a_loss_unless_the_sketch_is_suppressed() {
    let listed = json!({"btType":"BTMSketchPoint-158","entityId":"curve","x":0.001,"y":0.0});
    for suppressed in [false, true] {
        let (entity, report) = applied(&listed, &[], suppressed);
        assert_eq!(entity, listed);
        assert_eq!(charged(&report), usize::from(!suppressed));
    }
}

#[test]
fn a_response_without_a_solution_charges_each_active_sketch() {
    let entity = json!({"btType":"BTMSketchPoint-158","entityId":"point","x":0.001,"y":0.0});
    for response in [
        json!({"sketches":[]}),
        json!({"sketches":[{"featureId":"first"},{"featureId":"second"}]}),
        json!({"sketches":{}}),
        json!({}),
    ] {
        let sketch = |native: &str, suppressed: bool| {
            json!({"btType":"BTMSketch-151","featureId":native,"suppressed":suppressed,
                "entities":[entity]})
        };
        let mut history = json!({"features":[sketch("first", false),sketch("second", false),
            sketch("suppressed", true),{"btType":"BTMSketch-151","featureId":"empty","entities":[]}]});
        let listed = history.clone();
        let mut report = Report::default();
        apply(&mut history, &response, &mut report);
        assert_eq!(history, listed, "{response}");
        assert_eq!(charged(&report), 2, "{response}");
    }
}
