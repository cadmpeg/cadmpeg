// SPDX-License-Identifier: Apache-2.0
//! Saved views, which no drawing record lists.

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::examples::unit_cube;
use cadmpeg_ir::pmi::PmiTarget;
use cadmpeg_ir::scalar::PositiveLength;
use cadmpeg_ir::CadIr;
use serde_json::Value;

use super::{charged, drawing, named, near, read, view, write, write_loose};
use crate::loss::StepLossCode;
use crate::StepSchema;

const EDITIONS: [StepSchema; 3] = [
    StepSchema::Ap242Edition1,
    StepSchema::Ap242Edition2,
    StepSchema::Ap242Edition3,
];

fn saved(views: &[(&str, Value)]) -> CadIr {
    let mut ir = unit_cube().expect("unit cube fixture is admitted");
    let drawings = views.iter().map(|(name, view)| drawing(name, view));
    ir.model.drawings = drawings.collect();
    let drawings = &mut ir.model.drawings;
    drawings.sort_by(|left, right| left.id.cmp(&right.id));
    ir
}

fn views() -> CadIr {
    let ir = unit_cube().expect("unit cube fixture is admitted");
    let body = ir.geometry.bodies[0].id.as_str();
    let shows = cadmpeg_core::json!([{"entity": {"kind": "body", "body": body}}]);
    saved(&[
        (
            "Parallel",
            cadmpeg_core::json!({"kind": "view", "shows": shows,
                "direction": [0.6, 0.0, 0.8], "x_direction": [0.0, 1.0, 0.0],
                "origin": {"x": 5.0, "y": 1.0, "z": 5.0}, "edge_classes": {}, "curves": []}),
        ),
        (
            "Perspective",
            cadmpeg_core::json!({"kind": "view", "shows": shows,
                "direction": [0.0, -1.0, 0.0], "x_direction": [1.0, 0.0, 0.0],
                "origin": {"x": 5.0, "y": 1.0, "z": 5.0}, "perspective": 80.0,
                "edge_classes": {}, "curves": []}),
        ),
        (
            "Section",
            cadmpeg_core::json!({"kind": "view", "shows": shows,
                "direction": [0.0, 0.0, 1.0], "x_direction": [1.0, 0.0, 0.0],
                "origin": {"x": 2.0, "y": 3.0, "z": 4.0}, "edge_classes": {}, "curves": [],
                "derivation": {"kind": "section", "origin": {"x": 0.0, "y": 0.0, "z": 0.5},
                    "normal": [0.0, 0.0, 1.0]}}),
        ),
    ])
}

fn plain() -> Value {
    cadmpeg_core::json!({"kind": "view", "shows": [], "direction": [0.0, 0.0, 1.0],
        "x_direction": [1.0, 0.0, 0.0], "edge_classes": {}, "curves": []})
}

#[track_caller]
fn agree(stated: &CadIr, back: &CadIr) {
    assert_eq!(back.model.drawings.len(), stated.model.drawings.len());
    for drawing in &stated.model.drawings {
        let name = drawing.name.as_deref().expect("name");
        let (stated, read) = (view(stated, name), view(back, name));
        for (stated, read) in [
            (stated.direction, read.direction),
            (stated.x_direction, read.x_direction),
        ] {
            near(read.expect(name).as_raw(), stated.expect(name).as_raw());
        }
        let points = [stated.origin, read.origin].map(|origin| {
            let origin = origin.expect(name).get();
            [origin.x, origin.y, origin.z]
        });
        near(&points[1], &points[0]);
        let distances = [stated, read].map(|view| view.perspective.map(PositiveLength::get));
        assert_eq!(distances[0].is_some(), distances[1].is_some());
        if let [Some(stated), Some(read)] = distances {
            near(&[read], &[stated]);
        }
        assert_eq!(read.derivation, stated.derivation, "{name}");
        assert_eq!(read.scale, None);
        assert!(
            matches!(&read.shows[..], [shown] if matches!(shown.entity, PmiTarget::Body { .. })),
            "{name}: {:?}",
            read.shows
        );
    }
}

#[test]
fn saved_views_read_back_and_write_again() {
    for schema in EDITIONS {
        let ir = views();
        let (text, _) = write(&ir, schema);
        let back = read(&text);
        agree(&ir, &back);
        assert_eq!(back.geometry.bodies.len(), ir.geometry.bodies.len());
        let (text, _) = write(&back, schema);
        agree(&ir, &read(&text));
    }
}

#[test]
fn a_saved_view_with_no_origin_is_written_with_an_assumed_one() {
    let ir = saved(&[("Top", plain())]);
    let (text, report) = write(&ir, StepSchema::Ap242Edition2);
    let messages = charged(&report, StepLossCode::DrawingCameraAssumed);
    assert_eq!(messages.len(), 2, "{messages:#?}");
    assert_eq!(view(&read(&text), "Top").origin, None);
}

#[test]
fn views_with_one_name_have_draughting_models_with_different_names() {
    let mut ir = saved(&[("A", plain()), ("B", plain()), ("C", plain())]);
    for drawing in &mut ir.model.drawings {
        drawing.name = Some(" Front ".to_owned());
    }
    ir.model.drawings[0].name = Some("Front".to_owned());
    ir.model.drawings[2].name = None;
    let unnamed = ir.model.drawings[2].id.as_str().to_owned();
    let (text, report) = write(&ir, StepSchema::Ap242Edition2);
    let (exchange, _) =
        crate::test_support::with_service_context(text.as_bytes(), crate::parse::parse_inner)
            .expect("exchange");
    let models = exchange.entities("DRAUGHTING_MODEL");
    let names = models.map(|(_, model)| format!("{:?}", model.partials[0].parameters[0]));
    let names = names.collect::<Vec<_>>();
    let mut unique = names.clone();
    unique.sort();
    unique.dedup();
    assert_eq!((names.len(), unique.len()), (3, 3), "{names:?}");
    let back = read(&text);
    let named = back.model.drawings.iter();
    let named = named.filter(|drawing| drawing.name.as_deref().map(str::trim) == Some("Front"));
    assert_eq!(named.count(), 2);
    let made_up = back.model.drawings.iter();
    let made_up = made_up.filter(|drawing| drawing.name.as_deref() == Some("unnamed view 1"));
    assert_eq!(made_up.count(), 1);
    let reduced = charged(&report, StepLossCode::DrawingReduced);
    assert_eq!(reduced.len(), 1, "{reduced:#?}");
    assert!(reduced[0].contains(&unnamed), "{reduced:#?}");
}

#[test]
fn a_default_and_a_hidden_view_read_back() {
    let mut ir = saved(&[("Default", plain()), ("Hidden", plain())]);
    let option = NativeOption::Bool(Dimension::Literal(true));
    let key = cadmpeg_ir::codec_name!("step:default_view");
    ir.model.drawings[0].source_settings.insert(key, option);
    ir.model.drawings[1].visible = Some(false);
    let (text, report) = write(&ir, StepSchema::Ap242Edition2);
    assert_eq!(
        charged(&report, StepLossCode::DrawingReduced),
        Vec::<&str>::new()
    );
    let (exchange, _) =
        crate::test_support::with_service_context(text.as_bytes(), crate::parse::parse_inner)
            .expect("exchange");
    let defaults = exchange.entities("DEFAULT_MODEL_GEOMETRIC_VIEW");
    let defaults = defaults.collect::<Vec<_>>();
    let [(_, default)] = defaults.as_slice() else {
        panic!("{defaults:#?}");
    };
    let values = &default.partials[0].parameters;
    assert_eq!(values.len(), 8);
    assert_eq!(values[4], values[0]);
    for (index, value) in [
        (1, crate::parse::Value::Omitted),
        (5, crate::parse::Value::Omitted),
        (7, crate::parse::Value::Derived),
    ] {
        assert_eq!(values[index], value, "attribute {index}");
    }
    let back = read(&text);
    for (name, default, visible) in [("Default", true, None), ("Hidden", false, Some(false))] {
        let drawing = named(&back, name);
        assert_eq!(
            drawing.source_settings,
            named(&ir, name).source_settings,
            "{name}"
        );
        assert_eq!(drawing.source_settings.is_empty(), !default);
        assert_eq!(drawing.visible, visible);
    }
}

#[test]
fn a_saved_view_that_states_no_axes_is_charged() {
    let bare = cadmpeg_core::json!({"kind": "view", "shows": [], "edge_classes": {}, "curves": []});
    let ir = saved(&[("Bare", bare)]);
    let (text, report) = write(&ir, StepSchema::Ap242Edition2);
    assert!(!text.contains("MODEL_GEOMETRIC_VIEW"));
    let messages = charged(&report, StepLossCode::DrawingPresentationRecordsOmitted);
    assert_eq!(messages.len(), 1);
}

#[test]
fn a_target_with_no_saved_views_names_each() {
    for schema in [
        StepSchema::Ap203Edition1,
        StepSchema::Ap203Edition2,
        StepSchema::Ap214,
    ] {
        for drawing in views().model.drawings {
            let mut ir = views();
            ir.model.drawings = vec![drawing];
            let (text, report) = write(&ir, schema);
            assert!(!text.contains("CAMERA_MODEL_D3"));
            assert_eq!(
                charged(&report, StepLossCode::DrawingPresentationRecordsOmitted).len(),
                1
            );
        }
    }
}

#[test]
fn a_hidden_body_keeps_its_saved_view_targets() {
    let mut ir = views();
    ir.geometry.bodies[0].visible = Some(false);
    let (text, report) = write(&ir, StepSchema::Ap242Edition2);
    assert!(charged(&report, StepLossCode::DrawingReduced).is_empty());
    let back = read(&text);
    agree(&ir, &back);
    assert_eq!(back.geometry.bodies[0].visible, Some(false));
}

#[test]
fn an_unwritten_saved_view_target_is_charged() {
    for entity in [
        cadmpeg_core::json!({"kind": "body", "body": "test:model:body#missing"}),
        cadmpeg_core::json!({"kind": "product", "product": "test:model:product-definition#missing"}),
        cadmpeg_core::json!({"kind": "occurrence", "occurrence": "test:model:occurrence#missing"}),
        cadmpeg_core::json!({"kind": "feature", "feature": "test:model:feature#missing"}),
    ] {
        let mut definition = plain();
        definition["shows"] = cadmpeg_core::json!([{"entity": entity}]);
        let ir = saved(&[("Missing", definition)]);
        let (text, report) = write_loose(&ir);
        assert!(!charged(&report, StepLossCode::DrawingReduced).is_empty());
        assert!(view(&read(&text), "Missing").shows.is_empty());
    }
}

#[test]
fn a_historical_saved_view_target_is_not_written_as_current() {
    let ir = unit_cube().expect("unit cube fixture is admitted");
    let body = ir.geometry.bodies[0].id.as_str();
    let mut definition = plain();
    definition["shows"] = cadmpeg_core::json!([{
        "entity": {"kind": "body", "body": body},
        "state": {"of": {"kind": "tool", "value": "test:model:feature#tool"}},
    }]);
    let ir = saved(&[("Historical", definition)]);
    let (text, report) = write_loose(&ir);
    assert_eq!(charged(&report, StepLossCode::DrawingReduced).len(), 1);
    assert!(view(&read(&text), "Historical").shows.is_empty());
}

#[test]
fn a_saved_camera_with_lengths_outside_the_finite_range_is_charged() {
    for [x, y, z] in [[0.0, 0.0, 1.0e308], [1.0e308, 1.0e308, 0.0]] {
        let mut definition = plain();
        definition["origin"] = cadmpeg_core::json!({"x": x, "y": y, "z": z});
        let ir = saved(&[("Distant", definition)]);
        let (text, report) = write(&ir, StepSchema::Ap242Edition2);
        assert!(!text.contains("MODEL_GEOMETRIC_VIEW"));
        assert!(!text.contains("CAMERA_MODEL_D3"));
        assert_eq!(
            charged(&report, StepLossCode::DrawingPresentationRecordsOmitted).len(),
            1
        );
    }
}

#[test]
fn only_one_default_view_of_a_shape_is_written() {
    let mut ir = saved(&[("First", plain()), ("Second", plain())]);
    for drawing in &mut ir.model.drawings {
        drawing.source_settings.insert(
            cadmpeg_ir::codec_name!("step:default_view"),
            NativeOption::Bool(Dimension::Literal(true)),
        );
    }
    let (text, report) = write(&ir, StepSchema::Ap242Edition2);
    assert_eq!(text.matches(" = DEFAULT_MODEL_GEOMETRIC_VIEW(").count(), 1);
    assert_eq!(charged(&report, StepLossCode::DrawingReduced).len(), 1);
    let back = read(&text);
    assert_eq!(back.model.drawings.len(), 2);
    assert_eq!(
        back.model
            .drawings
            .iter()
            .filter(|drawing| !drawing.source_settings.is_empty())
            .count(),
        1
    );
}

#[test]
fn a_zero_distance_perspective_camera_is_not_invented_on_write() {
    let ir = views();
    let (text, _) = write(&ir, StepSchema::Ap242Edition2);
    let eye = "CARTESIAN_POINT('',(0.,0.,80.))";
    assert_eq!(text.matches(eye).count(), 1);
    let text = text.replace(eye, "CARTESIAN_POINT('',(0.,0.,0.))");
    let decoded = crate::test_support::exchange::decode_source(text);
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == StepLossCode::DrawingFactUnstated.kind()));
    let source = named(decoded.ir(), "Perspective");
    let mut ir = decoded.ir().clone();
    ir.model.drawings = vec![source.clone()];
    let (text, report) = write(&ir, StepSchema::Ap242Edition2);
    assert!(!text.contains("MODEL_GEOMETRIC_VIEW"));
    assert_eq!(
        charged(&report, StepLossCode::DrawingPresentationRecordsOmitted).len(),
        1
    );
}

#[test]
fn a_saved_view_name_uses_step_text_encoding() {
    let mut ir = saved(&[("Text", plain())]);
    ir.model.drawings[0].name = Some("Vue é α 日本".to_owned());
    let (text, _) = write(&ir, StepSchema::Ap242Edition2);
    assert_eq!(
        read(&text).model.drawings[0].name,
        ir.model.drawings[0].name
    );
}
