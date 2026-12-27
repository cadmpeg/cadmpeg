// SPDX-License-Identifier: Apache-2.0
//! The body groups of a cut paste, the locators that they name, and the
//! removal scopes of their bodies.

use super::{move_groups, MoveGroups, Placement};
use crate::design::assembly::OPERAND_PATH_LOCATOR_TYPE_GUID;
use crate::design::decode::body_consumers::{OPERAND_GROUP_TYPE_GUID, REMOVE_BODY_TYPE_GUID};
use crate::design::test_support::{design_type, primary_record};
use crate::metastream::MetaStream;
use crate::test_support::{indexed_header, lp_utf16, push_reference_u64};
use cadmpeg_core::decode::{u64_from_index, View};
use cadmpeg_f3d_native::records::presentation::BROWSER_NODE_TYPE_GUID;

const SELECTION_TYPE: &str = "9716F783-676D-42E0-93F9-EBF273E7C035";
const SELECTION_BASE: &str = "6144EA59-3ACA-4172-9F14-A6531E94D69B";
const OBJECT: u64 = 90;

/// A Design stream with the selection 17 of the browser node 30, which names
/// the body 50.
struct Stream {
    bytes: Vec<u8>,
    meta: MetaStream,
    body_at: usize,
}

impl Stream {
    fn new() -> Self {
        let (mut bytes, selection) =
            crate::test_support::body_reference_tail_fixture::frame(false, 9, 0);
        bytes.truncate(selection.member_end - 4 - 11);
        push_reference_u64(&mut bytes, 30);
        bytes.extend_from_slice(&9_u32.to_le_bytes());
        push_reference_u64(&mut bytes, 40);
        let node = bytes.len();
        indexed_header(&mut bytes, *b"257", 30);
        bytes.extend_from_slice(&[0; 10]);
        lp_utf16(&mut bytes, "11111111-2222-3333-4444-555555555555");
        bytes.extend_from_slice(&[1, 1]);
        let body_at = bytes.len() + 1;
        push_reference_u64(&mut bytes, 50);
        push_reference_u64(&mut bytes, 60);
        let meta = MetaStream {
            types: vec![
                design_type(SELECTION_TYPE, Some(SELECTION_BASE), 1, "Fusion", vec![17]),
                design_type(BROWSER_NODE_TYPE_GUID, None, 2, "Fusion", vec![30]),
            ],
            records: vec![primary_record(17, 0), primary_record(30, node)],
            secondary_records: Vec::new(),
        };
        Self {
            bytes,
            meta,
            body_at,
        }
    }

    fn record(&mut self, type_guid: &str, version: u32, record: u32, body: &[u8]) {
        let id = u64::from(record);
        self.meta
            .types
            .push(design_type(type_guid, None, version, "Fusion", vec![id]));
        self.meta.records.push(primary_record(id, self.bytes.len()));
        let tag = [
            b'3',
            b'0',
            b'0' + u8::try_from(self.meta.types.len()).unwrap(),
        ];
        indexed_header(&mut self.bytes, tag, record);
        self.bytes.extend_from_slice(&[0; 10]);
        self.bytes.extend_from_slice(body);
    }

    /// The group 39 of the selection 17 with the locator slots `slots`.
    fn group(&mut self, slots: [Option<u64>; 2]) {
        let mut body = 1_u32.to_le_bytes().to_vec();
        push_reference_u64(&mut body, 17);
        for slot in slots {
            match slot {
                Some(locator) => push_reference_u64(&mut body, locator),
                None => body.push(0),
            }
        }
        body.extend_from_slice(&[0; 8]);
        self.record(OPERAND_GROUP_TYPE_GUID, 1, 39, &body);
    }

    /// A locator that names the object `object` and stores the X offset
    /// `offset`, or the identity flag.
    fn locator(&mut self, record: u32, object: u64, offset: Option<f64>, end: &[u8]) {
        self.locator_of(2, record, object, offset, end);
    }

    fn locator_of(
        &mut self,
        version: u32,
        record: u32,
        object: u64,
        offset: Option<f64>,
        end: &[u8],
    ) {
        let mut body = Vec::new();
        if version == 5 {
            body.extend_from_slice(&[0; 18]);
            body.extend_from_slice(&3_u32.to_le_bytes());
            body.extend_from_slice(&[0; 13]);
        }
        push_reference_u64(&mut body, 70);
        body.push(u8::from(offset.is_none()));
        for row in offset
            .map(|offset| crate::test_support::translation(offset, 0.0, 0.0))
            .into_iter()
            .flatten()
        {
            for value in row {
                body.extend_from_slice(&value.to_le_bytes());
            }
        }
        if version != 2 {
            body.push(0);
        }
        push_reference_u64(&mut body, object);
        push_reference_u64(&mut body, 71);
        body.extend_from_slice(end);
        self.record(OPERAND_PATH_LOCATOR_TYPE_GUID, version, record, &body);
    }

    fn moves(&self) -> MoveGroups {
        move_groups(View::over_retained(&self.bytes), &self.meta).unwrap()
    }
}

#[test]
fn a_body_group_names_its_source_and_the_placements_of_two_occurrences() {
    let equal = |equal| Placement::Between {
        object: OBJECT,
        equal,
    };
    let end = &[1, 0, 0, 0, 0, 0][..];
    for (target, source, placement) in [
        ((OBJECT, None, end), (OBJECT, None, end), equal(true)),
        (
            (OBJECT, Some(3.0), end),
            (OBJECT, Some(3.0), end),
            equal(true),
        ),
        ((OBJECT, Some(0.0), end), (OBJECT, None, end), equal(true)),
        (
            (OBJECT, Some(3.0), end),
            (OBJECT, Some(3.0 + 1.0e-12), end),
            equal(true),
        ),
        (
            (OBJECT, Some(3.0), end),
            (OBJECT, Some(3.0 + 1.0e-6), end),
            equal(false),
        ),
        ((OBJECT, Some(3.0), end), (OBJECT, None, end), equal(false)),
        ((91, None, end), (OBJECT, None, end), Placement::Unread),
        (
            (OBJECT, None, &[1, 0, 0, 0, 0, 0, 0][..]),
            (OBJECT, None, end),
            Placement::Unread,
        ),
        (
            (OBJECT, None, &[1, 0, 0, 0, 0, 1][..]),
            (OBJECT, None, end),
            Placement::Unread,
        ),
    ] {
        let mut stream = Stream::new();
        stream.group([Some(37), Some(38)]);
        stream.locator(37, target.0, target.1, target.2);
        stream.locator(38, source.0, source.1, source.2);
        let group = stream.moves().group(39).expect("the group");
        assert_eq!(group.source.value, 50);
        assert_eq!(group.source.offset, u64_from_index(stream.body_at));
        assert_eq!(group.placement, placement, "{target:?} {source:?}");
    }
}

#[test]
fn each_version_of_a_locator_stores_its_placement() {
    for version in [2, 3, 5] {
        for (target, source, equal) in [
            (None, None, true),
            (Some(3.0), Some(3.0), true),
            (Some(3.0), None, false),
        ] {
            let mut stream = Stream::new();
            stream.group([Some(37), Some(38)]);
            stream.locator_of(version, 37, OBJECT, target, &[1, 0, 0, 0, 0, 0]);
            stream.locator_of(version, 38, OBJECT, source, &[1, 0, 0, 0, 0, 0]);
            let group = stream.moves().group(39).expect("the group");
            let object = OBJECT;
            assert_eq!(
                group.placement,
                Placement::Between { object, equal },
                "{version}"
            );
        }
    }
}

#[test]
fn a_body_group_with_null_locator_slots_keeps_its_body_in_place() {
    for (slots, placement) in [
        ([None, None], Placement::Kept),
        ([Some(37), None], Placement::Unread),
        ([Some(37), Some(30)], Placement::Unread),
    ] {
        let mut stream = Stream::new();
        stream.group(slots);
        stream.locator(37, OBJECT, None, &[0; 6]);
        let group = stream.moves().group(39).expect("the group");
        assert_eq!(group.source.value, 50);
        assert_eq!(group.placement, placement, "{slots:?}");
    }
}

#[test]
fn a_removal_scope_removes_the_body_of_its_group() {
    let mut stream = Stream::new();
    stream.group([None, None]);
    let mut body = Vec::new();
    push_reference_u64(&mut body, 39);
    stream.record(REMOVE_BODY_TYPE_GUID, 1, 45, &body);
    let moves = stream.moves();
    assert_eq!(moves.removed(45), Some(50));
    assert_eq!(moves.removed(39), None);
}
