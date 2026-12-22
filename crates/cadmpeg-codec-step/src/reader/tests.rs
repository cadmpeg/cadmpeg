// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::default_trait_access)]
use cadmpeg_test_support::{wire, EditableDecodeResult};

use super::{
    byte_accounting, claim_trivia, decode_exchange_mode, ByteClass, ByteClasses, Packaging,
    ValueExt,
};
use crate::loss::StepLossCode;
use std::fmt::Write as _;

#[test]
fn step_integer_number_refuses_inexact_f64() {
    assert_eq!(
        crate::parse::Value::Integer(1_i64 << 53).number(),
        Some(9_007_199_254_740_992.0)
    );
    assert_eq!(
        crate::parse::Value::Integer((1_i64 << 53) + 1).number(),
        None
    );
}

#[test]
fn malformed_face_names_preserve_geometry_and_report_source_only_metadata() {
    let original = include_str!("../writer/tests/data/periodic_two_rims.p21");
    let expected = StepCodec::default()
        .decode(&mut Cursor::new(original), &DecodeOptions::default())
        .unwrap();
    assert!(!expected.ir().geometry.faces.is_empty());
    for name in ["7", "1.E999", "\"0ZZ\"", "<uri>"] {
        let changed = original.replace("ADVANCED_FACE('',", &format!("ADVANCED_FACE({name},"));
        assert_ne!(changed, original);
        let result = StepCodec::default()
            .decode(&mut Cursor::new(&changed), &DecodeOptions::default())
            .unwrap();
        assert_eq!(result.ir().geometry, expected.ir().geometry);
        assert_eq!(result.ir().model, expected.ir().model);
        assert!(result
            .report()
            .losses
            .iter()
            .any(|loss| loss.code == StepLossCode::MetadataStringInvalid.kind()));
        assert_eq!(
            cadmpeg_test_support::wire::coverage_count(result.report(), "bytes_unclassified"),
            0
        );
        assert!(cadmpeg_ir::validate_neutral(result.ir()).unwrap().is_ok());
    }
}

#[test]
fn byte_census_keeps_metadata_admission_after_an_omitted_record() {
    let source = b"ISO-10303-21;HEADER;FILE_SCHEMA(('AP242'));ENDSEC;DATA;#1=ITEM(#0);#2=CARTESIAN_POINT(1.E999,(1.,2.,3.));#3=CARTESIAN_POINT('',(4.,5.,6.));#4=GEOMETRIC_SET('',(#2,#3));ENDSEC;END-ISO-10303-21;";
    let decoded = StepCodec::default()
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .expect("bounded defect and unreadable metadata remain recoverable");
    assert_eq!(decoded.ir().geometry.points.len(), 2);
    assert_eq!(
        cadmpeg_test_support::wire::coverage_count(decoded.report(), "bytes_unclassified"),
        0
    );
}

#[test]
fn a_given_up_instance_is_one_part_and_its_dependents_drop_with_it() {
    let source = "ISO-10303-21;HEADER;FILE_SCHEMA(('AP242'));ENDSEC;DATA;\
         #1=DIRECTION('',(0.,0.,0.));#2=VECTOR('',#1,2.);ENDSEC;END-ISO-10303-21;";
    let decoded = StepCodec::default()
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .expect("an invalid direction is given up");
    let charges = decoded
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == cadmpeg_ir::unknown::part::record_unreadable_kind())
        .map(|loss| loss.message.clone())
        .collect::<Vec<_>>();
    let [charge] = charges.as_slice() else {
        panic!("one record.unreadable: {charges:?}");
    };
    let direction = "#1=DIRECTION('',(0.,0.,0.));";
    let offset = source.find(direction).expect("the direction");
    let head = format!(
        "part data_record stream=\"\" offset={offset} length={} record=",
        direction.len()
    );
    assert!(charge.starts_with(&head), "{charge}");
    assert!(
        charge.contains("DIRECTION #1 is invalid or zero"),
        "{charge}"
    );
    // The vector is a value of no record: it keeps its exact source as an
    // opaque record, and the charge lists no record for it.
    assert!(charge.ends_with("; dropped=[]"), "{charge}");
    let stub = charge[head.len()..]
        .split_once(": ")
        .map(|(stub, _)| stub.to_owned())
        .expect("the stub");
    let (_, _, fidelity) = decoded.into_parts();
    assert!(fidelity.retained_record("step:data:vector#2").is_some());
    // The untyped instance keeps its exact source as an opaque record.
    assert_eq!(
        fidelity
            .retained_record(&stub)
            .expect("the stub's bytes")
            .data(),
        None
    );
}

#[test]
fn an_anchor_whose_name_holds_a_space_drops_with_its_bounded_part() {
    let mut anchors = String::from("<x 0>=(1,1);");
    for index in 1..=23 {
        write!(anchors, "<x {index}>=(<#x {0}>,<#x {0}>);", index - 1).expect("write anchor");
    }
    anchors.push_str("<y z>=#1;");
    let source = format!(
        "ISO-10303-21;HEADER;FILE_DESCRIPTION(('test'),'4;2');FILE_NAME('','',(''),(''),'','','');FILE_SCHEMA(('AP242'));ENDSEC;ANCHOR;{anchors}ENDSEC;DATA;#1=ITEM(<#x 23>);ENDSEC;END-ISO-10303-21;"
    );
    // The parser keeps the exact source of the dropped anchor as an omitted
    // record, and the charge names that record.
    let anchor = source.find("<y z>=#1;").expect("the dropped anchor");
    let decoded = StepCodec::default()
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .expect("a permissive decode refuses no anchor name");
    let dropped = format!("; dropped=[step:file:omitted#{anchor}]");
    assert!(
        decoded.report().losses.iter().any(|loss| {
            loss.code == cadmpeg_ir::unknown::part::record_undecoded_kind()
                && loss.message.ends_with(&dropped)
        }),
        "{:?}",
        decoded.report().losses
    );
}

#[test]
fn orphan_point_keeps_its_exact_record_when_no_carrier_owns_it() {
    let source = b"ISO-10303-21;HEADER;FILE_SCHEMA(('AP242'));ENDSEC;DATA;#1=CARTESIAN_POINT('',(1.,2.,3.));ENDSEC;END-ISO-10303-21;";
    let decoded = EditableDecodeResult::from(
        StepCodec::default()
            .decode(&mut Cursor::new(source), &DecodeOptions::default())
            .expect("bounded standalone coordinate"),
    );
    assert!(decoded.ir().geometry.points.is_empty());
    let unknowns = decoded
        .ir()
        .native_unknowns("step")
        .expect("retained source");
    let point = unknowns
        .iter()
        .find(|record| record.id.as_str() == "step:data:cartesian_point#1")
        .expect("orphan point source");
    assert_eq!(
        decoded
            .source_fidelity()
            .retained_record(point.id.as_str())
            .expect("exact point source")
            .data(),
        Some(b"#1=CARTESIAN_POINT('',(1.,2.,3.));".as_slice())
    );
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == StepLossCode::OpaqueRecordPreserved.kind()));
}

#[test]
fn opaque_reference_does_not_transfer_a_coordinate() {
    let source = b"ISO-10303-21;HEADER;FILE_DESCRIPTION(('test'),'2;1');FILE_NAME('','',(''),(''),'','','');FILE_SCHEMA(('AP242'));ENDSEC;DATA;#1=CARTESIAN_POINT('',(1.,2.,3.));#2=UNKNOWN_ITEM(#1);ENDSEC;END-ISO-10303-21;";
    let decoded = EditableDecodeResult::from(
        StepCodec::default()
            .decode(&mut Cursor::new(source), &DecodeOptions::default())
            .expect("bounded opaque reference"),
    );
    assert!(decoded.ir().geometry.points.is_empty());
    let unknowns = decoded
        .ir()
        .native_unknowns("step")
        .expect("retained source");
    assert_eq!(unknowns.len(), 2);
    let point_id = "step:data:cartesian_point#1";
    let item = unknowns
        .iter()
        .find(|record| record.id.as_str() == "step:data:unknown_item#2")
        .expect("opaque user");
    assert!(item.links.iter().any(|link| link.as_str() == point_id));
    assert_eq!(
        decoded
            .source_fidelity()
            .retained_record(point_id)
            .expect("exact coordinate source")
            .data(),
        Some(b"#1=CARTESIAN_POINT('',(1.,2.,3.));".as_slice())
    );
    assert!(decoded.report().losses.iter().any(|loss| {
        loss.code == StepLossCode::OpaqueRecordPreserved.kind()
            && loss.message.contains("CARTESIAN_POINT")
    }));
}

#[test]
fn records_kept_without_decoding_are_marked_untyped_model_content() {
    let source = b"ISO-10303-21;HEADER;FILE_DESCRIPTION(('test'),'2;1');FILE_NAME('','',(''),(''),'','','');FILE_SCHEMA(('AP242'));ENDSEC;DATA;#1=CARTESIAN_POINT('',(1.,2.,3.));#2=UNKNOWN_ITEM(#1);ENDSEC;END-ISO-10303-21;";
    let decoded = EditableDecodeResult::from(
        StepCodec::default()
            .decode(&mut Cursor::new(source), &DecodeOptions::default())
            .expect("bounded opaque reference"),
    );
    let fidelity = decoded.source_fidelity();
    assert_eq!(
        fidelity.decode_digest,
        cadmpeg_ir::hash::digest::Sha256Digest::digest(source)
    );
    for id in ["step:data:cartesian_point#1", "step:data:unknown_item#2"] {
        let record = fidelity.retained_record(id).expect("retained source");
        assert_eq!(
            record.untyped().iter().copied().collect::<Vec<_>>(),
            [cadmpeg_core::decode::ArenaClass::Model]
        );
    }
    assert_eq!(
        fidelity.unrepresented().into_iter().collect::<Vec<_>>(),
        [cadmpeg_core::decode::ArenaClass::Model]
    );
}

#[test]
fn only_records_kept_without_decoding_carry_an_untyped_mark() {
    let source = include_str!("../writer/tests/data/periodic_two_rims.p21");
    let decoded = EditableDecodeResult::from(
        StepCodec::default()
            .decode(&mut Cursor::new(source), &DecodeOptions::default())
            .unwrap(),
    );
    assert!(!decoded.ir().geometry.faces.is_empty());
    let untyped = decoded
        .source_fidelity()
        .retained_records()
        .iter()
        .filter(|(_, record)| !record.untyped().is_empty())
        .map(|(id, _)| id.as_str())
        .collect::<Vec<_>>();
    assert!(untyped.is_empty());
}

#[test]
fn byte_accounting_reports_an_unrecognized_suffix() {
    let input = include_bytes!("../../tests/fixtures/ap242_minimal.p21");
    let (mut exchange, _) =
        crate::test_support::with_service_context(input, crate::parse::parse_inner)
            .expect("parse accounting fixture");
    let mut extended = input.to_vec();
    extended.push(0xc3);
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let policy = cadmpeg_core::decode::DecodePolicy::default();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(&extended, &arena, &policy)
        .expect("root fits the test policy");

    let accounting = byte_accounting(
        &extended,
        &exchange,
        &super::claims::Claims::default(),
        &[],
        &ctx,
    )
    .expect("byte accounting allocation");

    assert_eq!(accounting.unclassified, 1);
    assert_eq!(
        accounting.structural + accounting.typed + accounting.opaque + accounting.unclassified,
        extended.len()
    );

    let result = decode_exchange_mode(
        &extended,
        &mut exchange,
        &[],
        super::DecodeMode::Decode(Packaging::Bare),
        &ctx,
        cadmpeg_ir::codec::Codec::native_token(&crate::StepCodec::default()),
        cadmpeg_ir::hash::digest::Sha256Digest::digest(&extended),
    )
    .expect("synthesized unknown record conversion")
    .decoded;
    assert!(result.body.losses.iter().any(|loss| {
        loss.code == StepLossCode::ByteAccountingUnclassified.kind()
            && loss.severity == cadmpeg_ir::report::Severity::Error
            && loss.message.contains("1 byte(s) unclassified")
    }));
}

/// A record that holds literals only metadata admission reads stays a
/// record. The accounting lexer, under metadata admission, reads each record
/// token by token to its end, so the accounting walk reads past it.
#[test]
fn byte_accounting_reads_past_a_record_with_metadata_only_literals() {
    let input = b"ISO-10303-21;HEADER;FILE_DESCRIPTION(('test'),'2;1');FILE_NAME('','',(''),(''),'','','');FILE_SCHEMA(('AP242'));ENDSEC;DATA;#1=COLOUR_RGB('',1.E999,\"5F\",0.);\n#2=UNKNOWN_ITEM(2);\nENDSEC;END-ISO-10303-21;\n";
    let (exchange, _) = crate::test_support::with_service_context(input, crate::parse::parse_inner)
        .expect("parse the exchange");
    assert!(exchange.records().contains_key(1));
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let policy = cadmpeg_core::decode::DecodePolicy::service();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(input, &arena, &policy)
        .expect("context");
    for record in exchange.records().values() {
        let mut lexer = crate::lex::Lexer::new(input, &ctx);
        lexer.set_literal_admission(crate::lex::LiteralAdmission::Metadata);
        lexer.seek(record.span.start);
        let mut end = record.span.start;
        while end < record.span.end {
            end = lexer
                .next_token()
                .expect("the record lexes")
                .expect("the record holds a token")
                .span
                .end;
        }
        assert_eq!(end, record.span.end);
    }

    let counts = byte_accounting(
        input,
        &exchange,
        &super::claims::Claims::default(),
        &[],
        &ctx,
    )
    .expect("byte classes");

    assert_eq!(counts.unclassified, 0);
    assert_eq!(
        counts.structural + counts.typed + counts.opaque,
        input.len()
    );
}

#[test]
fn byte_accounting_claims_controls_inside_print_directives() {
    let input = b"1\\\x01N\x02\\2";
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let policy = cadmpeg_core::decode::DecodePolicy::default();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(input, &arena, &policy)
        .expect("root fits the test policy");
    let mut classes =
        ByteClasses::new(input.len(), &ctx, "test byte classes").expect("small byte table");

    claim_trivia(input, 1..input.len(), &mut classes, false)
        .expect("print directive fits the trivia range");

    assert!((1..6).all(|at| classes.get(at) == Some(ByteClass::Structural)));
}

use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::ids::CurveId;

use crate::test_support::exchange::decode_inline;
use crate::StepCodec;

#[test]
fn semantic_decode_admits_ir_entities_at_stage_boundaries() {
    let source = b"ISO-10303-21;HEADER;FILE_DESCRIPTION(('test'),'2;1');FILE_NAME('test','2026-07-14T00:00:00',('cadmpeg'),('cadmpeg'),'cadmpeg-step','','');FILE_SCHEMA(('AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF'));ENDSEC;DATA;#1=CARTESIAN_POINT('',(1.,2.,3.));#2=VERTEX_POINT('',#1);ENDSEC;END-ISO-10303-21;";
    let mut entity_limit = None;
    for max_entities in 1..=64 {
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let mut policy = cadmpeg_core::decode::DecodePolicy::default();
        policy.limits.max_entities = max_entities;
        let (ctx, _) =
            cadmpeg_core::decode::DecodeContext::from_root_bytes(source, &arena, &policy)
                .expect("root fits the test policy");
        let error = crate::reader::decode(
            source,
            &ctx,
            cadmpeg_ir::codec::Codec::native_token(&crate::StepCodec::default()),
            Packaging::Bare,
        )
        .expect_err("a model entity must be admitted before the next semantic stage");
        let cadmpeg_core::CodecError::ResourceLimit(limit) = error else {
            continue;
        };
        if limit.dimension == cadmpeg_core::decode::ResourceDimension::Entities
            && limit.operation == "step_dependency_decode"
        {
            entity_limit = Some(limit);
            break;
        }
    }
    let limit = entity_limit.expect("IR entities must be charged at a semantic boundary");
    assert_eq!(limit.additional, 1);
    assert!(limit.used <= limit.limit);
}

#[test]
pub(crate) fn decode_preserves_named_opaque_records_with_exact_byte_spans() {
    let bytes = include_bytes!("../../tests/fixtures/ap242_minimal.p21");
    let result = EditableDecodeResult::from(
        StepCodec::default()
            .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
            .expect("decode parsed STEP document"),
    );

    assert_eq!(result.ir().source.as_ref().unwrap().format(), "step");
    let unknowns = result.ir().native_unknowns("step").unwrap();
    assert_eq!(unknowns.len(), 2);
    assert_eq!(unknowns[0].id.as_str(), "step:data:example_record#1");
    let retained = result
        .source_fidelity()
        .retained_record(unknowns[0].id.as_str())
        .expect("opaque payload is retained in source fidelity");
    assert_eq!(
        retained.data(),
        Some(
            &bytes[usize::try_from(retained.offset()).expect("retained offset fits memory")
                ..usize::try_from(retained.offset() + retained.byte_len())
                    .expect("retained end fits memory")],
        )
    );
    assert!(unknowns[0]
        .links
        .iter()
        .any(|link| link.as_str() == "step:data:opaque_target#2"));
    assert!(!result.report().geometry_transferred());
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.message.contains("EXAMPLE_RECORD")));
}

#[test]
fn decode_retains_signature_opaque_without_verification_result() {
    let bytes = include_bytes!("../signature/tests/data/sg04_openssl_detached.p21");
    let result = EditableDecodeResult::from(
        StepCodec::default()
            .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
            .expect("decode signature witness"),
    );

    let signature = result
        .ir()
        .native_unknowns("step")
        .unwrap()
        .into_iter()
        .find(|record| record.id.as_str() == "step:file:signature#0")
        .expect("signature is retained as an opaque source record");
    let retained = result
        .source_fidelity()
        .retained_record(signature.id.as_str())
        .expect("signature source fidelity");
    assert_eq!(
        retained.data(),
        Some(
            &bytes[usize::try_from(retained.offset()).expect("retained offset fits memory")
                ..usize::try_from(retained.offset() + retained.byte_len())
                    .expect("retained end fits memory")],
        )
    );
    assert!(result.report().losses.iter().any(|loss| {
        loss.code == StepLossCode::OpaqueRecordPreserved.kind()
            && loss.message.contains("SIGNATURE")
    }));
    assert!(!result.report().losses.iter().any(|loss| {
        loss.message.contains("signature valid")
            || loss.message.contains("signature invalid")
            || loss.message.contains("signature indeterminate")
    }));
}

#[test]
fn decode_user_defined_entities_as_named_opaque_records() {
    let bytes = include_bytes!("tests/data/ud01_user_defined_entity.p21");
    let result = EditableDecodeResult::from(
        StepCodec::default()
            .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
            .expect("decode user-defined entity witness"),
    );

    assert_eq!(result.ir().entity_count(), 1);
    let unknowns = result.ir().native_unknowns("step").unwrap();
    assert_eq!(unknowns.len(), 2);

    let target = unknowns
        .iter()
        .find(|record| record.id.as_str() == "step:data:!vendor_target#1")
        .expect("user-defined target record");
    assert!(target.links.is_empty());
    let target_source = result
        .source_fidelity()
        .retained_record(target.id.as_str())
        .expect("retained user-defined target span");
    assert_eq!(
        target_source.data(),
        Some(b"#1=!VENDOR_TARGET('target');".as_slice())
    );

    let entity = unknowns
        .iter()
        .find(|record| record.id.as_str() == "step:data:!vendor_entity#2")
        .expect("user-defined entity record");
    assert_eq!(
        entity
            .links
            .iter()
            .map(cadmpeg_ir::ids::Identity::as_str)
            .collect::<Vec<_>>(),
        vec!["step:data:!vendor_target#1".to_string()]
    );
    let entity_source = result
        .source_fidelity()
        .retained_record(entity.id.as_str())
        .expect("retained user-defined entity span");
    assert_eq!(
        entity_source.data(),
        Some(b"#2=!VENDOR_ENTITY('vendor payload',#1,!VENDOR_TYPE((#1)));".as_slice())
    );

    assert!(result.report().losses.iter().any(|loss| {
        loss.message
            .contains("!VENDOR_ENTITY instance(s) as named opaque STEP records")
    }));
    let validation = cadmpeg_ir::validate_neutral(result.ir()).expect("validate the neutral model");
    assert!(validation.findings.is_empty(), "{:#?}", validation.findings);
}

#[test]
fn opaque_links_retain_typed_step_targets() {
    let result = decode_inline(
        "#1=EXAMPLE_RECORD('',#2);
        #2=LINE('typed target',#3,#5);
        #3=CARTESIAN_POINT('',(0.,0.,0.));
        #4=DIRECTION('',(1.,0.,0.));
        #5=VECTOR('',#4,1.);",
    );
    let unknowns = result
        .ir()
        .native_unknowns("step")
        .expect("STEP unknown records");
    assert_eq!(unknowns.len(), 1);
    assert_eq!(
        unknowns[0]
            .links
            .iter()
            .map(cadmpeg_ir::ids::Identity::as_str)
            .collect::<Vec<_>>(),
        vec!["step:data:curve#2".to_string()]
    );
}

#[test]
fn opaque_links_retain_fallback_carrier_targets() {
    let result = decode_inline(
        "#1=TRIMMED_CURVE('',#99,(0.),(1.),.T.,.PARAMETER.);
         #2=EXAMPLE_RECORD('',#1);
         #99=EXAMPLE_RECORD('missing basis');",
    );
    assert!(result
        .ir()
        .geometry
        .curves
        .iter()
        .any(|curve| curve.id.as_str() == "step:data:curve#1"));

    let unknowns = result
        .ir()
        .native_unknowns("step")
        .expect("STEP unknown records");
    let example = unknowns
        .iter()
        .find(|record| record.id.as_str() == "step:data:example_record#2")
        .expect("opaque record referencing fallback carrier");
    assert!(example
        .links
        .iter()
        .any(|link| link.as_str() == "step:data:curve#1"));

    let validation = cadmpeg_ir::validate_neutral(result.ir()).expect("validate the neutral model");
    assert!(!validation.findings.iter().any(|finding| {
        finding.check == cadmpeg_ir::report::check::Check::CarrierReachability
            && finding.entity.as_deref() == Some("step:data:curve#1")
    }));
}

#[test]
pub(crate) fn decode_accounts_for_every_part21_byte() {
    let bytes = include_bytes!("../../tests/fixtures/ap242_semantic_pmi.p21");
    let result = StepCodec::default()
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode byte-accounting fixture");
    let count = |name: &str| cadmpeg_test_support::wire::coverage_count(result.report(), name);

    assert!(count("bytes_structural") > 0);
    assert!(count("bytes_typed") > 0);
    assert_eq!(count("bytes_named_opaque"), 0);
    assert_eq!(count("bytes_unclassified"), 0);
    assert_eq!(
        count("bytes_structural")
            + count("bytes_typed")
            + count("bytes_named_opaque")
            + count("bytes_unclassified"),
        bytes.len()
    );
}

#[test]
fn every_repository_step_fixture_has_complete_byte_accounting() {
    let fixtures: &[(&str, &[u8])] = &[
        (
            "ap203_sheet",
            include_bytes!("../../tests/fixtures/ap203_sheet.p21"),
        ),
        (
            "ap214_sheet",
            include_bytes!("../../tests/fixtures/ap214_sheet.p21"),
        ),
        (
            "ap242_assembly",
            include_bytes!("../../tests/fixtures/ap242_assembly.p21"),
        ),
        (
            "ap242_conversion_units",
            include_bytes!("../../tests/fixtures/ap242_conversion_units.p21"),
        ),
        (
            "ap242_ed3_sections",
            include_bytes!("../../tests/fixtures/ap242_ed3_sections.p21"),
        ),
        (
            "ap242_degree_cone",
            include_bytes!("../../tests/fixtures/ap242_degree_cone.p21"),
        ),
        (
            "ap242_external_documents",
            include_bytes!("../../tests/fixtures/ap242_external_documents.p21"),
        ),
        (
            "ap242_geometry",
            include_bytes!("../../tests/fixtures/ap242_geometry.p21"),
        ),
        (
            "ap242_geometric_set",
            include_bytes!("../../tests/fixtures/ap242_geometric_set.p21"),
        ),
        (
            "ap242_mapped_assembly",
            include_bytes!("../../tests/fixtures/ap242_mapped_assembly.p21"),
        ),
        (
            "ap242_minimal",
            include_bytes!("../../tests/fixtures/ap242_minimal.p21"),
        ),
        (
            "ap242_presentation_pmi",
            include_bytes!("../../tests/fixtures/ap242_presentation_pmi.p21"),
        ),
        (
            "ap242_semantic_pmi",
            include_bytes!("../../tests/fixtures/ap242_semantic_pmi.p21"),
        ),
        (
            "ap242_tessellation",
            include_bytes!("../../tests/fixtures/ap242_tessellation.p21"),
        ),
        (
            "ap242_vertex_loop",
            include_bytes!("../../tests/fixtures/ap242_vertex_loop.p21"),
        ),
        (
            "complex_instance",
            include_bytes!("../../tests/fixtures/complex_instance.p21"),
        ),
        (
            "strings",
            include_bytes!("../../tests/fixtures/strings.p21"),
        ),
    ];
    for &(name, bytes) in fixtures {
        let result = StepCodec::default()
            .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
            .unwrap_or_else(|error| panic!("{name}: {error}"));
        let count = |key: &str| cadmpeg_test_support::wire::coverage_count(result.report(), key);
        assert_eq!(count("bytes_unclassified"), 0, "{name}");
        assert_eq!(
            count("bytes_structural")
                + count("bytes_typed")
                + count("bytes_named_opaque")
                + count("bytes_unclassified"),
            bytes.len(),
            "{name}"
        );
    }
}

#[test]
fn unowned_pcurve_dependencies_are_retained_as_one_opaque_closure() {
    let source = String::from_utf8(include_bytes!("../../tests/fixtures/ap214_sheet.p21").to_vec())
        .expect("fixture is UTF-8")
        .replace(
            "ENDSEC;\nEND-ISO-10303-21;",
            "#69=PCURVE('',#28,#70);\n#70=DEFINITIONAL_REPRESENTATION('',(#71),#50);\n#71=LINE('',#51,#53);\nENDSEC;\nEND-ISO-10303-21;",
        );
    let decoded = EditableDecodeResult::from(
        StepCodec::default()
            .decode(&mut Cursor::new(source), &DecodeOptions::default())
            .expect("decode unowned pcurve"),
    );
    let unknowns = decoded
        .ir()
        .native_unknowns("step")
        .expect("STEP unknown arena");
    assert!(unknowns
        .iter()
        .any(|record| record.id.as_str() == "step:data:pcurve#69"));
    assert!(unknowns
        .iter()
        .any(|record| record.id.as_str() == "step:data:definitional_representation#70"));
    let line = unknowns
        .iter()
        .find(|record| record.id.as_str() == "step:data:line#71")
        .expect("unowned pcurve line is retained");
    assert!(decoded
        .source_fidelity()
        .retained_record(line.id.as_str())
        .expect("unowned pcurve line payload is retained")
        .data()
        .is_some_and(|data| data.starts_with(b"#71=LINE")));
    assert!(decoded
        .ir()
        .geometry
        .pcurves
        .iter()
        .all(|pcurve| pcurve.id.as_str() != "step:data:pcurve#69"));
}

#[test]
fn a_protected_unowned_pcurve_stays_opaque() {
    let source = String::from_utf8(include_bytes!("../../tests/fixtures/ap214_sheet.p21").to_vec())
        .expect("fixture is UTF-8")
        .replace(
            "#19=EDGE_CURVE('',#6,#7,#57,.T.);",
            "#19=EDGE_CURVE('',#6,#7,#72,.T.);",
        )
        .replace(
            "ENDSEC;\nEND-ISO-10303-21;",
            "#69=PCURVE('',#28,#55);\n#72=TRIMMED_CURVE('',#16,(#69,0.),(#69,10.),.T.,.PARAMETER.);\nENDSEC;\nEND-ISO-10303-21;",
        );
    let decoded = StepCodec::default()
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .expect("decode protected unowned pcurve");
    assert!(decoded
        .ir()
        .geometry
        .pcurves
        .iter()
        .all(|pcurve| { pcurve.id.as_str() != "step:data:pcurve#69" }));
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|loss| loss.message.contains("protected_pcurves=1")));
    let unknowns = decoded
        .ir()
        .native_unknowns("step")
        .expect("STEP unknown arena");
    assert!(unknowns
        .iter()
        .any(|record| record.id.as_str() == "step:data:pcurve#69"));
}

#[test]
fn failed_mandatory_point_root_remains_opaque_and_unbound() {
    let source = String::from_utf8(include_bytes!("../../tests/fixtures/ap214_sheet.p21").to_vec())
        .expect("fixture is UTF-8")
        .replace(
            "#3=CARTESIAN_POINT('',(0.,0.,0.));",
            "#3=UNSUPPORTED_POINT('',(0.,0.,0.));",
        );
    let decoded = StepCodec::default()
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .expect("decode source with unsupported mandatory vertex point");

    assert!(decoded.ir().geometry.bodies.is_empty());
    let unknowns = decoded
        .ir()
        .native_unknowns("step")
        .expect("STEP unknown arena");
    assert!(unknowns
        .iter()
        .any(|record| record.id.as_str() == "step:data:unsupported_point#3"));
    assert!(unknowns
        .iter()
        .any(|record| record.id.as_str() == "step:data:shell_based_surface_model#31"));
    assert!(decoded.report().losses.iter().any(|loss| loss
        .message
        .contains("STEP topology root #31 rejected: vertex point #3")));
}

#[test]
fn unsupported_invisibility_relation_is_retained_as_opaque() {
    let decoded = decode_inline(
        "#1=INVISIBILITY((#2));
         #2=STYLED_ITEM('',(),#3);
         #3=GEOMETRIC_CURVE_SET('',());",
    );

    assert!(decoded
        .ir()
        .native_unknowns("step")
        .expect("STEP unknown arena")
        .iter()
        .any(|record| record.id.as_str() == "step:data:invisibility#1"));
    assert!(decoded.report().losses.iter().any(|loss| {
        loss.message
            .contains("INVISIBILITY #1 targets unsupported item #2")
    }));
}

#[test]
fn retention_reports_every_deleted_carrier_category() {
    let source = String::from_utf8(include_bytes!("../../tests/fixtures/ap214_sheet.p21").to_vec())
        .expect("fixture is UTF-8")
        .replace(
            "ENDSEC;\nEND-ISO-10303-21;",
            "#69=PCURVE('',#78,#70);\n#70=DEFINITIONAL_REPRESENTATION('',(#71,#84),#50);\n#71=LINE('',#51,#53);\n#74=CARTESIAN_POINT('',(20.,20.,0.));\n#75=DIRECTION('',(0.,0.,1.));\n#76=DIRECTION('',(1.,0.,0.));\n#77=AXIS2_PLACEMENT_3D('',#74,#75,#76);\n#78=PLANE('',#77);\n#79=DIRECTION('',(1.,0.,0.));\n#80=VECTOR('',#79,1.);\n#83=LINE('',#74,#80);\n#84=OPAQUE_REFERENCE(#83,#86);\n#86=POLY_LOOP('',(#74));\nENDSEC;\nEND-ISO-10303-21;",
        );
    let decoded = StepCodec::default()
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .expect("decode carrier retention fixture");
    let message = decoded
        .report()
        .losses
        .iter()
        .find(|loss| loss.message.contains("unowned STEP carrier retention"))
        .map(|loss| loss.message.as_str())
        .expect("carrier retention report");
    for category in ["deleted pcurves=1", "points=1", "curves=1", "surfaces=1"] {
        assert!(message.contains(category), "missing {category}: {message}");
    }
    assert!(decoded
        .ir()
        .geometry
        .pcurves
        .iter()
        .all(|pcurve| pcurve.id.as_str() != "step:data:pcurve#69"));
    assert!(decoded
        .ir()
        .geometry
        .curves
        .iter()
        .all(|curve| curve.id.as_str() != "step:data:curve#83"));
    assert!(decoded
        .ir()
        .geometry
        .surfaces
        .iter()
        .all(|surface| surface.id.as_str() != "step:data:surface#78"));
    assert!(decoded
        .ir()
        .geometry
        .points
        .iter()
        .all(|point| point.id.as_str() != "step:data:point#74"));
}

#[test]
fn decode_charges_one_loss_for_an_out_of_range_schema_object_identifier() {
    let source = "ISO-10303-21;HEADER;FILE_DESCRIPTION(('test'),'2;1');FILE_NAME('','',(''),(''),'','','');FILE_SCHEMA(('AUTOMOTIVE_DESIGN_CC2 { 1 2 10303 214 -1 1 5 4 }'));ENDSEC;DATA;#1=ITEM();ENDSEC;END-ISO-10303-21;";
    let result = StepCodec::default()
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .expect("an out-of-range component does not refuse the file");

    let losses = result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == StepLossCode::SchemaObjectIdentifierOutOfRange.kind())
        .collect::<Vec<_>>();
    assert_eq!(losses.len(), 1);
    assert_eq!(losses[0].severity, cadmpeg_ir::report::Severity::Warning);
    assert_eq!(
        losses[0].message,
        "FILE_SCHEMA identifier AUTOMOTIVE_DESIGN_CC2 has an out-of-range object identifier component -1; the object identifier is not admitted"
    );
    let provenance = losses[0].provenance.as_ref().expect("source provenance");
    assert_eq!(wire::field::<String>(&provenance, "format"), "step");
    assert_eq!(
        provenance.offset,
        cadmpeg_core::decode::u64_from_index(source.find("FILE_SCHEMA").unwrap())
    );
    assert_eq!(provenance.tag.as_deref(), Some("schema_identifier"));
    assert_eq!(
        result.ir().source.as_ref().unwrap().attributes["schema"],
        "AUTOMOTIVE_DESIGN_CC2 { 1 2 10303 214 -1 1 5 4 }"
    );
}

#[test]
fn decode_does_not_charge_a_loss_for_a_valid_schema_object_identifier() {
    let source = "ISO-10303-21;HEADER;FILE_DESCRIPTION(('test'),'2;1');FILE_NAME('','',(''),(''),'','','');FILE_SCHEMA(('AUTOMOTIVE_DESIGN_CC2 { 1 2 10303 214 1 1 5 4 }'));ENDSEC;DATA;#1=ITEM();ENDSEC;END-ISO-10303-21;";
    let result = StepCodec::default()
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .expect("valid schema object identifier");
    assert!(!result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == StepLossCode::SchemaObjectIdentifierOutOfRange.kind()));
}

#[test]
fn decode_reports_the_substituted_grammar_for_an_unknown_implementation_level() {
    let source = "ISO-10303-21;HEADER;FILE_DESCRIPTION(('test'),'1;1');FILE_NAME('','',(''),(''),'','','');FILE_SCHEMA(('AP242'));ENDSEC;DATA;#1=ITEM();ENDSEC;END-ISO-10303-21;";
    let result = StepCodec::default()
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .expect("the framed implementation-level declaration is recoverable");

    let losses = result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == StepLossCode::ImplementationLevelUnverified.kind())
        .collect::<Vec<_>>();
    assert_eq!(losses.len(), 1);
    assert!(losses[0].message.contains("1;1"));
    assert!(losses[0].message.contains("4;3 grammar"));
    assert_eq!(losses[0].code.strict_floor(), None);
    let provenance = losses[0].provenance.as_ref().expect("source provenance");
    assert_eq!(
        provenance.offset,
        cadmpeg_core::decode::u64_from_index(source.find("FILE_DESCRIPTION").unwrap())
    );
    assert_eq!(provenance.tag.as_deref(), Some("implementation_level"));
}

#[test]
fn a_pinned_decode_admits_an_unverified_implementation_level() {
    let source = "ISO-10303-21;HEADER;FILE_DESCRIPTION(('test'),'1;1');FILE_NAME('','',(''),(''),'','','');FILE_SCHEMA(('AUTOMOTIVE_DESIGN'));ENDSEC;DATA;#1=ITEM();ENDSEC;END-ISO-10303-21;";
    let mut options = DecodeOptions::default();
    options.strictness.pinned = true;
    let result = StepCodec::default()
        .decode(&mut Cursor::new(source), &options)
        .expect("a guessed implementation grammar pins no strict floor");
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == StepLossCode::ImplementationLevelUnverified.kind()));
}

#[test]
fn decode_salvages_noncanonical_complex_partial_order_with_provenance() {
    let bytes = include_bytes!("../../tests/fixtures/noncanonical_solid_angle.p21");
    let result = StepCodec::default()
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("salvage mode accepts recoverable source order");
    let losses = result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == StepLossCode::ParseNoncanonicalSyntax.kind())
        .collect::<Vec<_>>();

    assert_eq!(losses.len(), 1);
    assert_eq!(losses[0].severity, cadmpeg_ir::report::Severity::Warning);
    let provenance = losses[0].provenance.as_ref().expect("source provenance");
    assert_eq!(wire::field::<String>(&provenance, "format"), "step");
    assert_eq!(
        wire::field_or_default::<Option<String>>(&provenance, "stream").as_deref(),
        None
    );
    assert_eq!(
        provenance.offset,
        cadmpeg_core::decode::u64_from_index(
            bytes.windows(2).position(|window| window == b"#1").unwrap()
        )
    );
    assert_eq!(provenance.tag.as_deref(), Some("complex_entity"));
    assert_eq!(result.ir().native_unknowns("step").unwrap().len(), 0);
    assert_eq!(
        cadmpeg_test_support::wire::coverage_count(result.report(), "bytes_named_opaque"),
        0
    );
}

#[test]
fn strict_decode_rejects_noncanonical_complex_partial_order() {
    let bytes = include_bytes!("../../tests/fixtures/noncanonical_solid_angle.p21");
    let mut options = DecodeOptions::default();
    options.strictness.pinned = true;
    let error = StepCodec::default()
        .decode(&mut Cursor::new(bytes), &options)
        .expect_err("strict mode rejects noncanonical source order");

    assert!(matches!(
        error,
        cadmpeg_ir::codec::DecodeFailure::StrictRejected { .. }
    ));
}

#[test]
fn strict_decode_rejects_omitted_entity_name_recovery() {
    // The schema is a declared dialect so that the refusal this test asserts is
    // the omitted-name one. A bare 'AP242' declares no registry row and would
    // refuse first on `source.dialect-unverified`.
    let source = b"ISO-10303-21;HEADER;FILE_DESCRIPTION(('test'),'2;1');FILE_NAME('','',(''),(''),'','','');FILE_SCHEMA(('AUTOMOTIVE_DESIGN'));ENDSEC;DATA;#1=CARTESIAN_POINT((0.,0.,0.));ENDSEC;END-ISO-10303-21;";
    let mut options = DecodeOptions::default();
    options.strictness.pinned = true;
    let error = StepCodec::default()
        .decode(&mut Cursor::new(source), &options)
        .expect_err("strict mode rejects omitted-name recovery");

    assert!(matches!(
        error,
        cadmpeg_ir::codec::DecodeFailure::StrictRejected { .. }
    ));
    assert!(error.to_string().contains("parse.noncanonical-syntax"));
}

#[test]
fn omitted_geometry_names_preserve_intersection_curve_topology() {
    let mut source =
        String::from_utf8(include_bytes!("../../tests/fixtures/ap214_sheet.p21").to_vec())
            .expect("fixture is UTF-8")
            .replace(
                "#2=(GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNIT_ASSIGNED_CONTEXT((#1)) REPRESENTATION_CONTEXT('model','3D'));",
                "#2=(GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNIT_ASSIGNED_CONTEXT((#1,#69)) REPRESENTATION_CONTEXT('model','3D'));",
            )
            .replace(
                "#57=SURFACE_CURVE('',#16,(#56),.PCURVE_S1.);",
                "#57=INTERSECTION_CURVE(#16,(#56),.PCURVE_S1.);",
            )
            .replace(
                "ENDSEC;\nEND-ISO-10303-21;",
                "#69=(NAMED_UNIT(*) PLANE_ANGLE_UNIT() SI_UNIT($,.RADIAN.));\nENDSEC;\nEND-ISO-10303-21;",
            );
    for (id, entity) in [
        ("3", "CARTESIAN_POINT"),
        ("4", "CARTESIAN_POINT"),
        ("5", "CARTESIAN_POINT"),
        ("6", "VERTEX_POINT"),
        ("7", "VERTEX_POINT"),
        ("8", "VERTEX_POINT"),
        ("9", "DIRECTION"),
        ("10", "DIRECTION"),
        ("11", "DIRECTION"),
        ("12", "DIRECTION"),
        ("13", "VECTOR"),
        ("14", "VECTOR"),
        ("15", "VECTOR"),
        ("16", "LINE"),
        ("17", "LINE"),
        ("18", "LINE"),
        ("19", "EDGE_CURVE"),
        ("20", "EDGE_CURVE"),
        ("21", "EDGE_CURVE"),
        ("22", "ORIENTED_EDGE"),
        ("23", "ORIENTED_EDGE"),
        ("24", "ORIENTED_EDGE"),
        ("25", "EDGE_LOOP"),
        ("26", "FACE_OUTER_BOUND"),
        ("27", "AXIS2_PLACEMENT_3D"),
        ("28", "PLANE"),
        ("29", "ADVANCED_FACE"),
        ("30", "OPEN_SHELL"),
        ("31", "SHELL_BASED_SURFACE_MODEL"),
        ("33", "ORIENTED_OPEN_SHELL"),
        ("51", "CARTESIAN_POINT"),
        ("52", "DIRECTION"),
        ("53", "VECTOR"),
        ("54", "LINE"),
        ("55", "DEFINITIONAL_REPRESENTATION"),
        ("56", "PCURVE"),
    ] {
        let named = format!("#{id}={entity}('',");
        let unnamed = format!("#{id}={entity}(");
        let previous_len = source.len();
        source = source.replace(&named, &unnamed);
        assert!(
            source.len() < previous_len,
            "fixture record #{id} was not converted to omitted-name syntax"
        );
    }

    let decoded = StepCodec::default()
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .expect("decode omitted-name intersection curve");

    assert_eq!(decoded.ir().geometry.bodies.len(), 1);
    let edge = decoded
        .ir()
        .geometry
        .edges
        .iter()
        .find(|edge| edge.id.as_str() == "step:data:edge#19")
        .expect("omitted-name intersection edge");
    assert_eq!(
        edge.curve().map(CurveId::as_str),
        Some("step:data:curve#16")
    );
    assert!(decoded.ir().geometry.coedges.iter().any(|coedge| {
        coedge
            .pcurves
            .iter()
            .any(|use_| use_.pcurve.as_str() == "step:data:pcurve#56")
    }));
    let name_loss = decoded
        .report()
        .losses
        .iter()
        .find(|loss| {
            loss.code == StepLossCode::ParseNoncanonicalSyntax.kind()
                && loss
                    .message
                    .contains("recovered 37 simple named carrier instance(s)")
        })
        .expect("omitted-name recovery loss");
    assert_eq!(
        name_loss
            .provenance
            .as_ref()
            .and_then(|provenance| provenance.tag.as_deref()),
        Some("entity_name")
    );
    assert!(decoded.report().losses.iter().all(|loss| {
        !loss
            .message
            .contains("INTERSECTION_CURVE #57 has no decoded 3D curve")
    }));

    let validation =
        cadmpeg_ir::validate_neutral(decoded.ir()).expect("validate the neutral model");
    assert!(validation.is_ok(), "{:#?}", validation.findings);
}

#[test]
fn step_source_ids_keep_the_hash_prefixed_spelling() {
    for id in [0, 1, 42, u64::MAX] {
        assert_eq!(super::step_source_id(id).as_str(), format!("#{id}"));
    }
}

#[test]
fn reference_walk_refuses_depth_limit() {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, ResourceDimension};
    use cadmpeg_core::CodecError;
    use std::collections::BTreeSet;

    let arena = DecodeArena::new();
    let mut policy = DecodePolicy::service();
    policy.limits.max_recursion_depth = 1;
    let (ctx, _) = DecodeContext::from_root_bytes(b"reference", &arena, &policy)
        .expect("root fits depth policy");
    let error = super::collect_references(
        &crate::parse::Value::List(vec![crate::parse::Value::Reference(7)].into()),
        &mut BTreeSet::new(),
        &ctx,
    )
    .expect_err("nested reference needs another depth level");
    assert!(matches!(error, CodecError::ResourceLimit(limit)
        if limit.dimension == ResourceDimension::RecursionDepth
            && limit.operation == "step_reference_walk"));
}

#[test]
fn byte_coverage_classifies_whitespace_as_structural() {
    let source = vec![b' '; 100_000];
    let (exchange, _) = crate::test_support::with_service_context(
        b"ISO-10303-21;HEADER;FILE_SCHEMA(('AP242'));ENDSEC;DATA;ENDSEC;END-ISO-10303-21;",
        crate::parse::parse_inner,
    )
    .expect("empty exchange");
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let policy = cadmpeg_core::decode::DecodePolicy::service();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(&source, &arena, &policy)
        .expect("context");
    let counts = byte_accounting(
        &source,
        &exchange,
        &super::claims::Claims::default(),
        &[],
        &ctx,
    )
    .expect("byte classes");
    assert_eq!(counts.structural, source.len());
    assert_eq!(counts.unclassified, 0);
}

mod retention;

/// An opaque entity type is reported once, with the type as its provenance
/// tag, the offset of its first instance, and its instance count.
#[test]
fn an_opaque_entity_type_reports_its_type_offset_and_count() {
    let source = b"ISO-10303-21;HEADER;FILE_DESCRIPTION(('test'),'2;1');FILE_NAME('','',(''),(''),'','','');FILE_SCHEMA(('AP242'));ENDSEC;DATA;#1=UNKNOWN_ITEM(1);#2=UNKNOWN_ITEM(2);#3=UNKNOWN_ITEM(3);ENDSEC;END-ISO-10303-21;";
    let first = source
        .windows(b"#1=".len())
        .position(|window| window == b"#1=")
        .expect("the first instance");
    let decoded = StepCodec::default()
        .decode(
            &mut Cursor::new(source.as_slice()),
            &DecodeOptions::default(),
        )
        .expect("opaque records decode");
    let notes = decoded
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == StepLossCode::OpaqueRecordPreserved.kind())
        .collect::<Vec<_>>();
    assert_eq!(notes.len(), 1);
    let note = notes[0];
    assert_eq!(note.count, Some(3));
    let provenance = note.provenance.as_ref().expect("provenance");
    assert_eq!(provenance.tag.as_deref(), Some("UNKNOWN_ITEM"));
    assert_eq!(provenance.offset, u64::try_from(first).expect("offset"));
}

/// A record that drops with an instance that no give-up names, and that the
/// decode holds as no record, gives up as its own with `record.undecoded`:
/// the decode cannot tell why the instance holds no record.
#[test]
fn a_record_whose_need_holds_no_record_is_undecoded() {
    use crate::ids::kind;
    let input = b"ISO-10303-21;HEADER;FILE_SCHEMA(('AP242'));ENDSEC;DATA;#1=CARTESIAN_POINT('',(0.,0.,0.));ENDSEC;END-ISO-10303-21;";
    crate::test_support::with_service_context(input, |input, ctx| {
        let (exchange, _) = crate::parse::parse_inner(input, ctx).expect("parse the exchange");
        exchange
            .lost()
            .drop_record_with(1, crate::ids::data(kind!("point"), 1_u64), 99);
        let (parts, losses) = super::give_up_instances(
            input,
            &exchange,
            &super::claims::Claims::default(),
            &[],
            ctx,
        )
        .expect("settle the lost instances");
        assert!(parts.is_empty());
        let [loss] = losses.as_slice() else {
            panic!("one loss names the dropped record: {losses:?}");
        };
        assert_eq!(
            loss.code,
            cadmpeg_ir::unknown::part::record_undecoded_kind()
        );
        assert!(loss.message.contains("#99"), "{}", loss.message);
    });
}

/// A header string whose escapes encode a control character is valid Part 21.
/// The reader leaves the control out of the attribute and reports it with a
/// code that has no strict floor.
#[test]
fn a_pinned_decode_admits_header_controls_that_escapes_encode() {
    let source = "ISO-10303-21;HEADER;FILE_DESCRIPTION(('a\\X2\\000A\\X0\\b'),'2;1');FILE_NAME('','',(''),(''),'','','');FILE_SCHEMA(('AUTOMOTIVE_DESIGN'));ENDSEC;DATA;#1=ITEM();ENDSEC;END-ISO-10303-21;";
    let mut options = DecodeOptions::default();
    options.strictness.pinned = true;
    let result = StepCodec::default()
        .decode(&mut Cursor::new(source), &options)
        .expect("an omitted header control pins no strict floor");
    let losses = &result.report().losses;
    assert!(losses
        .iter()
        .any(|loss| loss.code == StepLossCode::HeaderControlsOmitted.kind()));
    assert!(!losses
        .iter()
        .any(|loss| loss.code == StepLossCode::HeaderMetadataNoncanonical.kind()));
}

#[test]
fn protocol_declarations_preserve_each_field_and_context() {
    let source = "ISO-10303-21;HEADER;FILE_SCHEMA(('CONFIG_CONTROL_DESIGN'));ENDSEC;DATA;\
        #1=APPLICATION_CONTEXT('mechanical design');\
        #2=APPLICATION_PROTOCOL_DEFINITION('international standard','config_control_design',1994,#1);\
        #3=APPLICATION_PROTOCOL_DEFINITION('','automotive_design',2000,#1);\
        ENDSEC;END-ISO-10303-21;";
    let decoded = StepCodec::default()
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let attributes = &decoded.ir().source.as_ref().unwrap().attributes;
    for (suffix, expected) in [
        ("2.status", "international standard"),
        (
            "2.application_interpreted_model_schema_name",
            "config_control_design",
        ),
        ("2.application_protocol_year", "1994"),
        ("2.application", "#1"),
        ("2.application_context.application", "mechanical design"),
        ("3.status", ""),
        (
            "3.application_interpreted_model_schema_name",
            "automotive_design",
        ),
        ("3.application_protocol_year", "2000"),
    ] {
        let key = cadmpeg_core::text::NonBlankString::new(format!(
            "application_protocol_definition.{suffix}"
        ))
        .unwrap();
        assert_eq!(attributes.get(&key).map(String::as_str), Some(expected));
    }
    assert!(!decoded.report().losses.iter().any(|loss| {
        loss.code == StepLossCode::OpaqueRecordPreserved.kind()
            && loss.message.contains("APPLICATION_PROTOCOL_DEFINITION")
    }));
}

#[test]
fn unproven_protocol_declarations_remain_native_with_loss() {
    for declaration in [
        "'standard','schema','1994',#1",
        "'standard','schema',1994,#3",
        "'standard','schema',1994,#1,'extra'",
        "'standard','schema',1994,$",
    ] {
        let source = format!(
            "ISO-10303-21;HEADER;FILE_SCHEMA(('CONFIG_CONTROL_DESIGN'));ENDSEC;DATA;\
             #1=APPLICATION_CONTEXT('mechanical design');#3=DIRECTION('',(1.,0.,0.));\
             #2=APPLICATION_PROTOCOL_DEFINITION({declaration});ENDSEC;END-ISO-10303-21;"
        );
        let decoded = StepCodec::default()
            .decode(&mut Cursor::new(source), &DecodeOptions::default())
            .unwrap();
        assert!(decoded.report().losses.iter().any(|loss| {
            loss.code == StepLossCode::OpaqueRecordPreserved.kind()
                && loss.message.contains("APPLICATION_PROTOCOL_DEFINITION")
        }));
        let key = cadmpeg_core::text::NonBlankString::new(
            "application_protocol_definition.2.status".to_owned(),
        )
        .unwrap();
        assert_eq!(
            decoded
                .ir()
                .source
                .as_ref()
                .unwrap()
                .attributes
                .get(&key)
                .map(String::as_str),
            Some("standard")
        );
    }
}
