// SPDX-License-Identifier: Apache-2.0

use super::super::{COMPANION_TYPE_GUID, RESULTS_TYPE_GUID, TIMESTAMPS_TYPE_GUID};
use super::{read, scope_records, AssumedBlocks, Block, ScopeBlocks};
use crate::design::decode::meta::decode_feature_timelines;
use crate::design::test_support::design_type;
use crate::records::entity_header::DesignTimelineItemHistory;
use crate::test_support::record_archive::RecordArchive;
use crate::test_support::zip_fixture::with_scan;
use crate::test_support::{lp_utf16, optional_reference};

const SCOPE: &str = super::SCOPE_BASE_TYPE_GUID;
const KEY: &str = "0f8fad5b-d9cb-469f-a165-70867728950e";
const TARGET_TYPE: &str = "074F9459-89C2-4B7D-8AB4-DCE67AE944FE";
const CLASS: &str = "D3DC9613-9714-4DBE-99C4-0A76DB3327F1";
const MIDDLE: &str = "BADF6309-013D-48F0-9AB0-0C05FB086CF4";

/// The members of one block before its state bytes.
#[derive(Clone)]
struct Stored<'a> {
    state: u32,
    kind: &'a str,
    label: &'a str,
    members: &'a [u32],
    associated: &'a [Option<u32>],
    typed: bool,
}

const PLAIN: Stored<'_> = Stored {
    state: 5,
    kind: "RemoveInstance",
    label: "",
    members: &[],
    associated: &[],
    typed: false,
};

impl Stored<'_> {
    fn reference(&self, bytes: &mut Vec<u8>, target: Option<u32>) {
        match target {
            None => bytes.push(0),
            Some(target) => {
                optional_reference(bytes, u64::from(target), self.typed.then_some(TARGET_TYPE));
            }
        }
    }

    fn bytes(&self, key_zeros: usize) -> Vec<u8> {
        let mut bytes = vec![0; 19];
        lp_utf16(&mut bytes, KEY);
        bytes.resize(bytes.len() + key_zeros, 0);
        bytes.extend_from_slice(&u32::try_from(self.members.len()).unwrap().to_le_bytes());
        for member in self.members {
            self.reference(&mut bytes, Some(*member));
        }
        bytes.extend_from_slice(&self.state.to_le_bytes());
        lp_utf16(&mut bytes, self.kind);
        bytes.extend_from_slice(&1_u32.to_le_bytes());
        bytes.extend_from_slice(&0_u32.to_le_bytes());
        lp_utf16(&mut bytes, self.label);
        bytes.extend_from_slice(&u32::try_from(self.associated.len()).unwrap().to_le_bytes());
        for member in self.associated {
            self.reference(&mut bytes, *member);
        }
        bytes
    }

    /// The members of a record whose tail stores the preceding state 4 and
    /// the no-result flag `no_result`.
    fn record(&self, key_zeros: usize, no_result: u8) -> Vec<u8> {
        let mut bytes = self.bytes(key_zeros);
        bytes.extend_from_slice(&[0; 3]);
        optional_reference(&mut bytes, 40, None);
        bytes.push(0);
        bytes.extend_from_slice(&4_u32.to_le_bytes());
        bytes.extend_from_slice(&7_u32.to_le_bytes());
        bytes.extend_from_slice(&0.25_f64.to_le_bytes());
        bytes.extend_from_slice(&7_u32.to_le_bytes());
        optional_reference(&mut bytes, 41, None);
        bytes.extend_from_slice(&[1, no_result, 0]);
        optional_reference(&mut bytes, 42, None);
        bytes.extend_from_slice(&[0, 0]);
        bytes
    }
}

#[test]
fn the_version_of_the_scope_base_type_gives_the_zeros_after_the_key() {
    let row = |version| design_type(SCOPE, None, version, "Fusion", vec![]);
    let zeros = |types: &[_]| {
        ScopeBlocks::new(types)
            .layout
            .map(|it| (it.version, it.key_zeros))
    };
    assert_eq!(zeros(&[row(1)]), Some((1, 1)));
    assert_eq!(zeros(&[row(3)]), Some((3, 3)));
    assert_eq!(zeros(&[row(4)]), Some((4, 3)));
    for version in [0, 2, 5] {
        assert_eq!(zeros(&[row(version)]), None, "{version}");
    }
    assert_eq!(zeros(&[row(4), row(4)]), None);
    assert_eq!(zeros(&[design_type(SCOPE, None, 4, "Body", vec![])]), None);
}

#[test]
fn a_block_states_its_current_state_and_its_associated_references() {
    let cases = [
        PLAIN,
        Stored {
            kind: "",
            members: &[11, 12],
            ..PLAIN
        },
        Stored {
            label: "Rib",
            associated: &[Some(9), None, Some(13)],
            ..PLAIN
        },
        Stored {
            typed: true,
            members: &[11],
            associated: &[Some(9)],
            ..PLAIN
        },
    ];
    for case in &cases {
        let associated = case.associated.iter().flatten().copied().map(u64::from);
        let associated = associated.collect::<Vec<_>>();
        for zeros in [1, 3] {
            let bytes = case.bytes(zeros);
            let block = Block {
                state: Some(5),
                associated: associated.clone(),
                other_references: case.typed || case.associated.contains(&None),
            };
            assert_eq!(read(&bytes, zeros), Some(block));
            assert_eq!(read(&bytes, 4 - zeros), None);
        }
    }
    let null = Stored {
        state: u32::MAX,
        ..PLAIN
    };
    let block = read(&null.bytes(3), 3).unwrap();
    assert_eq!((block.state, block.associated), (None, Vec::new()));
}

#[test]
fn a_block_ends_at_the_state_bytes_and_keeps_its_fixed_members() {
    let bytes = PLAIN.bytes(3);
    assert!(read(&bytes, 3).is_some());
    let ordinal = 19 + 4 + 72 + 3 + 4 + 4 + 4 + 28;
    for (name, at, value) in [
        ("a hyphen of the key", 19 + 4 + 2 * 8, b'0'),
        ("a zero after the key", 19 + 4 + 2 * 36, 1),
        ("a zero family ordinal", ordinal, 0),
        ("the word after the ordinal", ordinal + 4, 1),
    ] {
        let mut changed = bytes.clone();
        assert_ne!(changed[at], value, "{name}");
        changed[at] = value;
        assert_eq!(read(&changed, 3), None, "{name}");
    }
    let long = "x".repeat(super::TEXT_UNITS + 1);
    for (name, changed) in [
        (
            "a long label",
            Stored {
                label: &long,
                ..PLAIN
            },
        ),
        (
            "a long name",
            Stored {
                kind: &long,
                ..PLAIN
            },
        ),
        (
            "a control character",
            Stored {
                label: "a\u{7}",
                ..PLAIN
            },
        ),
        (
            "a reference to no record",
            Stored {
                members: &[0],
                ..PLAIN
            },
        ),
    ] {
        assert_eq!(read(&changed.bytes(3), 3), None, "{name}");
    }
    let mut longer = bytes.clone();
    longer.push(0);
    assert_eq!(read(&longer, 3), None);
    assert_eq!(read(&bytes[20..], 3), None);
}

#[test]
fn scope_records_are_the_records_of_the_types_that_reach_the_scope_base() {
    let mut table = vec![design_type(CLASS, Some(MIDDLE), 3, "Fusion", vec![7, 8])];
    assert!(scope_records(&table).is_empty());
    table.push(design_type(MIDDLE, Some(SCOPE), 1, "Fusion", vec![9]));
    assert_eq!(
        scope_records(&table),
        std::collections::HashSet::from([7, 8, 9])
    );
    let cycle = [
        design_type(CLASS, Some(SCOPE), 1, "Fusion", vec![7]),
        design_type(SCOPE, Some(CLASS), 1, "Fusion", vec![6]),
    ];
    assert_eq!(
        scope_records(&cycle),
        std::collections::HashSet::from([6, 7])
    );
}

#[test]
fn each_assumed_form_of_a_block_charges_a_loss() {
    let stored = |other: bool| Stored {
        associated: if other { &[None] } else { &[] },
        ..PLAIN
    };
    for (version, zeros, layout) in [
        (1, 1, Some("with one zero byte after the occurrence key")),
        (3, 3, Some("assumed to have the layout of version 4 (")),
        (4, 3, None),
    ] {
        for other in [false, true] {
            let blocks = ScopeBlocks::new(&[
                design_type(SCOPE, None, version, "Fusion", vec![]),
                design_type(CLASS, Some(SCOPE), 3, "Fusion", vec![7]),
            ]);
            let mut assumed = AssumedBlocks::default();
            let head = stored(other).bytes(zeros);
            assert!(blocks.history(7, &head, None, &mut assumed).is_some());
            assert!(blocks.history(8, &head, None, &mut assumed).is_none());
            let losses = assumed.losses("Design/BulkStream.dat");
            assert_eq!(
                losses.len(),
                usize::from(layout.is_some()) + usize::from(other)
            );
            for loss in &losses {
                assert_eq!(
                    loss.code,
                    crate::loss::F3dLossCode::HistoryStateInferred.kind()
                );
                assert!(loss.message.contains("timeline items 7 of"), "{loss:?}");
                assert!(loss.message.contains("DR-4533"), "{loss:?}");
            }
            if let Some(layout) = layout {
                assert!(losses[0].message.contains(layout), "{losses:?}");
            }
            if other {
                let last = losses.last().unwrap();
                assert!(last.message.starts_with("the null references"), "{last:?}");
            }
        }
    }
}

#[test]
fn a_timeline_item_states_the_history_of_its_block() {
    const RECORD: u32 = 700;
    let tails = |version: u32, base: &'static str, body: &[u8]| {
        let mut archive = RecordArchive::new();
        archive.append((CLASS, 3), 9, &[0; 4], &[]);
        archive.append((TARGET_TYPE, 1), 13, &[0; 4], &[]);
        archive.append((RESULTS_TYPE_GUID, 2), 40, &[0; 4], &[]);
        archive.append((COMPANION_TYPE_GUID, 1), 41, &[0; 4], &[]);
        archive.append((TIMESTAMPS_TYPE_GUID, 1), 42, &[0; 4], &[]);
        archive.append((CLASS, 3), RECORD, body, &[]);
        archive.derive(CLASS, base);
        archive.class(SCOPE, version, &[]);
        let bytes = archive.finish(&[], RECORD);
        with_scan(&bytes, |scan| {
            decode_feature_timelines(scan, &mut Vec::new()).unwrap()
        })
        .iter()
        .flat_map(|timeline| timeline.item_tails().to_vec())
        .map(|tail| (tail.record_index, tail.flags.no_result, tail.history))
        .collect::<Vec<_>>()
    };
    let stored = Stored {
        associated: &[Some(9), Some(RECORD), Some(13), Some(9)],
        ..PLAIN
    };
    let null = Stored {
        state: u32::MAX,
        ..stored.clone()
    };
    let history = |scope_base_version, state| {
        Some(DesignTimelineItemHistory {
            scope_base_version,
            state,
            associated_scopes: vec![9],
            previous_state: Some(4),
        })
    };
    let item = u64::from(RECORD);
    for (version, zeros) in [(1, 1), (3, 3), (4, 3)] {
        assert_eq!(
            tails(version, SCOPE, &stored.record(zeros, 1)),
            [(item, true, history(version, Some(5)))]
        );
        assert_eq!(
            tails(version, SCOPE, &null.record(zeros, 0)),
            [(item, false, history(version, None))]
        );
        assert_eq!(
            tails(version, MIDDLE, &null.record(zeros, 0)),
            [(item, false, None)]
        );
    }
    assert_eq!(tails(5, SCOPE, &null.record(3, 0)), [(item, false, None)]);
}
