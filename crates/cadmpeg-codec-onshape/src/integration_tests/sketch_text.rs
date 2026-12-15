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
        unreachable!()
    };
    let EntityForm::Text(text) = form.as_ref() else {
        unreachable!()
    };
    assert_eq!(text.text.content.as_str(), "SIZE");
    assert_eq!(text.text.font.as_ref().unwrap().as_str(), "Arial");
    let Some(Dimension::Literal(height)) = &text.text.height else {
        unreachable!()
    };
    assert!((height.get() - 4.0).abs() < 1e-12);
    let Some(Dimension::Literal(angle)) = &text.text.angle else {
        unreachable!()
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
        unreachable!()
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
fn fillet_edge_overflow_keeps_history_and_reports_parameter() {
    let bytes = edit(&fixture("plate-fillet"), |path, document| {
        if path == "partstudios/studio/features.json" {
            document["features"][2]["parameters"]
                .as_array_mut()
                .unwrap()
                .push(json!({"parameterId":"allowEdgeOverflow","value":true}));
        }
    });
    let result = decode(&bytes);
    let operation = crate::test_support::review::design_operation(result.ir(), "Corner round");
    assert_eq!(operation["kind"], "fillet", "{:?}", result.report().losses);
    assert_eq!(
        operation["value"]["controls"]["overflow"],
        json!({"kind": "default"})
    );
    assert!(!result
        .report()
        .losses
        .iter()
        .any(
            |loss| loss.code.local_code() == "history.parameter-not-projected"
                && loss.message.contains("allowEdgeOverflow")
        ));
}
