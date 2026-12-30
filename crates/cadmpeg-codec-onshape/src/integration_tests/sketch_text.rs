// SPDX-License-Identifier: Apache-2.0
use cadmpeg_core::json;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::ops::sketch::{DefiningRole, EntityDefinition, EntityForm, PlanarCurve};

use crate::test_support::fixture;
use crate::test_support::review::{decode, edit};

fn bundle(missing_text: bool) -> Vec<u8> {
    edit(&fixture("plate-fillet"), |path, document| {
        if path != "partstudios/studio/features.json" {
            return;
        }
        let mut text = json!({"btType":"BTMSketchTextEntity-1761", "entityId":"label",
            "text":"SIZE", "fontName":"Arial", "baselineStartX":0.002,
            "baselineStartY":0.003, "baselineDirectionX":0.0, "baselineDirectionY":1.0,
            "ascent":0.004, "isConstruction":true,
            "parameters":[{"parameterId":"textOption","value":true}], "controlBoxIds":["box"]});
        if missing_text {
            text.as_object_mut().unwrap().remove("text");
        }
        document["features"][0]["entities"]
            .as_array_mut()
            .unwrap()
            .push(text);
    })
}

#[test]
fn sketch_text_keeps_rectangle_and_projects_content_and_anchor() {
    let result = decode(&bundle(false));
    let entities = &result.ir().design.sketch_entities;
    assert_eq!(
        entities
            .iter()
            .filter(|entity| matches!(
                entity.definition,
                EntityDefinition::Free(PlanarCurve::Line { .. })
            ))
            .count(),
        4
    );
    let entity = entities
        .iter()
        .find(|entity| {
            matches!(&entity.definition,
        EntityDefinition::Defined { form, .. } if matches!(form.as_ref(), EntityForm::Text(_)))
        })
        .unwrap();
    assert_eq!(entity.construction, Some(true));
    let EntityDefinition::Defined { form, .. } = &entity.definition else {
        panic!("unexpected branch")
    };
    let EntityForm::Text(text) = form.as_ref() else {
        panic!("unexpected branch")
    };
    assert_eq!(text.text.content.as_str(), "SIZE");
    assert_eq!(text.text.font.as_ref().unwrap().as_str(), "Arial");
    let Some(Dimension::Literal(height)) = &text.text.height else {
        panic!("unexpected branch")
    };
    assert!((height.get() - 4.0).abs() < 1e-12);
    let Some(Dimension::Literal(angle)) = &text.text.angle else {
        panic!("unexpected branch")
    };
    assert!((angle.get() - std::f64::consts::FRAC_PI_2).abs() < 1e-12);
    let anchor = entities
        .iter()
        .find(|point| {
            point
                .roles
                .iter()
                .any(|role| role.of == entity.id && matches!(role.role, DefiningRole::Anchor))
        })
        .unwrap();
    let EntityDefinition::Free(PlanarCurve::Point(point)) = &anchor.definition else {
        panic!("unexpected branch")
    };
    assert!((point.as_raw().u - 2.0).abs() < 1e-12);
    assert!((point.as_raw().v - 3.0).abs() < 1e-12);
    for code in ["sketch.text-assumed", "history.parameter-not-projected"] {
        assert!(result
            .report()
            .losses
            .iter()
            .any(|loss| loss.code.local_code() == code));
    }
}

#[test]
fn sketch_text_without_content_refuses_only_the_entity() {
    let result = decode(&bundle(true));
    assert_eq!(result.ir().design.sketches.len(), 1);
    assert!(result.ir().design.sketch_entities.iter().any(
        |entity| matches!(&entity.definition, EntityDefinition::Defined { form, .. }
            if matches!(form.as_ref(), EntityForm::Native(_)))
    ));

    assert_eq!(
        result
            .ir()
            .design
            .sketch_entities
            .iter()
            .filter(|entity| matches!(
                entity.definition,
                EntityDefinition::Free(PlanarCurve::Line { .. })
            ))
            .count(),
        4
    );
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code.local_code() == "sketch.geometry-not-supported"));
}

#[test]
fn sketch_text_parameter_rows_project_content_and_font() {
    let bytes = edit(&bundle(false), |path, document| {
        if path != "partstudios/studio/features.json" {
            return;
        }
        let entity = document["features"][0]["entities"]
            .as_array_mut()
            .unwrap()
            .last_mut()
            .unwrap();
        entity.as_object_mut().unwrap().remove("text");
        entity.as_object_mut().unwrap().remove("fontName");
        entity["parameters"] = json!([
            {"parameterId":"text", "value":"LABEL"},
            {"parameterId":"fontName", "value":"Sans"}
        ]);
    });
    let result = decode(&bytes);
    assert!(result.ir().design.sketch_entities.iter().any(|entity| {
        matches!(&entity.definition, EntityDefinition::Defined { form, .. }
            if matches!(form.as_ref(), EntityForm::Text(text) if text.text.content.as_str() == "LABEL" && text.text.font.as_ref().unwrap().as_str() == "Sans"))
    }));
    assert!(!result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code.local_code() == "sketch.geometry-not-supported"));
}

#[test]
fn sketch_text_baseline_projects_horizontal_constraint_with_link_loss() {
    let bytes = edit(&bundle(false), |path, document| {
        if path != "partstudios/studio/features.json" {
            return;
        }
        let feature = &mut document["features"][0];
        let text = feature["entities"]
            .as_array_mut()
            .unwrap()
            .last_mut()
            .unwrap();
        text["baselineDirectionX"] = json!(0.01);
        text["baselineDirectionY"] = json!(0.0);
        feature["constraints"] = json!([{
            "btType":"BTMSketchConstraint-2", "entityId":"baseline-horizontal", "constraintType":"HORIZONTAL",
            "parameters":[{"btType":"BTMParameterString-149", "parameterId":"localFirst", "value":"label.sketch_text.baseline"}]
        }]);
    });
    let result = decode(&bytes);
    assert!(!result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code.local_code() == "sketch.constraint-not-supported"));
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code.local_code() == "sketch.text-baseline-unlinked"));
    assert!(result.ir().design.sketch_entities.iter().any(|entity| entity.construction == Some(true) && matches!(&entity.definition, EntityDefinition::Free(PlanarCurve::Line { start, end }) if (end.as_raw().u-start.as_raw().u-10.0).abs()<1e-12)));
}

#[test]
fn zero_radius_circle_keeps_narrow_geometry_and_radial_constraint_losses() {
    let bytes = edit(&fixture("plate-fillet"), |path, document| {
        if path != "partstudios/studio/features.json" {
            return;
        }
        let feature = &mut document["features"][0];
        feature["entities"].as_array_mut().unwrap().push(json!({
            "btType":"BTMSketchCurve-4", "entityId":"zero-circle", "centerId":"zero-circle.center",
            "geometry":{"btType":"BTCurveGeometryCircle-115", "radius":0.0, "xCenter":0.0, "yCenter":0.0}
        }));
        feature["constraints"] = json!([{
            "btType":"BTMSketchConstraint-2", "entityId":"zero-radius", "constraintType":"RADIUS",
            "parameters":[
                {"btType":"BTMParameterString-149", "parameterId":"localFirst", "value":"zero-circle"},
                {"btType":"BTMParameterQuantity-147", "parameterId":"radius", "expression":"0 mm"}
            ]
        }]);
    });
    let result = decode(&bytes);
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code.local_code() == "sketch.geometry-not-supported"));
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code.local_code() == "sketch.constraint-not-supported"));
    assert!(result
        .ir()
        .design
        .sketch_entities
        .iter()
        .any(|entity| matches!(&entity.definition,
        EntityDefinition::Defined { form, .. } if matches!(form.as_ref(), EntityForm::Native(_)))));
}

fn text_with(edit_text: impl Fn(&mut serde_json::Value)) -> cadmpeg_ir::codec::DecodeResult {
    decode(&edit(&bundle(false), |path, document| {
        if path == "partstudios/studio/features.json" {
            edit_text(
                document["features"][0]["entities"]
                    .as_array_mut()
                    .unwrap()
                    .last_mut()
                    .unwrap(),
            );
        }
    }))
}

fn unprojected(result: &cadmpeg_ir::codec::DecodeResult, field: &str) -> usize {
    result
        .report()
        .losses
        .iter()
        .filter(|loss| {
            crate::loss::OnshapeLossCode::DesignParameterUnprojected.matches(loss)
                && loss.message.contains(field)
        })
        .count()
}

fn text_content(
    result: &cadmpeg_ir::codec::DecodeResult,
) -> &cadmpeg_ir::design::ops::sketch::TextContent {
    result
        .ir()
        .design
        .sketch_entities
        .iter()
        .find_map(|entity| match &entity.definition {
            EntityDefinition::Defined { form, .. } => match form.as_ref() {
                EntityForm::Text(text) => Some(&text.text),
                _ => None,
            },
            EntityDefinition::Free(_) => None,
        })
        .unwrap_or_else(|| panic!("no text: {:?}", result.report().losses))
}

#[test]
fn an_unreadable_sketch_font_costs_only_the_font() {
    for font in [json!(""), json!(" "), json!(7)] {
        let result = text_with(|text| text["fontName"] = font.clone());
        let text = text_content(&result);
        assert_eq!(text.content.as_str(), "SIZE");
        assert!(text.font.is_none());
        assert!(text.height.is_some() && text.angle.is_some());
        assert_eq!(unprojected(&result, "fontName"), 1, "{font}");
        crate::test_support::review::validate(result);
    }
}

#[test]
fn a_sketch_text_ascent_that_is_not_positive_states_no_height() {
    for ascent in [0.0, -0.005] {
        let result = text_with(|text| text["ascent"] = json!(ascent));
        let text = text_content(&result);
        assert_eq!(text.content.as_str(), "SIZE");
        assert!(text.height.is_none(), "{ascent}: {:?}", text.height);
        assert!(text.font.is_some());
        assert_eq!(unprojected(&result, "ascent"), 1, "{ascent}");
        crate::test_support::review::validate(result);
    }
}

#[test]
fn a_text_anchor_does_not_take_the_id_of_a_stored_entity() {
    let result = decode(&edit(&bundle(false), |path, document| {
        if path == "partstudios/studio/features.json" {
            document["features"][0]["entities"]
                .as_array_mut()
                .unwrap()
                .push(
                    json!({"btType":"BTMSketchPoint-158","entityId":"label.anchor",
                    "x":0.007,"y":0.008}),
                );
        }
    }));
    let entities = &result.ir().design.sketch_entities;
    let stored = entities
        .iter()
        .filter(|entity| {
            matches!(&entity.definition, EntityDefinition::Free(PlanarCurve::Point(at))
                if (at.as_raw().u - 7.0).abs() < 1e-12)
        })
        .count();
    let anchors = entities
        .iter()
        .filter(|entity| {
            entity
                .roles
                .iter()
                .any(|role| matches!(role.role, DefiningRole::Anchor))
        })
        .count();
    assert_eq!((stored, anchors), (1, 1));
    let ids: std::collections::BTreeSet<_> = entities.iter().map(|entity| &entity.id).collect();
    assert_eq!(ids.len(), entities.len());
    crate::test_support::review::validate(result);
}
