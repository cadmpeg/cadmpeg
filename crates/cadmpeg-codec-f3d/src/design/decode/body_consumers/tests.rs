// SPDX-License-Identifier: Apache-2.0
use super::*;
use crate::design::test_support::{design_type, primary_record};
use crate::test_support::{indexed_header, lp_utf16, typed_local_reference};

const SELECTION: &str = "9716F783-676D-42E0-93F9-EBF273E7C035";
const SELECTION_BASE: &str = "6144EA59-3ACA-4172-9F14-A6531E94D69B";
const UUID: &str = "11111111-2222-3333-4444-555555555555";

fn local(bytes: &mut Vec<u8>, target: u64) {
    bytes.push(1);
    bytes.extend_from_slice(&target.to_le_bytes());
    bytes.extend_from_slice(&[0, 0]);
}

fn source(consumer: &str, hidden: bool, flag: bool, first_run: bool) -> (Vec<u8>, MetaStream) {
    let (mut bytes, selection) =
        crate::test_support::body_reference_tail_fixture::frame(false, 9, 0);
    bytes.truncate(selection.member_end - 4 - LOCAL_REFERENCE_LEN);
    local(&mut bytes, 30);
    bytes.extend_from_slice(&9u32.to_le_bytes());
    if first_run {
        let first_count = selection.member_end - 4 - LOCAL_REFERENCE_LEN - 8;
        bytes[first_count..first_count + 4].copy_from_slice(&1u32.to_le_bytes());
        let mut reference = Vec::new();
        local(&mut reference, 31);
        bytes.splice(first_count + 4..first_count + 4, reference);
    }
    local(&mut bytes, 40);
    let node_start = bytes.len();
    indexed_header(&mut bytes, *b"257", 30);
    bytes.extend_from_slice(&[0; 10]);
    lp_utf16(&mut bytes, UUID);
    bytes.extend_from_slice(&[u8::from(hidden), u8::from(flag)]);
    local(&mut bytes, 50);
    local(&mut bytes, 60);
    let scope_start = bytes.len();
    indexed_header(&mut bytes, *b"258", 40);
    let meta = MetaStream {
        types: vec![
            design_type(SELECTION, Some(SELECTION_BASE), 1, "Fusion", vec![17]),
            design_type(
                cadmpeg_f3d_native::records::presentation::BROWSER_NODE_TYPE_GUID,
                None,
                2,
                "Fusion",
                vec![30],
            ),
            design_type(consumer, None, 0, "Fusion", vec![40]),
        ],
        records: vec![
            primary_record(17, 0),
            primary_record(30, node_start),
            primary_record(40, scope_start),
        ],
        secondary_records: Vec::new(),
    };
    (bytes, meta)
}

#[test]
fn a_consumed_node_names_its_body_and_creating_scope() {
    let (bytes, meta) = source(COMBINE_TYPE_GUID, true, true, false);
    let consumed = consumed_nodes(View::over_retained(&bytes), &meta, |_| false).unwrap();
    let [consumed] = &consumed[..] else {
        panic!("one consumed node");
    };
    assert_eq!(
        (consumed.scope, consumed.extrude, consumed.entity),
        (40, false, 50)
    );
    assert_eq!(
        consumed.node,
        Some(DesignCombineBodyNode {
            record_index: 30,
            body_entity_suffix: 50,
            creating_scope_record_index: 60,
        })
    );
}

struct Runs {
    prologue: &'static [u8],
    created: &'static [u64],
    consumed: &'static [u64],
    typed: bool,
}

const GROUP: u64 = 39;
const NULL_GUID: &str = "00000000-0000-0000-0000-000000000000";
const PROLOGUE: &[u8] = &[0; 9];
const JOIN_PROLOGUE: &[u8] = &[
    0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0,
];

fn append_scope(bytes: &mut Vec<u8>, record: u32, runs: &Runs) {
    let reference = |bytes: &mut Vec<u8>, target: u64, guid: &str| {
        if runs.typed {
            typed_local_reference(bytes, target, guid);
        } else {
            local(bytes, target);
        }
    };
    indexed_header(bytes, *b"258", record);
    bytes.extend_from_slice(runs.prologue);
    for (members, guid) in [
        (
            runs.created,
            cadmpeg_f3d_native::records::presentation::BROWSER_NODE_TYPE_GUID,
        ),
        (
            runs.consumed,
            cadmpeg_f3d_native::records::presentation::BROWSER_NODE_TYPE_GUID,
        ),
        (&[GROUP][..], OPERAND_GROUP_TYPE_GUID),
    ] {
        bytes.extend_from_slice(&u32::try_from(members.len()).unwrap().to_le_bytes());
        for member in members {
            reference(bytes, *member, guid);
        }
    }
    lp_utf16(bytes, NULL_GUID);
    bytes.extend_from_slice(if runs.typed { &[0][..] } else { &[0; 3][..] });
    bytes.extend_from_slice(&1u32.to_le_bytes());
    reference(bytes, GROUP, OPERAND_GROUP_TYPE_GUID);
    bytes.extend_from_slice(&[0; 4]);
}

fn extrude_source(version: u32, runs: &Runs, target_hidden: bool) -> (Vec<u8>, MetaStream) {
    let mut bytes = Vec::new();
    let mut records = Vec::new();
    for (node, body, hidden) in [(30, 50, true), (31, 51, target_hidden)] {
        records.push(primary_record(u64::from(node), bytes.len()));
        indexed_header(&mut bytes, *b"257", node);
        bytes.extend_from_slice(&[0; 10]);
        lp_utf16(&mut bytes, UUID);
        bytes.extend_from_slice(&[u8::from(hidden), 1]);
        local(&mut bytes, body);
        local(&mut bytes, 60);
    }
    records.push(primary_record(40, bytes.len()));
    append_scope(&mut bytes, 40, runs);
    records.push(primary_record(GROUP, bytes.len()));
    indexed_header(&mut bytes, *b"259", u32::try_from(GROUP).unwrap());
    let meta = MetaStream {
        types: vec![
            design_type(
                cadmpeg_f3d_native::records::presentation::BROWSER_NODE_TYPE_GUID,
                None,
                2,
                "Fusion",
                vec![30, 31],
            ),
            design_type(EXTRUDE_TYPE_GUID, None, version, "Fusion", vec![40]),
            design_type(OPERAND_GROUP_TYPE_GUID, None, 1, "Fusion", vec![GROUP]),
        ],
        records,
        secondary_records: Vec::new(),
    };
    (bytes, meta)
}

fn select(bytes: &mut Vec<u8>, meta: &mut MetaStream, selections: &[(u32, u64, u64)]) {
    let (named, named_meta) = source(EXTRUDE_TYPE_GUID, true, true, false);
    let selection = &named[..usize::try_from(named_meta.records[1].bulk_offset).unwrap()];
    let scope_at = selection.len() - LOCAL_REFERENCE_LEN;
    let node_at = scope_at - size_of::<u32>() - LOCAL_REFERENCE_LEN;
    for (record, node, scope) in selections {
        let mut selection = selection.to_vec();
        selection[7..11].copy_from_slice(&record.to_le_bytes());
        selection[26..34].copy_from_slice(&(u64::from(*record) + 2).to_le_bytes());
        selection[node_at + 1..node_at + 9].copy_from_slice(&node.to_le_bytes());
        selection[scope_at + 1..scope_at + 9].copy_from_slice(&scope.to_le_bytes());
        meta.records
            .push(primary_record(u64::from(*record), bytes.len()));
        bytes.extend_from_slice(&selection);
    }
    let records = selections.iter().map(|(record, ..)| u64::from(*record));
    meta.types.insert(
        0,
        design_type(
            SELECTION,
            Some(SELECTION_BASE),
            1,
            "Fusion",
            records.collect(),
        ),
    );
}

type Item = (&'static str, u32, u64);

fn append_later(bytes: &mut Vec<u8>, meta: &mut MetaStream, scope: &str, items: &[Item]) {
    meta.records.push(primary_record(41, bytes.len()));
    indexed_header(bytes, *b"260", 41);
    meta.types
        .push(design_type(scope, None, 1, "Fusion", vec![41]));
    append_items(bytes, meta, items);
}

fn append_items(bytes: &mut Vec<u8>, meta: &mut MetaStream, items: &[Item]) {
    for (guid, record, named) in items {
        meta.records
            .push(primary_record(u64::from(*record), bytes.len()));
        indexed_header(bytes, *b"261", *record);
        bytes.extend_from_slice(&[0; 10]);
        local(bytes, *named);
        meta.types.push(design_type(
            guid,
            None,
            2,
            "Fusion",
            vec![u64::from(*record)],
        ));
    }
}

const TIMELINE: Item = (FEATURE_TIMELINE_TYPE_GUID, 70, 41);

const LISTS_40: Item = (FEATURE_TIMELINE_TYPE_GUID, 69, 40);

type Consumption = (HashMap<u64, BTreeSet<u64>>, BTreeSet<(u64, u64)>);

fn consumption(bytes: &[u8], meta: &MetaStream) -> Consumption {
    let root = View::over_retained(bytes);
    let assumed = consumed_nodes(root, meta, |_| false)
        .unwrap()
        .into_iter()
        .filter(|node| node.assumed)
        .map(|node| (node.scope, node.entity))
        .collect();
    let consumed = consumed_body_entities(root, meta, |_| false).unwrap();
    (consumed, assumed)
}

#[test]
fn a_combine_leaves_the_body_that_its_run_omits_to_the_scope_that_consumes_it() {
    const NAMES_41: &[u8] = &[0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 41, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    let consumed =
        |prologue: &'static [u8], later: Option<(&str, &[Item])>, run_reads: bool, listed: bool| {
            let runs = Runs {
                prologue,
                created: &[],
                consumed: &[30],
                typed: false,
            };
            let (mut bytes, mut meta) = extrude_source(1, &runs, true);
            meta.types[1] = design_type(COMBINE_TYPE_GUID, None, 1, "Fusion", vec![40]);
            if !run_reads {
                let scope = usize::try_from(meta.records[2].bulk_offset).unwrap();
                let count_at = scope + 11 + prologue.len() + size_of::<u32>();
                assert_eq!(View::u32_le_at(&bytes, count_at), Some(1));
                bytes[count_at] = 2;
            }
            let mut selections = vec![(17, 30, 40), (16, 31, 40)];
            if later.is_some() {
                selections.push((15, 31, 41));
            }
            select(&mut bytes, &mut meta, &selections);
            if let Some((scope, items)) = later {
                append_later(&mut bytes, &mut meta, scope, items);
            }
            if listed {
                append_items(&mut bytes, &mut meta, &[LISTS_40]);
            }
            consumption(&bytes, &meta)
        };
    let expected = |target: &[u64], assumed: bool| -> Consumption {
        (
            HashMap::from([
                (50, BTreeSet::from([40])),
                (51, target.iter().copied().collect()),
            ]),
            assumed.then_some((40, 51)).into_iter().collect(),
        )
    };
    let boundary_fill = (BOUNDARY_FILL_TYPE_GUID, 71, 41);
    let lists_boundary_fill = (FEATURE_TIMELINE_TYPE_GUID, 70, 71);
    let paste = (PASTE_BODIES_TYPE_GUID, 72, 41);
    for (scope, items, consumers) in [
        (COMBINE_TYPE_GUID, &[TIMELINE][..], &[41][..]),
        (REMOVE_BODY_TYPE_GUID, &[TIMELINE][..], &[41][..]),
        (
            REMOVE_BODY_TYPE_GUID,
            &[boundary_fill, lists_boundary_fill][..],
            &[41, 71][..],
        ),
        (COMBINE_TYPE_GUID, &[][..], &[40, 41][..]),
        (REMOVE_BODY_TYPE_GUID, &[][..], &[40, 41][..]),
        (
            REMOVE_BODY_TYPE_GUID,
            &[boundary_fill][..],
            &[40, 41, 71][..],
        ),
        (
            REMOVE_BODY_TYPE_GUID,
            &[boundary_fill, paste][..],
            &[40, 41][..],
        ),
    ] {
        for listed in [false, true] {
            assert_eq!(
                consumed(PROLOGUE, Some((scope, items)), true, listed),
                expected(consumers, listed && consumers.contains(&40)),
                "{scope} {items:?} {listed}"
            );
            let mut unread: BTreeSet<_> = consumers.iter().copied().collect();
            unread.insert(40);
            assert_eq!(
                consumed(PROLOGUE, Some((scope, items)), false, listed),
                (
                    HashMap::from([(50, BTreeSet::from([40])), (51, unread)]),
                    BTreeSet::new()
                ),
                "{scope} {items:?}"
            );
        }
    }
    for listed in [false, true] {
        assert_eq!(
            consumed(PROLOGUE, None, true, listed),
            expected(&[40], listed)
        );
    }
    assert_eq!(
        consumed(NAMES_41, Some((REMOVE_BODY_TYPE_GUID, &[][..])), true, true),
        expected(&[40, 41], false)
    );
}

#[test]
fn a_linked_scope_that_repeats_an_item_consumes_as_a_timeline_item() {
    let runs = Runs {
        prologue: PROLOGUE,
        created: &[],
        consumed: &[30],
        typed: false,
    };
    let other_case = COMBINE_TYPE_GUID.to_ascii_lowercase();
    assert_ne!(other_case, COMBINE_TYPE_GUID);
    for (scope, linked, target) in [
        (COMBINE_TYPE_GUID, true, &[41][..]),
        // The linked scope's row spells the type of the item in another case.
        (other_case.as_str(), true, &[41]),
        (COMBINE_TYPE_GUID, false, &[40, 41]),
        (REMOVE_BODY_TYPE_GUID, true, &[40, 41]),
    ] {
        let (mut bytes, mut meta) = extrude_source(1, &runs, true);
        meta.types[1] = design_type(COMBINE_TYPE_GUID, None, 1, "Fusion", vec![40]);
        select(
            &mut bytes,
            &mut meta,
            &[(17, 30, 40), (16, 31, 40), (15, 31, 41)],
        );
        append_later(&mut bytes, &mut meta, scope, &[LISTS_40]);
        if linked {
            link(&mut bytes, &mut meta, 40, &[40, 41]);
        }
        let (consumed, assumed) = consumption(&bytes, &meta);
        assert_eq!(
            consumed,
            HashMap::from([
                (50, BTreeSet::from([40])),
                (51, target.iter().copied().collect()),
            ]),
            "{scope} {linked}"
        );
        assert_eq!(
            assumed,
            (target.len() == 2)
                .then_some((40, 51))
                .into_iter()
                .collect(),
            "{scope} {linked}"
        );
        meta.types
            .push(design_type(UUID, None, 1, "Fusion", vec![40]));
        let (consumed, _) = consumption(&bytes, &meta);
        assert_eq!(consumed[&51], BTreeSet::from([40, 41]), "two types");
    }
}

/// f3d.md: a `Loft`, a `Revolve`, and a `Sweep` store the three counted runs of
/// an `Extrude`.
#[test]
fn a_swept_scope_names_the_body_that_its_join_consumes() {
    let cases: [(&'static [u64], &[u64]); 3] = [(&[30], &[50]), (&[], &[]), (&[31], &[])];
    for guid in [
        "B6678572-C095-4DD1-9348-614677DD0B4A",
        "E3849A15-2FC6-42A0-AF3A-2F1D7273B406",
        "FCBB1707-4450-46B3-9E65-0F61682EA8CA",
    ] {
        for (consumed, expected) in cases {
            let runs = Runs {
                prologue: PROLOGUE,
                created: &[],
                consumed,
                typed: false,
            };
            let (bytes, mut meta) = extrude_source(7, &runs, false);
            meta.types[1] = design_type(guid, None, 9, "Fusion", vec![40]);
            let (bodies, assumed) = consumption(&bytes, &meta);
            let expected = expected.iter().map(|body| (*body, BTreeSet::from([40])));
            assert_eq!(bodies, expected.collect(), "{guid} {consumed:?}");
            assert!(assumed.is_empty(), "{guid} {consumed:?}");
        }
    }
}

#[test]
fn an_extrude_consumes_through_its_run_with_three_or_one_zero_before_its_table() {
    const TABLE_AND_TAIL: usize = size_of::<u32>() + LOCAL_REFERENCE_LEN + 4;
    for (zeros, consumers) in [(3, &[40][..]), (2, &[]), (1, &[40])] {
        let runs = Runs {
            prologue: PROLOGUE,
            created: &[],
            consumed: &[30],
            typed: false,
        };
        let (mut bytes, mut meta) = extrude_source(1, &runs, true);
        let removed = 3 - zeros;
        let group = usize::try_from(meta.records[3].bulk_offset).unwrap();
        let table = group - TABLE_AND_TAIL;
        assert_eq!(View::u32_le_at(&bytes, table), Some(1));
        bytes.drain(table - removed..table);
        meta.records[3] = primary_record(GROUP, group - removed);
        let expected: HashMap<_, _> = consumers
            .iter()
            .map(|scope| (50, BTreeSet::from([*scope])))
            .collect();
        assert_eq!(
            consumption(&bytes, &meta),
            (expected, BTreeSet::new()),
            "{zeros} zero bytes"
        );
    }
}

#[test]
fn an_extrude_that_two_rows_register_has_no_version_and_consumes_once() {
    const OTHER: &str = "0F1E2D3C-4B5A-4978-8695-A4B3C2D1E0F0";
    let bodies = |version, consumed, again: Option<&str>| {
        let runs = Runs {
            prologue: JOIN_PROLOGUE,
            created: &[],
            consumed,
            typed: false,
        };
        let (mut bytes, mut meta) = extrude_source(version, &runs, false);
        select(&mut bytes, &mut meta, &[(17, 30, 40), (16, 31, 40)]);
        if let Some(guid) = again {
            meta.types
                .push(design_type(guid, None, 6, "Fusion", vec![40]));
        }
        consumed_nodes(View::over_retained(&bytes), &meta, |_| false)
            .unwrap()
            .into_iter()
            .map(|node| (node.extrude, node.entity))
            .collect::<Vec<_>>()
    };
    let run: &[u64] = &[30];
    assert_eq!(bodies(7, run, None), [(true, 50)]);
    assert_eq!(bodies(EXTRUDE_TYPE_VERSION, &[], None), [(true, 50)]);
    for guid in [EXTRUDE_TYPE_GUID, OTHER] {
        assert_eq!(bodies(7, run, Some(guid)), [(true, 50)]);
        assert!(bodies(EXTRUDE_TYPE_VERSION, &[], Some(guid)).is_empty());
    }
}

#[test]
fn a_component_record_that_its_row_lists_twice_still_creates_its_component() {
    let scopes = [(41, COMBINE_TYPE_GUID, &[30][..], 11)];
    let (bytes, mut meta) = component_source(&scopes, &[11]);
    let read = consumption(&bytes, &meta);
    let row = meta
        .types
        .iter_mut()
        .find(|row| row.is_type(super::super::component_items::COMPONENT_RECORD))
        .unwrap();
    row.entities =
        cadmpeg_f3d_native::records::identity::ReferenceRun::unlocated(vec![811, 811, 812]);
    assert_eq!(read.0, HashMap::from([(50, BTreeSet::from([11, 41]))]));
    assert_eq!(consumption(&bytes, &meta), read);
    meta.types
        .push(design_type(EXTRUDE_TYPE_GUID, None, 1, "Fusion", vec![811]));
    assert_ne!(consumption(&bytes, &meta), read);
}

#[test]
fn a_join_consumes_a_participant_that_its_run_omits_where_no_other_scope_does() {
    const NO_BODY: Runs = Runs {
        prologue: JOIN_PROLOGUE,
        created: &[],
        consumed: &[],
        typed: false,
    };
    let consumed = |target_hidden: bool, later: Option<(&str, &[Item])>, listed: bool| {
        let (mut bytes, mut meta) = extrude_source(8, &NO_BODY, target_hidden);
        let mut selections = vec![(17, 30, 40), (16, 31, 40)];
        if later.is_some() {
            selections.push((15, 30, 41));
        }
        select(&mut bytes, &mut meta, &selections);
        if let Some((scope, items)) = later {
            append_later(&mut bytes, &mut meta, scope, items);
        }
        if listed {
            append_items(&mut bytes, &mut meta, &[LISTS_40]);
        }
        consumption(&bytes, &meta)
    };
    let by = |scopes: &[u64], assumed: &[u64]| -> Consumption {
        (
            HashMap::from([(50, scopes.iter().copied().collect())]),
            assumed.iter().map(|scope| (*scope, 50)).collect(),
        )
    };
    assert_eq!(consumed(false, None, false), by(&[40], &[]));
    assert_eq!(consumed(false, None, true), by(&[40], &[40]));
    assert_eq!(
        consumed(true, None, true),
        (HashMap::new(), BTreeSet::new())
    );
    for (scope, items, consumers) in [
        (COMBINE_TYPE_GUID, &[TIMELINE][..], &[41][..]),
        (COMBINE_TYPE_GUID, &[][..], &[40, 41][..]),
        (REMOVE_BODY_TYPE_GUID, &[TIMELINE][..], &[41][..]),
        (REMOVE_BODY_TYPE_GUID, &[][..], &[40, 41][..]),
    ] {
        let assumed = &[40][..usize::from(consumers.contains(&40))];
        assert_eq!(
            consumed(false, Some((scope, items)), true),
            by(consumers, assumed),
            "{scope} {items:?}"
        );
    }

    let (mut bytes, mut meta) = extrude_source(8, &NO_BODY, false);
    select(
        &mut bytes,
        &mut meta,
        &[(17, 30, 40), (16, 31, 40), (15, 30, 41)],
    );
    meta.records.push(primary_record(41, bytes.len()));
    append_scope(&mut bytes, 41, &NO_BODY);
    meta.types
        .push(design_type(COMBINE_TYPE_GUID, None, 1, "Fusion", vec![41]));
    assert_eq!(consumption(&bytes, &meta), by(&[40, 41], &[]));
    append_items(&mut bytes, &mut meta, &[LISTS_40]);
    assert_eq!(consumption(&bytes, &meta), by(&[40, 41], &[40]));
    append_items(&mut bytes, &mut meta, &[TIMELINE]);
    assert_eq!(consumption(&bytes, &meta), by(&[41], &[41]));
}

fn append_body_map(bytes: &mut Vec<u8>, meta: &mut MetaStream, entity: u64) {
    use crate::design::body;
    const MAP: u32 = 90;
    let class = (256 + meta.types.len()).to_string();
    meta.records
        .push(primary_record(u64::from(MAP), bytes.len()));
    indexed_header(bytes, class.as_bytes().try_into().unwrap(), MAP);
    bytes.extend_from_slice(&[0; 10]);
    bytes.extend_from_slice(&1u32.to_le_bytes());
    bytes.extend_from_slice(&0u64.to_le_bytes());
    bytes.extend_from_slice(&entity.to_le_bytes());
    bytes.extend_from_slice(&1793u64.to_le_bytes());
    bytes.extend_from_slice(&0u32.to_le_bytes());
    lp_utf16(bytes, "BREP.synthetic.smbh");
    meta.types.push(design_type(
        body::BODY_MAP_CARRIER_TYPE_GUID,
        Some(body::BODY_MAP_CARRIER_BASE_TYPE_GUID),
        body::BODY_MAP_CARRIER_TYPE_VERSION,
        "Body",
        vec![u64::from(MAP)],
    ));
}

#[test]
fn a_stitch_without_a_result_body_leaves_its_input_to_a_later_item() {
    let consumed = |result_mapped: bool, removed: bool| {
        let runs = Runs {
            prologue: PROLOGUE,
            created: &[31],
            consumed: &[30],
            typed: false,
        };
        let (mut bytes, mut meta) = extrude_source(0, &runs, true);
        meta.types[1] = design_type(SURFACE_STITCH_TYPE_GUID, None, 0, "Fusion", vec![40]);
        let mut selections = vec![(17, 30, 40)];
        if removed {
            selections.push((15, 30, 41));
        }
        select(&mut bytes, &mut meta, &selections);
        if removed {
            append_later(&mut bytes, &mut meta, REMOVE_BODY_TYPE_GUID, &[TIMELINE]);
        }
        append_items(&mut bytes, &mut meta, &[LISTS_40]);
        append_body_map(&mut bytes, &mut meta, if result_mapped { 51 } else { 50 });
        consumption(&bytes, &meta)
    };
    for (result_mapped, removed, scopes) in [
        (false, true, &[41][..]),
        (true, true, &[40, 41][..]),
        (false, false, &[40][..]),
        (true, false, &[40][..]),
    ] {
        let expected: Consumption = (
            HashMap::from([(50, scopes.iter().copied().collect())]),
            BTreeSet::new(),
        );
        assert_eq!(
            consumed(result_mapped, removed),
            expected,
            "result mapped {result_mapped}, removed {removed}"
        );
    }
}

type ComponentScope = (u32, &'static str, &'static [u64], u32);

type Case = (
    &'static str,
    Vec<ComponentScope>,
    &'static [u64],
    &'static [u64],
    &'static [u64],
);

fn component_source(scopes: &[ComponentScope], listed: &[u64]) -> (Vec<u8>, MetaStream) {
    use crate::design::decode::component_items::{COMPONENT_RECORD, PCB};
    let runs = |consumed| Runs {
        prologue: &[],
        created: &[],
        consumed,
        typed: false,
    };
    let (mut bytes, mut meta) = extrude_source(7, &runs(&[]), false);
    let mut paired = |bytes: &mut Vec<u8>, record: u32, item: u32| {
        meta.secondary_records
            .push(primary_record(u64::from(record), bytes.len()));
        indexed_header(bytes, *b"258", record);
        bytes.extend_from_slice(&[0; 8]);
        local(bytes, u64::from(item) + 900);
    };
    for (record, kind, consumed, item) in scopes {
        meta.records
            .push(primary_record(u64::from(*record), bytes.len()));
        append_scope(&mut bytes, *record, &runs(consumed));
        paired(&mut bytes, *record, *item);
        meta.types.push(design_type(
            kind,
            None,
            1,
            "Fusion",
            vec![u64::from(*record)],
        ));
    }
    for item in [11, 12] {
        let record = item + 800;
        meta.records
            .push(primary_record(u64::from(record), bytes.len()));
        indexed_header(&mut bytes, *b"262", record);
        bytes.extend_from_slice(&[0; 10]);
        bytes.push(1);
        local(&mut bytes, 700);
        bytes.extend_from_slice(&[0; 2]);
        local(&mut bytes, 701);
        local(&mut bytes, u64::from(item));
        bytes.push(0);
        paired(&mut bytes, record, item);
    }
    meta.types.extend([
        design_type(PCB, None, 1, "Fusion", vec![11, 12]),
        design_type(COMPONENT_RECORD, None, 1, "Fusion", vec![811, 812]),
    ]);
    let selections = (1..18)
        .rev()
        .zip(scopes.iter().filter(|scope| scope.1 != EXTRUDE_TYPE_GUID))
        .map(|(record, scope)| (record, 30, u64::from(scope.0)))
        .collect::<Vec<_>>();
    if !selections.is_empty() {
        select(&mut bytes, &mut meta, &selections);
    }
    let timelines = (70..)
        .zip(listed)
        .map(|(record, item)| (FEATURE_TIMELINE_TYPE_GUID, record, *item))
        .collect::<Vec<_>>();
    append_items(&mut bytes, &mut meta, &timelines);
    (bytes, meta)
}

#[test]
fn a_scope_of_a_component_consumes_at_the_item_that_creates_the_component() {
    const OMITS: &[u64] = &[];
    const NAMES: &[u64] = &[30];
    let combine = |record, run, item| (record, COMBINE_TYPE_GUID, run, item);
    let cases: [Case; 8] = [
        (
            "one component keeps and consumes the body",
            vec![combine(41, OMITS, 11), combine(42, NAMES, 11)],
            &[11, 12],
            &[11, 42],
            &[],
        ),
        (
            "a later item consumes the body",
            vec![combine(41, OMITS, 11), combine(42, NAMES, 12)],
            &[11, 12],
            &[12, 42],
            &[],
        ),
        (
            "an earlier item consumes the body",
            vec![combine(41, OMITS, 12), combine(42, NAMES, 11)],
            &[11, 12],
            &[11, 42],
            &[],
        ),
        (
            "a listed scope keeps the body",
            vec![combine(41, OMITS, 13), combine(42, NAMES, 11)],
            &[41, 11],
            &[11, 42],
            &[],
        ),
        (
            "a listed scope of the component has a position of its own",
            vec![combine(41, NAMES, 11)],
            &[41, 11],
            &[41],
            &[],
        ),
        (
            "each scope omits the body",
            vec![combine(41, OMITS, 11), combine(42, OMITS, 12)],
            &[11, 12],
            &[11, 12, 41, 42],
            &[41, 42],
        ),
        (
            "no timeline lists the item",
            vec![combine(41, OMITS, 11), combine(42, NAMES, 11)],
            &[],
            &[41, 42],
            &[],
        ),
        (
            "an Extrude names the body in a design without a Combine",
            vec![(41, EXTRUDE_TYPE_GUID, NAMES, 11)],
            &[11],
            &[11, 41],
            &[],
        ),
    ];
    for (case, scopes, listed, consumers, assumed) in cases {
        let (bytes, meta) = component_source(&scopes, listed);
        assert_eq!(
            consumption(&bytes, &meta),
            (
                HashMap::from([(50, consumers.iter().copied().collect())]),
                assumed.iter().map(|scope| (*scope, 50)).collect()
            ),
            "{case}"
        );
    }
}

fn link(bytes: &mut Vec<u8>, meta: &mut MetaStream, item: u64, linked: &[u64]) {
    const TABLE: &str = "12D00AC0-B828-48C8-9740-80C4D992DB65";
    const CONTEXT: &str = "C3423E04-7E85-4B44-8E31-A5FA9C100052";
    let row = u8::try_from(meta.types.len()).unwrap();
    let tag = [b'2', b'0' + (56 + row) / 10, b'0' + (56 + row) % 10];
    meta.types.extend([
        design_type(TABLE, None, 0, "Fusion", vec![950]),
        design_type(CONTEXT, None, 0, "Fusion", vec![951]),
    ]);
    meta.records.push(primary_record(950, bytes.len()));
    indexed_header(bytes, tag, 950);
    bytes.extend_from_slice(&[0; 10]);
    bytes.extend_from_slice(&1u32.to_le_bytes());
    lp_utf16(bytes, UUID);
    local(bytes, item);
    bytes.extend_from_slice(&1u32.to_le_bytes());
    lp_utf16(bytes, UUID);
    bytes.extend_from_slice(&u32::try_from(linked.len()).unwrap().to_le_bytes());
    for scope in linked {
        local(bytes, *scope);
    }
    local(bytes, 951);
}

#[test]
fn a_linked_scope_of_a_component_consumes_at_the_item_that_links_it() {
    for (listed, consumers) in [
        (&[11, 42][..], [41, 42]),
        (&[11][..], [11, 41]),
        (&[42][..], [41, 42]),
    ] {
        let (mut bytes, mut meta) = component_source(&[(41, COMBINE_TYPE_GUID, &[30], 11)], listed);
        link(&mut bytes, &mut meta, 42, &[42, 41]);
        assert_eq!(
            consumption(&bytes, &meta),
            (
                HashMap::from([(50, BTreeSet::from(consumers))]),
                BTreeSet::new()
            ),
            "{listed:?}"
        );
    }
}

#[test]
fn an_assumed_end_names_the_item_of_each_scope() {
    let loss = assumed_end(
        "BulkStream.dat",
        50,
        &BTreeMap::from([(40, None), (41, Some(11))]),
    );
    assert_eq!(loss.code, F3dLossCode::ConsumedBodyEndAssumed.kind());
    assert!(
        loss.message
            .contains("scope(s) 40, 41 (at timeline item 11) omits the body"),
        "{}",
        loss.message
    );
}

#[test]
fn a_listed_removal_scope_and_one_with_two_owners_belong_to_no_other_item() {
    const REMOVAL: u64 = 40;
    let combine = (COMBINE_TYPE_GUID, 70_u32);
    let paste = (PASTE_BODIES_TYPE_GUID, 71);
    let timeline = (FEATURE_TIMELINE_TYPE_GUID, 72);
    for (named_by, consumers) in [
        (&[combine][..], &[REMOVAL, 70][..]),
        (&[combine, timeline][..], &[REMOVAL][..]),
        (&[combine, paste][..], &[REMOVAL][..]),
        (
            &[(COMBINE_TYPE_GUID, 70), (COMBINE_TYPE_GUID, 71)][..],
            &[REMOVAL][..],
        ),
    ] {
        let (mut bytes, mut meta) = source(REMOVE_BODY_TYPE_GUID, true, false, false);
        for (guid, record) in named_by {
            let start = bytes.len();
            indexed_header(&mut bytes, *b"259", *record);
            bytes.extend_from_slice(&[0; 10]);
            local(&mut bytes, REMOVAL);
            meta.types.push(design_type(
                guid,
                None,
                2,
                "Fusion",
                vec![u64::from(*record)],
            ));
            meta.records.push(primary_record(u64::from(*record), start));
        }
        let consumed =
            consumed_body_entities(View::over_retained(&bytes), &meta, |_| false).unwrap();
        assert_eq!(
            consumed,
            HashMap::from([(50, consumers.iter().copied().collect())]),
            "{named_by:?}"
        );
    }
}

/// The bytes and the type table of a removal scope with the record index 40, its
/// selection and the hidden body node 30, and an object of each type that names
/// it.
fn named_removal(named_by: &[(&str, u32)]) -> (Vec<u8>, MetaStream) {
    named_removal_of(true, named_by)
}

fn named_removal_of(hidden: bool, named_by: &[(&str, u32)]) -> (Vec<u8>, MetaStream) {
    let (mut bytes, mut meta) = source(REMOVE_BODY_TYPE_GUID, hidden, false, false);
    for (guid, record) in named_by {
        let start = bytes.len();
        indexed_header(&mut bytes, *b"259", *record);
        bytes.extend_from_slice(&[0; 10]);
        local(&mut bytes, 40);
        let entities = vec![u64::from(*record)];
        meta.types
            .push(design_type(guid, None, 2, "Fusion", entities));
        meta.records.push(primary_record(u64::from(*record), start));
    }
    (bytes, meta)
}

fn moved_removals(bytes: &[u8], meta: &MetaStream) -> HashMap<u64, u64> {
    removals_of_moved_bodies(View::over_retained(bytes), meta).unwrap()
}

#[test]
fn a_removal_scope_belongs_to_the_one_body_to_component_object_that_names_it() {
    let object = (BODY_TO_COMPONENT_TYPE_GUID, 70);
    for (others, owned) in [
        (&[][..], true),
        (&[(BODY_TO_COMPONENT_TYPE_GUID, 71)][..], false),
        (&[(PASTE_BODIES_TYPE_GUID, 71)][..], false),
        (&[(COMBINE_TYPE_GUID, 71)][..], false),
        (&[(FEATURE_TIMELINE_TYPE_GUID, 71)][..], false),
    ] {
        let (bytes, meta) = named_removal(&[&[object], others].concat());
        let expected = owned.then_some((40, 70)).into_iter().collect();
        assert_eq!(moved_removals(&bytes, &meta), expected, "{others:?}");
    }
    let (bytes, meta) = named_removal(&[(PASTE_BODIES_TYPE_GUID, 70)]);
    assert_eq!(moved_removals(&bytes, &meta), HashMap::new());
}

#[test]
fn a_removal_scope_whose_selection_names_no_hidden_body_belongs_to_no_object() {
    let (bytes, meta) = named_removal(&[(BODY_TO_COMPONENT_TYPE_GUID, 70)]);
    assert_eq!(moved_removals(&bytes, &meta), HashMap::from([(40, 70)]));
    let node = cadmpeg_f3d_native::records::presentation::BROWSER_NODE_TYPE_GUID;
    for unregistered in [SELECTION, node] {
        let (bytes, mut meta) = named_removal(&[(BODY_TO_COMPONENT_TYPE_GUID, 70)]);
        meta.types.retain(|row| !row.is_type(unregistered));
        assert_eq!(moved_removals(&bytes, &meta), HashMap::new());
    }
    let (bytes, meta) = named_removal_of(false, &[(BODY_TO_COMPONENT_TYPE_GUID, 70)]);
    assert_eq!(moved_removals(&bytes, &meta), HashMap::new());
}
