// SPDX-License-Identifier: Apache-2.0
//! Edge-treatment groups beside reference members the decoder records as
//! unclosed groups.

use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use crate::records::identity::ReferenceRun;
use std::collections::HashSet;

const INCOMPLETE: &str = "Fusion Design edge-treatment group has incomplete selection operands";

/// A Fillet scope with `unclosed` members, its closed group when `closed`,
/// and the finding count when the closed group's member is backed by an edge
/// operand exactly when `backed`.
fn incomplete_findings(closed: bool, backed: bool, unclosed: Vec<u32>) -> usize {
    crate::test_support::with_decode_context(|decode| {
        let mut native = super::construction_group::native(true, false);
        let mut scope = DesignParameterScope::empty(
            "f3d:Design/BulkStream.dat:design-parameter-scope#10",
            DesignFeatureKind::Fillet,
            10,
        );
        scope
            .try_edit(|draft| {
                draft.reference_members = ReferenceRun::unlocated(vec![100, 101]);
                draft.layout_fixture_references();
                draft.paired_byte_offset = draft.paired_byte_offset.max(draft.kind_offset + 96);
                draft.frame_length = draft.paired_byte_offset - draft.byte_offset;
                draft.layout_fixture_tail();
                draft.unclosed_construction_operand_groups = unclosed;
            })
            .unwrap();
        native.design_parameter_scopes = vec![scope];
        if !closed {
            native.design_construction_operand_groups.clear();
        }
        let ir = cadmpeg_ir::examples::unit_cube().unwrap();
        let ctx = super::super::Ctx::new(&ir, &native, decode);
        let stream = super::super::design_stream(&native.design_parameter_scopes[0].id);
        let edge_operands = if backed {
            HashSet::from([(stream, 101)])
        } else {
            HashSet::new()
        };
        let mut findings = Vec::new();
        super::super::edge_operands::validate_edge_treatment_groups(
            &ctx,
            &mut findings,
            &edge_operands,
            &HashSet::new(),
            &HashSet::new(),
        );
        findings
            .iter()
            .filter(|finding| finding.message == INCOMPLETE)
            .count()
    })
}

#[test]
fn an_unclosed_member_stands_for_the_group_of_an_edge_treatment() {
    assert_eq!(incomplete_findings(false, false, Vec::new()), 1);
    assert_eq!(incomplete_findings(false, false, vec![100]), 0);
}

#[test]
fn a_closed_edge_treatment_group_needs_backed_members_beside_an_unclosed_member() {
    assert_eq!(incomplete_findings(true, false, vec![102]), 1);
    assert_eq!(incomplete_findings(true, true, vec![102]), 0);
    assert_eq!(incomplete_findings(true, true, Vec::new()), 0);
}
