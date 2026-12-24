// SPDX-License-Identifier: Apache-2.0
use super::*;

/// The square frame with a strip that shares its lower left corner. The strip runs along part of
/// the frame bottom and left lines and crosses the right frame line, so four lines end at the
/// corner and lines overlap.
fn tied_strip(value: &mut Value, regions: usize, keep_hole: bool, edit: impl Fn(&mut Vec<Value>)) {
    let entities = value["features"][0]["entities"].as_array_mut().unwrap();
    if !keep_hole {
        entities.pop();
    }
    for (i, (x, y, dx, dy, length)) in [
        (0.0, 0.0, 1.0, 0.0, 0.03),
        (0.03, 0.0, 0.0, 1.0, 0.005),
        (0.03, 0.005, -1.0, 0.0, 0.03),
        (0.0, 0.005, 0.0, -1.0, 0.005),
    ]
    .into_iter()
    .enumerate()
    {
        entities.push(
            json!({"btType":"BTMSketchCurveSegment-155","entityId":format!("strip{i}"),
            "startParam":0.0,"endParam":length,"geometry":{"btType":"BTCurveGeometryLine-117",
            "pntX":x,"pntY":y,"dirX":dx,"dirY":dy}}),
        );
    }
    edit(entities);
    let ids: Vec<_> = (0..regions).map(|i| format!("region{i}")).collect();
    value["features"][1]["parameters"][2]["queries"][0]["deterministicIds"] = json!(ids);
}

fn tied_target(report: &Report, model: &Model) -> String {
    let operation = review::design_operation(&model.ir, "raised-plate");
    assert_eq!(operation["kind"], "extrude", "{:?}", report.losses());
    operation["value"]["profile"]["picks"]["value"][0]["target"]["kind"]
        .as_str()
        .unwrap()
        .to_owned()
}

#[test]
fn tied_source_loops_with_one_id_per_bounded_face_select_the_sketch() {
    let bytes = filtered_region_bytes(|value| tied_strip(value, 3, false, |_| {}));
    let (model, report) = read(&bytes).unwrap();
    assert_eq!(tied_target(&report, &model), "sketch");
    assert!(!filtered_refusal(&report, "tied source-loop"));
    assert!(
        report
            .losses()
            .iter()
            .any(|loss| loss.code.as_deref() == Some("onshape/sketch.region-tied-loops-assumed")),
        "{:?}",
        report.losses()
    );
}

#[test]
fn tied_source_loops_with_an_arc_select_the_sketch() {
    let bytes = filtered_region_bytes(|value| {
        tied_strip(value, 4, false, |entities| {
            // The half circle over the frame top line.
            entities.push(
                json!({"btType":"BTMSketchCurveSegment-155","entityId":"cap",
                "startParam":0.0,"endParam":std::f64::consts::PI,"geometry":{
                "btType":"BTCurveGeometryCircle-115","radius":0.01,"xCenter":0.01,
                "yCenter":0.02,"xDir":1.0}}),
            );
        });
    });
    let (model, report) = read(&bytes).unwrap();
    assert_eq!(tied_target(&report, &model), "sketch");
}

#[test]
fn tied_source_loops_with_another_id_count_keep_the_extrude_native() {
    for regions in [2, 4] {
        let bytes = filtered_region_bytes(|value| tied_strip(value, regions, false, |_| {}));
        let (_, report) = read(&bytes).unwrap();
        assert!(
            filtered_refusal(&report, "do not match the bounded faces"),
            "{:?}",
            report.losses()
        );
    }
}

#[test]
fn tied_source_loops_without_stored_ids_keep_the_extrude_native() {
    let bytes = filtered_region_bytes(|value| tied_strip(value, 0, false, |_| {}));
    let (_, report) = read(&bytes).unwrap();
    assert!(
        filtered_refusal(&report, "tied source-loop connections"),
        "{:?}",
        report.losses()
    );
}

#[test]
fn tied_source_loops_with_a_dangling_line_keep_the_extrude_native() {
    let dangling = filtered_region_bytes(|value| {
        tied_strip(value, 3, false, |entities| {
            entities.push(
                json!({"btType":"BTMSketchCurveSegment-155","entityId":"dangling",
                "startParam":0.0,"endParam":0.003,"geometry":{"btType":"BTCurveGeometryLine-117",
                "pntX":0.01,"pntY":0.02,"dirX":0.0,"dirY":-1.0}}),
            );
        });
    });
    let (_, report) = read(&dangling).unwrap();
    assert!(
        filtered_refusal(&report, "no other curve meets"),
        "{:?}",
        report.losses()
    );
}

#[test]
fn tied_source_loops_around_another_loop_keep_the_extrude_native() {
    let bytes = filtered_region_bytes(|value| tied_strip(value, 4, true, |_| {}));
    let (_, report) = read(&bytes).unwrap();
    assert!(
        filtered_refusal(&report, "one loop inside another"),
        "{:?}",
        report.losses()
    );
}

#[test]
fn tied_source_loops_in_separate_nets_select_the_sketch() {
    let bytes = filtered_region_bytes(|value| {
        tied_strip(value, 4, false, |entities| {
            for (i, (x, y, dx, dy)) in [
                (0.1, 0.0, 1.0, 0.0),
                (0.11, 0.0, 0.0, 1.0),
                (0.11, 0.01, -1.0, 0.0),
                (0.1, 0.01, 0.0, -1.0),
            ]
            .into_iter()
            .enumerate()
            {
                entities.push(json!({"btType":"BTMSketchCurveSegment-155",
                    "entityId":format!("apart{i}"),"startParam":0.0,"endParam":0.01,
                    "geometry":{"btType":"BTCurveGeometryLine-117",
                    "pntX":x,"pntY":y,"dirX":dx,"dirY":dy}}));
            }
        });
    });
    let (model, report) = read(&bytes).unwrap();
    assert_eq!(tied_target(&report, &model), "sketch");
}

#[test]
fn tied_source_loops_bridged_to_an_inner_loop_keep_the_extrude_native() {
    let bytes = filtered_region_bytes(|value| {
        let entities = value["features"][0]["entities"].as_array_mut().unwrap();
        entities.pop();
        let side = 0.01;
        let diagonal = 0.005 * std::f64::consts::SQRT_2;
        let half = std::f64::consts::FRAC_1_SQRT_2;
        for (i, (x, y, dx, dy, length)) in [
            (0.005, 0.005, 1.0, 0.0, side),
            (0.015, 0.005, 0.0, 1.0, side),
            (0.015, 0.015, -1.0, 0.0, side),
            (0.005, 0.015, 0.0, -1.0, side),
            (0.0, 0.0, half, half, diagonal),
        ]
        .into_iter()
        .enumerate()
        {
            entities.push(json!({"btType":"BTMSketchCurveSegment-155",
                "entityId":format!("inner{i}"),"startParam":0.0,"endParam":length,
                "geometry":{"btType":"BTCurveGeometryLine-117",
                "pntX":x,"pntY":y,"dirX":dx,"dirY":dy}}));
        }
        value["features"][1]["parameters"][2]["queries"][0]["deterministicIds"] =
            json!(["region0", "region1"]);
    });
    let (_, report) = read(&bytes).unwrap();
    assert!(
        filtered_refusal(&report, "bounds no face"),
        "{:?}",
        report.losses()
    );
    assert!(!report
        .losses()
        .iter()
        .any(|loss| loss.code.as_deref() == Some("onshape/sketch.region-tied-loops-assumed")));
}
