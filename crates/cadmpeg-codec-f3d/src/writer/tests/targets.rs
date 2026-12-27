// SPDX-License-Identifier: Apache-2.0
//! The write-target request reaching this encoder's `plan`.

use cadmpeg_test_support::wire;

use cadmpeg_ir::codec::write::{
    target::{target_loss_kind, TargetRequest, SOURCE_DIALECT_DISPLACED},
    EncodeInput, Encoder,
};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::provenance::SourceMeta;
use cadmpeg_ir::{report::export::FidelityResolution, RetainedSourceRecord, SourceFidelity};

use crate::F3dCodec;

fn sourced_ir(dialect: &'static str) -> CadIr {
    let mut ir = cadmpeg_ir::examples::unit_cube().expect("unit cube fixture is admitted");
    ir.source = Some(SourceMeta::classified(
        cadmpeg_core::dialect::DialectLayers::of(cadmpeg_core::dialect::DialectMatch::admitted(
            cadmpeg_core::dialect::DialectId::parse(dialect).expect("test id has dialect grammar"),
        )),
        std::collections::BTreeMap::new(),
    ));
    ir
}

#[test]
fn explicit_transcode_declines_present_image_without_claiming_it_is_unavailable() {
    let ir = sourced_ir("f3d:f3z-multi-document");
    let data = b"present retained image".to_vec();
    let mut fidelity = SourceFidelity::new(cadmpeg_ir::hash::digest::Sha256Digest::digest(&data));
    fidelity
        .insert_retained_record(
            cadmpeg_f3d_native::ids::file_source_image_id(),
            RetainedSourceRecord::whole("f3d", data),
        )
        .expect("distinct retained source image");
    let plan = Encoder::plan(
        &F3dCodec,
        EncodeInput::new(&ir, Some(&fidelity))
            .with_target(TargetRequest::Explicit("f3d:manifest-3-2-0-0")),
    )
    .expect("explicit transcode plans");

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
                == target_loss_kind(cadmpeg_ir::loss_namespace!("f3d"), SOURCE_DIALECT_DISPLACED)
        })
        .expect("the source dialect displacement is charged");
    assert!(displacement.message.contains("f3d:f3z-multi-document"));
    assert!(displacement.message.contains("f3d:manifest-3-2-0-0"));
}

#[test]
fn cross_format_write_has_no_dialect_displacement() {
    let ir = sourced_ir("step:ap242-edition-3");
    let fidelity = SourceFidelity::new(cadmpeg_ir::hash::digest::Sha256Digest::digest(b""));
    let plan = Encoder::plan(
        &F3dCodec,
        EncodeInput::new(&ir, Some(&fidelity))
            .with_target(TargetRequest::Explicit("f3d:manifest-3-2-0-0")),
    )
    .expect("cross-format synthesis plans");
    assert_eq!(
        &wire::field::<cadmpeg_ir::report::export::FidelityResolution>(
            plan.report().write_path(),
            "fidelity"
        ),
        &FidelityResolution::NotConsumed {}
    );
    assert!(plan.report().losses.iter().all(|loss| loss.code
        != target_loss_kind(cadmpeg_ir::loss_namespace!("f3d"), SOURCE_DIALECT_DISPLACED)));
}

#[test]
fn inherit_without_fidelity_states_the_cause_once() {
    let ir = sourced_ir("f3d:manifest-3-2-0-0");
    let plan = Encoder::plan(&F3dCodec, EncodeInput::new(&ir, None))
        .expect("inherit synthesizes the catalog source dialect");

    assert_eq!(
        &wire::field::<cadmpeg_ir::report::export::FidelityResolution>(
            plan.report().write_path(),
            "fidelity"
        ),
        &FidelityResolution::NotProvided {}
    );
    assert_eq!(
        plan.report().synthesis_cause(),
        Some(&cadmpeg_ir::report::export::SynthesisCause::PatchDeclined {
            reason: "the encode holds no source fidelity".to_owned(),
        })
    );
}
