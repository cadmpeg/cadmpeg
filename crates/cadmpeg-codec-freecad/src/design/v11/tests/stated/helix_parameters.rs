// SPDX-License-Identifier: Apache-2.0
//! The parameters of the values that a helix stores.

use cadmpeg_core::json;
use cadmpeg_ir::document::CadIr;

use super::{document, helix, operation, property, SKETCH};

/// The number that parameter `name` of feature `object` caches.
fn cached(ir: &CadIr, object: &str, name: &str) -> Option<f64> {
    let id = format!("fcstd:design:parameter#{object}:{name}");
    let parameter = ir.design.parameters.iter().find(|p| p.id.as_str() == id)?;
    match parameter.value {
        Some(cadmpeg_ir::design::parameter::ParameterValue::Number(value)) => Some(value.get()),
        _ => None,
    }
}

#[test]
fn a_helix_has_a_parameter_for_each_value_its_mode_drives() {
    for (mode, driven) in [
        (0, &["Pitch", "Height"][..]),
        (1, &["Pitch", "Turns"][..]),
        (2, &["Height", "Turns"][..]),
        (3, &["Height", "Turns", "Growth"][..]),
    ] {
        let ir = document(&[
            SKETCH,
            (
                "Spring",
                "PartDesign::AdditiveHelix",
                &helix(mode, 10.0, ""),
            ),
        ]);
        for (name, value) in [
            ("Pitch", 4.0),
            ("Height", 10.0),
            ("Turns", 2.5),
            ("Growth", 2.0),
        ] {
            assert_eq!(
                cached(&ir, "Spring", name),
                driven.contains(&name).then_some(value),
                "{mode} {name}"
            );
        }
    }
}

#[test]
fn a_helix_value_its_mode_does_not_drive_keeps_its_binding_as_a_parameter() {
    let engine = property(
        "ExpressionEngine",
        "ExpressionEngine",
        "<ExpressionEngine count=\"1\"><Expression path=\"Turns\" expression=\"5 / 2\"/></ExpressionEngine>",
    );
    let ir = document(&[
        SKETCH,
        (
            "Spring",
            "PartDesign::AdditiveHelix",
            &helix(0, 10.0, &engine),
        ),
    ]);
    assert_eq!(cached(&ir, "Spring", "Turns"), Some(2.5));
    let law = &operation(&ir, "Spring")["value"]["helix"]["shape"]["value"]["law"];
    assert_eq!(law["kind"], json!("pitch_height"));
}
