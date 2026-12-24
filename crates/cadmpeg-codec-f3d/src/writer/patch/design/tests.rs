// SPDX-License-Identifier: Apache-2.0

use std::num::NonZeroI8;

use cadmpeg_ir::codec::write::edits::dropped_edits;
use cadmpeg_ir::design::edit::Literal;
use cadmpeg_ir::design::expr::{parse, Expression, Neutral};
use cadmpeg_ir::design::units::{Unit, UnitFactor, UnitSymbol};
use cadmpeg_ir::report::strictness::Strictness;
use cadmpeg_ir::scalar::FiniteReal;

use super::*;
use crate::integration_tests::configuration_wire::{fixture, length_override, named_mut};

fn paths(dropped: &[DesignEdit]) -> Vec<String> {
    dropped.iter().map(DesignEdit::path).collect()
}

#[test]
fn an_unedited_design_has_no_edit() {
    let (decoded, _) = fixture(true);
    let saved = CadIr::from_json(&decoded.ir().to_canonical_json().unwrap()).unwrap();
    for after in [decoded.ir(), &saved] {
        assert_eq!(edits(decoded.ir(), after).unwrap(), (vec![], vec![]));
    }
}

#[test]
fn what_an_edited_dimension_derives_is_no_edit() {
    let (decoded, fixture) = fixture(true);
    let mut after = decoded.ir().clone();
    after
        .edit(&Strictness::default())
        .unwrap()
        .set_dimension(
            &fixture.width,
            Literal::Number {
                value: FiniteReal::new(9.0).unwrap(),
                unit: Unit(vec![UnitFactor {
                    symbol: UnitSymbol::Mm,
                    power: NonZeroI8::new(1).unwrap(),
                }]),
            },
        )
        .unwrap();
    assert_ne!(after.design.scopes, decoded.ir().design.scopes);
    let (found, dropped) = edits(decoded.ir(), &after).unwrap();
    assert!(found.iter().any(|edit| matches!(
        edit,
        Edit::ParameterExpression(parameter) if parameter.id == fixture.width
    )));
    assert_eq!(paths(&dropped), [""; 0]);
}

/// The design editor states why a length takes no angle, so the patch writes
/// neither the expression nor the value beside it.
#[test]
fn an_expression_that_the_design_editor_refuses_is_named_and_not_written() {
    let (decoded, fixture) = fixture(true);
    let mut after = decoded.ir().clone();
    let parameter = after
        .design
        .parameters
        .iter_mut()
        .find(|parameter| parameter.id == fixture.width)
        .unwrap();
    parameter.definition = ParameterDefinition::Expression(Expression::Neutral(Neutral(
        parse("9[deg]", &[], &[]).unwrap(),
    )));
    parameter.value = None;
    let (found, dropped) = edits(decoded.ir(), &after).unwrap();
    assert_eq!(found, []);
    assert_eq!(
        paths(&dropped),
        [format!("design.parameters[{}]", fixture.width)]
    );
    assert_ne!(dropped[0].to_string(), paths(&dropped)[0], "it says why");
}

#[test]
fn a_cell_and_the_active_row_are_edits_of_the_configurations() {
    let (decoded, fixture) = fixture(true);
    let mut cell = decoded.ir().clone();
    named_mut(&mut cell, "B")
        .overrides
        .parameters
        .insert(fixture.width, length_override(9.0));
    let mut selected = decoded.ir().clone();
    let b = named_mut(&mut selected, "B").id.clone();
    for scope in &mut selected.design.scopes {
        if scope.active_configuration.is_some() {
            scope.active_configuration = Some(b.clone());
        }
    }
    for after in [&cell, &selected] {
        assert_eq!(
            edits(decoded.ir(), after).unwrap(),
            (vec![Edit::Configurations], vec![])
        );
    }
}

#[test]
fn a_field_with_no_byte_patch_is_named_once() {
    let (decoded, fixture) = fixture(true);
    let mut after = decoded.ir().clone();
    let parameter = after
        .design
        .parameters
        .iter_mut()
        .find(|parameter| parameter.id == fixture.width)
        .unwrap();
    parameter.comment = Some("edited".into());
    after.design.features[0].name = Some("Renamed".into());
    let removed = after.design.sketch_entities.remove(0);
    let (found, dropped) = edits(decoded.ir(), &after).unwrap();
    assert_eq!(found, []);
    let mut named = paths(&dropped);
    named.sort();
    assert_eq!(
        named,
        [
            format!("design.features[{}].name", after.design.features[0].id),
            format!("design.parameters[{}].comment", fixture.width),
            format!("design.sketch_entities[{}]", removed.id),
        ]
    );
    let losses = dropped_edits("F3D", &dropped);
    assert_eq!(losses.len(), 3, "{losses:#?}");
    for loss in &losses {
        assert_eq!(loss.code.to_string(), "export/edit.dropped");
    }
}

#[test]
fn a_removed_cached_value_is_named() {
    let (decoded, fixture) = fixture(true);
    let mut after = decoded.ir().clone();
    let parameter = after
        .design
        .parameters
        .iter_mut()
        .find(|parameter| parameter.id == fixture.width)
        .unwrap();
    assert!(parameter.value.take().is_some());
    let (found, dropped) = edits(decoded.ir(), &after).unwrap();
    assert_eq!(found, []);
    assert_eq!(
        paths(&dropped),
        [format!("design.parameters[{}].value", fixture.width)]
    );
}

#[test]
fn an_edited_joint_is_named() {
    let decoded = cadmpeg_ir::codec::Codec::decode(
        &crate::F3dCodec,
        &mut std::io::Cursor::new(include_bytes!(
            "../../../../../../corpus/f3d/joint_revolute_limits.f3d"
        )),
        &cadmpeg_ir::codec::DecodeOptions::default(),
    )
    .unwrap();
    let mut after = decoded.ir().clone();
    let joint = after
        .design
        .features
        .iter_mut()
        .find(|feature| {
            matches!(
                feature.definition.operation,
                cadmpeg_ir::design::feature::FeatureOperation::Joint(_)
            )
        })
        .expect("a joint feature");
    let id = joint.id.clone();
    let cadmpeg_ir::design::feature::FeatureOperation::Joint(operation) =
        &mut joint.definition.operation
    else {
        panic!("a joint feature");
    };
    operation.alignment = match operation.alignment {
        None => Some(cadmpeg_ir::design::ops::shared::Alignment::Aligned),
        Some(_) => None,
    };
    let (_, dropped) = edits(decoded.ir(), &after).unwrap();
    assert_eq!(
        paths(&dropped),
        [format!(
            "design.features[{id}].definition.operation.value.alignment"
        )]
    );
}
