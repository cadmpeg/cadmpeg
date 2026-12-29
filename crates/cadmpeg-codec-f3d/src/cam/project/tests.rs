// SPDX-License-Identifier: Apache-2.0
use super::*;
use crate::test_support::with_decode_context;
use cadmpeg_core::decode::View;
use cadmpeg_f3d_native::records::cam::Manufacturing;
use serde_json::Value;

const SETUP: &str = r#"<object id="job" strategy="setup"><Parameters><Parameter name="job_stockMode" value="default" expression="'default'"/><Parameter name="job_stockOffsetMode" value="simple" expression="'simple'"/><Parameter name="job_stockOffsetSides" value="2" expression="2mm"/><Parameter name="job_stockOffsetTop" value="3" expression="3mm"/><Parameter name="job_stockOffsetBottom" value="4" expression="4mm"/><Parameter name="wcs_orientation_mode" value="modelOrientation" expression="'modelOrientation'"/><Parameter name="wcs_origin_mode" value="stockPoint" expression="'stockPoint'"/></Parameters></object>"#;

fn decode(text: &str) -> (CadIr, Vec<LossNote>) {
    let mut ir = CadIr::empty();
    let mut losses = Vec::new();
    with_decode_context(|ctx| {
        let mut cam = Manufacturing::default();
        crate::cam::parse(
            ctx,
            View::over_retained(text.as_bytes()),
            crate::cam::Place {
                archive_member: None,
                entry: "Toolpath/Iron.Document/a.irondoc",
            },
            &mut cam,
            &mut losses,
        )
        .unwrap();
        admit(
            ctx,
            cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
            &mut ir,
            &cam,
            &mut losses,
        )
        .unwrap();
    });
    (ir, losses)
}

fn json<T: serde::Serialize>(value: &T) -> Value {
    cadmpeg_core::serde_erase::json::to_value(value).unwrap()
}

fn parameter(ir: &CadIr, owner: &str, name: &str) -> (String, f64) {
    json(&projection(ir).parameters)
        .as_array()
        .unwrap()
        .iter()
        .find(|parameter| parameter["name"] == name && parameter["owner"]["kind"] == owner)
        .map(|parameter| {
            (
                parameter["id"].as_str().unwrap().to_owned(),
                parameter["value"]["value"].as_f64().unwrap_or(f64::NAN),
            )
        })
        .unwrap()
}

fn bound(id: &str) -> Value {
    cadmpeg_core::json!({"kind":"parameter", "value":{"kind":"native", "value":id}})
}

fn has_loss(losses: &[LossNote], code: F3dLossCode) -> bool {
    losses.iter().any(|loss| loss.code == code.kind())
}

#[test]
fn setup_choices_name_the_parameters_they_are_read_from() {
    let (ir, losses) = decode(&format!(
        r#"<document>{SETUP}<object parent="job" strategy="face"/></document>"#
    ));
    let setup = json(&projection(&ir).setups[0]);
    let id = |name| parameter(&ir, "setup", name).0;
    assert_eq!(
        setup["stock"]["parameters"],
        cadmpeg_core::json!([id("job_stockMode"), id("job_stockOffsetMode")])
    );
    assert_eq!(setup["stock"]["value"]["kind"], "relative");
    let sides = bound(&id("job_stockOffsetSides"));
    let value = &setup["stock"]["value"]["value"];
    assert_eq!(value["low"][0], sides);
    assert_eq!(value["low"][1], sides);
    assert_eq!(value["high"][0], sides);
    assert_eq!(value["high"][1], sides);
    assert_eq!(value["low"][2], bound(&id("job_stockOffsetBottom")));
    assert_eq!(value["high"][2], bound(&id("job_stockOffsetTop")));
    assert_eq!(
        setup["wcs"]["orientation"]["parameters"],
        cadmpeg_core::json!([id("wcs_orientation_mode")])
    );
    assert_eq!(setup["wcs"]["orientation"]["value"]["kind"], "model");
    assert_eq!(
        setup["wcs"]["origin"]["parameters"],
        cadmpeg_core::json!([id("wcs_origin_mode")])
    );
    assert!(!has_loss(&losses, F3dLossCode::CamStockOffsetModeUnread));
    assert_eq!(parameter(&ir, "setup", "job_stockOffsetSides").1, 2.0);
}

#[test]
fn stock_offsets_apply_only_in_the_simple_offset_mode() {
    let (ir, losses) = decode(
        r#"<document><object id="job" strategy="setup"><Parameters><Parameter name="job_stockMode" value="default"/><Parameter name="job_stockOffsetMode" value="absolute"/><Parameter name="job_stockOffsetSides" value="2" expression="2mm"/></Parameters></object></document>"#,
    );
    let setup = json(&projection(&ir).setups[0]);
    assert_eq!(
        setup["stock"]["value"],
        cadmpeg_core::json!({"kind":"native","value":"default"})
    );
    assert!(has_loss(&losses, F3dLossCode::CamStockOffsetModeUnread));
}

fn operation_with(parameters: &str) -> (CadIr, Value, Vec<LossNote>) {
    let (ir, losses) = decode(&format!(
        r#"<document><object id="job" strategy="setup"/><object id="op" parent="job" strategy="face"><Parameters>{parameters}</Parameters></object></document>"#
    ));
    let operation = json(&projection(&ir).operations[0]);
    (ir, operation, losses)
}

#[test]
fn exponent_literals_keep_canonical_quantities_and_bindings() {
    for exponent in ["e+3", "e-3"] {
        for (name, suffixes, scale) in [
            ("stepover", &["mm", "cm", "in"][..], 1.0),
            (
                "tool_feedCutting",
                &["mmpm", "cmpm", "inpm"][..],
                1.0 / 60.0,
            ),
            (
                "tool_spindleSpeed",
                &["rpm"][..],
                std::f64::consts::TAU / 60.0,
            ),
        ] {
            for suffix in suffixes {
                for mantissa in ["1.5", "1,5"] {
                    let (ir, operation, losses) = operation_with(&format!(
                        r#"<Parameter name="{name}" value="2" expression="{mantissa}{exponent}{suffix}"/>"#
                    ));
                    let (id, value) = parameter(&ir, "operation", name);
                    assert_eq!(value, 2.0 * scale);
                    let technology = &operation["technology"];
                    match name {
                        "stepover" => assert_eq!(technology["stepover"], bound(&id)),
                        "tool_feedCutting" => assert_eq!(
                            technology["feeds"][0][1],
                            cadmpeg_core::json!({"kind":"per_time","value":bound(&id)})
                        ),
                        _ => assert_eq!(
                            technology["spindle"],
                            cadmpeg_core::json!({"kind":"rotation","value":bound(&id)})
                        ),
                    }
                    assert!(!has_loss(&losses, F3dLossCode::CamParameterUnitUnread));
                }
            }
        }
    }
}
