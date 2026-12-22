// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::serde_erase::json;
use cadmpeg_test_support::EditableDecodeResult;

use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::report::decode::DecodeReport;

use crate::loss::IgesLossCode;
use crate::test_support::code_count;
use crate::test_support::test_curves_and_surfaces::point_file;
use crate::test_support::test_owned::{owned_test_file, OwnedTestEntity};
use crate::IgesCodec;

#[test]
fn native_macro_instance_keeps_parameter_wire_fields() {
    let tokens = [crate::parameter::Token {
        value: crate::parameter::TokenValue::String(b"abc".to_vec().into()),
        span: 0..3,
    }];
    let instance = super::NativeMacroInstance {
        id: "iges:native:macro-instance#D3".into(),
        source_entity: "iges:entity:directory#3".into(),
        entity_type: 621,
        form: 0,
        macro_definition: None,
        macro_library: None,
        parameters: &tokens,
    };
    assert_eq!(
        json::to_value(instance).unwrap(),
        cadmpeg_core::json!({
            "id": "iges:native:macro-instance#D3",
            "source_entity": "iges:entity:directory#3",
            "entity_type": 621,
            "form": 0,
            "macro_definition": null,
            "macro_library": null,
            "parameters": [{
                "start": 0,
                "end": 3,
                "value": {"kind": "string", "value": cadmpeg_ir::native::bytes::NativeBytes::from(b"abc".as_slice())},
            }],
        })
    );
}

fn native_entity_wire(
    status: crate::directory::SourceStatus,
    parameter_record: Option<&crate::parameter::ParameterRecord>,
) -> serde_json::Value {
    json::to_value(super::NativeEntity {
        id: "iges:entity:directory#1".into(),
        directory_sequence: 1,
        entity_type: 116,
        form: 0,
        parameter_start: 1,
        parameter_line_count: 1,
        structure: 0,
        line_font: Some(0),
        level: Some(0),
        view: Some(0),
        transform: 0,
        label_display: Some(0),
        status,
        line_weight: Some(0),
        color: Some(0),
        reserved: [*b"        ", *b"        "].map(cadmpeg_ir::native::bytes::NativeBytes::from),
        label: cadmpeg_ir::native::bytes::NativeBytes::from(*b"        "),
        subscript: Some(0),
        parameter_record,
        association_links: Vec::new(),
        property_links: Vec::new(),
        links: Vec::new(),
        references: Vec::new(),
    })
    .unwrap()
}

fn wire_fields(wire: &serde_json::Value, names: &[&str]) -> serde_json::Value {
    names
        .iter()
        .map(|name| ((*name).to_owned(), wire[*name].clone()))
        .collect::<serde_json::Map<_, _>>()
        .into()
}

const PARAMETER_WIRE_FIELDS: [&str; 4] = [
    "parameter_line_start",
    "parameter_line_end",
    "parameter_bytes",
    "comment",
];

#[test]
fn residual_status_codes_keep_their_numeric_wire_fields() {
    let wire = native_entity_wire(
        crate::directory::SourceStatus::from_codes([99, 99, 99, 99]),
        None,
    );
    assert_eq!(
        wire_fields(
            &wire,
            &[
                "blank_status",
                "subordinate_status",
                "use_flag",
                "hierarchy_status"
            ]
        ),
        cadmpeg_core::json!({
            "blank_status": 99,
            "subordinate_status": 99,
            "use_flag": 99,
            "hierarchy_status": 99,
        })
    );
}

#[test]
fn native_parameter_record_keeps_bytes_comment_and_line_wire_fields_without_tokens() {
    let record = crate::parameter::ParameterRecord::from_test_tokens(
        1,
        1..2,
        b"abc".to_vec(),
        1,
        vec![crate::parameter::Token {
            value: crate::parameter::TokenValue::String(b"d".to_vec().into()),
            span: 0..1,
        }],
        b"e".to_vec(),
    );
    let wire = native_entity_wire(
        crate::directory::SourceStatus::from_codes([0, 0, 0, 0]),
        Some(&record),
    );
    assert_eq!(
        wire_fields(&wire, &PARAMETER_WIRE_FIELDS),
        cadmpeg_core::json!({
            "parameter_line_start": 1,
            "parameter_line_end": 2,
            "parameter_bytes": cadmpeg_ir::native::bytes::NativeBytes::from(b"abc".as_slice()),
            "comment": cadmpeg_ir::native::bytes::NativeBytes::from(b"e".as_slice()),
        })
    );
    assert!(wire.get("parameters").is_none());
}

mod annotations;
mod attributes_and_properties;
mod counted_lists;
mod fem;
mod macros;
mod occurrences;
mod serialization;

fn codes_charged_to(report: &DecodeReport, sequence: u32) -> Vec<String> {
    let tag = format!("directory_entry:D{sequence}");
    let part = format!("part entity \"D{sequence}\" ");
    report
        .losses
        .iter()
        .filter_map(|loss| {
            // The give-up of the entity's part carries the codec code of its
            // cause in its text.
            if cadmpeg_ir::unknown::part::gives_up(&loss.code) && loss.message.starts_with(&part) {
                let (_, text) = loss.message.split_once(": iges/")?;
                return text.split_once(':').map(|(code, _)| code.to_owned());
            }
            (loss
                .provenance
                .as_ref()
                .and_then(|source| source.tag.as_deref())
                == Some(&tag))
            .then(|| loss.code.local_code().to_owned())
        })
        .collect()
}

/// Run the overdeclared-count contract for one defective Directory Entry: the
/// loss is charged once in both decode modes, it is the entry's only loss when
/// no projection runs, a full decode also refuses that entry's projection, and
/// a strict decode refuses the document on the count or on the entry given up.
fn assert_overdeclared_contract(bytes: &[u8], sequence: u32) {
    let overdeclared = IgesLossCode::ParameterCountOverdeclared.kind();
    for depth in [
        cadmpeg_core::decode::DecodeDepth::Design,
        cadmpeg_core::decode::DecodeDepth::Container,
    ] {
        let container_only = depth == cadmpeg_core::decode::DecodeDepth::Container;
        let result = IgesCodec
            .decode(
                &mut Cursor::new(bytes.to_vec()),
                &DecodeOptions {
                    demand: depth.into(),
                    ..DecodeOptions::default()
                },
            )
            .unwrap();
        let report = result.report();
        assert_eq!(
            code_count(report, IgesLossCode::ParameterCountOverdeclared),
            1,
            "container_only {container_only}"
        );
        let charged = codes_charged_to(report, sequence);
        assert_eq!(
            charged
                .iter()
                .filter(|code| **code == overdeclared.local_code())
                .count(),
            1,
            "D{sequence} must carry the count loss once, got {charged:?}"
        );
        let refused = charged.iter().any(|code| {
            matches!(
                code.as_str(),
                "entity.not-projected"
                    | "geometry.not-projected"
                    | "entity.retained-unprojected"
                    | "entity.outside-envelope"
                    | "presentation.display-data-not-projected"
            )
        });
        assert_eq!(
            refused, !container_only,
            "D{sequence} projection refusal, got {charged:?}"
        );
    }

    let mut strict = DecodeOptions::default();
    strict.strictness.pinned = true;
    match IgesCodec
        .decode(&mut Cursor::new(bytes.to_vec()), &strict)
        .unwrap_err()
    {
        cadmpeg_ir::codec::DecodeFailure::StrictRejected { rejection } => {
            assert!(
                rejection.loss().code == overdeclared
                    || rejection.loss().code == cadmpeg_ir::unknown::part::record_unreadable_kind(),
                "{:#?}",
                rejection.loss()
            );
            assert_eq!(
                code_count(rejection.report(), IgesLossCode::ParameterCountOverdeclared),
                1
            );
        }
        other => panic!("expected a strict refusal, got {other:?}"),
    }
}

#[test]
fn every_admitted_entity_form_routes_to_a_typed_decoder_or_native_retention_loss() {
    let matrix_path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../corpus/iges-envelope-a.toml");
    let source = std::fs::read_to_string(matrix_path).unwrap();
    let matrix = toml::from_str::<toml::Value>(&source).unwrap();
    let entities = matrix["entity"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|entity| {
            let entity_type = entity["type"].as_integer().unwrap();
            let mut forms = entity["forms"].as_array().map_or_else(
                || vec![5001, 9999],
                |forms| {
                    forms
                        .iter()
                        .map(|form| form.as_integer().unwrap())
                        .collect()
                },
            );
            if entity
                .get("implementor_defined")
                .and_then(toml::Value::as_bool)
                .unwrap_or(false)
            {
                forms.extend([5001, 9999]);
            }
            forms.into_iter().map(move |form| OwnedTestEntity {
                entity_type,
                form,
                label: format!("E{entity_type}"),
                status: "00000000",
                parameters: format!("{entity_type};"),
            })
        })
        .collect::<Vec<_>>();
    let bytes = owned_test_file(&entities);

    let result = IgesCodec
        .decode(
            &mut Cursor::new(bytes.as_slice()),
            &DecodeOptions::default(),
        )
        .unwrap();

    let generic_fallthroughs = result
        .report()
        .losses
        .iter()
        .filter(|loss| {
            loss.message
                .ends_with("retained without neutral projection")
        })
        .map(|loss| loss.message.as_str())
        .collect::<Vec<_>>();
    let mut expected = vec![
        "IGES entity type 124 form 0 retained without neutral projection".to_owned(),
        "IGES entity type 124 form 1 retained without neutral projection".to_owned(),
        "IGES entity type 124 form 10 retained without neutral projection".to_owned(),
        "IGES entity type 124 form 11 retained without neutral projection".to_owned(),
        "IGES entity type 124 form 12 retained without neutral projection".to_owned(),
    ];
    expected.extend([134, 136, 138].into_iter().map(|entity_type| {
        format!("IGES entity type {entity_type} form 0 retained without neutral projection")
    }));
    for entity_type in [146, 148] {
        expected.extend((0..=34).map(|form| {
            format!(
                "IGES entity type {entity_type} form {form} retained without neutral projection"
            )
        }));
    }
    expected.push("IGES entity type 418 form 0 retained without neutral projection".to_owned());
    expected.extend([
        "IGES entity type 406 form 5001 retained without neutral projection".to_owned(),
        "IGES entity type 406 form 9999 retained without neutral projection".to_owned(),
    ]);
    assert_eq!(
        generic_fallthroughs,
        expected.iter().map(String::as_str).collect::<Vec<_>>()
    );
}

#[test]
fn decode_preserves_native_entities_and_graph() {
    let bytes = point_file();

    let result = EditableDecodeResult::from(
        IgesCodec
            .decode(
                &mut Cursor::new(bytes.as_slice()),
                &DecodeOptions::default(),
            )
            .unwrap(),
    );

    assert_eq!(result.ir().source.as_ref().unwrap().format(), "iges");
    assert!(!crate::test_support::with_service_context(&[], |ctx| {
        result.source_fidelity().edited(ctx, result.ir()).unwrap()
    }));
    assert_eq!(
        result
            .source_fidelity()
            .retained_record(crate::SOURCE_IMAGE_ID)
            .unwrap()
            .data(),
        Some(bytes.as_slice())
    );
    let native = result.ir().native.namespace_any("iges").unwrap();
    // Start, two Global, and Terminate cards; the entity record locates its
    // Directory Entry and Parameter Data cards.
    assert_eq!(native.arenas()["cards"].len(), 4);
    assert_eq!(native.arenas()["entities"].len(), 1);
    assert!(native.arenas()["colors"].is_empty());
    assert_eq!(native.arenas()["display_attributes"].len(), 1);
    assert!(!native.arenas().contains_key("opaque_bytes"));
    assert_eq!(
        native.arenas()["entities"][0].id(),
        "iges:entity:directory#1"
    );
    assert_eq!(result.ir().geometry.points.len(), 1);
    assert_eq!(result.ir().geometry.points[0].position().get().x, 1.0);
    assert_eq!(result.ir().geometry.points[0].position().get().y, 2.0);
    assert_eq!(result.ir().geometry.points[0].position().get().z, 3.0);
    assert_eq!(result.ir().geometry.vertices.len(), 1);
    assert!(result.report().geometry_transferred());
    assert!(!result.report().losses.iter().any(|loss| {
        loss.message == "IGES entity type 116 form 0 retained without neutral projection"
    }));
    let validation = cadmpeg_ir::validate_neutral(result.ir()).expect("validate the neutral model");
    assert!(validation.is_ok(), "{:#?}", validation.findings);
}

/// A geometry-depth decode delivers the neutral model, losses, and source
/// image of a design-depth decode, builds no `native.iges` arena, and states
/// each Directory entity's ledger row as an omitted native record.
#[test]
fn a_geometry_depth_decode_builds_no_native_arena() {
    let bytes = crate::test_support::test_solids_and_structure::explicit_tetrahedron_solid_file();
    let decode = |depth: cadmpeg_core::decode::DecodeDepth| {
        IgesCodec
            .decode(
                &mut Cursor::new(bytes.as_slice()),
                &DecodeOptions {
                    demand: depth.into(),
                    ..DecodeOptions::default()
                },
            )
            .unwrap()
    };
    let design = decode(cadmpeg_core::decode::DecodeDepth::Design);
    let geometry = decode(cadmpeg_core::decode::DecodeDepth::Geometry);

    assert!(!design.ir().geometry.faces.is_empty());
    assert_eq!(geometry.ir().geometry, design.ir().geometry);
    assert_eq!(geometry.report().losses, design.report().losses);
    assert_eq!(
        geometry
            .source_fidelity()
            .retained_record(crate::SOURCE_IMAGE_ID),
        design
            .source_fidelity()
            .retained_record(crate::SOURCE_IMAGE_ID)
    );
    assert!(geometry
        .ir()
        .native
        .namespace_any("iges")
        .is_none_or(|namespace| !namespace.arenas().contains_key("entities")
            && !namespace.arenas().contains_key("cards")));
    let ledger = |result: &cadmpeg_ir::codec::DecodeResult| {
        result
            .report()
            .transfer_ledger
            .entries
            .iter()
            .map(|entry| (entry.source.clone(), entry.target().map(str::to_owned)))
            .collect::<Vec<_>>()
    };
    let design_rows = ledger(&design);
    assert!(!design_rows.is_empty());
    assert!(design_rows.iter().all(|(_, target)| target.is_some()));
    assert_eq!(
        ledger(&geometry),
        design_rows
            .iter()
            .map(|(source, _)| (source.clone(), None))
            .collect::<Vec<_>>()
    );
}

#[test]
fn absent_native_parameter_record_keeps_empty_wire_fields() {
    let wire = native_entity_wire(
        crate::directory::SourceStatus::from_codes([0, 0, 0, 0]),
        None,
    );
    assert_eq!(
        wire_fields(&wire, &PARAMETER_WIRE_FIELDS),
        cadmpeg_core::json!({
            "parameter_line_start": null,
            "parameter_line_end": null,
            "parameter_bytes": "",
            "comment": "",
        })
    );
}

#[test]
fn directory_id_serializes_identically_to_string_uri() {
    let wire = json::to_value(super::NativeEntity {
        id: "iges:entity:directory#1".into(),
        directory_sequence: 1,
        entity_type: 116,
        form: 0,
        parameter_start: 1,
        parameter_line_count: 1,
        structure: 0,
        line_font: Some(0),
        level: Some(0),
        view: Some(0),
        transform: 0,
        label_display: Some(0),
        status: crate::directory::SourceStatus::from_codes([0, 0, 0, 0]),
        line_weight: Some(0),
        color: Some(0),
        reserved: [*b"        ", *b"        "].map(cadmpeg_ir::native::bytes::NativeBytes::from),
        label: cadmpeg_ir::native::bytes::NativeBytes::from(*b"        "),
        subscript: Some(0),
        parameter_record: None,
        association_links: vec![super::DirectoryId(3), super::DirectoryId(5)],
        property_links: vec![super::DirectoryId(7)],
        links: vec![super::DirectoryId(9), super::DirectoryId(11)],
        references: Vec::new(),
    })
    .unwrap();
    assert_eq!(
        wire["association_links"],
        cadmpeg_core::json!(["iges:entity:directory#3", "iges:entity:directory#5"])
    );
    assert_eq!(
        wire["property_links"],
        cadmpeg_core::json!(["iges:entity:directory#7"])
    );
    assert_eq!(
        wire["links"],
        cadmpeg_core::json!(["iges:entity:directory#9", "iges:entity:directory#11"])
    );

    // Also exercise parallel NativeEntity + NativeDisplayAttributes (>= 512 entries).
    let mut entities = Vec::with_capacity(600);
    entities.push(OwnedTestEntity {
        entity_type: 406,
        form: 15,
        label: "NAME".into(),
        status: "00010000",
        parameters: "406,1,4HTEST;".into(),
    });
    for i in 1..600 {
        entities.push(OwnedTestEntity {
            entity_type: 116,
            form: 0,
            label: format!("P{i}"),
            status: "00000000",
            parameters: "116,1,2,3,0,0,1,1;".into(),
        });
    }
    let decoded = IgesCodec
        .decode(
            &mut Cursor::new(owned_test_file(&entities)),
            &DecodeOptions::default(),
        )
        .unwrap();
    let ns = decoded.ir().native.namespace_any("iges").unwrap();
    assert_eq!(ns.arenas()["entities"].len(), 600);
    assert_eq!(ns.arenas()["display_attributes"].len(), 600);
    let second = ns.arenas()["entities"]
        .iter()
        .find(|record| record.id() == "iges:entity:directory#3")
        .unwrap()
        .fields()
        .unwrap();
    assert_eq!(
        second["property_links"],
        cadmpeg_core::json!(["iges:entity:directory#1"])
    );
    assert_eq!(
        second["links"],
        cadmpeg_core::json!(["iges:entity:directory#1"])
    );
}
