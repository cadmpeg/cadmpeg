// SPDX-License-Identifier: Apache-2.0
//! Edge-treatment groups beside reference members the decoder records as
//! unclosed groups.

use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use crate::records::identity::ReferenceRun;
use std::collections::HashSet;

const INCOMPLETE: &str = "Fusion Design edge-treatment group has incomplete selection operands";
const UNCLOSED: &str = "Fusion Design construction operand group frame does not close";

/// The incomplete-group and unclosed-group warnings of a Fillet scope with
/// `unclosed` members and its closed group when `closed`, whose member is
/// backed by an edge operand exactly when `backed`.
fn unread_findings(closed: bool, backed: bool, unclosed: Vec<u32>) -> (usize, usize) {
    unread_findings_of(DesignFeatureKind::Fillet, closed, backed, unclosed)
}

fn unread_findings_of(
    kind: DesignFeatureKind,
    closed: bool,
    backed: bool,
    unclosed: Vec<u32>,
) -> (usize, usize) {
    crate::test_support::with_decode_context(|decode| {
        let mut native = super::construction_group::native(true, false);
        let mut scope = DesignParameterScope::empty(
            "f3d:Design/BulkStream.dat:design-parameter-scope#10",
            kind,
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
        let ctx = super::super::Ctx::new(
            &ir,
            &native,
            decode,
            cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
        );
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
        super::super::construction_operands::validate_unclosed_operand_groups(&ctx, &mut findings);
        assert!(findings.iter().all(|finding| {
            finding.rule.as_str() == "f3d/validate.operand-unread"
                && finding.severity == cadmpeg_ir::report::Severity::Warning
        }));
        let count = |message| {
            findings
                .iter()
                .filter(|finding| finding.message == message)
                .count()
        };
        (count(INCOMPLETE), count(UNCLOSED))
    })
}

#[test]
fn an_unclosed_member_stands_for_the_group_of_an_edge_treatment() {
    assert_eq!(unread_findings(false, false, Vec::new()), (1, 0));
    assert_eq!(unread_findings(false, false, vec![100]), (0, 1));
}

#[test]
fn a_closed_edge_treatment_group_needs_backed_members_beside_an_unclosed_member() {
    assert_eq!(unread_findings(true, false, vec![102]), (1, 1));
    assert_eq!(unread_findings(true, true, vec![102]), (0, 1));
    assert_eq!(unread_findings(true, true, Vec::new()), (0, 0));
}

#[test]
fn each_distinct_unclosed_group_is_one_unread_operand() {
    assert_eq!(unread_findings(false, false, vec![100, 102]), (0, 2));
    assert_eq!(unread_findings(false, false, vec![100, 100]), (0, 1));
}

#[test]
fn a_chamfer_reads_its_unclosed_and_closed_groups_as_a_fillet_does() {
    let chamfer = |closed, backed, unclosed| {
        unread_findings_of(DesignFeatureKind::Chamfer, closed, backed, unclosed)
    };
    assert_eq!(chamfer(false, false, vec![100]), (0, 1));
    assert_eq!(chamfer(true, false, vec![102]), (1, 1));
    assert_eq!(chamfer(true, true, vec![102]), (0, 1));
}
