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
use cadmpeg_f3d_native::records::feature::base_feature::DesignMovedBody;
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
use cadmpeg_f3d_native::records::presentation::BROWSER_NODE_TYPE_GUID;
use cadmpeg_f3d_native::records::sketch_placement::{placements_agree, SketchPlacementMatrix};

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

/// The object and the two placements that a group states.
fn between(placement: &Placement) -> Option<(u64, [SketchPlacementMatrix; 2])> {
    let Placement::Between { object, placements } = placement else {
        return None;
    };
    Some((*object, [placements.target.value, placements.source.value]))
}

fn matrix(offset: Option<f64>) -> SketchPlacementMatrix {
    crate::test_support::translation(offset.unwrap_or(0.0), 0.0, 0.0)
        .try_into()
        .unwrap()
}

#[test]
fn a_body_group_names_its_source_and_the_placements_of_two_occurrences() {
    let end = &[1, 0, 0, 0, 0, 0][..];
    let long = &[1, 0, 0, 0, 0, 0, 0][..];
    let marked = &[1, 0, 0, 0, 0, 1][..];
    for (target, source, read) in [
        ((OBJECT, Some(3.0), end), (OBJECT, None, end), true),
        ((OBJECT, None, end), (OBJECT, Some(4.0), end), true),
        ((91, None, end), (OBJECT, None, end), false),
        ((OBJECT, None, long), (OBJECT, None, end), false),
        ((OBJECT, None, marked), (OBJECT, None, end), false),
    ] {
        let mut stream = Stream::new();
        stream.group([Some(37), Some(38)]);
        stream.locator(37, target.0, target.1, target.2);
        stream.locator(38, source.0, source.1, source.2);
        let moves = stream.moves();
        let group = moves.group(39).expect("the group");
        assert_eq!(group.source.value, 50);
        assert_eq!(group.source.offset, u64_from_index(stream.body_at));
        assert_eq!(
            between(&group.placement),
            read.then(|| (OBJECT, [matrix(target.1), matrix(source.1)])),
            "{target:?} {source:?}"
        );
    }
}

#[test]
fn each_version_of_a_locator_stores_its_placement() {
    for version in [2, 3, 5] {
        for (target, source) in [(None, None), (Some(3.0), Some(4.0)), (Some(3.0), None)] {
            let mut stream = Stream::new();
            stream.group([Some(37), Some(38)]);
            stream.locator_of(version, 37, OBJECT, target, &[1, 0, 0, 0, 0, 0]);
            stream.locator_of(version, 38, OBJECT, source, &[1, 0, 0, 0, 0, 0]);
            let moves = stream.moves();
            let group = moves.group(39).expect("the group");
            assert_eq!(
                between(&group.placement),
                Some((OBJECT, [matrix(target), matrix(source)])),
                "{version}"
            );
            let Placement::Between { placements, .. } = &group.placement else {
                panic!("expected two placements")
            };
            for (placement, stored) in [(placements.target, target), (placements.source, source)] {
                let at = usize::try_from(placement.offset).unwrap();
                assert_eq!(stream.bytes[at], u8::from(stored.is_none()), "{version}");
            }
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
        let moves = stream.moves();
        let group = moves.group(39).expect("the group");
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

/// Each paste object stores the map of its body as an entry, and its body group
/// stores the placements of the two occurrences.
#[test]
fn the_placements_of_a_body_group_give_the_map_of_the_entry() {
    const DESIGN: &str = "FusionAssetName[Active]/FusionDesignSegmentType1/BulkStream.dat";
    for archive in [
        &include_bytes!(
            "../../../../../../../../corpus/f3d/cut_paste_between_turned_components.f3d"
        )[..],
        &include_bytes!(
            "../../../../../../../../corpus/f3d/cut_paste_between_turned_components_exchanged.f3d"
        )[..],
    ] {
        let result = crate::test_support::native_fixture::decode_full(archive);
        let native = crate::test_support::native_fixture::f3d_native(result.ir());
        let paste = native
            .design_parameter_scopes
            .iter()
            .filter_map(DesignParameterScope::base_feature_construction)
            .find(|construction| !construction.moved_bodies().is_empty())
            .expect("a paste that moves its body");
        let [moved] = paste.moved_bodies() else {
            panic!("expected one moved body")
        };
        assert!(moved.transform.is_some());
        let owner = u64::from(paste.timeline_owner().expect("the paste object"));
        let maps = crate::test_support::zip_fixture::with_scan(archive, |scan| {
            let root = scan.entry_view(DESIGN).unwrap();
            let meta = crate::design::decode::meta::metadata_for_bulk_stream(scan, DESIGN)
                .unwrap()
                .unwrap();
            let moves = move_groups(root, &meta).unwrap();
            let named = moves.groups.values().filter_map(|group| {
                let Placement::Between { object, placements } = &group.placement else {
                    return None;
                };
                (*object == owner).then(|| {
                    assert_eq!(group.source.value, moved.source.value);
                    DesignMovedBody::between(group.source, **placements).map()
                })
            });
            named.collect::<Vec<_>>()
        });
        let [Some(map)] = maps[..] else {
            panic!("expected one map: {maps:?}")
        };
        assert!(
            placements_agree(map, moved.map().unwrap()),
            "{map:?} {moved:?}"
        );
    }
}
