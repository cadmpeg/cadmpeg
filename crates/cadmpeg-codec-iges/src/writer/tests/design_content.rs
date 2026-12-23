// SPDX-License-Identifier: Apache-2.0
//! Design content IGES has no place for is left out and reported; the shape
//! beside it is written (§3.4, Content the target cannot hold).

use super::partial::tetrahedron;
use super::write_at;
use crate::test_support::decode;
use crate::test_support::plan_at;
use std::collections::BTreeMap;

use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue, SourceAttribute};
use cadmpeg_ir::design::ids::ParameterId;
use cadmpeg_ir::design::parameter::{DesignParameter, ParameterDefinition};
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::CadIr;

use crate::IgesVersion;

/// The tetrahedron without entity labels or levels.
fn tetrahedron_without_design_content() -> CadIr {
    let mut ir = tetrahedron();
    ir.model.attributes.clear();
    ir.model.presentation_layers.clear();
    ir
}

/// Adds one parameter and one attribute on the first body: the design
/// content a part from a history-based system holds beside its shape.
fn with_design_content(ir: &mut CadIr) {
    ir.design.parameters.push(DesignParameter {
        id: ParameterId::mint("cadir:design:parameter#height").expect("identity"),
        scope: ProductDefinitionId::mint("cadir:model:product#root").expect("identity"),
        owner: None,
        position: None,
        name: None,
        kind: None,
        unit: None,
        definition: ParameterDefinition::Driven,
        value: None,
        display: None,
        tolerance: None,
        decimals: None,
        comment: None,
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
        native_ref: None,
    });
    ir.model.attributes.push(SourceAttribute {
        id: "cadir:model:attribute#finish".try_into().expect("identity"),
        target: AttributeTarget::Body(ir.geometry.bodies[0].id.clone()).into(),
        name: "Finish".into(),
        values: vec![Some(AttributeValue::String("anodized".into()))],
    });
}

#[test]
fn a_solid_with_design_content_is_written_and_the_content_reported() {
    let mut ir = tetrahedron_without_design_content();
    with_design_content(&mut ir);

    let (report, bytes) = write_at(&ir, IgesVersion::V5_3);
    let omitted = report
        .losses
        .iter()
        .filter(|loss| loss.code.namespace() == "export")
        .map(|loss| loss.message.as_str())
        .collect::<Vec<_>>();
    assert_eq!(
        omitted,
        [
            "the iges write does not represent model arena `attributes`: 1 record(s) omitted",
            "the iges write does not represent model arena `design.parameters`: 1 record(s) omitted",
        ]
    );
    let decoded = decode(bytes);
    assert_eq!(decoded.ir().geometry.bodies.len(), 1);
    assert_eq!(decoded.ir().geometry.faces.len(), 4);
}

/// The written Type 314 restates the source Type 314 with its red, green,
/// and blue, so it states the source Directory colour number, and no loss
/// names the colour definition record.
#[test]
fn a_colour_definition_is_written_with_its_source_colour_number() {
    let source = include_bytes!("../../../tests/golden/fixtures/colored_explicit_vertex_loop.igs");
    let decoded = decode(source.to_vec());
    let numbers = |ir: &CadIr| {
        ir.native
            .namespace_any("iges")
            .and_then(|namespace| namespace.arenas().get("colors"))
            .into_iter()
            .flatten()
            .map(|record| {
                (
                    record.id().to_owned(),
                    record
                        .field("fallback_color_number")
                        .and_then(|value| value.as_i64()),
                )
            })
            .collect::<Vec<_>>()
    };
    let colors = numbers(decoded.ir());
    assert!(
        colors
            .iter()
            .any(|(_, number)| number.is_some_and(|n| n != 0)),
        "the fixture holds a colour definition with a colour number: {colors:?}"
    );

    let plan = plan_at(IgesVersion::V5_3, decoded.ir(), None).expect("the loop is written");
    for (color, _) in &colors {
        assert!(
            !plan.report().losses.iter().any(|loss| loss
                .message
                .split_whitespace()
                .any(|token| token.trim_end_matches([',', ':', ';']) == color)),
            "{color}: {:?}",
            plan.report().losses
        );
    }
    let mut bytes = Vec::new();
    plan.write_to(&mut bytes).expect("write");
    let written = decode(bytes);
    let written_numbers = numbers(written.ir())
        .into_iter()
        .map(|(_, number)| number)
        .collect::<Vec<_>>();
    assert_eq!(
        written_numbers,
        colors
            .into_iter()
            .map(|(_, number)| number)
            .collect::<Vec<_>>()
    );
    assert_eq!(
        written.ir().geometry.faces.len(),
        decoded.ir().geometry.faces.len()
    );
}
