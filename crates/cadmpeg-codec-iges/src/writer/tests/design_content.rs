// SPDX-License-Identifier: Apache-2.0
//! Design content IGES has no place for is left out and reported; the shape
//! beside it is written (§3.4, Content the target cannot hold).

use std::collections::BTreeMap;
use std::io::Cursor;

use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue, SourceAttribute};
use cadmpeg_ir::codec::write::{target::TargetRequest, EncodeInput, Encoder};
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::design::ids::ParameterId;
use cadmpeg_ir::design::parameter::{DesignParameter, ParameterDefinition};
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::CadIr;

use crate::test_support::test_solids_and_structure::explicit_tetrahedron_solid_file;
use crate::{IgesCodec, IgesVersion};

/// A tetrahedron solid as a document of another codec states it: with no
/// IGES native records and no entity labels or levels.
fn tetrahedron() -> CadIr {
    let mut ir = IgesCodec
        .decode(
            &mut Cursor::new(explicit_tetrahedron_solid_file()),
            &DecodeOptions::default(),
        )
        .expect("decode")
        .ir()
        .clone();
    ir.native = cadmpeg_ir::native::Native::default();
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
    let mut ir = tetrahedron();
    with_design_content(&mut ir);

    let plan = IgesCodec
        .plan(
            EncodeInput::new(&ir, None).with_target(TargetRequest::Explicit(
                IgesVersion::V5_3.descriptor().id.as_str(),
            )),
        )
        .expect("the solid is writable");
    let mut bytes = Vec::new();
    let report = plan.write_to(&mut bytes).expect("write");
    let omitted = report
        .losses
        .iter()
        .filter(|loss| loss.code.namespace() == "export")
        .map(|loss| loss.message.as_str())
        .collect::<Vec<_>>();
    assert_eq!(
        omitted,
        [
            "the iges write does not represent model arena `attributes`: 1 record(s) omitted: cadir:model:attribute#finish",
            "the iges write does not represent model arena `design.parameters`: 1 record(s) omitted: cadir:design:parameter#height",
        ]
    );
    let decoded = IgesCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("the written file decodes");
    assert_eq!(decoded.ir().geometry.bodies.len(), 1);
    assert_eq!(decoded.ir().geometry.faces.len(), 4);
}

/// The written Type 314 restates the source Type 314 with its red, green,
/// and blue, so it states the source Directory colour number, and no loss
/// names the colour definition record.
#[test]
fn a_colour_definition_is_written_with_its_source_colour_number() {
    let source = include_bytes!("../../../tests/golden/fixtures/colored_explicit_vertex_loop.igs");
    let decoded = IgesCodec
        .decode(&mut Cursor::new(source.to_vec()), &DecodeOptions::default())
        .expect("decode");
    let numbers = |ir: &CadIr| {
        ir.native
            .namespace("iges")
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

    let plan = IgesCodec
        .plan(
            EncodeInput::new(decoded.ir(), None).with_target(TargetRequest::Explicit(
                IgesVersion::V5_3.descriptor().id.as_str(),
            )),
        )
        .expect("the loop is written");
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
    let written = IgesCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("the written file decodes");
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

#[test]
fn a_given_up_part_stub_is_not_charged() {
    let source = include_bytes!("../../../tests/golden/fixtures/colored_explicit_vertex_loop.igs");
    let mut ir = IgesCodec
        .decode(&mut Cursor::new(source.to_vec()), &DecodeOptions::default())
        .expect("decode")
        .into_parts()
        .0;
    ir.native
        .namespace_mut(cadmpeg_ir::codec_id!("iges"))
        .arenas_mut()
        .insert(
            cadmpeg_core::nonblank_literal!("unknowns"),
            vec![cadmpeg_ir::NativeRecord::new(
                cadmpeg_ir::ids::Identity::new("iges:test:unknown#0").expect("valid identity"),
                serde_json::Map::default(),
            )
            .expect("valid native identity")],
        );
    ir.finalize();

    let plan = IgesCodec
        .plan(
            EncodeInput::new(&ir, None).with_target(TargetRequest::Explicit(
                IgesVersion::V5_3.descriptor().id.as_str(),
            )),
        )
        .expect("the stub does not refuse the write");
    assert!(
        !plan
            .report()
            .losses
            .iter()
            .any(|loss| loss.message.contains("iges:test:unknown#0")),
        "{:?}",
        plan.report().losses
    );
}
