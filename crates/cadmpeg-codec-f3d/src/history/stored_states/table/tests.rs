// SPDX-License-Identifier: Apache-2.0
//! A record table patched by board changes equals the table of its
//! revisions.

use cadmpeg_asm::sab::{Record, Token};

use super::{Identity, RecordTable};
use crate::history::binding::FastMap;
use crate::history::HistoricalRecordArchive;
use crate::history_records::{
    AsmBulletinBoard, AsmDeltaState, AsmEntityChange, AsmEntityChangeKind,
};

fn state(changes: Vec<AsmEntityChangeKind>) -> AsmDeltaState {
    AsmDeltaState {
        id: "history:state#1".into(),
        parent: "history".into(),
        byte_offset: 0,
        state_id: 1,
        version_flag: 1,
        state_flag: 0,
        previous_ref: None,
        next_ref: None,
        node_index: 1,
        partner_ref: None,
        owner_ref: 0,
        bulletin_boards: vec![AsmBulletinBoard {
            id: "history:board#1".into(),
            parent: "history".into(),
            byte_offset: 0,
            owner_ref: 0,
            number: 0,
            changes: changes
                .into_iter()
                .map(|kind| AsmEntityChange {
                    id: String::new().into(),
                    parent: String::new().into(),
                    byte_offset: 0,
                    kind,
                })
                .collect(),
        }],
        records: Vec::new(),
        transition: None,
    }
}

/// A record of slot `slot` at revision `revision` that refers to `targets`.
fn record(slot: i64, revision: i64, targets: &[i64]) -> Record {
    Record {
        index: usize::try_from(slot).unwrap(),
        name: "edge".into(),
        tokens: targets
            .iter()
            .map(|&target| Token::Ref(target))
            .chain([Token::Long(revision)])
            .collect::<Vec<_>>()
            .into(),
        offset: usize::try_from(revision).unwrap(),
        len: 1,
    }
}

fn identities(records: Option<&[Record]>) -> Option<Vec<Identity>> {
    records.map(|records| records.iter().map(Identity::of).collect())
}

/// A deterministic sequence in `0..bound`.
struct Sequence(u64);

impl Sequence {
    fn next(&mut self, bound: i64) -> i64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        i64::try_from((self.0 >> 33) % u64::try_from(bound).unwrap()).unwrap()
    }
}

/// Walks a history of `SLOTS` slots whose boards change up to three slots
/// each, and asserts at every third state that the patched table equals the
/// table of its revisions. A `rough` history has missing revisions,
/// revisions of other slots, and references to slots the table does not
/// hold. In a smooth one, records refer only to their own slot and to slot
/// 0, which every state holds. Returns the number of complete tables.
fn walk(seed: u64, rough: bool) -> usize {
    const SLOTS: i64 = 24;
    let mut sequence = Sequence(seed);
    let mut archive = HistoricalRecordArchive::new();
    let mut versions = FastMap::default();
    let mut revisions = 0..;
    let mut revise = |slot: i64, archive: &mut HistoricalRecordArchive, sequence: &mut Sequence| {
        let revision = revisions.next().unwrap();
        match (rough, sequence.next(10)) {
            (true, 0) => {}
            (true, 1) => {
                archive.insert(revision, record((slot + 1) % SLOTS, revision, &[]));
            }
            _ => {
                let targets = (0..sequence.next(4))
                    .map(|_| match (rough, sequence.next(5)) {
                        (_, 0) => slot,
                        (_, 1) => -1,
                        (true, _) => sequence.next(SLOTS + 4),
                        (false, _) => 0,
                    })
                    .collect::<Vec<_>>();
                archive.insert(revision, record(slot, revision, &targets));
            }
        }
        revision
    };
    for slot in 0..SLOTS {
        if slot == 0 || sequence.next(3) != 0 {
            let revision = revise(slot, &mut archive, &mut sequence);
            versions.insert(slot, revision);
        }
    }
    let mut table = RecordTable::default();
    let mut complete = 0;
    for step in 0..400 {
        if step % 3 == 0 {
            let patched = identities(table.records(&versions, &archive));
            let fresh =
                super::super::super::history_bodies::materialize_hashed_table(&versions, &archive);
            complete += usize::from(patched.is_some());
            assert_eq!(patched, identities(fresh.as_deref()), "step {step}");
        }
        let mut changes = Vec::new();
        for _ in 0..sequence.next(4) {
            let slot = sequence.next(SLOTS);
            if changes.iter().any(|change| {
                matches!(change,
                    AsmEntityChangeKind::Insert { new: at }
                    | AsmEntityChangeKind::Update { new: at, .. }
                    | AsmEntityChangeKind::Delete { old: at } if *at == slot)
            }) {
                continue;
            }
            match versions.entry(slot) {
                std::collections::hash_map::Entry::Occupied(entry) => {
                    if slot != 0 && sequence.next(2) == 0 {
                        entry.remove();
                        changes.push(AsmEntityChangeKind::Insert { new: slot });
                    } else {
                        let revision = revise(slot, &mut archive, &mut sequence);
                        *entry.into_mut() = revision;
                        changes.push(AsmEntityChangeKind::Update {
                            old: revision,
                            new: slot,
                        });
                    }
                }
                std::collections::hash_map::Entry::Vacant(entry) => {
                    entry.insert(revise(slot, &mut archive, &mut sequence));
                    changes.push(AsmEntityChangeKind::Delete { old: slot });
                }
            }
        }
        table.undo(&state(changes));
    }
    complete
}

#[test]
fn a_table_patched_by_the_boards_walked_equals_the_table_of_its_revisions() {
    for seed in 0..8 {
        assert!(walk(seed, false) > 0, "seed {seed} gives no complete table");
        walk(seed, true);
    }
}

#[test]
fn a_table_is_complete_again_once_the_slots_its_records_refer_to_return() {
    use AsmEntityChangeKind::{Delete, Insert, Update};
    let mut archive = HistoricalRecordArchive::new();
    archive.insert(10, record(0, 10, &[1]));
    archive.insert(11, record(1, 11, &[0, 1]));
    archive.insert(12, record(0, 12, &[2]));
    archive.insert(13, record(2, 13, &[]));
    let mut versions = FastMap::from_iter([(0, 10), (1, 11)]);
    let mut table = RecordTable::default();
    // Each step changes `versions`, then the walk undoes the board.
    let steps: [(i64, Option<i64>, AsmEntityChangeKind, bool); 6] = [
        (1, None, Insert { new: 1 }, false),
        (1, Some(11), Delete { old: 1 }, true),
        (0, Some(12), Update { old: 12, new: 0 }, false),
        (0, Some(10), Update { old: 10, new: 0 }, true),
        (1, Some(14), Update { old: 14, new: 1 }, false),
        (1, Some(11), Update { old: 11, new: 1 }, true),
    ];
    assert!(table.records(&versions, &archive).is_some());
    for (slot, revision, change, complete) in steps {
        match revision {
            Some(revision) => versions.insert(slot, revision),
            None => versions.remove(&slot),
        };
        table.undo(&state(vec![change]));
        let patched = identities(table.records(&versions, &archive));
        let fresh =
            super::super::super::history_bodies::materialize_hashed_table(&versions, &archive);
        assert_eq!(patched, identities(fresh.as_deref()), "{change:?}");
        assert_eq!(patched.is_some(), complete, "{change:?}");
    }
}
