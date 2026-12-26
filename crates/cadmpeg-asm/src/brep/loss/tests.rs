// SPDX-License-Identifier: Apache-2.0

use super::unmapped_support_charts;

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
        assert!(unmapped_support_charts(&ir.geometry.procedural_curves).eq(messages.iter().copied()));
    }
}

#[test]
fn settle_losses_excludes_only_carrier_records_and_includes_support_charts() {
    use super::{settle_losses, AsmLoss};
    use cadmpeg_ir::ids::UnknownId;
    use cadmpeg_ir::report::loss::{LossKind, LossNote, LossTaxonomy};
    use cadmpeg_ir::unknown::UnknownRecord;

    let ir = cadmpeg_test_support::intersection::unbound_support(false, true);
    let mut brep = crate::brep::AsmBrep::default();
    brep.unknowns.push(UnknownRecord::raw(
        UnknownId::try_from("test:brep:carrier#0").unwrap(),
        0,
        Vec::new(),
        Vec::new(),
    ));
    brep.unknowns.push(UnknownRecord::raw(
        UnknownId::try_from("test:brep:tvertex#1").unwrap(),
        0,
        Vec::new(),
        Vec::new(),
    ));
    brep.stats.partial_procedural_supports = 2;
    brep.stats.other_record_kinds.insert("mesh_data".into(), 3);

    let ns = cadmpeg_ir::loss_namespace!("test");
    let kind = |code: &'static str| LossKind::namespaced(ns, code, LossTaxonomy::DecodeDiagnostic);
    let notes = settle_losses(brep.losses(), &ir.geometry.procedural_curves, |loss| {
        let tag = match loss {
            AsmLoss::VertexToleranceUnresolved => "vertex",
            AsmLoss::BlendSupportPartial { .. } => "blend",
            AsmLoss::RecordsUnread { .. } => "unread",
            AsmLoss::UnmappedSupportChart { .. } => "support",
            _ => "other",
        };
        LossNote::new(kind(tag), loss.to_string())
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
