// SPDX-License-Identifier: Apache-2.0

use super::{scope_records, Block, BlockForm};
use crate::design::decode::meta::decode_feature_timelines;
use crate::design::test_support::design_type;
use crate::records::entity_header::{DesignTimelineItemHistory, SegmentTypeData};
use crate::test_support::record_archive::RecordArchive;
use crate::test_support::zip_fixture::with_scan;
use crate::test_support::{lp_utf16, push_reference_u64, typed_local_reference};

const SCOPE: &str = super::SCOPE_BASE_TYPE_GUID;
const EVALUATION: &str = super::EVALUATION_BASE_TYPE_GUID;
const ITEM: &str = super::ITEM_BASE_TYPE_GUID;
const KEY: &str = "0f8fad5b-d9cb-469f-a165-70867728950e";
const TARGET_TYPE: &str = "074F9459-89C2-4B7D-8AB4-DCE67AE944FE";
const CLASS: &str = "D3DC9613-9714-4DBE-99C4-0A76DB3327F1";
const MIDDLE: &str = "BADF6309-013D-48F0-9AB0-0C05FB086CF4";
/// The specified versions of the scope, evaluation and item base types.
const VERSIONS: [[u32; 3]; 5] = [[1, 2, 1], [1, 3, 1], [3, 3, 1], [4, 3, 1], [4, 3, 2]];

fn rows([scope, evaluation, item]: [u32; 3]) -> Vec<SegmentTypeData> {
    vec![
        design_type(SCOPE, Some(EVALUATION), scope, "Fusion", vec![]),
        design_type(EVALUATION, Some(ITEM), evaluation, "Fusion", vec![]),
        design_type(ITEM, None, item, "Fusion", vec![]),
    ]
}

/// Members of one block that the versions do not select.
#[derive(Clone)]
struct Stored<'a> {
    state: u32,
    kind: &'a str,
    label: &'a str,
    members: &'a [u32],
    associated: &'a [Option<u32>],
    typed: bool,
    slot: Option<u32>,
    closing: Option<u32>,
    duration: f64,
    flags: [u8; 2],
}

const PLAIN: Stored<'_> = Stored {
    state: 5,
    kind: "RemoveInstance",
    label: "",
    members: &[],
    associated: &[],
    typed: false,
    slot: None,
    closing: None,
    duration: 0.25,
    flags: [0, 0],
};

impl Stored<'_> {
    fn reference(&self, bytes: &mut Vec<u8>, target: Option<u32>) {
        match target {
            None => bytes.push(0),
            Some(target) if self.typed => {
                typed_local_reference(bytes, u64::from(target), TARGET_TYPE);
            }
            Some(target) => push_reference_u64(bytes, u64::from(target)),
        }
    }

    /// The members of a record whose block has the versions `versions`.
    fn bytes(&self, versions: [u32; 3]) -> Vec<u8> {
        let mut bytes = vec![0; 19];
        lp_utf16(&mut bytes, KEY);
        bytes.resize(bytes.len() + if versions[0] == 1 { 1 } else { 3 }, 0);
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
        bytes.extend_from_slice(&[0; 3]);
        self.reference(&mut bytes, Some(40));
        if versions[0] == 4 {
            self.reference(&mut bytes, self.slot);
        }
        bytes.extend_from_slice(&4_u32.to_le_bytes());
        bytes.extend_from_slice(&7_u32.to_le_bytes());
        bytes.extend_from_slice(&self.duration.to_le_bytes());
        if versions[1] == 3 {
            bytes.extend_from_slice(&7_u32.to_le_bytes());
        }
        self.reference(&mut bytes, Some(41));
        if versions[2] == 2 {
            bytes.push(1);
        }
        bytes.extend_from_slice(&self.flags);
        self.reference(&mut bytes, Some(42));
        self.reference(&mut bytes, self.closing);
        bytes.push(0);
        bytes
    }
}

#[test]
fn each_version_set_selects_its_own_members() {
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
            closing: Some(9),
            ..PLAIN
        },
        Stored {
            typed: true,
            associated: &[Some(9)],
            closing: Some(9),
            flags: [1, 1],
            ..PLAIN
        },
    ];
    for versions in VERSIONS {
        for case in &cases {
            for slot in [None, Some(14)] {
                if slot.is_some() && versions[0] != 4 {
                    continue;
                }
                let bytes = Stored {
                    slot,
                    ..case.clone()
                }
                .bytes(versions);
                for other in VERSIONS {
                    let block = Block::read(&bytes, BlockForm::of(&rows(other)).unwrap());
                    let expected = (other == versions).then(|| Block {
                        state: Some(5),
                        previous_state: Some(4),
                        associated: case
                            .associated
                            .iter()
                            .flatten()
                            .copied()
                            .map(u64::from)
                            .collect(),
                        no_result: case.flags[0] == 1,
                    });
                    assert_eq!(block, expected, "{versions:?} as {other:?}");
                }
            }
        }
    }
}

#[test]
fn a_block_ends_its_record_and_keeps_its_fixed_members() {
    let versions = [4, 3, 2];
    let form = BlockForm::of(&rows(versions)).unwrap();
    let bytes = PLAIN.bytes(versions);
    assert!(Block::read(&bytes, form).is_some());
    let end = bytes.len();
    // The offsets from the end of a record without a closing reference.
    for (name, at, value) in [
        ("the last byte", end - 1, 1),
        ("a third value of the rolled-back flag", end - 14, 2),
        ("a third value of the no-result flag", end - 15, 2),
        ("the byte before the flags", end - 16, 0),
        ("a hyphen of the key", 19 + 4 + 2 * 8, b'0'),
        ("a zero after the key", 19 + 4 + 2 * 36, 1),
        ("a zero family ordinal", 19 + 4 + 72 + 3 + 4 + 4 + 4 + 28, 0),
        (
            "the word after the ordinal",
            19 + 4 + 72 + 3 + 4 + 4 + 4 + 28 + 4,
            1,
        ),
    ] {
        let mut changed = bytes.clone();
        assert_ne!(changed[at], value, "{name}");
        changed[at] = value;
        assert_eq!(Block::read(&changed, form), None, "{name}");
    }
    for duration in [-1.0, f64::NAN, f64::INFINITY] {
        let changed = Stored { duration, ..PLAIN };
        assert_eq!(Block::read(&changed.bytes(versions), form), None);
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
        assert_eq!(Block::read(&changed.bytes(versions), form), None, "{name}");
    }
    let mut longer = bytes.clone();
    longer.push(0);
    assert_eq!(Block::read(&longer, form), None);
    assert_eq!(Block::read(&bytes[20..], form), None);
}

#[test]
fn a_form_needs_one_row_for_each_base_and_specified_versions() {
    for versions in VERSIONS {
        assert!(BlockForm::of(&rows(versions)).is_some());
    }
    for versions in [[5, 3, 2], [4, 2, 1], [3, 3, 2], [2, 3, 1]] {
        assert_eq!(BlockForm::of(&rows(versions)), None, "{versions:?}");
    }
    let mut repeated = rows([4, 3, 2]);
    repeated.push(repeated[0].clone());
    let mut foreign = rows([4, 3, 2]);
    foreign[1].module = "Body".into();
    for table in [&repeated[..], &foreign[..], &rows([4, 3, 2])[..2]] {
        assert_eq!(BlockForm::of(table), None);
    }
}

#[test]
fn scope_records_are_the_records_of_the_types_that_reach_the_scope_base() {
    let mut table = rows([4, 3, 2]);
    table.push(design_type(CLASS, Some(MIDDLE), 3, "Fusion", vec![7, 8]));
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
fn a_timeline_item_states_the_history_of_its_block() {
    const RECORD: u32 = 700;
    let histories = |versions: [u32; 3], base: &'static str, body: &[u8]| {
        let mut archive = RecordArchive::new();
        archive.append((CLASS, 3), 9, &[0; 4], &[]);
        archive.append((TARGET_TYPE, 1), 13, &[0; 4], &[]);
        archive.append((CLASS, 3), RECORD, body, &[]);
        archive.derive(CLASS, base);
        for (guid, version) in [SCOPE, EVALUATION, ITEM].into_iter().zip(versions) {
            archive.class(guid, version, &[]);
        }
        archive.derive(SCOPE, EVALUATION);
        archive.derive(EVALUATION, ITEM);
        let bytes = archive.finish(&[], RECORD);
        with_scan(&bytes, |scan| {
            decode_feature_timelines(scan, &mut Vec::new()).unwrap()
        })
        .iter()
        .flat_map(|timeline| timeline.item_histories().to_vec())
        .collect::<Vec<_>>()
    };
    let stored = Stored {
        associated: &[Some(9), Some(RECORD), Some(13), Some(9)],
        closing: Some(RECORD),
        ..PLAIN
    };
    let null = Stored {
        state: u32::MAX,
        ..stored.clone()
    };
    let history = |state| DesignTimelineItemHistory {
        record_index: u64::from(RECORD),
        state,
        associated_scopes: vec![9],
        previous_state: Some(4),
    };
    fn flagged<'a>(stored: &Stored<'a>) -> Stored<'a> {
        Stored {
            flags: [1, 0],
            ..stored.clone()
        }
    }
    for versions in VERSIONS {
        let read = |stored: &Stored<'_>| histories(versions, SCOPE, &stored.bytes(versions));
        assert_eq!(read(&stored), [history(Some(5))]);
        assert_eq!(read(&null), [history(None)]);
        assert!(read(&flagged(&stored)).is_empty());
        assert_eq!(read(&flagged(&null)), [history(None)]);
        assert!(histories(versions, MIDDLE, &null.bytes(versions)).is_empty());
    }
    assert!(histories([5, 3, 2], SCOPE, &null.bytes([4, 3, 2])).is_empty());
}
