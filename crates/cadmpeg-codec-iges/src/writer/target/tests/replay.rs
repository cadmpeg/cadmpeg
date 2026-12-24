// SPDX-License-Identifier: Apache-2.0
//! Reporting of a declined verbatim replay.

use cadmpeg_test_support::{wire, EditableDecodeResult};

use crate::test_support::test_curves_and_surfaces::point_file;
use crate::IgesCodec;
use crate::IgesVersion;
use cadmpeg_core::dialect::DialectId;
use cadmpeg_ir::codec::write::target::TargetRequest;
use cadmpeg_ir::codec::write::EncodeInput;
use cadmpeg_ir::codec::write::Encoder;
use cadmpeg_ir::codec::DecodeOptions;
use cadmpeg_ir::ids::PointId;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::report::export::FidelityResolution;
use cadmpeg_ir::report::export::WritePath;
use cadmpeg_ir::topology::Point;
use cadmpeg_ir::CadIr;
use cadmpeg_ir::Codec;
use std::io::Cursor;

/// Reads the reason of the declined patch from `plan`, or panics with the
/// cause.
fn declined_reason(plan: &cadmpeg_ir::codec::write::ExportPlan, context: &str) -> String {
    match plan.report().synthesis_cause() {
        Some(cadmpeg_ir::report::export::SynthesisCause::PatchDeclined { reason }) => {
            reason.clone()
        }
        other => panic!("{context}: {other:?}"),
    }
}

#[test]
fn encode_reports_a_version_mismatch_as_dialect_displacement() {
    let decoded = EditableDecodeResult::from(
        IgesCodec
            .decode(&mut Cursor::new(point_file()), &DecodeOptions::default())
            .expect("point fixture decodes"),
    );
    let source_dialect = decoded
        .ir()
        .source
        .as_ref()
        .expect("decoded source exists")
        .dialect()
        .cloned()
        .expect("decoded source has a dialect");
    let plan = IgesCodec
        .plan(
            EncodeInput::new(decoded.ir(), Some(decoded.source_fidelity())).with_target(
                TargetRequest::Explicit(IgesVersion::V5_2.descriptor().id.as_str()),
            ),
        )
        .expect("explicit target plans");

    assert!(matches!(
        plan.report().write_path(),
        WritePath::Synthesized { .. }
    ));
    assert_eq!(
        &wire::field::<cadmpeg_ir::report::export::FidelityResolution>(
            plan.report().write_path(),
            "fidelity"
        ),
        &FidelityResolution::NotConsumed {}
    );
    let displacement = plan
        .report()
        .losses
        .iter()
        .find(|loss| {
            loss.code
                == cadmpeg_ir::codec::write::target::target_loss_kind(
                    cadmpeg_ir::loss_namespace!("iges"),
                    cadmpeg_ir::codec::write::target::SOURCE_DIALECT_DISPLACED,
                )
        })
        .expect("version displacement is charged");
    assert!(displacement
        .message
        .contains(source_dialect.dialect().as_str()));
    assert!(displacement.message.contains("iges:5.2-fixed-ascii"));
}

#[test]
fn encode_does_not_attempt_replay_when_the_source_records_no_dialect() {
    let decoded = EditableDecodeResult::from(
        IgesCodec
            .decode(&mut Cursor::new(point_file()), &DecodeOptions::default())
            .expect("point fixture decodes"),
    );
    let mut unclassified = decoded.ir().clone();
    let source = unclassified.source.take().expect("decoded source exists");
    let format = source.format().to_owned();
    unclassified.source = Some(
        cadmpeg_core::serde_erase::json::from_value(cadmpeg_core::json!({
            "identity": {"kind": "unclassified", "format": format},
            "attributes": source.attributes,
        }))
        .expect("unclassified source deserializes"),
    );
    let plan = IgesCodec
        .plan(
            EncodeInput::new(&unclassified, Some(decoded.source_fidelity())).with_target(
                TargetRequest::Explicit(IgesVersion::V5_3.descriptor().id.as_str()),
            ),
        )
        .expect("explicit target plans");

    assert!(matches!(
        plan.report().write_path(),
        WritePath::Synthesized { .. }
    ));
    assert_eq!(
        &wire::field::<cadmpeg_ir::report::export::FidelityResolution>(
            plan.report().write_path(),
            "fidelity"
        ),
        &FidelityResolution::NotConsumed {}
    );
}

#[test]
fn a_replayed_export_states_the_preserved_dialect_as_its_target() {
    let decoded = EditableDecodeResult::from(
        IgesCodec
            .decode(&mut Cursor::new(point_file()), &DecodeOptions::default())
            .expect("point fixture decodes"),
    );
    let plan = IgesCodec
        .plan(
            EncodeInput::new(decoded.ir(), Some(decoded.source_fidelity())).with_target(
                TargetRequest::Explicit(IgesVersion::V5_3.descriptor().id.as_str()),
            ),
        )
        .expect("explicit target plans");
    assert!(matches!(
        plan.report().write_path(),
        WritePath::VerbatimReplay { .. }
    ));

    let mut written = Vec::new();
    let report = plan.write_to(&mut written).expect("replay writes");
    assert_eq!(
        wire::field_or_default::<Option<cadmpeg_core::dialect::DialectId>>(
            &(report),
            "identity/target"
        )
        .as_ref(),
        decoded
            .ir()
            .source
            .as_ref()
            .expect("decoded source exists")
            .dialect()
            .map(cadmpeg_core::dialect::DialectMatch::dialect)
    );
}

#[test]
fn a_synthesized_export_states_the_target_it_wrote() {
    for (version, id) in [
        (IgesVersion::V4_0, "iges:4.0-fixed-ascii"),
        (IgesVersion::V5_0, "iges:5.0-fixed-ascii"),
        (IgesVersion::V5_1, "iges:5.1-fixed-ascii"),
        (IgesVersion::V5_2, "iges:5.2-fixed-ascii"),
        (IgesVersion::V5_3, "iges:5.3-fixed-ascii"),
    ] {
        let mut ir = CadIr::empty();
        ir.geometry.points.push(Point::new(
            PointId::mint(format!("test:model:point#{id}")).expect("identity grammar"),
            cadmpeg_ir::units::FinitePoint3::new(Point3::new(1.0, 2.0, 3.0))
                .expect("a finite position is a point"),
            None,
        ));
        let plan = IgesCodec
            .plan(
                EncodeInput::new(&ir, None)
                    .with_target(TargetRequest::Explicit(version.descriptor().id.as_str())),
            )
            .expect("explicit target plans");
        let mut written = Vec::new();
        let report = plan.write_to(&mut written).expect("synthesis writes");
        assert_eq!(
            wire::field_or_default::<Option<cadmpeg_core::dialect::DialectId>>(
                &(report),
                "identity/target"
            )
            .as_ref()
            .map(DialectId::as_str),
            Some(id),
            "{id}"
        );
    }
}

/// A retained image marked `untyped` replays as an unmarked one does, and the
/// report carries `export:source.carried` naming the image (§3.4).
#[test]
fn an_unrepresented_source_replays_and_is_reported() {
    let mut decoded = EditableDecodeResult::from(
        IgesCodec
            .decode(&mut Cursor::new(point_file()), &DecodeOptions::default())
            .expect("point fixture decodes"),
    );
    decoded
        .source_fidelity_mut()
        .mark_untyped(
            crate::SOURCE_IMAGE_ID,
            [cadmpeg_core::decode::ArenaClass::Model],
        )
        .expect("the decode retains its source image");
    let plan = IgesCodec
        .plan(EncodeInput::new(
            decoded.ir(),
            Some(decoded.source_fidelity()),
        ))
        .expect("an unrepresented source plans");
    assert!(matches!(
        plan.report().write_path(),
        WritePath::VerbatimReplay { .. }
    ));
    let carried: Vec<_> = plan
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code.namespace() == "export")
        .collect();
    assert_eq!(carried.len(), 1, "{carried:?}");
    assert_eq!(carried[0].code.local_code(), "source.carried");
    assert_eq!(carried[0].severity, cadmpeg_ir::report::Severity::Info);
    assert!(
        carried[0]
            .message
            .contains(&format!("{} (model)", crate::SOURCE_IMAGE_ID)),
        "{}",
        carried[0].message
    );
    let mut written = Vec::new();
    plan.write_to(&mut written).expect("the replay writes");
    assert!(written == point_file(), "the replay reproduces the source");
}

#[test]
fn encode_reports_a_digest_mismatch_as_a_declined_patch() {
    let decoded = EditableDecodeResult::from(
        IgesCodec
            .decode(&mut Cursor::new(point_file()), &DecodeOptions::default())
            .expect("point fixture decodes"),
    );
    let mut edited = decoded.ir().clone();
    edited.geometry.points.push(Point::new(
        PointId::mint("test:model:point#edited").expect("identity grammar"),
        cadmpeg_ir::units::FinitePoint3::new(Point3::new(7.0, 8.0, 9.0))
            .expect("a finite position is a point"),
        None,
    ));
    let plan = IgesCodec
        .plan(
            EncodeInput::new(&edited, Some(decoded.source_fidelity())).with_target(
                TargetRequest::Explicit(IgesVersion::V5_3.descriptor().id.as_str()),
            ),
        )
        .expect("explicit target plans");

    assert!(matches!(
        plan.report().write_path(),
        WritePath::Synthesized { .. }
    ));
    let reason = declined_reason(&plan, "an edited model must decline the patch");
    assert!(
        reason.contains("changed after the decode of its IGES source image"),
        "{reason}"
    );
}
