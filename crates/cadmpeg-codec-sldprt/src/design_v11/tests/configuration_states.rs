// SPDX-License-Identifier: Apache-2.0
//! The losses of configurations whose state the file does not store.

use super::*;
use crate::loss::SldprtLossCode;
use crate::test_support::history::with_history;

/// The losses of a part whose configuration `Long` has no partition, with
/// `swConfigurationNeedsUpdate` set to `needs_update`.
fn without_partition(needs_update: &str) -> (CadIr, Vec<cadmpeg_ir::report::loss::LossNote>) {
    with_damaged(needs_update, None)
}

/// The losses of the part [`without_partition`] gives, with `damaged` added
/// to the source and its last byte changed after the envelope is built.
fn with_damaged(
    needs_update: &str,
    damaged: Option<&[u8]>,
) -> (CadIr, Vec<cadmpeg_ir::report::loss::LossNote>) {
    with_active_flag(
        needs_update,
        "Default",
        "swConfigurationNeedsUpdate=\"NO\"",
        damaged,
    )
}

fn with_active_flag(
    needs_update: &str,
    active: &str,
    active_flag: &str,
    damaged: Option<&[u8]>,
) -> (CadIr, Vec<cadmpeg_ir::report::loss::LossNote>) {
    let mut source = with_history(
        sldprt_with_body(&triangle_body()),
        br#"<Keywords Name="Bracket">
            <Configuration Name="Default" SourceIndex="0"/>
            <Configuration Name="Long" SourceIndex="1"/>
            <Extrusion Name="Boss" Type="BossExtrude" id="7"/>
        </Keywords>"#,
        &[],
    );
    source.extend(make_block(
        0x43,
        "Contents/SolidWorks",
        format!(
            r#"<swSolidWorks><swModel swConfigurationName="{active}"/><swConfigurationList><swConfiguration swName="Default" swID="0" {active_flag}/><swConfiguration swName="Long" swID="1" swConfigurationNeedsUpdate="{needs_update}"/></swConfigurationList></swSolidWorks>"#
        )
        .as_bytes(),
    ));
    source.extend(damaged.unwrap_or_default());
    let mut enveloped = native_envelope_fixture(&source);
    if let Some(block) = damaged {
        let at = enveloped
            .windows(block.len())
            .position(|window| window == block)
            .unwrap();
        enveloped[at + block.len() - 1] ^= 0xff;
    }
    let result = SldprtCodec
        .decode(&mut Cursor::new(enveloped), &DecodeOptions::default())
        .unwrap();
    (result.ir().clone(), result.report().losses.clone())
}

#[test]
fn active_configuration_update_flag_sets_current_state_status() {
    use cadmpeg_ir::design::evaluation::EvaluationStatus;
    for (active, flag, expected) in [
        (
            "Default",
            "swConfigurationNeedsUpdate=\"YES\"",
            EvaluationStatus::Stale,
        ),
        (
            "Default",
            "swConfigurationNeedsUpdate=\"NO\"",
            EvaluationStatus::Current,
        ),
        ("Default", "", EvaluationStatus::Current),
        (
            "Missing",
            "swConfigurationNeedsUpdate=\"YES\"",
            EvaluationStatus::Current,
        ),
    ] {
        let (ir, _) = with_active_flag("NO", active, flag, None);
        assert_eq!(
            ir.design.scopes[0].current[0].status, expected,
            "{active} {flag}"
        );
    }
}

fn not_stored(losses: &[cadmpeg_ir::report::loss::LossNote]) -> Vec<&str> {
    cadmpeg_test_support::losses::charged_kind(losses, &SldprtLossCode::ConfigStateNotStored.kind())
}

#[test]
fn a_stale_configuration_without_a_partition_charges_a_loss_naming_it() {
    let (ir, losses) = without_partition("YES");
    let [evaluation] = ir.design.evaluations.as_slice() else {
        panic!("one evaluation: {:#?}", ir.design.evaluations);
    };
    assert!(evaluation.content.is_none());
    let [message] = not_stored(&losses)[..] else {
        panic!("one loss: {losses:#?}");
    };
    assert!(message.contains("\"Long\""), "{message}");
    assert!(message.contains("stale"), "{message}");
}

#[test]
fn a_configuration_state_is_not_after_its_suppressed_feature() {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeDepth, DecodePolicy};
    use cadmpeg_ir::design::configuration::FeatureStateOverride;
    let (mut ir, _) = without_partition("YES");
    let feature = ir
        .design
        .features
        .iter()
        .find(|feature| feature.name.as_deref() == Some("Boss"))
        .unwrap()
        .id
        .clone();
    let configuration = ir
        .design
        .configurations
        .iter_mut()
        .find(|config| config.name.as_ref().is_some_and(|name| name == "Long"))
        .unwrap();
    configuration.overrides.features.insert(
        feature.clone(),
        FeatureStateOverride {
            suppressed: Some(true),
            definition: None,
        },
    );
    let config_id = configuration.id.clone();
    assert_eq!(ir.is_stateless(&feature, Some(&config_id)), Ok(true));
    let scope = &ir.design.scopes[0];
    let Container::Ordered { id: timeline, .. } = &ir.design.containers[0] else {
        panic!("timeline")
    };
    let records = std::collections::HashMap::new();
    let names = super::super::names::Names::new(
        super::super::Persistent {
            faces: &[],
            wrapped: &[],
            bodies: &[],
        },
        &[],
        &records,
    );
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let ctx = DecodeContext::new(&arena, &policy, DecodeDepth::Design);
    let native = crate::test_support::native::sldprt_native(&ir);
    let stored = crate::design_read::configurations::read(&native.feature_histories).unwrap();
    let result = super::super::states::configuration_states(
        &ctx,
        &ir,
        &super::super::states::Scope {
            resolver: &ir,
            definition: &scope.definition,
            timeline,
            features: &ir.design.features,
            configurations: &ir.design.configurations,
            active: scope.active_configuration.as_ref(),
            stored: &stored,
            current: &[],
            given_up: &std::collections::BTreeSet::new(),
        },
        &names,
        &mut Vec::new(),
    )
    .unwrap();
    assert_eq!(result.evaluations.len(), 1);
    assert!(result.evaluations.iter().all(|evaluation| evaluation.of
        != cadmpeg_ir::design::refs::Evaluated::State(cadmpeg_ir::design::refs::Position::After(
            cadmpeg_ir::design::refs::Member::Feature(feature.clone())
        ))));
}

#[test]
fn a_configuration_without_a_partition_or_a_flag_charges_a_loss_naming_it() {
    let (ir, losses) = without_partition("NO");
    assert!(
        ir.design.evaluations.is_empty(),
        "{:#?}",
        ir.design.evaluations
    );
    let [message] = not_stored(&losses)[..] else {
        panic!("one loss: {losses:#?}");
    };
    assert!(message.contains("\"Long\""), "{message}");
    assert!(!message.contains("stale"), "{message}");
}

#[test]
fn a_configuration_that_shares_a_current_body_keeps_its_geometry_and_charges_a_loss() {
    let (ir, _) = without_partition("NO");
    let native = crate::test_support::native::sldprt_native(&ir);
    let histories = &native.feature_histories;
    let current = ir
        .geometry
        .bodies
        .iter()
        .map(|body| body.id.clone())
        .collect::<Vec<_>>();
    assert!(!current.is_empty());
    let mut stored = crate::design_read::configurations::read(histories).unwrap();
    let long = stored
        .iter_mut()
        .find(|configuration| configuration.name.as_deref() == Some("Long"))
        .unwrap();
    long.bodies = Some(current.clone().try_into().unwrap());
    let mut losses = Vec::new();
    let retired = super::super::states::retired_records(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &ir,
        &stored,
        histories,
        &current,
        &mut losses,
    )
    .unwrap();
    assert!(retired.is_empty(), "{retired:?}");
    let [loss] = losses.as_slice() else {
        panic!("one loss: {losses:#?}");
    };
    assert_eq!(loss.code, SldprtLossCode::ConfigStateUnstated.kind());
    assert!(
        loss.message.contains(current[0].as_str()),
        "{}",
        loss.message
    );
}

#[test]
fn a_configuration_whose_partition_is_given_up_is_not_reported_unstored() {
    let partition = make_block(
        0x20,
        "Contents/Config-1-Partition",
        &crate::test_support::parasolid::parasolid_with_body(
            "partition body",
            "SCH_SW_33103_11000",
            &triangle_body(),
        ),
    );
    let (_, losses) = with_damaged("NO", Some(&partition));
    assert!(
        losses.iter().any(
            |loss| loss.code == cadmpeg_ir::unknown::part::record_unreadable_kind()
                && loss.message.contains("\"Contents/Config-1-Partition\"")
        ),
        "{losses:#?}"
    );
    assert!(not_stored(&losses).is_empty(), "{losses:#?}");
    let unstated = losses
        .iter()
        .filter(|loss| loss.code == SldprtLossCode::ConfigStateUnstated.kind())
        .map(|loss| loss.message.as_str())
        .collect::<Vec<_>>();
    let [message] = unstated[..] else {
        panic!("one loss: {losses:#?}");
    };
    assert!(message.contains("\"Long\""), "{message}");
    assert!(
        message.contains("its stored partition is given up, so its state is not stated"),
        "{message}"
    );
}
