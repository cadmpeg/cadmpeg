// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::unwrap_used)]

use cadmpeg_ir::report::loss::LossNote;

use super::{
    assoc_payload, dvo_payload, nm_payload, param_named, printed_neutral, run_cluster_project,
    NmOwner,
};
use crate::loss::SolidEdgeLossCode;

fn has_loss(losses: &[LossNote], code: SolidEdgeLossCode, needle: &str) -> bool {
    let expected = code.note("").code;
    losses
        .iter()
        .any(|loss| loss.code == expected && loss.message.contains(needle))
}

#[test]
fn duplicate_variable_names_charge_parameters_unread() {
    let classes = ["Name Manager object", "Double Value Object"];
    let nm = nm_payload(&[
        (20, "dup", NmOwner::None),
        (21, "dup", NmOwner::None),
        (22, "dup", NmOwner::None),
    ]);
    let objects = vec![
        (0, 1, nm),
        (1, 20, dvo_payload(0.01, 1, 0x000F)),
        (1, 21, dvo_payload(0.02, 1, 0x000F)),
        (1, 22, vec![0_u8; 4]),
    ];
    let (ir, losses) = run_cluster_project(&classes, &objects);
    assert_eq!(ir.design.parameters.len(), 1);
    let unread_code = SolidEdgeLossCode::ParametersUnread.note("").code;
    let value_unread_code = SolidEdgeLossCode::ParameterValueUnread.note("").code;
    assert_eq!(
        losses
            .iter()
            .filter(|l| l.code == unread_code && l.message.contains("duplicates an earlier"))
            .count(),
        2
    );
    assert_eq!(
        losses
            .iter()
            .filter(|l| l.code == value_unread_code)
            .count(),
        1
    );
}

#[test]
fn unreadable_name_manager_targets_charge_parameters_unread() {
    let classes = ["Name Manager object", "Double Value Object", "CLSID_JMPart"];
    let nm = nm_payload(&[
        (20, "missing_obj", NmOwner::None),
        (21, "no_class", NmOwner::None),
        (22, "other_class", NmOwner::None),
        (23, "valid_var", NmOwner::None),
    ]);
    let objects = vec![
        (0, 1, nm),
        // Form 9 has no entry in the type table.
        (9, 21, dvo_payload(0.01, 1, 0x000F)),
        (2, 22, vec![0_u8; 16]),
        (1, 23, dvo_payload(0.03, 1, 0x000F)),
    ];
    let (ir, losses) = run_cluster_project(&classes, &objects);
    assert_eq!(ir.design.parameters.len(), 1);
    let unread_code = SolidEdgeLossCode::ParametersUnread.note("").code;
    assert_eq!(
        losses.iter().filter(|l| l.code == unread_code).count(),
        3,
        "{losses:?}"
    );
    assert!(has_loss(
        &losses,
        SolidEdgeLossCode::ParametersUnread,
        "missing from cluster 0"
    ));
    assert!(has_loss(
        &losses,
        SolidEdgeLossCode::ParametersUnread,
        "no class"
    ));
    assert!(has_loss(
        &losses,
        SolidEdgeLossCode::ParametersUnread,
        "unsupported class CLSID_JMPart"
    ));
}

#[test]
fn duplicate_formula_output_charges_expression_unread() {
    let classes = [
        "Name Manager object",
        "Double Value Object",
        "Assoc subsystem Standard Relation implementation",
    ];
    let nm = nm_payload(&[(20, "a", NmOwner::None), (21, "b", NmOwner::None)]);
    let objects = vec![
        (0, 1, nm),
        (1, 20, dvo_payload(0.01, 1, 0x000F)),
        (1, 21, dvo_payload(0.02, 1, 0x000F)),
        (
            2,
            40,
            assoc_payload(&[(0x4000, 21), (0x8000, 20)], "0E$1*2"),
        ),
        (
            2,
            41,
            assoc_payload(&[(0x4000, 21), (0x8000, 20)], "0E$1*3"),
        ),
    ];
    let (ir, losses) = run_cluster_project(&classes, &objects);
    assert!(has_loss(
        &losses,
        SolidEdgeLossCode::ParameterExpressionUnread,
        "duplicates an earlier"
    ));
    let b = param_named(&ir, "b");
    let (text, _) = printed_neutral(b);
    assert_eq!(text, "$0 * 2");
}

#[test]
fn zero_m_relation_on_named_variable_keeps_literal_and_charges_loss() {
    let classes = [
        "Name Manager object",
        "Double Value Object",
        "CLSID_JMembassy",
        "Assoc subsystem Standard Relation implementation",
    ];
    let nm = nm_payload(&[(20, "linked", NmOwner::None)]);
    let objects = vec![
        (0, 1, nm),
        (1, 20, dvo_payload(0.04, 1, 0x000F)),
        // Unnamed value object driven by 0M emits no loss.
        (1, 21, dvo_payload(0.05, 1, 0x000F)),
        (2, 30, vec![0_u8; 16]),
        (3, 40, assoc_payload(&[(0x4000, 20), (0x8000, 30)], "0M$1")),
        (3, 41, assoc_payload(&[(0x4000, 20), (0x8000, 30)], "0M$1")),
        (3, 42, assoc_payload(&[(0x4000, 21), (0x8000, 30)], "0M$1")),
    ];
    let (ir, losses) = run_cluster_project(&classes, &objects);
    assert_eq!(ir.design.parameters.len(), 1);
    let linked = param_named(&ir, "linked");
    let (text, refs) = printed_neutral(linked);
    assert_eq!(text, "0.04[m]");
    assert!(refs.is_empty());
    let expr_unread = SolidEdgeLossCode::ParameterExpressionUnread.note("").code;
    assert_eq!(
        losses.iter().filter(|l| l.code == expr_unread).count(),
        2,
        "{losses:?}"
    );
    assert!(has_loss(
        &losses,
        SolidEdgeLossCode::ParameterExpressionUnread,
        "0M external link"
    ));
    assert!(has_loss(
        &losses,
        SolidEdgeLossCode::ParameterExpressionUnread,
        "duplicates an earlier 0M"
    ));
}
