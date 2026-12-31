// SPDX-License-Identifier: Apache-2.0
//! Integration tests for STEP length-unit reporting and assumed-default losses.

use cadmpeg_ir::codec::write::{EncodeInput, Encoder};
use cadmpeg_ir::codec::DecodeResult;
use cadmpeg_ir::design::units::UnitSymbol;
use cadmpeg_ir::report::Severity;
use serde_json::Value;

use crate::loss::StepLossCode;
use crate::test_support::exchange::decode_source;
use crate::StepCodec;

fn decode_exchange(data_section: &str) -> DecodeResult {
    let source = format!(
        "ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION(('length unit check'),'2;1');\n\
         FILE_NAME('length-unit','2026-12-15T00:00:00',('cadmpeg'),('cadmpeg'),'cadmpeg-step','','');\n\
         FILE_SCHEMA(('AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF'));\n\
         ENDSEC;\nDATA;\n{data_section}\nENDSEC;\nEND-ISO-10303-21;\n"
    );
    decode_source(source.as_bytes())
}

fn step_length_unit_json(result: &DecodeResult) -> Value {
    let record = result
        .ir()
        .native
        .namespace_any("step")
        .and_then(|ns| ns.arenas().get("length_units"))
        .and_then(|records| records.first())
        .expect("step length_units record present");
    cadmpeg_core::serde_erase::json::to_value(record).expect("serialize length_units native record")
}

fn single_point_x(result: &DecodeResult) -> f64 {
    let point = result
        .ir()
        .geometry
        .points
        .iter()
        .find(|point| point.id.as_str() == "step:data:point#10")
        .expect("decoded CARTESIAN_POINT #10");
    point.position().get().x
}

fn wrap_point_with_product(context_ref: &str, units_section: &str) -> String {
    format!(
        "{units_section}\n\
         #20=(GEOMETRIC_REPRESENTATION_CONTEXT(3) {context_ref} REPRESENTATION_CONTEXT('model','3D'));\n\
         #10=CARTESIAN_POINT('p',(1.,0.,0.));\n\
         #21=SHAPE_REPRESENTATION('body',(#10),#20);\n\
         #22=PRODUCT('P1','Part','',(#23));\n\
         #23=PRODUCT_CONTEXT('',#24,'mechanical');\n\
         #24=APPLICATION_CONTEXT('automotive design');\n\
         #25=PRODUCT_DEFINITION_FORMATION('A','',#22);\n\
         #26=PRODUCT_DEFINITION('design','',#25,#27);\n\
         #27=PRODUCT_DEFINITION_CONTEXT('part definition',#24,'design');\n\
         #28=PRODUCT_DEFINITION_SHAPE('','',#26);\n\
         #29=SHAPE_DEFINITION_REPRESENTATION(#28,#21);"
    )
}

#[test]
fn step_reader_states_declared_units_and_assumed_millimetre_default() {
    let mm_step = wrap_point_with_product(
        "GLOBAL_UNIT_ASSIGNED_CONTEXT((#1,#2))",
        "#1=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.));\n\
         #2=(NAMED_UNIT(*) PLANE_ANGLE_UNIT() SI_UNIT($,.RADIAN.));",
    );
    let mm_result = decode_exchange(&mm_step);
    assert!((single_point_x(&mm_result) - 1.0).abs() < 1.0e-12);
    let mm_json = step_length_unit_json(&mm_result);
    assert_eq!(mm_json["status"], "declared");
    assert_eq!(mm_json["factor_to_mm"], 1.0);
    assert!(mm_json.get("assumed_default").is_none() || mm_json["assumed_default"].is_null());
    assert_eq!(mm_json["declared"]["kind"], "si");
    assert_eq!(mm_json["declared"]["unit"], "METRE");
    assert_eq!(mm_json["declared"]["prefix"], "MILLI");
    assert_eq!(mm_json["declared"]["factor_to_mm"], 1.0);
    assert_eq!(
        mm_result.ir().model.product_definitions[0]
            .units
            .as_ref()
            .map(|u| (u.length, u.angle)),
        Some((UnitSymbol::Mm, Some(UnitSymbol::Rad)))
    );
    assert!(!mm_result.report().losses.iter().any(|loss| {
        loss.code == StepLossCode::DocumentLengthUnitAssumed.kind()
            || loss.code == StepLossCode::DocumentLengthUnitUnresolved.kind()
    }));

    let m_step = wrap_point_with_product(
        "GLOBAL_UNIT_ASSIGNED_CONTEXT((#1,#2))",
        "#1=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT($,.METRE.));\n\
         #2=(NAMED_UNIT(*) PLANE_ANGLE_UNIT() SI_UNIT($,.RADIAN.));",
    );
    let m_result = decode_exchange(&m_step);
    assert!((single_point_x(&m_result) - 1000.0).abs() < 1.0e-9);
    let m_json = step_length_unit_json(&m_result);
    assert_eq!(m_json["status"], "declared");
    assert_eq!(m_json["factor_to_mm"], 1000.0);
    assert_eq!(m_json["declared"]["kind"], "si");
    assert_eq!(m_json["declared"]["unit"], "METRE");
    assert_eq!(m_json["declared"]["prefix"], Value::Null);
    assert_eq!(m_json["declared"]["factor_to_mm"], 1000.0);
    assert_eq!(
        m_result.ir().model.product_definitions[0]
            .units
            .as_ref()
            .map(|u| u.length),
        Some(UnitSymbol::M)
    );
    assert!(!m_result.report().losses.iter().any(|loss| {
        loss.code == StepLossCode::DocumentLengthUnitAssumed.kind()
            || loss.code == StepLossCode::DocumentLengthUnitUnresolved.kind()
    }));

    let inch_step = wrap_point_with_product(
        "GLOBAL_UNIT_ASSIGNED_CONTEXT((#3,#4))",
        "#1=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.));\n\
         #2=LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE(25.4),#1);\n\
         #3=(CONVERSION_BASED_UNIT('inch',#2) LENGTH_UNIT() NAMED_UNIT(*));\n\
         #4=(NAMED_UNIT(*) PLANE_ANGLE_UNIT() SI_UNIT($,.RADIAN.));",
    );
    let inch_result = decode_exchange(&inch_step);
    assert!((single_point_x(&inch_result) - 25.4).abs() < 1.0e-12);
    let inch_json = step_length_unit_json(&inch_result);
    assert_eq!(inch_json["status"], "declared");
    assert_eq!(inch_json["factor_to_mm"], 25.4);
    assert_eq!(inch_json["declared"]["kind"], "conversion_based");
    assert_eq!(inch_json["declared"]["name"], "inch");
    assert_eq!(inch_json["declared"]["conversion_factor"], 25.4);
    assert_eq!(inch_json["declared"]["factor_to_mm"], 25.4);
    assert_eq!(inch_json["declared"]["reference_unit"]["kind"], "si");
    assert_eq!(inch_json["declared"]["reference_unit"]["unit"], "METRE");
    assert_eq!(inch_json["declared"]["reference_unit"]["prefix"], "MILLI");
    assert_eq!(
        inch_result.ir().model.product_definitions[0]
            .units
            .as_ref()
            .map(|u| u.length),
        Some(UnitSymbol::In)
    );
    assert!(!inch_result.report().losses.iter().any(|loss| {
        loss.code == StepLossCode::DocumentLengthUnitAssumed.kind()
            || loss.code == StepLossCode::DocumentLengthUnitUnresolved.kind()
    }));

    let unspecified_step = wrap_point_with_product(
        "GLOBAL_UNIT_ASSIGNED_CONTEXT((#1))",
        "#1=(NAMED_UNIT(*) PLANE_ANGLE_UNIT() SI_UNIT($,.RADIAN.));",
    );
    let unspecified_result = decode_exchange(&unspecified_step);
    assert!((single_point_x(&unspecified_result) - 1.0).abs() < 1.0e-12);
    let unspecified_json = step_length_unit_json(&unspecified_result);
    assert_eq!(unspecified_json["status"], "unspecified");
    assert_eq!(unspecified_json["assumed_default"], "millimeter");
    assert_eq!(unspecified_json["factor_to_mm"], 1.0);
    assert!(unspecified_json.get("declared").is_none() || unspecified_json["declared"].is_null());
    assert!(unspecified_result.ir().model.product_definitions[0]
        .units
        .is_none());
    let assumed_losses: Vec<_> = unspecified_result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == StepLossCode::DocumentLengthUnitAssumed.kind())
        .collect();
    assert_eq!(assumed_losses.len(), 1);
    assert_eq!(assumed_losses[0].severity, Severity::Warning);
    assert!(assumed_losses[0].message.contains("millimetre default"));
    assert!(!unspecified_result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == StepLossCode::DocumentLengthUnitUnresolved.kind()));
}

#[test]
fn step_reader_reports_unresolvable_length_unit_explicitly() {
    let unresolved_step = wrap_point_with_product(
        "GLOBAL_UNIT_ASSIGNED_CONTEXT((#1,#2))",
        "#1=(LENGTH_UNIT() NAMED_UNIT(*));\n\
         #2=(NAMED_UNIT(*) PLANE_ANGLE_UNIT() SI_UNIT($,.RADIAN.));",
    );
    let result = decode_exchange(&unresolved_step);
    assert!((single_point_x(&result) - 1.0).abs() < 1.0e-12);
    let json = step_length_unit_json(&result);
    assert_eq!(json["status"], "unresolved");
    assert_eq!(json["assumed_default"], "millimeter");
    assert_eq!(json["factor_to_mm"], 1.0);
    assert!(json.get("declared").is_none() || json["declared"].is_null());
    assert_eq!(json["contexts"][0]["status"], "unresolved");
    assert_eq!(json["contexts"][0]["units"][0]["kind"], "unresolved");
    assert_eq!(json["contexts"][0]["units"][0]["source_entity"], "#1");
    assert!(result.ir().model.product_definitions[0].units.is_none());

    let unresolved_losses: Vec<_> = result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == StepLossCode::DocumentLengthUnitUnresolved.kind())
        .collect();
    assert_eq!(unresolved_losses.len(), 1);
    assert_eq!(unresolved_losses[0].severity, Severity::Error);
    assert!(unresolved_losses[0].provenance.is_some());
    assert!(!result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == StepLossCode::DocumentLengthUnitAssumed.kind()));
}

#[test]
fn step_reader_exposes_chained_conversion_unit_and_conflicting_contexts() {
    let chained_step = wrap_point_with_product(
        "GLOBAL_UNIT_ASSIGNED_CONTEXT((#5,#6))",
        "#1=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.));\n\
         #2=LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE(25.4),#1);\n\
         #3=(CONVERSION_BASED_UNIT('inch',#2) LENGTH_UNIT() NAMED_UNIT(*));\n\
         #4=LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE(12.0),#3);\n\
         #5=(CONVERSION_BASED_UNIT('foot',#4) LENGTH_UNIT() NAMED_UNIT(*));\n\
         #6=(NAMED_UNIT(*) PLANE_ANGLE_UNIT() SI_UNIT($,.RADIAN.));",
    );
    let chained_result = decode_exchange(&chained_step);
    assert!((single_point_x(&chained_result) - 304.8).abs() < 1.0e-12);
    let chained_json = step_length_unit_json(&chained_result);
    assert_eq!(chained_json["status"], "declared");
    assert!((chained_json["factor_to_mm"].as_f64().unwrap() - 304.8).abs() < 1.0e-12);
    assert_eq!(chained_json["declared"]["name"], "foot");
    assert_eq!(chained_json["declared"]["conversion_factor"], 12.0);
    assert_eq!(chained_json["declared"]["reference_unit"]["name"], "inch");
    assert_eq!(
        chained_json["declared"]["reference_unit"]["conversion_factor"],
        25.4
    );
    assert_eq!(
        chained_result.ir().model.product_definitions[0]
            .units
            .as_ref()
            .map(|u| u.length),
        Some(UnitSymbol::Ft)
    );

    let conflict_step = "\
         #1=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.));\n\
         #2=LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE(25.4),#1);\n\
         #3=(CONVERSION_BASED_UNIT('inch',#2) LENGTH_UNIT() NAMED_UNIT(*));\n\
         #4=(NAMED_UNIT(*) PLANE_ANGLE_UNIT() SI_UNIT($,.RADIAN.));\n\
         #5=(GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNIT_ASSIGNED_CONTEXT((#1,#4)) REPRESENTATION_CONTEXT('metric','3D'));\n\
         #6=(GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNIT_ASSIGNED_CONTEXT((#3,#4)) REPRESENTATION_CONTEXT('inch','3D'));\n\
         #10=CARTESIAN_POINT('metric',(10.,0.,0.));\n\
         #11=CARTESIAN_POINT('inch',(1.,0.,0.));\n\
         #12=SHAPE_REPRESENTATION('metric rep',(#10),#5);\n\
         #13=SHAPE_REPRESENTATION('inch rep',(#11),#6);";
    let conflict_result = decode_exchange(conflict_step);
    assert!((single_point_x(&conflict_result) - 10.0).abs() < 1.0e-12);
    let inch_pt = conflict_result
        .ir()
        .geometry
        .points
        .iter()
        .find(|p| p.id.as_str() == "step:data:point#11")
        .expect("inch point #11");
    assert!((inch_pt.position().get().x - 25.4).abs() < 1.0e-12);
    let conflict_json = step_length_unit_json(&conflict_result);
    assert_eq!(conflict_json["status"], "conflicting");
    assert_eq!(conflict_json["assumed_default"], "millimeter");
    assert_eq!(conflict_json["contexts"].as_array().map(Vec::len), Some(2));
    assert_eq!(conflict_json["contexts"][0]["factor_to_mm"], 1.0);
    assert_eq!(conflict_json["contexts"][1]["factor_to_mm"], 25.4);
    assert!(conflict_result.report().losses.iter().any(|loss| loss.code
        == StepLossCode::DocumentLengthUnitUnresolved.kind()
        && !loss.message.contains("coordinates are unscaled")));
}

#[test]
fn a_mixed_unresolved_and_inch_document_does_not_report_unscaled_coordinates() {
    let mixed = "\
         #1=(LENGTH_UNIT() NAMED_UNIT(*));\n\
         #2=LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE(25.4),#7);\n\
         #7=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.));\n\
         #3=(CONVERSION_BASED_UNIT('inch',#2) LENGTH_UNIT() NAMED_UNIT(*));\n\
         #4=(NAMED_UNIT(*) PLANE_ANGLE_UNIT() SI_UNIT($,.RADIAN.));\n\
         #5=(GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNIT_ASSIGNED_CONTEXT((#1,#4)) REPRESENTATION_CONTEXT('unread','3D'));\n\
         #6=(GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNIT_ASSIGNED_CONTEXT((#3,#4)) REPRESENTATION_CONTEXT('inch','3D'));\n\
         #10=CARTESIAN_POINT('unread',(10.,0.,0.));\n\
         #11=CARTESIAN_POINT('inch',(1.,0.,0.));\n\
         #12=SHAPE_REPRESENTATION('unread rep',(#10),#5);\n\
         #13=SHAPE_REPRESENTATION('inch rep',(#11),#6);";
    let result = decode_exchange(mixed);
    let inch = result
        .ir()
        .geometry
        .points
        .iter()
        .find(|point| point.id.as_str() == "step:data:point#11")
        .expect("inch point #11");
    assert!((inch.position().get().x - 25.4).abs() < 1.0e-12);
    assert!(result.report().losses.iter().any(|loss| loss.code
        == StepLossCode::DocumentLengthUnitUnresolved.kind()
        && !loss.message.contains("coordinates are unscaled")));
}

#[test]
fn step_writer_marks_si_millimetre_length_units_regenerated_and_drops_others() {
    let mm_step = wrap_point_with_product(
        "GLOBAL_UNIT_ASSIGNED_CONTEXT((#1,#2))",
        "#1=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.));\n\
         #2=(NAMED_UNIT(*) PLANE_ANGLE_UNIT() SI_UNIT($,.RADIAN.));",
    );
    let inch_step = wrap_point_with_product(
        "GLOBAL_UNIT_ASSIGNED_CONTEXT((#3,#4))",
        "#1=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.));\n\
         #2=LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE(25.4),#1);\n\
         #3=(CONVERSION_BASED_UNIT('inch',#2) LENGTH_UNIT() NAMED_UNIT(*));\n\
         #4=(NAMED_UNIT(*) PLANE_ANGLE_UNIT() SI_UNIT($,.RADIAN.));",
    );

    let codec = StepCodec::default();
    let mm_decoded = decode_exchange(&mm_step);
    let mm_exported = codec
        .plan(EncodeInput::new(mm_decoded.ir(), None))
        .expect("encode mm STEP");
    assert!(!mm_exported
        .report()
        .losses
        .iter()
        .any(|loss| loss.code.to_string() == "export/native.records-omitted"));

    let inch_decoded = decode_exchange(&inch_step);
    let inch_exported = codec
        .plan(EncodeInput::new(inch_decoded.ir(), None))
        .expect("encode inch STEP");
    let omitted: Vec<_> = inch_exported
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code.to_string() == "export/native.records-omitted")
        .collect();
    assert_eq!(omitted.len(), 1);
    assert!(omitted[0].message.contains("length_units"));
    assert!(omitted[0].message.contains("millimetres"));
}

#[test]
fn an_exchange_without_instances_has_no_unit_to_assume() {
    let reported = |records: &str| {
        let result = decode_exchange(records);
        [
            StepLossCode::DocumentLengthUnitAssumed,
            StepLossCode::DocumentAngleUnitAssumed,
        ]
        .map(|code| {
            result
                .report()
                .losses
                .iter()
                .any(|loss| loss.code == code.kind())
        })
    };
    assert_eq!(reported(""), [false, false]);
    assert_eq!(
        reported("#1=CARTESIAN_POINT('',(1.,0.,0.));\n"),
        [true, true]
    );
}

#[test]
fn a_context_with_one_resolved_and_one_unresolved_length_unit_reports_its_scaling() {
    let mixed = "\
         #1=(LENGTH_UNIT() NAMED_UNIT(*));\n\
         #2=LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE(25.4),#7);\n\
         #7=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.));\n\
         #3=(CONVERSION_BASED_UNIT('inch',#2) LENGTH_UNIT() NAMED_UNIT(*));\n\
         #4=(NAMED_UNIT(*) PLANE_ANGLE_UNIT() SI_UNIT($,.RADIAN.));\n\
         #5=(GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNIT_ASSIGNED_CONTEXT((#1,#3,#4)) REPRESENTATION_CONTEXT('mixed','3D'));\n\
         #10=CARTESIAN_POINT('mixed',(1.,0.,0.));\n\
         #12=SHAPE_REPRESENTATION('mixed rep',(#10),#5);";
    let result = decode_exchange(mixed);
    let point = result
        .ir()
        .geometry
        .points
        .iter()
        .find(|point| point.id.as_str() == "step:data:point#10")
        .expect("point #10");
    assert!((point.position().get().x - 25.4).abs() < 1.0e-12);
    assert!(result.report().losses.iter().any(|loss| loss.code
        == StepLossCode::DocumentLengthUnitUnresolved.kind()
        && !loss.message.contains("coordinates are unscaled")));
}

#[test]
fn contexts_with_different_plane_angle_units_do_not_report_unscaled_angles() {
    let two = "\
         #1=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.));\n\
         #4=(NAMED_UNIT(*) PLANE_ANGLE_UNIT() SI_UNIT($,.RADIAN.));\n\
         #20=PLANE_ANGLE_MEASURE_WITH_UNIT(PLANE_ANGLE_MEASURE(0.0174532925199433),#4);\n\
         #21=(CONVERSION_BASED_UNIT('degree',#20) NAMED_UNIT(*) PLANE_ANGLE_UNIT());\n\
         #5=(GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNIT_ASSIGNED_CONTEXT((#1,#4)) REPRESENTATION_CONTEXT('radians','3D'));\n\
         #6=(GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNIT_ASSIGNED_CONTEXT((#1,#21)) REPRESENTATION_CONTEXT('degrees','3D'));\n\
         #10=CARTESIAN_POINT('radians',(1.,0.,0.));\n\
         #11=CARTESIAN_POINT('degrees',(2.,0.,0.));\n\
         #12=SHAPE_REPRESENTATION('radians rep',(#10),#5);\n\
         #13=SHAPE_REPRESENTATION('degrees rep',(#11),#6);";
    let result = decode_exchange(two);
    assert!(result.report().losses.iter().any(|loss| loss.code
        == StepLossCode::DocumentAngleUnitUnresolved.kind()
        && !loss.message.contains("angles are unscaled")));
}
