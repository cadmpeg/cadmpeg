// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::codec::write::{EncodeInput, Encoder};
use cadmpeg_ir::design::parameter::ParameterDefinition;
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::CadIr;
use serde_json::Value;

use super::{authored_width, native_length, seed, write_and_decode, ENTRY};
use crate::design::parameters::{read, Inputs};
use crate::integration_tests::configuration_wire as wire;
use crate::record_ids::neutral_parameter_id;
use crate::records::configuration::table::{push_column, set_cell, CellData, ColumnTarget};
use crate::records::parameters::DesignParameterSource;
use crate::test_support::native_fixture::{f3d_native, update_f3d_native};
use crate::F3dCodec;

fn retained_height(expression: &str) -> CadIr {
    let mut ir = seed(false);
    authored_width(&mut ir, true);
    update_f3d_native(&mut ir, |native| {
        native
            .design_parameters
            .push(native_length("Height", 701, 0.3, expression));
    });
    ir
}

#[test]
fn generator_renames_references_in_a_retained_design_record() {
    let mut ir = retained_height(" Width  + 1.00 mm ");
    update_f3d_native(&mut ir, |native| {
        let height = &mut native.design_parameters[1];
        height
            .try_set_source(
                DesignParameterSource::new("Model Parameter".into(), None, None).unwrap(),
            )
            .unwrap();
    });
    let (back, _) = write_and_decode(&ir, None);
    let native = f3d_native(&back);
    assert_eq!(native.design_parameters[0].name(), "RenamedWidth");
    let height = &native.design_parameters[1];
    assert_eq!(height.expression(), " RenamedWidth  + 1.00 mm ");
    assert_eq!(height.evaluated_value().get(), 0.3);
    let parameters = read(
        &Inputs {
            parameters: &native.design_parameters,
            ..Default::default()
        },
        &mut Vec::new(),
    )
    .unwrap();
    let height = parameters
        .iter()
        .find(|value| value.id == neutral_parameter_id(height))
        .unwrap();
    assert_eq!(
        height.dependencies,
        [neutral_parameter_id(&native.design_parameters[0])]
    );
}

#[test]
fn generator_preserves_bindings_when_an_expression_edit_is_unwritable() {
    let mut ir = seed(false);
    update_f3d_native(&mut ir, |native| {
        native.design_parameters.extend([
            native_length("Height", 701, 0.3, "Width + 1.00 mm"),
            native_length("RenamedWidth", 702, 0.4, "4 mm"),
        ]);
    });
    authored_width(&mut ir, false);
    for parameter in &mut ir.design.parameters {
        match parameter.name.as_ref().unwrap().as_str() {
            "Width" => parameter.name = Some(cadmpeg_core::nonblank_literal!("RenamedWidth")),
            "Height" => parameter.definition = ParameterDefinition::Unset,
            _ => {}
        }
    }
    let (back, losses) = write_and_decode(&ir, None);
    let native = f3d_native(&back);
    assert_eq!(native.design_parameters[0].name(), "RenamedWidth_2");
    assert_eq!(
        native.design_parameters[1].expression(),
        "RenamedWidth_2 + 1.00 mm"
    );
    assert_eq!(native.design_parameters[2].name(), "RenamedWidth");
    assert!(losses
        .iter()
        .any(|loss| loss.message.contains("cannot write the stated expression")));
}

#[test]
fn generator_resolves_swapped_names_once_and_preserves_other_tokens() {
    let mut ir = seed(false);
    update_f3d_native(&mut ir, |native| {
        native
            .design_parameters
            .push(native_length("Depth", 701, 0.4, "4 mm"));
    });
    authored_width(&mut ir, false);
    for parameter in &mut ir.design.parameters {
        parameter.name = Some(if parameter.name.as_ref().unwrap().as_str() == "Width" {
            cadmpeg_core::nonblank_literal!("Depth")
        } else {
            cadmpeg_core::nonblank_literal!("Width")
        });
    }
    update_f3d_native(&mut ir, |native| {
        native.design_parameters.push(native_length(
            "Height",
            702,
            0.2,
            r#"Depth - Width + f("Width", Width2, 1e-2 mm)"#,
        ));
    });
    let (back, _) = write_and_decode(&ir, None);
    let native = f3d_native(&back);
    assert_eq!(native.design_parameters[0].name(), "Depth");
    assert_eq!(native.design_parameters[1].name(), "Width");
    assert_eq!(
        native.design_parameters[2].expression(),
        r#"Width - Depth + f("Width", Width2, 1e-2 mm)"#
    );
}

#[test]
fn generator_leaves_an_independent_member_reference_alone() {
    let mut ir = retained_height("Width + 1 mm");
    update_f3d_native(&mut ir, |native| {
        let mut width = native_length("Width", 702, 0.2, "2 mm");
        width.id = crate::ids::qualify(&width.id, "member").unwrap();
        let height = &mut native.design_parameters[1];
        height.id = crate::ids::qualify(&height.id, "member").unwrap();
        native.design_parameters.push(width);
    });
    let (back, _) = write_and_decode(&ir, None);
    let native = f3d_native(&back);
    assert_eq!(native.design_parameters[0].name(), "RenamedWidth");
    assert_eq!(native.design_parameters[1].expression(), "Width + 1 mm");
    assert_eq!(native.design_parameters[2].name(), "Width");
}

fn assert_refused(ir: &CadIr, reason: &str) {
    let mut bytes = Vec::new();
    let error = F3dCodec
        .plan(EncodeInput::new(ir, None))
        .and_then(|plan| plan.write_to(&mut bytes))
        .expect_err("cannot rename safely");
    assert!(error.to_string().contains(reason), "{error}");
    assert!(bytes.is_empty());
}

#[test]
fn generator_refuses_ambiguous_or_captured_references_before_emission() {
    let mut ambiguous = retained_height("Width + 1 mm");
    update_f3d_native(&mut ambiguous, |native| {
        native
            .design_parameters
            .push(native_length("Width", 702, 0.4, "4 mm"));
    });
    assert_refused(&ambiguous, "binding of `Width`");
    assert_refused(
        &retained_height("Width + RenamedWidth"),
        "binding of `RenamedWidth`",
    );
    let mut merged = retained_height("2Width");
    merged.design.parameters[0].name = Some(cadmpeg_core::nonblank_literal!("e3"));
    assert_refused(&merged, "token boundaries");
}

fn configured_height(target: &ColumnTarget) -> CadIr {
    let mut ir = retained_height("3 mm");
    update_f3d_native(&mut ir, |native| {
        let table = &mut native.design_configurations[0];
        let mut payload = table.payload().clone();
        assert!(push_column(&mut payload, 0, "H", "Height", target));
        for (row, cache) in [("a", 0.3), ("b", 0.8)] {
            set_cell(
                &mut payload,
                0,
                row,
                "H",
                Some(&CellData::Expression {
                    expression: "Width + 1 mm".into(),
                    value: FiniteReal::new(cache).unwrap(),
                }),
            );
        }
        payload["testRowData"]
            .as_array_mut()
            .unwrap()
            .push(Value::from(
                cadmpeg_core::json!({
                    "DataType": "ParameterDoubleValue", "ColumnUniqueID": "H",
                    "UserName": "Height", "Expression": "Width + 1 mm", "Value": 0.3,
                    "Other": "Width"
                })
                .to_string(),
            ));
        *table = table.with_payload(payload).unwrap();
    });
    ir
}

#[test]
fn generator_refuses_an_affected_cell_with_no_resolvable_owner() {
    let ir = configured_height(&ColumnTarget::OwnedParameter(999));
    assert_refused(&ir, "unresolved configuration column");
}

#[test]
fn generator_renames_references_in_retained_cells_and_test_rows() {
    let ir = configured_height(&ColumnTarget::Parameter(701));
    let (back, _) = write_and_decode(&ir, None);
    let native = f3d_native(&back);
    assert_eq!(native.design_parameters[0].name(), "RenamedWidth");
    let height = neutral_parameter_id(&native.design_parameters[1]);
    for (row, cache) in [("a", 0.3), ("b", 0.8)] {
        let cell = wire::parameter_cell(&back, ENTRY, row, &height);
        assert_eq!(cell, ("RenamedWidth + 1 mm".to_owned(), cache));
    }
    let entry = wire::test_row(&back, ENTRY, "H");
    assert_eq!(entry["Expression"], "RenamedWidth + 1 mm");
    assert_eq!(entry["Other"], "Width");
}
