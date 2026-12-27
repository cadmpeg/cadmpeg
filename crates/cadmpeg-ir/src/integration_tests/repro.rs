// SPDX-License-Identifier: Apache-2.0
use crate::report::check::Check;
use crate::repro::*;
use crate::CadIr;
use cadmpeg_core::serde_erase::json;

#[test]
fn repro_native_feature_closure_keeps_numeric_joins_and_type_rows() {
    let mut document = CadIr::empty();
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let policy = cadmpeg_core::decode::DecodePolicy::service();
    let ctx = cadmpeg_core::decode::DecodeContext::for_loaded_input(&arena, &policy, 0).unwrap();
    let native = document
        .native
        .namespace_any_mut(crate::codec_id!("synthetic"));
    for (arena, records) in [
        (
            "scopes",
            cadmpeg_core::json!([{"id":"synthetic:scope:scope#1", "references": [2], "class": 17}]),
        ),
        (
            "operands",
            cadmpeg_core::json!([{"id":"synthetic:scope:operand#2", "members": [3]}]),
        ),
        (
            "members",
            cadmpeg_core::json!([{"id":"synthetic:scope:member#3", "recipe": 4}]),
        ),
        (
            "recipes",
            cadmpeg_core::json!([{"id":"synthetic:scope:recipe#4", "parameters": [5], "history": 6}]),
        ),
        (
            "parameters",
            cadmpeg_core::json!([{"id":"synthetic:scope:parameter#5", "value": 9.0}]),
        ),
        (
            "states",
            cadmpeg_core::json!([{"id":"synthetic:scope:state#6", "state": 10}]),
        ),
        (
            "types",
            cadmpeg_core::json!([{"id":"synthetic:scope:type#17", "class": 17}]),
        ),
    ] {
        native
            .set_arena(&ctx, arena, records.as_array().unwrap())
            .unwrap();
    }
    let finding = crate::report::check::Finding {
        rule: crate::rule_name!("test.native-feature-inconsistent"),
        check: Check::NativeLinks,
        severity: crate::report::Severity::Error,
        entity: Some("synthetic:scope:scope#1".into()),
        related: Vec::new(),
        message: "native feature is inconsistent".into(),
    };
    let bundle = cut(&document, &finding, &CutOptions::default()).unwrap();
    assert!(!json::to_string(&bundle).unwrap().contains("PLANTED"));
    let native = bundle.document.native.namespace_any("synthetic").unwrap();
    for arena in [
        "scopes",
        "operands",
        "members",
        "recipes",
        "parameters",
        "states",
        "types",
    ] {
        assert_eq!(native.arenas()[arena].len(), 1);
    }
    let bytes = json::to_vec(&bundle).unwrap();
    let envelope: serde_json::Value = json::from_slice(&bytes).unwrap();
    let parsed: CadIr = json::from_value(envelope["document"].clone()).unwrap();
    assert!(parsed.fragment);
    assert!(envelope["document"].get("repro").is_none());
    assert!(envelope["metadata"]["signature"].is_object());
    let read: Bundle = json::from_slice(&bytes).unwrap();
    assert_eq!(read.context, bundle.context);
}

#[test]
fn repro_face_closure_keeps_the_complete_shell() {
    let document = crate::examples::unit_cube().unwrap();
    let finding = crate::report::check::Finding {
        rule: crate::rule_name!("test.face-winding-inconsistent"),
        check: Check::Orientation,
        severity: crate::report::Severity::Warning,
        entity: Some(document.geometry.faces[0].id.as_str().into()),
        related: Vec::new(),
        message: "face winding is inconsistent".into(),
    };
    let bundle = cut(&document, &finding, &CutOptions::default()).unwrap();
    assert_eq!(bundle.document.geometry.faces.len(), 6);
    assert_eq!(bundle.document.geometry.coedges.len(), 24);
    assert_eq!(bundle.document.geometry.shells.len(), 1);
}

#[test]
fn repro_global_finding_returns_an_explicit_incomplete_bundle() {
    let finding = crate::report::check::Finding {
        rule: crate::rule_name!("test.measurement-checks-require-complete-document-context"),
        check: Check::MeasurementIncomplete,
        severity: crate::report::Severity::Info,
        entity: None,
        related: Vec::new(),
        message: "measurement checks require complete-document context".into(),
    };
    let document = crate::examples::unit_cube().unwrap();
    let bundle = cut(&document, &finding, &CutOptions::default()).unwrap();
    assert!(bundle.document.fragment);
    assert!(bundle.incomplete_reason.is_some());
    assert_eq!(bundle.document.entity_count(), 0);
    let parsed: Bundle = json::from_value(json::to_value(&bundle).unwrap()).unwrap();
    assert_eq!(parsed, bundle);
}
