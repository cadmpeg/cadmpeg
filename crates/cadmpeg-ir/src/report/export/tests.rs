// SPDX-License-Identifier: Apache-2.0
use crate::test_support::wire;
use cadmpeg_core::serde_erase::json;

use crate::report::export::{CensusBasis, EntityCensus, ExportReport};
use cadmpeg_core::dialect::DialectId;
use std::collections::BTreeMap;

#[test]
fn a_native_export_report_states_its_payload_and_names_its_target() {
    let report = ExportReport::native(
        cadmpeg_core::dialect_id!("step:ap242-e3"),
        EntityCensus {
            basis: CensusBasis::TargetRecords,
            counts: BTreeMap::new(),
        },
        crate::report::export::WritePath::Synthesized {
            fidelity: crate::report::export::SynthesisFidelity::NotProvided {},
        },
        Vec::new(),
        Vec::new(),
    );

    assert_eq!(report.format(), "step");
    assert_eq!(
        wire::field_or_default::<Option<cadmpeg_core::dialect::DialectId>>(
            &(report),
            "identity/target"
        )
        .as_ref()
        .map(DialectId::as_str),
        Some("step:ap242-e3")
    );
    let rendered = json::to_value(&report).unwrap();
    assert_eq!(rendered["identity"]["kind"], "native");
    assert_eq!(rendered["identity"]["target"], "step:ap242-e3");
    assert!(rendered.get("format").is_none());
    assert!(rendered.get("lowering").is_none());
    assert_eq!(json::from_value::<ExportReport>(rendered).unwrap(), report);
}

#[test]
fn an_export_payload_carries_only_the_target_key_its_own_arm_owns() {
    let native = cadmpeg_core::json!({
        "identity": {"kind": "native", "target": "step:ap242-e3"},
        "census": { "basis": "target_records", "counts": {} },
        "write_path": { "kind": "synthesized", "fidelity": { "kind": "not_provided" } },
        "losses": [],
        "notes": [],
    });
    json::from_value::<ExportReport>(native.clone()).expect("a native export report");

    let mut without_target = native.clone();
    without_target["identity"]
        .as_object_mut()
        .expect("map")
        .remove("target");
    let error = json::from_value::<ExportReport>(without_target)
        .expect_err("a native export report requires a target");
    assert!(error.to_string().contains("target"), "{error}");

    let mut cadir_with_target = native;
    cadir_with_target["identity"]["kind"] = cadmpeg_core::json!("cadir");
    cadir_with_target["census"]["basis"] = cadmpeg_core::json!("ir_arenas");
    let error = json::from_value::<ExportReport>(cadir_with_target)
        .expect_err("CADIR has no native dialect target");
    assert!(error.to_string().contains("target"), "{error}");
}

#[test]
fn a_synthesis_cause_crosses_the_wire_as_a_tagged_patch_declined_reason() {
    let cause = crate::report::export::SynthesisCause::PatchDeclined {
        reason: "the edit has no patch".to_owned(),
    };
    let rendered = cadmpeg_core::serde_erase::json::to_value(&cause).unwrap();
    assert_eq!(
        rendered,
        cadmpeg_core::json!({"kind": "patch_declined", "reason": "the edit has no patch"})
    );
    assert_eq!(
        json::from_value::<crate::report::export::SynthesisCause>(rendered).unwrap(),
        cause
    );
}

fn feature(key: &str) -> crate::design::ids::FeatureId {
    crate::design::ids::FeatureId::mint(format!("test:design:feature#{key}")).unwrap()
}

fn parameter(key: &str) -> crate::design::ids::ParameterId {
    crate::design::ids::ParameterId::mint(format!("test:design:parameter#{key}")).unwrap()
}

fn label(value: &str) -> cadmpeg_core::text::NonBlankString {
    cadmpeg_core::text::NonBlankString::new(value).unwrap()
}

fn bare_native() -> ExportReport {
    ExportReport::native(
        cadmpeg_core::dialect_id!("step:ap242-e3"),
        EntityCensus {
            basis: CensusBasis::TargetRecords,
            counts: BTreeMap::new(),
        },
        crate::report::export::WritePath::Synthesized {
            fidelity: crate::report::export::SynthesisFidelity::NotProvided {},
        },
        Vec::new(),
        Vec::new(),
    )
}

#[test]
fn an_export_report_omits_lowering_until_a_writer_states_one() {
    let mut report = bare_native();
    let rendered = json::to_value(&report).unwrap();
    assert!(rendered.get("lowering").is_none());
    let mut spelled_null = rendered.clone();
    spelled_null["lowering"] = cadmpeg_core::json!(null);
    let error = json::from_value::<ExportReport>(spelled_null)
        .expect_err("an omitted lowering is not null");
    assert!(error.to_string().contains("lowering"), "{error}");

    report.lowering = Some(crate::report::export::LoweringReport {
        features: vec![crate::report::export::FeatureLowering {
            source_feature: feature("1"),
            source_name: None,
            source_operation: crate::report::export::FeatureOperationKind::Typed(
                crate::design::feature::OperationFamily::Sketch,
            ),
            outcome: crate::report::export::LoweringOutcome::Editable,
            target_features: Vec::new(),
        }],
        freeze_boundaries: Vec::new(),
    });
    let expected = cadmpeg_core::json!({
        "identity": {"kind": "native", "target": "step:ap242-e3"},
        "census": { "basis": "target_records", "counts": {} },
        "write_path": { "kind": "synthesized", "fidelity": { "kind": "not_provided" } },
        "losses": [],
        "notes": [],
        "lowering": {
            "features": [{
                "source_feature": "test:design:feature#1",
                "source_operation": {"kind": "typed", "value": "sketch"},
                "outcome": "editable",
                "target_features": []
            }],
            "freeze_boundaries": []
        }
    });
    assert_eq!(json::to_value(&report).unwrap(), expected);
    assert!(expected["lowering"]["features"][0]
        .get("source_name")
        .is_none());
    assert_eq!(json::from_value::<ExportReport>(expected).unwrap(), report);
}

#[test]
fn a_freeze_boundary_names_the_targets_and_the_links_it_severs() {
    let mut report = bare_native();
    report.lowering = Some(crate::report::export::LoweringReport {
        features: vec![crate::report::export::FeatureLowering {
            source_feature: feature("2"),
            source_name: Some(label("Boss")),
            source_operation: crate::report::export::FeatureOperationKind::Unresolved(
                crate::design::feature::OperationFamily::Extrude,
            ),
            outcome: crate::report::export::LoweringOutcome::Frozen,
            target_features: vec![label("Boss-frozen")],
        }],
        freeze_boundaries: vec![crate::report::export::FreezeBoundary {
            boundary_targets: vec![label("Boss-frozen")],
            trigger_feature: feature("2"),
            frozen_features: vec![feature("1")],
            severed_parameters: vec![parameter("depth")],
            severed_features: vec![feature("3")],
            live_downstream_features: vec![feature("4")],
        }],
    });
    let expected = cadmpeg_core::json!({
        "identity": {"kind": "native", "target": "step:ap242-e3"},
        "census": { "basis": "target_records", "counts": {} },
        "write_path": { "kind": "synthesized", "fidelity": { "kind": "not_provided" } },
        "losses": [],
        "notes": [],
        "lowering": {
            "features": [{
                "source_feature": "test:design:feature#2",
                "source_name": "Boss",
                "source_operation": {"kind": "unresolved", "value": "extrude"},
                "outcome": "frozen",
                "target_features": ["Boss-frozen"]
            }],
            "freeze_boundaries": [{
                "boundary_targets": ["Boss-frozen"],
                "trigger_feature": "test:design:feature#2",
                "frozen_features": ["test:design:feature#1"],
                "severed_parameters": ["test:design:parameter#depth"],
                "severed_features": ["test:design:feature#3"],
                "live_downstream_features": ["test:design:feature#4"]
            }]
        }
    });
    assert_eq!(json::to_value(&report).unwrap(), expected);
    assert_eq!(
        json::from_value::<ExportReport>(expected.clone()).unwrap(),
        report
    );

    let mut unnamed = expected;
    unnamed["lowering"]["features"][0]
        .as_object_mut()
        .unwrap()
        .insert("source_name".to_owned(), cadmpeg_core::json!(null));
    let error =
        json::from_value::<ExportReport>(unnamed).expect_err("an omitted source name is not null");
    assert!(error.to_string().contains("source_name"), "{error}");
}

#[test]
fn a_feature_operation_kind_follows_the_operation() {
    use crate::design::feature::{FeatureOperation, OperationFamily};
    use crate::design::ops::swept::Extrude;
    use crate::design::options::{NativeOptions, SolidOutput};
    use crate::design::selection::{Anchor, Picks};
    use crate::report::export::FeatureOperationKind;

    let extrude = FeatureOperation::Extrude(Box::new(Extrude {
        profile: crate::design::options::ProfileRef {
            at: Anchor::Current,
            picks: Picks::Unread,
            native: None,
        },
        loops: None,
        direction: None,
        origin: None,
        span: None,
        draft: None,
        fit: None,
        outside: None,
        sheet_cut: None,
        output: SolidOutput {
            body: None,
            boolean: None,
        },
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    }));
    let sketch = FeatureOperation::Sketch(
        crate::design::ids::SketchId::mint("test:design:sketch#1").unwrap(),
    );
    let unresolved = FeatureOperation::unresolved(OperationFamily::Revolve);
    let native = FeatureOperation::Native {
        kind: crate::codec_name!("test:op"),
        marker: None,
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    };
    let stored = FeatureOperation::Stored {
        bodies: None,
        tessellations: Vec::new(),
        origin: crate::design::feature::StoredOrigin::Base {},
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    };

    let classified = [
        (
            FeatureOperationKind::from_operation(&extrude),
            FeatureOperationKind::Typed(OperationFamily::Extrude),
            cadmpeg_core::json!({"kind": "typed", "value": "extrude"}),
        ),
        (
            FeatureOperationKind::from_operation(&sketch),
            FeatureOperationKind::Typed(OperationFamily::Sketch),
            cadmpeg_core::json!({"kind": "typed", "value": "sketch"}),
        ),
        (
            FeatureOperationKind::from_operation(&unresolved),
            FeatureOperationKind::Unresolved(OperationFamily::Revolve),
            cadmpeg_core::json!({"kind": "unresolved", "value": "revolve"}),
        ),
        (
            FeatureOperationKind::from_operation(&native),
            FeatureOperationKind::Native,
            cadmpeg_core::json!({"kind": "native"}),
        ),
        (
            FeatureOperationKind::from_operation(&stored),
            FeatureOperationKind::Stored,
            cadmpeg_core::json!({"kind": "stored"}),
        ),
    ];
    for (got, expected, wire) in classified {
        assert_eq!(got, expected);
        assert_eq!(json::to_value(got).unwrap(), wire);
        assert_eq!(
            json::from_value::<FeatureOperationKind>(wire).unwrap(),
            expected
        );
    }

    let refused = json::from_value::<FeatureOperationKind>(cadmpeg_core::json!({
        "kind": "native",
        "value": null
    }))
    .expect_err("a unit kind states no value");
    assert!(
        refused
            .to_string()
            .contains("a unit variant states its kind alone"),
        "{refused}"
    );
}
