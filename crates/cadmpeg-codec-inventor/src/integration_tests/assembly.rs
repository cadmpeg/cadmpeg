// SPDX-License-Identifier: Apache-2.0
//! The assembly's own design records, from the envelope to the checked model.

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::report::loss::{LossKind, LossNote};
use cadmpeg_ir::report::Severity;
use cadmpeg_ir::unknown::part::record_unreadable_kind;
use cadmpeg_test_support::bytes::push_fields;

use crate::design::ASSEMBLY_ROOT_TYPE;
use crate::external_reference::tests::{
    fixture_for_kind, fixture_with_occurrence_patterns, fixture_with_suffix_tail,
};
use crate::feature::WORK_PLANE_TYPE;
use crate::label::FEATURE_LABEL_TYPE;
use crate::loss::InventorLossCode;
use crate::native::ufrx::UfrxRecord;
use crate::sketch::spatial::{WORK_AXIS_TYPE, WORK_POINT_TYPE};
use crate::test_support::base_envelope::{kind, label};
use crate::test_support::reference_list::push_reference_list;
use crate::test_support::test_fixtures::{
    acis_sphere_kernel_stream, assembly_with_design_views, content,
    primary_envelope_fixture_with_amdc_design_version, push_u16, push_u32, push_utf16, with_ufrx,
};
use crate::InventorCodec;

fn push_triples(bytes: &mut Vec<u8>, triples: &[[f64; 3]]) {
    for value in triples.iter().flatten() {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
}

fn work_geometry(ordinal: u32) -> Vec<u8> {
    let mut bytes = content(ordinal);
    for _ in 0..3 {
        push_u32(&mut bytes, 0);
    }
    bytes
}

#[test]
fn an_assembly_datum_names_a_retained_work_geometry_record() {
    let mut plane = work_geometry(2);
    push_u32(&mut plane, 0);
    push_triples(
        &mut plane,
        &[[0.0, 0.0, 1.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
    );
    let mut axis = work_geometry(3);
    push_reference_list(&mut axis, &[]);
    push_triples(&mut axis, &[[0.0; 3], [0.0, 0.0, 2.0]]);
    axis.push(0);
    let mut point = work_geometry(4);
    push_triples(&mut point, &[[1.0, 2.0, 3.0]]);
    for _ in 0..2 {
        push_u16(&mut point, 2);
        push_u16(&mut point, 0x3000);
        push_u32(&mut point, 0);
    }
    let records = [
        (ASSEMBLY_ROOT_TYPE, content(0)),
        (FEATURE_LABEL_TYPE, label(1, &[3, 4, 5], false)),
        (WORK_PLANE_TYPE, plane),
        (WORK_AXIS_TYPE, axis),
        (WORK_POINT_TYPE, point),
    ];
    let bytes = primary_envelope_fixture_with_amdc_design_version(
        &acis_sphere_kernel_stream(21_800),
        &records,
        18,
    );
    let decoded = InventorCodec
        .decode(&mut std::io::Cursor::new(&bytes), &DecodeOptions::default())
        .expect("assembly decode");
    let (ir, _report, fidelity) = decoded.into_parts();
    assert_eq!(ir.design.features.len(), 3);
    assert!(ir
        .design
        .features
        .iter()
        .all(|feature| feature.native_ref.is_some()));

    let arena = DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::service()).expect("context");
    let mut check = cadmpeg_check::validate::validate_neutral_with_source_fidelity(&ir, &fidelity)
        .expect("neutral and source-fidelity validation");
    check.findings.extend(
        InventorCodec
            .validate_native(&ctx, &ir, None)
            .expect("native validation"),
    );
    let errors: Vec<_> = check
        .findings
        .iter()
        .filter(|finding| finding.severity >= Severity::Error)
        .collect();
    assert!(errors.is_empty(), "{errors:?}");
}

const REPRESENTATION_TYPE: &str = "41a2c29dd211cc99a0002aa976d456c9";
const VISIBILITY_OFF_TYPE: &str = "2123c271d21187a9a0002ea976d456c9";

/// The visibility losses of an assembly whose `UFRxDoc` names the active view
/// `Default`.
fn visibility_losses(
    records: &[([u8; 16], Vec<u8>)],
    version: u8,
) -> Vec<(InventorLossCode, usize)> {
    let (ufrx, _) = fixture_for_kind(14, true);
    let bytes = with_ufrx(assembly_with_design_views(records, version), &ufrx);
    let (_, report, _) = InventorCodec
        .decode(&mut std::io::Cursor::new(&bytes), &DecodeOptions::default())
        .expect("assembly decode")
        .into_parts();
    let codes = |code: InventorLossCode| {
        report
            .losses
            .iter()
            .filter(|loss| loss.code == code.kind())
            .count()
    };
    assert_eq!(codes(InventorLossCode::AssemblyComponentExternal), 1);
    [
        InventorLossCode::AssemblyVisibilityUnread,
        InventorLossCode::AssemblyDesignViewUnmatched,
    ]
    .into_iter()
    .map(|code| (code, codes(code)))
    .filter(|(_, count)| *count != 0)
    .collect()
}

fn representation(name: &str) -> ([u8; 16], Vec<u8>) {
    let mut bytes = vec![0; 6];
    push_utf16(&mut bytes, name);
    push_reference_list(&mut bytes, &[0x8000_0002]);
    (kind(REPRESENTATION_TYPE), bytes)
}

fn hidden_occurrence() -> ([u8; 16], Vec<u8>) {
    let mut bytes = vec![0; 6];
    push_reference_list(&mut bytes, &[7]);
    bytes.push(0);
    (kind(VISIBILITY_OFF_TYPE), bytes)
}

#[test]
fn visibility_records_without_one_active_representation_charge_a_loss() {
    let unmatched = [(InventorLossCode::AssemblyDesignViewUnmatched, 1)];
    assert!(visibility_losses(&[representation("Default"), hidden_occurrence()], 18).is_empty());
    assert!(visibility_losses(&[representation("Other")], 18).is_empty());
    assert_eq!(
        visibility_losses(&[representation("Other"), hidden_occurrence()], 18),
        unmatched
    );
    assert_eq!(
        visibility_losses(
            &[
                representation("Default"),
                hidden_occurrence(),
                representation("Default"),
            ],
            18
        ),
        unmatched
    );
}

#[test]
fn a_schema_26_visibility_record_charges_a_loss() {
    let mut record = vec![0; 6];
    for value in [6, 10, 0x8000_0001, 18] {
        push_u32(&mut record, value);
    }
    record.push(0);
    assert_eq!(
        visibility_losses(&[(kind(VISIBILITY_OFF_TYPE), record)], 10),
        [(InventorLossCode::AssemblyVisibilityUnread, 1)]
    );
}

/// The decode of an assembly whose `UFRxDoc` holds `ufrx`, and its native
/// `UFRxDoc` record as the native reader admits it.
fn decode_with_ufrx(ufrx: &[u8]) -> (Vec<LossNote>, UfrxRecord) {
    let bytes = with_ufrx(assembly_with_design_views(&[], 18), ufrx);
    let (ir, report, _) = InventorCodec
        .decode(&mut std::io::Cursor::new(&bytes), &DecodeOptions::default())
        .expect("assembly decode")
        .into_parts();
    let ctx = crate::native::test_ctx();
    let namespace = ir
        .native
        .namespace_any("inventor")
        .expect("Inventor native records");
    let record = UfrxRecord::read(&ctx, namespace).expect("the native record reads back");
    (report.losses, record)
}

fn count(losses: &[LossNote], code: &LossKind) -> usize {
    losses.iter().filter(|loss| loss.code == *code).count()
}

#[test]
fn an_assembly_with_occurrence_patterns_keeps_its_components() {
    let pattern_loss = InventorLossCode::AssemblyOccurrencePatternNative.kind();
    let external = InventorLossCode::AssemblyComponentExternal.kind();
    // One pattern of extents 2 by 1 with one source and one copy, and the same
    // table with extents that do not agree with the copy count.
    let mut agreed = Vec::new();
    push_fields(
        &mut agreed,
        "u32:1 u32:1 u32:2 u32:1 u32:1 u32:7 u32:1 u32:1 u32:1 u32:0 u32:8",
    );
    let mut disagreed = agreed.clone();
    disagreed[8..12].copy_from_slice(&9_u32.to_le_bytes());
    for (patterns, suffix_len, losses_stated) in
        [(vec![0; 4], 81, 0), (agreed, 121, 1), (disagreed, 121, 1)]
    {
        let (losses, record) = decode_with_ufrx(&fixture_with_occurrence_patterns(&patterns));
        assert_eq!(count(&losses, &pattern_loss), losses_stated);
        assert_eq!(count(&losses, &external), 1);
        assert_eq!(count(&losses, &record_unreadable_kind()), 0);
        let UfrxRecord::ParsedPrefix(prefix) = record else {
            panic!("the UFRxDoc stream is read: {record:?}");
        };
        assert_eq!(prefix.external_references.len(), 1);
        assert_eq!(prefix.occurrences.len(), 1);
        assert_eq!(prefix.occurrences[0].occurrence_id, 7);
        let state = cadmpeg_core::serde_erase::json::to_value(&prefix.model_states[0])
            .expect("a native record");
        assert_eq!(state["suffix_len"], suffix_len);
        let retained = prefix.model_states[0].occurrence_patterns();
        assert_eq!(retained.len(), losses_stated);
        for pattern in retained {
            assert_eq!(pattern.sources[0].occurrence_id, 7);
            assert_eq!(pattern.sources[0].copies[0].occurrence_id, 8);
        }
    }

    // Section-version entry 2 of 16 stores no table; its suffix bytes at the
    // place of the count are not zero.
    let (ufrx, _) = fixture_for_kind(15, true);
    let (losses, _) = decode_with_ufrx(&ufrx);
    assert_eq!(count(&losses, &pattern_loss), 0);
    assert_eq!(count(&losses, &external), 1);
}

#[test]
fn an_occurrence_pattern_count_past_the_stream_leaves_it_unread() {
    let max = u32::MAX.to_le_bytes();
    let pattern = |source_count: [u8; 4]| {
        let mut bytes = Vec::new();
        push_fields(&mut bytes, "u32:1 u32:1 u32:2 u32:1");
        bytes.extend_from_slice(&source_count);
        bytes
    };
    let source = |copy_count: u32| {
        let mut bytes = pattern(1_u32.to_le_bytes());
        push_u32(&mut bytes, 7);
        push_u32(&mut bytes, copy_count);
        bytes
    };
    // 0x1000_0000 copies of 16 bytes are 2^32 bytes.
    for patterns in [
        [max.as_slice(), &[0; 4]].concat(),
        pattern(max),
        source(u32::MAX),
        source(0x1000_0000),
        source(0x1000_0001),
    ] {
        let (losses, record) = decode_with_ufrx(&fixture_with_occurrence_patterns(&patterns));
        assert!(matches!(record, UfrxRecord::Malformed { .. }), "{record:?}");
        assert_eq!(count(&losses, &record_unreadable_kind()), 1);
        assert_eq!(
            count(
                &losses,
                &InventorLossCode::AssemblyOccurrencePatternNative.kind()
            ),
            0
        );
    }
}

#[test]
fn an_occurrence_pattern_count_without_a_table_keeps_the_components() {
    let assumed = InventorLossCode::AssemblyOccurrencePatternCountAssumed.kind();
    let native = InventorLossCode::AssemblyOccurrencePatternNative.kind();
    // The suffix has 81 bytes, as it has without patterns. With a tail of
    // zeros, a count of 1 or 2 also frames patterns without sources.
    for tail in [[0x5a; 67], [0; 67]] {
        for (stored, charged) in [(0, 0), (1, 1), (2, 1), (0x1000_0000, 1), (u32::MAX, 1)] {
            let stream = fixture_with_suffix_tail(&u32::to_le_bytes(stored), &tail);
            let (losses, record) = decode_with_ufrx(&stream);
            assert_eq!(count(&losses, &assumed), charged, "{stored}");
            assert_eq!(count(&losses, &native), 0);
            assert_eq!(count(&losses, &record_unreadable_kind()), 0);
            let UfrxRecord::ParsedPrefix(prefix) = record else {
                panic!("the UFRxDoc stream is read: {record:?}");
            };
            assert_eq!(prefix.occurrences.len(), 1);
            assert_eq!(prefix.occurrences[0].occurrence_id, 7);
            assert!(prefix.model_states[0].occurrence_patterns().is_empty());
        }
    }
}
