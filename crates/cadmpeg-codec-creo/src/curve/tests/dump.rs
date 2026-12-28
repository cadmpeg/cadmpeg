// SPDX-License-Identifier: Apache-2.0

use crate::test_support::decode_section;
use cadmpeg_test_support::wire;

use crate::test_support::build_prt;
use crate::test_support::test_design as design;
use crate::test_support::test_design::Value;

use cadmpeg_ir::codec::DecodeResult;
use cadmpeg_ir::geometry::helix::HelixCurveConstruction;
use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
use cadmpeg_ir::native::NativeRecord;

fn curve_expression_record(result: &DecodeResult) -> &NativeRecord {
    &result.ir().native.namespace_any("creo").unwrap().arenas()["curve_expressions"][0]
}

fn placed_helix(result: &DecodeResult) -> &HelixCurveConstruction {
    assert_eq!(result.ir().geometry.procedural_curves.len(), 1);
    let ProceduralCurveDefinition::Helix(helix) =
        &result.ir().geometry.procedural_curves[0].definition()
    else {
        panic!("placed helix");
    };
    helix
}

#[test]
fn decode_reports_a_doubling_relation_string_at_the_text_cap() {
    let mut payload = b"\xe0\x00entity(crv_fr_eqn)\0\xe3\xe0\x01id\0\x07\
        \xe0\x0aexpression\0\xf8\x0bs=\"aaaaaaaa\"\0"
        .to_vec();
    for _ in 0..10 {
        payload.extend_from_slice(b"s=s+s\0");
    }
    let result = decode_section("DEPDB_DATA", payload);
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
            "Relation conditions or assignments of these curve equations have no value because \
             their string text exceeded MAX_RELATION_EXPRESSION_TEXT_BYTES: 7"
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
    let result = decode_section("DEPDB_DATA", payload);
    assert!(result.report().losses.iter().any(|loss| loss.code
        == crate::loss::CreoLossCode::CurveExpressionSolveUnresolved.kind()
        && loss.message.contains("MAX_NONLINEAR_SOLVE_VARIABLES")));
}

fn solve_unresolved_losses(payload: Vec<u8>) -> Vec<String> {
    let result = decode_section("DEPDB_DATA", payload);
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
    let losses = solve_unresolved_losses(
        b"\xe0\x00entity(crv_fr_eqn)\0\xe3\xe0\x01id\0\x07\
        \xe0\x0aexpression\0\xf8\x08x=-2\0SOLVE\0x*x*x-3*x+3=0\0FOR x\0\
        y=2\0SOLVE\0y*y-4=0\0FOR y\0"
            .to_vec(),
    );
    let [loss] = losses.as_slice() else {
        panic!("one loss names the unsolved block: {losses:?}");
    };
    assert!(loss.ends_with(": 7 (byte 178)"), "{loss}");
}

#[test]
fn a_solve_block_without_its_unknowns_is_reported() {
    let payload = b"\xe0\x00entity(crv_fr_eqn)\0\xe3\xe0\x01id\0\x07\
        \xe0\x0aexpression\0\xf8\x03x=1\0SOLVE\0x*x-4=0\0"
        .to_vec();
    let result = decode_section("DEPDB_DATA", payload);
    let code = crate::loss::CreoLossCode::CurveExpressionSolveControlUnresolved.kind();
    let losses = result.report().losses.iter();
    assert_eq!(losses.filter(|loss| loss.code == code).count(), 1);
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

    let result = crate::test_support::decode_prt(&data);
    let dimension = design::parameter(result.ir(), "d42");
    let relation = design::parameter(result.ir(), "result");

    assert_eq!(design::inputs(relation), [&dimension.id]);
    assert_eq!(
        design::value(relation),
        Some(Value::Angle(1.0 + 1.0f64.to_radians()))
    );
    let validation =
        cadmpeg_check::validate::validate_neutral(result.ir()).expect("validate the neutral model");
    assert!(validation.is_ok(), "{validation:#?}");
}

#[test]
fn decode_retains_prohibited_curve_expression_strings_without_values() {
    let payload = b"\xe0\x00entity(crv_fr_eqn)\0\xe3\xe0\x01id\0\x07\
        \xe0\x0aexpression\0\xf8\x06material='steel'\0label=material+'-'+itos(2)\0\
        length=string_length(label)\0match=label=='steel-2'\0formatted=rtos(123.456,2)\0\
        kind=rel_model_type()\0"
        .to_vec();
    let result = decode_section("DEPDB_DATA", payload);
    let parameters = &result.ir().design.parameters;

    assert!(parameters.iter().all(|parameter| parameter.value.is_none()));
    let native = curve_expression_record(&result);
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
    for code in [
        crate::loss::CreoLossCode::CurveExpressionProhibited,
        crate::loss::CreoLossCode::CurveExpressionKindProhibited,
    ] {
        let losses = result.report().losses.iter();
        let [loss] = losses
            .filter(|loss| loss.code == code.kind())
            .collect::<Vec<_>>()[..]
        else {
            panic!("one loss under {code:?}");
        };
        assert_eq!(
            loss.code.category(),
            cadmpeg_ir::report::loss::LossCategory::DesignIntent
        );
        assert_eq!(loss.severity, cadmpeg_ir::report::Severity::Warning);
    }
    assert_eq!(
        native.fields().unwrap()["assignments"][4]["expression"],
        "rtos(123.456,2)"
    );
    assert!(native.fields().unwrap()["assignments"][5]["value"].is_null());
    assert_eq!(design::text(&parameters[4]), "rtos(123.456,2)");
    assert_eq!(design::text(&parameters[5]), "rel_model_type()");
    assert_eq!(design::value(&parameters[5]), None);
    let validation =
        cadmpeg_check::validate::validate_neutral(result.ir()).expect("validate the neutral model");
    assert!(validation.is_ok(), "{validation:#?}");
}

#[test]
fn decode_retains_cyclic_curve_expression_dependencies_without_invalid_edges() {
    let payload = b"\xe0\x00entity(crv_fr_eqn)\0\xe3\xe0\x01id\0\x07\
        \xe0\x0aexpression\0\xf8\x04r=a\0a=r\0theta=t*360\0z=1\0"
        .to_vec();
    let result = decode_section("DEPDB_DATA", payload);
    let [r, a, _, _] = result.ir().design.parameters.as_slice() else {
        panic!("four curve-expression parameters");
    };

    assert!(design::inputs(r).is_empty());
    assert_eq!(design::text(r), "a");
    assert!(design::inputs(a).is_empty());
    assert_eq!(design::text(a), "r");
    let validation =
        cadmpeg_check::validate::validate_neutral(result.ir()).expect("validate the neutral model");
    assert!(validation.is_ok(), "{validation:#?}");
}

#[test]
fn decode_transfers_reassigned_curve_expression_names_without_identity_collisions() {
    let payload = b"\xe0\x00entity(crv_fr_eqn)\0\xe3\xe0\x01id\0\x07\
        \xe0\x0aexpression\0\xf8\x04r=1\0R=2\0theta=t*360\0z=r\0"
        .to_vec();
    let result = decode_section("DEPDB_DATA", payload);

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
            .namespace_any("creo")
            .expect("Creo native data")
            .arenas()["curve_expressions"][0]
            .fields()
            .unwrap()["assignments"]
            .as_array()
            .expect("assignments")
            .len(),
        4
    );
    let validation =
        cadmpeg_check::validate::validate_neutral(result.ir()).expect("validate the neutral model");
    assert!(validation.is_ok(), "{validation:#?}");
}

#[test]
fn decode_places_helix_from_complete_curve_expression_frame() {
    let payload = b"\xe0\x00entity(crv_fr_eqn)\0\xe3\xe0\x01id\0\x07\
        \xe0\x02local_sys\0\xf9\x04\x03\xe4\x0f\x0f\x0f\x0f\x0f\x18\xe5\x0f\x0f\x0f\
        \xe0\x0aexpression\0\xf8\x03r=5\0theta=0-t*360\0z=-2+10*t\0"
        .to_vec();
    let result = decode_section("DEPDB_DATA", payload);
    let helix_payload = placed_helix(&result);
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
fn rel_model_type_in_assembly_is_not_part() {
    let expr = b"\xe0\x00entity(crv_fr_eqn)\0\xe3\xe0\x01id\0\x07\
        \xe0\x0aexpression\0\xf8\x01kind=rel_model_type()\0"
        .to_vec();
    let data = crate::test_support::build_asm_sections(&[("FullMData", expr)]);
    let scan = crate::container::scan_bytes_ok(data);
    let kind = scan
        .curves
        .expressions
        .iter()
        .flat_map(|record| record.assignments.iter())
        .find(|assignment| assignment.parameter_target().map(|(n, _)| n) == Some("kind"))
        .and_then(|assignment| assignment.value.as_ref());
    assert_eq!(
        kind,
        Some(&crate::curve::CurveExpressionValue::String(
            "assembly".to_owned()
        ))
    );
}
