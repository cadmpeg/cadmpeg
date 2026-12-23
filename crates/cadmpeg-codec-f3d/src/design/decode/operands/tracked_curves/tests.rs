// SPDX-License-Identifier: Apache-2.0

use super::{Records, Registration, TrackedCurve, CURVE, ENTRY, TABLE};
use crate::metastream::{MetaStream, RecordIndexEntry};
use crate::records::entity_header::{BaseTypeGuid, SegmentTypeData};
use crate::records::identity::ReferenceRun;
use cadmpeg_core::decode::u64_from_index;

const TABLE_RECORD: u32 = 40;

fn kind(registration: &Registration) -> SegmentTypeData {
    SegmentTypeData {
        byte_offset: 0,
        type_guid: registration.guid.to_owned().try_into().unwrap(),
        type_guid_offset: 0,
        base_type_guid: BaseTypeGuid::Guid {
            value: registration.base.to_owned().try_into().unwrap(),
            offset: 0,
        },
        version: registration.version,
        version_offset: 0,
        module: registration.module.into(),
        entities: ReferenceRun::unlocated(Vec::new()),
    }
}

/// How the bytes spell what the readers accept in more than one form.
#[derive(Clone, Copy, Default)]
struct Form {
    /// The code units of the custom label.
    label: u32,
    /// Whether references carry their type GUID.
    typed: bool,
    /// Whether an entry stores `1` and a zero word before its reference.
    longer: bool,
}

struct Stream {
    bytes: Vec<u8>,
    meta: MetaStream,
}

impl Stream {
    fn reference(&mut self, target: u32, registration: &Registration, typed: bool) {
        self.bytes.push(1);
        self.bytes
            .extend_from_slice(&u64::from(target).to_le_bytes());
        if typed {
            self.bytes.extend_from_slice(&36_u32.to_le_bytes());
            self.bytes.extend_from_slice(registration.guid.as_bytes());
        }
        self.bytes.extend_from_slice(&[0; 2]);
    }

    fn header(&mut self, class: usize, index: u32) {
        self.meta.records.push(RecordIndexEntry {
            entity_id: u64::from(index),
            bulk_offset: u64_from_index(self.bytes.len()),
        });
        self.bytes.extend_from_slice(&3_u32.to_le_bytes());
        self.bytes
            .extend_from_slice((256 + class).to_string().as_bytes());
        self.bytes.extend_from_slice(&index.to_le_bytes());
    }

    fn tracked(&self) -> Option<Vec<TrackedCurve>> {
        Records::new(&self.bytes, &self.meta).tracked_curves(0)
    }
}

/// The identity pairs of a curve record and the primary identities at each end.
type Curve<'a> = (&'a [(u64, u64)], [&'a [u64]; 2]);

/// An item tail at offset zero, its table, and per curve an entry record and a
/// curve record. A curve record holds the listed identity pairs.
fn stream(form: Form, curves: &[Curve<'_>]) -> Stream {
    let mut stream = Stream {
        bytes: Vec::new(),
        meta: MetaStream {
            types: [&TABLE, &ENTRY, &CURVE].map(kind).into(),
            records: Vec::new(),
            secondary_records: Vec::new(),
        },
    };
    for word in [1, 0, form.label] {
        stream.bytes.extend_from_slice(&word.to_le_bytes());
    }
    for _ in 0..form.label {
        stream.bytes.extend_from_slice(&[b'a', 0]);
    }
    stream.bytes.extend_from_slice(&[0; 7]);
    stream.reference(TABLE_RECORD, &TABLE, form.typed);
    stream.bytes.extend_from_slice(&[0xff; 5]);

    stream.header(0, TABLE_RECORD);
    stream.bytes.extend_from_slice(&[0; 10]);
    let count = u32::try_from(curves.len()).unwrap();
    stream.bytes.extend_from_slice(&count.to_le_bytes());
    let records = (50_u32..).step_by(2).zip(curves).collect::<Vec<_>>();
    for (key, (entry, _)) in (3_u64..).zip(&records) {
        stream.reference(*entry, &ENTRY, form.typed);
        stream.bytes.extend_from_slice(&key.to_le_bytes());
    }
    for (entry, (identities, ends)) in records {
        stream.header(1, entry);
        stream.bytes.extend_from_slice(&[0; 9]);
        if form.longer {
            stream.bytes.extend_from_slice(&[1, 0, 0, 0, 0]);
        } else {
            stream.bytes.push(0);
        }
        stream.reference(entry + 1, &CURVE, form.typed);
        stream.bytes.push(0);
        stream.header(2, entry + 1);
        stream.bytes.extend_from_slice(&[0; 10]);
        for word in [1, 0, u32::try_from(identities.len()).unwrap()] {
            stream.bytes.extend_from_slice(&word.to_le_bytes());
        }
        for (primary, secondary) in *identities {
            stream.bytes.extend_from_slice(&3_u32.to_le_bytes());
            stream.bytes.extend_from_slice(&primary.to_le_bytes());
            stream.bytes.extend_from_slice(&secondary.to_le_bytes());
            for word in [1_u32, 1, 2, 0, 0] {
                stream.bytes.extend_from_slice(&word.to_le_bytes());
            }
        }
        for end in ends {
            let count = u32::try_from(end.len()).unwrap();
            stream.bytes.extend_from_slice(&count.to_le_bytes());
            for identity in *end {
                stream.bytes.extend_from_slice(&identity.to_le_bytes());
            }
        }
    }
    stream
}

fn two_curves(form: Form) -> Stream {
    stream(
        form,
        &[
            (&[(115, 0)], [&[103], &[109]]),
            (&[(106, 90)], [&[103, 104], &[]]),
        ],
    )
}

fn expected() -> Vec<TrackedCurve> {
    vec![
        TrackedCurve {
            primary_id: 115,
            secondary_id: 0,
            ends: [vec![103], vec![109]],
        },
        TrackedCurve {
            primary_id: 106,
            secondary_id: 90,
            ends: [vec![103, 104], vec![]],
        },
    ]
}

#[test]
fn the_table_of_an_item_tail_names_its_curves_in_every_form() {
    for label in [0, 3] {
        for typed in [false, true] {
            for longer in [false, true] {
                let stream = two_curves(Form {
                    label,
                    typed,
                    longer,
                });
                assert_eq!(
                    stream.tracked(),
                    Some(expected()),
                    "{label} {typed} {longer}"
                );
            }
        }
    }
}

/// The reference to the table is at tail offset 19, and moves by two bytes per
/// code unit of the custom label.
#[test]
fn the_table_reference_follows_the_state_bytes_of_the_item_tail() {
    for (label, at) in [(0, 19), (3, 25)] {
        let stream = two_curves(Form {
            label,
            ..Form::default()
        });
        let mut reference = vec![1];
        reference.extend_from_slice(&u64::from(TABLE_RECORD).to_le_bytes());
        assert_eq!(stream.bytes[at..at + reference.len()], reference);
        assert_eq!(stream.tracked(), Some(expected()));
    }
}

/// One side face of several coincident curves names no single curve.
#[test]
fn an_entry_of_several_curves_names_no_curve() {
    let stream = stream(
        Form::default(),
        &[
            (&[(115, 0), (116, 0)], [&[103], &[109]]),
            (&[(106, 90)], [&[103, 104], &[]]),
        ],
    );
    assert_eq!(stream.tracked(), Some(expected().split_off(1)));
}

/// The ends of a curve of a hole loop follow the ring and state no start.
#[test]
fn an_entry_of_a_hole_loop_names_no_curve() {
    let mut stream = two_curves(Form::default());
    let first = usize::try_from(stream.meta.records[2].bulk_offset).unwrap();
    let sense = first + 33 + 20;
    assert_eq!(stream.bytes[sense..sense + 4], 1_u32.to_le_bytes());
    stream.bytes[sense..sense + 4].copy_from_slice(&u32::MAX.to_le_bytes());
    assert_eq!(stream.tracked(), Some(expected().split_off(1)));
}

/// The type GUID, its version, its base type and its module select a record.
#[test]
fn another_type_or_version_is_not_read() {
    for class in 0..3 {
        for change in 0..4 {
            let mut stream = two_curves(Form::default());
            let row = &mut stream.meta.types[class];
            match change {
                0 => row.version += 1,
                1 => row.module = "Scene".into(),
                2 => row.type_guid = CURVE.base.to_owned().try_into().unwrap(),
                _ => row.base_type_guid = kind(&TABLE).base_type_guid,
            }
            if class == 0 && change == 3 {
                row.base_type_guid = kind(&CURVE).base_type_guid;
            }
            let curves = stream.tracked().unwrap_or_default();
            assert!(curves.is_empty(), "{class} {change}");
        }
    }
}

#[test]
fn a_count_beyond_the_stream_reads_no_table() {
    let mut stream = two_curves(Form::default());
    let table = usize::try_from(stream.meta.records[0].bulk_offset).unwrap();
    stream.bytes[table + 21..table + 25].copy_from_slice(&u32::MAX.to_le_bytes());
    assert_eq!(stream.tracked(), None);
}
