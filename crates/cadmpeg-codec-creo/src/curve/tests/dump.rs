// SPDX-License-Identifier: Apache-2.0

use cadmpeg_test_support::{wire, EditableDecodeResult};

use crate::test_support::assert_annotation;
use crate::test_support::build_prt;
use crate::test_support::test_design as design;
use crate::test_support::test_design::Value;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::surface::CurveDefinition;
use cadmpeg_ir::design::ops::swept::{HelixLaw, HelixShape};
use cadmpeg_ir::design::options::Hand;
use cadmpeg_ir::design::parameter::ParameterValue;
use cadmpeg_ir::scalar::FiniteReal;
use std::collections::BTreeMap;
use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::Exactness;

use crate::container::{self};
use crate::CreoCodec;

const EPS_HELIX_FEATURE: f64 = f64::EPSILON;

#[test]
fn decode_preserves_counted_curve_expression_programs() {
    let payload = b"\xe0\x00entity(crv_fr_eqn)\0\xe3\xe0\x01id\0\x89\x4c\
        \xe0\x02local_sys\0\xf9\x04\x03\x18\xe4\x0f\xe4\x18\xe5\x0f\x18\xe6\
        \xe0\x0aexpression\0\xf8\x04r=5\0w=1\0theta=w*t*360\0z=71*t\0"
        .to_vec();
    let data = build_prt("c", &[("DEPDB_DATA", payload)]);
    let scan = container::scan_bytes_ok(data.clone());
    assert_eq!(scan.curves.expressions.len(), 1);
    assert_eq!(scan.curves.expressions[0].entity_id, 0x094c);
    assert_eq!(scan.curves.expressions[0].lines.len(), 4);
    let local_system = scan.curves.expressions[0]
        .local_system
        .as_ref()
        .expect("curve local system");
    assert_eq!((local_system.dimensions, local_system.count), (4, 3));
    assert_eq!(
        local_system.body,
        [0x18, 0xe4, 0x0f, 0xe4, 0x18, 0xe5, 0x0f, 0x18, 0xe6]
    );

    let result = EditableDecodeResult::from(
        CreoCodec
            .decode(&mut Cursor::new(data), &DecodeOptions::default())
            .expect("decode"),
    );
    let records = &result.ir().native.namespace("creo").unwrap().arenas()["curve_expressions"];
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].fields().unwrap()["entity_id"], 0x094c);
    assert_eq!(
        records[0].fields().unwrap()["lines"][2]["text"],
        "theta=w*t*360"
    );
    assert_eq!(
        records[0].fields().unwrap()["assignments"][2]["target"]["name"],
        "theta"
    );
    assert_eq!(
        records[0].fields().unwrap()["assignments"][2]["dependencies"][0],
        "w"
    );
    assert_eq!(records[0].fields().unwrap()["assignments"][0]["value"], 5.0);
    assert_eq!(
        records[0].fields().unwrap()["local_system"]["dimensions"],
        4
    );
    assert_eq!(result.ir().design.features.len(), 1);
    assert_eq!(
        result.ir().design.features[0]
            .native_ref
            .as_ref()
            .map(cadmpeg_ir::ids::Identity::as_str),
        Some(records[0].id())
    );
    assert_eq!(
        records[0].field("entity_type"),
        Some(cadmpeg_core::json!("crv_fr_eqn"))
    );
    assert_eq!(
        result.source_fidelity().annotations.exactness()[records[0].id()]
            .fields()
            .get("entity_type"),
        Some(&Exactness::Derived)
    );
    let FeatureOperation::Curve(curve) = &result.ir().design.features[0].definition.operation
    else {
        panic!("complete curve-equation frame transfers a neutral helix");
    };
    let CurveDefinition::Helix(helix) = &curve.definition else {
        panic!("a helix: {:#?}", curve.definition);
    };
    let frame = helix.placement.resolved.as_ref().expect("helix frame");
    let origin = frame.origin.get();
    let axis = cadmpeg_ir::math::Vector3::from(frame.z_axis);
    for (value, expected) in [
        (origin.x, 0.0),
        (origin.y, 0.0),
        (origin.z, 0.0),
        (axis.x, 0.0),
        (axis.y, 0.0),
        (axis.z, -1.0),
    ] {
        assert!((value - expected).abs() <= EPS_HELIX_FEATURE);
    }
    assert!(matches!(
        &helix.shape,
        HelixShape::Helix {
            law: Some(HelixLaw::HeightTurns {
                height: Some(Dimension::Literal(height)),
                turns: Some(Dimension::Literal(turns)),
            }),
            ..
        } if (height.get() - 71.0).abs() <= EPS_HELIX_FEATURE
            && (turns.get() - 1.0).abs() <= EPS_HELIX_FEATURE
    ));
    assert_eq!(helix.hand, Some(Dimension::Literal(Hand::Right)));
    assert_eq!(
        wire::coverage_count(
            result.report(),
            crate::coverage::TRANSFERRED_NATIVE_AXIS_HELIX_FEATURE_COUNT.as_str()
        ),
        0
    );
    assert_eq!(
        wire::coverage_count(
            result.report(),
            crate::coverage::TRANSFERRED_INCOMPLETE_OTHER_CONSTRUCTION_FEATURE_COUNT.as_str()
        ),
        0
    );
    assert!(!result
        .report()
        .losses
        .iter()
        .any(|loss| loss.message.contains("native-axis helix=1")));
    assert_eq!(result.ir().design.parameters.len(), 4);
    assert_eq!(design::name(&result.ir().design.parameters[0]), "r");
    assert_eq!(
        design::value(&result.ir().design.parameters[0]),
        Some(Value::Real(5.0))
    );
    assert_eq!(design::name(&result.ir().design.parameters[2]), "theta");
    assert_eq!(
        design::inputs(&result.ir().design.parameters[2]),
        [&result.ir().design.parameters[1].id]
    );
    assert_annotation(
        &result.source_fidelity().annotations,
        records[0].id(),
        "creo:DEPDB_DATA",
        cadmpeg_core::decode::u64_from_index(scan.curves.expressions[0].expression_offset),
        "curve_expression_program",
        Exactness::ByteExact,
    );
    let validation = cadmpeg_ir::validate_neutral_with_source_fidelity(
        result.ir(),
        result.source_fidelity(),
        result.report().losses.clone(),
    )
    .expect("validate the model and fidelity");
    assert!(validation.is_ok(), "{validation:#?}");
}

#[test]
fn decode_preserves_curve_expression_source_section() {
    let payload = b"\xe0\x00entity(crv_fr_eqn)\0\xe3\xe0\x01id\0\x07\
        \xe0\x0aexpression\0\xf8\x01value=5\0"
        .to_vec();
    let data = build_prt("c", &[("FeatDefs", payload)]);
    let scan = container::scan_bytes_ok(data.clone());
    let result = EditableDecodeResult::from(
        CreoCodec
            .decode(&mut Cursor::new(data), &DecodeOptions::default())
            .expect("decode"),
    );
    let records = &result.ir().native.namespace("creo").unwrap().arenas()["curve_expressions"];

    assert_eq!(records.len(), 1);
    assert_annotation(
        &result.source_fidelity().annotations,
        records[0].id(),
        "creo:FeatDefs",
        cadmpeg_core::decode::u64_from_index(scan.curves.expressions[0].expression_offset),
        "curve_expression_program",
        Exactness::ByteExact,
    );
}

#[test]
fn decode_binds_unique_forward_curve_expression_dependencies() {
    let payload = b"\xe0\x00entity(crv_fr_eqn)\0\xe3\xe0\x01id\0\x07\
        \xe0\x0aexpression\0\xf8\x04r=A\0a=5\0theta=T*360\0z=1\0"
        .to_vec();
    let data = build_prt("c", &[("DEPDB_DATA", payload)]);

    let result = CreoCodec
        .decode(&mut Cursor::new(data), &DecodeOptions::default())
        .expect("decode");
    let [r, a, _, _] = result.ir().design.parameters.as_slice() else {
        panic!("four curve-expression parameters");
    };

    assert_eq!(design::name(r), "r");
    assert_eq!((r.position, a.position), (Some(0), Some(1)));
    assert_eq!(design::value(r), None);
    assert_eq!(design::inputs(r), [&a.id]);
    let validation = cadmpeg_ir::validate_neutral(result.ir(), result.report().losses.clone())
        .expect("validate the neutral model");
    assert!(validation.is_ok(), "{validation:#?}");
}

#[test]
fn decode_retains_complete_scoped_curve_expression_dependencies() {
    let payload = b"\xe0\x00entity(crv_fr_eqn)\0\xe3\xe0\x01id\0\x07\
        \xe0\x0aexpression\0\xf8\x01value=d1:2+PARAM:FID_20+PI\0"
        .to_vec();
    let data = build_prt("c", &[("DEPDB_DATA", payload)]);

    let result = CreoCodec
        .decode(&mut Cursor::new(data), &DecodeOptions::default())
        .expect("decode");
    let [parameter] = result.ir().design.parameters.as_slice() else {
        panic!("one curve-expression parameter");
    };

    assert_eq!(design::text(parameter), "d1:2+PARAM:FID_20+PI");
    let coverage = result.report();
    assert_eq!(
        wire::coverage_count(
            &(coverage),
            crate::coverage::DECODED_ACTIVE_CURVE_EXPRESSION_ASSIGNMENT_COUNT.as_str()
        ),
        1
    );
    assert_eq!(
        wire::coverage_count(
            &(coverage),
            crate::coverage::TRANSFERRED_CURVE_EXPRESSION_PARAMETER_COUNT.as_str()
        ),
        1
    );
    assert_eq!(
        wire::coverage_count(
            &(coverage),
            crate::coverage::EVALUATED_ACTIVE_CURVE_EXPRESSION_ASSIGNMENT_COUNT.as_str()
        ),
        0
    );
}

#[test]
fn decode_retains_simultaneous_curve_expression_blocks() {
    let payload = b"\xe0\x00entity(crv_fr_eqn)\0\xe3\xe0\x01id\0\x07\
        \xe0\x0aexpression\0\xf8\x09area=100\0base=10\0SOLVE\0width=height+1\0\
        offset=base+1\0width*height=area\0FOR width, height\0\
        present=exists('width')\0result=area+1\0"
        .to_vec();
    let data = build_prt("c", &[("DEPDB_DATA", payload)]);

    let result = CreoCodec
        .decode(&mut Cursor::new(data), &DecodeOptions::default())
        .expect("decode");
    assert_eq!(
        result
            .ir()
            .design
            .parameters
            .iter()
            .map(design::name)
            .collect::<Vec<_>>(),
        ["area", "base", "offset", "present", "result"]
    );
    assert_eq!(
        result
            .ir()
            .design
            .parameters
            .iter()
            .map(design::value)
            .collect::<Vec<_>>(),
        [
            Some(Value::Real(100.0)),
            Some(Value::Real(10.0)),
            Some(Value::Real(11.0)),
            Some(Value::Real(1.0)),
            Some(Value::Real(101.0)),
        ]
    );

    let native = &result.ir().native.namespace("creo").unwrap().arenas()["curve_expressions"][0];
    assert_eq!(
        native.fields().unwrap()["solve_blocks"][0]["variables"][0],
        "width"
    );
    assert_eq!(
        native.fields().unwrap()["solve_blocks"][0]["variables"][1],
        "height"
    );
    assert_eq!(
        native.fields().unwrap()["solve_blocks"][0]["equations"][0]["left"],
        "width"
    );
    assert_eq!(
        native.fields().unwrap()["solve_blocks"][0]["equations"][0]["right"],
        "height+1"
    );
    assert_eq!(
        native.fields().unwrap()["solve_blocks"][0]["equations"][1]["dependencies"][2],
        "area"
    );
    assert_eq!(
        native.fields().unwrap()["solve_blocks"][0]["assignments"][0]["target"]["name"],
        "offset"
    );
    assert_eq!(
        native.fields().unwrap()["solve_blocks"][0]["assignments"][0]["dependencies"][0],
        "base"
    );
    assert_eq!(
        native.fields().unwrap()["solve_blocks"][0]["assignments"][0]["value"],
        11.0
    );
    assert_eq!(
        wire::coverage_count(
            result.report(),
            crate::coverage::DECODED_ACTIVE_CURVE_EXPRESSION_ASSIGNMENT_COUNT.as_str()
        ),
        5
    );
    assert_eq!(
        wire::coverage_count(
            result.report(),
            crate::coverage::EVALUATED_ACTIVE_CURVE_EXPRESSION_ASSIGNMENT_COUNT.as_str()
        ),
        5
    );
    assert_eq!(
        wire::coverage_count(
            result.report(),
            crate::coverage::DECODED_ACTIVE_CURVE_EXPRESSION_SOLVE_BLOCK_COUNT.as_str()
        ),
        1
    );
    assert_eq!(
        wire::coverage_count(
            result.report(),
            crate::coverage::DECODED_ACTIVE_CURVE_EXPRESSION_SIMULTANEOUS_EQUATION_COUNT.as_str()
        ),
        2
    );
    assert_eq!(
        wire::coverage_count(
            result.report(),
            crate::coverage::DECODED_ACTIVE_CURVE_EXPRESSION_SOLVE_ASSIGNMENT_COUNT.as_str()
        ),
        1
    );
    assert_eq!(
        wire::coverage_count(
            result.report(),
            crate::coverage::DECODED_ACTIVE_CURVE_EXPRESSION_SOLVE_VARIABLE_COUNT.as_str()
        ),
        2
    );
    assert_eq!(
        wire::coverage_count(
            result.report(),
            crate::coverage::UNRESOLVED_ACTIVE_CURVE_EXPRESSION_SOLVE_CONTROL_COUNT.as_str()
        ),
        0
    );
    assert_eq!(
        wire::coverage_count(
            result.report(),
            crate::coverage::EVALUATED_ACTIVE_CURVE_EXPRESSION_SOLVE_BLOCK_COUNT.as_str()
        ),
        0
    );
    assert_eq!(
        wire::coverage_count(
            result.report(),
            crate::coverage::EVALUATED_ACTIVE_CURVE_EXPRESSION_SOLVE_VARIABLE_COUNT.as_str()
        ),
        0
    );
    assert!(native.fields().unwrap()["solve_blocks"][0]["solutions"][0].is_null());
    assert!(native.fields().unwrap()["solve_blocks"][0]["solutions"][1].is_null());
}

#[test]
fn decode_evaluates_affine_simultaneous_curve_expression_blocks() {
    let payload = b"\xe0\x00entity(crv_fr_eqn)\0\xe3\xe0\x01id\0\x07\
        \xe0\x0aexpression\0\xf8\x08x=0\0y=0\0sum=10\0SOLVE\0\
        x+y=sum\0x-y=2\0FOR x,y\0product=x*y\0"
        .to_vec();
    let data = build_prt("c", &[("DEPDB_DATA", payload)]);

    let result = CreoCodec
        .decode(&mut Cursor::new(data), &DecodeOptions::default())
        .expect("decode affine solve block");

    let values = result
        .ir()
        .design
        .parameters
        .iter()
        .map(|parameter| (design::name(parameter), design::value(parameter)))
        .collect::<BTreeMap<_, _>>();
    assert_eq!(values["x"], Some(Value::Real(6.0)));
    assert_eq!(values["y"], Some(Value::Real(4.0)));
    assert_eq!(values["sum"], Some(Value::Real(10.0)));
    assert_eq!(values["product"], Some(Value::Real(24.0)));

    let native = &result.ir().native.namespace("creo").unwrap().arenas()["curve_expressions"][0];
    assert_eq!(
        native.fields().unwrap()["solve_blocks"][0]["solutions"][0],
        6.0
    );
    assert_eq!(
        native.fields().unwrap()["solve_blocks"][0]["solutions"][1],
        4.0
    );
    assert_eq!(
        wire::coverage_count(
            result.report(),
            crate::coverage::EVALUATED_ACTIVE_CURVE_EXPRESSION_SOLVE_BLOCK_COUNT.as_str()
        ),
        1
    );
    assert_eq!(
        wire::coverage_count(
            result.report(),
            crate::coverage::EVALUATED_ACTIVE_CURVE_EXPRESSION_SOLVE_VARIABLE_COUNT.as_str()
        ),
        2
    );
    assert!(!result.report().losses.iter().any(|loss| {
        loss.message
            .contains("ordered equations and unknowns without solved values")
    }));
}

#[test]
fn decode_leaves_a_nonconverging_nonlinear_solve_block_unsolved() {
    // x*x+1=0 has no real root: every line-search probe from a small
    // nonzero seed is valid and none improves the residual.
    let payload = b"\xe0\x00entity(crv_fr_eqn)\0\xe3\xe0\x01id\0\x07\
        \xe0\x0aexpression\0\xf8\x04x=0.0000001\0SOLVE\0x*x+1=0\0FOR x\0"
        .to_vec();
    let data = build_prt("c", &[("DEPDB_DATA", payload)]);

    let result = CreoCodec
        .decode(&mut Cursor::new(data), &DecodeOptions::default())
        .expect("the nonlinear solver ceiling is not a decode failure");

    let native = &result.ir().native.namespace("creo").unwrap().arenas()["curve_expressions"][0];
    assert!(native.fields().unwrap()["solve_blocks"][0]["solutions"][0].is_null());
    assert_eq!(
        wire::coverage_count(
            result.report(),
            crate::coverage::DECODED_ACTIVE_CURVE_EXPRESSION_SOLVE_BLOCK_COUNT.as_str()
        ),
        1
    );
    assert_eq!(
        wire::coverage_count(
            result.report(),
            crate::coverage::EVALUATED_ACTIVE_CURVE_EXPRESSION_SOLVE_BLOCK_COUNT.as_str()
        ),
        0
    );
    assert!(result.report().losses.iter().any(|loss| loss.code
        == crate::loss::CreoLossCode::CurveExpressionSolveUnresolved.kind()
        && loss
            .message
            .contains("1 active curve-equation simultaneous-solve block(s)")
        && loss
            .message
            .contains("MAX_NONLINEAR_SOLVE_LINE_SEARCH_STEPS")));
}

#[test]
fn decode_reports_a_doubling_relation_string_at_the_text_cap() {
    let mut payload = b"\xe0\x00entity(crv_fr_eqn)\0\xe3\xe0\x01id\0\x07\
        \xe0\x0aexpression\0\xf8\x0bs=\"aaaaaaaa\"\0"
        .to_vec();
    for _ in 0..10 {
        payload.extend_from_slice(b"s=s+s\0");
    }
    let data = build_prt("c", &[("DEPDB_DATA", payload)]);
    let result = CreoCodec
        .decode(&mut Cursor::new(data), &DecodeOptions::default())
        .expect("the relation text cap is not a decode failure");
    let capped = result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == crate::loss::CreoLossCode::CurveExpressionTextCapped.kind())
        .map(|loss| loss.message.as_str())
        .collect::<Vec<_>>();
    assert_eq!(
        capped,
        [
            "1 curve-equation relation condition(s) or assignment(s) have no value: their \
             string text exceeded MAX_RELATION_EXPRESSION_TEXT_BYTES."
        ]
    );
}

#[test]
fn decode_leaves_a_nonlinear_solve_block_unsolved_at_the_variable_cap() {
    let payload = b"\xe0\x00entity(crv_fr_eqn)\0\xe3\xe0\x01id\0\x07\
        \xe0\x0aexpression\0\xf8\x14\
x1=1\0x2=1\0x3=1\0x4=1\0x5=1\0x6=1\0x7=1\0x8=1\0x9=1\0\
SOLVE\0x1*x1=1\0x2*x2=1\0x3*x3=1\0x4*x4=1\0x5*x5=1\0x6*x6=1\0x7*x7=1\0x8*x8=1\0x9*x9=1\0\
FOR x1,x2,x3,x4,x5,x6,x7,x8,x9\0"
        .to_vec();
    let data = build_prt("c", &[("DEPDB_DATA", payload)]);
    let result = CreoCodec
        .decode(&mut Cursor::new(data), &DecodeOptions::default())
        .expect("the nonlinear variable cap is not a decode failure");
    assert!(result.report().losses.iter().any(|loss| loss.code
        == crate::loss::CreoLossCode::CurveExpressionSolveUnresolved.kind()
        && loss.message.contains("MAX_NONLINEAR_SOLVE_VARIABLES")));
}

fn solve_unresolved_losses(payload: Vec<u8>) -> Vec<String> {
    let data = build_prt("c", &[("DEPDB_DATA", payload)]);
    let result = CreoCodec
        .decode(&mut Cursor::new(data), &DecodeOptions::default())
        .expect("a local solver cap is not a decode failure");
    result
        .report()
        .losses
        .iter()
        .filter(|loss| {
            loss.code == crate::loss::CreoLossCode::CurveExpressionSolveUnresolved.kind()
        })
        .map(|loss| loss.message.clone())
        .collect()
}

#[test]
fn decode_names_no_cap_for_a_solve_block_another_seed_solved() {
    // A stalled seed spends the line-search cap on the first block, which the
    // declared value still solves. The second block's seeds reach both roots.
    let losses = solve_unresolved_losses(
        b"\xe0\x00entity(crv_fr_eqn)\0\xe3\xe0\x01id\0\x07\
        \xe0\x0aexpression\0\xf8\x08x=-2\0SOLVE\0x*x*x-3*x+3=0\0FOR x\0\
        y=2\0SOLVE\0y*y-4=0\0FOR y\0"
            .to_vec(),
    );
    assert_eq!(
        losses,
        [
            "1 active curve-equation simultaneous-solve block(s) retain their ordered equations \
          and unknowns without solved values or derived curves."
        ]
    );
}

#[test]
fn decode_names_every_cap_that_left_a_solve_block_unsolved() {
    let losses = solve_unresolved_losses(
        b"\xe0\x00entity(crv_fr_eqn)\0\xe3\xe0\x01id\0\x07\
        \xe0\x0aexpression\0\xf8\x18x=0.0000001\0SOLVE\0x*x+1=0\0FOR x\0\
x1=1\0x2=1\0x3=1\0x4=1\0x5=1\0x6=1\0x7=1\0x8=1\0x9=1\0\
SOLVE\0x1*x1=1\0x2*x2=1\0x3*x3=1\0x4*x4=1\0x5*x5=1\0x6*x6=1\0x7*x7=1\0x8*x8=1\0x9*x9=1\0\
FOR x1,x2,x3,x4,x5,x6,x7,x8,x9\0"
            .to_vec(),
    );
    assert_eq!(
        losses,
        [
            "2 active curve-equation simultaneous-solve block(s) retain their ordered equations \
          and unknowns without solved values or derived curves \
          (MAX_NONLINEAR_SOLVE_LINE_SEARCH_STEPS, MAX_NONLINEAR_SOLVE_VARIABLES)."
        ]
    );
}

#[test]
fn decode_evaluates_dimensioned_affine_simultaneous_curve_expression_blocks() {
    let payload = b"\xe0\x00entity(crv_fr_eqn)\0\xe3\xe0\x01id\0\x07\
        \xe0\x0aexpression\0\xf8\x06x=0[mm]\0y=0[mm]\0SOLVE\0\
        x+y=10[mm]\0x-y=2[mm]\0FOR x,y\0"
        .to_vec();
    let data = build_prt("c", &[("DEPDB_DATA", payload)]);

    let result = CreoCodec
        .decode(&mut Cursor::new(data), &DecodeOptions::default())
        .expect("decode dimensioned affine solve block");

    let values = result
        .ir()
        .design
        .parameters
        .iter()
        .map(|parameter| (design::name(parameter), design::value(parameter)))
        .collect::<BTreeMap<_, _>>();
    assert_eq!(values["x"], Some(Value::Length(6.0)));
    assert_eq!(values["y"], Some(Value::Length(4.0)));

    let native = &result.ir().native.namespace("creo").unwrap().arenas()["curve_expressions"][0];
    assert_eq!(
        native.fields().unwrap()["solve_blocks"][0]["solutions"][0],
        6.0
    );
    assert_eq!(
        native.fields().unwrap()["solve_blocks"][0]["solutions"][1],
        4.0
    );
    assert_eq!(
        wire::coverage_count(
            result.report(),
            crate::coverage::EVALUATED_ACTIVE_CURVE_EXPRESSION_SOLVE_VARIABLE_COUNT.as_str()
        ),
        2
    );
}

#[test]
fn decode_evaluates_dimensioned_relation_string_conversion() {
    let payload = b"\xe0\x00entity(crv_fr_eqn)\0\xe3\xe0\x01id\0\x07\
        \xe0\x0aexpression\0\xf8\x03length_text=rtos(1[in],1)\0\
        angle_text=rtos(0.5[rad],3)\0force_text=rtos(2[N],0)\0"
        .to_vec();
    let data = build_prt("c", &[("DEPDB_DATA", payload)]);

    let result = CreoCodec
        .decode(&mut Cursor::new(data), &DecodeOptions::default())
        .expect("decode");
    let values = result
        .ir()
        .design
        .parameters
        .iter()
        .map(|parameter| (design::name(parameter), design::value(parameter)))
        .collect::<std::collections::BTreeMap<_, _>>();

    assert_eq!(values["length_text"], Some(Value::Text("25.4".to_owned())));
    assert_eq!(values["angle_text"], Some(Value::Text("28.648".to_owned())));
    assert_eq!(values["force_text"], Some(Value::Text("2000".to_owned())));
    assert_eq!(
        wire::coverage_count(
            result.report(),
            crate::coverage::EVALUATED_ACTIVE_CURVE_EXPRESSION_ASSIGNMENT_COUNT.as_str()
        ),
        3
    );
    let validation = cadmpeg_ir::validate_neutral(result.ir(), result.report().losses.clone())
        .expect("validate the neutral model");
    assert!(validation.is_ok(), "{validation:#?}");
}

#[test]
fn decode_retains_scoped_model_name_call_as_model_context() {
    let payload = b"\xe0\x00entity(crv_fr_eqn)\0\xe3\xe0\x01id\0\x07\
        \xe0\x0aexpression\0\xf8\x01component_name=rel_model_name:27()\0"
        .to_vec();
    let data = build_prt("c", &[("DEPDB_DATA", payload)]);

    let result = CreoCodec
        .decode(&mut Cursor::new(data), &DecodeOptions::default())
        .expect("decode");
    let [parameter] = result.ir().design.parameters.as_slice() else {
        panic!("one curve-expression parameter");
    };

    assert_eq!(design::name(parameter), "component_name");
    assert_eq!(design::text(parameter), "rel_model_name:27()");
    assert_eq!(design::value(parameter), None);
    assert!(design::inputs(parameter).is_empty());
    let native = &result.ir().native.namespace("creo").unwrap().arenas()["curve_expressions"][0];
    assert!(native.fields().unwrap()["assignments"][0]["dependencies"]
        .as_array()
        .is_some_and(Vec::is_empty));
}

#[test]
fn decode_retains_scoped_assignment_targets_without_emitting_local_parameters() {
    let payload = b"\xe0\x00entity(crv_fr_eqn)\0\xe3\xe0\x01id\0\x07\
        \xe0\x0aexpression\0\xf8\x04\
        d7:0=3\0\
        width:fid_25:cid_12=5\0\
        copy=d7:0*2\0\
        present=exists('width:fid_25:cid_12')\0"
        .to_vec();
    let data = build_prt("c", &[("DEPDB_DATA", payload)]);

    let result = CreoCodec
        .decode(&mut Cursor::new(data), &DecodeOptions::default())
        .expect("decode");
    let [copy, present] = result.ir().design.parameters.as_slice() else {
        panic!("two local curve-expression parameters");
    };

    assert_eq!(design::name(copy), "copy");
    assert_eq!((copy.position, present.position), (Some(0), Some(1)));
    assert_eq!(design::value(copy), Some(Value::Real(6.0)));
    assert_eq!(design::name(present), "present");
    assert_eq!(design::value(present), Some(Value::Real(1.0)));
    let native = &result.ir().native.namespace("creo").unwrap().arenas()["curve_expressions"][0];
    assert_eq!(
        native.fields().unwrap()["assignments"][0]["target"]["kind"],
        "scoped_symbol"
    );
    assert_eq!(
        native.fields().unwrap()["assignments"][0]["target"]["name"],
        "d7:0"
    );
    assert_eq!(
        native.fields().unwrap()["assignments"][1]["target"]["name"],
        "width:fid_25:cid_12"
    );
    assert_eq!(
        wire::coverage_count(
            result.report(),
            (crate::coverage::DECODED_ACTIVE_CURVE_EXPRESSION_SCOPED_SYMBOL_ASSIGNMENT_COUNT)
                .as_str()
        ),
        2
    );
    assert_eq!(
        wire::coverage_count(
            result.report(),
            crate::coverage::TRANSFERRED_CURVE_EXPRESSION_PARAMETER_COUNT.as_str()
        ),
        2
    );
}

#[test]
fn decode_retains_system_symbol_targets_without_emitting_user_parameters() {
    let payload = b"\xe0\x00entity(crv_fr_eqn)\0\xe3\xe0\x01id\0\x07\
        \xe0\x0aexpression\0\xf8\x02d42=5\0result=d42+1\0"
        .to_vec();
    let data = build_prt("c", &[("DEPDB_DATA", payload)]);

    let result = CreoCodec
        .decode(&mut Cursor::new(data), &DecodeOptions::default())
        .expect("decode");
    let [parameter] = result.ir().design.parameters.as_slice() else {
        panic!("one local curve-expression parameter");
    };

    assert_eq!(design::name(parameter), "result");
    assert_eq!(parameter.position, Some(0));
    assert_eq!(design::value(parameter), Some(Value::Real(6.0)));
    assert_eq!(design::text(parameter), "d42+1");
    let native = &result.ir().native.namespace("creo").unwrap().arenas()["curve_expressions"][0];
    assert_eq!(
        native.fields().unwrap()["assignments"][0]["target"]["kind"],
        "system_symbol"
    );
    assert_eq!(
        native.fields().unwrap()["assignments"][0]["target"]["name"],
        "d42"
    );
    assert_eq!(
        native.fields().unwrap()["assignments"][0]["target"]["family"],
        "dimension"
    );
    assert_eq!(
        wire::coverage_count(
            result.report(),
            (crate::coverage::DECODED_ACTIVE_CURVE_EXPRESSION_SYSTEM_SYMBOL_ASSIGNMENT_COUNT)
                .as_str()
        ),
        1
    );
    assert_eq!(
        wire::coverage_count(
            result.report(),
            crate::coverage::TRANSFERRED_CURVE_EXPRESSION_PARAMETER_COUNT.as_str()
        ),
        1
    );
}

#[test]
fn decode_retains_registered_function_write_targets_without_emitting_parameters() {
    let payload = b"\xe0\x00entity(crv_fr_eqn)\0\xe3\xe0\x01id\0\x07\
        \xe0\x0aexpression\0\xf8\x02\
        store_value(component,row,column)=driver\0\
        result=1\0"
        .to_vec();
    let data = build_prt("c", &[("DEPDB_DATA", payload)]);

    let result = CreoCodec
        .decode(&mut Cursor::new(data), &DecodeOptions::default())
        .expect("decode");
    let [parameter] = result.ir().design.parameters.as_slice() else {
        panic!("one local curve-expression parameter");
    };

    assert_eq!(design::name(parameter), "result");
    let native = &result.ir().native.namespace("creo").unwrap().arenas()["curve_expressions"][0];
    assert_eq!(
        native.fields().unwrap()["assignments"][0]["target"]["kind"],
        "function_write"
    );
    assert_eq!(
        native.fields().unwrap()["assignments"][0]["target"]["name"],
        "store_value"
    );
    let fields = native.fields().unwrap();
    let arguments = fields["assignments"][0]["target"]["arguments"]
        .as_array()
        .expect("function arguments");
    assert_eq!(arguments.len(), 3);
    assert_eq!(arguments[0], "component");
    assert_eq!(arguments[1], "row");
    assert_eq!(arguments[2], "column");
    let dependencies = fields["assignments"][0]["dependencies"]
        .as_array()
        .expect("function dependencies");
    assert_eq!(dependencies.len(), 4);
    assert_eq!(dependencies[0], "component");
    assert_eq!(dependencies[1], "row");
    assert_eq!(dependencies[2], "column");
    assert_eq!(dependencies[3], "driver");
    assert_eq!(
        wire::coverage_count(
            result.report(),
            (crate::coverage::DECODED_ACTIVE_CURVE_EXPRESSION_FUNCTION_WRITE_ASSIGNMENT_COUNT)
                .as_str()
        ),
        1
    );
    assert_eq!(
        wire::coverage_count(
            result.report(),
            crate::coverage::TRANSFERRED_CURVE_EXPRESSION_PARAMETER_COUNT.as_str()
        ),
        1
    );
}

#[test]
fn decode_retains_table_cell_assignments_without_emitting_scalar_parameters() {
    let payload = b"\xe0\x00entity(crv_fr_eqn)\0\xe3\xe0\x01id\0\x07\
        \xe0\x0aexpression\0\xf8\x03\
        value(samples,row_index,column_index)=driver*2\0\
        VALUE(series,2)=5\0\
        after=value(samples,row_index,column_index)\0"
        .to_vec();
    let data = build_prt("c", &[("DEPDB_DATA", payload)]);

    let result = CreoCodec
        .decode(&mut Cursor::new(data), &DecodeOptions::default())
        .expect("decode");
    let [parameter] = result.ir().design.parameters.as_slice() else {
        panic!("one scalar curve-expression parameter");
    };
    assert_eq!(design::name(parameter), "after");
    assert_eq!(
        design::text(parameter),
        "value(samples,row_index,column_index)"
    );
    let native = &result.ir().native.namespace("creo").unwrap().arenas()["curve_expressions"][0];
    let first = &native.fields().unwrap()["assignments"][0];
    assert_eq!(first["target"]["kind"], "table_cell");
    assert_eq!(first["target"]["parameter"], "samples");
    assert_eq!(first["target"]["row"], "row_index");
    assert_eq!(first["target"]["column"], "column_index");
    assert_eq!(first["dependencies"][0], "samples");
    assert_eq!(first["dependencies"][1], "row_index");
    assert_eq!(first["dependencies"][2], "column_index");
    assert_eq!(first["dependencies"][3], "driver");
    let second = &native.fields().unwrap()["assignments"][1];
    assert_eq!(second["target"]["kind"], "table_cell");
    assert_eq!(second["target"]["parameter"], "series");
    assert_eq!(second["target"]["row"], "2");
    assert!(second["target"]["column"].is_null());
    assert_eq!(
        wire::coverage_count(
            result.report(),
            crate::coverage::DECODED_ACTIVE_CURVE_EXPRESSION_ASSIGNMENT_COUNT.as_str()
        ),
        3
    );
    assert_eq!(
        wire::coverage_count(
            result.report(),
            crate::coverage::TRANSFERRED_CURVE_EXPRESSION_PARAMETER_COUNT.as_str()
        ),
        1
    );
    assert_eq!(
        wire::coverage_count(
            result.report(),
            crate::coverage::DECODED_ACTIVE_CURVE_EXPRESSION_TABLE_CELL_ASSIGNMENT_COUNT.as_str()
        ),
        2
    );
}

#[test]
fn decode_binds_curve_expression_dependencies_to_unique_dimensions() {
    let featdefs = b"feat_defs_917\0\xe0\x01feat_id\0\x28\xe0\x00gsec2d_ptr\0\
        dimtab_ptr\0\xf8\x01\xf7\x81\x02\xfb\xe2\
        \xe0\x01type\0\x0a\xe0\x01value\0\xe4\
        \xe0\x01direct\0\x01\xe0\x01aux_value\0\x0f\
        \xe0\x01ext_id\0\x2a\xe0\x00relat_ptr\0"
        .to_vec();
    let expressions = b"\xe0\x00entity(crv_fr_eqn)\0\xe3\xe0\x01id\0\x07\
        \xe0\x0aexpression\0\xf8\x01result=d42+1[deg]\0"
        .to_vec();
    let data = build_prt(
        "c",
        &[
            ("FeatDefs", featdefs),
            ("MdlStatus", b"Extrude id 40\0".to_vec()),
            ("DEPDB_DATA", expressions),
        ],
    );

    let result = CreoCodec
        .decode(&mut Cursor::new(data), &DecodeOptions::default())
        .expect("decode");
    let dimension = design::parameter(result.ir(), "d42");
    let relation = design::parameter(result.ir(), "result");

    assert_eq!(design::inputs(relation), [&dimension.id]);
    assert_eq!(
        design::value(relation),
        Some(Value::Angle(1.0 + 1.0f64.to_radians()))
    );
    let validation = cadmpeg_ir::validate_neutral(result.ir(), result.report().losses.clone())
        .expect("validate the neutral model");
    assert!(validation.is_ok(), "{validation:#?}");
}

#[test]
fn decode_retains_prohibited_curve_expression_strings_without_values() {
    let payload = b"\xe0\x00entity(crv_fr_eqn)\0\xe3\xe0\x01id\0\x07\
        \xe0\x0aexpression\0\xf8\x06material='steel'\0label=material+'-'+itos(2)\0\
        length=string_length(label)\0match=label=='steel-2'\0formatted=rtos(123.456,2)\0\
        kind=rel_model_type()\0"
        .to_vec();
    let data = build_prt("c", &[("DEPDB_DATA", payload)]);

    let result = CreoCodec
        .decode(&mut Cursor::new(data), &DecodeOptions::default())
        .expect("decode");
    let parameters = &result.ir().design.parameters;

    assert!(parameters.iter().all(|parameter| parameter.value.is_none()));
    let native = &result
        .ir()
        .native
        .namespace("creo")
        .expect("Creo native data")
        .arenas()["curve_expressions"][0];
    assert_eq!(native.fields().unwrap()["prohibited_constructs"][0], "itos");
    let coverage = result.report();
    assert_eq!(
        wire::coverage_count(
            &(coverage),
            crate::coverage::PROHIBITED_ACTIVE_CURVE_EXPRESSION_RECORD_COUNT.as_str()
        ),
        1
    );
    assert_eq!(
        wire::coverage_count(
            &(coverage),
            crate::coverage::PROHIBITED_ACTIVE_CURVE_EXPRESSION_KIND_COUNT.as_str()
        ),
        1
    );
    assert!(result.report().losses.iter().any(|loss| {
        loss.code.category() == cadmpeg_ir::report::loss::LossCategory::DesignIntent
            && loss.severity == cadmpeg_ir::report::Severity::Warning
            && loss.message.contains(
                "1 active curve-equation record(s) containing prohibited datum-curve constructs \
                 were not evaluated",
            )
    }));
    assert!(result.report().losses.iter().any(|loss| {
        loss.code.category() == cadmpeg_ir::report::loss::LossCategory::DesignIntent
            && loss.severity == cadmpeg_ir::report::Severity::Warning
            && loss.message.contains(
                "1 prohibited datum-curve construct(s) across active curve-equation records were \
                 not evaluated",
            )
    }));
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.message.contains(
            "1 active curve-equation record(s) containing prohibited datum-curve constructs"
        )));
    assert_eq!(
        native.fields().unwrap()["assignments"][4]["expression"],
        "rtos(123.456,2)"
    );
    assert!(native.fields().unwrap()["assignments"][5]["value"].is_null());
    assert_eq!(design::text(&parameters[4]), "rtos(123.456,2)");
    assert_eq!(design::text(&parameters[5]), "rel_model_type()");
    assert_eq!(design::value(&parameters[5]), None);
    let validation = cadmpeg_ir::validate_neutral(result.ir(), result.report().losses.clone())
        .expect("validate the neutral model");
    assert!(validation.is_ok(), "{validation:#?}");
}

#[test]
fn decode_evaluates_relation_model_name_from_unique_counted_header() {
    let payload = b"\xe0\x00entity(crv_fr_eqn)\0\xe3\xe0\x01id\0\x07\
        \xe0\x0aexpression\0\xf8\x01name=rel_model_name()\0"
        .to_vec();
    let mut data = build_prt("c", &[("DEPDB_DATA", payload)]);
    let header_end = data
        .windows(b"#-END_OF_UGC_HEADER\n".len())
        .position(|window| window == b"#-END_OF_UGC_HEADER\n")
        .expect("header end");
    data.splice(
        header_end..header_end,
        b"#- CMNM 00bwidget.prt \n".iter().copied(),
    );

    let result = CreoCodec
        .decode(&mut Cursor::new(data), &DecodeOptions::default())
        .expect("decode");
    let [parameter] = result.ir().design.parameters.as_slice() else {
        panic!("one curve-expression parameter")
    };
    assert_eq!(
        design::value(parameter),
        Some(Value::Text("widget".to_owned()))
    );
}

#[test]
fn decode_transfers_new_relation_parameter_unit_declarations() {
    let payload = b"\xe0\x00entity(crv_fr_eqn)\0\xe3\xe0\x01id\0\x07\
        \xe0\x0aexpression\0\xf8\x05span[inch]=2\0copy=span+25.4[mm]\0\
        stress[N/mm^2]=2\0angle=atan2(span,25.4[mm])\0freezing[C]=0\0"
        .to_vec();
    let data = build_prt("c", &[("DEPDB_DATA", payload)]);

    let result = CreoCodec
        .decode(&mut Cursor::new(data), &DecodeOptions::default())
        .expect("decode");
    let parameters = &result.ir().design.parameters;
    assert_eq!(parameters.len(), 5);
    assert_eq!(design::name(&parameters[0]), "span");
    assert_eq!(design::value(&parameters[0]), Some(Value::Length(50.8)));
    let Some(Value::Length(copy)) = design::value(&parameters[1]) else {
        panic!("dimensioned copy");
    };
    assert!((copy - 76.2).abs() < 1.0e-12);
    let native = &result.ir().native.namespace("creo").unwrap().arenas()["curve_expressions"][0];
    assert_eq!(
        native.fields().unwrap()["assignments"][0]["target"]["name"],
        "span"
    );
    assert_eq!(
        native.fields().unwrap()["assignments"][0]["target"]["declared_unit"],
        "inch"
    );
    assert_eq!(
        native.fields().unwrap()["assignments"][2]["target"]["declared_unit"],
        "N/mm^2"
    );
    assert_eq!(
        parameters[2].value,
        FiniteReal::new(2_000.0).map(ParameterValue::Number)
    );
    assert_eq!(
        native.fields().unwrap()["assignments"][2]["value"]["value"],
        2_000.0
    );
    assert_eq!(
        native.fields().unwrap()["assignments"][2]["value"]["length_power"],
        -1
    );
    let Some(Value::Angle(angle)) = design::value(&parameters[3]) else {
        panic!("angle parameter");
    };
    assert!((angle - 2.0f64.atan()).abs() < 1.0e-12);
    assert_eq!(
        native.fields().unwrap()["assignments"][4]["target"]["declared_unit"],
        "C"
    );
    assert_eq!(
        native.fields().unwrap()["assignments"][4]["value"]["value"],
        273.15
    );
    assert_eq!(
        native.fields().unwrap()["assignments"][4]["value"]["temperature_power"],
        1
    );
    assert_eq!(design::value(&parameters[4]), None);
}

#[test]
fn decode_transfers_curve_expression_conditional_activation() {
    let payload = b"\xe0\x00entity(crv_fr_eqn)\0\xe3\xe0\x01id\0\x07\
        \xe0\x0aexpression\0\xf8\x07a=YES\0IF a\0value=5\0ELSE\0value=9\0ENDIF\0z=value\0"
        .to_vec();
    let data = build_prt("c", &[("DEPDB_DATA", payload)]);

    let result = CreoCodec
        .decode(&mut Cursor::new(data), &DecodeOptions::default())
        .expect("decode");
    let parameters = &result.ir().design.parameters;
    assert_eq!(parameters.len(), 4);
    let native = &result.ir().native.namespace("creo").unwrap().arenas()["curve_expressions"][0];
    for (index, activation) in ["active", "active", "inactive", "active"]
        .into_iter()
        .enumerate()
    {
        assert_eq!(
            native.fields().unwrap()["assignments"][index]["activation"],
            activation
        );
    }
    assert_eq!(design::value(&parameters[3]), None);
    assert_eq!(design::inputs(&parameters[3]), [&parameters[1].id]);
    let curve_expression_fields = result
        .ir()
        .native
        .namespace("creo")
        .expect("Creo native data")
        .arenas()["curve_expressions"][0]
        .fields()
        .unwrap();
    let native_assignments = curve_expression_fields["assignments"]
        .as_array()
        .expect("assignments");
    assert_eq!(native_assignments[2]["activation"], "inactive");
    let prohibited = curve_expression_fields["prohibited_constructs"]
        .as_array()
        .expect("prohibited constructs");
    assert_eq!(prohibited.len(), 3);
    assert_eq!(prohibited[0], "else");
    assert_eq!(prohibited[1], "endif");
    assert_eq!(prohibited[2], "if");
    let coverage = result.report();
    assert_eq!(
        wire::coverage_count(
            &(coverage),
            crate::coverage::ACTIVE_CURVE_EXPRESSION_ASSIGNMENT_COUNT.as_str()
        ),
        3
    );
    assert_eq!(
        wire::coverage_count(
            &(coverage),
            crate::coverage::INACTIVE_CURVE_EXPRESSION_ASSIGNMENT_COUNT.as_str()
        ),
        1
    );
    assert_eq!(
        wire::coverage_count(
            &(coverage),
            crate::coverage::CONDITIONAL_CURVE_EXPRESSION_ASSIGNMENT_COUNT.as_str()
        ),
        0
    );
}

#[test]
fn decode_resolves_positive_local_exists_before_declaration() {
    let payload = b"\xe0\x00entity(crv_fr_eqn)\0\xe3\xe0\x01id\0\x07\
        \xe0\x0aexpression\0\xf8\x06IF exists('later')\0value=5\0ELSE\0\
        value=9\0ENDIF\0later=1\0"
        .to_vec();
    let data = build_prt("c", &[("DEPDB_DATA", payload)]);

    let result = CreoCodec
        .decode(&mut Cursor::new(data), &DecodeOptions::default())
        .expect("decode");
    let parameters = &result.ir().design.parameters;
    assert_eq!(parameters.len(), 3);
    let native = &result.ir().native.namespace("creo").unwrap().arenas()["curve_expressions"][0];
    for (index, activation) in ["active", "inactive"].into_iter().enumerate() {
        assert_eq!(
            native.fields().unwrap()["assignments"][index]["activation"],
            activation
        );
    }
    assert_eq!(design::value(&parameters[0]), None);
    assert_eq!(design::value(&parameters[1]), None);
    assert_eq!(design::value(&parameters[2]), None);
}

#[test]
fn decode_retains_cyclic_curve_expression_dependencies_without_invalid_edges() {
    let payload = b"\xe0\x00entity(crv_fr_eqn)\0\xe3\xe0\x01id\0\x07\
        \xe0\x0aexpression\0\xf8\x04r=a\0a=r\0theta=t*360\0z=1\0"
        .to_vec();
    let data = build_prt("c", &[("DEPDB_DATA", payload)]);

    let result = CreoCodec
        .decode(&mut Cursor::new(data), &DecodeOptions::default())
        .expect("decode");
    let [r, a, _, _] = result.ir().design.parameters.as_slice() else {
        panic!("four curve-expression parameters");
    };

    assert!(design::inputs(r).is_empty());
    assert_eq!(design::text(r), "a");
    assert!(design::inputs(a).is_empty());
    assert_eq!(design::text(a), "r");
    let validation = cadmpeg_ir::validate_neutral(result.ir(), result.report().losses.clone())
        .expect("validate the neutral model");
    assert!(validation.is_ok(), "{validation:#?}");
}

#[test]
fn decode_transfers_reassigned_curve_expression_names_without_identity_collisions() {
    let payload = b"\xe0\x00entity(crv_fr_eqn)\0\xe3\xe0\x01id\0\x07\
        \xe0\x0aexpression\0\xf8\x04r=1\0R=2\0theta=t*360\0z=r\0"
        .to_vec();
    let data = build_prt("c", &[("DEPDB_DATA", payload)]);

    let result = CreoCodec
        .decode(&mut Cursor::new(data), &DecodeOptions::default())
        .expect("decode");

    assert_eq!(
        result
            .ir()
            .design
            .parameters
            .iter()
            .map(design::name)
            .collect::<Vec<_>>(),
        ["r#1", "R#2", "theta", "z"]
    );
    assert_eq!(design::text(&result.ir().design.parameters[3]), "r");
    assert!(design::inputs(&result.ir().design.parameters[3]).is_empty());
    assert_eq!(
        result
            .ir()
            .native
            .namespace("creo")
            .expect("Creo native data")
            .arenas()["curve_expressions"][0]
            .fields()
            .unwrap()["assignments"]
            .as_array()
            .expect("assignments")
            .len(),
        4
    );
    let validation = cadmpeg_ir::validate_neutral(result.ir(), result.report().losses.clone())
        .expect("validate the neutral model");
    assert!(validation.is_ok(), "{validation:#?}");
}

#[test]
fn decode_places_helix_from_complete_curve_expression_frame() {
    let payload = b"\xe0\x00entity(crv_fr_eqn)\0\xe3\xe0\x01id\0\x07\
        \xe0\x02local_sys\0\xf9\x04\x03\xe4\x0f\x0f\x0f\x0f\x0f\x18\xe5\x0f\x0f\x0f\
        \xe0\x0aexpression\0\xf8\x03r=5\0theta=0-t*360\0z=-2+10*t\0"
        .to_vec();
    let data = build_prt("c", &[("DEPDB_DATA", payload)]);

    let result = CreoCodec
        .decode(&mut Cursor::new(data), &DecodeOptions::default())
        .expect("decode");
    assert_eq!(result.ir().geometry.procedural_curves.len(), 1);
    let cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition::Helix(helix_payload) =
        &result.ir().geometry.procedural_curves[0].definition()
    else {
        panic!("placed helix");
    };
    let angle_range = helix_payload.angle_range();
    let center = helix_payload.center().as_raw();
    let major = helix_payload.major();
    let minor = helix_payload.minor();
    let pitch = helix_payload.pitch();
    let apex_factor = helix_payload.apex_factor();
    let axis = helix_payload.axis();

    assert_eq!(angle_range.get(), [0.0, std::f64::consts::TAU]);
    assert_eq!(*center, cadmpeg_ir::math::Point3::new(0.0, 0.0, -2.0));
    assert_eq!(*major, cadmpeg_ir::math::Vector3::new(5.0, 0.0, 0.0));
    assert_eq!(*minor, cadmpeg_ir::math::Vector3::new(0.0, -5.0, 0.0));
    assert_eq!(*pitch, cadmpeg_ir::math::Vector3::new(0.0, 0.0, 10.0));
    assert_eq!(apex_factor.get(), 0.0);
    assert_eq!(*axis, cadmpeg_ir::math::Vector3::new(0.0, 0.0, 1.0));
}

#[test]
fn decode_places_helix_from_rank_two_curve_expression_frame() {
    let payload = b"\xe0\x00entity(crv_fr_eqn)\0\xe3\xe0\x01id\0\x07\
        \xe0\x02local_sys\0\xf9\x04\x03\x18\xe4\x0f\xe4\x18\xe5\x0f\x18\xe6\
        \xe0\x0aexpression\0\xf8\x03r=5\0theta=t*360\0z=10*t\0"
        .to_vec();
    let data = build_prt("c", &[("DEPDB_DATA", payload)]);

    let result = CreoCodec
        .decode(&mut Cursor::new(data), &DecodeOptions::default())
        .expect("decode");
    let cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition::Helix(helix_payload) =
        &result.ir().geometry.procedural_curves[0].definition()
    else {
        panic!("placed helix");
    };
    let center = helix_payload.center().as_raw();
    let major = helix_payload.major();
    let minor = helix_payload.minor();
    let pitch = helix_payload.pitch();
    let axis = helix_payload.axis();

    assert_eq!(*center, cadmpeg_ir::math::Point3::new(0.0, 0.0, 0.0));
    assert_eq!(*major, cadmpeg_ir::math::Vector3::new(0.0, 5.0, 0.0));
    assert_eq!(*minor, cadmpeg_ir::math::Vector3::new(5.0, 0.0, 0.0));
    assert_eq!(*pitch, cadmpeg_ir::math::Vector3::new(0.0, 0.0, -10.0));
    assert_eq!(*axis, cadmpeg_ir::math::Vector3::new(0.0, 0.0, -1.0));
}
