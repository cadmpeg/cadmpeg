// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::decode::u64_from_index;

use crate::design::decode::scopes::parameter_scope::{
    decode_parameter_scopes, parse_parameter_scope, parse_parameter_scope_with_type_guid,
    ParameterScopeSources,
};
use crate::design::decode::scopes::thread::{
    stored_thread, thread_construction_loss, thread_losses, thread_type_version, StoredThread,
    ThreadRefusal, ThreadVersion,
};
use crate::loss::F3dLossCode;
use crate::test_support::lp_utf16;
use cadmpeg_f3d_native::bytes::{take_reference, Reference};
use cadmpeg_f3d_native::records::decal::DesignRecordHeader;
use cadmpeg_f3d_native::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use cadmpeg_f3d_native::records::feature::thread::{DesignThreadEnd, DesignThreadOwners};
use cadmpeg_f3d_native::records::parameters::{DesignParameterOwner, DesignParameterOwnerWire};
use cadmpeg_ir::design::options::Hand;

const THREAD: u32 = 100;
const OFFSET_OWNER: u32 = 120;
const LENGTH_OWNER: u32 = 123;
const HOLE: u32 = 94;
const HOLE_GUID: &str = "1C037A07-4A15-43F6-ABFC-BBF61B9038D4";
const OWNER_GUID: &str = "D91D429C-1BB5-4640-B49F-69AF14F463E9";
const GROUP_GUID: &str = "2CA5A1CD-C99B-4C9B-91AF-57989148E841";

fn codes(record: &Record, table: &[u32], owners: &[DesignParameterOwner]) -> Vec<String> {
    let mut scope = scope(table);
    scope
        .try_edit(|draft| {
            draft.history_state_id = Some(2);
            draft.previous_history_state_id = Some(1);
            draft.layout_fixture_tail();
        })
        .unwrap();
    let version = ThreadVersion::new(record.version);
    let stored = stored_thread(&record.bytes(), &scope, version, owners).unwrap();
    thread_losses(&scope, &stored, owners)
        .map(|loss| loss.code.local_code().to_owned())
        .collect()
}

/// The members of one Thread record in the terms of the specification.
#[derive(Debug, Clone)]
struct Record {
    version: Option<u32>,
    owner_marked: bool,
    angle: f64,
    side: u8,
    entries: Option<u32>,
    class: &'static str,
    copy: Option<&'static str>,
    designation: &'static str,
    nominal: &'static str,
    full_length: u8,
    second_marker: u8,
    modeled: u8,
    /// `None` omits the member; `Some(0)` stores a null reference.
    hole: Option<u32>,
    /// The length owner and the offset owner; `0` stores a null reference.
    owners: [u32; 2],
    hand: u8,
    zero_block: bool,
    typed: bool,
    owner_guid: &'static str,
    groups: Vec<u32>,
}

impl Record {
    /// Type version 2: neither entries nor designation copy.
    fn version_two() -> Self {
        Self {
            version: Some(2),
            owner_marked: false,
            angle: 60.0,
            side: 1,
            entries: None,
            class: "6g",
            copy: None,
            designation: "M10x1.5",
            nominal: "10.0",
            full_length: 0,
            second_marker: 1,
            modeled: 0,
            hole: Some(0),
            owners: [LENGTH_OWNER, OFFSET_OWNER],
            hand: 1,
            zero_block: true,
            typed: false,
            owner_guid: OWNER_GUID,
            groups: vec![101],
        }
    }

    fn version_zero() -> Self {
        Self {
            version: Some(0),
            hole: None,
            typed: true,
            zero_block: false,
            ..Self::version_two()
        }
    }

    fn version_one() -> Self {
        Self {
            version: Some(1),
            typed: true,
            zero_block: false,
            ..Self::version_two()
        }
    }

    fn version_five() -> Self {
        Self {
            version: Some(5),
            entries: Some(0),
            copy: Some("M10x1.5"),
            ..Self::version_two()
        }
    }

    fn entries_without_copy() -> Self {
        Self {
            version: None,
            entries: Some(0),
            ..Self::version_two()
        }
    }

    fn layouts() -> [Self; 5] {
        [
            Self::version_zero(),
            Self::version_one(),
            Self::version_two(),
            Self::version_five(),
            Self::entries_without_copy(),
        ]
    }

    fn reference(&self, bytes: &mut Vec<u8>, target: u32, guid: &str) {
        if target == 0 {
            bytes.push(0);
            return;
        }
        bytes.push(1);
        if self.typed {
            bytes.extend(u64::from(target).to_le_bytes());
            bytes.extend(36u32.to_le_bytes());
            bytes.extend(guid.as_bytes());
            bytes.extend([0; 2]);
        } else {
            bytes.extend(target.to_le_bytes());
            bytes.extend([0; 6]);
        }
    }

    /// The bytes from the indexed header through the profile name.
    fn head(&self) -> Vec<u8> {
        let mut bytes = vec![0; 11];
        if self.owner_marked {
            bytes.extend([0; 9]);
            bytes.extend(1u32.to_le_bytes());
            bytes.push(0);
        } else {
            bytes.extend([0; 10]);
        }
        bytes.extend(self.angle.to_le_bytes());
        bytes.push(self.side);
        if let Some(entries) = self.entries {
            bytes.extend(entries.to_le_bytes());
            for entry in 0..entries {
                bytes.extend(1u64.to_le_bytes());
                bytes.extend((0x130 + u64::from(entry)).to_le_bytes());
            }
        }
        lp_utf16(&mut bytes, self.class);
        if let Some(copy) = self.copy {
            lp_utf16(&mut bytes, copy);
        }
        lp_utf16(&mut bytes, self.designation);
        lp_utf16(&mut bytes, self.nominal);
        lp_utf16(&mut bytes, "ISO Metric profile");
        bytes
    }

    /// The bytes from the indexed header through the pitch diameter.
    fn through_scalars(&self) -> Vec<u8> {
        let mut bytes = self.head();
        bytes.extend([self.full_length, self.second_marker, 0, 0, 0]);
        bytes.extend(0.985f64.to_le_bytes());
        bytes.extend(0.814f64.to_le_bytes());
        bytes.push(self.modeled);
        bytes.extend(0.15f64.to_le_bytes());
        bytes.extend(0.893f64.to_le_bytes());
        bytes
    }

    fn bytes(&self) -> Vec<u8> {
        let mut bytes = self.through_scalars();
        if let Some(hole) = self.hole {
            self.reference(&mut bytes, hole, HOLE_GUID);
        }
        for owner in self.owners {
            self.reference(&mut bytes, owner, self.owner_guid);
        }
        bytes.push(self.hand);
        if self.zero_block {
            bytes.extend([0; 40]);
        }
        bytes.extend(u32::try_from(self.groups.len()).unwrap().to_le_bytes());
        for &group in &self.groups {
            self.reference(&mut bytes, group, GROUP_GUID);
        }
        bytes
    }

    /// The scope reference table: the owners, then each group and its member.
    fn table(&self) -> Vec<u32> {
        [OFFSET_OWNER, LENGTH_OWNER]
            .into_iter()
            .filter(|owner| self.owners.contains(owner))
            .chain(self.groups.iter().flat_map(|&group| [group, group + 1]))
            .collect()
    }

    fn decode(&self) -> Result<StoredThread, ThreadRefusal> {
        self.decode_bytes(&self.bytes())
    }

    fn decode_bytes(&self, bytes: &[u8]) -> Result<StoredThread, ThreadRefusal> {
        self.decode_in(bytes, &self.table())
    }

    fn decode_in(&self, bytes: &[u8], table: &[u32]) -> Result<StoredThread, ThreadRefusal> {
        self.decode_with(bytes, table, &[])
    }

    fn decode_with(
        &self,
        bytes: &[u8],
        table: &[u32],
        owners: &[DesignParameterOwner],
    ) -> Result<StoredThread, ThreadRefusal> {
        let version = ThreadVersion::new(self.version);
        stored_thread(bytes, &scope(table), version, owners)
    }

    /// The bytes with the marker of the last group reference set to `marker`.
    fn with_group_marker(&self, marker: u8) -> Vec<u8> {
        let mut bytes = self.bytes();
        let reference = if self.typed { 51 } else { 11 };
        let at = bytes.len() - reference;
        bytes[at] = marker;
        bytes
    }
}

fn scope(table: &[u32]) -> DesignParameterScope {
    let mut scope =
        DesignParameterScope::try_empty("f3d:test:thread#100", DesignFeatureKind::Thread, THREAD)
            .unwrap();
    scope
        .try_edit(|draft| {
            draft.frame_length = 1200;
            draft.paired_byte_offset = 1200;
            draft.reference_members =
                cadmpeg_f3d_native::records::identity::ReferenceRun::unlocated(table.to_vec());
            draft.layout_fixture_references();
            draft.layout_fixture_tail();
        })
        .unwrap();
    scope
}

fn owner(record: u32, ordinal: u32, value: f64) -> DesignParameterOwner {
    let owner = crate::design::decode::parameters::parse_parameter_owner(
        &crate::design::test_support::parameter_owner_frame(),
    )
    .unwrap()
    .into_record("test", 1000 + u64::from(record) * 200)
    .unwrap();
    let mut wire = DesignParameterOwnerWire::from(owner);
    wire.record_index = record;
    wire.scope_record_index = THREAD;
    wire.local_ordinal = ordinal;
    wire.evaluated_value = value;
    wire.parameter_record_index = record + 1;
    wire.companion_record_index = record + 2;
    DesignParameterOwner::try_from(wire).unwrap()
}

fn owners(offset: f64, length: f64) -> [DesignParameterOwner; 2] {
    [
        owner(OFFSET_OWNER, 0, offset),
        owner(LENGTH_OWNER, 1, length),
    ]
}

#[test]
fn every_type_version_reads_the_same_members() {
    for layout in Record::layouts() {
        for owner_marked in [false, true] {
            let record = Record {
                owner_marked,
                groups: vec![101, 105, 109],
                ..layout.clone()
            };
            let stored = record.decode().unwrap_or_else(|_| panic!("{record:?}"));
            let thread = &stored.construction;
            assert_eq!(stored.entries.is_some(), record.entries.is_some());
            assert!((thread.angle.degrees() - 60.0).abs() < 1.0e-12);
            assert!(thread.external);
            assert_eq!(thread.hand, Hand::Right);
            assert!(!thread.modeled && !thread.full_length);
            assert_eq!(thread.class.as_str(), "6g");
            assert_eq!(thread.designation.as_str(), "M10x1.5");
            assert_eq!(thread.nominal_size.text(), "10.0");
            assert_eq!(thread.profile.as_str(), "ISO Metric profile");
            for (actual, expected) in [
                (thread.diameters.major(), 0.985),
                (thread.diameters.minor(), 0.814),
                (thread.diameters.pitch(), 0.893),
                (thread.pitch.get(), 0.15),
            ] {
                assert!((actual - expected).abs() < 1.0e-12);
            }
            assert_eq!(thread.hole, None);
            assert_eq!(
                thread.owners,
                DesignThreadOwners {
                    length_record_index: Some(LENGTH_OWNER),
                    offset_record_index: Some(OFFSET_OWNER),
                }
            );
            assert_eq!(thread.face_group_record_indices, [101, 105, 109]);
        }
    }
}

#[test]
fn the_designation_offset_follows_the_members_before_it() {
    let offset = |record: &Record| record.decode().unwrap().construction.designation_offset;
    let class = 4 + 4;
    let copy = 4 + 14;
    assert_eq!(offset(&Record::version_two()), 30 + class);
    assert_eq!(offset(&Record::entries_without_copy()), 30 + 4 + class);
    assert_eq!(offset(&Record::version_five()), 30 + 4 + class + copy);
    let marked = Record {
        owner_marked: true,
        entries: Some(2),
        class: "4g6g",
        copy: Some(""),
        groups: vec![101, 105],
        ..Record::version_five()
    };
    assert_eq!(offset(&marked), 34 + 4 + 32 + (4 + 8) + 4);
}

#[test]
fn the_side_and_hand_bytes_are_flags_in_every_type_version() {
    for layout in Record::layouts() {
        for (byte, flag, sense) in [
            (0, Some(false), (Hand::Left, false)),
            (1, Some(true), (Hand::Right, false)),
            (2, None, (Hand::Right, true)),
        ] {
            let side = Record {
                side: byte,
                class: "2B",
                ..layout.clone()
            };
            assert_eq!(
                side.decode()
                    .ok()
                    .map(|stored| stored.construction.external),
                flag,
                "{side:?}"
            );
            for (owners, full_length) in [(layout.owners, 0), ([0, 0], 1)] {
                let hand = Record {
                    hand: byte,
                    owners,
                    full_length,
                    ..layout.clone()
                };
                let stored = hand.decode().unwrap();
                let assumed = thread_losses(&scope(&hand.table()), &stored, &[])
                    .any(|loss| loss.code == F3dLossCode::ThreadHandAssumed.kind());
                assert_eq!((stored.construction.hand, assumed), sense, "{hand:?}");
                assert_eq!(stored.construction.owners.both(), owners != [0, 0]);
                assert_eq!(stored.construction.face_group_record_indices, [101]);
            }
        }
    }
}

#[test]
fn an_owner_that_the_other_members_require_and_that_is_null_charges_a_loss() {
    let confirmed = owners(0.0, 1.0);
    for layout in Record::layouts() {
        let read = |full_length, owners| {
            Record {
                full_length,
                owners,
                ..layout.clone()
            }
            .decode()
            .ok()
            .map(|stored| {
                let missing = thread_losses(&scope(&layout.table()), &stored, &confirmed)
                    .any(|loss| loss.code == F3dLossCode::ThreadOwnerUnresolved.kind());
                (
                    stored.construction.full_length,
                    stored.construction.owners.both(),
                    missing,
                )
            })
        };
        let both = [LENGTH_OWNER, OFFSET_OWNER];
        assert_eq!(read(0, both), Some((false, true, false)));
        assert_eq!(read(1, both), Some((true, true, false)));
        assert_eq!(read(1, [0, 0]), Some((true, false, false)));
        assert_eq!(read(0, [0, 0]), Some((false, false, true)));
        for flag in [0, 1] {
            for one in [[LENGTH_OWNER, 0], [0, OFFSET_OWNER]] {
                assert_eq!(read(flag, one), Some((flag == 1, false, true)));
            }
        }
        assert_eq!(read(2, both), None);
    }
}

#[test]
fn an_owner_that_its_record_does_not_confirm_charges_a_loss() {
    let unconfirmed = |full_length, owners: &[DesignParameterOwner]| {
        let record = Record {
            full_length,
            ..Record::version_five()
        };
        match codes(&record, &record.table(), owners).as_slice() {
            [] => false,
            [code] => {
                assert_eq!(code, F3dLossCode::ThreadOwnerUnresolved.kind().local_code());
                true
            }
            several => panic!("{several:?}"),
        }
    };
    let offset = |value| owner(OFFSET_OWNER, 0, value);
    let length = |value| owner(LENGTH_OWNER, 1, value);
    assert!(!unconfirmed(0, &owners(22.5, 1.0)));
    assert!(!unconfirmed(1, &owners(0.0, 0.0)));
    assert!(unconfirmed(0, &owners(0.0, 0.0)));
    assert!(unconfirmed(1, &owners(0.0, -1.0)));
    assert!(unconfirmed(0, &owners(-0.1, 1.0)));
    assert!(unconfirmed(0, &[]));
    assert!(unconfirmed(0, &[offset(0.0)]));
    assert!(unconfirmed(0, &[length(1.0)]));
    let swapped = [owner(OFFSET_OWNER, 1, 0.0), owner(LENGTH_OWNER, 0, 0.5)];
    assert!(unconfirmed(0, &swapped));
    let older = Record::version_two();
    assert_eq!(
        codes(&older, &older.table(), &swapped),
        ["feature.thread-layout-assumed"]
    );
    assert!(unconfirmed(0, &[offset(0.0), length(1.0), length(1.0)]));
    let one = Record {
        owners: [LENGTH_OWNER; 2],
        ..Record::version_two()
    };
    assert_eq!(
        codes(&one, &one.table(), &owners(0.0, 1.0)),
        [
            "feature.thread-layout-assumed",
            "feature.thread-owner-unresolved"
        ]
    );

    let mut wire = DesignParameterOwnerWire::from(length(1.0));
    wire.scope_record_index = THREAD + 1;
    let other = DesignParameterOwner::try_from(wire).unwrap();
    assert!(unconfirmed(0, &[offset(0.0), other]));

    let same = Record {
        owners: [LENGTH_OWNER, LENGTH_OWNER],
        ..Record::version_five()
    };
    assert_eq!(codes(&same, &same.table(), &owners(0.0, 1.0)).len(), 1);
}

#[test]
fn an_owner_outside_the_reference_table_charges_a_loss() {
    let record = Record::version_five();
    let owners = owners(0.0, 1.0);
    let all = [101, 102, OFFSET_OWNER, LENGTH_OWNER];
    assert!(codes(&record, &all, &owners).is_empty());
    for missing in [OFFSET_OWNER, LENGTH_OWNER] {
        let table = all.map(|index| if index == missing { 200 } else { index });
        assert_eq!(
            codes(&record, &table, &owners),
            ["feature.thread-owner-unresolved"]
        );
    }
}

#[test]
fn a_layout_other_than_type_version_five_charges_the_layout_assumption() {
    let typed_groups = Record {
        typed: true,
        hole: Some(0),
        full_length: 1,
        owners: [0, 0],
        ..Record::version_five()
    };
    let typed_owners = Record {
        typed: true,
        ..Record::version_five()
    };
    let versions = [None, Some(3), Some(4), Some(6)].map(|version| Record {
        version,
        ..Record::version_five()
    });
    let null_owners = Record {
        full_length: 1,
        owners: [0, 0],
        ..Record::version_five()
    };
    for (record, assumed) in Record::layouts()
        .map(|record| {
            let settled = record.entries.is_some() && record.copy.is_some();
            (record, !settled)
        })
        .into_iter()
        .chain([
            (typed_groups, true),
            (typed_owners, true),
            (null_owners, true),
        ])
        .chain(versions.map(|record| (record, true)))
    {
        let expected = assumed.then_some("feature.thread-layout-assumed");
        assert_eq!(
            codes(&record, &record.table(), &owners(0.0, 1.0)),
            expected.into_iter().collect::<Vec<_>>(),
            "{record:?}"
        );
    }
}

#[test]
fn the_type_table_gives_the_version_of_the_thread_record() {
    const THREAD_GUID: &str = "584d9526-ef22-4f6f-9fe1-5fcf1f3ce575";
    for (guid, version) in [(THREAD_GUID, Some(5)), (HOLE_GUID, None)] {
        let row = cadmpeg_f3d_native::records::entity_header::SegmentType::try_new(
            "f3d:Design/MetaStream.dat:design-type#0".to_owned(),
            crate::design::test_support::design_type(guid, None, 5, "Fusion", vec![50]),
        )
        .unwrap();
        assert_eq!(thread_type_version(Some(&row)), version);
    }
    assert_eq!(thread_type_version(None), None);
}

/// The groups of `stored`, and whether they come from the reference table.
fn groups(stored: &StoredThread) -> (Vec<u32>, bool) {
    let assumed = thread_losses(&scope(&[101]), stored, &[])
        .any(|loss| loss.code == F3dLossCode::ThreadFaceGroupsAssumed.kind());
    (
        stored.construction.face_group_record_indices.clone(),
        assumed,
    )
}

#[test]
fn the_reference_table_gives_the_groups_that_it_does_not_list() {
    for layout in Record::layouts() {
        let record = Record {
            groups: vec![101, 105],
            ..layout.clone()
        };
        let read = |table: &[u32]| {
            record
                .decode_in(&record.bytes(), table)
                .map(|stored| groups(&stored))
        };
        let owned = |pairs: [u32; 4]| [&[OFFSET_OWNER, LENGTH_OWNER], &pairs[..]].concat();
        assert_eq!(
            read(&owned([101, 102, 105, 106])),
            Ok((vec![101, 105], false))
        );
        assert_eq!(
            read(&owned([200, 102, 105, 106])),
            Ok((vec![200, 105], true))
        );
        let more = [&owned([101, 102, 105, 106])[..], &[109, 110]].concat();
        assert_eq!(read(&more), Ok((vec![101, 105, 109], true)));
        let trailing = [101, 102, 200, 106, OFFSET_OWNER, LENGTH_OWNER];
        assert_eq!(read(&trailing), Ok((vec![101, 200], true)));
        assert_eq!(read(&[OFFSET_OWNER, LENGTH_OWNER]), Ok((Vec::new(), true)));
        assert_eq!(
            read(&[101, 102, 200, OFFSET_OWNER, LENGTH_OWNER]),
            Ok((Vec::new(), true))
        );
    }
    let repeated = Record {
        groups: vec![101, 101],
        ..Record::version_two()
    };
    let stored = repeated.decode_in(&repeated.bytes(), &[101, 102]).unwrap();
    assert_eq!(groups(&stored), (vec![101], true));
}

#[test]
fn the_reference_table_gives_the_groups_that_do_not_read() {
    for layout in Record::layouts() {
        for hole in [layout.hole, layout.hole.map(|_| HOLE)] {
            let record = Record {
                hole,
                groups: vec![101, 105],
                ..layout.clone()
            };
            for bytes in [
                record.with_group_marker(0),
                record.with_group_marker(2),
                record.bytes()[..record.bytes().len() - 1].to_vec(),
            ] {
                let stored = record.decode_bytes(&bytes).unwrap();
                assert_eq!(groups(&stored), (vec![101, 105], true));
                let thread = stored.construction;
                assert_eq!(
                    thread.hole.map(|hole| hole.value.get()),
                    hole.filter(|hole| *hole != 0)
                );
                assert_eq!(
                    thread.owners,
                    DesignThreadOwners {
                        length_record_index: Some(LENGTH_OWNER),
                        offset_record_index: Some(OFFSET_OWNER),
                    }
                );
                assert_eq!(thread.hand, Hand::Right);
            }
        }
    }
    let with_hole = Record {
        hole: Some(HOLE),
        ..Record::version_two()
    };
    let table = [HOLE, OFFSET_OWNER, LENGTH_OWNER, 101, 102];
    let stored = with_hole.decode_in(&with_hole.with_group_marker(0), &table);
    assert_eq!(groups(&stored.unwrap()), (vec![101], true));
}

#[test]
fn a_group_of_another_segment_comes_from_the_reference_table() {
    let record = Record::version_two();
    let mut bytes = record.bytes();
    let group_at = bytes.len() - 11;
    *bytes.last_mut().unwrap() = 1;
    bytes.extend(1u32.to_le_bytes());
    let mut end = group_at;
    let reference = take_reference(&bytes, &mut end);
    assert!(matches!(reference, Some(Reference::CrossSegment { .. })));
    assert_eq!(end, bytes.len());
    let stored = record.decode_bytes(&bytes).unwrap();
    assert_eq!(groups(&stored), (vec![101], true));
}

#[test]
fn a_modeled_thread_with_a_hole_charges_the_hand_assumption() {
    for (hole, modeled, charged) in [(HOLE, 1, true), (HOLE, 0, false), (0, 1, false)] {
        let record = Record {
            side: 0,
            hole: Some(hole),
            modeled,
            entries: Some(u32::from(modeled)),
            ..Record::version_five()
        };
        let stored = record.decode().unwrap();
        let hand = F3dLossCode::ThreadHandAssumed.kind();
        let mut losses = thread_losses(&scope(&record.table()), &stored, &owners(0.0, 1.0));
        assert_eq!(losses.any(|loss| loss.code == hand), charged);
    }
}

#[test]
fn the_paired_header_ends_the_record() {
    let record = Record::version_two();
    let bytes = record.bytes();
    let read = |paired_byte_offset| {
        let mut scope = scope(&record.table());
        scope
            .try_edit(|draft| {
                draft.paired_byte_offset = paired_byte_offset;
                draft.frame_length = paired_byte_offset;
                draft.layout_fixture_tail();
            })
            .unwrap();
        stored_thread(&bytes, &scope, ThreadVersion::new(record.version), &[])
            .map(|stored| groups(&stored).1)
            .ok()
    };
    let end = u64_from_index(bytes.len());
    assert_eq!(read(end), Some(false));
    assert_eq!(read(end - 1), Some(true));
}

#[test]
fn the_offsets_count_from_the_start_of_the_stream() {
    let record = Record {
        hole: Some(HOLE),
        ..Record::version_two()
    };
    let at_start = record.decode().unwrap().construction;
    let mut scope = scope(&record.table());
    scope
        .try_edit(|draft| {
            draft.byte_offset = 50;
            draft.reference_count_offset += 50;
            draft.layout_fixture_references();
            draft.paired_byte_offset = 1250;
            draft.layout_fixture_tail();
        })
        .unwrap();
    let bytes = [vec![7; 50], record.bytes()].concat();
    let moved = stored_thread(&bytes, &scope, ThreadVersion::new(record.version), &[])
        .unwrap()
        .construction;
    assert_eq!(moved.designation_offset, at_start.designation_offset + 50);
    assert_eq!(
        moved.hole.unwrap().offset,
        at_start.hole.unwrap().offset + 50
    );
}

#[test]
fn a_reference_target_is_a_nonzero_record_index() {
    let record = Record::version_one();
    let bytes = record.bytes();
    let target = record.through_scalars().len() + 1 + 1;
    assert_eq!(
        bytes[target..target + 8],
        u64::from(LENGTH_OWNER).to_le_bytes()
    );
    for refused in [0, u64::from(u32::MAX) + 1 + u64::from(LENGTH_OWNER)] {
        let mut damaged = bytes.clone();
        damaged[target..target + 8].copy_from_slice(&refused.to_le_bytes());
        let stored = record.decode_bytes(&damaged).unwrap();
        assert!(!stored.construction.owners.both(), "{refused}");
        assert_eq!(groups(&stored), (vec![101], false), "{refused}");
        assert!(owner_unresolved(&stored), "{refused}");
    }
}

fn owner_unresolved(stored: &StoredThread) -> bool {
    thread_losses(&scope(&[101]), stored, &[])
        .any(|loss| loss.code == F3dLossCode::ThreadOwnerUnresolved.kind())
}

#[test]
fn a_hole_reference_names_the_hole_scope() {
    for layout in Record::layouts() {
        if layout.hole.is_none() {
            continue;
        }
        for owners in [[LENGTH_OWNER, OFFSET_OWNER], [0, 0]] {
            let record = Record {
                hole: Some(HOLE),
                full_length: u8::from(owners == [0, 0]),
                owners,
                ..layout.clone()
            };
            let hole = record.decode().unwrap().construction.hole.unwrap();
            assert_eq!(hole.value.get(), HOLE);
            assert_eq!(
                hole.offset,
                u64_from_index(record.through_scalars().len() + 1)
            );
        }
    }
}

#[test]
fn type_version_zero_stores_no_hole_reference() {
    for owners in [[LENGTH_OWNER, OFFSET_OWNER], [0, 0]] {
        for typed in [false, true] {
            let record = Record {
                full_length: u8::from(owners == [0, 0]),
                owners,
                typed,
                ..Record::version_zero()
            };
            let thread = record.decode().unwrap().construction;
            assert_eq!(thread.hole, None);
            assert_eq!(thread.owners.both(), owners != [0, 0]);
            assert_eq!(thread.hand, Hand::Right);
            assert_eq!(thread.face_group_record_indices, [101]);
        }
    }
}

#[test]
fn an_inline_type_names_the_role_of_its_reference() {
    for owner_guid in [GROUP_GUID, HOLE_GUID] {
        let record = Record {
            owner_guid,
            ..Record::version_one()
        };
        let stored = record.decode().unwrap();
        assert!(!stored.construction.owners.both());
        assert_eq!(groups(&stored), (vec![101], false));
        assert!(owner_unresolved(&stored));
    }
    let record = Record {
        hole: Some(HOLE),
        ..Record::version_one()
    };
    let bytes = record.bytes();
    let read = |guid: &str| {
        let at = bytes
            .windows(guid.len())
            .position(|window| window == guid.as_bytes())
            .unwrap();
        let mut other = bytes.clone();
        other[at..at + guid.len()].copy_from_slice(OWNER_GUID.as_bytes());
        let stored = record.decode_bytes(&other).unwrap();
        (
            stored.construction.hole.map(|hole| hole.value.get()),
            stored.construction.owners.both(),
            groups(&stored),
        )
    };
    assert_eq!(read(HOLE_GUID), (None, true, (vec![101], false)));
    assert_eq!(read(GROUP_GUID), (Some(HOLE), true, (vec![101], true)));
}

#[test]
fn the_reference_table_gives_no_owner_of_the_scope_as_a_group() {
    let table = [OFFSET_OWNER, LENGTH_OWNER, 101, 102];
    let owners = owners(0.0, 1.0);
    for layout in Record::layouts() {
        let null_owners = Record {
            full_length: 1,
            owners: [0, 0],
            ..layout.clone()
        };
        let read = |owners: &[DesignParameterOwner]| {
            let stored = null_owners.decode_with(&null_owners.bytes(), &table, owners);
            groups(&stored.unwrap())
        };
        assert_eq!(read(&owners), (vec![101], false));
        let other = owners.clone().map(|owner| {
            let mut wire = DesignParameterOwnerWire::from(owner);
            wire.scope_record_index = THREAD + 1;
            DesignParameterOwner::try_from(wire).unwrap()
        });
        assert_eq!(read(&other), (vec![101], false));

        let one_owner = Record {
            owners: [LENGTH_OWNER, 0],
            ..layout.clone()
        };
        let stored = one_owner.decode_bytes(&one_owner.with_group_marker(2));
        assert_eq!(groups(&stored.unwrap()), (vec![101], true));
    }
}

#[test]
fn the_decoded_scope_states_its_thread_and_charges_its_losses() {
    const THREAD_GUID: &str = "584D9526-EF22-4F6F-9FE1-5FCF1F3CE575";
    let record = Record {
        full_length: 1,
        owners: [0, 0],
        ..Record::version_two()
    };
    let header = |tag: [u8; 3]| {
        let mut bytes = 3u32.to_le_bytes().to_vec();
        bytes.extend(tag);
        bytes.extend(THREAD.to_le_bytes());
        bytes
    };
    let mut bulk = header(*b"256");
    bulk.extend(&record.bytes()[11..]);
    bulk.extend(2u32.to_le_bytes());
    for target in record.table() {
        bulk.push(1);
        bulk.extend(target.to_le_bytes());
        bulk.extend([0; 6]);
    }
    bulk.extend(u32::MAX.to_le_bytes());
    lp_utf16(&mut bulk, "Thread");
    let mut tail = [0; 87];
    tail[0..4].copy_from_slice(&3u32.to_le_bytes());
    tail[31..35].copy_from_slice(&9u32.to_le_bytes());
    bulk.extend(tail);
    bulk.extend(header(*b"256"));
    let thread = u64::from(THREAD);
    let meta = crate::test_support::streams_fixture::design_metastream_with_records(
        &[(THREAD_GUID, "", 2, "Fusion", &[thread])],
        &[(thread, 0)],
    );
    let archive = crate::test_support::zip_fixture::manifest_archive(&[
        ("FusionAssetName[Active]/Design1/MetaStream.dat", &meta),
        ("FusionAssetName[Active]/Design1/BulkStream.dat", &bulk),
    ]);
    let decoded = crate::test_support::zip_fixture::with_scan(&archive, |scan| {
        let types = crate::design::decode::meta::decode_types(scan).unwrap();
        decode_parameter_scopes(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            scan,
            &ParameterScopeSources {
                types: &types,
                ..Default::default()
            },
        )
        .unwrap()
    });
    let [scope] = decoded.scopes.as_slice() else {
        panic!("one scope")
    };
    let thread = scope.thread_construction().unwrap();
    assert_eq!(thread.face_group_record_indices, [101]);
    assert!(thread.full_length && thread.layout_assumed());
    let codes = crate::test_support::loss_codes(&decoded.losses);
    for code in [
        F3dLossCode::ThreadLayoutAssumed,
        F3dLossCode::ThreadModeledFlagAssumed,
    ] {
        assert!(codes.contains(&code.kind()), "{codes:?}");
    }
}

#[test]
fn a_member_that_type_version_five_does_not_settle_charges_an_assumed_layout() {
    let five = Record::version_five;
    let full = |side, hole| Record {
        side,
        hole: Some(hole),
        full_length: 1,
        ..five()
    };
    for (record, assumed) in [
        (five(), false),
        (
            Record {
                zero_block: false,
                ..five()
            },
            true,
        ),
        (
            Record {
                typed: true,
                ..five()
            },
            true,
        ),
        (full(1, 0), false),
        (full(0, HOLE), false),
        (full(1, HOLE), false),
        (Record::entries_without_copy(), true),
    ] {
        let stored = record.decode().ok().unwrap();
        assert_eq!(stored.construction.layout_assumed(), assumed, "{record:?}");
        let codes = thread_losses(&scope(&record.table()), &stored, &owners(0.0, 2.0))
            .map(|loss| loss.code)
            .collect::<Vec<_>>();
        let expected = if record.side == 1 && record.hole == Some(HOLE) {
            vec![F3dLossCode::ThreadFullLengthAssumed.kind()]
        } else if assumed {
            vec![
                F3dLossCode::ThreadLayoutAssumed.kind(),
                F3dLossCode::ThreadModeledFlagAssumed.kind(),
            ]
        } else {
            Vec::new()
        };
        assert_eq!(codes, expected);
    }
}

#[test]
fn a_face_entry_count_or_the_modeled_flag_states_a_modeled_thread() {
    let read = |entries, modeled| {
        let record = Record {
            entries,
            modeled,
            groups: vec![101, 105],
            ..if entries.is_some() {
                Record::version_five()
            } else {
                Record::version_two()
            }
        };
        record.decode().ok().map(|stored| {
            let without_state = scope(&record.table());
            (
                stored.construction.modeled,
                stored.construction.face_group_record_indices.clone(),
                thread_losses(&without_state, &stored, &owners(0.0, 2.0))
                    .map(|loss| loss.code)
                    .collect::<Vec<_>>(),
            )
        })
    };
    let layout = F3dLossCode::ThreadLayoutAssumed.kind();
    let assumed = vec![layout.clone(), F3dLossCode::ThreadModeledFlagAssumed.kind()];
    let absent = vec![F3dLossCode::ThreadModeledEntriesAbsent.kind()];
    assert_eq!(read(None, 0), Some((false, vec![101, 105], assumed)));
    assert_eq!(read(None, 1), Some((true, vec![101, 105], vec![layout])));
    assert_eq!(read(Some(0), 0), Some((false, vec![101, 105], Vec::new())));
    assert_eq!(read(Some(0), 1), Some((true, vec![101, 105], absent)));
    assert_eq!(read(Some(2), 0), Some((true, vec![101, 105], Vec::new())));
    assert_eq!(read(Some(2), 1), Some((true, vec![101, 105], Vec::new())));
    let table = vec![F3dLossCode::ThreadFaceGroupsAssumed.kind()];
    for count in [1, 3] {
        assert_eq!(
            read(Some(count), 1),
            Some((true, vec![101, 105], table.clone()))
        );
    }
    assert_eq!(read(None, 2), None);
}

#[test]
fn a_cosmetic_flag_in_a_scope_that_commits_a_state_is_not_an_assumption() {
    let record = Record::version_two();
    assert_eq!(
        codes(&record, &record.table(), &owners(0.0, 1.0)),
        ["feature.thread-layout-assumed"]
    );
}

#[test]
fn the_class_and_the_designation_copy_are_checked() {
    let read = |class, copy| {
        Record {
            class,
            copy,
            ..Record::version_five()
        }
        .decode()
        .err()
    };
    let refused = Some(ThreadRefusal::Members);
    for class in ["6-", "6 H", "ABCDEFGHIJKLMNOP"] {
        assert_eq!(read(class, Some("M10x1.5")), None, "{class:?}");
    }
    for class in ["", "6\u{1}", "ABCDEFGHIJKLMNOPQ"] {
        assert_eq!(read(class, Some("M10x1.5")), refused, "{class:?}");
    }
    assert_eq!(read("6g", Some("")), None);
    assert_eq!(read("6g", Some("M10x1.25")), refused);
}

#[test]
fn the_prologue_and_the_marker_bytes_are_checked() {
    for owner_marked in [false, true] {
        let record = Record {
            owner_marked,
            ..Record::version_two()
        };
        let bytes = record.bytes();
        let fixed = if owner_marked { 11..25 } else { 11..21 };
        for offset in fixed {
            let mut damaged = bytes.clone();
            damaged[offset] ^= 2;
            assert_eq!(
                record.decode_bytes(&damaged).err(),
                Some(ThreadRefusal::Prefix),
                "offset {offset}"
            );
        }
        for angle in [0.0, 180.0, f64::NAN] {
            let refused = Record {
                angle,
                ..record.clone()
            };
            assert_eq!(refused.decode().err(), Some(ThreadRefusal::Prefix));
        }
    }
    let read = |second_marker| {
        Record {
            second_marker,
            ..Record::version_two()
        }
        .decode()
        .ok()
        .map(|stored| stored.construction.end)
    };
    assert_eq!(
        [0, 1, 2, 3].map(read),
        [
            None,
            Some(DesignThreadEnd::High),
            Some(DesignThreadEnd::Low),
            None
        ]
    );
    let record = Record::version_two();
    let bytes = record.bytes();
    let scalars = record.head().len();
    for offset in scalars + 2..scalars + 5 {
        let mut damaged = bytes.clone();
        damaged[offset] = 1;
        assert_eq!(
            record.decode_bytes(&damaged).err(),
            Some(ThreadRefusal::Members)
        );
    }
}

#[test]
fn a_thread_with_a_face_entry_count_and_unknown_owners_takes_no_group_from_the_table() {
    let table = [OFFSET_OWNER, LENGTH_OWNER, 101, 102];
    for layout in Record::layouts() {
        let bytes = layout.through_scalars();
        let read = |owners: &[DesignParameterOwner]| {
            groups(&layout.decode_with(&bytes, &table, owners).unwrap())
        };
        let unknown = if layout.entries.is_some() {
            Vec::new()
        } else {
            vec![OFFSET_OWNER, 101]
        };
        assert_eq!(read(&[]), (unknown, true));
        assert_eq!(read(&owners(0.0, 1.0)), (vec![101], true));
    }
}

#[test]
fn a_reference_table_that_contradicts_the_group_list_charges_a_loss() {
    let more = [OFFSET_OWNER, LENGTH_OWNER, 101, 102, 105, 106];
    let counted = Record {
        entries: Some(1),
        ..Record::version_five()
    };
    let stored = counted.decode_in(&counted.bytes(), &more).unwrap();
    assert_eq!(groups(&stored), (vec![101], true));
    for layout in Record::layouts() {
        let read = |full_length, table: &[u32]| {
            let record = Record {
                full_length,
                owners: [0, 0],
                ..layout.clone()
            };
            groups(&record.decode_in(&record.bytes(), table).unwrap())
        };
        assert_eq!(read(1, &more[2..]), (vec![101, 105], true));
        assert_eq!(read(1, &more[2..4]), (vec![101], false));
        assert_eq!(read(0, &more[..4]), (vec![101], true));
        assert_eq!(read(0, &more[2..4]), (vec![101], false));
    }
}

#[test]
fn a_record_that_ends_before_its_pitch_diameter_is_refused() {
    let table = [OFFSET_OWNER, LENGTH_OWNER, 101, 102];
    let owners = owners(0.0, 1.0);
    for layout in Record::layouts() {
        let bytes = layout.bytes();
        let required = layout.through_scalars().len();
        for length in 0..bytes.len() {
            let read = layout.decode_with(&bytes[..length], &table, &owners);
            assert_eq!(
                read.ok().map(|stored| groups(&stored)),
                (length >= required).then(|| (vec![101], true)),
                "{length} bytes of {layout:?}"
            );
        }
        let stored = layout
            .decode_with(&bytes[..required], &table, &owners)
            .unwrap();
        assert!(!stored.construction.owners.both());
        assert!(stored.construction.layout_assumed() && owner_unresolved(&stored));
    }
    let empty = Record {
        groups: Vec::new(),
        ..Record::version_two()
    };
    let table = [OFFSET_OWNER, LENGTH_OWNER, 101, 102];
    let stored = empty.decode_in(&empty.bytes(), &table).unwrap();
    assert_eq!(groups(&stored), (vec![101], true));
}

#[test]
fn the_group_list_zero_block_holds_zero_bytes() {
    let record = Record::version_two();
    let bytes = record.bytes();
    let block = bytes.len() - 11 - 4 - 40;
    let mut damaged = bytes.clone();
    damaged[block + 20] = 7;
    let stored = record.decode_bytes(&damaged).unwrap();
    assert_eq!(groups(&stored), (vec![101], true));
}

#[test]
fn each_refused_stage_names_its_cause_in_the_unresolved_loss() {
    let record = Record::version_two();
    let bytes = record.bytes();
    let table = scope(&record.table());
    for (refusal, cause) in [
        (ThreadRefusal::Prefix, "before its thread class"),
        (ThreadRefusal::Members, "do not read"),
    ] {
        let loss = thread_construction_loss(&bytes, &table, refusal).expect("loss");
        assert_eq!(loss.code, F3dLossCode::ThreadConstructionUnresolved.kind());
        assert!(loss.message.contains(cause), "{}", loss.message);
    }
    let sketch =
        DesignParameterScope::try_empty("f3d:scope#sketch", DesignFeatureKind::Sketch, 7).unwrap();
    let refusal = stored_thread(&bytes, &sketch, ThreadVersion::Other, &[])
        .err()
        .unwrap();
    assert_eq!(refusal, ThreadRefusal::NotThread);
    assert!(thread_construction_loss(&bytes, &sketch, refusal).is_none());
}

#[test]
fn localized_sketch_scope_retains_its_generic_reference_table() {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&3u32.to_le_bytes());
    bytes.extend_from_slice(b"301");
    bytes.extend_from_slice(&12u32.to_le_bytes());
    bytes.extend_from_slice(&[0; 10]);
    bytes.extend_from_slice(&2u32.to_le_bytes());
    for record_index in [55u32, 56] {
        bytes.push(1);
        bytes.extend_from_slice(&record_index.to_le_bytes());
        bytes.extend_from_slice(&[0; 6]);
    }
    bytes.extend_from_slice(&7u32.to_le_bytes());
    lp_utf16(&mut bytes, "Esquisse");
    let mut tail = [0; 78];
    tail[0..4].copy_from_slice(&1u32.to_le_bytes());
    tail[31..35].copy_from_slice(&2u32.to_le_bytes());
    bytes.extend_from_slice(&tail);
    bytes.extend_from_slice(&3u32.to_le_bytes());
    bytes.extend_from_slice(b"261");
    bytes.extend_from_slice(&12u32.to_le_bytes());
    let header = DesignRecordHeader {
        id: "generated:scope-header#0".into(),
        record_index: 12,
        class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
            "301".to_owned(),
        )
        .unwrap(),
        byte_offset: 0,
    };

    let scope = parse_parameter_scope_with_type_guid(
        &bytes,
        &crate::design::test_support::indexed_record_offsets_for_test(&bytes),
        header.record_index,
        &header.class_tag,
        header.byte_offset,
        Some("8DA771B7-52ED-42FC-94E2-2353FE141373"),
    )
    .unwrap()
    .expect("localized Sketch scope");
    assert_eq!(
        scope.kind(),
        cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind::Sketch
    );
    assert_eq!(scope.source_kind.as_deref(), Some("Esquisse"));
    assert_eq!(
        scope
            .reference_members()
            .values()
            .copied()
            .collect::<Vec<_>>(),
        [55, 56]
    );
    assert!(scope.sketch_entity().is_none());
}

#[test]
fn scope_without_its_own_history_state_keeps_its_predecessor() {
    let frame = |current_state: u32, previous_state: u32| {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&3u32.to_le_bytes());
        bytes.extend_from_slice(b"344");
        bytes.extend_from_slice(&12u32.to_le_bytes());
        bytes.extend_from_slice(&[0; 10]);
        bytes.extend_from_slice(&2u32.to_le_bytes());
        for record_index in [16u32, 19] {
            bytes.push(1);
            bytes.extend_from_slice(&record_index.to_le_bytes());
            bytes.extend_from_slice(&[0; 6]);
        }
        bytes.extend_from_slice(&current_state.to_le_bytes());
        lp_utf16(&mut bytes, "Thread");
        let mut tail = [0; 87];
        tail[0..4].copy_from_slice(&3u32.to_le_bytes());
        tail[31..35].copy_from_slice(&previous_state.to_le_bytes());
        bytes.extend_from_slice(&tail);
        bytes.extend_from_slice(&3u32.to_le_bytes());
        bytes.extend_from_slice(b"262");
        bytes.extend_from_slice(&12u32.to_le_bytes());
        bytes
    };
    let parse = |bytes: &[u8]| {
        parse_parameter_scope(
            bytes,
            &crate::design::test_support::indexed_record_offsets_for_test(bytes),
            12,
            &cadmpeg_f3d_native::records::references::DesignClassTag::try_from("344".to_owned())
                .unwrap(),
            0,
        )
        .unwrap()
    };

    let scope = parse(&frame(u32::MAX, 9)).expect("scope that commits no state");
    assert_eq!(
        scope.kind(),
        cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind::Thread
    );
    assert_eq!(scope.history_state_id(), None);
    assert_eq!(scope.previous_history_state_id(), Some(9));

    assert!(parse(&frame(10, u32::MAX)).is_none());
}
