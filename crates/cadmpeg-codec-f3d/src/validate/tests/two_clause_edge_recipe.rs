// SPDX-License-Identifier: Apache-2.0
//! The validator reads the two-clause edge recipe tail as the decoder does.

use crate::test_support::two_clause_edge_recipe::{decoded, Decoded};
use cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind;

fn findings(records: Decoded) -> Vec<String> {
    let native = cadmpeg_f3d_native::native::F3dNative {
        design_parameter_scopes: vec![records.scope],
        design_construction_operand_groups: vec![records.group],
        design_record_headers: vec![records.header],
        construction_recipes: vec![records.recipe],
        design_edge_operands: vec![records.operand],
        ..Default::default()
    };
    crate::test_support::with_decode_context(|decode| {
        let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
        ir.fragment = true;
        let ctx = super::super::Ctx::new(
            &ir,
            &native,
            decode,
            cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
        );
        let mut findings = Vec::new();
        super::super::edge_operands::validate_edge_operands(
            &ctx,
            &mut findings,
            &crate::history::scope_histories::HistoryDraft::default(),
        )
        .unwrap();
        findings
            .into_iter()
            .filter(|finding| finding.severity != cadmpeg_ir::report::Severity::Info)
            .map(|finding| finding.message)
            .collect()
    })
}

#[test]
fn a_decoded_two_clause_operand_validates() {
    for kind in [
        DesignFeatureKind::SurfacePatch,
        DesignFeatureKind::SurfaceExtend,
        DesignFeatureKind::SurfaceOffset,
    ] {
        assert!(findings(decoded(kind.clone())).is_empty(), "{kind:?}");
    }
}

#[test]
fn a_dropped_two_clause_tail_is_a_finding() {
    let mut records = decoded(DesignFeatureKind::SurfaceExtend);
    records.operand.surface_patch_recipe_structure = None;
    assert_eq!(
        findings(records),
        ["Fusion Design edge operand has an invalid scope or recipe frame"]
    );
}

#[test]
fn an_edge_recipe_that_fills_its_record_can_precede_any_record() {
    use cadmpeg_f3d_native::records::identity::Located;

    let mut records = decoded(DesignFeatureKind::Fillet);
    let member = records.operand.record_index();
    records
        .group
        .try_set_members(vec![
            Located {
                value: member,
                offset: 1026,
            },
            Located {
                value: member + 7,
                offset: 1037,
            },
        ])
        .unwrap();
    records.operand.next_record_index = member + 7;
    assert!(findings(records).is_empty());
}
