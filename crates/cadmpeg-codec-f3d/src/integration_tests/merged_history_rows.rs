// SPDX-License-Identifier: Apache-2.0
//! Validation of a merged archive whose documents do not all release the
//! projection rows of their histories.

use crate::test_support::assembly_fixture::{f3d_without_brep, f3z_archive, XREF_ROLE};
use crate::test_support::body_map_fixture::f3d_with_empty_model_maps;
use crate::test_support::history_stream::DesignScale;
use crate::test_support::native_fixture::{decode_full, f3d_native};

/// The operands that validation binds to the ASM histories again.
const MESSAGES: [&str; 5] = [
    "Fusion Design edge operand has an invalid scope or recipe frame",
    "Fusion Design edge identity operand has an invalid fixed frame",
    "Fusion ASM face boundary has an invalid state, identity, or reference",
    "Fusion Design face operand has an invalid scope or recipe frame",
    "Fusion native namespace does not match the expected arena shape",
];

/// Decode `part` beside a member whose bodies are all consumed: its body maps
/// name none, and its BREP stream holds a history.
fn assert_operands_valid(part: &[u8]) {
    let consumed = f3d_with_empty_model_maps(
        &DesignScale {
            states: 12,
            bodies: 12,
            faces_per_body: 1,
            updates_per_state: 2,
        }
        .history_smbh(),
        &[],
    );
    let root = f3d_without_brep(
        "assembly-design",
        "root.f3d",
        &[("part.f3d", XREF_ROLE), ("consumed.f3d", XREF_ROLE)],
    );
    let archive = f3z_archive(
        "root.f3d",
        &[
            ("root.f3d", &root),
            ("part.f3d", part),
            ("consumed.f3d", &consumed),
        ],
    );
    let decoded = decode_full(&archive);
    let released = f3d_native(decoded.ir())
        .asm_histories
        .iter()
        .map(|history| crate::history::projection_was_finalized(std::slice::from_ref(history)))
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(released.len(), 2, "one member keeps its projection rows");
    let findings = crate::test_support::with_decode_context(|ctx| {
        crate::validate::validate_native(ctx, decoded.ir()).expect("validate the native namespace")
    });
    let invalid = findings
        .iter()
        .filter(|finding| {
            MESSAGES
                .iter()
                .any(|message| finding.message.starts_with(message))
        })
        .collect::<Vec<_>>();
    assert!(invalid.is_empty(), "{invalid:#?}");
}

#[test]
fn edge_operands_are_valid_beside_a_document_that_keeps_its_history_rows() {
    assert_operands_valid(include_bytes!(
        "../../../../corpus/f3d/combine_join_then_fillet.f3d"
    ));
}

#[test]
fn face_operands_are_valid_beside_a_document_that_keeps_its_history_rows() {
    assert_operands_valid(include_bytes!(
        "../../../../corpus/f3d/extrude_from_face_bottom_minus5.f3d"
    ));
    assert_operands_valid(include_bytes!("../../../../corpus/f3d/shell_one_face.f3d"));
}
