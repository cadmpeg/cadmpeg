// SPDX-License-Identifier: Apache-2.0

use super::decode;
use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use crate::records::feature::unstitch::DesignUnstitchOperation;
use crate::records::identity::{Located, ReferenceRun};

const SCOPE: u32 = 325;
const NULL_LINK: &str = "00000000-0000-0000-0000-000000000000";

struct Prologue {
    flag: u8,
    separated: Vec<u32>,
    consumed: Vec<u32>,
    group: u32,
    link: &'static str,
}

impl Prologue {
    fn faces() -> Self {
        Self {
            flag: 0,
            separated: vec![583, 588],
            consumed: Vec::new(),
            group: 547,
            link: NULL_LINK,
        }
    }

    fn chained() -> Self {
        Self {
            flag: 1,
            separated: vec![351],
            consumed: vec![281],
            group: 329,
            ..Self::faces()
        }
    }

    fn bytes(&self) -> Vec<u8> {
        let mut bytes = vec![0_u8; 20];
        bytes.extend(1_u32.to_le_bytes());
        bytes.push(0);
        bytes.push(self.flag);
        bytes.extend(0_u32.to_le_bytes());
        for run in [&self.separated, &self.consumed] {
            bytes.extend(u32::try_from(run.len()).unwrap().to_le_bytes());
            for record in run {
                marked(&mut bytes, *record);
            }
        }
        bytes.extend(1_u32.to_le_bytes());
        marked(&mut bytes, self.group);
        bytes.extend(36_u32.to_le_bytes());
        for unit in self.link.encode_utf16() {
            bytes.extend(unit.to_le_bytes());
        }
        bytes.extend([0; 3]);
        bytes
    }
}

fn marked(bytes: &mut Vec<u8>, record: u32) {
    bytes.push(1);
    bytes.extend(record.to_le_bytes());
    bytes.extend([0; 6]);
}

fn decoded(bytes: &[u8], table: Vec<u32>) -> Option<DesignUnstitchOperation> {
    decoded_at(0, bytes, table)
}

/// The decoding of the scope `bytes` that start at `start` in the stream.
fn decoded_at(start: usize, bytes: &[u8], table: Vec<u32>) -> Option<DesignUnstitchOperation> {
    let mut stream = vec![0xA5_u8; start];
    stream.extend_from_slice(bytes);
    let bytes = stream.as_slice();
    let start = u64::try_from(start).unwrap();
    let end = u64::try_from(bytes.len()).unwrap();
    let mut scope = DesignParameterScope::empty(
        &format!("f3d:test:design-parameter-scope#{SCOPE}"),
        DesignFeatureKind::UnStitch,
        SCOPE,
    );
    scope
        .try_edit(|draft| {
            draft.byte_offset = start;
            draft.reference_count_offset = end;
            let first = end + 5;
            let table_end = first + 11 * u64::try_from(table.len()).unwrap() + 7;
            draft.reference_members = ReferenceRun::located(
                (first..)
                    .step_by(11)
                    .zip(table)
                    .map(|(offset, value)| Located { value, offset })
                    .collect(),
            );
            draft.kind_offset = table_end;
            draft.feature_ordinal_offset = end + 300;
            draft.frame_length = end - start + 400;
            draft.paired_byte_offset = end + 400;
        })
        .unwrap();
    decode(bytes, &scope)
}

fn prologue(prologue: &Prologue) -> Option<DesignUnstitchOperation> {
    let members = (550..).step_by(4).take(prologue.separated.len());
    decoded(
        &prologue.bytes(),
        std::iter::once(prologue.group).chain(members).collect(),
    )
}

#[test]
fn a_face_selection_reads_one_separated_body_for_each_face() {
    let bytes = Prologue::faces().bytes();
    assert_eq!(bytes.len(), 30 + 91 + 11 * 3);
    assert_eq!(
        prologue(&Prologue::faces()),
        Some(DesignUnstitchOperation {
            chain_selection: Located {
                value: false,
                offset: 25
            },
            separated_bodies: vec![
                Located {
                    value: 583,
                    offset: 35
                },
                Located {
                    value: 588,
                    offset: 46
                }
            ],
            consumed_bodies: Vec::new(),
            face_group: Located {
                value: 547,
                offset: 65
            },
        })
    );
}

#[test]
fn a_chain_selection_reads_the_body_that_it_consumes() {
    let operation = prologue(&Prologue::chained()).unwrap();
    assert_eq!(
        operation.chain_selection,
        Located {
            value: true,
            offset: 25
        }
    );
    assert_eq!(
        operation.consumed_bodies,
        [Located {
            value: 281,
            offset: 50
        }]
    );
    assert_eq!(
        operation.face_group,
        Located {
            value: 329,
            offset: 65
        }
    );
}

#[test]
fn an_unadmitted_prologue_is_refused() {
    let base = Prologue::faces;
    for (case, refused) in [
        ("flag 2", Prologue { flag: 2, ..base() }),
        (
            "no separated face",
            Prologue {
                separated: Vec::new(),
                ..base()
            },
        ),
        (
            "a link GUID",
            Prologue {
                link: "12345678-0000-0000-0000-000000000000",
                ..base()
            },
        ),
    ] {
        assert_eq!(prologue(&refused), None, "{case}");
    }
    let bytes = base().bytes();
    assert_eq!(decoded(&bytes, vec![550, 547, 554]), None);
}

#[test]
fn every_fixed_head_and_tail_byte_is_checked() {
    let bytes = Prologue::faces().bytes();
    let tail = 30 + 4 + 2 * 11 + 4;
    for at in [
        11,
        19,
        20,
        23,
        24,
        26,
        29,
        34,
        40,
        tail,
        tail + 3,
        tail + 4,
        tail + 15,
        tail + 91,
        tail + 93,
    ] {
        let mut changed = bytes.clone();
        changed[at] ^= 0x02;
        assert_eq!(decoded(&changed, vec![547, 550, 554]), None, "byte {at}");
    }
    let mut longer = bytes;
    longer.push(0);
    assert_eq!(decoded(&longer, vec![547, 550, 554]), None);
}

#[test]
fn a_scope_inside_the_stream_reads_offsets_from_the_stream_start() {
    let prologue = Prologue {
        consumed: vec![281, 282],
        ..Prologue::chained()
    };
    let operation = decoded_at(37, &prologue.bytes(), vec![329, 550]).unwrap();
    assert_eq!(
        operation.chain_selection,
        Located {
            value: true,
            offset: 37 + 25
        }
    );
    assert_eq!(
        operation.consumed_bodies,
        [
            Located {
                value: 281,
                offset: 37 + 50
            },
            Located {
                value: 282,
                offset: 37 + 61
            }
        ]
    );
    assert_eq!(operation.face_group.offset, 37 + 76);
}
