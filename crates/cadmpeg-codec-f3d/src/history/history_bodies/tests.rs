// SPDX-License-Identifier: Apache-2.0
use super::*;
use cadmpeg_asm::kernel_header::RefWidth;
use cadmpeg_asm::test_support::carrier::{
    put_header, put_plain, put_sphere_solid, put_state, put_surface, INT, REF,
};
use cadmpeg_core::decode::{DecodeArena, DecodePolicy};
use cadmpeg_f3d_native::history_records::framing::HistoryFraming;
fn carrier_bytes(width: RefWidth) -> Vec<u8> {
    let mut out = Vec::new();
    put_header(&mut out, width);
    put_plain(&mut out, width, "asmheader", &[]);
    put_sphere_solid(&mut out, width, 1, [-1, 7, -1], [10.0, 0.0, 0.0]);
    put_state(&mut out, width, (13, -1, 1, 0), &[(6, 1), (7, 5)]);
    put_plain(
        &mut out,
        width,
        "body",
        &[
            (REF, -1),
            (INT, 7),
            (REF, -1),
            (REF, 2),
            (REF, -1),
            (REF, -1),
        ],
    );
    put_surface(&mut out, width, [0.0, 0.0, 0.0]);
    put_state(
        &mut out,
        width,
        (12, 0, -1, 1),
        &[(-1, 1), (-1, 2), (-1, 3), (-1, 4), (-1, 5)],
    );
    out
}
fn run(
    bytes: &[u8],
    width: RefWidth,
    state: i64,
    (count, work): (usize, usize),
) -> (
    Vec<(FeatureId, BodyKind)>,
    Vec<cadmpeg_ir::report::loss::LossNote>,
) {
    let wants = (0..count)
        .map(|scope| want(scope, 0, state, 1))
        .collect::<Vec<_>>();
    let (kinds, losses) = run_wants(bytes, width, &wants, &WorkBudget::new(work));
    let kinds = kinds
        .into_iter()
        .map(|(position, kind)| (wants[position].feature.clone(), kind))
        .collect();
    (kinds, losses)
}
fn want(scope: usize, source: usize, state: i64, slot: i64) -> Want {
    Want {
        scope,
        feature: FeatureId::mint("f3d:model:feature#base").unwrap(),
        source,
        state,
        slot,
    }
}
fn decode_history(
    ctx: &DecodeContext<'_>,
    pool: &Arc<HistoryArchivePool>,
    bytes: &[u8],
    width: RefWidth,
) -> (AsmHistory, ArchiveKey) {
    let mut allowance = u64::MAX;
    let work = WorkBudget::new(1 << 20);
    let (history, key) = super::super::decode_with_budget_from_pool(
        ctx,
        bytes,
        ("", "test"),
        width,
        0,
        None,
        pool,
        &mut super::super::BindingBudget {
            retained: &mut allowance,
            work: &work,
            pool: None,
            workers: 1,
        },
    )
    .unwrap()
    .unwrap();
    (history, key.expect("pooled archive key"))
}
fn run_wants(
    bytes: &[u8],
    width: RefWidth,
    wants: &[Want],
    work: &WorkBudget,
) -> (
    Vec<(usize, BodyKind)>,
    Vec<cadmpeg_ir::report::loss::LossNote>,
) {
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::default()).unwrap();
    let pool = Arc::new(HistoryArchivePool::new());
    let (history, key) = decode_history(&ctx, &pool, bytes, width);
    let mut losses = Vec::new();
    let kinds = read_kinds(
        &ctx,
        &pool,
        (
            &[&history, &history],
            &[
                ArchiveAvailability::Pooled(key),
                ArchiveAvailability::Pooled(key),
            ],
        ),
        (
            |_| {
                Ok(cadmpeg_asm::asm_header::parse(bytes)
                    .map(|header| (header.metadata, bytes.len())))
            },
            |_| Ok(Arc::from(bytes)),
        ),
        wants,
        work,
        &mut losses,
    )
    .unwrap();
    (kinds, losses)
}
fn solid() -> (FeatureId, BodyKind) {
    (
        FeatureId::mint("f3d:model:feature#base").unwrap(),
        BodyKind::Solid,
    )
}
#[test]
fn a_history_framed_before_binding_decodes_the_same_states() {
    let width = RefWidth::Four;
    let bytes = carrier_bytes(width);
    let history_start = HistoryFraming::scan(&bytes, width, 0)
        .partition_start()
        .expect("history partition");
    let decode = |boundary: usize, framing: Option<&HistoryFraming>| {
        let arena = DecodeArena::new();
        let (ctx, _) =
            DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default()).unwrap();
        let work = WorkBudget::new(1 << 20);
        let mut retained = u64::MAX;
        let (history, _) = super::super::decode_with_budget_from_pool(
            &ctx,
            &bytes,
            ("", "test"),
            width,
            boundary,
            framing,
            &Arc::new(HistoryArchivePool::new()),
            &mut super::super::BindingBudget {
                retained: &mut retained,
                work: &work,
                pool: None,
                workers: 1,
            },
        )
        .unwrap()
        .unwrap();
        history
    };
    for boundary in [0, history_start] {
        let framing = HistoryFraming::scan(&bytes, width, boundary);
        let framed = decode(boundary, Some(&framing));
        assert!(framed
            .states()
            .iter()
            .any(|state| state.transition.is_some()));
        assert_eq!(framed, decode(boundary, None));
    }
}
#[test]
fn a_body_reads_at_an_earlier_state_and_at_the_last_one() {
    for width in [RefWidth::Four, RefWidth::Eight] {
        let bytes = carrier_bytes(width);
        for state in [12, 13] {
            let (kinds, losses) = run(&bytes, width, state, (1, MAX_HISTORY_BODY_WORK));
            assert!(losses.is_empty(), "{losses:?}");
            assert_eq!(kinds, [solid()], "state {state}");
        }
    }
}
#[test]
fn the_body_cap_skips_the_last_feature_of_interleaved_histories() {
    let bytes = carrier_bytes(RefWidth::Four);
    let wants = (0..=MAX_HISTORY_BODIES)
        .map(|scope| Want {
            feature: FeatureId::mint(format!("f3d:model:feature#{scope}")).unwrap(),
            ..want(scope, scope % 2, 12, 1)
        })
        .collect::<Vec<_>>();
    let (kinds, losses) = run_wants(
        &bytes,
        RefWidth::Four,
        &wants,
        &WorkBudget::new(MAX_HISTORY_BODY_WORK),
    );
    let read = kinds
        .iter()
        .map(|(position, _)| *position)
        .collect::<Vec<_>>();
    assert_eq!(read, (0..MAX_HISTORY_BODIES).collect::<Vec<_>>());
    assert_eq!(
        losses,
        [F3dLossCode::FeatureHistoryBodyBounded.note(format!(
            "f3d:model:feature#{MAX_HISTORY_BODIES} body slot 1 state 12 exceeds the history body cap"
        ))]
    );
}
#[test]
fn the_work_cap_pays_for_features_in_order_and_for_an_archive_once() {
    let bytes = carrier_bytes(RefWidth::Four);
    let read = |states: &[i64], limit: usize| {
        let wants = states
            .iter()
            .enumerate()
            .map(|(scope, &state)| want(scope, 0, state, 1))
            .collect::<Vec<_>>();
        let work = WorkBudget::new(limit);
        let (kinds, losses) = run_wants(&bytes, RefWidth::Four, &wants, &work);
        (kinds, losses, limit - work.remaining())
    };
    let cost = |states: &[i64]| read(states, MAX_HISTORY_BODY_WORK).2;
    let again = cost(&[12, 12]) - cost(&[12]);
    assert!(0 < again && again < cost(&[12]));
    assert_eq!(cost(&[12, 12, 12]), cost(&[12, 12]) + again);
    assert_eq!(cost(&[12, 13]), cost(&[13]) + again);
    assert_eq!(cost(&[13, 12]), cost(&[12, 13]));
    for states in [[12, 13], [13, 12]] {
        let (kinds, losses, _) = read(&states, cost(&states) - 1);
        assert_eq!(kinds, [(0, BodyKind::Solid)], "states {states:?}");
        assert_eq!(
            losses,
            [F3dLossCode::FeatureHistoryBodyBounded.note(format!(
                "f3d:model:feature#base body slot 1 state {} exceeds the history body cap",
                states[1]
            ))]
        );
    }
}
#[test]
fn one_walk_holds_the_states_of_later_wants_until_their_last_read() {
    let bytes = carrier_bytes(RefWidth::Four);
    let arena = DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default()).unwrap();
    let pool = Arc::new(HistoryArchivePool::new());
    let (history, key) = decode_history(&ctx, &pool, &bytes, RefWidth::Four);
    let pooled = pool
        .lease_by_key(&ctx, key, ExecutionAuthority::GlobalCoordinator, || {
            Ok(Arc::from(bytes.as_slice()))
        })
        .unwrap()
        .unwrap();
    let active_count = i64::try_from(pooled.archive().active_count()).unwrap();
    let archived_ids: Vec<i64> = pooled.archive().archived_ids().collect();
    let wants = [12, 13, 12].map(|state| want(0, 0, state, 1));
    let mut tables = StateTables::new(&wants, pool.ledger().clone());
    for (position, held) in [vec![12, 13], vec![12], vec![]].into_iter().enumerate() {
        assert!(tables
            .at_archive(
                position,
                &wants[position],
                &history,
                active_count,
                &archived_ids
            )
            .is_some());
        tables.release(position, &wants[position]);
        let mut states = tables.held.keys().map(|key| key.1).collect::<Vec<_>>();
        states.sort_unstable();
        assert_eq!(states, held, "after want {position}");
    }
    assert_eq!(tables.rows, 0);
}
#[test]
fn subtype_references_follow_archive_byte_order_across_revisions() {
    use cadmpeg_asm::sab::{Record, Token};
    fn definition(index: usize, offset: usize, z: f64) -> Record {
        let mut tokens = vec![
            Token::SubtypeOpen,
            Token::Ident("exact_spl_sur".into()),
            Token::Ident("nubs".into()),
            Token::Long(1),
            Token::Long(1),
        ];
        tokens.extend([
            Token::Enum(0),
            Token::Enum(0),
            Token::Enum(0),
            Token::Enum(0),
            Token::Long(2),
            Token::Long(2),
        ]);
        for _ in 0..2 {
            tokens.extend([
                Token::Double(0.0),
                Token::Long(1),
                Token::Double(1.0),
                Token::Long(1),
            ]);
        }
        for point in [[0.0, 0.0, z], [1.0, 0.0, z], [0.0, 1.0, z], [1.0, 1.0, z]] {
            tokens.extend(point.map(Token::Double));
        }
        tokens.push(Token::SubtypeClose);
        Record {
            index,
            offset,
            len: 0,
            name: "spline-surface".into(),
            tokens: tokens.into(),
        }
    }
    let archive = cadmpeg_f3d_native::history_records::archive::HistoricalRecordArchive::from([
        (20, definition(9, 100, 0.0)),
        (10, definition(1, 200, 1.0)),
    ]);
    let table = archive_subtypes(&archive, None);
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    for (reference, expected_z) in [(0, 0.0), (1, 10.0)] {
        let tokens = [
            Token::SubtypeOpen,
            Token::Ident("ref".into()),
            Token::Long(reference),
            Token::SubtypeClose,
        ];
        let surface = cadmpeg_asm::nurbs::core::surface_cache_resolving_refs(
            &ctx,
            &tokens,
            &table,
            cadmpeg_asm::nurbs::core::SurfaceCacheFit::OnConstruction,
        )
        .unwrap()
        .unwrap();
        assert_eq!(surface.pole(0, 0).unwrap().get().z, expected_z);
    }
}
#[test]
fn a_read_kind_serializes_no_native_record() {
    use cadmpeg_core::decode::{test_support::charged_at, ResourceDimension};

    let bytes = carrier_bytes(RefWidth::Eight);
    let ((kinds, _), serialized) = charged_at(
        ResourceDimension::RetainedBytes,
        "serialize native record",
        || run(&bytes, RefWidth::Eight, 12, (1, MAX_HISTORY_BODY_WORK)),
    );
    assert_eq!(kinds, [solid()]);
    assert_eq!(serialized, 0);
}

#[test]
fn t3_derived_base_snapshots_rebuilds_tier2_evicted_pooled_archive_and_skips_unavailable() {
    let bytes = carrier_bytes(RefWidth::Four);
    let arena = DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default()).unwrap();
    let pool = Arc::new(HistoryArchivePool::new());
    let (history, key) = decode_history(&ctx, &pool, &bytes, RefWidth::Four);

    // Force Tier-2 eviction to EvictedArchiveReceipt before read_kinds runs!
    assert!(pool.evict_tier2_key(key));
    let receipt = pool
        .evicted_receipt(key)
        .expect("archive must sit in Tier-2 EvictedArchiveReceipt");
    assert_eq!(receipt.key, key);
    assert_eq!(pool.stats().resident_archives, 0);

    let wants = [
        // Source 0 is Unavailable -> silently skipped (0 losses, 0 results)
        want(0, 0, 12, 1),
        // Source 1 is Pooled(key) (evicted!) -> transparently rebuilt with same ArchiveKey
        want(1, 1, 12, 1),
        want(2, 1, 13, 1),
    ];
    let work = WorkBudget::new(MAX_HISTORY_BODY_WORK);
    let mut losses = Vec::new();
    let usage_before = ctx.usage();
    let kinds = read_kinds(
        &ctx,
        &pool,
        (
            &[&history, &history],
            &[
                ArchiveAvailability::Unavailable,
                ArchiveAvailability::Pooled(key),
            ],
        ),
        (
            |_| {
                Ok(cadmpeg_asm::asm_header::parse(&bytes)
                    .map(|header| (header.metadata, bytes.len())))
            },
            |_| Ok(Arc::from(bytes.as_slice())),
        ),
        &wants,
        &work,
        &mut losses,
    )
    .unwrap();
    assert!(
        losses.is_empty(),
        "Unavailable must skip silently: {losses:?}"
    );
    assert_eq!(kinds, [(1, BodyKind::Solid), (2, BodyKind::Solid)]);
    assert_eq!(
        pool.stats().tier2_rebuilds,
        1,
        "evicted Pooled(key) must rebuild exactly once"
    );
    assert_eq!(
        ctx.usage().entities,
        usage_before.entities,
        "Tier-2 rebuild and scratch decode must charge zero permanent entities on ctx"
    );
}

#[test]
fn t3_fallback_records_single_allowance_use_and_legacy_availability_decodes_base_snapshots() {
    let bytes = carrier_bytes(RefWidth::Four);
    let arena = DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default()).unwrap();
    let pool = Arc::new(HistoryArchivePool::new());

    // 1. Tight retained allowance causes Skipped fallback: must record Event::AllowanceUse
    //    EXACTLY ONCE (zero duplicate AllowanceUse!) and leave shared pool untouched.
    let local_arena = DecodeArena::new();
    let local = ctx.checkpoint().resume(&local_arena);
    let mut tiny_retained = 1_u64;
    let shared_pool = std::sync::atomic::AtomicU64::new(1024);
    let work = WorkBudget::new(1 << 20);
    let (skipped_history, skipped_key) = super::super::decode_with_budget_from_pool(
        &local,
        &bytes,
        ("", "test"),
        RefWidth::Four,
        0,
        None,
        &pool,
        &mut super::super::BindingBudget {
            retained: &mut tiny_retained,
            work: &work,
            pool: Some(&shared_pool),
            workers: 1,
        },
    )
    .unwrap()
    .unwrap();
    assert!(skipped_history.binding_budget_exceeded);
    assert!(skipped_key.is_none());
    assert_eq!(
        shared_pool.load(std::sync::atomic::Ordering::Relaxed),
        1024,
        "skipped fallback must not transiently debit shared retained pool"
    );
    let skipped_trace = format!("{:?}", local.take_trace());
    assert_eq!(
        skipped_trace.matches("AllowanceUse").count(),
        1,
        "skipped fallback must record Event::AllowanceUse exactly once: {skipped_trace}"
    );

    // 2. Fallback-decoded history (with cached_record_archive and no pooled ArchiveKey)
    //    decodes derived base snapshots cleanly via ArchiveAvailability::Legacy.
    let framing = cadmpeg_f3d_native::history_records::framing::HistoryFraming::scan(
        &bytes,
        RefWidth::Four,
        0,
    );
    let mut compact = super::super::compact::read_states_compact(
        &ctx,
        &bytes,
        "test",
        RefWidth::Four,
        &framing,
        1,
        true,
    )
    .unwrap();
    let cached = compact
        .archive(&ctx, &bytes, RefWidth::Four)
        .unwrap()
        .expect("compact fallback produces legacy CachedRecordArchive");
    let mut fallback_history = AsmHistory::new(
        framing.history_id("test"),
        u64::try_from(framing.history_offset()).unwrap(),
        framing.preamble(&bytes, RefWidth::Four),
        false,
        compact.headers,
    );
    fallback_history.changes = compact.views;
    fallback_history.cache_record_archive(cached);
    let cached = fallback_history
        .cached_record_archive()
        .expect("fallback history holds legacy record archive");
    let wants = [want(0, 0, 12, 1), want(1, 0, 13, 1)];
    let mut losses = Vec::new();
    let kinds = read_kinds(
        &ctx,
        &pool,
        (&[&fallback_history], &[ArchiveAvailability::Legacy(cached)]),
        (
            |_| {
                Ok(cadmpeg_asm::asm_header::parse(&bytes)
                    .map(|header| (header.metadata, bytes.len())))
            },
            |_| Ok(Arc::from(bytes.as_slice())),
        ),
        &wants,
        &WorkBudget::new(MAX_HISTORY_BODY_WORK),
        &mut losses,
    )
    .unwrap();
    assert!(losses.is_empty(), "{losses:?}");
    assert_eq!(kinds, [(0, BodyKind::Solid), (1, BodyKind::Solid)]);
}
