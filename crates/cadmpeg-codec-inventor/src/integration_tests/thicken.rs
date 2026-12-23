// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::options::Thickness;
use cadmpeg_ir::design::parameter::ParameterValue;
use cadmpeg_ir::report::decode::DecodeReport;
use cadmpeg_ir::report::Severity;
use cadmpeg_ir::CadIr;

use crate::test_support::native_findings;
use crate::{loss::InventorLossCode, InventorCodec};

/// Asserts that a feature property of `ir` that `change` edits no longer
/// resolves in the native validation.
#[track_caller]
fn assert_changed_property_does_not_resolve(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    case: &str,
    change: impl FnOnce(&mut [serde_json::Value]),
) {
    let mut changed = ir.clone();
    let namespace = changed
        .native
        .namespace_any_mut(cadmpeg_ir::codec_id!("inventor"));
    let mut properties: Vec<serde_json::Value> = namespace
        .arena_as("pm_dc_feature_properties")
        .expect("native properties");
    change(&mut properties);
    namespace
        .set_arena(ctx, "pm_dc_feature_properties", &properties)
        .expect("changed native properties");
    let findings = InventorCodec
        .validate_native(ctx, &changed, None)
        .expect("changed property validation");
    assert!(
        findings.iter().any(|finding| {
            finding.message == "Inventor PmDc feature-property record or reference does not resolve"
        }),
        "{case}"
    );
}

#[test]
fn thicken_bytes_reach_the_admitted_partial_operation_and_native_refusal() {
    for slot_two in [true, false] {
        let bytes = crate::test_support::thicken::fixture(slot_two, true, 3);
        let decoded = InventorCodec
            .decode(&mut std::io::Cursor::new(&bytes), &DecodeOptions::default())
            .expect("synthetic Thicken decode");
        let (ir, report, _) = decoded.into_parts();
        assert_eq!(ir.design.features.len(), 1);
        let feature = &ir.design.features[0];
        if slot_two {
            let FeatureOperation::Thicken(thicken) = &feature.definition.operation else {
                panic!("admitted synthetic Thicken")
            };
            let Some(Thickness::OneSide {
                value: Some(value),
                side: None,
            }) = &thicken.thickness
            else {
                panic!("thickness")
            };
            let amount = match value {
                Dimension::Literal(value) => value.get(),
                Dimension::Parameter(id) => {
                    let parameter = ir
                        .design
                        .parameters
                        .iter()
                        .find(|parameter| &parameter.id == id)
                        .expect("bound thickness");
                    let Some(ParameterValue::Number(value)) = &parameter.value else {
                        panic!("parameter value")
                    };
                    value.get()
                }
                Dimension::Negated(_) => panic!("negated thickness"),
            };
            assert_eq!(amount, 2.5);
        } else {
            assert!(
                matches!(&feature.definition.operation, FeatureOperation::Native { kind, .. } if kind.as_str() == "inventor:Thicken")
            );
            assert!(report.losses.iter().any(|loss| {
                loss.code == InventorLossCode::FeatureThickenConstructionNative.kind()
                    && loss.message == "Retained Inventor Thicken natively: slot 0 has unresolved construction operands."
            }));
        }
        assert!(report
            .losses
            .iter()
            .any(|loss| { loss.code == InventorLossCode::FeatureThickenOperandsNative.kind() }));
    }
}

#[test]
fn thicken_native_records_resolve_in_the_admitted_and_native_forms() {
    for slot_two in [true, false] {
        let bytes = crate::test_support::thicken::fixture(slot_two, true, 3);
        let decoded = InventorCodec
            .decode(&mut std::io::Cursor::new(&bytes), &DecodeOptions::default())
            .expect("synthetic Thicken decode");
        let (ir, _, _) = decoded.into_parts();
        let findings = native_findings(&bytes, &ir);
        assert!(
            findings
                .iter()
                .all(|finding| finding.severity < Severity::Error),
            "{findings:?}"
        );
    }
}

#[test]
fn thicken_selection_validation_checks_both_references() {
    let bytes = crate::test_support::thicken::offset_fixture();
    let decoded = InventorCodec
        .decode(&mut std::io::Cursor::new(&bytes), &DecodeOptions::default())
        .expect("synthetic selected Thicken decode");
    let ir = decoded.into_parts().0;
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::service())
        .expect("synthetic validation context");
    let findings = InventorCodec
        .validate_native(&ctx, &ir, None)
        .expect("synthetic selection validation");
    assert!(
        findings
            .iter()
            .all(|finding| finding.severity < Severity::Error),
        "{findings:?}"
    );
    for field in ["faces", "parameter"] {
        assert_changed_property_does_not_resolve(&ctx, &ir, field, |properties| {
            let selection = properties
                .iter_mut()
                .find(|property| property["kind"]["form"] == "thicken_selection")
                .expect("typed selection");
            selection["kind"][field]["index"] = 1000.into();
        });
    }
}

/// Asserts that the Thicken stays native and that its construction loss
/// carries `message`.
#[track_caller]
fn assert_refused_natively(ir: &CadIr, report: &DecodeReport, message: &str) {
    assert!(matches!(
        &ir.design.features[0].definition.operation,
        FeatureOperation::Native { kind, .. }
            if kind.as_str() == "inventor:Thicken"
    ));
    assert!(report.losses.iter().any(|loss| {
        loss.code == InventorLossCode::FeatureThickenConstructionNative.kind()
            && loss.message == message
    }));
}

#[test]
fn thicken_refusal_reports_the_first_checked_operand() {
    for (slot_two, slot_sixteen, operation, slot) in [(false, false, 2, 1), (true, false, 3, 16)] {
        let bytes = crate::test_support::thicken::fixture(slot_two, slot_sixteen, operation);
        let decoded = InventorCodec
            .decode(&mut std::io::Cursor::new(bytes), &DecodeOptions::default())
            .expect("synthetic refused Thicken decode");
        let (ir, report, _) = decoded.into_parts();
        assert_refused_natively(
            &ir,
            &report,
            &format!(
                "Retained Inventor Thicken natively: slot {slot} has unresolved construction operands."
            ),
        );
    }
}

#[test]
fn thicken_validation_rejects_control_families_on_the_wrong_classes() {
    let bytes = crate::test_support::thicken::offset_fixture();
    let ir = InventorCodec
        .decode(&mut std::io::Cursor::new(&bytes), &DecodeOptions::default())
        .expect("synthetic selected Thicken decode")
        .into_parts()
        .0;
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::service())
        .expect("synthetic validation context");
    for family in ["thicken_control13", "thicken_control14"] {
        assert_changed_property_does_not_resolve(&ctx, &ir, family, |properties| {
            let control = properties
                .iter_mut()
                .find(|property| property["kind"]["family"] == family)
                .expect("typed control");
            control["kind"]["family"] = "auxiliary".into();
        });
    }
}

#[test]
fn offset_bytes_use_the_selection_dimension() {
    let bytes = crate::test_support::thicken::offset_fixture();
    let (ir, report, fidelity) = InventorCodec
        .decode(&mut std::io::Cursor::new(&bytes), &DecodeOptions::default())
        .expect("synthetic offset decode")
        .into_parts();
    let FeatureOperation::Offset(offset) = &ir.design.features[0].definition.operation else {
        panic!("offset")
    };
    assert!(
        matches!(&offset.sets[0].distance, Some(Dimension::Literal(distance)) if distance.get() == 4.0)
    );
    assert!(report
        .losses
        .iter()
        .any(|loss| loss.code == InventorLossCode::FeatureThickenOperandsNative.kind()));
    assert!(!report
        .losses
        .iter()
        .any(|loss| loss.code == InventorLossCode::FeatureThickenConstructionNative.kind()));
    let neutral = cadmpeg_ir::validate::validate_neutral_with_source_fidelity(&ir, &fidelity)
        .expect("neutral offset validation");
    assert!(
        neutral
            .findings
            .iter()
            .all(|finding| finding.severity < Severity::Error),
        "{:?}",
        neutral.findings
    );
    let findings = native_findings(&bytes, &ir);
    assert!(
        findings
            .iter()
            .all(|finding| finding.severity < Severity::Error),
        "{findings:?}"
    );
}

#[test]
fn selected_thicken_forms_with_unresolved_mode_or_slot_16_control_stay_native() {
    for (slot_two, slot_sixteen, operation, refused_slot) in [
        (true, false, 2, 1),
        (false, true, 0, 1),
        (false, true, 1, 1),
        (false, true, 4, 1),
        (false, true, 5, 1),
    ] {
        let bytes = crate::test_support::thicken::offset_fixture_with_controls(
            slot_two,
            slot_sixteen,
            operation,
        );
        let (ir, report, _) = InventorCodec
            .decode(&mut std::io::Cursor::new(bytes), &DecodeOptions::default())
            .expect("synthetic selected form")
            .into_parts();
        assert_refused_natively(
            &ir,
            &report,
            &format!(
                "Retained Inventor Thicken natively: slot {refused_slot} has unresolved construction operands."
            ),
        );
    }
}

#[test]
fn unproved_offset_version_emits_the_pinned_native_loss() {
    let bytes = crate::test_support::thicken::offset_fixture_at_version(18);
    let (ir, report, _) = InventorCodec
        .decode(&mut std::io::Cursor::new(&bytes), &DecodeOptions::default())
        .expect("synthetic unsupported version")
        .into_parts();
    assert_refused_natively(
        &ir,
        &report,
        "Retained Inventor Thicken natively: segment version has unresolved construction semantics.",
    );
}

#[test]
fn offset_slot_16_pair_changes_the_boolean_and_preserves_the_length() {
    let mut pair = Vec::new();
    for forward in [true, false] {
        let bytes = crate::test_support::thicken::offset_fixture_with_controls(false, forward, 3);
        let (ir, report, _) = InventorCodec
            .decode(&mut std::io::Cursor::new(&bytes), &DecodeOptions::default())
            .expect("synthetic slot-16 pair")
            .into_parts();
        if forward {
            let FeatureOperation::Offset(offset) = &ir.design.features[0].definition.operation
            else {
                panic!("offset")
            };
            assert!(
                matches!(&offset.sets[0].distance, Some(Dimension::Literal(distance)) if distance.get() == 4.0)
            );
        } else {
            assert_refused_natively(
                &ir,
                &report,
                "Retained Inventor Thicken natively: slot 16 is false; its offset construction meaning is unresolved.",
            );
        }
        let findings = native_findings(&bytes, &ir);
        assert!(
            findings
                .iter()
                .all(|finding| finding.severity < Severity::Error),
            "{findings:?}"
        );
        pair.push((bytes, ir));
    }
    let forward = &pair[0].1;
    let backward = &pair[1].1;
    let native = forward
        .native
        .namespace_any("inventor")
        .expect("forward native");
    let reversed = backward
        .native
        .namespace_any("inventor")
        .expect("backward native");
    for arena in [
        "pm_dc_features",
        "pm_dc_parameters",
        "pm_dc_feature_dimensions",
    ] {
        assert_eq!(
            native
                .arena_as::<serde_json::Value>(arena)
                .expect("forward arena"),
            reversed
                .arena_as::<serde_json::Value>(arena)
                .expect("backward arena")
        );
    }
    let sources: Vec<serde_json::Value> = native.arena_as("pm_dc_features").expect("sources");
    let control = sources[0]["properties"]["references"][16]["index"]
        .as_u64()
        .expect("slot-16 index")
        - 1;
    let properties: Vec<serde_json::Value> = native
        .arena_as("pm_dc_feature_properties")
        .expect("properties");
    let mut reverse_properties: Vec<serde_json::Value> = reversed
        .arena_as("pm_dc_feature_properties")
        .expect("reverse properties");
    let control = reverse_properties
        .iter_mut()
        .find(|p| p["record_ordinal"] == control)
        .expect("slot-16 property");
    assert_eq!(control["kind"]["value"], false);
    control["kind"]["value"] = true.into();
    assert_eq!(properties, reverse_properties);
}
