// SPDX-License-Identifier: Apache-2.0

use super::{settle_losses, AsmLoss, RetainedKind};
use cadmpeg_ir::report::loss::{LossKind, LossNote, LossTaxonomy};

fn noted(tag: &'static str, loss: &AsmLoss<'_>) -> LossNote {
    let namespace = cadmpeg_ir::loss_namespace!("test");
    let kind = LossKind::namespaced(namespace, tag, LossTaxonomy::DecodeDiagnostic);
    LossNote::new(kind, loss.to_string())
}

#[test]
fn a_native_support_pcurve_without_a_surface_is_named_by_its_side() {
    for (surface_present, pcurve_present, messages) in [
        (false, false, &[][..]),
        (true, false, &[]),
        (true, true, &[]),
        (
            false,
            true,
            &["Curve test:model:construction#0 support side 0 retains its native pcurve without a neutral surface chart"],
        ),
    ] {
        let ir =
            cadmpeg_test_support::intersection::unbound_support(surface_present, pcurve_present);
        let losses = settle_losses([], &ir.geometry.procedural_curves, |loss| {
            noted("support", loss)
        });
        assert!(losses.iter().map(|loss| loss.message.as_str()).eq(messages.iter().copied()));
    }
}

#[test]
fn settle_losses_excludes_only_carrier_records_and_includes_support_charts() {
    use cadmpeg_ir::ids::UnknownId;
    use cadmpeg_ir::native::unknown::UnknownRecord;

    let ir = cadmpeg_test_support::intersection::unbound_support(false, true);
    let mut brep = crate::brep::AsmBrep::default();
    brep.unknowns.push(UnknownRecord::retained(
        UnknownId::try_from("test:brep:carrier#0").unwrap(),
        0,
        Vec::new(),
        Vec::new(),
    ));
    brep.unknowns.push(UnknownRecord::retained(
        UnknownId::try_from("test:brep:tvertex#1").unwrap(),
        0,
        Vec::new(),
        Vec::new(),
    ));
    brep.stats.partial_procedural_supports = 2;
    brep.stats.other_record_kinds.insert("mesh_data".into(), 3);

    let notes = settle_losses(brep.losses(), &ir.geometry.procedural_curves, |loss| {
        let tag = match loss {
            AsmLoss::RecordRetained(RetainedKind::Vertex) => "vertex",
            AsmLoss::BlendSupportPartial { .. } => "blend",
            AsmLoss::RecordsUnread(_) => "unread",
            AsmLoss::UnmappedSupportChart { .. } => "support",
            _ => "other",
        };
        noted(tag, loss)
    });
    let codes: Vec<String> = notes.iter().map(|note| note.code.to_string()).collect();
    assert_eq!(
        codes,
        vec!["test/vertex", "test/blend", "test/unread", "test/support"]
    );
    assert!(notes[3]
        .message
        .starts_with("Curve test:model:construction#0 support side 0 "));
}
