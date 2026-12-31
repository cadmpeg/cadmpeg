// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::expect_used, clippy::panic, clippy::unwrap_used)]

use super::*;
use crate::brep::attributes::{attribute_next, attribute_owner};
use crate::brep::carriers::StreamCarriers;
use crate::brep::incremental::{materialize_slot_changes, AsmSlotChange};
use crate::history::{
    archived_active_record_count, dense_record_archive, frame_history_chain, frame_state_records,
    inserted_record_count, snapshot_revision_ids, ChainFraming, DeltaStateView, EntityChange,
    StateRecordView,
};
use crate::kernel_header::{KernelFamily, RefWidth};
use crate::nurbs::toks::{ReferenceReach as TokenReferenceReach, SubtypeTable};
use crate::sab::{
    AttributeBase, Boundary, Extent, Record, RecordScan, RecordScanner, RecordSink, ScanToken,
    Token,
};
use crate::stream_error::StreamFailure;
use crate::test_support::carrier::{
    put_double, put_fields, put_header, put_int, put_name, put_plain, put_state, INT, REF,
};
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

fn put_history_header(out: &mut Vec<u8>, width: RefWidth) {
    let start = out.len();
    put_header(out, width);
    let flags_offset = match width {
        RefWidth::Four => start + 27,
        RefWidth::Eight => start + 39,
    };
    out[flags_offset] |= 1;
}

fn put_raw_ident(out: &mut Vec<u8>, tag: u8, text: &str) {
    out.push(tag);
    out.push(u8::try_from(text.len()).unwrap());
    out.extend_from_slice(text.as_bytes());
}

fn put_str_short(out: &mut Vec<u8>, text: &str) {
    out.push(0x07);
    out.push(u8::try_from(text.len()).unwrap());
    out.extend_from_slice(text.as_bytes());
}

fn put_end_data(out: &mut Vec<u8>) {
    put_name(out, KernelFamily::Asm.end_record());
    out.push(0x11);
}

fn put_history_preamble(out: &mut Vec<u8>) {
    put_name(out, "Begin-of-ASM-History-Data");
    out.push(0x11);
}

fn with_ctx<T>(bytes: &[u8], f: impl FnOnce(&DecodeContext<'_>) -> T) -> T {
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::service())
        .expect("fixture fits service policy");
    f(&ctx)
}

fn with_deep_ctx<T>(bytes: &[u8], max_depth: u64, f: impl FnOnce(&DecodeContext<'_>) -> T) -> T {
    let arena = DecodeArena::new();
    let mut policy = DecodePolicy::service();
    policy.limits.max_recursion_depth = max_depth;
    let (ctx, _) =
        DecodeContext::from_root_bytes(bytes, &arena, &policy).expect("fixture fits policy");
    f(&ctx)
}

fn build_archive(bytes: &[u8], width: RefWidth, key: u64) -> RawSabArchive {
    with_ctx(bytes, |ctx| {
        RawSabArchive::build(ctx, ArchiveKey::new(key), bytes, width)
            .expect("no operation error")
            .built()
            .expect("archive builds")
    })
}

// T1: rev 300 (slot 12) -> rev 301 (slot 17), conflict/duplicate/gap/out-of-range
// insert-only slots, malformed rev 100_000_000 symbolic O(1) RAM, unmapped nonneg
// ref rejection, and `slots_keyed_earlier` O(B) parity.
#[test]
fn t1_revision_to_slot_remap_and_unmapped_ref_rejection() {
    let width = RefWidth::Eight;
    let mut bytes = Vec::new();
    put_history_header(&mut bytes, width);
    // 300 active records: 0..300
    put_plain(&mut bytes, width, "asmheader", &[]);
    for slot in 1..300_i64 {
        put_plain(&mut bytes, width, "point", &[(REF, -1), (INT, slot)]);
    }
    put_history_preamble(&mut bytes);
    // State 0 (head): Update { old: 300, new: 12 } and Update { old: 301, new: 17 }.
    put_state(&mut bytes, width, (2, -1, -1, 0), &[(300, 12), (301, 17)]);
    // Snapshot rev 300 (slot 12): references rev 301 (slot 17) and negative -2.
    put_plain(
        &mut bytes,
        width,
        "edge",
        &[(REF, -1), (REF, 301), (REF, -2)],
    );
    // Snapshot rev 301 (slot 17): references rev 12 (active slot 12).
    put_plain(&mut bytes, width, "vertex", &[(REF, -1), (REF, 12)]);

    let archive = build_archive(&bytes, width, 1);
    assert_eq!(archive.active_count(), 300);
    assert_eq!(archive.revision_count(), 302);
    assert_eq!(archive.archived_ids(), 300..302);

    let key_300 = archive.record_key(300).unwrap();
    let key_301 = archive.record_key(301).unwrap();
    assert_eq!(archive.slot_of(key_300).unwrap().get(), 12);
    assert_eq!(archive.slot_of(key_301).unwrap().get(), 17);
    assert_eq!(
        archive
            .nonneg_refs(key_300)
            .iter()
            .map(|s| s.get())
            .collect::<Vec<_>>(),
        vec![17]
    );
    assert_eq!(
        archive.chunk(key_300, 1).unwrap(),
        Some(ChunkSummary::Ref(ChunkRef::Resolved(
            archive.slot_of(key_301).unwrap()
        )))
    );
    assert_eq!(
        archive.chunk(key_300, 2).unwrap(),
        Some(ChunkSummary::Ref(ChunkRef::Negative(-2)))
    );

    // Materialize rev 300 and verify remapped index, refs, exact offset, and bytes_in.
    let lease = archive.lease(&bytes).unwrap();
    let ledger = MemoryLedger::unlimited();
    let rec_300 = lease.materialize(key_300, &ledger).unwrap();
    assert_eq!(rec_300.as_record().index, 12);
    assert_eq!(rec_300.as_record().chunk(1), Some(&Token::Ref(17)));
    assert_eq!(rec_300.as_record().chunk(2), Some(&Token::Ref(-2)));
    assert_eq!(
        u64::try_from(rec_300.as_record().offset).unwrap(),
        archive.meta(key_300).unwrap().byte_start()
    );
    assert_eq!(
        rec_300.as_record().bytes_in(&bytes).unwrap(),
        lease.record_bytes(key_300).unwrap()
    );

    // TokenCursor also yields resolved slot 17.
    let cursor_tokens: Vec<Token> = lease
        .cursor(key_300)
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(
        cursor_tokens,
        vec![Token::Ref(-1), Token::Ref(17), Token::Ref(-2)]
    );

    // Conflicting slot assignment for rev 300 -> Rejected.
    let mut conflict = Vec::new();
    put_history_header(&mut conflict, width);
    put_plain(&mut conflict, width, "asmheader", &[]);
    put_plain(&mut conflict, width, "point", &[(REF, -1)]);
    put_history_preamble(&mut conflict);
    put_state(&mut conflict, width, (2, -1, -1, 0), &[(2, 1), (2, 1)]);
    put_plain(&mut conflict, width, "point", &[(REF, -1)]);
    let outcome = with_ctx(&conflict, |ctx| {
        RawSabArchive::build(ctx, ArchiveKey::new(2), &conflict, width).unwrap()
    });
    assert!(matches!(outcome, ArchiveOutcome::Rejected { .. }));

    // Unmapped non-negative reference (999) -> Rejected identically to resolve_revisions.
    let mut bad_ref = Vec::new();
    put_history_header(&mut bad_ref, width);
    put_plain(&mut bad_ref, width, "asmheader", &[]);
    put_plain(&mut bad_ref, width, "point", &[(REF, 999)]);
    put_history_preamble(&mut bad_ref);
    put_state(&mut bad_ref, width, (2, -1, -1, 0), &[(2, 1)]);
    put_plain(&mut bad_ref, width, "point", &[(REF, -1)]);
    let outcome = with_ctx(&bad_ref, |ctx| {
        RawSabArchive::build(ctx, ArchiveKey::new(3), &bad_ref, width).unwrap()
    });
    assert!(matches!(outcome, ArchiveOutcome::Rejected { .. }));
}

#[test]
fn t1_linear_indexing_insert_only_and_snapshot_edge_cases() {
    let view = |changes: Vec<EntityChange>| DeltaStateView {
        state_id: 2,
        node_index: 0,
        previous_ref: None,
        next_ref: None,
        changes,
        records: Vec::new(),
    };
    // Unordered 1..=4 succeeds and returns active count 5.
    let unordered = [
        EntityChange::Insert { new: 4 },
        EntityChange::Insert { new: 2 },
        EntityChange::Insert { new: 1 },
        EntityChange::Insert { new: 3 },
    ];
    assert_eq!(inserted_record_count(unordered.into_iter()), Some(5));

    // Gap (missing 2), duplicate (1, 1), zero/negative (0, -1), update present -> None.
    assert_eq!(
        inserted_record_count(
            [
                EntityChange::Insert { new: 1 },
                EntityChange::Insert { new: 3 },
            ]
            .into_iter()
        ),
        None
    );
    assert_eq!(
        inserted_record_count(
            [
                EntityChange::Insert { new: 1 },
                EntityChange::Insert { new: 1 },
            ]
            .into_iter()
        ),
        None
    );
    assert_eq!(
        inserted_record_count(
            [
                EntityChange::Insert { new: 0 },
                EntityChange::Insert { new: 1 },
            ]
            .into_iter()
        ),
        None
    );
    assert_eq!(
        inserted_record_count([EntityChange::Insert { new: -1 }].into_iter()),
        None
    );
    assert_eq!(
        inserted_record_count(
            [
                EntityChange::Insert { new: 1 },
                EntityChange::Update { old: 2, new: 1 },
            ]
            .into_iter()
        ),
        None
    );

    // snapshot_revision_ids: unordered contiguous run, duplicate, gap, count mismatch.
    let valid_changes = [
        EntityChange::Update { old: 12, new: 2 },
        EntityChange::Delete { old: 10 },
        EntityChange::Update { old: 11, new: 1 },
    ];
    assert_eq!(
        snapshot_revision_ids(valid_changes.into_iter(), 3),
        Some(10..13)
    );
    assert_eq!(snapshot_revision_ids(valid_changes.into_iter(), 2), None);
    let dup_changes = [
        EntityChange::Update { old: 10, new: 1 },
        EntityChange::Update { old: 10, new: 2 },
    ];
    assert_eq!(snapshot_revision_ids(dup_changes.into_iter(), 2), None);
    let gap_changes = [
        EntityChange::Update { old: 10, new: 1 },
        EntityChange::Update { old: 12, new: 2 },
    ];
    assert_eq!(snapshot_revision_ids(gap_changes.into_iter(), 2), None);

    // archived_active_record_count linear verification: valid unordered vs gap vs <= 0.
    let rec = |id: i64| StateRecordView {
        revision_id: Some(id),
        byte_offset: 0,
        raw_bytes: &[],
        name: "point",
    };
    let good = [DeltaStateView {
        records: vec![rec(5), rec(3), rec(4)],
        ..view(Vec::new())
    }];
    assert_eq!(archived_active_record_count(&good).unwrap(), Some(3));
    let non_pos = [DeltaStateView {
        records: vec![rec(0), rec(1)],
        ..view(Vec::new())
    }];
    assert_eq!(archived_active_record_count(&non_pos).unwrap(), None);
}

#[test]
fn t1_symbolic_pre_archive_admission_uses_o1_memory_for_100m_revision() {
    // Malformed small history claiming active_count = 100_000_000 with one archived revision.
    let versions = SymbolicVersions::new(100_000_000);
    assert_eq!(versions.len(), 100_000_000);
    assert_eq!(versions.override_count(), 0);
    assert_eq!(versions.get(99_999_999), Some(99_999_999));
    assert_eq!(versions.get(100_000_000), None);

    let states = vec![DeltaStateView {
        state_id: 2,
        node_index: 0,
        previous_ref: None,
        next_ref: None,
        changes: vec![EntityChange::Update {
            old: 100_000_000,
            new: 1,
        }],
        records: Vec::new(),
    }];
    let census = symbolic_binding_census(&states, 100_000_000, &[100_000_000]);
    // Doesn't end at {0: 0}, completes in O(1) time and RAM without allocating 763 MiB.
    assert!(!census.complete);
    assert_eq!(census.changed_slots, Some(100_000_001));

    // Valid small chain also matches exact EntityVersionWalker census.
    let valid_states = vec![
        DeltaStateView {
            state_id: 3,
            node_index: 0,
            previous_ref: None,
            next_ref: Some(1),
            changes: vec![EntityChange::Insert { new: 2 }],
            records: Vec::new(),
        },
        DeltaStateView {
            state_id: 2,
            node_index: 1,
            previous_ref: Some(0),
            next_ref: None,
            changes: vec![EntityChange::Insert { new: 1 }],
            records: Vec::new(),
        },
    ];
    let valid_census = symbolic_binding_census(&valid_states, 3, &[]);
    assert!(valid_census.complete);
    // State 0: 1 change; State 1 (next_ref None): 2 live slots + 1 change = 4 total.
    assert_eq!(valid_census.changed_slots, Some(4));
}

#[test]
fn t1_slots_keyed_earlier_matches_baseline_strictly_for_nonneg_long() {
    let width = RefWidth::Eight;
    let mut bytes = Vec::new();
    put_history_header(&mut bytes, width);
    put_plain(&mut bytes, width, "asmheader", &[]);
    // Slots 1..=5 active bodies
    for slot in 1..=5 {
        put_plain(
            &mut bytes,
            width,
            "body",
            &[
                (REF, -1),
                (INT, -1),
                (REF, -1),
                (REF, -1),
                (REF, -1),
                (REF, -1),
            ],
        );
        let _ = slot;
    }
    put_history_preamble(&mut bytes);
    // Update slots 1..=5 from archived revisions 6..=10:
    // rev 6 (slot 1): chunk 1 = Token::Long(42) -> KEYED!
    // rev 7 (slot 2): chunk 1 = Token::Long(0) -> KEYED!
    // rev 8 (slot 3): chunk 1 = Token::Long(-1) -> NOT keyed!
    // rev 9 (slot 4): chunk 1 = Token::Short(42) -> NOT keyed (must be Token::Long)!
    // rev 10 (slot 5): chunk 1 = Token::Int64(42) -> NOT keyed (must be Token::Long)!
    put_state(
        &mut bytes,
        width,
        (2, -1, -1, 0),
        &[(6, 1), (7, 2), (8, 3), (9, 4), (10, 5)],
    );
    // rev 6
    put_plain(&mut bytes, width, "body", &[(REF, -1), (INT, 42)]);
    // rev 7
    put_plain(&mut bytes, width, "body", &[(REF, -1), (INT, 0)]);
    // rev 8
    put_plain(&mut bytes, width, "body", &[(REF, -1), (INT, -1)]);
    // rev 9: Token::Short(42)
    put_name(&mut bytes, "body");
    put_int(&mut bytes, width, REF, -1);
    bytes.push(0x03);
    bytes.extend_from_slice(&42_i16.to_le_bytes());
    bytes.push(0x11);
    // rev 10: Token::Int64(42)
    put_name(&mut bytes, "body");
    put_int(&mut bytes, width, REF, -1);
    bytes.push(0x17);
    bytes.extend_from_slice(&42_i64.to_le_bytes());
    bytes.push(0x11);

    let archive = build_archive(&bytes, width, 10);
    let mut keyed: Vec<i64> = archive
        .slots_keyed_earlier()
        .iter()
        .map(|slot| slot.get())
        .collect();
    keyed.sort_unstable();
    assert_eq!(keyed, vec![1, 2]);
    assert!(archive.is_keyed_earlier(archive.slot_of(archive.record_key(1).unwrap()).unwrap()));
    assert!(!archive.is_keyed_earlier(archive.slot_of(archive.record_key(3).unwrap()).unwrap()));
    assert!(!archive.is_keyed_earlier(archive.slot_of(archive.record_key(4).unwrap()).unwrap()));
    assert!(!archive.is_keyed_earlier(archive.slot_of(archive.record_key(5).unwrap()).unwrap()));
}

// T2: open-boundary record, delta_state boundary, pre-allocation token+string
// MemoryLedger reservation BEFORE TokenSlice allocation, >= 65,536 refs,
// OVERSIZED_STREAMING, deep nested subtypes O(D) EnclosingScopeNode +
// edge-budgeted ReferenceReach, cross-archive rejection, into_untracked_record,
// exact Record.offset/bytes_in, and zero DecodeContext charges on materialization.
#[test]
fn t2_open_boundary_and_delta_state_boundary_framing() {
    struct CountSink(usize);
    impl<'b> RecordSink<'b> for CountSink {
        type Refusal = StreamFailure;
        fn token(&mut self, _token: ScanToken<'b>) {
            self.0 += 1;
        }
        fn subtype_depth(&mut self, _depth: usize) -> Result<(), StreamFailure> {
            Ok(())
        }
    }

    let width = RefWidth::Eight;
    // Open-boundary unterminated record: RecordScanner(Extent::OpenEnd) matches frame_history.
    let mut open_bytes = Vec::new();
    put_plain(&mut open_bytes, width, "point", &[(REF, -1)]);
    let second_start = open_bytes.len();
    put_fields(&mut open_bytes, width, "vertex", &[(REF, -1), (INT, 7)]);
    // No trailing 0x11 terminator!
    let mut scanner =
        RecordScanner::new(&open_bytes, 0..open_bytes.len(), width, Extent::OpenEnd).unwrap();
    let mut sink1 = CountSink(0);
    let RecordScan::Record { end: end1 } = scanner.scan(0, &mut sink1).unwrap() else {
        panic!("expected first record");
    };
    assert_eq!(end1, second_start);
    assert_eq!(scanner.name(), "point");
    let mut sink2 = CountSink(0);
    let RecordScan::Record { end: end2 } = scanner.scan(second_start, &mut sink2).unwrap() else {
        panic!("expected unterminated open-end record");
    };
    assert_eq!(end2, open_bytes.len());
    assert_eq!(scanner.name(), "vertex");
    assert_eq!(sink2.0, 2);

    // Exact extent rejects the unterminated record.
    let mut exact =
        RecordScanner::new(&open_bytes, 0..open_bytes.len(), width, Extent::Exact).unwrap();
    assert!(exact.scan(second_start, &mut CountSink(0)).is_err());

    // delta_state boundary stops RecordScanner cleanly.
    let mut ds_bytes = Vec::new();
    put_plain(&mut ds_bytes, width, "point", &[(REF, -1)]);
    let ds_start = ds_bytes.len();
    put_state(&mut ds_bytes, width, (2, -1, -1, 0), &[]);
    let mut ds_scanner =
        RecordScanner::new(&ds_bytes, 0..ds_bytes.len(), width, Extent::Exact).unwrap();
    let RecordScan::Record { end } = ds_scanner.scan(0, &mut CountSink(0)).unwrap() else {
        panic!("expected point");
    };
    assert_eq!(end, ds_start);
    assert_eq!(
        ds_scanner.scan(ds_start, &mut CountSink(0)).unwrap(),
        RecordScan::Boundary {
            boundary: Boundary::History,
            next: ds_start
        }
    );

    // Unterminated final snapshot record is rejected by RawSabArchive::build identically
    // to dense_record_archive.
    let mut unterminated_hist = Vec::new();
    put_history_header(&mut unterminated_hist, width);
    put_plain(&mut unterminated_hist, width, "asmheader", &[]);
    put_plain(&mut unterminated_hist, width, "point", &[(REF, -1)]);
    put_history_preamble(&mut unterminated_hist);
    put_state(&mut unterminated_hist, width, (2, -1, -1, 0), &[(2, 1)]);
    put_fields(&mut unterminated_hist, width, "point", &[(REF, -1)]);
    let outcome = with_ctx(&unterminated_hist, |ctx| {
        RawSabArchive::build(ctx, ArchiveKey::new(20), &unterminated_hist, width).unwrap()
    });
    assert!(matches!(outcome, ArchiveOutcome::Rejected { .. }));

    // Solved-prefix fake delta_state marker inside a string payload:
    // boundary 0 fails, while solved_record_limit (build) succeeds!
    let mut fake_marker = Vec::new();
    put_history_header(&mut fake_marker, width);
    put_plain(&mut fake_marker, width, "asmheader", &[]);
    put_name(&mut fake_marker, "string-attrib");
    put_int(&mut fake_marker, width, REF, -1);
    // Embed raw `\x11\x0d\x0bdelta_state` + invalid header bytes inside a 0x07 string!
    let evil = b"\x11\x0d\x0bdelta_state\xff\xff";
    fake_marker.push(0x07);
    fake_marker.push(u8::try_from(evil.len()).unwrap());
    fake_marker.extend_from_slice(evil);
    fake_marker.push(0x11);
    put_history_preamble(&mut fake_marker);
    put_state(&mut fake_marker, width, (2, -1, -1, 0), &[(-1, 1)]);
    put_end_data(&mut fake_marker);

    let at_zero = with_ctx(&fake_marker, |ctx| {
        RawSabArchive::build_from_boundary(ctx, ArchiveKey::new(21), &fake_marker, width, 0)
            .unwrap()
    });
    let ArchiveOutcome::Built(at_zero) = at_zero else {
        panic!("boundary 0 skips the delta_state marker inside the string token");
    };
    let at_boundary = build_archive(&fake_marker, width, 22);
    assert_eq!(at_zero.active_count(), 2);
    assert_eq!(at_boundary.active_count(), 2);
}

#[test]
fn t2_boolean_payload_pre_allocation_ledger_and_oversized_streaming() {
    let width = RefWidth::Four;
    // 1.1 MiB of 1-byte Token::True (0x0a): 0 refs, 0 subtypes, > MAX_RECORD_DESCRIPTOR_BYTES,
    // expands to >= 35 MiB of 32-byte Tokens!
    let bool_count = 1_100_000_usize;
    let mut bytes = Vec::with_capacity(bool_count + 512);
    put_history_header(&mut bytes, width);
    put_plain(&mut bytes, width, "asmheader", &[]);
    put_name(&mut bytes, "body");
    put_int(&mut bytes, width, REF, -1);
    put_int(&mut bytes, width, INT, 7);
    bytes.resize(bytes.len() + bool_count, 0x0a);
    bytes.push(0x11);
    put_history_preamble(&mut bytes);
    put_state(&mut bytes, width, (2, -1, -1, 0), &[(-1, 1)]);
    put_end_data(&mut bytes);

    let archive = build_archive(&bytes, width, 30);
    let key = archive.record_key(1).unwrap();
    let meta = archive.meta(key).unwrap();
    assert!(meta.has(RevisionMeta::OVERSIZED_STREAMING));
    assert_eq!(usize::try_from(meta.token_count()).unwrap(), bool_count + 2);
    let expected_bytes = u64::from(meta.token_count())
        * u64::try_from(std::mem::size_of::<Token>()).unwrap()
        + u64::from(meta.estimated_string_bytes());
    assert_eq!(meta.materialization_bytes(), expected_bytes);
    assert!(expected_bytes >= 32 << 20);

    // Unsummarized oversized record returns NeedsMaterialization on archive.chunk,
    // while lease.chunk streams cleanly without allocating a TokenSlice.
    assert_eq!(archive.chunk(key, 1), Err(NeedsMaterialization));
    let lease = archive.lease(&bytes).unwrap();
    assert_eq!(
        lease.chunk(key, 1).unwrap(),
        Some(ChunkSummary::Integer {
            tag: IntegerTag::Long,
            value: 7,
        })
    );

    // Budget smaller than decoded token expansion: SpeculativeWorker is refused BEFORE
    // allocation and ledger stays at 0!
    let tight_ledger = MemoryLedger::with_budget(4 << 20);
    let err = lease.materialize(key, &tight_ledger).unwrap_err();
    assert!(matches!(
        err,
        MaterializeError::ReservationDenied { requested } if requested == expected_bytes
    ));
    assert_eq!(tight_ledger.live_bytes(), 0);
    assert!(!tight_ledger.soft_exceeded());

    // GlobalCoordinator enters mandatory floor, reports soft_exceeded, and releases on drop.
    let materialized = lease
        .materialize_as(key, &tight_ledger, ExecutionAuthority::GlobalCoordinator)
        .unwrap();
    assert!(tight_ledger.soft_exceeded());
    assert_eq!(tight_ledger.live_bytes(), expected_bytes);
    assert_eq!(materialized.reserved_bytes(), expected_bytes);
    assert_eq!(materialized.as_record().tokens.len(), bool_count + 2);
    // into_untracked_record strips ArchiveRecordId and releases reservation.
    let mut raw_record = materialized.into_untracked_record();
    assert_eq!(tight_ledger.live_bytes(), 0);
    assert!(!tight_ledger.soft_exceeded());
    raw_record.index = 999;
    assert_eq!(raw_record.index, 999);
}

#[test]
fn t2_large_ref_count_over_65536_supported_in_sparse_chunks() {
    let width = RefWidth::Four;
    let ref_count = 70_000_usize;
    let mut bytes = Vec::with_capacity(ref_count * 5 + 256);
    put_history_header(&mut bytes, width);
    put_plain(&mut bytes, width, "asmheader", &[]);
    // 70,000 * 5 = 350,000 bytes (< 1 MiB MAX_RECORD_DESCRIPTOR_BYTES), >= 65,536 refs!
    put_name(&mut bytes, "face");
    for _ in 0..ref_count {
        put_int(&mut bytes, width, REF, 0);
    }
    bytes.push(0x11);
    put_history_preamble(&mut bytes);
    put_state(&mut bytes, width, (2, -1, -1, 0), &[(-1, 1)]);
    put_end_data(&mut bytes);

    let archive = build_archive(&bytes, width, 31);
    let key = archive.record_key(1).unwrap();
    let meta = archive.meta(key).unwrap();
    assert!(!meta.has(RevisionMeta::OVERSIZED_STREAMING));
    assert_eq!(archive.nonneg_refs(key).len(), ref_count);
    assert_eq!(archive.sparse_chunks(key).unwrap().len(), ref_count);
    assert_eq!(
        archive.chunk(key, 69_999).unwrap(),
        Some(ChunkSummary::Ref(ChunkRef::Resolved(
            archive.slot_of(archive.record_key(0).unwrap()).unwrap()
        )))
    );
}

#[test]
fn t2_deep_nested_subtypes_o_d_checkpoints_and_edge_budgeted_reference_reach() {
    let width = RefWidth::Four;
    // Nested definitions D = 4_096 with max_stride_defs = 64 -> 64 checkpoints.
    // Inside the innermost definition, place 32 `{ref K}` references to earlier defs
    // so every enclosing definition shares those 32 references (4096 * 32 = 131k expanded edges!).
    let depth = 4_096_usize;
    let shared_refs = 32_usize;
    let mut bytes = Vec::with_capacity(depth * 8 + shared_refs * 16 + 256);
    put_history_header(&mut bytes, width);
    put_plain(&mut bytes, width, "asmheader", &[]);
    put_name(&mut bytes, "spline-surface");
    put_int(&mut bytes, width, REF, -1);
    for _ in 0..depth {
        bytes.push(0x0f);
        put_raw_ident(&mut bytes, 0x0d, "nubs");
    }
    for k in 0..shared_refs {
        bytes.push(0x0f);
        put_raw_ident(&mut bytes, 0x0d, "ref");
        put_int(&mut bytes, width, INT, i64::try_from(k).unwrap());
        bytes.push(0x10);
    }
    bytes.resize(bytes.len() + depth, 0x10);
    bytes.push(0x11);
    put_history_preamble(&mut bytes);
    put_state(&mut bytes, width, (2, -1, -1, 0), &[(-1, 1)]);
    put_end_data(&mut bytes);

    let archive = with_deep_ctx(&bytes, 10_000, |ctx| {
        RawSabArchive::build(ctx, ArchiveKey::new(32), &bytes, width)
            .unwrap()
            .built()
            .unwrap()
    });
    let lease = archive.lease(&bytes).unwrap();
    let batch = archive.validate_batch(&[0, 1]).unwrap();
    let bound = lease.bind(&batch).unwrap();
    let ledger = MemoryLedger::unlimited();

    let dense = ByteSubtypeTable::build(
        &bound,
        &ledger,
        SubtypeIndexOptions {
            storage: StoragePreference::Dense,
            ..SubtypeIndexOptions::default()
        },
    )
    .unwrap();
    let restartable = ByteSubtypeTable::build(
        &bound,
        &ledger,
        SubtypeIndexOptions {
            storage: StoragePreference::Restartable,
            max_stride_defs: 64,
            max_stride_bytes: 1 << 20,
            cache_entries: 4,
            cache_bytes: 256,
            max_cached_span_bytes: 64,
        },
    )
    .unwrap();

    assert_eq!(dense.def_count(), depth);
    assert_eq!(restartable.def_count(), depth);

    let SubtypeIndexStorage::RestartableCheckpoints {
        checkpoints,
        scope_nodes,
        ..
    } = restartable.storage()
    else {
        panic!("expected restartable checkpoints");
    };
    // Exact O(D) shared scope nodes (never O(D^2 / stride) = ~131,072!).
    assert!(scope_nodes.len() <= depth);
    assert_eq!(checkpoints.len(), depth / 64);
    // Verify checkpoint 2 (ordinal 128) has enclosing_depth == 128 and matching scope ends.
    assert_eq!(checkpoints[2].enclosing_depth, 128);
    let ends = restartable.enclosing_scope_ends(2);
    assert_eq!(ends.len(), 128);
    assert_eq!(ends[0], dense.def(&lease, 127).unwrap().byte_end());
    assert_eq!(ends[127], dense.def(&lease, 0).unwrap().byte_end());

    // Seek on non-checkpoint ordinals matches Dense exactly.
    for probe in [0, 1, 63, 64, 65, 129, 2_047, 4_095] {
        assert_eq!(
            restartable.def(&lease, probe),
            dense.def(&lease, probe),
            "ordinal {probe}"
        );
    }

    // Oversized span streams nonblockingly via TokenCursor.
    let streamed = restartable.span_tokens(&lease, 0, &ledger).unwrap();
    assert!(matches!(streamed, SubtypeTokens::Streaming(_)));

    // Edge-budgeted ReferenceReach: cap stored edges at 500 (< 4096 * 32) and verify lazy
    // iteration triggers while producing identical reach depth to unrestricted ReferenceReach!
    let mut budgeted = ReferenceReach::new(&restartable, &ledger, 500);
    let mut unbounded = ReferenceReach::new(&dense, &ledger, usize::MAX);
    let depth_budgeted = budgeted.of(&restartable, &lease, 0);
    let depth_unbounded = unbounded.of(&dense, &lease, 0);
    assert_eq!(depth_budgeted, depth_unbounded);
    assert_eq!(depth_budgeted, shared_refs);
    assert!(budgeted.stored_edges() <= 500);
    assert!(budgeted.lazy_vertices() > 0);
}

#[test]
fn t2_cross_archive_rejection_trace_replay_and_zero_pin_carriers() {
    let width = RefWidth::Eight;
    let make_stream = |val: i64| {
        let mut bytes = Vec::new();
        put_history_header(&mut bytes, width);
        put_plain(&mut bytes, width, "asmheader", &[]);
        put_plain(&mut bytes, width, "point", &[(REF, -1), (INT, val)]);
        put_history_preamble(&mut bytes);
        put_state(&mut bytes, width, (2, -1, -1, 0), &[(-1, 1)]);
        put_end_data(&mut bytes);
        bytes
    };
    let bytes_a = make_stream(10);
    let bytes_b = make_stream(20);
    let archive_a = build_archive(&bytes_a, width, 100);
    let archive_b = build_archive(&bytes_b, width, 200);

    let batch_a = archive_a.validate_batch(&[0, 1]).unwrap();
    let key_a = archive_a.record_key(1).unwrap();
    let lease_a = archive_a.lease(&bytes_a).unwrap();
    let lease_b = archive_b.lease(&bytes_b).unwrap();

    // Cross-archive batch and key rejections.
    assert!(lease_b.bind(&batch_a).is_none());
    assert!(archive_b.meta(key_a).is_none());
    let ledger = MemoryLedger::unlimited();
    assert!(matches!(
        lease_b.materialize(key_a, &ledger),
        Err(MaterializeError::ForeignArchive)
    ));
    // Mismatched byte slice rejected by lease().
    assert!(archive_a.lease(&bytes_b).is_none());

    // BoundRevisions materializes strictly by positional index 0..len().
    let bound = lease_a.bind(&batch_a).unwrap();
    assert_eq!(bound.len(), 2);
    let rec = bound.materialize_at(1, &ledger).unwrap();
    assert_eq!(rec.id().archive(), ArchiveKey::new(100));
    assert_eq!(rec.as_record().index, 1);

    // Build charges caller DecodeContext NOTHING, and unbound_parse_trace replays cleanly!
    with_ctx(&bytes_a, |ctx| {
        let before = ctx.usage();
        let built = RawSabArchive::build(ctx, ArchiveKey::new(101), &bytes_a, width)
            .unwrap()
            .built()
            .unwrap();
        assert_eq!(ctx.usage(), before);
        assert!(!built.unbound_parse_trace().is_refused());
        assert!(ctx.accept_trace(built.unbound_parse_trace()));
        assert!(ctx.usage().entities > before.entities);

        // Materialization never charges caller's DecodeContext.
        let after_replay = ctx.usage();
        let lease = built.lease(&bytes_a).unwrap();
        let _mat = lease
            .materialize(built.record_key(1).unwrap(), &ledger)
            .unwrap();
        assert_eq!(ctx.usage(), after_replay);

        // StreamCarriers / FrozenCarriers keyed by CarrierKey::Archive pin ZERO TokenSlices.
        let empty_table = SubtypeTable::from_records(&[]);
        let carriers = StreamCarriers::new(&empty_table);
        let _ = carriers.decode_archived_surface_cache(ctx, &rec);
        assert_eq!(carriers.cached_count(), 1);
        assert_eq!(carriers.pinned_token_slice_count(), 0);
        let frozen = carriers.into_frozen();
        assert_eq!(frozen.cached_count(), 1);
        assert_eq!(frozen.pinned_token_slice_count(), 0);
    });
}

// T4 (projection subset): all 5 IntegerTags, Ref(-1) vs Ref(-2), AttributeBase
// layouts, RAW_TOKEN8_NEG_REF vs logical chunk(8), binder_subtype_meta vs
// geometry_subtype_refs, save_format_version <= 22600, and opening-order numbering.
#[test]
fn t4_integer_tags_negative_refs_attributes_raw_token8_and_dual_subtypes() {
    let width = RefWidth::Eight;
    let mut bytes = Vec::new();
    put_history_header(&mut bytes, width);
    put_plain(&mut bytes, width, "asmheader", &[]);

    // Slot 1 (vertex): all 5 IntegerTags + Ref(-1) + Ref(-2) + Ref(0).
    put_name(&mut bytes, "vertex");
    bytes.extend_from_slice(&[0x02, 7]); // chunk 0: Char(7)
    bytes.push(0x03);
    bytes.extend_from_slice(&(-12_i16).to_le_bytes()); // chunk 1: Short(-12)
    put_int(&mut bytes, width, INT, 99); // chunk 2: Long(99)
    put_int(&mut bytes, width, 0x15, 3); // chunk 3: Enum(3)
    bytes.push(0x17);
    bytes.extend_from_slice(&1_000_000_000_000_i64.to_le_bytes()); // chunk 4: Int64
    put_int(&mut bytes, width, REF, -1); // chunk 5: Ref(-1)
    put_int(&mut bytes, width, REF, -2); // chunk 6: Ref(-2)
    put_int(&mut bytes, width, REF, 0); // chunk 7: Ref(0)
    bytes.push(0x11);

    // Slot 2 (edge): payload Ident at raw token 0 shifts logical chunk(8) away from raw token 8!
    // Raw tokens: [0: Ident("tag"), 1..=7: Long(1..=7), 8: Ref(-2), 9: Ref(0)]
    // Logical chunks: [0..=6: Long(1..=7), 7: Ref(-2), 8: Ref(0)]
    // So RAW_TOKEN8_NEG_REF must be TRUE while logical chunk(8) is Resolved(0)!
    put_name(&mut bytes, "edge");
    put_raw_ident(&mut bytes, 0x0d, "tag");
    for v in 1..=7_i64 {
        put_int(&mut bytes, width, INT, v);
    }
    put_int(&mut bytes, width, REF, -2);
    put_int(&mut bytes, width, REF, 0);
    bytes.push(0x11);

    // Slots 3, 4, 5: Current, Legacy, Compact attributes.
    // Slot 3 (Current): Ref(-1), Short(5), Ref(4), Ref(-1), Ref(1) -> next=4, owner=1
    put_name(&mut bytes, "name-attrib");
    put_int(&mut bytes, width, REF, -1);
    bytes.push(0x03);
    bytes.extend_from_slice(&5_i16.to_le_bytes());
    put_int(&mut bytes, width, REF, 4);
    put_int(&mut bytes, width, REF, -1);
    put_int(&mut bytes, width, REF, 1);
    bytes.push(0x11);

    // Slot 4 (Legacy): Ref(-1), Ref(5), Ref(3), Ref(1) -> next=5, owner=1
    put_plain(
        &mut bytes,
        width,
        "color-attrib",
        &[(REF, -1), (REF, 5), (REF, 3), (REF, 1)],
    );

    // Slot 5 (Compact): Ref(3), Long(9) -> next=3, owner=None
    put_plain(&mut bytes, width, "attrib", &[(REF, 3), (INT, 9)]);

    // Slot 6: Dual subtype grammars + nested opening order!
    // Payload tokens:
    //  0: SubtypeOpen, 1: Ident("ref"), 2: Long(5), 3: SubtypeClose           -> geom: 5, binder: Some(5)
    //  4: SubtypeOpen, 5: SubIdent("ref"), 6: Long(7), 7: SubtypeClose        -> geom: -, binder: Some(7)
    //  8: SubtypeOpen, 9: SubIdent("ref"), 10: Str("x"), 11: SubtypeClose     -> geom: -, binder: None
    // 12: SubtypeOpen, 13: Long(9), 14: SubtypeClose                          -> geom: 9, binder: Some(9)
    // 15: SubtypeOpen, 16: Long(11), 17: Str("t"), 18: SubtypeClose           -> geom: -, binder: Some(11)
    // 19: SubtypeOpen, 20: Long(-3), 21: SubtypeClose                         -> geom: -, binder: None
    // 22: SubtypeOpen, 23: Ident("outer"), 24: SubtypeOpen, 25: Ident("inner"), 26: SubtypeClose, 27: SubtypeClose
    put_name(&mut bytes, "spline-surface");
    // { Ident("ref") Long(5) }
    bytes.push(0x0f);
    put_raw_ident(&mut bytes, 0x0d, "ref");
    put_int(&mut bytes, width, INT, 5);
    bytes.push(0x10);
    // { SubIdent("ref") Long(7) }
    bytes.push(0x0f);
    put_raw_ident(&mut bytes, 0x0e, "ref");
    put_int(&mut bytes, width, INT, 7);
    bytes.push(0x10);
    // { SubIdent("ref") Str("x") }
    bytes.push(0x0f);
    put_raw_ident(&mut bytes, 0x0e, "ref");
    put_str_short(&mut bytes, "x");
    bytes.push(0x10);
    // { Long(9) }
    bytes.push(0x0f);
    put_int(&mut bytes, width, INT, 9);
    bytes.push(0x10);
    // { Long(11) Str("t") }
    bytes.push(0x0f);
    put_int(&mut bytes, width, INT, 11);
    put_str_short(&mut bytes, "t");
    bytes.push(0x10);
    // { Long(-3) }
    bytes.push(0x0f);
    put_int(&mut bytes, width, INT, -3);
    bytes.push(0x10);
    // { Ident("outer") { Ident("inner") } }
    bytes.push(0x0f);
    put_raw_ident(&mut bytes, 0x0d, "outer");
    bytes.push(0x0f);
    put_raw_ident(&mut bytes, 0x0d, "inner");
    bytes.push(0x10);
    bytes.push(0x10);
    bytes.push(0x11);

    // Slot 7: tvertex with invalid tolerance (0.0) & Slot 8: tedge with invalid tolerance (0.0)
    put_name(&mut bytes, "tvertex");
    for _ in 0..5 {
        put_int(&mut bytes, width, REF, -1);
    }
    put_double(&mut bytes, 0.0);
    bytes.push(0x11);

    put_name(&mut bytes, "tedge");
    for _ in 0..10 {
        put_int(&mut bytes, width, REF, -1);
    }
    put_double(&mut bytes, 0.0);
    bytes.push(0x11);

    put_history_preamble(&mut bytes);
    // Wrap rev 9 (replacing slot 3) inside End-of-ASM-History-Section!
    put_state(
        &mut bytes,
        width,
        (2, -1, -1, 0),
        &[
            (-1, 1),
            (-1, 2),
            (9, 3),
            (-1, 4),
            (-1, 5),
            (-1, 6),
            (-1, 7),
            (-1, 8),
        ],
    );
    // Wrapped attribute record rev 9: End-of-ASM-History-Section + name-attrib (Legacy: Ref(-1), Ref(4), Ref(-1), Ref(1))
    put_name(&mut bytes, KernelFamily::Asm.history_section_end());
    put_name(&mut bytes, "name-attrib");
    put_int(&mut bytes, width, REF, -1);
    put_int(&mut bytes, width, REF, 4);
    put_int(&mut bytes, width, REF, -1);
    put_int(&mut bytes, width, REF, 1);
    bytes.push(0x11);

    let archive = build_archive(&bytes, width, 40);
    let lease = archive.lease(&bytes).unwrap();
    let ledger = MemoryLedger::unlimited();

    // Verify all 5 IntegerTags and Ref(-1) vs Ref(-2).
    let k1 = archive.record_key(1).unwrap();
    let expected_tags = [
        (0, IntegerTag::Char, 7_i64, None),
        (1, IntegerTag::Short, -12, None),
        (2, IntegerTag::Long, 99, Some(99)),
        (3, IntegerTag::Enum, 3, None),
        (4, IntegerTag::Int64, 1_000_000_000_000, None),
    ];
    for (idx, tag, value, as_long) in expected_tags {
        let summary = archive.chunk(k1, idx).unwrap().unwrap();
        assert_eq!(summary, ChunkSummary::Integer { tag, value });
        assert!(summary.is_integer());
        assert_eq!(summary.as_long(), as_long);
    }
    assert_eq!(
        archive.chunk(k1, 5).unwrap(),
        Some(ChunkSummary::Ref(ChunkRef::Negative(-1)))
    );
    assert_eq!(
        archive.chunk(k1, 6).unwrap(),
        Some(ChunkSummary::Ref(ChunkRef::Negative(-2)))
    );
    assert_eq!(
        archive.chunk(k1, 7).unwrap(),
        Some(ChunkSummary::Ref(ChunkRef::Resolved(
            archive.slot_of(archive.record_key(0).unwrap()).unwrap()
        )))
    );

    // RAW_TOKEN8_NEG_REF vs logical chunk(8).
    let k2 = archive.record_key(2).unwrap();
    assert!(archive
        .meta(k2)
        .unwrap()
        .has(RevisionMeta::RAW_TOKEN8_NEG_REF));
    assert_eq!(
        archive.chunk(k2, 7).unwrap(),
        Some(ChunkSummary::Ref(ChunkRef::Negative(-2)))
    );
    assert_eq!(
        archive.chunk(k2, 8).unwrap(),
        Some(ChunkSummary::Ref(ChunkRef::Resolved(
            archive.slot_of(archive.record_key(0).unwrap()).unwrap()
        )))
    );

    // Attributes: Current, Legacy, Compact + wrapped End-of-ASM-History-Section parity.
    for (rev, expected_layout) in [
        (3, Some(AttributeBase::Current)),
        (4, Some(AttributeBase::Legacy)),
        (5, Some(AttributeBase::Compact)),
        (9, Some(AttributeBase::Legacy)),
    ] {
        let key = archive.record_key(rev).unwrap();
        assert_eq!(archive.attr_layout(key).unwrap(), expected_layout);
        let rec = lease.materialize(key, &ledger).unwrap();
        assert_eq!(
            archive.attr_next(key).unwrap().map(SlotId::get),
            attribute_next(rec.as_record())
        );
        assert_eq!(
            archive.attr_owner(key).unwrap().map(SlotId::get),
            attribute_owner(rec.as_record())
        );
    }

    // Dual subtype grammars: geometry_subtype_refs vs binder_subtype_meta.
    let k6 = archive.record_key(6).unwrap();
    assert_eq!(archive.geometry_subtype_refs(k6), &[5, 9]);
    let binder = archive.binder_subtype_meta(k6);
    assert_eq!(binder.definitions, &[22, 24]);
    assert_eq!(
        binder.references,
        &[Some(5), Some(7), None, Some(9), Some(11), None]
    );

    // Tolerance flags on tvertex & tedge.
    let k7 = archive.record_key(7).unwrap();
    let k8 = archive.record_key(8).unwrap();
    assert!(archive
        .meta(k7)
        .unwrap()
        .has(RevisionMeta::INVALID_TVERTEX_TOL));
    assert!(archive
        .meta(k8)
        .unwrap()
        .has(RevisionMeta::INVALID_TEDGE_TOL));

    // ByteSubtypeTable save_format_version <= 22600 + opening-order parity with SubtypeTable.
    let batch = archive.validate_batch(&[0, 6]).unwrap();
    let bound = lease.bind(&batch).unwrap();
    let table = ByteSubtypeTable::build(&bound, &ledger, SubtypeIndexOptions::default()).unwrap();
    assert_eq!(table.def_count(), 2);
    let def0 = table.def(&lease, 0).unwrap();
    let def1 = table.def(&lease, 1).unwrap();
    // Outer def opens first (ordinal 0), inner opens second (ordinal 1) and closes inside outer.
    assert!(def0.byte_start() < def1.byte_start());
    assert!(def1.byte_end() < def0.byte_end());
    assert_eq!(def0.record_key(), k6);

    assert!(table.revision_loft_carries_asm_extension()); // header is 23_200 > 22_600
    let old_table = table.with_save_format_version(Some(22_600));
    assert!(!old_table.revision_loft_carries_asm_extension());
    let newer_table = old_table.with_save_format_version(Some(22_601));
    assert!(newer_table.revision_loft_carries_asm_extension());
    let unknown_table = newer_table.with_save_format_version(None);
    assert!(unknown_table.revision_loft_carries_asm_extension());

    // Parity with dense_record_archive and SubtypeTable/TokenReferenceReach.
    let rec6 = lease.materialize(k6, &ledger).unwrap();
    let tok_table = SubtypeTable::from_records(&[rec6.as_record().clone()]);
    let mut tok_reach = TokenReferenceReach::new(&tok_table);
    let mut byte_reach = ReferenceReach::new(&unknown_table, &ledger, 64);
    assert_eq!(
        byte_reach.of(&unknown_table, &lease, 0),
        tok_reach.of(&tok_table, 0)
    );
    assert_eq!(
        byte_reach.of(&unknown_table, &lease, 1),
        tok_reach.of(&tok_table, 1)
    );

    // Sanity check dense_record_archive accepts the same stream.
    let views = lease.state_views();
    let spans = with_ctx(&bytes, |ctx| {
        let offsets = crate::history::delta_state_offsets(&bytes, width);
        let (_, end) = crate::history::read_delta_state(&bytes, offsets[0], width, |_| {})
            .unwrap()
            .unwrap();
        vec![frame_state_records(ctx, &bytes, end, None, width).unwrap()]
    });
    let dense = with_ctx(&bytes, |ctx| {
        dense_record_archive(ctx, &bytes, width, &views, spans, Some(9), 1).unwrap()
    });
    let dense_records: Vec<Record> = dense.expect("dense archive matches");
    assert_eq!(dense_records.len(), archive.revision_count());
    for (rev, dense_rec) in dense_records.iter().enumerate() {
        let key = archive.record_key(i64::try_from(rev).unwrap()).unwrap();
        let mat = lease.materialize(key, &ledger).unwrap();
        assert_eq!(mat.as_record().index, dense_rec.index);
        assert_eq!(mat.as_record().name, dense_rec.name);
        assert_eq!(mat.as_record().offset, dense_rec.offset);
        assert_eq!(mat.as_record().len, dense_rec.len);
        assert_eq!(mat.as_record().tokens, dense_rec.tokens);
    }
}

#[test]
fn review_dense_subtype_table_rejects_foreign_archive_lease() {
    let width = RefWidth::Eight;
    let make_subtype_stream = |ident: &str| {
        let mut bytes = Vec::new();
        put_history_header(&mut bytes, width);
        put_plain(&mut bytes, width, "asmheader", &[]);
        put_name(&mut bytes, "spline-surface");
        bytes.push(0x0f);
        put_raw_ident(&mut bytes, 0x0d, ident);
        bytes.push(0x10);
        bytes.push(0x11);
        put_history_preamble(&mut bytes);
        put_state(&mut bytes, width, (2, -1, -1, 0), &[(-1, 1)]);
        put_end_data(&mut bytes);
        bytes
    };
    let bytes_a = make_subtype_stream("nubs");
    let bytes_b = make_subtype_stream("cone");
    let archive_a = build_archive(&bytes_a, width, 501);
    let archive_b = build_archive(&bytes_b, width, 502);
    let lease_a = archive_a.lease(&bytes_a).unwrap();
    let lease_b = archive_b.lease(&bytes_b).unwrap();
    let batch_a = archive_a.validate_batch(&[0, 1]).unwrap();
    let bound_a = lease_a.bind(&batch_a).unwrap();
    let ledger = MemoryLedger::unlimited();

    let dense_a = ByteSubtypeTable::build(
        &bound_a,
        &ledger,
        SubtypeIndexOptions {
            storage: StoragePreference::Dense,
            ..SubtypeIndexOptions::default()
        },
    )
    .unwrap();
    assert!(dense_a.def(&lease_a, 0).is_some());
    assert!(dense_a.def(&lease_b, 0).is_none());
    assert!(dense_a.span_tokens(&lease_b, 0, &ledger).is_none());
    assert_eq!(dense_a.cache().is_empty(), Some(true));
    let mut reach = ReferenceReach::new(&dense_a, &ledger, 64);
    assert_eq!(reach.of(&dense_a, &lease_b, 0), 0);
}

#[test]
fn review_discarded_boundary_records_do_not_leak_unmapped_refs() {
    let width = RefWidth::Eight;
    // Case A: archived history whose End-of-ASM-data boundary row carries an unmapped Ref(999).
    let mut bytes_a = Vec::new();
    put_history_header(&mut bytes_a, width);
    put_plain(&mut bytes_a, width, "asmheader", &[]);
    put_plain(&mut bytes_a, width, "point", &[(REF, -1)]);
    put_history_preamble(&mut bytes_a);
    put_state(&mut bytes_a, width, (2, -1, -1, 0), &[(2, 1)]);
    put_plain(&mut bytes_a, width, "point", &[(REF, -1)]);
    put_plain(
        &mut bytes_a,
        width,
        KernelFamily::Asm.end_record(),
        &[(REF, 999)],
    );
    let archive_a = build_archive(&bytes_a, width, 510);
    assert_eq!(archive_a.revision_count(), 3);

    // Case B: insert-only history whose End-of-ASM-History-Section row carries an unmapped Ref(999).
    let mut bytes_b = Vec::new();
    put_history_header(&mut bytes_b, width);
    put_plain(&mut bytes_b, width, "asmheader", &[]);
    put_plain(&mut bytes_b, width, "point", &[(REF, -1)]);
    put_history_preamble(&mut bytes_b);
    put_state(&mut bytes_b, width, (2, -1, -1, 0), &[(-1, 1)]);
    put_plain(
        &mut bytes_b,
        width,
        KernelFamily::Asm.history_section_end(),
        &[(REF, 999)],
    );
    let archive_b = build_archive(&bytes_b, width, 511);
    assert_eq!(archive_b.revision_count(), 2);
}

/// The snapshot of a history whose section and end records have the names of
/// either kernel family (`asm.md` §3.2).
#[test]
fn the_records_around_a_snapshot_have_the_names_of_either_family() {
    let width = RefWidth::Eight;
    for family in ["ASM", "ACIS"] {
        let history = |changes: &[(i64, i64)], snapshot: &[&str]| {
            let mut bytes = Vec::new();
            put_history_header(&mut bytes, width);
            put_plain(&mut bytes, width, "asmheader", &[]);
            put_plain(&mut bytes, width, "point", &[(REF, -1)]);
            put_plain(
                &mut bytes,
                width,
                &format!("Begin-of-{family}-History-Data"),
                &[],
            );
            put_state(&mut bytes, width, (2, -1, -1, 0), changes);
            for name in snapshot {
                put_plain(&mut bytes, width, name, &[(REF, -1)]);
            }
            bytes
        };
        let revisions = |bytes: &[u8]| {
            let framing = with_ctx(bytes, |ctx| frame_history_chain(ctx, bytes, width));
            let ChainFraming::Framed(chain) = framing.expect("no operation error") else {
                panic!("{family}: the chain frames");
            };
            let records = chain.states.iter().flat_map(|state| &state.records);
            records.map(|record| record.revision_id).collect::<Vec<_>>()
        };
        let end = format!("End-of-{family}-data");
        let section = format!("End-of-{family}-History-Section");

        let archived = history(&[(2, 1)], &["point", &end]);
        assert_eq!(revisions(&archived), [Some(2), None], "{family}");
        let archive = build_archive(&archived, width, 530);
        assert_eq!(archive.archived_ids(), 2..3, "{family}");

        let insert_only = history(&[(-1, 1)], &[&section]);
        let archive = build_archive(&insert_only, width, 531);
        assert_eq!(archive.active_count(), 2, "{family}");
    }
}

#[test]
fn review_open_boundary_snapshot_ending_in_byte_0x11_materializes() {
    let width = RefWidth::Eight;
    let mut bytes = Vec::new();
    put_history_header(&mut bytes, width);
    put_plain(&mut bytes, width, "asmheader", &[]);
    put_plain(&mut bytes, width, "point", &[(REF, -1)]);
    put_history_preamble(&mut bytes);
    put_state(&mut bytes, width, (2, -1, -1, 0), &[(2, 1)]);
    // Unterminated final snapshot record ending in Token::Char(0x11) = [0x02, 0x11].
    put_name(&mut bytes, "point");
    put_int(&mut bytes, width, REF, -1);
    bytes.extend_from_slice(&[0x02, 0x11]);

    let archive = build_archive(&bytes, width, 520);
    let lease = archive.lease(&bytes).unwrap();
    let ledger = MemoryLedger::unlimited();
    let key = archive.record_key(2).unwrap();
    let rec = lease.materialize(key, &ledger).unwrap();
    assert_eq!(rec.as_record().index, 1);
    assert_eq!(
        rec.as_record().tokens.as_slice(),
        &[Token::Ref(-1), Token::Char(0x11)]
    );
}

#[test]
fn review_large_tvertex_tedge_and_single_ident_hyphenated_attrib() {
    let width = RefWidth::Four;
    let mut bytes = Vec::new();
    put_history_header(&mut bytes, width);
    put_plain(&mut bytes, width, "asmheader", &[]);

    // Slot 1: tvertex with > 4_096 trailing tokens (< 1 MiB) and invalid tolerance 0.0 at chunk 8.
    put_name(&mut bytes, "tvertex");
    for _ in 0..4 {
        put_int(&mut bytes, width, REF, -1);
    }
    put_int(&mut bytes, width, INT, 0); // chunk 4 = Long -> tolerance at chunk 8
    for _ in 5..8 {
        put_int(&mut bytes, width, REF, -1);
    }
    put_double(&mut bytes, 0.0); // chunk 8 = invalid tol 0.0
    bytes.resize(bytes.len() + 5_000, 0x0a);
    bytes.push(0x11);

    // Slot 2: tedge with > 4_096 trailing tokens (< 1 MiB) and invalid tolerance 0.0 at chunk 11.
    put_name(&mut bytes, "tedge");
    for _ in 0..11 {
        put_int(&mut bytes, width, REF, -1);
    }
    put_double(&mut bytes, 0.0); // chunk 11 = invalid tol 0.0 (chunk 10 is Ref)
    bytes.resize(bytes.len() + 5_000, 0x0a);
    bytes.push(0x11);

    // Slot 3: single-Ident hyphenated attribute `0x0d "custom-attrib"`.
    put_raw_ident(&mut bytes, 0x0d, "custom-attrib");
    put_int(&mut bytes, width, REF, 1);
    put_int(&mut bytes, width, INT, 7);
    bytes.push(0x11);

    put_history_preamble(&mut bytes);
    put_state(
        &mut bytes,
        width,
        (2, -1, -1, 0),
        &[(-1, 1), (-1, 2), (-1, 3)],
    );
    put_end_data(&mut bytes);

    let archive = build_archive(&bytes, width, 530);
    let m1 = archive.meta(archive.record_key(1).unwrap()).unwrap();
    assert!(m1.has(RevisionMeta::INVALID_TVERTEX_TOL));
    assert!(m1.has(RevisionMeta::SUMMARIZED));
    assert!(!m1.has(RevisionMeta::OVERSIZED_STREAMING));

    let m2 = archive.meta(archive.record_key(2).unwrap()).unwrap();
    assert!(m2.has(RevisionMeta::INVALID_TEDGE_TOL));
    assert!(m2.has(RevisionMeta::SUMMARIZED));
    assert!(!m2.has(RevisionMeta::OVERSIZED_STREAMING));

    let k3 = archive.record_key(3).unwrap();
    let m3 = archive.meta(k3).unwrap();
    assert!(m3.has(RevisionMeta::IS_ATTRIBUTE));
    assert!(m3.has(RevisionMeta::SUMMARIZED));
    assert_eq!(
        archive.attr_layout(k3).unwrap(),
        Some(AttributeBase::Compact)
    );
    assert_eq!(archive.attr_next(k3).unwrap().map(SlotId::get), Some(1));
}

#[test]
fn review_subtype_lease_cache_budgets_owned_strings_and_evicts_exact_bytes() {
    let width = RefWidth::Four;
    let payload_len = 16_384_usize;
    let payload = vec![b'a'; payload_len];
    let push_big_str = |out: &mut Vec<u8>| {
        out.push(0x08);
        out.extend_from_slice(&u16::try_from(payload_len).unwrap().to_le_bytes());
        out.extend_from_slice(&payload);
    };

    let mut bytes = Vec::new();
    put_history_header(&mut bytes, width);
    put_plain(&mut bytes, width, "asmheader", &[]);
    put_name(&mut bytes, "spline-surface");
    for ident in ["nubs", "cone"] {
        bytes.push(0x0f);
        put_raw_ident(&mut bytes, 0x0d, ident);
        push_big_str(&mut bytes);
        bytes.push(0x10);
    }
    bytes.push(0x11);
    put_history_preamble(&mut bytes);
    put_state(&mut bytes, width, (2, -1, -1, 0), &[(-1, 1)]);
    put_end_data(&mut bytes);

    let archive = build_archive(&bytes, width, 540);
    let lease = archive.lease(&bytes).unwrap();
    let batch = archive.validate_batch(&[0, 1]).unwrap();
    let bound = lease.bind(&batch).unwrap();

    // Cache cap = 24 KiB: fits one 16 KiB string definition, not two!
    let ledger = MemoryLedger::with_budget(24 << 10);
    let table = ByteSubtypeTable::build(
        &bound,
        &ledger,
        SubtypeIndexOptions {
            storage: StoragePreference::Dense,
            cache_entries: 16,
            cache_bytes: 24 << 10,
            max_cached_span_bytes: 64 << 10,
            ..SubtypeIndexOptions::default()
        },
    )
    .unwrap();
    let base_live = ledger.live_bytes();

    // Leasing def 0 must account for the 16 KiB string bytes in both cache and ledger.
    assert!(matches!(
        table.span_tokens(&lease, 0, &ledger),
        Some(SubtypeTokens::Leased(_))
    ));
    let cached0 = table.cache().cached_bytes().unwrap();
    assert!(cached0 >= u64::try_from(payload_len).unwrap());
    assert_eq!(ledger.live_bytes(), base_live + cached0);

    // Leasing def 1 must evict def 0 using exact reservation bytes (never leaving phantom bytes).
    assert!(matches!(
        table.span_tokens(&lease, 1, &ledger),
        Some(SubtypeTokens::Leased(_))
    ));
    assert_eq!(table.cache().len(), Some(1));
    let cached1 = table.cache().cached_bytes().unwrap();
    assert_eq!(cached1, cached0);
    assert_eq!(ledger.live_bytes(), base_live + cached1);

    // Tight ledger (4 KiB) denies reservation BEFORE collecting tokens and falls back to Streaming.
    let tiny_ledger = MemoryLedger::with_budget(4 << 10);
    assert!(matches!(
        table.span_tokens(&lease, 0, &tiny_ledger),
        Some(SubtypeTokens::Streaming(_))
    ));
    assert_eq!(tiny_ledger.live_bytes(), 0);
}

#[test]
fn chunk0_non_summary_heads_and_batch_materialization_match_single_record() {
    for width in [RefWidth::Four, RefWidth::Eight] {
        let mut bytes = Vec::new();
        put_history_header(&mut bytes, width);
        // rev 0: asmheader (non-SUMMARY_HEADS, empty payload)
        put_plain(&mut bytes, width, "asmheader", &[]);
        // rev 1: point with chunk 0 = negative ref (-1)
        put_name(&mut bytes, "point");
        put_int(&mut bytes, width, REF, -1);
        put_int(&mut bytes, width, INT, 42);
        bytes.push(0x11);
        // rev 2: transform with chunk 0 = resolved ref -> rev 1 (slot 1)
        put_name(&mut bytes, "transform");
        put_int(&mut bytes, width, REF, 1);
        put_int(&mut bytes, width, INT, 7);
        bytes.push(0x11);
        // rev 3: plane-surface with chunk 0 = resolved ref -> rev 2 (slot 2)
        put_name(&mut bytes, "plane-surface");
        put_int(&mut bytes, width, REF, 2);
        put_int(&mut bytes, width, REF, -1);
        bytes.push(0x11);
        // rev 4: straight-curve with chunk 0 = integer (non-ref!)
        put_name(&mut bytes, "straight-curve");
        put_int(&mut bytes, width, INT, 99);
        put_int(&mut bytes, width, REF, 1);
        bytes.push(0x11);
        // rev 5: pcurve with chunk 0 = resolved ref -> rev 3 (slot 3)
        put_name(&mut bytes, "pcurve");
        put_int(&mut bytes, width, REF, 3);
        bytes.push(0x11);
        put_history_preamble(&mut bytes);
        put_state(
            &mut bytes,
            width,
            (2, -1, -1, 0),
            &[(-1, 1), (-1, 2), (-1, 3), (-1, 4), (-1, 5)],
        );
        put_end_data(&mut bytes);

        let archive = build_archive(&bytes, width, 600);
        let lease = archive.lease(&bytes).unwrap();
        let ledger = MemoryLedger::with_budget(16 << 20);

        for rev in 0..=5_i64 {
            let key = archive.record_key(rev).unwrap();
            let meta = archive.meta(key).unwrap();
            assert!(!meta.has(RevisionMeta::SUMMARIZED));
            assert_eq!(archive.chunk(key, 0), Err(NeedsMaterialization));

            let leased_c0 = lease.chunk(key, 0).unwrap();
            let materialized = lease.materialize(key, &ledger).unwrap();
            let expected_c0 = materialized.as_record().chunk(0).map(|tok| match *tok {
                Token::Ref(v) => ChunkSummary::Ref(match SlotId::new(v) {
                    Some(slot) => ChunkRef::Resolved(slot),
                    None => ChunkRef::Negative(v),
                }),
                Token::Long(v) => ChunkSummary::Integer {
                    tag: IntegerTag::Long,
                    value: v,
                },
                _ => ChunkSummary::Other,
            });
            assert_eq!(leased_c0, expected_c0, "width={width:?} rev={rev}");
            match expected_c0 {
                Some(ChunkSummary::Ref(expected_ref)) => {
                    assert_eq!(meta.chunk0(), Some(expected_ref));
                }
                _ => assert_eq!(meta.chunk0(), None),
            }
        }

        // Batch shared-slab materialization matches single-record materialization bit-for-bit.
        let batch_ids = archive.validate_batch(&[0, 1, 2, 3, 4, 5]).unwrap();
        let bound = lease.bind(&batch_ids).unwrap();
        let mat_batch = bound
            .materialize_all_as(&ledger, ExecutionAuthority::SpeculativeWorker)
            .unwrap();
        assert_eq!(mat_batch.records().len(), 6);
        assert!(mat_batch.reserved_bytes() > 0);
        for (pos, rec) in mat_batch.records().iter().enumerate() {
            let single = bound.materialize_at(pos, &ledger).unwrap();
            let s = single.as_record();
            assert_eq!(rec.index, s.index);
            assert_eq!(rec.name, s.name);
            assert_eq!(rec.offset, s.offset);
            assert_eq!(rec.len, s.len);
            assert_eq!(rec.tokens.as_slice(), s.tokens.as_slice());
            assert_eq!(rec.tokens.flags(), s.tokens.flags());
        }
        drop(mat_batch);
        assert_eq!(ledger.live_bytes(), 0);

        // Empty batch reserves 0 bytes and succeeds cleanly.
        let empty_ids = archive.validate_batch(&[]).unwrap();
        let empty_bound = lease.bind(&empty_ids).unwrap();
        let empty_mat = empty_bound
            .materialize_all_as(&ledger, ExecutionAuthority::SpeculativeWorker)
            .unwrap();
        assert!(empty_mat.records().is_empty());
        assert_eq!(empty_mat.reserved_bytes(), 0);

        // Tight ledger denies batch reservation cleanly without leaking live bytes.
        let tight = MemoryLedger::with_budget(1);
        assert!(matches!(
            bound.materialize_all_as(&tight, ExecutionAuthority::SpeculativeWorker),
            Err(MaterializeError::ReservationDenied { .. })
        ));
        assert_eq!(tight.live_bytes(), 0);

        // One shared slab gives each record that single-record materialization
        // gives, under either authority and with or without ledger room.
        let keys: Vec<_> = (0..=5_i64)
            .map(|rev| archive.record_key(rev).unwrap())
            .collect();
        let shape = |id: ArchiveRecordId, rec: &Record| {
            (
                id,
                rec.index,
                rec.name.clone(),
                rec.offset,
                rec.len,
                rec.tokens.as_slice().to_vec(),
                rec.tokens.flags(),
            )
        };
        for authority in [
            ExecutionAuthority::SpeculativeWorker,
            ExecutionAuthority::GlobalCoordinator,
        ] {
            for budget in [&ledger, &tight] {
                let slab = lease.materialize_untracked(&keys, budget, authority);
                assert_eq!(slab.len(), keys.len());
                for (&key, got) in keys.iter().zip(&slab) {
                    let single = lease.materialize_as(key, budget, authority).ok();
                    assert_eq!(
                        got.as_ref().map(|(id, rec)| shape(*id, rec)),
                        single.map(|rec| shape(rec.id(), rec.as_record())),
                        "width={width:?} authority={authority:?} key={key:?}"
                    );
                }
                drop(slab);
                assert_eq!(budget.live_bytes(), 0);
            }
        }

        // Slot changes keep pair order on one thread and on many: a pair
        // without a revision removes its slot, a revision of another slot or
        // outside the archive leaves it unresolved.
        let pairs: Vec<(i64, Option<i64>)> = [
            (0, Some(0)),
            (1, Some(1)),
            (2, None),
            (3, Some(4)),
            (9, Some(9)),
            (5, Some(5)),
        ]
        .into_iter()
        .cycle()
        .take(5_000)
        .collect();
        let expected: Vec<_> = pairs
            .iter()
            .map(|&(slot, revision)| match revision {
                None => (slot, "remove", None),
                Some(rev) => match archive.key_at_slot(rev, slot) {
                    Some(key) => {
                        let rec = lease.materialize(key, &ledger).unwrap();
                        (slot, "upsert", Some(shape(rec.id(), rec.as_record())))
                    }
                    None => (slot, "unresolved", None),
                },
            })
            .collect();
        assert_eq!(expected[2].1, "remove");
        assert_eq!(expected[3].1, "unresolved");
        assert_eq!(expected[4].1, "unresolved");
        assert_eq!(expected[5].1, "upsert");
        let max_single = keys
            .iter()
            .map(|&key| archive.meta(key).unwrap().materialization_bytes())
            .max()
            .unwrap();
        let tight_one = MemoryLedger::with_budget(max_single);
        for (authority, budget) in [
            (ExecutionAuthority::GlobalCoordinator, &ledger),
            (ExecutionAuthority::SpeculativeWorker, &ledger),
            (ExecutionAuthority::SpeculativeWorker, &tight_one),
        ] {
            for workers in [1, 4] {
                let changes = materialize_slot_changes(&lease, &pairs, budget, authority, workers);
                let got: Vec<_> = changes
                    .iter()
                    .map(|change| match change {
                        AsmSlotChange::Remove { slot } => (*slot, "remove", None),
                        AsmSlotChange::Unresolved { slot } => (*slot, "unresolved", None),
                        AsmSlotChange::Upsert { slot, record } => (
                            *slot,
                            "upsert",
                            Some(shape(record.archive_id().unwrap(), record.as_record())),
                        ),
                    })
                    .collect();
                assert_eq!(
                    got, expected,
                    "width={width:?} authority={authority:?} workers={workers}"
                );
                drop(changes);
                assert_eq!(budget.live_bytes(), 0);
            }
        }
    }
}

#[test]
fn acis_binary_history_archive_reads_header_version_and_boundary() {
    let width = RefWidth::Four;
    let mut bytes = Vec::new();
    bytes.extend_from_slice(b"ACIS BinaryFile");
    bytes.extend_from_slice(&700_u32.to_le_bytes());
    bytes.resize(crate::layout::acisheader_binaryfile4::LEN, 0);
    bytes[crate::layout::acisheader_binaryfile4::FLAGS] |= 1;
    for _ in 0..3 {
        bytes.extend_from_slice(&[0x07, 0]);
    }
    for _ in 0..3 {
        put_double(&mut bytes, 1.0);
    }
    put_plain(&mut bytes, width, "asmheader", &[]);
    put_plain(&mut bytes, width, "point", &[(REF, -1)]);
    put_name(&mut bytes, "Begin-of-ACIS-History-Data");
    bytes.push(0x11);
    put_state(&mut bytes, width, (2, -1, -1, 0), &[(2, 1)]);
    put_plain(&mut bytes, width, "point", &[(REF, -1)]);
    put_name(&mut bytes, KernelFamily::Acis.end_record());
    bytes.push(0x11);
    let archive = build_archive(&bytes, width, 77);
    assert_eq!(archive.save_format_version(), Some(700));
    assert_eq!(archive.state_count(), 1);
    assert_eq!(archive.active_count(), 2);
}

#[test]
fn a_stream_that_differs_in_one_interior_byte_has_its_own_fingerprint() {
    let first = vec![0_u8; 1024];
    let mut second = first.clone();
    second[261] = 1;
    assert_ne!(
        super::raw::fingerprint(&first),
        super::raw::fingerprint(&second)
    );
}
