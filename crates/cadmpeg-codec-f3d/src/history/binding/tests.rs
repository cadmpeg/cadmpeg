// SPDX-License-Identifier: Apache-2.0
use super::{decode_slots, sorted_slots, Binder, Slots, Statistics, MAX_HISTORY_BINDING_WORK};
use cadmpeg_asm::sab::{Record, Token};
use cadmpeg_core::decode::{work_units, DecodeArena, DecodeContext, DecodePolicy, WorkBudget};
use cadmpeg_f3d_native::history_records::archive::HistoricalRecordArchive;
use std::collections::BTreeMap;

fn record(slot: i64, name: &str, tokens: Vec<Token>) -> Record {
    cadmpeg_asm::test_support::sab::record(usize::try_from(slot).unwrap(), name, tokens)
}

fn refs(slot: i64, name: &str, fields: &[(usize, i64)]) -> Record {
    let mut tokens = vec![Token::Ref(-1); 12];
    for &(field, reference) in fields {
        tokens[field] = Token::Ref(reference);
    }
    record(slot, name, tokens)
}

fn fixture() -> BTreeMap<i64, Record> {
    let mut records = vec![
        refs(0, "asmheader", &[]),
        refs(1, "body", &[(3, 2)]),
        refs(2, "lump", &[(4, 3), (5, 1)]),
        refs(3, "shell", &[(5, 10), (7, 2)]),
    ];
    for (base, next, partner) in [(10, 20, 23), (20, -1, 13)] {
        records.extend([
            refs(
                base,
                "face",
                &[(3, next), (4, base + 2), (5, 3), (7, base + 1)],
            ),
            record(
                base + 1,
                "plane-surface",
                vec![
                    Token::Ref(-1),
                    Token::Position([0.0, 0.0, 0.0]),
                    Token::Vector3([0.0, 0.0, 1.0]),
                    Token::Vector3([1.0, 0.0, 0.0]),
                ],
            ),
            refs(base + 2, "loop", &[(4, base + 3), (5, base)]),
            refs(
                base + 3,
                "coedge",
                &[
                    (3, base + 3),
                    (4, base + 3),
                    (5, partner),
                    (6, base + 4),
                    (8, base + 2),
                ],
            ),
            refs(
                base + 4,
                "edge",
                &[(3, base + 5), (5, base + 5), (7, base + 3), (8, base + 7)],
            ),
            refs(base + 5, "vertex", &[(3, base + 4), (4, base + 6)]),
            record(
                base + 6,
                "point",
                vec![Token::Ref(-1), Token::Position([0.0, 0.0, 0.0])],
            ),
            record(
                base + 7,
                "straight-curve",
                vec![
                    Token::Ref(-1),
                    Token::Position([0.0, 0.0, 0.0]),
                    Token::Vector3([1.0, 0.0, 0.0]),
                ],
            ),
        ]);
    }
    records
        .into_iter()
        .map(|record| (i64::try_from(record.index).unwrap(), record))
        .collect()
}

fn ring(base: i64, face: i64, next: i64, partner: i64) -> [Record; 6] {
    [
        refs(base, "loop", &[(3, next), (4, base + 1), (5, face)]),
        refs(
            base + 1,
            "coedge",
            &[
                (3, base + 1),
                (4, base + 1),
                (5, partner),
                (6, base + 2),
                (8, base),
            ],
        ),
        refs(
            base + 2,
            "edge",
            &[(3, base + 3), (5, base + 3), (7, base + 1), (8, base + 5)],
        ),
        refs(base + 3, "vertex", &[(3, base + 2), (4, base + 4)]),
        record(
            base + 4,
            "point",
            vec![Token::Ref(-1), Token::Position([0.0, 0.0, 0.0])],
        ),
        record(
            base + 5,
            "straight-curve",
            vec![
                Token::Ref(-1),
                Token::Position([0.0, 0.0, 0.0]),
                Token::Vector3([1.0, 0.0, 0.0]),
            ],
        ),
    ]
}

fn holed_fixture() -> BTreeMap<i64, Record> {
    let mut records = fixture();
    set_ref(&mut records, 12, 3, 30);
    set_ref(&mut records, 20, 3, 50);
    for (face, next, partner, wall) in [(50, 80, 31, 30), (80, -1, 61, 60)] {
        records.extend(
            [
                refs(
                    face,
                    "face",
                    &[(3, next), (4, face + 2), (5, 3), (7, face + 1)],
                ),
                record(
                    face + 1,
                    "plane-surface",
                    vec![
                        Token::Ref(-1),
                        Token::Position([0.0, 0.0, 0.0]),
                        Token::Vector3([0.0, 0.0, 1.0]),
                        Token::Vector3([1.0, 0.0, 0.0]),
                    ],
                ),
            ]
            .into_iter()
            .chain(ring(face + 2, face, -1, partner))
            .chain(ring(wall, 10, if wall == 30 { 60 } else { -1 }, face + 3))
            .map(|record| (i64::try_from(record.index).unwrap(), record)),
        );
    }
    records
}

fn holed_change(change: impl FnOnce(&mut BTreeMap<i64, Record>) -> Slots) -> Statistics {
    let a = holed_fixture();
    let mut b = a.clone();
    let changed = change(&mut b);
    let stats = compare_step(&a, &b, &changed, None);
    assert!(stats.fallbacks.is_empty(), "{:?}", stats.fallbacks);
    stats
}

fn set_ref(records: &mut BTreeMap<i64, Record>, slot: i64, field: usize, reference: i64) {
    records.get_mut(&slot).unwrap().tokens.with_mut(|tokens| {
        tokens[field] = Token::Ref(reference);
    });
}

fn compare_step(
    a: &BTreeMap<i64, Record>,
    b: &BTreeMap<i64, Record>,
    changed: &Slots,
    saved_limit: Option<i64>,
) -> Statistics {
    let arena = DecodeArena::new();
    let policy = DecodePolicy::desktop();
    let mut bytes = Vec::new();
    if let Some(limit) = saved_limit {
        bytes.extend_from_slice(b"ASM BinaryFile8");
        bytes.extend_from_slice(&23100_u32.to_le_bytes());
        bytes.extend_from_slice(&[0; 12]);
        bytes.extend_from_slice(&u64::try_from(limit).unwrap().to_le_bytes());
        bytes.extend_from_slice(&[0; 8]);
    }
    let (ctx, _) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).unwrap();
    let mut archive: HistoricalRecordArchive = a
        .iter()
        .map(|(&slot, record)| (slot, record.clone()))
        .collect();
    let versions_a: BTreeMap<i64, i64> = a.keys().map(|&slot| (slot, slot)).collect();
    let versions_a_fast: cadmpeg_f3d_native::history_records::fast_map::FastMap<i64, i64> =
        versions_a.iter().map(|(&k, &v)| (k, v)).collect();
    let mut versions_b = BTreeMap::new();
    for (&slot, record) in b {
        let revision = if changed.contains(&slot) {
            slot + 1000
        } else {
            slot
        };
        archive.insert(revision, record.clone());
        versions_b.insert(slot, revision);
    }
    let versions_b_fast: cadmpeg_f3d_native::history_records::fast_map::FastMap<i64, i64> =
        versions_b.iter().map(|(&k, &v)| (k, v)).collect();
    let work = WorkBudget::new(MAX_HISTORY_BINDING_WORK);
    let mut binder = Binder::new(&archive, saved_limit, &work);
    let mut stats = Statistics::default();
    binder
        .update(&a.keys().copied().collect(), &versions_a_fast)
        .unwrap();
    binder.rebuild_units();
    let full_previous = binder.full(&ctx, &bytes, &mut stats).unwrap().unwrap();
    let mut previous = super::IndexedTopology::from(full_previous.clone());
    assert!(!full_previous.faces.is_empty());
    assert!(!full_previous.coedges.is_empty());
    let actual = binder
        .incremental(
            &ctx,
            &mut previous,
            changed,
            &versions_b_fast,
            &bytes,
            &mut stats,
        )
        .unwrap();
    let expected = decode_slots(
        &ctx,
        &binder.live,
        &binder.interner,
        &b.keys().copied().collect(),
        &bytes,
        &mut Statistics::default(),
        &WorkBudget::new(MAX_HISTORY_BINDING_WORK),
    )
    .unwrap();
    assert_eq!(actual.as_ref().map(|_| previous.materialize()), expected);
    if let Some(expected) = expected.as_ref() {
        let old_snapshot = || cadmpeg_f3d_native::history_records::AsmStateSnapshot {
            state_id: 1,
            topology: expected,
            versions: &versions_b,
        };
        let full_new_snapshot = || cadmpeg_f3d_native::history_records::AsmStateSnapshot {
            state_id: 2,
            topology: &full_previous,
            versions: &versions_a,
        };
        assert_eq!(
            super::transition_for_changes(
                1,
                &actual.as_ref().unwrap().0,
                &versions_b_fast,
                2,
                &actual.as_ref().unwrap().1,
                &versions_a_fast,
                changed,
            ),
            super::AsmHistoricalTransition::between(Some(old_snapshot()), full_new_snapshot()),
        );
    }
    stats
}

#[test]
fn face_insertion() {
    let mut a = fixture();
    let b = a.clone();
    for slot in 20..28 {
        a.remove(&slot);
    }
    set_ref(&mut a, 10, 3, -1);
    set_ref(&mut a, 13, 5, -1);
    let stats = compare_step(&a, &b, &sorted_slots((20..28).chain([10, 13])), None);
    assert!(stats.fallbacks.is_empty(), "{:?}", stats.fallbacks);
}

#[test]
fn signed_zero_is_a_content_change() {
    let a = fixture();
    let mut b = a.clone();
    b.get_mut(&16).unwrap().tokens = vec![Token::Ref(-1), Token::Position([-0.0, 0.0, 0.0])].into();
    let stats = compare_step(&a, &b, &Slots::from([16]), None);
    assert!(stats.fallbacks.is_empty(), "{:?}", stats.fallbacks);
    assert!(stats.decoded_records > a.len());
}

#[test]
fn hole_wall_change_decodes_only_its_loop() {
    let full = holed_fixture().len();
    let stats = holed_change(|b| {
        set_ref(b, 53, 5, -1);
        Slots::from([53])
    });
    assert!(stats.decoded_records - full < full / 2, "{stats:?}");
}

#[test]
fn loop_shared_with_another_face_chain_falls_back() {
    let mut a = holed_fixture();
    set_ref(&mut a, 82, 3, 60);
    let mut b = a.clone();
    set_ref(&mut b, 53, 5, -1);
    let stats = compare_step(&a, &b, &Slots::from([53]), None);
    assert_eq!(stats.fallbacks.get("shared-loop-chain"), Some(&1));
}

#[test]
fn unreached_record_with_cyclic_or_deep_subtype_reference_hits_nesting_limit() {
    let mut a = fixture();
    a.get_mut(&11).unwrap().tokens = vec![
        Token::SubtypeOpen,
        Token::Ident("example".into()),
        Token::SubtypeOpen,
        Token::Ident("ref".into()),
        Token::Long(1),
        Token::SubtypeClose,
        Token::SubtypeClose,
    ]
    .into();
    a.insert(
        40,
        record(
            40,
            "unused",
            vec![
                Token::SubtypeOpen,
                Token::Ident("inner".into()),
                Token::SubtypeClose,
            ],
        ),
    );
    let mut b = a.clone();
    b.insert(
        41,
        record(
            41,
            "unused",
            vec![
                Token::SubtypeOpen,
                Token::Ident("ref".into()),
                Token::Long(0),
                Token::SubtypeClose,
            ],
        ),
    );
    let bytes: Vec<u8> = Vec::new();
    let mut archive: HistoricalRecordArchive = a
        .iter()
        .map(|(&slot, record)| (slot, record.clone()))
        .collect();
    let versions_a: cadmpeg_f3d_native::history_records::fast_map::FastMap<i64, i64> =
        a.keys().map(|&slot| (slot, slot)).collect();
    let mut versions_b = cadmpeg_f3d_native::history_records::fast_map::FastMap::default();
    for (&slot, rec) in &b {
        let rev = if slot == 41 { 1041 } else { slot };
        archive.insert(rev, rec.clone());
        versions_b.insert(slot, rev);
    }
    let arena = DecodeArena::new();
    let mut policy = DecodePolicy::desktop();
    policy.limits.max_recursion_depth = 1;
    let (ctx, _) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).unwrap();
    let work = WorkBudget::new(MAX_HISTORY_BINDING_WORK);
    let mut binder = Binder::new(&archive, None, &work);
    let mut stats = Statistics::default();
    binder
        .update(&a.keys().copied().collect(), &versions_a)
        .unwrap();
    binder.rebuild_units();
    let full_previous = binder.full(&ctx, &bytes, &mut stats).unwrap().unwrap();
    let mut previous = super::IndexedTopology::from(full_previous);
    let err = binder
        .incremental(
            &ctx,
            &mut previous,
            &Slots::from([41]),
            &versions_b,
            &bytes,
            &mut stats,
        )
        .expect_err("incremental path must reject subtype nesting overflow");
    assert!(
        err.to_string().contains("RecursionDepth"),
        "unexpected error: {err}"
    );
}

fn append_subtype(records: &mut BTreeMap<i64, Record>, slot: i64, name: &str, index: i64) {
    let record = records.get_mut(&slot).unwrap();
    let mut tokens = record.tokens.to_vec();
    tokens.extend([
        Token::SubtypeOpen,
        Token::Ident(name.into()),
        Token::Long(index),
        Token::SubtypeClose,
    ]);
    record.tokens = tokens.into();
}

fn compare_step_with_source_subtypes(
    a: &BTreeMap<i64, Record>,
    b: &BTreeMap<i64, Record>,
    changed: &Slots,
) -> (Statistics, usize) {
    let mut archive: HistoricalRecordArchive = a.iter().map(|(&s, r)| (s, r.clone())).collect();
    for (&s, r) in b {
        archive.insert(s + 1000, r.clone());
    }
    let versions_a: super::FastMap<i64, i64> = a.keys().map(|&s| (s, s)).collect();
    let versions_b: super::FastMap<i64, i64> = b.keys().map(|&s| (s, s + 1000)).collect();
    let mut ordered_archive: Vec<_> = archive.values().collect();
    ordered_archive.sort_by_key(|r| (r.offset, r.index));
    let table = cadmpeg_asm::nurbs::toks::SubtypeTable::from_record_refs(&ordered_archive);
    let arena = DecodeArena::new();
    let policy = DecodePolicy::desktop();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let work = WorkBudget::new(MAX_HISTORY_BINDING_WORK);
    let mut binder = Binder::new(&archive, None, &work);
    binder.source_subtypes = Some(&table);
    binder
        .update(&a.keys().copied().collect(), &versions_a)
        .unwrap();
    binder.rebuild_units();
    assert_eq!(binder.resolution_changes(changed, &versions_b), *changed);
    let mut stats = Statistics::default();
    let mut previous =
        super::IndexedTopology::from(binder.full(&ctx, &[], &mut stats).unwrap().unwrap());
    let before_decoded = stats.decoded_records;
    binder
        .incremental(&ctx, &mut previous, changed, &versions_b, &[], &mut stats)
        .unwrap()
        .unwrap();
    let step_decoded = stats.decoded_records - before_decoded;
    let expected_records: Vec<&Record> = b
        .keys()
        .filter_map(|&slot| {
            binder
                .interner
                .get(slot)
                .and_then(|id| binder.live.table_get(id))
                .and_then(|rec| match rec {
                    super::LiveRec::Legacy(record) => Some(record),
                    super::LiveRec::Archive { .. } => None,
                })
        })
        .collect();
    let expected = super::decode_record_list(
        &ctx,
        &expected_records,
        &[],
        &super::DecodeSlotsEnv {
            header: None,
            work: &WorkBudget::new(MAX_HISTORY_BINDING_WORK),
            subtypes: Some(&table),
        },
        &mut Statistics::default(),
    )
    .unwrap();
    assert_eq!(Some(previous.materialize()), expected);
    (stats, step_decoded)
}

#[test]
fn source_definition_table_with_topology_change_matches_full_decode() {
    let mut a = fixture();
    append_subtype(&mut a, 17, "example", 0);
    append_subtype(&mut a, 21, "ref", 0);
    let mut b = a.clone();
    append_subtype(&mut b, 11, "inserted", 0);
    set_ref(&mut b, 13, 5, -1);
    let (stats, step_decoded) = compare_step_with_source_subtypes(&a, &b, &Slots::from([11, 13]));
    assert!(stats.fallbacks.is_empty(), "{:?}", stats.fallbacks);
    assert!(step_decoded < b.len(), "{step_decoded} >= {}", b.len());
}

#[test]
fn source_definition_table_rejects_deep_subtype_reference_and_invalid_ref() {
    let mut a = fixture();
    let mut b = a.clone();
    let mut chain = Vec::new();
    for i in 0..8_i64 {
        chain.push(Token::SubtypeOpen);
        chain.push(Token::Ident("chain".into()));
        chain.push(Token::SubtypeOpen);
        chain.push(Token::Ident("ref".into()));
        chain.push(Token::Long(i + 1));
        chain.push(Token::SubtypeClose);
        chain.push(Token::SubtypeClose);
    }
    chain.push(Token::SubtypeOpen);
    chain.push(Token::Ident("leaf".into()));
    chain.push(Token::SubtypeClose);
    let mut tokens = b.get(&11).unwrap().tokens.to_vec();
    tokens.extend(chain);
    b.get_mut(&11).unwrap().tokens = tokens.into();
    let mut archive: HistoricalRecordArchive = a.iter().map(|(&s, r)| (s, r.clone())).collect();
    archive.insert(1011, b[&11].clone());
    let versions_a: super::FastMap<i64, i64> = a.keys().map(|&s| (s, s)).collect();
    let mut versions_b = versions_a.clone();
    versions_b.insert(11, 1011);
    let mut ordered_archive: Vec<_> = archive.values().collect();
    ordered_archive.sort_by_key(|r| (r.offset, r.index));
    let table = cadmpeg_asm::nurbs::toks::SubtypeTable::from_record_refs(&ordered_archive);
    let arena = DecodeArena::new();
    let mut policy = DecodePolicy::desktop();
    policy.limits.max_recursion_depth = 3;
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let work = WorkBudget::new(MAX_HISTORY_BINDING_WORK);
    let mut binder = Binder::new(&archive, None, &work);
    binder.source_subtypes = Some(&table);
    binder
        .update(&a.keys().copied().collect(), &versions_a)
        .unwrap();
    binder.rebuild_units();
    let mut stats = Statistics::default();
    let mut previous =
        super::IndexedTopology::from(binder.full(&ctx, &[], &mut stats).unwrap().unwrap());
    let err = binder
        .incremental(
            &ctx,
            &mut previous,
            &Slots::from([11]),
            &versions_b,
            &[],
            &mut stats,
        )
        .expect_err("incremental path must reject subtype nesting overflow");
    assert!(
        err.to_string().contains("RecursionDepth"),
        "unexpected error: {err}"
    );

    set_ref(&mut a, 11, 0, -1);
    let mut bad = a.clone();
    set_ref(&mut bad, 11, 0, 9999);
    let mut bad_archive: HistoricalRecordArchive = a.iter().map(|(&s, r)| (s, r.clone())).collect();
    bad_archive.insert(1011, bad[&11].clone());
    let bad_versions_a: super::FastMap<i64, i64> = a.keys().map(|&s| (s, s)).collect();
    let mut bad_versions_b = bad_versions_a.clone();
    bad_versions_b.insert(11, 1011);
    let bad_work = WorkBudget::new(MAX_HISTORY_BINDING_WORK);
    let mut bad_binder = Binder::new(&bad_archive, None, &bad_work);
    bad_binder.source_subtypes = Some(&table);
    bad_binder
        .update(&a.keys().copied().collect(), &bad_versions_a)
        .unwrap();
    bad_binder.rebuild_units();
    assert!(bad_binder
        .plan_incremental(
            0,
            1,
            Slots::from([11]),
            &bad_versions_b,
            vec![(11, Some(1011))],
            MAX_HISTORY_BINDING_WORK,
        )
        .is_none());
}

#[test]
fn step_plans_stop_at_the_work_left() {
    let a = fixture();
    let mut b = a.clone();
    set_ref(&mut b, 10, 0, 40);
    b.insert(40, refs(40, "color-attrib", &[(4, 10)]));
    let changed = Slots::from([10, 40]);
    let mut archive: HistoricalRecordArchive = a.clone().into_iter().collect();
    archive.insert(110, b[&10].clone());
    archive.insert(40, b[&40].clone());
    let older: cadmpeg_f3d_native::history_records::fast_map::FastMap<i64, i64> =
        a.keys().map(|&slot| (slot, slot)).collect();
    let mut newer = older.clone();
    newer.extend([(10, 110), (40, 40)]);
    let diff = vec![(10, Some(110)), (40, Some(40))];
    let work = WorkBudget::new(MAX_HISTORY_BINDING_WORK);
    let binder = || {
        let mut binder = Binder::new(&archive, None, &work);
        binder.update(&a.keys().copied().collect(), &older).unwrap();
        binder.rebuild_units();
        binder
    };
    let plan = |left| {
        binder()
            .plan_incremental(1, 0, changed.clone(), &newer, diff.clone(), left)
            .unwrap()
    };
    let Ok(incremental @ super::ParallelStepPlan::Incremental { .. }) =
        plan(MAX_HISTORY_BINDING_WORK)
    else {
        panic!("expected an incremental plan")
    };
    let cost = incremental.work_cost().expect("incremental work cost");
    assert!(cost > 0);
    assert!(plan(cost).is_ok());
    assert!(plan(cost - 1).is_err());

    let full = binder();
    let cost = work_units(full.live.len());
    let replace = |left| full.replace_full_plan(1, 0, changed.clone(), "test", diff.clone(), left);
    assert!(matches!(
        replace(cost),
        Ok(super::ParallelStepPlan::ReplaceFull { records, .. }) if records.len() == full.live.len()
    ));
    assert!(replace(cost - 1).is_err());
}

#[test]
fn saved_container_before_later_body_binds_in_key_order() {
    let mut records = fixture();
    records.insert(100, refs(100, "body", &[]));
    let mut saved = records[&14].clone();
    saved.index = 40;
    records.insert(40, saved);
    let mut bytes = b"ASM BinaryFile8".to_vec();
    bytes.extend_from_slice(&23100_u32.to_le_bytes());
    bytes.extend_from_slice(&[0; 12]);
    bytes.extend_from_slice(&50_u64.to_le_bytes());
    bytes.extend_from_slice(&[0; 8]);
    let arena = DecodeArena::new();
    let policy = DecodePolicy::desktop();
    let (ctx, _) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).unwrap();
    let input: Vec<_> = records.values().cloned().collect();
    let decoded = crate::brep::decode_history_topology(
        &ctx,
        &input,
        &bytes,
        cadmpeg_f3d_native::ids::ID_FORMAT,
    )
    .unwrap();
    let topology = super::historical_topology_with_tags(&decoded)
        .unwrap()
        .unwrap();
    assert_eq!(topology.bodies, vec![1, 40, 100]);
    assert!(super::IndexedTopology::ordered(&topology));
    let versions: BTreeMap<i64, i64> = records.keys().map(|&slot| (slot, slot)).collect();
    let versions_fast: cadmpeg_f3d_native::history_records::fast_map::FastMap<i64, i64> =
        versions.iter().map(|(&k, &v)| (k, v)).collect();
    let snapshot = cadmpeg_f3d_native::history_records::AsmStateSnapshot {
        state_id: 1,
        topology: &topology,
        versions: &versions,
    };
    assert!(super::AsmHistoricalTransition::between(None, snapshot).is_some());
    assert!(super::transition_for_changes(
        1,
        &topology,
        &versions_fast,
        1,
        &topology,
        &versions_fast,
        &Slots::from([40]),
    )
    .is_some());
    let archive = records
        .iter()
        .map(|(&slot, record)| (slot, record.clone()))
        .collect();
    let work = WorkBudget::new(MAX_HISTORY_BINDING_WORK);
    let mut binder = Binder::new(&archive, Some(50), &work);
    binder
        .update(&records.keys().copied().collect(), &versions_fast)
        .unwrap();
    let full = binder
        .full(&ctx, &bytes, &mut Statistics::default())
        .unwrap()
        .unwrap();
    assert_eq!(full, topology);
}

#[test]
fn binding_work_cap_counts_decoded_records() {
    let records = fixture();
    let archive: HistoricalRecordArchive = records
        .iter()
        .map(|(&slot, record)| (slot, record.clone()))
        .collect();
    let versions = records.keys().map(|&slot| (slot, slot)).collect();
    let arena = DecodeArena::new();
    let policy = DecodePolicy::desktop();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    for (limit, binds) in [(records.len() - 1, false), (records.len(), true)] {
        let work = WorkBudget::new(limit);
        let mut binder = Binder::new(&archive, None, &work);
        binder
            .update(&records.keys().copied().collect(), &versions)
            .unwrap();
        let full = binder.full(&ctx, &[], &mut Statistics::default()).unwrap();
        assert_eq!(full.is_some(), binds, "limit {limit}");
        assert_eq!(work.exhausted(), !binds, "limit {limit}");
    }
}

#[test]
fn historical_curve_cache_uses_source_definition_indices() {
    let bytes =
        crate::test_support::smbh_curves_fixture::synthetic_geometry_with_consistent_exact_curve_smbh(
        );
    let arena = DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).unwrap();
    let mut records = cadmpeg_asm::test_support::sab::frame(
        &bytes,
        cadmpeg_asm::asm_header::record_stream_start(&bytes).unwrap(),
        cadmpeg_asm::asm_header::solved_record_limit(&bytes).unwrap(),
        cadmpeg_asm::kernel_header::RefWidth::Eight,
    )
    .unwrap();
    let source_subtypes = cadmpeg_asm::nurbs::toks::SubtypeTable::from_records(&records);
    let curve = records
        .iter_mut()
        .find(|record| record.index == 19)
        .unwrap();
    let open = curve
        .tokens
        .iter()
        .position(|token| matches!(token, Token::SubtypeOpen))
        .unwrap();
    let mut tokens = curve.tokens[..open].to_vec();
    tokens.extend([
        Token::SubtypeOpen,
        Token::Ident("ref".into()),
        Token::Long(0),
        Token::SubtypeClose,
    ]);
    curve.tokens = tokens.into();
    let archive: HistoricalRecordArchive = records
        .into_iter()
        .map(|record| (i64::try_from(record.index).unwrap(), record))
        .collect();
    let slots: Slots = sorted_slots(
        archive
            .values()
            .map(|record| i64::try_from(record.index).unwrap()),
    );
    let versions = slots.iter().map(|&slot| (slot, slot)).collect();
    let work = WorkBudget::new(MAX_HISTORY_BINDING_WORK);
    let mut binder = Binder::new(&archive, None, &work);
    binder.source_subtypes = Some(&source_subtypes);
    binder.update(&slots, &versions).unwrap();
    let topology = binder
        .full(&ctx, &bytes, &mut Statistics::default())
        .unwrap()
        .unwrap();
    let sample = topology
        .edge_samples
        .iter()
        .find(|sample| sample.edge == 10)
        .unwrap();
    assert_eq!(sample.interior, cadmpeg_ir::math::Point3::new(10., 10., 0.));
}

#[test]
fn dense_slot_interner_handles_sparse_and_negative_slots() {
    let mut records = fixture();
    let sparse_face = 5_000_000_i64;
    let neg_slot = -17_i64;
    let mut extra = refs(100, "face", &[(3, -1), (4, 102), (5, 3), (7, 101)]);
    extra.index = usize::try_from(sparse_face).unwrap();
    let archive: HistoricalRecordArchive = records
        .iter()
        .map(|(&s, r)| (s, r.clone()))
        .chain([(sparse_face, extra)])
        .collect();
    let work = WorkBudget::new(MAX_HISTORY_BINDING_WORK);
    let mut binder = Binder::new(&archive, None, &work);
    let ids = binder
        .intern_slots([neg_slot, 20, 10, sparse_face])
        .unwrap();
    assert_eq!(ids.len(), 4);
    assert!(binder.interner.has_overflow());
    assert_eq!(
        ids.iter()
            .map(|&id| binder.interner.slot(id))
            .collect::<Vec<_>>(),
        vec![neg_slot, 20, 10, sparse_face]
    );
    let versions: cadmpeg_f3d_native::history_records::fast_map::FastMap<i64, i64> =
        records.keys().map(|&s| (s, s)).collect();
    binder
        .update(&records.keys().copied().collect(), &versions)
        .unwrap();
    let mut mark = super::dense::MarkSet::with_capacity(binder.interner.len());
    mark.insert(binder.interner.get(20).unwrap());
    mark.insert(binder.interner.get(10).unwrap());
    assert_eq!(
        super::sorted_mark_i64(&mark, &binder.interner),
        vec![10, 20]
    );
    let ordered = super::sorted_mark_revisions(&mark, &binder.live, &binder.interner);
    assert_eq!(ordered, vec![10, 20]);
    let neg_a = binder.interner.intern(neg_slot).unwrap();
    let neg_b = binder.interner.intern(neg_slot).unwrap();
    assert_eq!(neg_a, neg_b);
    records.clear();
}

#[test]
fn mark_set_handles_generation_wraparound() {
    let mut set = super::dense::MarkSet::<super::dense::SlotId>::with_capacity(8);
    let id0 = super::dense::SlotId(0);
    let id3 = super::dense::SlotId(3);
    assert!(set.insert(id0));
    assert!(!set.insert(id0));
    assert!(set.insert(id3));
    assert!(set.contains(id0));
    assert!(set.contains(id3));
    set.set_gen_max();
    set.clear();
    assert!(set.is_empty());
    assert!(!set.contains(id0));
    assert!(!set.contains(id3));
    assert!(set.insert(id3));
    assert!(set.contains(id3));
    assert!(!set.contains(id0));
}

#[test]
fn over_budget_and_parallel_refusal_parity() {
    use cadmpeg_asm::history::{DeltaStateView, EntityChange};
    use cadmpeg_f3d_native::history_records::AsmDeltaState;

    let mut records = fixture();
    for slot in (4..10).chain(18..20) {
        records.insert(slot, record(slot, "unused", Vec::new()));
    }
    let active_count = 28_i64;
    let mut archive: HistoricalRecordArchive =
        records.iter().map(|(&s, r)| (s, r.clone())).collect();
    let mut archived_ids = Vec::new();
    let mut base_11 = records[&11].clone();
    base_11.index = 11;
    for i in 0..15_usize {
        let rev = 100 + i64::try_from(i).unwrap();
        archive.insert(rev, base_11.clone());
        archived_ids.push(rev);
    }
    let mut views = Vec::new();
    let mut states = Vec::new();
    for i in 0..16_usize {
        let node = i64::try_from(i).unwrap();
        let changes = if i < 15 {
            vec![EntityChange::Update {
                old: 100 + node,
                new: 11,
            }]
        } else {
            (1..active_count)
                .map(|slot| EntityChange::Insert { new: slot })
                .collect()
        };
        views.push(DeltaStateView {
            state_id: node + 1,
            node_index: node,
            previous_ref: i.checked_sub(1).map(|p| i64::try_from(p).unwrap()),
            next_ref: (i + 1 < 16).then(|| node + 1),
            changes,
            records: Vec::new(),
        });
        states.push(AsmDeltaState {
            id: format!("s{i}"),
            parent: String::new(),
            byte_offset: 0,
            state_id: node + 1,
            version_flag: 0,
            state_flag: 0,
            previous_ref: i.checked_sub(1).map(|p| i64::try_from(p).unwrap()),
            next_ref: (i + 1 < 16).then(|| node + 1),
            node_index: node,
            partner_ref: None,
            owner_ref: 0,
            bulletin_boards: Vec::new(),
            records: Vec::new(),
            transition: None,
        });
    }

    let subtypes = cadmpeg_asm::nurbs::toks::SubtypeTable::from_definitions(Vec::new());
    let env = super::ParallelBindEnv {
        source: super::BindSource::Legacy(&archive),
        active_count,
        archived_ids: &archived_ids,
        source_subtypes: &subtypes,
        header: None,
        saved_limit: None,
        bytes: &[],
        work: &WorkBudget::new(MAX_HISTORY_BINDING_WORK),
        workers: 2,
        started: crate::clock::Instant::now(),
    };
    let super::Planned::Fits { total_work, .. } = super::plan_steps(&views, &env) else {
        panic!("expected plans to fit within full work budget");
    };
    assert!(total_work >= records.len());

    let exact_work = WorkBudget::new(total_work);
    let exact_env = super::ParallelBindEnv {
        work: &exact_work,
        ..env
    };
    assert!(matches!(
        super::plan_steps(&views, &exact_env),
        super::Planned::Fits { .. }
    ));

    let tight_work = WorkBudget::new(total_work - 1);
    let tight_env = super::ParallelBindEnv {
        work: &tight_work,
        ..env
    };
    assert!(matches!(
        super::plan_steps(&views, &tight_env),
        super::Planned::OverBudget
    ));

    let cached = cadmpeg_f3d_native::history_records::CachedRecordArchive {
        archive,
        active_count,
        archived_ids,
        subtypes,
    };
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::desktop()).unwrap();
    let serial_work = WorkBudget::new(total_work - 1);
    let mut serial_states = states;
    let serial_stats = super::bind_with_views(
        &ctx,
        &mut serial_states,
        &views,
        &[],
        &cached,
        &serial_work,
        1,
    )
    .unwrap();
    assert!(serial_work.exhausted());
    assert!(serial_states.iter().all(|s| s.transition.is_none()));
    assert_eq!(serial_stats.decoded_records, 0);
}

#[test]
fn build_container_units_matches_serial_container_unit() {
    let mut records = BTreeMap::new();
    let mut versions = cadmpeg_f3d_native::history_records::fast_map::FastMap::default();
    let mut body_slots = Vec::new();
    for i in 0_i64..20 {
        let body = 1 + i * 10;
        let lump = body + 1;
        let shell = body + 2;
        records.insert(body, refs(body, "body", &[(0, lump)]));
        records.insert(lump, refs(lump, "lump", &[(3, shell), (5, body)]));
        records.insert(shell, refs(shell, "shell", &[(7, lump)]));
        versions.insert(body, body);
        versions.insert(lump, lump);
        versions.insert(shell, shell);
        body_slots.push(body);
    }
    let archive: cadmpeg_f3d_native::history_records::archive::HistoricalRecordArchive =
        records.into_iter().collect();
    let all_slots: Slots = sorted_slots(versions.keys().copied());
    let budget = cadmpeg_core::decode::WorkBudget::new(4096);
    let mut binder = super::Binder::new(&archive, None, &budget);
    binder.update(&all_slots, &versions).expect("init");
    let bodies: Vec<super::SlotId> = body_slots
        .iter()
        .map(|&slot| binder.interner.get(slot).expect("interned body"))
        .collect();
    let mut u_scratch = super::MarkSet::with_capacity(binder.interner.len());
    let mut p_scratch = Vec::new();
    let built = super::build_container_units(
        &binder.live,
        &binder.interner,
        &bodies,
        binder.saved_limit,
        &mut u_scratch,
        &mut p_scratch,
    );
    assert_eq!(built.len(), bodies.len());
    for (&body, unit) in bodies.iter().zip(&built) {
        let expected = super::container_unit(
            &binder.live,
            &binder.interner,
            body,
            binder.saved_limit,
            &mut u_scratch,
            &mut p_scratch,
        );
        let actual = unit.as_ref().expect("container unit");
        assert_eq!(actual.slots, expected.slots);
        assert_eq!(actual.shells, expected.shells);
        assert_eq!(actual.row_slots, expected.row_slots);
        assert_eq!(actual.kept_faces, expected.kept_faces);
    }
}

#[test]
fn plan_steps_parallel_matches_serial_and_handles_over_budget() {
    use cadmpeg_asm::history::{DeltaStateView, EntityChange};

    let active_count = 4_i64;
    let count = 28_usize;
    let mut records = BTreeMap::new();
    for slot in 0..active_count {
        records.insert(slot, refs(slot, "edge", &[]));
    }
    let mut views = Vec::with_capacity(count);
    let mut archived_ids = Vec::new();
    for i in 0..count {
        let node = i64::try_from(i).unwrap();
        let changes = if i + 1 < count {
            let rev = 100 + node;
            records.insert(rev, refs(1, "edge", &[]));
            archived_ids.push(rev);
            vec![EntityChange::Update { old: rev, new: 1 }]
        } else {
            (1..active_count)
                .map(|slot| EntityChange::Insert { new: slot })
                .collect()
        };
        views.push(DeltaStateView {
            state_id: node + 1,
            node_index: node,
            previous_ref: i.checked_sub(1).map(|p| i64::try_from(p).unwrap()),
            next_ref: (i + 1 < count).then(|| node + 1),
            changes,
            records: Vec::new(),
        });
    }
    let archive: cadmpeg_f3d_native::history_records::archive::HistoricalRecordArchive =
        records.into_iter().collect();
    let subtypes = cadmpeg_asm::nurbs::toks::SubtypeTable::from_records(&[]);
    let full_work = WorkBudget::new(MAX_HISTORY_BINDING_WORK);
    let env_serial = super::ParallelBindEnv {
        source: super::BindSource::Legacy(&archive),
        active_count,
        archived_ids: &archived_ids,
        source_subtypes: &subtypes,
        header: None,
        saved_limit: None,
        bytes: &[],
        work: &full_work,
        workers: 1,
        started: crate::clock::Instant::now(),
    };
    let env_par = super::ParallelBindEnv {
        workers: 4,
        ..env_serial
    };

    let super::Planned::Fits {
        plans: s_plans,
        stats: s_stats,
        total_work: s_work,
        ..
    } = super::plan_steps_serial(&views, &env_serial)
    else {
        panic!("serial plan must fit");
    };
    let super::Planned::Fits {
        plans: p_plans,
        stats: p_stats,
        total_work: p_work,
        ..
    } = super::plan_steps_parallel(&views, &env_par).expect("parallel plan must succeed")
    else {
        panic!("parallel plan must fit");
    };
    assert_eq!(p_plans.len(), s_plans.len());
    assert_eq!(p_work, s_work);
    assert_eq!(p_stats.full_records, s_stats.full_records);
    assert_eq!(p_stats.steps, s_stats.steps);
    for (p, s) in p_plans.iter().zip(&s_plans) {
        assert_eq!(p.work_cost(), s.work_cost());
        assert_eq!(p.decoded_record_count(), s.decoded_record_count());
    }

    let tight_work = WorkBudget::new(s_work - 1);
    let tight_env = super::ParallelBindEnv {
        work: &tight_work,
        ..env_par
    };
    assert!(matches!(
        super::plan_steps(&views, &tight_env),
        super::Planned::OverBudget
    ));
}

#[test]
fn t4_binder_archive_revisions_waves_and_binder_subtype_meta_parity_at_work_boundaries() {
    use crate::test_support::history_stream::DesignScale;
    use cadmpeg_asm::history::{
        ArchiveKey, ArchiveOutcome, ExecutionAuthority, MemoryLedger, RawSabArchive,
    };
    use cadmpeg_asm::kernel_header::RefWidth;
    use cadmpeg_f3d_native::history_records::framing::HistoryFraming;

    // 1. Verify binder_subtype_meta vs Subtypes::of parity on Ident("ref"), SubIdent("ref"),
    //    negative/malformed refs (None), and nested subtype definitions.
    let width = RefWidth::Eight;
    let mut sub_stream = Vec::new();
    cadmpeg_asm::test_support::carrier::put_header(&mut sub_stream, width);
    sub_stream[39] |= 1; // has_history flag
    cadmpeg_asm::test_support::carrier::put_plain(&mut sub_stream, width, "asmheader", &[]);
    // Record 1: spline with nested subtype definition + Ident("ref") + SubIdent("ref") + negative ref
    cadmpeg_asm::test_support::carrier::put_name(&mut sub_stream, "intcurve-curve");
    cadmpeg_asm::test_support::carrier::put_int(
        &mut sub_stream,
        width,
        cadmpeg_asm::test_support::carrier::REF,
        -1,
    );
    // Open nested definition `{ exact_int_cur ... }`
    sub_stream.push(0x0f); // SubtypeOpen
    cadmpeg_asm::test_support::carrier::put_name(&mut sub_stream, "exact_int_cur");
    // Open `{ ref 0 }` using Ident("ref")
    sub_stream.push(0x0f);
    cadmpeg_asm::test_support::carrier::put_name(&mut sub_stream, "ref");
    cadmpeg_asm::test_support::carrier::put_int(
        &mut sub_stream,
        width,
        cadmpeg_asm::test_support::carrier::INT,
        0,
    );
    sub_stream.push(0x10); // SubtypeClose
                           // Open `{ ref -5 }` using SubIdent("ref") -> malformed/negative None
    sub_stream.push(0x0f);
    sub_stream.push(0x0e); // SubIdent
    sub_stream.push(3);
    sub_stream.extend_from_slice(b"ref");
    cadmpeg_asm::test_support::carrier::put_int(
        &mut sub_stream,
        width,
        cadmpeg_asm::test_support::carrier::INT,
        -5,
    );
    sub_stream.push(0x10); // SubtypeClose
    sub_stream.push(0x10); // SubtypeClose outer def
    sub_stream.push(0x11); // Terminator
    cadmpeg_asm::test_support::carrier::put_name(&mut sub_stream, "Begin-of-ASM-History-Data");
    sub_stream.push(0x11);
    cadmpeg_asm::test_support::carrier::put_state(
        &mut sub_stream,
        width,
        (2, -1, -1, 0),
        &[(-1, 1)],
    );
    cadmpeg_asm::test_support::carrier::put_name(&mut sub_stream, "End-of-ASM-History-Section");
    sub_stream.push(0x11);

    let arena = DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(&sub_stream, &arena, &DecodePolicy::desktop()).unwrap();
    let ArchiveOutcome::Built(sub_raw) =
        RawSabArchive::build(&ctx, ArchiveKey::new(41), &sub_stream, width).unwrap()
    else {
        panic!("subtype stream must build RawSabArchive");
    };
    let sub_lease = sub_raw.lease(&sub_stream).unwrap();
    let ledger = MemoryLedger::unlimited();
    let key1 = sub_raw.record_key(1).unwrap();
    let meta = sub_raw.binder_subtype_meta(key1);
    let mat = sub_lease
        .materialize_as(key1, &ledger, ExecutionAuthority::GlobalCoordinator)
        .unwrap();
    let legacy = super::Subtypes::of(mat.as_record());
    assert_eq!(
        meta.definitions
            .iter()
            .map(|&p| usize::try_from(p).unwrap())
            .collect::<Vec<_>>(),
        legacy.definitions
    );
    assert_eq!(
        meta.references
            .iter()
            .map(|r| r.map(|v| usize::try_from(v).unwrap()))
            .collect::<Vec<_>>(),
        legacy.references.as_ref()
    );
    assert!(meta.references.contains(&Some(0)));
    assert!(meta.references.contains(&None));

    // 2. Verify ParallelStepPlan/ParallelContainerPlan ArchiveRevisions + BoundRevisions
    //    wave execution parity against legacy bind_with_views across workers=1 and workers=4
    //    and exact WorkBudget boundaries!
    let bytes = DesignScale {
        states: 16,
        bodies: 16,
        faces_per_body: 6,
        updates_per_state: 2,
    }
    .history_smbh();
    let (ctx, _) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).unwrap();
    let framing = HistoryFraming::scan(&bytes, width, 0);
    let mut compact = crate::history::compact::read_states_compact(
        &ctx, &bytes, "test", width, &framing, 1, true,
    )
    .unwrap();
    let legacy_cached = compact.archive(&ctx, &bytes, width).unwrap().unwrap();
    let base_headers = compact.headers;
    let views = compact.views;

    let ArchiveOutcome::Built(raw) =
        RawSabArchive::build(&ctx, ArchiveKey::new(42), &bytes, width).unwrap()
    else {
        panic!("history stream must build RawSabArchive");
    };
    let lease = raw.lease(&bytes).unwrap();

    // Verify foreign archive cannot bind ArchiveRevisions from `raw`.
    let batch = raw.validate_batch(&[0, 1]).unwrap();
    assert!(lease.bind(&batch).is_some());
    assert!(sub_lease.bind(&batch).is_none());

    let run_legacy = |workers: usize, limit: usize| {
        let mut headers = base_headers.clone();
        let work = WorkBudget::new(limit);
        let a = DecodeArena::new();
        let (c, _) = DecodeContext::from_root_bytes(&bytes, &a, &DecodePolicy::desktop()).unwrap();
        let stats = super::bind_with_views(
            &c,
            &mut headers,
            &views,
            &bytes,
            &legacy_cached,
            &work,
            workers,
        )
        .unwrap();
        (
            headers,
            limit - work.remaining(),
            work.exhausted(),
            stats.steps,
        )
    };
    let run_archive = |workers: usize, limit: usize| {
        let mut headers = base_headers.clone();
        let work = WorkBudget::new(limit);
        let a = DecodeArena::new();
        let (c, _) = DecodeContext::from_root_bytes(&bytes, &a, &DecodePolicy::desktop()).unwrap();
        let stats = super::bind_with_archive(
            &c,
            &mut headers,
            &views,
            &lease,
            (&ledger, ExecutionAuthority::GlobalCoordinator),
            (&work, workers),
        )
        .unwrap();
        (
            headers,
            limit - work.remaining(),
            work.exhausted(),
            stats.steps,
        )
    };

    let (leg_headers, leg_used, leg_ex, leg_steps) = run_legacy(1, MAX_HISTORY_BINDING_WORK);
    assert!(leg_used > 0 && !leg_ex && leg_steps > 0);
    for workers in [1, 4] {
        let (arc_headers, arc_used, arc_ex, arc_steps) =
            run_archive(workers, MAX_HISTORY_BINDING_WORK);
        assert_eq!(
            arc_headers, leg_headers,
            "workers={workers} transitions mismatch"
        );
        assert_eq!(arc_used, leg_used, "workers={workers} work budget mismatch");
        assert_eq!(arc_ex, leg_ex);
        assert_eq!(arc_steps, leg_steps);

        // Exact work boundary succeeds; exact - 1 exhausts identically to legacy!
        let (exact_h, exact_u, exact_ex, _) = run_archive(workers, leg_used);
        assert_eq!(exact_h, leg_headers);
        assert_eq!(exact_u, leg_used);
        assert!(!exact_ex);

        let (short_leg_h, _, short_leg_ex, _) = run_legacy(workers, leg_used - 1);
        let (short_arc_h, _, short_arc_ex, _) = run_archive(workers, leg_used - 1);
        assert_eq!(
            short_arc_h, short_leg_h,
            "workers={workers} at exact-1 boundary"
        );
        assert_eq!(short_arc_ex, short_leg_ex);
        assert!(short_arc_ex);
    }
}
