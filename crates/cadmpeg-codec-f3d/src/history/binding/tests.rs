// SPDX-License-Identifier: Apache-2.0
use super::dense::DenseId;
use super::{decode_slots, Binder, Slots, Statistics, MAX_HISTORY_BINDING_WORK};
use crate::history_records::archive::HistoricalRecordArchive;
use cadmpeg_asm::sab::{Record, Token};
use cadmpeg_core::decode::{work_units, DecodeArena, DecodeContext, DecodePolicy, WorkBudget};
use std::collections::BTreeMap;

fn record(slot: i64, name: &str, tokens: Vec<Token>) -> Record {
    Record {
        index: usize::try_from(slot).unwrap(),
        name: name.into(),
        tokens: tokens.into(),
        offset: 0,
        len: 0,
    }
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

/// Face 10 gains inner loops 30 and 60, partnered with hole-wall faces 50 and 80.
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
    let versions_a_fast: crate::history_records::fast_map::FastMap<i64, i64> =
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
    let versions_b_fast: crate::history_records::fast_map::FastMap<i64, i64> =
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
        let old_snapshot = || crate::history_records::AsmStateSnapshot {
            state_id: 1,
            topology: expected,
            versions: &versions_b,
        };
        let full_new_snapshot = || crate::history_records::AsmStateSnapshot {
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

fn incremental_change(change: impl FnOnce(&mut BTreeMap<i64, Record>) -> Slots) {
    let a = fixture();
    let mut b = a.clone();
    let changed = change(&mut b);
    let stats = compare_step(&a, &b, &changed, None);
    assert!(stats.fallbacks.is_empty(), "{:?}", stats.fallbacks);
}

#[test]
fn face_insertion() {
    let mut a = fixture();
    let b = a.clone();
    // The older state inserts a face that is absent in the newer state.
    for slot in 20..28 {
        a.remove(&slot);
    }
    set_ref(&mut a, 10, 3, -1);
    set_ref(&mut a, 13, 5, -1);
    let stats = compare_step(&a, &b, &(20..28).chain([10, 13]).collect(), None);
    assert!(stats.fallbacks.is_empty(), "{:?}", stats.fallbacks);
}

#[test]
fn face_deletion() {
    incremental_change(|b| {
        for slot in 20..28 {
            b.remove(&slot);
        }
        set_ref(b, 10, 3, -1);
        set_ref(b, 13, 5, -1);
        (20..28).chain([10, 13]).collect()
    });
}

#[test]
fn neighbour_partner_change() {
    incremental_change(|b| {
        set_ref(b, 13, 5, -1);
        Slots::from([13])
    });
}

#[test]
fn carrier_update() {
    incremental_change(|b| {
        b.get_mut(&11).unwrap().tokens = vec![
            Token::Ref(-1),
            Token::Position([1.0, 2.0, 3.0]),
            Token::Vector3([0.0, 0.0, 1.0]),
            Token::Vector3([1.0, 0.0, 0.0]),
        ]
        .into();
        Slots::from([11])
    });
}

#[test]
fn restamped_records_enter_the_transition_without_decoding() {
    let a = fixture();
    let stats = compare_step(&a, &a, &Slots::from([11, 13, 14, 16]), None);
    assert!(stats.fallbacks.is_empty(), "{:?}", stats.fallbacks);
    assert_eq!(stats.decoded_records, a.len());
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
fn clean_multi_loop_face_splits_per_loop() {
    let a = holed_fixture();
    let archive = a
        .iter()
        .map(|(&slot, record)| (slot, record.clone()))
        .collect();
    let work = WorkBudget::new(MAX_HISTORY_BINDING_WORK);
    let mut binder = Binder::new(&archive, None, &work);
    binder
        .update(
            &a.keys().copied().collect(),
            &a.keys().map(|&s| (s, s)).collect(),
        )
        .unwrap();
    binder.rebuild_units();
    let face_10 = binder.interner.get(10).unwrap();
    let unit = &binder.units.faces[&face_10];
    assert_eq!(
        unit.chain
            .iter()
            .map(|&id| binder.interner.slot(id))
            .collect::<Vec<_>>(),
        vec![12, 30, 60]
    );
    assert_eq!(
        unit.parts
            .iter()
            .map(|&pid| binder.interner.slot(binder.units.part(pid).unwrap().anchor))
            .collect::<Vec<_>>(),
        vec![10, 12, 30, 60]
    );
    assert_eq!(
        unit.context
            .iter()
            .map(|&id| binder.interner.slot(id))
            .collect::<Slots>(),
        Slots::from([10, 11, 12, 30, 60])
    );
    assert!(binder
        .units
        .part(unit.parts[2])
        .unwrap()
        .slots
        .binary_search(&face_10)
        .is_err());
    let mut seed = super::dense::MarkSet::with_capacity(binder.units.slab.len());
    seed.insert(unit.parts[2]);
    let mut neighbours = super::dense::MarkSet::with_capacity(binder.units.slab.len());
    neighbours.clone_from(&seed);
    binder.units.neighbours_into(&seed, &mut neighbours);
    let neighbour_parts: super::Parts = neighbours
        .items()
        .iter()
        .map(|&pid| {
            let p = binder.units.part(pid).unwrap();
            (binder.interner.slot(p.face), binder.interner.slot(p.anchor))
        })
        .collect();
    assert_eq!(
        neighbour_parts,
        [(10, 30), (50, 50)].into_iter().collect::<super::Parts>()
    );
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
fn split_face_surface_change() {
    holed_change(|b| {
        b.get_mut(&11).unwrap().tokens = vec![
            Token::Ref(-1),
            Token::Position([1.0, 2.0, 3.0]),
            Token::Vector3([0.0, 0.0, 1.0]),
            Token::Vector3([1.0, 0.0, 0.0]),
        ]
        .into();
        Slots::from([11])
    });
}

#[test]
fn split_face_loops_sharing_a_curve() {
    holed_change(|b| {
        set_ref(b, 62, 8, 35);
        Slots::from([62])
    });
}

#[test]
fn split_face_chain_drops_a_loop() {
    holed_change(|b| {
        set_ref(b, 30, 3, -1);
        Slots::from([30])
    });
}

#[test]
fn split_face_chain_gains_a_loop() {
    let b = holed_fixture();
    let mut a = b.clone();
    set_ref(&mut a, 30, 3, -1);
    let stats = compare_step(&a, &b, &Slots::from([30]), None);
    assert!(stats.fallbacks.is_empty(), "{:?}", stats.fallbacks);
}

#[test]
fn split_face_loop_changes_owner() {
    holed_change(|b| {
        set_ref(b, 60, 5, 80);
        Slots::from([60])
    });
}

#[test]
fn split_face_deletion() {
    holed_change(|b| {
        for slot in (10..18).chain(30..36).chain(60..66) {
            b.remove(&slot);
        }
        set_ref(b, 3, 5, 20);
        for coedge in [23, 53, 83] {
            set_ref(b, coedge, 5, -1);
        }
        (10..18)
            .chain(30..36)
            .chain(60..66)
            .chain([3, 23, 53, 83])
            .collect()
    });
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
fn shell_face_chain_change() {
    incremental_change(|b| {
        set_ref(b, 3, 5, 20);
        Slots::from([3])
    });
}

#[test]
fn unreached_record_insertion_stays_incremental() {
    let a = fixture();
    let mut b = a.clone();
    b.insert(40, record(40, "unused", Vec::new()));
    let stats = compare_step(&a, &b, &Slots::from([40]), None);
    assert!(stats.fallbacks.is_empty(), "{:?}", stats.fallbacks);
}

#[test]
fn unreached_loop_deletion_stays_incremental() {
    let mut a = fixture();
    a.insert(40, refs(40, "loop", &[(4, 41), (5, 10)]));
    a.insert(
        41,
        refs(41, "coedge", &[(3, 41), (4, 41), (6, 14), (8, 40)]),
    );
    let mut b = a.clone();
    b.remove(&40);
    b.remove(&41);
    let stats = compare_step(&a, &b, &Slots::from([40, 41]), None);
    assert!(stats.fallbacks.is_empty(), "{:?}", stats.fallbacks);
}

#[test]
fn unreached_edge_on_a_walked_curve_falls_back() {
    let a = fixture();
    let mut b = a.clone();
    b.insert(40, refs(40, "edge", &[(3, 15), (5, 15), (8, 17)]));
    let stats = compare_step(&a, &b, &Slots::from([40]), None);
    assert_eq!(stats.fallbacks.get("uncovered-change"), Some(&1));
}

#[test]
fn unreached_record_with_a_subtype_reference_stays_incremental_and_admits() {
    let mut a = fixture();
    a.get_mut(&11).unwrap().tokens = vec![
        Token::SubtypeOpen,
        Token::Ident("example".into()),
        Token::SubtypeClose,
    ]
    .into();
    let mut b = a.clone();
    b.insert(
        40,
        record(
            40,
            "unused",
            vec![
                Token::SubtypeOpen,
                Token::Ident("ref".into()),
                Token::Long(0),
                Token::SubtypeClose,
            ],
        ),
    );
    let stats = compare_step(&a, &b, &Slots::from([40]), None);
    assert!(stats.fallbacks.is_empty(), "{:?}", stats.fallbacks);
    assert_eq!(stats.decoded_records, a.len() + 1);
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
    let versions_a: crate::history_records::fast_map::FastMap<i64, i64> =
        a.keys().map(|&slot| (slot, slot)).collect();
    let mut versions_b = crate::history_records::fast_map::FastMap::default();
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

#[test]
fn point_of_a_free_saved_edge_falls_back() {
    let mut a = fixture();
    a.extend([
        (30, refs(30, "edge", &[(3, 31), (5, 31), (8, 17)])),
        (31, refs(31, "vertex", &[(3, 30), (4, 32)])),
        (
            32,
            record(
                32,
                "point",
                vec![Token::Ref(-1), Token::Position([0.0, 0.0, 0.0])],
            ),
        ),
    ]);
    let mut b = a.clone();
    b.get_mut(&32).unwrap().tokens = vec![Token::Ref(-1), Token::Position([1.0, 0.0, 0.0])].into();
    let stats = compare_step(&a, &b, &Slots::from([32]), Some(40));
    assert_eq!(stats.fallbacks.get("uncovered-change"), Some(&1));
}

#[test]
fn changed_definition_with_uncovered_reference_stays_incremental_and_admits() {
    let mut a = fixture();
    a.insert(
        40,
        record(
            40,
            "unused",
            vec![
                Token::SubtypeOpen,
                Token::Ident("ref".into()),
                Token::Long(0),
                Token::SubtypeClose,
            ],
        ),
    );
    a.get_mut(&11).unwrap().tokens = vec![
        Token::SubtypeOpen,
        Token::Ident("example".into()),
        Token::SubtypeClose,
    ]
    .into();
    let mut b = a.clone();
    b.get_mut(&11).unwrap().tokens = vec![
        Token::SubtypeOpen,
        Token::Ident("other".into()),
        Token::SubtypeClose,
    ]
    .into();
    let stats = compare_step(&a, &b, &Slots::from([11]), None);
    assert!(stats.fallbacks.is_empty(), "{:?}", stats.fallbacks);
    assert!(stats.decoded_records > a.len());
}

#[test]
fn subset_reference_uses_unchanged_external_definition() {
    let mut a = fixture();
    a.insert(
        40,
        record(
            40,
            "unused",
            vec![
                Token::SubtypeOpen,
                Token::Ident("example".into()),
                Token::SubtypeClose,
            ],
        ),
    );
    a.get_mut(&11).unwrap().tokens = vec![
        Token::SubtypeOpen,
        Token::Ident("ref".into()),
        Token::Long(0),
        Token::SubtypeClose,
    ]
    .into();
    let mut b = a.clone();
    set_ref(&mut b, 13, 5, -1);
    let stats = compare_step(&a, &b, &Slots::from([13]), None);
    assert!(stats.fallbacks.is_empty(), "{:?}", stats.fallbacks);
}

#[test]
fn shared_attribute_falls_back() {
    let mut a = fixture();
    set_ref(&mut a, 1, 0, 40);
    set_ref(&mut a, 10, 0, 40);
    a.insert(40, record(40, "color-attrib", vec![Token::Ref(-1)]));
    let mut b = a.clone();
    set_ref(&mut b, 13, 5, -1);
    let stats = compare_step(&a, &b, &Slots::from([13]), None);
    assert_eq!(stats.fallbacks.get("global-dependency"), Some(&1));
}

#[test]
fn wire_change_falls_back() {
    let mut a = fixture();
    set_ref(&mut a, 3, 6, 30);
    a.extend([
        (30, refs(30, "wire", &[(4, 31)])),
        (31, refs(31, "coedge", &[(3, 31), (4, 31), (6, 32)])),
        (32, refs(32, "edge", &[(3, 15), (5, 15), (8, 17)])),
    ]);
    let mut b = a.clone();
    set_ref(&mut b, 32, 8, 27);
    let stats = compare_step(&a, &b, &Slots::from([32]), None);
    assert_eq!(stats.fallbacks.get("wire-change"), Some(&1));
}

#[test]
fn shell_change_outside_its_wire_links_stays_incremental() {
    let mut a = fixture();
    set_ref(&mut a, 3, 6, 30);
    a.extend([
        (30, refs(30, "wire", &[(4, 31), (5, 3)])),
        (31, refs(31, "coedge", &[(3, 31), (4, 31), (6, 32)])),
        (32, refs(32, "edge", &[(3, 15), (5, 15), (8, 17)])),
    ]);
    let mut b = a.clone();
    b.get_mut(&3).unwrap().tokens.with_mut(|tokens| {
        tokens[11] = Token::Long(1);
    });
    let stats = compare_step(&a, &b, &Slots::from([3]), None);
    assert_eq!(stats.fallbacks.get("wire-change"), None);
    assert!(
        stats
            .fallbacks
            .keys()
            .all(|reason| *reason == "container-complex-decode"),
        "{:?}",
        stats.fallbacks
    );
}

#[test]
fn shell_wire_link_change_falls_back() {
    let mut a = fixture();
    a.extend([
        (30, refs(30, "wire", &[(4, 31), (5, 3)])),
        (31, refs(31, "coedge", &[(3, 31), (4, 31), (6, 32)])),
        (32, refs(32, "edge", &[(3, 15), (5, 15), (8, 17)])),
    ]);
    let mut b = a.clone();
    set_ref(&mut b, 3, 6, 30);
    let stats = compare_step(&a, &b, &Slots::from([3]), None);
    assert_eq!(stats.fallbacks.get("wire-change"), Some(&1));
}

#[test]
fn saved_edge_ownership_falls_back() {
    let a = fixture();
    let mut b = a.clone();
    for slot in [20, 22, 23] {
        b.remove(&slot);
    }
    set_ref(&mut b, 10, 3, -1);
    set_ref(&mut b, 13, 5, -1);
    set_ref(&mut b, 24, 7, -1);
    let stats = compare_step(&a, &b, &Slots::from([10, 13, 20, 22, 23, 24]), Some(30));
    assert_eq!(stats.fallbacks.get("saved-edge-ownership"), Some(&1));
}

#[test]
fn empty_shell_falls_back_before_scratch_retention() {
    let a = fixture();
    let mut b = a.clone();
    b.insert(4, refs(4, "shell", &[(7, 2)]));
    set_ref(&mut b, 3, 3, 4);
    let stats = compare_step(&a, &b, &Slots::from([3, 4]), None);
    assert_eq!(stats.fallbacks.get("empty-shell"), Some(&1));
}

#[test]
fn subset_decode_failure_falls_back() {
    let a = fixture();
    let mut b = a.clone();
    b.get_mut(&16).unwrap().tokens = vec![Token::Position([f64::NAN, 0.0, 0.0])].into();
    let stats = compare_step(&a, &b, &Slots::from([16]), None);
    assert_eq!(stats.fallbacks.get("subset-decode"), Some(&1));
}

#[test]
fn container_decode_failure_falls_back() {
    let a = fixture();
    let mut b = a.clone();
    b.insert(
        40,
        record(
            40,
            "unknown-attrib",
            vec![
                Token::Ref(-1),
                Token::Long(0),
                Token::Ref(-1),
                Token::Ref(-1),
                Token::Ref(1),
                Token::Double(f64::NAN),
            ],
        ),
    );
    set_ref(&mut b, 1, 0, 40);
    let stats = compare_step(&a, &b, &Slots::from([1, 40]), None);
    assert_eq!(stats.fallbacks.get("container-decode"), Some(&1));
}

#[test]
fn container_with_incomplete_saved_edge_walk_falls_back() {
    let mut a = fixture();
    set_ref(&mut a, 14, 7, -1);
    let mut b = a.clone();
    set_ref(&mut b, 1, 5, 14);
    let stats = compare_step(&a, &b, &Slots::from([1]), Some(30));
    assert_eq!(stats.fallbacks.get("container-saved-edge"), Some(&1));
}

#[test]
fn inherited_attribute_insertion_updates_its_owner_unit() {
    incremental_change(|b| {
        b.insert(40, refs(40, "color-attrib", &[(4, 20)]));
        // A current attribute has an integer marker after the reserved ref.
        b.get_mut(&40).unwrap().tokens.with_mut(|tokens| {
            tokens[1] = Token::Long(0);
        });
        Slots::from([40])
    });
}

#[test]
fn orphan_container_falls_back() {
    let mut a = fixture();
    // This live shell is not owned by any body closure.
    a.insert(4, refs(4, "shell", &[(5, 10)]));
    let mut b = a.clone();
    set_ref(&mut b, 13, 5, -1);
    let stats = compare_step(&a, &b, &Slots::from([13]), None);
    assert_eq!(stats.fallbacks.get("orphan-container"), Some(&1));
}

#[test]
fn existing_saved_container_stays_incremental_for_unrelated_container_edit() {
    let mut a = fixture();
    a.insert(30, refs(30, "edge", &[(3, 15), (5, 15), (8, 17)]));
    let mut b = a.clone();
    set_ref(&mut b, 3, 5, 20);
    let stats = compare_step(&a, &b, &Slots::from([3]), Some(40));
    assert!(stats.fallbacks.is_empty(), "{:?}", stats.fallbacks);
}

#[test]
fn touched_saved_container_falls_back() {
    let mut a = fixture();
    a.insert(30, refs(30, "edge", &[(3, 15), (5, 15), (8, 17)]));
    let mut b = a.clone();
    // Editing the saved free edge re-adds it and falls back to a full re-decode.
    set_ref(&mut b, 30, 5, 25);
    let stats = compare_step(&a, &b, &Slots::from([30]), Some(40));
    assert_eq!(stats.fallbacks.get("saved-free-containers"), Some(&1));
}

#[test]
fn deleted_saved_free_edge_stays_incremental() {
    let mut a = fixture();
    a.insert(30, refs(30, "edge", &[(3, 15), (5, 15), (8, 17)]));
    let mut b = a.clone();
    b.remove(&30);
    let stats = compare_step(&a, &b, &Slots::from([30]), Some(40));
    assert_eq!(stats.fallbacks.get("saved-free-containers"), None);
    assert!(
        stats
            .fallbacks
            .keys()
            .all(|reason| *reason == "container-complex-decode"),
        "{:?}",
        stats.fallbacks
    );
}

#[test]
fn losing_face_admission_changes_saved_edge_ownership() {
    let a = fixture();
    let mut b = a.clone();
    set_ref(&mut b, 20, 5, -1);
    let stats = compare_step(&a, &b, &Slots::from([20]), Some(30));
    assert_eq!(stats.fallbacks.get("saved-edge-ownership"), Some(&1));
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

fn assert_reference_dirty(a: &BTreeMap<i64, Record>, b: &BTreeMap<i64, Record>, changed: &Slots) {
    let mut archive: HistoricalRecordArchive = a.iter().map(|(&s, r)| (s, r.clone())).collect();
    let versions_a = a.keys().map(|&s| (s, s)).collect();
    let versions_b = b
        .iter()
        .map(|(&s, r)| {
            archive.insert(s + 1000, r.clone());
            (s, s + 1000)
        })
        .collect();
    let work = WorkBudget::new(MAX_HISTORY_BINDING_WORK);
    let mut binder = Binder::new(&archive, None, &work);
    binder
        .update(&a.keys().copied().collect(), &versions_a)
        .unwrap();
    assert!(binder
        .resolution_changes(changed, &versions_b)
        .contains(&21));
}

#[test]
fn inserted_definition_dirties_unchanged_reference_outside_changed_face() {
    let mut a = fixture();
    set_ref(&mut a, 13, 5, -1);
    set_ref(&mut a, 23, 5, -1);
    append_subtype(&mut a, 17, "example", 0);
    append_subtype(&mut a, 21, "ref", 0);
    let mut b = a.clone();
    append_subtype(&mut b, 11, "inserted", 0);
    let changed = Slots::from([11]);
    assert_reference_dirty(&a, &b, &changed);
    let stats = compare_step(&a, &b, &changed, None);
    assert!(stats.fallbacks.is_empty(), "{:?}", stats.fallbacks);
}

#[test]
fn definition_content_change_dirties_unchanged_reference() {
    let mut a = fixture();
    append_subtype(&mut a, 11, "example", 0);
    append_subtype(&mut a, 21, "ref", 0);
    let mut b = a.clone();
    b.get_mut(&11).unwrap().tokens.with_mut(|tokens| {
        tokens[6] = Token::Long(1);
    });
    let changed = Slots::from([11]);
    assert_reference_dirty(&a, &b, &changed);
    let stats = compare_step(&a, &b, &changed, None);
    assert!(stats.fallbacks.is_empty(), "{:?}", stats.fallbacks);
}

#[test]
fn definition_reference_dependencies_propagate_between_records() {
    let mut a = fixture();
    append_subtype(&mut a, 11, "first", 0);
    append_subtype(&mut a, 17, "second", 0);
    append_subtype(&mut a, 17, "ref", 0);
    append_subtype(&mut a, 21, "ref", 1);
    let mut b = a.clone();
    b.get_mut(&11).unwrap().tokens.with_mut(|tokens| {
        tokens[6] = Token::Long(1);
    });
    let changed = Slots::from([11]);
    assert_reference_dirty(&a, &b, &changed);
    let stats = compare_step(&a, &b, &changed, None);
    assert!(stats.fallbacks.is_empty(), "{:?}", stats.fallbacks);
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
fn source_definition_table_keeps_a_definition_change_local() {
    let mut a = fixture();
    append_subtype(&mut a, 11, "example", 0);
    append_subtype(&mut a, 21, "ref", 0);
    let mut b = a.clone();
    b.get_mut(&11).unwrap().tokens.with_mut(|tokens| {
        tokens[6] = Token::Long(1);
    });
    let (stats, step_decoded) = compare_step_with_source_subtypes(&a, &b, &Slots::from([11]));
    assert!(stats.fallbacks.is_empty(), "{:?}", stats.fallbacks);
    assert!(step_decoded < b.len(), "{step_decoded} >= {}", b.len());
}

#[test]
fn source_definition_table_keeps_an_inserted_definition_local() {
    let mut a = fixture();
    set_ref(&mut a, 13, 5, -1);
    set_ref(&mut a, 23, 5, -1);
    append_subtype(&mut a, 17, "example", 0);
    append_subtype(&mut a, 21, "ref", 0);
    let mut b = a.clone();
    append_subtype(&mut b, 11, "inserted", 0);
    let (stats, step_decoded) = compare_step_with_source_subtypes(&a, &b, &Slots::from([11]));
    assert!(stats.fallbacks.is_empty(), "{:?}", stats.fallbacks);
    assert!(step_decoded < b.len(), "{step_decoded} >= {}", b.len());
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
    // Deep / cyclic subtype reference on a changed record must still fail admission.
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

    // Invalid forward reference in a changed record must fail planning cleanly.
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
fn face_attribute_change_keeps_container_membership_and_reads_current_records() {
    let a = fixture();
    let mut b = a.clone();
    set_ref(&mut b, 10, 0, 40);
    b.insert(40, refs(40, "color-attrib", &[(4, 10)]));
    b.get_mut(&40).unwrap().tokens.with_mut(|tokens| {
        tokens[1] = Token::Long(0);
    });
    let changed = Slots::from([10, 40]);
    let stats = compare_step(&a, &b, &changed, None);
    assert!(stats.fallbacks.is_empty(), "{:?}", stats.fallbacks);

    let mut archive: HistoricalRecordArchive = a.clone().into_iter().collect();
    archive.insert(110, b[&10].clone());
    archive.insert(40, b[&40].clone());
    let work = WorkBudget::new(MAX_HISTORY_BINDING_WORK);
    let mut binder = Binder::new(&archive, None, &work);
    let mut versions = a.keys().map(|&slot| (slot, slot)).collect();
    binder
        .update(&a.keys().copied().collect(), &versions)
        .unwrap();
    binder.rebuild_units();
    versions.extend([(10, 110), (40, 40)]);
    assert!(binder.keeps_container_links(&changed, &versions));
    let plan = binder
        .plan_incremental(
            1,
            0,
            changed,
            &versions,
            vec![(10, Some(110)), (40, Some(40))],
            MAX_HISTORY_BINDING_WORK,
        )
        .unwrap();
    let Ok(super::ParallelStepPlan::Incremental {
        container: super::ParallelContainerPlan::Fast { records, .. },
        ordered_container_keys,
        ..
    }) = plan
    else {
        panic!("expected a face edit with container rows")
    };
    let body_1 = binder.interner.get(1).unwrap();
    let mut cu_scratch = super::dense::MarkSet::with_capacity(binder.interner.len());
    let mut cu_pending = Vec::new();
    let expected_container = super::container_unit(
        &binder.live,
        &binder.interner,
        body_1,
        None,
        &mut cu_scratch,
        &mut cu_pending,
    );
    assert_eq!(
        ordered_container_keys,
        super::sorted_slice_i64(&expected_container.slots, &binder.interner)
    );
    assert_eq!(
        records
            .iter()
            .find(|record| record.index == 10)
            .unwrap()
            .ref_at(0),
        Some(40)
    );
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
    let older: crate::history_records::fast_map::FastMap<i64, i64> =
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
    let cost = incremental.work_cost();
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
fn container_membership_depends_on_face_links_and_incoming_owners() {
    let a = fixture();
    let mut archive: HistoricalRecordArchive = a.clone().into_iter().collect();
    for field in [3, 5, 7] {
        let mut b = a.clone();
        set_ref(&mut b, 10, field, -1);
        archive.insert(100 + i64::try_from(field).unwrap(), b[&10].clone());
    }
    archive.insert(40, refs(40, "lump", &[(5, 1)]));
    let work = WorkBudget::new(MAX_HISTORY_BINDING_WORK);
    let mut binder = Binder::new(&archive, None, &work);
    let mut versions = a.keys().map(|&slot| (slot, slot)).collect();
    binder
        .update(&a.keys().copied().collect(), &versions)
        .unwrap();
    binder.rebuild_units();
    for revision in [103, 105, 107] {
        versions.insert(10, revision);
        assert!(!binder.keeps_container_links(&Slots::from([10]), &versions));
    }
    versions.insert(10, 10);
    versions.insert(40, 40);
    assert!(!binder.keeps_container_links(&Slots::from([40]), &versions));
}

#[test]
fn container_owner_insertion_updates_closure_without_a_forward_link() {
    let a = fixture();
    let mut b = a.clone();
    b.insert(40, refs(40, "lump", &[(4, 3), (5, 1)]));
    set_ref(&mut b, 3, 7, 40);
    let stats = compare_step(&a, &b, &Slots::from([3, 40]), None);
    assert!(stats.fallbacks.is_empty(), "{:?}", stats.fallbacks);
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
    let decoded =
        crate::brep::decode_history_topology(&ctx, &input, &bytes, crate::ids::ID_FORMAT).unwrap();
    let topology = super::historical_topology_with_tags(&decoded)
        .unwrap()
        .unwrap();
    assert_eq!(topology.bodies, vec![1, 40, 100]);
    assert!(super::IndexedTopology::ordered(&topology));
    let versions: BTreeMap<i64, i64> = records.keys().map(|&slot| (slot, slot)).collect();
    let versions_fast: crate::history_records::fast_map::FastMap<i64, i64> =
        versions.iter().map(|(&k, &v)| (k, v)).collect();
    let snapshot = crate::history_records::AsmStateSnapshot {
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
    let slots: Slots = archive
        .values()
        .map(|record| i64::try_from(record.index).unwrap())
        .collect();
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
    // The quadratic poles (0,0), (10,20), (20,0) give C(1/2) = (10,10).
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
    // Sparse max_slot triggers overflow interning with direct_cap == 0.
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
    let versions: crate::history_records::fast_map::FastMap<i64, i64> =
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
    let ordered = super::sorted_mark_records(&mark, &binder.live, &binder.interner);
    assert_eq!(
        ordered.iter().map(|r| r.index).collect::<Vec<_>>(),
        vec![10, 20]
    );
    // Negative slot can be interned repeatedly to the same dense id.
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
fn part_slab_reuses_freed_ids_across_rebuilds() {
    let a = holed_fixture();
    let mut b = a.clone();
    // Dropping loop 30 forces face 10's split unit to drop parts for loops 30 and 60.
    set_ref(&mut b, 30, 3, -1);
    let mut archive: HistoricalRecordArchive = a.iter().map(|(&s, r)| (s, r.clone())).collect();
    archive.insert(1030, b[&30].clone());
    let work = WorkBudget::new(MAX_HISTORY_BINDING_WORK);
    let mut binder = Binder::new(&archive, None, &work);
    let versions_a: crate::history_records::fast_map::FastMap<i64, i64> =
        a.keys().map(|&s| (s, s)).collect();
    let mut versions_b = versions_a.clone();
    versions_b.insert(30, 1030);
    binder
        .update(&a.keys().copied().collect(), &versions_a)
        .unwrap();
    binder.rebuild_units();
    let initial_slab_len = binder.units.slab.len();
    assert!(binder.units.free_parts.is_empty());

    let prepared = binder
        .prepare_incremental(&Slots::from([30]), &versions_b)
        .unwrap();
    assert!(prepared.reason.is_none());
    // Freed part slots from the dropped loops are returned to the free list after expansion.
    assert!(!binder.units.free_parts.is_empty());
    assert!(binder.units.pending_free_parts.is_empty());
    let slab_after_drop = binder.units.slab.len();
    assert_eq!(slab_after_drop, initial_slab_len);

    // Restoring loop 30 reuses freed PartIds instead of growing the slab.
    let prepared_back = binder
        .prepare_incremental(&Slots::from([30]), &versions_a)
        .unwrap();
    assert!(prepared_back.reason.is_none());
    assert_eq!(binder.units.slab.len(), slab_after_drop);
}

#[test]
fn container_unit_merge_diff_and_single_body_borrow() {
    let a = fixture();
    let mut b = a.clone();
    // Face 10 attribute edit reuses container membership via single-body borrow fast path.
    set_ref(&mut b, 10, 0, 40);
    b.insert(40, refs(40, "color-attrib", &[(4, 10)]));
    b.get_mut(&40).unwrap().tokens.with_mut(|tokens| {
        tokens[1] = Token::Long(0);
    });

    // Step 2 adds a new shell slot 4 into body 1's closure, exercising container merge-diff.
    let mut c = b.clone();
    c.insert(4, refs(4, "shell", &[(7, 2)]));
    set_ref(&mut c, 3, 3, 4);

    let mut archive: HistoricalRecordArchive = a.iter().map(|(&s, r)| (s, r.clone())).collect();
    archive.insert(1010, b[&10].clone());
    archive.insert(40, b[&40].clone());
    archive.insert(1003, c[&3].clone());
    archive.insert(4, c[&4].clone());

    let work = WorkBudget::new(MAX_HISTORY_BINDING_WORK);
    let mut binder = Binder::new(&archive, None, &work);
    let versions_a: crate::history_records::fast_map::FastMap<i64, i64> =
        a.keys().map(|&s| (s, s)).collect();
    let mut versions_b = versions_a.clone();
    versions_b.extend([(10, 1010), (40, 40)]);
    let mut versions_c = versions_b.clone();
    versions_c.extend([(3, 1003), (4, 4)]);

    binder
        .update(&a.keys().copied().collect(), &versions_a)
        .unwrap();
    binder.rebuild_units();
    let body_1 = binder.interner.get(1).unwrap();

    let prep_borrow = binder
        .prepare_incremental(&Slots::from([10, 40]), &versions_b)
        .unwrap();
    assert!(prep_borrow.reason.is_none());
    assert!(matches!(
        prep_borrow.container,
        super::ContainerOutcome::Borrowed(id) if id == body_1
    ));
    assert!(prep_borrow.fast_containers);

    let prep_diff = binder
        .prepare_incremental(&Slots::from([3, 4]), &versions_c)
        .unwrap();
    assert_eq!(prep_diff.reason, Some("empty-shell"));
    let shell_4 = binder.interner.get(4).unwrap();
    assert!(binder.containers[&body_1].slots.contains(&shell_4));
    assert!(binder.container_reverse[shell_4.idx()].contains(&body_1));
    assert!(binder.orphan_containers.is_empty());
}

#[test]
fn global_dependency_predicates_match_oracle() {
    // Exercise non-attrib ref_at(0) owner (Predicate 4a) and free-vertex target (Predicate 3).
    let mut a = fixture();
    a.insert(40, refs(40, "unused-tag", &[(0, 11)]));
    a.insert(41, refs(41, "vertex", &[(4, 16)]));
    let mut b = a.clone();
    set_ref(&mut b, 13, 5, -1);
    let stats = compare_step(&a, &b, &Slots::from([13]), None);
    assert_eq!(stats.fallbacks.get("global-dependency"), Some(&1));

    // Free edge pointing to an attribute owned by face 10: covered by Predicate 4, not Predicate 2.
    let mut a2 = fixture();
    set_ref(&mut a2, 10, 0, 50);
    a2.insert(50, refs(50, "color-attrib", &[(4, 10)]));
    a2.insert(51, refs(51, "edge", &[(3, 50), (5, 50), (8, 17)]));
    let mut b2 = a2.clone();
    set_ref(&mut b2, 13, 5, -1);
    let stats2 = compare_step(&a2, &b2, &Slots::from([13]), None);
    assert_eq!(stats2.fallbacks.get("global-dependency"), Some(&1));
}

#[test]
fn over_budget_and_parallel_refusal_parity() {
    use crate::history_records::AsmDeltaState;
    use cadmpeg_asm::history::{DeltaStateView, EntityChange};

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
        archive: &archive,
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

    // Exact work budget fits; one less trips OverBudget early cutoff and exhausts budget.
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

    let cached = crate::history_records::CachedRecordArchive {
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
fn binder_update_ids_btreemap_maintains_sorted_definition_slots_and_counts() {
    let mut records = BTreeMap::new();
    for slot in [11_i64, 17, 21] {
        records.insert(slot, refs(slot, "edge", &[]));
    }
    append_subtype(&mut records, 17, "second", 0);
    append_subtype(&mut records, 11, "first", 0);
    append_subtype(&mut records, 21, "ref", 1);

    let archive: crate::history_records::archive::HistoricalRecordArchive =
        records.into_iter().collect();
    let versions: crate::history_records::fast_map::FastMap<i64, i64> =
        [(11, 11), (17, 17), (21, 21)].into_iter().collect();
    let budget = cadmpeg_core::decode::WorkBudget::new(1024);
    let mut binder = super::Binder::new(&archive, None, &budget);
    binder
        .update(&Slots::from([11, 17, 21]), &versions)
        .expect("initial update");
    assert_eq!(binder.definitions_len, 2);
    assert_eq!(
        binder.definitions.keys().copied().collect::<Vec<_>>(),
        [11, 17]
    );
    assert_eq!(
        binder.resolution_changes(&Slots::from([11]), &versions),
        Slots::from([11])
    );

    // Removing slot 11 definitions shrinks global definition count and invalidates ref offsets.
    let mut next_versions = versions;
    let mut stripped_archive = archive;
    stripped_archive.insert(111, refs(11, "edge", &[]));
    let mut binder = super::Binder::new(&stripped_archive, None, &budget);
    binder
        .update(&Slots::from([11, 17, 21]), &next_versions)
        .expect("init");
    next_versions.insert(11, 111);
    let affected = binder.resolution_changes(&Slots::from([11]), &next_versions);
    assert_eq!(affected, Slots::from([11, 21]));
    binder
        .update(&Slots::from([11]), &next_versions)
        .expect("remove defs");
    assert_eq!(binder.definitions_len, 1);
    assert_eq!(binder.definitions.keys().copied().collect::<Vec<_>>(), [17]);
}

#[test]
fn build_container_units_matches_serial_container_unit() {
    let mut records = BTreeMap::new();
    let mut versions = crate::history_records::fast_map::FastMap::default();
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
    let archive: crate::history_records::archive::HistoricalRecordArchive =
        records.into_iter().collect();
    let all_slots: Slots = versions.keys().copied().collect();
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
    let archive: crate::history_records::archive::HistoricalRecordArchive =
        records.into_iter().collect();
    let subtypes = cadmpeg_asm::nurbs::toks::SubtypeTable::from_records(&[]);
    let full_work = WorkBudget::new(MAX_HISTORY_BINDING_WORK);
    let env_serial = super::ParallelBindEnv {
        archive: &archive,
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
