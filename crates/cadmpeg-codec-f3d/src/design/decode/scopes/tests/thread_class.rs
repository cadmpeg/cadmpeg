// SPDX-License-Identifier: Apache-2.0
//! Thread prefixes with a variable LP-UTF16 class, counted face-group
//! trailers under any class pair, and the stage that refuses a construction.

use super::thread::counted_trailer;
use crate::design::decode::scopes::thread::{
    exact_thread_construction, thread_construction_loss, ThreadRefusal,
};
use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use crate::records::feature::thread::{DesignThreadConstruction, DesignThreadForm};
use crate::test_support::lp_utf16;

const HOLE: u32 = 90;

#[derive(Clone, Copy)]
enum Prologue {
    Direct,
    OwnerMarked,
}

struct Record<'a> {
    prologue: Prologue,
    side: u8,
    class: &'a str,
    designation: &'a str,
    nominal: &'a str,
    profile: &'a str,
    marker: [u8; 5],
    trailer: Vec<u8>,
}

impl Record<'_> {
    fn unified_internal() -> Self {
        Self {
            prologue: Prologue::Direct,
            side: 0,
            class: "1B",
            designation: "3/8-16 UNC",
            nominal: "0.375",
            profile: "ANSI Unified Screw Threads",
            marker: [1, 2, 0, 0, 0],
            trailer: hole_trailer(&[120]),
        }
    }

    fn bytes(&self) -> Vec<u8> {
        let mut bytes = vec![0; 11];
        match self.prologue {
            Prologue::Direct => bytes.extend([0; 10]),
            Prologue::OwnerMarked => {
                bytes.extend([0; 9]);
                bytes.extend(1u32.to_le_bytes());
                bytes.push(0);
            }
        }
        bytes.extend(60.0f64.to_le_bytes());
        bytes.push(self.side);
        lp_utf16(&mut bytes, self.class);
        lp_utf16(&mut bytes, self.designation);
        lp_utf16(&mut bytes, self.nominal);
        lp_utf16(&mut bytes, self.profile);
        bytes.extend(self.marker);
        bytes.extend(0.9525f64.to_le_bytes());
        bytes.extend(0.79756f64.to_le_bytes());
        bytes.push(1);
        bytes.extend(0.15875f64.to_le_bytes());
        bytes.extend(0.860_298_f64.to_le_bytes());
        bytes.extend(&self.trailer);
        bytes
    }

    fn decode(&self, references: &[u32]) -> Result<DesignThreadConstruction, ThreadRefusal> {
        let bytes = self.bytes();
        exact_thread_construction(&bytes, &thread_scope(bytes.len(), references), &[])
    }
}

/// A compact trailer that names the Hole, two null owner slots, byte `01`,
/// the zero block, and the counted groups.
fn hole_trailer(groups: &[u32]) -> Vec<u8> {
    let mut trailer = vec![1];
    trailer.extend(HOLE.to_le_bytes());
    trailer.extend([0; 6]);
    trailer.extend(counted_trailer(2, true, groups));
    trailer
}

fn thread_scope(record_len: usize, references: &[u32]) -> DesignParameterScope {
    let mut scope =
        DesignParameterScope::empty("f3d:scope#class-thread", DesignFeatureKind::Thread, 100);
    scope
        .try_edit(|draft| {
            draft.frame_length = cadmpeg_core::decode::u64_from_index(record_len + 200);
            draft.reference_members =
                crate::records::identity::ReferenceRun::unlocated(references.to_vec());
            draft.paired_byte_offset = draft.byte_offset + draft.frame_length;
            draft.layout_fixture_references();
            draft.layout_fixture_tail();
        })
        .unwrap();
    scope
}

#[test]
fn a_unified_internal_class_decodes_with_its_hole_trailer() {
    let construction = Record::unified_internal()
        .decode(&[120, 123])
        .expect("internal Unified thread");
    assert!(matches!(
        construction.form,
        DesignThreadForm::Compact(Some(reference)) if reference.value.get() == HOLE
    ));
    assert_eq!(construction.class.as_str(), "1B");
    assert_eq!(construction.designation.as_str(), "3/8-16 UNC");
    assert_eq!(construction.nominal_size.value(), Some(0.375));
    assert_eq!(construction.designation_offset, 38);
    assert_eq!(construction.face_group_record_indices, [120]);
    assert!(construction.modeled);
    assert!((construction.pitch.get() - 0.15875).abs() < 1.0e-12);
}

#[test]
fn an_owner_marked_compact_thread_of_another_class_keeps_every_face_group() {
    let record = Record {
        prologue: Prologue::OwnerMarked,
        class: "3B",
        trailer: counted_trailer(3, true, &[120, 130, 140]),
        ..Record::unified_internal()
    };
    let construction = record
        .decode(&[120, 123, 130, 133, 140, 143])
        .expect("three-face internal thread");
    assert_eq!(construction.form, DesignThreadForm::Compact(None));
    assert_eq!(construction.class.as_str(), "3B");
    assert_eq!(construction.designation_offset, 42);
    assert_eq!(construction.face_group_record_indices, [120, 130, 140]);
}

#[test]
fn a_four_unit_class_moves_the_designation_of_a_legacy_standard_thread() {
    let record = Record {
        prologue: Prologue::OwnerMarked,
        side: 1,
        class: "4g6g",
        designation: "M8x1.25",
        nominal: "8.0",
        profile: "ISO Metric profile",
        marker: [1, 1, 0, 0, 0],
        trailer: counted_trailer(3, false, &[120]),
    };
    let construction = record.decode(&[120, 123]).expect("legacy standard thread");
    assert_eq!(construction.form, DesignThreadForm::StandardLegacy);
    assert_eq!(construction.class.as_str(), "4g6g");
    assert_eq!(construction.designation_offset, 33 + 1 + 4 + 8);
    assert_eq!(construction.face_group_record_indices, [120]);
}

#[test]
fn the_standard_compact_form_admits_the_zero_block_before_its_count() {
    let record = Record {
        side: 1,
        class: "6g",
        designation: "M8x1.25",
        nominal: "8.0",
        profile: "ISO Metric profile",
        trailer: counted_trailer(3, true, &[120]),
        ..Record::unified_internal()
    };
    let construction = record.decode(&[120, 123]).expect("standard compact thread");
    assert_eq!(construction.form, DesignThreadForm::StandardCompact);
    assert_eq!(construction.designation_offset, 38);
}

#[test]
fn a_prefix_without_a_side_byte_and_ascii_class_matches_no_layout() {
    let refused = |record: Record| record.decode(&[120, 123]).err();
    assert_eq!(
        refused(Record {
            side: 2,
            ..Record::unified_internal()
        }),
        Some(ThreadRefusal::NoPrefix)
    );
    for class in ["", "6-", "6 H", "ABCDEFGHIJKLMNOPQ"] {
        assert_eq!(
            refused(Record {
                class,
                ..Record::unified_internal()
            }),
            Some(ThreadRefusal::NoPrefix),
            "class {class:?}"
        );
    }
    assert!(Record {
        class: "ABCDEFGHIJKLMNOP",
        ..Record::unified_internal()
    }
    .decode(&[120, 123])
    .is_ok());
}

#[test]
fn each_refused_stage_names_its_cause_in_the_unresolved_loss() {
    let bytes = Record::unified_internal().bytes();
    let scope = thread_scope(bytes.len(), &[120, 123, 126]);
    let refusal = exact_thread_construction(&bytes, &scope, &[]).unwrap_err();
    assert_eq!(refusal, ThreadRefusal::ReferenceCount(3));
    let loss = thread_construction_loss(&bytes, &scope, refusal).expect("loss");
    assert_eq!(
        loss.code,
        crate::loss::F3dLossCode::ThreadConstructionUnresolved.kind()
    );
    assert!(loss.message.contains("3 references"), "{}", loss.message);
    assert!(
        loss.message.contains("[00 02 00 00 00 31 00 42 00"),
        "{}",
        loss.message
    );

    let legacy = Record {
        trailer: counted_trailer(3, true, &[121]),
        marker: [1, 1, 0, 0, 0],
        ..Record::unified_internal()
    };
    let refusal = legacy.decode(&[120, 123]).unwrap_err();
    assert_eq!(refusal, ThreadRefusal::Payload);
    let bytes = legacy.bytes();
    let loss = thread_construction_loss(&bytes, &thread_scope(bytes.len(), &[120, 123]), refusal)
        .expect("loss");
    assert!(
        loss.message.contains("trailer is not admitted"),
        "{}",
        loss.message
    );

    let sketch = DesignParameterScope::empty("f3d:scope#sketch", DesignFeatureKind::Sketch, 7);
    let refusal = exact_thread_construction(&bytes, &sketch, &[]).unwrap_err();
    assert_eq!(refusal, ThreadRefusal::NotThread);
    assert!(thread_construction_loss(&bytes, &sketch, refusal).is_none());
}
