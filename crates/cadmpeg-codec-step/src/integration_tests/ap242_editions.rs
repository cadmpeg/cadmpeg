// SPDX-License-Identifier: Apache-2.0
//! Integration contracts for AP242 edition 3 fixture decode and read-only
//! AP242 edition 4 classification.

use std::io::Cursor;

use cadmpeg_core::dialect::{Admission, DialectId};
use cadmpeg_ir::codec::write::{target::TargetRequest, EncodeError, EncodeInput, Encoder};
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_test_support::{wire, EditableDecodeResult};

use crate::loss::StepLossCode;
use crate::StepCodec;

const AP242_E3_SOLID: &[u8] = include_bytes!("../../tests/fixtures/ap242_e3_solid.p21");

fn minimal_with_schema(file_schema: &str, extra_entities: &str) -> String {
    format!(
        "ISO-10303-21;\n\
         HEADER;\n\
         FILE_DESCRIPTION(('synthetic edition test'),'2;1');\n\
         FILE_NAME('synthetic.step','2026-12-27T00:00:00',(''),(''),'','','');\n\
         FILE_SCHEMA(('{file_schema}'));\n\
         ENDSEC;\n\
         DATA;\n\
         #1=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.));\n\
         #2=(NAMED_UNIT(*) PLANE_ANGLE_UNIT() SI_UNIT($,.RADIAN.));\n\
         #3=(NAMED_UNIT(*) SI_UNIT($,.STERADIAN.) SOLID_ANGLE_UNIT());\n\
         #4=(GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNIT_ASSIGNED_CONTEXT((#1,#2,#3)) REPRESENTATION_CONTEXT('model','3D'));\n\
         #5=CARTESIAN_POINT('',(0.,0.,0.));\n\
         #6=DIRECTION('',(0.,0.,1.));\n\
         #7=DIRECTION('',(1.,0.,0.));\n\
         #8=AXIS2_PLACEMENT_3D('',#5,#6,#7);\n\
         #9=SHAPE_REPRESENTATION('',(#8),#4);\n\
         {extra_entities}\
         ENDSEC;\n\
         END-ISO-10303-21;\n"
    )
}

fn decode_bytes(bytes: &[u8]) -> EditableDecodeResult {
    EditableDecodeResult::from(
        StepCodec::default()
            .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
            .expect("STEP decode"),
    )
}

#[test]
fn committed_ap242_edition_3_fixture_decodes_admitted_without_unverified_loss() {
    let result = decode_bytes(AP242_E3_SOLID);
    crate::test_support::assert_valid(result.ir());

    let matched = result
        .ir()
        .source
        .as_ref()
        .and_then(|source| source.dialect())
        .expect("primary dialect");
    assert_eq!(matched.dialect().as_str(), "step:ap242-e3");
    assert_eq!(matched.admission(), &Admission::Admitted);
    assert!(!result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == StepLossCode::SourceDialectUnverified.kind()));
    assert!(!result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == StepLossCode::OpaqueRecordPreserved.kind()));

    assert_eq!(result.ir().model.product_definitions.len(), 1);
    assert_eq!(result.ir().geometry.bodies.len(), 1);
    assert_eq!(result.ir().geometry.faces.len(), 4);
    assert_eq!(result.ir().geometry.edges.len(), 6);
    assert_eq!(result.ir().geometry.vertices.len(), 4);
}

#[test]
fn ap242_edition_4_exact_geometry_decodes_admitted_without_unverified_loss() {
    let source = minimal_with_schema(
        "AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF { 1 0 10303 442 7 1 4 }",
        "",
    );
    let result = decode_bytes(source.as_bytes());
    crate::test_support::assert_valid(result.ir());

    let matched = result
        .ir()
        .source
        .as_ref()
        .and_then(|source| source.dialect())
        .expect("primary dialect");
    assert_eq!(matched.dialect().as_str(), "step:ap242-e4");
    assert_eq!(matched.admission(), &Admission::Admitted);
    assert!(!result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == StepLossCode::SourceDialectUnverified.kind()));

    let explicit_error = StepCodec::default()
        .plan(
            EncodeInput::new(result.ir(), Some(result.source_fidelity()))
                .with_target(TargetRequest::Explicit("step:ap242-e4")),
        )
        .expect_err("read-only Edition 4 has no write target");
    assert!(
        matches!(explicit_error, EncodeError::UnsupportedTarget(_)),
        "expected UnsupportedTarget, got {explicit_error:?}"
    );

    let mut written = Vec::new();
    let export = StepCodec::default()
        .plan(
            EncodeInput::new(result.ir(), Some(result.source_fidelity()))
                .with_target(TargetRequest::Inherit),
        )
        .expect("read-only Edition 4 inherits the catalog default")
        .write_to(&mut written)
        .expect("STEP write");
    assert_eq!(
        wire::field_or_default::<Option<DialectId>>(&export, "identity/target")
            .as_ref()
            .map(ToString::to_string),
        Some("step:ap214".to_owned())
    );
    let displaced = export
        .losses
        .iter()
        .find(|loss| loss.code.local_code() == "target.source-dialect-displaced")
        .expect("expected target.source-dialect-displaced");
    assert!(
        displaced.message.contains("step:ap242-e4") && displaced.message.contains("step:ap214"),
        "unexpected displacement message: {}",
        displaced.message
    );
}

#[test]
fn unsupported_ap242_edition_4_entities_produce_losses_that_name_them() {
    let source = minimal_with_schema(
        "AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF { 1 0 10303 442 7 1 4 }",
        "#10=HYBRID_BREP_SHAPE_REPRESENTATION('hybrid',(#8),#4);\n\
         #11=UUID_ATTRIBUTE('550e8400-e29b-41d4-a716-446655440000',#9);\n",
    );
    let result = decode_bytes(source.as_bytes());
    let matched = result
        .ir()
        .source
        .as_ref()
        .and_then(|source| source.dialect())
        .expect("primary dialect");
    assert_eq!(matched.dialect().as_str(), "step:ap242-e4");
    assert!(!result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == StepLossCode::SourceDialectUnverified.kind()));

    let opaque_messages: Vec<&str> = result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == StepLossCode::OpaqueRecordPreserved.kind())
        .map(|loss| loss.message.as_str())
        .collect();
    assert!(
        opaque_messages
            .iter()
            .any(|msg| msg.contains("HYBRID_BREP_SHAPE_REPRESENTATION")),
        "expected HYBRID_BREP_SHAPE_REPRESENTATION in opaque losses: {opaque_messages:?}"
    );
    assert!(
        opaque_messages
            .iter()
            .any(|msg| msg.contains("UUID_ATTRIBUTE")),
        "expected UUID_ATTRIBUTE in opaque losses: {opaque_messages:?}"
    );
}

#[test]
fn ap242_edition_5_and_invented_oids_still_classify_as_unknown() {
    for oid in ["1 0 10303 442 8 1 4", "1 0 10303 442 99 1 4"] {
        let source = minimal_with_schema(
            &format!("AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF {{ {oid} }}"),
            "",
        );
        let result = decode_bytes(source.as_bytes());
        let matched = result
            .ir()
            .source
            .as_ref()
            .and_then(|source| source.dialect())
            .expect("primary dialect");
        assert_eq!(matched.dialect().as_str(), "step:unknown", "oid {oid}");
        assert!(
            matches!(matched.admission(), Admission::Unverified { .. }),
            "oid {oid}: expected Unverified admission"
        );
        assert_eq!(
            matched.using().map(|id| id.as_str().to_owned()),
            Some("step:ap242-e3".to_owned()),
            "oid {oid}: nearest strategy stays step:ap242-e3"
        );
        assert!(
            result
                .report()
                .losses
                .iter()
                .any(|loss| loss.code == StepLossCode::SourceDialectUnverified.kind()),
            "oid {oid}: expected source.dialect-unverified loss"
        );
    }
}
