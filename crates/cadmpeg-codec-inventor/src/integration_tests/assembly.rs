// SPDX-License-Identifier: Apache-2.0
//! The assembly's own design records, from the envelope to the checked model.

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::report::loss::{LossKind, LossNote};
use cadmpeg_ir::report::Severity;
use cadmpeg_ir::unknown::part::record_unreadable_kind;
use cadmpeg_test_support::bytes::push_fields;

use crate::assembly::OCCURRENCE_TYPE;
use crate::design::ASSEMBLY_ROOT_TYPE;
use crate::external_reference::tests::{
    fixture_for_kind, fixture_with_occurrence_patterns, fixture_with_pattern_states,
    fixture_with_suffix_tail, stream_of_a_family_member, stream_with_a_placed_family_member,
    stream_with_more_occurrences_without_a_table, stream_without_references, StoredReference,
};
use crate::feature::WORK_PLANE_TYPE;
use crate::loss::InventorLossCode;
use crate::native::ufrx::{UfrxOccurrenceRecord, UfrxRecord};
use crate::pmdc::class_offsets::FEATURE_LABEL_TYPE;
use crate::pmdc::class_offsets::WORK_AXIS_TYPE;
use crate::sketch::spatial::WORK_POINT_TYPE;
use crate::test_support::base_envelope::{kind, label};
use crate::test_support::native_findings;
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

#[test]
fn an_extended_lod_table_keeps_the_components_of_the_assembly() {
    let losses = |header_section_version| {
        let ufrx = crate::external_reference::tests::fixture_with_extended_lod_table(
            header_section_version,
        );
        let bytes = with_ufrx(assembly_with_design_views(&[], 18), &ufrx);
        let (_, report, _) = InventorCodec
            .decode(&mut std::io::Cursor::new(&bytes), &DecodeOptions::default())
            .expect("assembly decode")
            .into_parts();
        report.losses
    };
    for header_section_version in [15, 16] {
        let losses = losses(header_section_version);
        for code in [
            InventorLossCode::AssemblyComponentExternal,
            InventorLossCode::AssemblyLodTableUnattributed,
        ] {
            let count = losses
                .iter()
                .filter(|loss| loss.code == code.kind())
                .count();
            assert_eq!(count, 1, "{header_section_version} {code:?}");
        }
    }
    assert_eq!(losses(15), losses(16));
}

#[test]
fn a_level_of_detail_table_whose_form_the_count_does_not_settle_is_charged() {
    use crate::external_reference::tests as fixtures;
    for (ufrx, assumed, extended) in [
        (fixtures::stream_of_both_lod_table_forms(), 1, 0),
        (fixtures::with_short_lod_table(0x0100, 1, 0, 0), 0, 1),
        (fixtures::with_short_lod_table(0x0100, 1, 0, 1), 0, 0),
        (fixtures::with_short_lod_table(0x0100, 2, 0, 0), 1, 0),
        (fixtures::with_short_lod_table(0, 1, 0, 0), 0, 0),
        (fixtures::fixture_with_extended_lod_table(15), 0, 1),
        (fixtures::extended_lod_table_with_count(15, 4), 1, 1),
    ] {
        let bytes = with_ufrx(assembly_with_design_views(&[], 18), &ufrx);
        let (_, report, _) = InventorCodec
            .decode(&mut std::io::Cursor::new(&bytes), &DecodeOptions::default())
            .expect("assembly decode")
            .into_parts();
        let count = |code: InventorLossCode| {
            let losses = report.losses.iter();
            losses.filter(|loss| loss.code == code.kind()).count()
        };
        assert_eq!(
            count(InventorLossCode::AssemblyLodTableFormAssumed),
            assumed
        );
        assert_eq!(
            count(InventorLossCode::AssemblyLodTableUnattributed),
            extended
        );
    }
}

#[test]
fn an_own_entry_with_a_document_identifier_keeps_the_entries_after_it() {
    let ufrx = crate::external_reference::tests::fixture_with_document_entry();
    let bytes = with_ufrx(assembly_with_design_views(&[], 18), &ufrx);
    let (ir, report, _) = InventorCodec
        .decode(&mut std::io::Cursor::new(&bytes), &DecodeOptions::default())
        .expect("assembly decode")
        .into_parts();
    let unread = InventorLossCode::AssemblyOccurrenceRecordUnread.kind();
    assert!(report.losses.iter().all(|loss| loss.code != unread));
    let entries = ir
        .native
        .namespace_any("inventor")
        .expect("native carrier")
        .arena_as::<crate::native::ufrx::UfrxOccurrenceRecord>("ufrx_occurrences")
        .expect("occurrence arena");
    let ids: Vec<_> = entries.iter().map(|entry| entry.occurrence_id).collect();
    assert_eq!(ids, [8, 7]);
}

#[test]
fn a_stopped_occurrence_table_explains_as_many_missing_occurrences_as_it_leaves_unread() {
    // The table has one entry for the first reference and none for the second.
    // Its read ends before that entry unless the last record reads.
    use crate::external_reference::tests::LastRecord::{Reads, Unknown};
    for (declared, second, last, disagreeing) in [
        (1, None, Reads, &[][..]),
        (2, None, Reads, &[0]),
        (0, None, Reads, &[0]),
        (1, None, Unknown, &[]),
        (0, Some(1), Unknown, &[]),
        (2, None, Unknown, &[0]),
        (1, Some(1), Unknown, &[0, 1]),
        (1, Some(1), Reads, &[1]),
    ] {
        let stops = last != Reads;
        let ufrx = crate::external_reference::tests::fixture_with_declared_occurrences(
            declared, second, last,
        );
        let bytes = with_ufrx(assembly_with_design_views(&[], 18), &ufrx);
        let (ir, report, _) = InventorCodec
            .decode(&mut std::io::Cursor::new(&bytes), &DecodeOptions::default())
            .expect("assembly decode")
            .into_parts();
        let unread = InventorLossCode::AssemblyOccurrenceRecordUnread.kind();
        let charged = report.losses.iter().any(|loss| loss.code == unread);
        assert_eq!(charged, stops);

        let arena = DecodeArena::new();
        let (ctx, _) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::service())
            .expect("context");
        let findings = InventorCodec
            .validate_native(&ctx, &ir, None)
            .expect("native validation");
        // The fixture stores no typed assembly occurrence.
        let mut expected = Vec::new();
        if !stops {
            expected.push((
                "Inventor UFRxDoc occurrence does not resolve to its file and assembly records"
                    .to_owned(),
                Some("inventor:ufrx:occurrence#1".to_owned()),
            ));
        }
        expected.extend(disagreeing.iter().map(|ordinal| {
            (
                "Inventor external-reference occurrence count does not match its typed records"
                    .to_owned(),
                Some(format!("inventor:ufrx:external-reference#{ordinal}")),
            )
        }));
        let sum = declared + second.unwrap_or_default();
        if sum != 0 {
            expected.push((
                format!(
                    "Inventor external references declare {sum} occurrences, but the typed assembly table contains 0"
                ),
                None,
            ));
        }
        let found = findings
            .iter()
            .map(|finding| {
                let entity = finding.entity.as_deref().map(str::to_owned);
                (finding.message.clone(), entity)
            })
            .collect::<Vec<_>>();
        assert_eq!(found, expected, "{declared} {second:?} {last:?}");
    }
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
    // The occurrence table has the source 7 and not the copy 8.
    for (patterns, suffix_len, losses_stated) in [
        (vec![0; 4], 81, vec![]),
        (agreed, 121, vec![("native", 1), ("id", 1)]),
        (disagreed, 121, vec![("native", 1), ("id", 1), ("grid", 1)]),
    ] {
        let (losses, record) = decode_with_ufrx(&fixture_with_occurrence_patterns(&patterns));
        assert_eq!(pattern_losses(&losses), losses_stated);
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
        assert_eq!(retained.is_empty(), losses_stated.is_empty());
        for pattern in retained {
            assert_eq!(pattern.sources[0].occurrence_id, 7);
            assert_eq!(pattern.sources[0].copies[0].occurrence_id, 8);
        }
    }

    // Section-version entry 2 of 16 stores no table; its suffix bytes at the
    // place of the count are not zero.
    let (ufrx, _) = fixture_for_kind(15, true);
    let (losses, _) = decode_with_ufrx(&ufrx);
    assert_eq!(pattern_losses(&losses), []);
    assert_eq!(count(&losses, &external), 1);
}

/// The occurrence-pattern losses, each as a word of its code and the number
/// that its message states first. The loss for the assumed layout is not one
/// of them.
fn pattern_losses(losses: &[LossNote]) -> Vec<(&'static str, usize)> {
    [
        ("native", InventorLossCode::AssemblyOccurrencePatternNative),
        (
            "count",
            InventorLossCode::AssemblyOccurrencePatternCountAssumed,
        ),
        ("id", InventorLossCode::AssemblyOccurrencePatternIdUnlinked),
        (
            "grid",
            InventorLossCode::AssemblyOccurrencePatternGridUnmatched,
        ),
        (
            "prototype",
            InventorLossCode::AssemblyOccurrencePatternPrototypeMismatch,
        ),
        (
            "state",
            InventorLossCode::AssemblyOccurrencePatternStateUnattributed,
        ),
    ]
    .into_iter()
    .flat_map(|(name, code)| {
        let code = code.kind();
        losses
            .iter()
            .filter(move |loss| loss.code == code)
            .map(move |loss| {
                let number = loss.message.split(' ').find_map(|word| word.parse().ok());
                (name, number.expect("the message states a number"))
            })
    })
    .collect()
}

/// An occurrence-pattern table. Each pattern is its two extents and its
/// sources; the source `7:8@1,0` has the copy 8 at grid position (1, 0).
/// A copy stores the state word 1, or the one after `/`.
fn pattern_table(patterns: &[([u32; 2], &[&str])]) -> Vec<u8> {
    let length = |count: usize| u32::try_from(count).expect("a short table");
    let number = |text: &str| text.parse::<u32>().expect("a number");
    let mut bytes = Vec::new();
    push_u32(&mut bytes, length(patterns.len()));
    for (extents, sources) in patterns {
        for value in [1, extents[0], extents[1], length(sources.len())] {
            push_u32(&mut bytes, value);
        }
        for source in *sources {
            let (id, copies) = source.split_once(':').expect("a source");
            let copies = copies.split_whitespace().collect::<Vec<_>>();
            push_u32(&mut bytes, number(id));
            push_u32(&mut bytes, length(copies.len()));
            for copy in copies {
                let (copy, state) = copy.split_once('/').unwrap_or((copy, "1"));
                let (id, position) = copy.split_once('@').expect("a copy");
                let (row, column) = position.split_once(',').expect("a position");
                for value in [state, row, column, id] {
                    push_u32(&mut bytes, number(value));
                }
            }
        }
    }
    bytes
}

#[test]
fn a_pattern_that_disagrees_with_the_occurrence_table_or_its_grid_is_charged() {
    // Section-version entry 2 of these streams is 18.
    let version_assumed = InventorLossCode::AssemblyOccurrencePatternVersionAssumed.kind();
    let one = |extents, sources: &[&str]| vec![pattern_table(&[(extents, sources)])];
    let none = pattern_table(&[]);
    let native = |count, others: &[(&'static str, usize)]| [&[("native", count)], others].concat();
    // The occurrence table has 7, 8 and 9.
    let cases = [
        ("no pattern", vec![none.clone()], vec![]),
        (
            "each id is read",
            one([3, 1], &["7:8@1,0 9@2,0"]),
            native(1, &[]),
        ),
        (
            "copies in the other order",
            one([1, 3], &["7:9@0,2 8@0,1"]),
            native(1, &[]),
        ),
        (
            "a source without copies",
            one([1, 1], &["7:"]),
            native(1, &[]),
        ),
        ("two sources", one([1, 1], &["7:", "8:"]), native(1, &[])),
        (
            "a source is not read",
            one([2, 1], &["99:8@1,0"]),
            native(1, &[("id", 1)]),
        ),
        (
            "a copy is not read",
            one([2, 1], &["7:99@1,0"]),
            native(1, &[("id", 1)]),
        ),
        (
            "no id is read",
            one([2, 1], &["98:99@1,0"]),
            native(1, &[("id", 2)]),
        ),
        (
            "an id that is not read, twice",
            one([3, 1], &["7:99@1,0 99@2,0"]),
            native(1, &[("id", 1), ("grid", 1)]),
        ),
        (
            "a copy twice",
            one([3, 1], &["7:8@1,0 8@2,0"]),
            native(1, &[("grid", 1)]),
        ),
        (
            "its own source",
            one([2, 1], &["7:7@1,0"]),
            native(1, &[("grid", 1)]),
        ),
        (
            "a source twice",
            one([1, 1], &["7:", "7:"]),
            native(1, &[("grid", 1)]),
        ),
        (
            "a copy of one pattern is the source of the next",
            vec![pattern_table(&[
                ([2, 1], &["7:8@1,0"]),
                ([2, 1], &["8:9@1,0"]),
            ])],
            native(2, &[]),
        ),
        (
            "the same pattern in two model states",
            [one([2, 1], &["7:8@1,0"]), one([2, 1], &["7:8@1,0"])].concat(),
            native(2, &[]),
        ),
        (
            "an id that only the pattern of another model state names",
            [one([2, 1], &["7:99@1,0"]), one([2, 1], &["99:8@1,0"])].concat(),
            native(2, &[("id", 1)]),
        ),
        (
            "ids of the second model state only",
            [vec![none], one([2, 1], &["98:99@1,0"])].concat(),
            native(1, &[("id", 2)]),
        ),
        (
            "a copy is missing",
            one([3, 1], &["7:8@1,0"]),
            native(1, &[("grid", 1)]),
        ),
        (
            "two copies at one position",
            one([2, 1], &["7:8@1,0 9@1,0"]),
            native(1, &[("grid", 1)]),
        ),
        ("no source", one([2, 1], &[]), native(1, &[("grid", 1)])),
        (
            "no positions",
            one([0, 1], &["7:"]),
            native(1, &[("grid", 1)]),
        ),
        (
            "past the first extent",
            one([2, 1], &["7:8@2,0"]),
            native(1, &[("grid", 1)]),
        ),
        (
            "past the second extent",
            one([2, 1], &["7:8@1,1"]),
            native(1, &[("grid", 1)]),
        ),
        (
            "at the position of the source",
            one([2, 1], &["7:8@0,0"]),
            native(1, &[("grid", 1)]),
        ),
        (
            "extents whose product passes 32 bits",
            one([0x8000_0001, 2], &["7:8@1,0"]),
            native(1, &[("grid", 1)]),
        ),
        (
            "state words other than 1",
            one([4, 1], &["7:8@1,0/0 9@2,0/2 99@3,0"]),
            native(1, &[("id", 1), ("state", 2)]),
        ),
    ];
    for (case, tables, expected) in cases {
        let (losses, record) =
            decode_with_ufrx(&fixture_with_pattern_states(&tables, [7, 8, 9], [7; 3]));
        assert_eq!(pattern_losses(&losses), expected, "{case}");
        assert_eq!(count(&losses, &record_unreadable_kind()), 0, "{case}");
        assert_eq!(
            count(&losses, &version_assumed),
            expected.len().min(1),
            "{case}"
        );
        let UfrxRecord::ParsedPrefix(prefix) = record else {
            panic!("{case}: the UFRxDoc stream is read: {record:?}");
        };
        assert_eq!(prefix.occurrences.len(), 3, "{case}");
        assert_eq!(prefix.model_states.len(), tables.len(), "{case}");
    }
}

#[test]
fn a_pattern_whose_occurrences_have_other_prototypes_is_charged() {
    let table = pattern_table(&[([2, 1], &["7:8@1,0"]), ([2, 1], &["9:99@1,0"])]);
    // The external references are 7 and 8. An occurrence that names the
    // reference 1 does not resolve, which has its own loss.
    for (references, unlike) in [
        ([7, 7, 7], 0),
        ([8, 8, 7], 0),
        ([7, 8, 7], 1),
        ([8, 7, 1], 1),
        ([1, 7, 7], 0),
        ([7, 1, 7], 0),
        ([1, 1, 1], 0),
    ] {
        let stream =
            fixture_with_pattern_states(std::slice::from_ref(&table), [7, 8, 9], references);
        let (losses, _) = decode_with_ufrx(&stream);
        let mut expected = vec![("native", 2), ("id", 1)];
        expected.extend((unlike != 0).then_some(("prototype", unlike)));
        assert_eq!(pattern_losses(&losses), expected, "{references:?}");
    }

    // The source is the entry for the document itself, and the occurrence
    // table does not have the copy 99.
    let table = pattern_table(&[([2, 1], &["7:99@1,0"])]);
    let stream = stream_without_references(&table, &[0x5a; 67], "References", [7, 42]);
    let (losses, _) = decode_with_ufrx(&stream);
    let version_assumed = InventorLossCode::AssemblyOccurrencePatternVersionAssumed.kind();
    assert_eq!(count(&losses, &version_assumed), 0);
    assert_eq!(pattern_losses(&losses), [("native", 1), ("id", 2)]);
}

#[test]
fn a_family_member_keeps_its_name_in_the_record_of_the_factory() {
    // The pattern names 11 and 13, then the factory record 12 and 13.
    let stopped = InventorLossCode::AssemblyOccurrenceRecordUnread.kind();
    for (pattern, expected) in [
        ("11:13@1,0", vec![("native", 1)]),
        ("12:13@1,0", vec![("native", 1), ("id", 1)]),
    ] {
        let table = pattern_table(&[([2, 1], &[pattern])]);
        let whole = stream_of_a_family_member(&table);
        let mut damaged = whole.clone();
        let name = "bracket-02"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect::<Vec<_>>();
        let at = whole
            .windows(name.len())
            .position(|window| window == name)
            .expect("the member name");
        damaged[at] = 1;
        for (stream, names, stops) in [
            (&whole, vec![None, None, Some("bracket-02")], 0),
            (&damaged, vec![None, None], 1),
        ] {
            let (losses, record) = decode_with_ufrx(stream);
            assert_eq!(pattern_losses(&losses), expected);
            assert_eq!(count(&losses, &stopped), stops);
            let UfrxRecord::ParsedPrefix(prefix) = record else {
                panic!("the UFRxDoc stream is read: {record:?}");
            };
            let stored = prefix.occurrences.iter();
            assert_eq!(
                stored
                    .map(UfrxOccurrenceRecord::document_name)
                    .collect::<Vec<_>>(),
                names
            );
        }
    }
}

/// An `AmDc` occurrence without a state.
fn occurrence_record(occurrence_id: u32) -> ([u8; 16], Vec<u8>) {
    let mut payload = Vec::new();
    push_fields(
        &mut payload,
        "u32:0 u16:30 u32:0 u32:512 u32:2147483651 u32:9 ff*8 u32:805306370 u32:0 u32:1 \
         u32:805306370 u32:0",
    );
    push_fields(&mut payload, "u32:2147483650 u16:512");
    push_u32(&mut payload, occurrence_id);
    push_fields(&mut payload, "u32:3 u16:68 u16:67 u16:120 u16:1");
    (OCCURRENCE_TYPE, payload)
}

/// An assembly with the occurrences 11 of the reference 1 and 13 of the
/// reference 5, both with an `AmDc` record, and the external references
/// `references`.
fn assembly_with_family(references: &[StoredReference]) -> Vec<u8> {
    with_ufrx(
        primary_envelope_fixture_with_amdc_design_version(
            &acis_sphere_kernel_stream(21_800),
            &[occurrence_record(11), occurrence_record(13)],
            18,
        ),
        &stream_with_a_placed_family_member(references),
    )
}

/// The reference `id` with its occurrence count and its flags. A member names
/// the reference `member_value` as its factory.
fn stored_reference(
    id: u32,
    occurrences: u32,
    flags: u32,
    member_value: Option<u32>,
) -> StoredReference {
    StoredReference {
        id,
        occurrences,
        flags,
        member_value,
    }
}

#[test]
fn a_family_member_counts_for_the_one_factory_that_it_names() {
    const COUNT: &str =
        "Inventor external-reference occurrence count does not match its typed records";
    let sum = |declared: u32| {
        format!("Inventor external references declare {declared} occurrences, but the typed assembly table contains 2")
    };
    let plain = |count, flags| stored_reference(1, count, flags, None);
    let member = |count, factory| stored_reference(5, count, 0x21, Some(factory));
    let factory = |count, flags| stored_reference(6, count, flags, None);
    let unlinked = InventorLossCode::AssemblyFamilyMemberUnlinked.kind();
    for (case, references, unlinked_stated, expected) in [
        (
            "the factory counts its member",
            vec![plain(1, 1), member(1, 6), factory(1, 0x10)],
            None,
            vec![],
        ),
        (
            "the factory counts too few",
            vec![plain(1, 1), member(1, 6), factory(0, 0x10)],
            None,
            vec![COUNT.to_owned()],
        ),
        (
            "the factory counts too many",
            vec![plain(1, 1), member(1, 6), factory(2, 0x10)],
            None,
            vec![COUNT.to_owned(), sum(3)],
        ),
        (
            "the member names no reference",
            vec![plain(1, 1), member(1, 99), factory(0, 0x10)],
            Some(2),
            vec![],
        ),
        (
            "the member names itself",
            vec![plain(1, 1), member(2, 5), factory(0, 0x10)],
            Some(2),
            vec![COUNT.to_owned(), sum(3)],
        ),
        (
            "the member names another member",
            vec![
                plain(1, 1),
                member(1, 6),
                stored_reference(6, 1, 0x20, Some(99)),
            ],
            Some(2),
            vec![COUNT.to_owned(), sum(3)],
        ),
        (
            "two references have the id that the member names",
            vec![
                plain(1, 1),
                member(1, 6),
                factory(0, 0x10),
                factory(0, 0x10),
            ],
            Some(3),
            vec!["Inventor native data repeats a external reference id".to_owned()],
        ),
        (
            "the member names a reference without the factory flag",
            vec![plain(2, 1), member(1, 1)],
            Some(1),
            vec![],
        ),
        (
            "no member names the reference with the factory flag",
            vec![plain(1, 0x11), member(1, 6), factory(1, 0x10)],
            Some(1),
            vec![],
        ),
    ] {
        let bytes = assembly_with_family(&references);
        let (ir, report, _) = InventorCodec
            .decode(&mut std::io::Cursor::new(&bytes), &DecodeOptions::default())
            .expect("assembly decode")
            .into_parts();
        let stated = report.losses.iter().filter(|loss| loss.code == unlinked);
        assert_eq!(
            stated.map(|loss| loss.count).collect::<Vec<_>>(),
            unlinked_stated.map(Some).into_iter().collect::<Vec<_>>(),
            "{case}"
        );
        let found = native_findings(&bytes, &ir)
            .into_iter()
            .map(|finding| finding.message)
            .collect::<Vec<_>>();
        assert_eq!(found, expected, "{case}");
    }
}

#[test]
fn a_family_member_is_read_with_its_row_and_the_id_of_its_factory() {
    let bytes = assembly_with_family(&[
        stored_reference(1, 1, 1, None),
        stored_reference(5, 1, 0x21, Some(6)),
        stored_reference(6, 1, 0x10, None),
    ]);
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
    let stored = record
        .external_references()
        .iter()
        .map(|reference| {
            let value = cadmpeg_core::serde_erase::json::to_value(reference)
                .expect("a native external reference");
            [
                "reference_id",
                "occurrence_count",
                "flags",
                "member_row",
                "member_value",
            ]
            .map(|field| {
                value
                    .get(field)
                    .map(ToString::to_string)
                    .unwrap_or_default()
            })
        })
        .collect::<Vec<_>>();
    assert_eq!(
        stored,
        [
            ["1", "1", "1", "", ""],
            ["5", "1", "33", "\"bracket-02\"", "6"],
            ["6", "1", "16", "", ""],
        ]
    );
    assert_eq!(native_findings(&bytes, &ir), []);
    let mut losses = report
        .losses
        .iter()
        .map(|loss| (loss.code.to_string(), loss.count))
        .collect::<Vec<_>>();
    losses.sort();
    // The two records that give no component are the occurrences 11 and 13, which have no
    // placement.
    let expected = [
        ("decode/record.undecoded", None),
        ("decode/record.undecoded", None),
        ("inventor/assembly.component-external", Some(3)),
        ("inventor/rse.auxiliary-section-untyped", None),
        ("inventor/rse.segment-pair-untyped", None),
    ];
    assert_eq!(
        losses,
        expected.map(|(code, count)| (code.to_owned(), count))
    );
}

#[test]
fn an_assembly_record_of_a_document_or_without_a_reference_charges_a_loss() {
    let member = stream_of_a_family_member(&[0; 4]);
    let own_entry = crate::external_reference::tests::fixture_with_document_entry();
    let unnamed = stream_without_references(&[0; 4], &[0x5a; 67], "References", [7, 42]);
    for (ufrx, recorded, conflicts, unreferenced) in [
        (&member, vec![11, 13], 0, 0),
        (&member, vec![11, 12, 13], 1, 0),
        (&own_entry, vec![7], 0, 0),
        (&own_entry, vec![7, 8], 1, 1),
        (&unnamed, vec![9], 0, 0),
        (&unnamed, vec![7], 0, 1),
    ] {
        let records = recorded
            .iter()
            .map(|id| occurrence_record(*id))
            .collect::<Vec<_>>();
        let bytes = with_ufrx(
            primary_envelope_fixture_with_amdc_design_version(
                &acis_sphere_kernel_stream(21_800),
                &records,
                18,
            ),
            ufrx,
        );
        let (ir, report, _) = InventorCodec
            .decode(&mut std::io::Cursor::new(&bytes), &DecodeOptions::default())
            .expect("assembly decode")
            .into_parts();
        let stored = ir
            .native
            .namespace_any("inventor")
            .expect("native carrier")
            .arena_as::<crate::native::AssemblyOccurrenceRecord>("assembly_occurrences")
            .expect("occurrence arena");
        assert_eq!(stored.len(), recorded.len(), "{recorded:?}");
        let charged = |code: InventorLossCode| count(&report.losses, &code.kind());
        assert_eq!(
            (
                charged(InventorLossCode::AssemblyOccurrenceKindConflict),
                charged(InventorLossCode::AssemblyOccurrenceWithoutReference),
            ),
            (conflicts, unreferenced),
            "{recorded:?}"
        );
    }
}

#[test]
fn an_id_that_the_occurrence_table_has_twice_is_charged_as_unlinked() {
    let table = pattern_table(&[([2, 1], &["7:8@1,0"])]);
    for references in [[7, 7, 7], [7, 7, 8], [7, 8, 8]] {
        let stream =
            fixture_with_pattern_states(std::slice::from_ref(&table), [7, 8, 8], references);
        let (losses, _) = decode_with_ufrx(&stream);
        assert_eq!(pattern_losses(&losses), [("native", 1), ("id", 1)]);
    }
}

#[test]
fn a_pattern_table_with_fewer_occurrences_than_the_other_reading_is_not_kept() {
    let (losses, record) = decode_with_ufrx(&stream_with_more_occurrences_without_a_table());
    assert_eq!(pattern_losses(&losses), [("count", 1)]);
    let UfrxRecord::ParsedPrefix(prefix) = record else {
        panic!("the UFRxDoc stream is read: {record:?}");
    };
    assert_eq!(prefix.occurrences.len(), 2);
}

#[test]
fn a_model_state_that_is_not_admitted_charges_no_pattern_loss() {
    let table = pattern_table(&[([3, 1], &["99:7@1,0/2"])]);
    let mut stream = fixture_with_pattern_states(&[table], [7, 8, 9], [7; 3]);
    let name = "Master"
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect::<Vec<_>>();
    let at = stream
        .windows(name.len())
        .rposition(|window| window == name)
        .expect("the name of the model state");
    for unit in stream[at..at + name.len()].chunks_exact_mut(2) {
        unit.copy_from_slice(&u16::to_le_bytes(0x20));
    }
    let (losses, record) = decode_with_ufrx(&stream);
    assert_eq!(pattern_losses(&losses), []);
    let UfrxRecord::ParsedPrefix(prefix) = record else {
        panic!("the UFRxDoc stream is read: {record:?}");
    };
    assert!(prefix.model_states.is_empty());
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
