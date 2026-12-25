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
                crate::records::presentation::BROWSER_NODE_TYPE_GUID,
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
fn hidden_body_consumption_uses_the_second_run_and_either_browser_flag() {
    for consumer in [COMBINE_TYPE_GUID, REMOVE_BODY_TYPE_GUID] {
        for flag in [false, true] {
            for first_run in [false, true] {
                let (bytes, meta) = source(consumer, true, flag, first_run);
                let consumed =
                    consumed_body_entities(View::over_retained(&bytes), &meta, |_| false).unwrap();
                assert_eq!(consumed, HashMap::from([(50, BTreeSet::from([40]))]));
            }
        }
    }
}

#[test]
fn visible_nodes_and_other_scope_types_supply_no_consumption() {
    for (consumer, hidden) in [(COMBINE_TYPE_GUID, false), (SELECTION_BASE, true)] {
        let (bytes, meta) = source(consumer, hidden, true, false);
        assert!(
            consumed_body_entities(View::over_retained(&bytes), &meta, |_| false)
                .unwrap()
                .is_empty()
        );
    }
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

/// The bytes before the body runs of one `Extrude` scope, and the runs as
/// browser-node records.
struct Runs {
    prologue: &'static [u8],
    created: &'static [u64],
    consumed: &'static [u64],
    typed: bool,
}

const GROUP: u64 = 39;
const NULL_GUID: &str = "00000000-0000-0000-0000-000000000000";
const PROLOGUE: &[u8] = &[0; 9];
/// The prologue and result operation of a join scope of type version `8`.
const JOIN_PROLOGUE: &[u8] = &[
    0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0,
];

/// Append the scope `record` that stores `runs`, its counted GUID, and its
/// ordered-reference table.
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
            crate::records::presentation::BROWSER_NODE_TYPE_GUID,
        ),
        (
            runs.consumed,
            crate::records::presentation::BROWSER_NODE_TYPE_GUID,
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

/// An `Extrude` scope, record 40, that stores `runs` before its counted GUID,
/// and the browser nodes 30 (body 50, hidden) and 31 (body 51, hidden when
/// `target_hidden`), both created by record 60.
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
                crate::records::presentation::BROWSER_NODE_TYPE_GUID,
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

fn consumed_by_extrude(
    version: u32,
    runs: &Runs,
    target_hidden: bool,
) -> HashMap<u64, BTreeSet<u64>> {
    let (bytes, meta) = extrude_source(version, runs, target_hidden);
    consumed_body_entities(View::over_retained(&bytes), &meta, |_| false).unwrap()
}

/// Append one whole-body selection record for each `(record, node, scope)`.
fn select(bytes: &mut Vec<u8>, meta: &mut MetaStream, selections: &[(u32, u64, u64)]) {
    let (named, named_meta) = source(EXTRUDE_TYPE_GUID, true, true, false);
    let selection = &named[..usize::try_from(named_meta.records[1].bulk_offset).unwrap()];
    let scope_at = selection.len() - LOCAL_REFERENCE_LEN;
    let node_at = scope_at - size_of::<u32>() - LOCAL_REFERENCE_LEN;
    for (record, node, scope) in selections {
        let mut selection = selection.to_vec();
        selection[7..11].copy_from_slice(&record.to_le_bytes());
        // After ten zero bytes, a zero clause count, and a presence byte, the
        // reference to the nested record, two after the selection.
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

/// The type, the index, and the one named record of a record.
type Item = (&'static str, u32, u64);

/// Append the scope 41 of type `scope`, and the `items`.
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

/// A timeline that lists the scope 41.
const TIMELINE: Item = (FEATURE_TIMELINE_TYPE_GUID, 70, 41);

/// A timeline that lists the scope 40.
const LISTS_40: Item = (FEATURE_TIMELINE_TYPE_GUID, 69, 40);

/// The consumed bodies, and the scope and body of each assumed consumption.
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
    /// Nine zero bytes and a local reference to record 41.
    const NAMES_41: &[u8] = &[0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 41, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    // The Combine, record 40, selects its target, node 31, and its tool,
    // node 30. Its consumed run names the tool alone.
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
        // A scope that is no timeline item ends the body at no item.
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
    // No other scope consumes the target.
    for listed in [false, true] {
        assert_eq!(
            consumed(PROLOGUE, None, true, listed),
            expected(&[40], listed)
        );
    }
    // The RemoveBody scope is a part of the Combine that names it.
    assert_eq!(
        consumed(NAMES_41, Some((REMOVE_BODY_TYPE_GUID, &[][..])), true, true),
        expected(&[40, 41], false)
    );
}

/// The Combine 40 is a timeline item whose consumed run omits its target, node
/// 31. The scope 41 selects that node too, and no timeline lists it.
#[test]
fn a_linked_scope_that_repeats_an_item_consumes_as_a_timeline_item() {
    let runs = Runs {
        prologue: PROLOGUE,
        created: &[],
        consumed: &[30],
        typed: false,
    };
    for (scope, linked, target) in [
        (COMBINE_TYPE_GUID, true, &[41][..]),
        (COMBINE_TYPE_GUID, false, &[40, 41]),
        // A linked scope of another kind is a part of the item.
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
    }
}

#[test]
fn an_extrude_consumes_the_hidden_bodies_of_its_consumed_run() {
    for version in [1, 5, 6, 7, 8] {
        for typed in [false, true] {
            for created in [&[][..], &[31][..]] {
                // The consumed run decides, also when a later item hides the
                // body that the join keeps.
                for target_hidden in [false, true] {
                    let runs = Runs {
                        prologue: PROLOGUE,
                        created,
                        consumed: &[30],
                        typed,
                    };
                    assert_eq!(
                        consumed_by_extrude(version, &runs, target_hidden),
                        HashMap::from([(50, BTreeSet::from([40]))]),
                        "version {version} typed {typed} created {created:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn a_primitive_consumes_the_hidden_bodies_of_its_consumed_run() {
    for guid in RUN_CONSUMER_TYPE_GUIDS {
        for typed in [false, true] {
            for (consumed, expected) in [
                (&[30][..], HashMap::from([(50, BTreeSet::from([40]))])),
                (&[31][..], HashMap::new()),
                (&[][..], HashMap::new()),
            ] {
                let runs = Runs {
                    prologue: PROLOGUE,
                    created: &[],
                    consumed,
                    typed,
                };
                let (bytes, mut meta) = extrude_source(7, &runs, false);
                meta.types[1] = design_type(guid, None, 0, "Fusion", vec![40]);
                let bodies =
                    consumed_body_entities(View::over_retained(&bytes), &meta, |_| false).unwrap();
                assert_eq!(bodies, expected, "{guid} typed {typed} {consumed:?}");
            }
        }
    }
}

#[test]
fn an_extrude_consumes_no_created_and_no_visible_body() {
    for typed in [false, true] {
        for (created, consumed) in [(&[30][..], &[][..]), (&[][..], &[31][..])] {
            let runs = Runs {
                prologue: PROLOGUE,
                created,
                consumed,
                typed,
            };
            assert_eq!(consumed_by_extrude(7, &runs, false), HashMap::new());
        }
    }
}

#[test]
fn a_consumed_run_needs_its_stored_count() {
    let runs = Runs {
        prologue: PROLOGUE,
        created: &[],
        consumed: &[30],
        typed: false,
    };
    let (mut bytes, meta) = extrude_source(7, &runs, false);
    let scope = usize::try_from(meta.records[2].bulk_offset).unwrap();
    let count_at = scope + 11 + PROLOGUE.len() + size_of::<u32>();
    assert_eq!(View::u32_le_at(&bytes, count_at), Some(1));
    bytes[count_at] = 2;
    let consumed = consumed_body_entities(View::over_retained(&bytes), &meta, |_| false).unwrap();
    assert_eq!(consumed, HashMap::new());
}

#[test]
fn a_consumed_run_ends_before_the_guid_that_a_reference_table_follows() {
    let runs = Runs {
        prologue: PROLOGUE,
        created: &[],
        consumed: &[30],
        typed: false,
    };
    let (source_bytes, source_meta) = extrude_source(7, &runs, false);
    // The bytes `added` end the scope record.
    let consumed = |added: &[u8]| {
        let (mut bytes, mut meta) = (source_bytes.clone(), source_meta.clone());
        let end = usize::try_from(meta.records[3].bulk_offset).unwrap();
        bytes.splice(end..end, added.iter().copied());
        meta.records[3] = primary_record(GROUP, end + added.len());
        consumed_body_entities(View::over_retained(&bytes), &meta, |_| false).unwrap()
    };
    let read = HashMap::from([(50, BTreeSet::from([40]))]);
    assert_eq!(consumed(&[]), read);
    // Three empty runs and a GUID without a table are no reading.
    let mut guid = vec![0; 12];
    lp_utf16(&mut guid, NULL_GUID);
    assert_eq!(consumed(&guid), read);
    for (gap, count, typed, second) in [
        (3, 1, false, true),
        (3, 1, true, true),
        (1, 1, true, true),
        (1, 1, false, false),
        (2, 1, false, false),
        (3, 0, false, false),
        (3, 2, false, false),
    ] {
        let mut table = guid.clone();
        table.extend(std::iter::repeat_n(0, gap));
        table.extend_from_slice(&u32::to_le_bytes(count));
        if typed {
            typed_local_reference(&mut table, GROUP, OPERAND_GROUP_TYPE_GUID);
        } else {
            local(&mut table, GROUP);
        }
        // Two readings are none.
        let expected = if second { HashMap::new() } else { read.clone() };
        assert_eq!(
            consumed(&table),
            expected,
            "{gap} zero bytes, count {count}, typed {typed}"
        );
    }
}

#[test]
fn a_join_consumes_a_participant_that_its_run_omits_where_no_other_scope_does() {
    const NO_BODY: Runs = Runs {
        prologue: JOIN_PROLOGUE,
        created: &[],
        consumed: &[],
        typed: false,
    };
    // The join names the hidden node 30 and the node 31.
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

    // A Combine in the timeline whose run omits the body too ends it in place
    // of the join.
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

#[test]
fn a_stitch_consumes_the_hidden_surfaces_of_its_consumed_run() {
    for typed in [false, true] {
        for (consumed, target_hidden, bodies) in [
            (&[30, 31][..], true, &[50, 51][..]),
            (&[30, 31][..], false, &[50][..]),
            (&[30][..], true, &[50][..]),
            (&[][..], true, &[][..]),
        ] {
            let runs = Runs {
                prologue: PROLOGUE,
                created: &[],
                consumed,
                typed,
            };
            let (bytes, mut meta) = extrude_source(0, &runs, target_hidden);
            meta.types[1] = design_type(SURFACE_STITCH_TYPE_GUID, None, 0, "Fusion", vec![40]);
            let expected: HashMap<_, _> = bodies
                .iter()
                .map(|body| (*body, BTreeSet::from([40])))
                .collect();
            assert_eq!(
                consumption(&bytes, &meta),
                (expected, BTreeSet::new()),
                "{consumed:?} typed {typed} target hidden {target_hidden}"
            );
        }
    }
}

#[test]
fn a_stitch_leaves_a_surface_that_its_run_omits_to_the_scope_that_consumes_it() {
    // The Stitch, record 40, selects the nodes 30 and 31 and consumes node 30.
    let consumed = |later: Option<&[Item]>| {
        let runs = Runs {
            prologue: PROLOGUE,
            created: &[],
            consumed: &[30],
            typed: false,
        };
        let (mut bytes, mut meta) = extrude_source(0, &runs, true);
        meta.types[1] = design_type(SURFACE_STITCH_TYPE_GUID, None, 0, "Fusion", vec![40]);
        let mut selections = vec![(17, 30, 40), (16, 31, 40)];
        if later.is_some() {
            selections.push((15, 31, 41));
        }
        select(&mut bytes, &mut meta, &selections);
        if let Some(items) = later {
            append_later(&mut bytes, &mut meta, COMBINE_TYPE_GUID, items);
        }
        append_items(&mut bytes, &mut meta, &[LISTS_40]);
        consumption(&bytes, &meta)
    };
    for (later, consumers, assumed) in [
        (Some(&[TIMELINE][..]), &[41][..], false),
        (Some(&[][..]), &[40, 41][..], true),
        (None, &[40][..], true),
    ] {
        let expected: Consumption = (
            HashMap::from([
                (50, BTreeSet::from([40])),
                (51, consumers.iter().copied().collect()),
            ]),
            assumed.then_some((40, 51)).into_iter().collect(),
        );
        assert_eq!(consumed(later), expected, "{later:?}");
    }
}

#[test]
fn a_stitch_ends_a_body_that_the_run_of_a_join_omits() {
    let runs = |prologue, consumed| Runs {
        prologue,
        created: &[],
        consumed,
        typed: false,
    };
    let (mut bytes, mut meta) = extrude_source(8, &runs(JOIN_PROLOGUE, &[]), false);
    select(&mut bytes, &mut meta, &[(17, 30, 40), (16, 31, 40)]);
    meta.records.push(primary_record(41, bytes.len()));
    append_scope(&mut bytes, 41, &runs(PROLOGUE, &[30]));
    meta.types.push(design_type(
        SURFACE_STITCH_TYPE_GUID,
        None,
        0,
        "Fusion",
        vec![41],
    ));
    append_items(&mut bytes, &mut meta, &[LISTS_40, TIMELINE]);
    assert_eq!(
        consumption(&bytes, &meta),
        (HashMap::from([(50, BTreeSet::from([41]))]), BTreeSet::new())
    );
}

/// Append a body map that pairs `entity` with a BREP blob. The map ends the
/// stream, and its type ends the type table.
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

/// A suppressed, rolled-back, or failed Stitch keeps its runs, and the body map
/// does not pair its result.
#[test]
fn a_stitch_without_a_result_body_leaves_its_input_to_a_later_item() {
    // The Stitch, record 40, creates node 31 (body 51) from node 30 (body 50).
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

/// A Stitch removes an input surface of another component through a companion
/// `RemoveBody` scope, and its consumed run omits that surface.
#[test]
fn a_stitch_consumes_the_surface_that_its_companion_removes() {
    /// Nine zero bytes and a local reference to record 41.
    const NAMES_41: &[u8] = &[0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 41, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    let runs = Runs {
        prologue: NAMES_41,
        created: &[],
        consumed: &[30],
        typed: false,
    };
    let (mut bytes, mut meta) = extrude_source(0, &runs, true);
    meta.types[1] = design_type(SURFACE_STITCH_TYPE_GUID, None, 0, "Fusion", vec![40]);
    select(
        &mut bytes,
        &mut meta,
        &[(17, 30, 40), (16, 31, 40), (15, 31, 41)],
    );
    append_later(&mut bytes, &mut meta, REMOVE_BODY_TYPE_GUID, &[LISTS_40]);
    let expected: Consumption = (
        HashMap::from([(50, BTreeSet::from([40])), (51, BTreeSet::from([40, 41]))]),
        BTreeSet::new(),
    );
    assert_eq!(consumption(&bytes, &meta), expected);
}

/// A scope of a component: its record, type, consumed run, and the item that
/// creates the component.
type ComponentScope = (u32, &'static str, &'static [u64], u32);

/// A name, the scopes, the records that a timeline lists, the consumers of the
/// body, and the scopes that consume it by assumption.
type Case = (
    &'static str,
    Vec<ComponentScope>,
    &'static [u64],
    &'static [u64],
    &'static [u64],
);

/// The bytes and types of `scopes`, whose components the PCB items 11 and 12
/// create, with the browser nodes of [`extrude_source`] and one whole-body
/// selection of node 30 for each `Combine` and `RemoveBody`.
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

/// The `Combine` 60 names the `RemoveBody` scope 43 of the same component.
#[test]
fn an_owned_removal_scope_of_a_component_stands_where_its_owner_stands() {
    for (owner, listed, consumers, placed) in [
        (Some(COMBINE_TYPE_GUID), vec![11, 60], vec![43, 60], true),
        (Some(COMBINE_TYPE_GUID), vec![11], vec![11, 43, 60], false),
        (None, vec![11], vec![11, 43], false),
    ] {
        let (mut bytes, mut meta) =
            component_source(&[(43, REMOVE_BODY_TYPE_GUID, &[], 11)], &listed);
        if let Some(guid) = owner {
            append_items(&mut bytes, &mut meta, &[(guid, 60, 43)]);
        }
        let consumers = consumers.into_iter().collect::<BTreeSet<_>>();
        // The unlisted owner stores its paired header.
        if owner.is_some() && !listed.contains(&60) {
            meta.secondary_records.push(primary_record(60, bytes.len()));
            indexed_header(&mut bytes, *b"258", 60);
            bytes.extend_from_slice(&[0; 8]);
            local(&mut bytes, 911);
        }
        assert_eq!(
            consumption(&bytes, &meta),
            (HashMap::from([(50, consumers)]), BTreeSet::new()),
            "{owner:?} {listed:?}"
        );
        assert_eq!(
            removals_of_listed_items(&bytes, &meta).unwrap(),
            placed.then_some(43).into_iter().collect::<HashSet<_>>()
        );
    }
}

/// Appends a linked-scope table that links the scopes `linked` to `item`.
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

/// The PCB item 11 creates the component of the scope 41, and the document
/// links that scope to the `Combine` 42 of another component.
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

/// The `Combine` 60, in the component of the removal or in another one, names
/// the `RemoveBody` scope 43, and the document links the `Combine` to the
/// timeline item 42.
#[test]
fn a_removal_scope_whose_owner_is_linked_to_an_item_stands_there() {
    for collection in [911, 913] {
        removal_with_linked_owner(collection);
    }
}

fn removal_with_linked_owner(collection: u64) {
    let (mut bytes, mut meta) =
        component_source(&[(43, REMOVE_BODY_TYPE_GUID, &[], 11)], &[11, 42]);
    append_items(&mut bytes, &mut meta, &[(COMBINE_TYPE_GUID, 60, 43)]);
    meta.secondary_records.push(primary_record(60, bytes.len()));
    indexed_header(&mut bytes, *b"258", 60);
    bytes.extend_from_slice(&[0; 8]);
    local(&mut bytes, collection);
    link(&mut bytes, &mut meta, 42, &[42, 60]);
    assert_eq!(
        consumption(&bytes, &meta),
        (
            HashMap::from([(50, BTreeSet::from([42, 43, 60]))]),
            BTreeSet::new()
        )
    );
    assert_eq!(
        removals_of_listed_items(&bytes, &meta).unwrap(),
        HashSet::from([43])
    );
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

/// A `RemoveBody` scope belongs to the `Combine`, Boundary Fill, paste, or
/// body-to-component item whose record names it in either reference spelling,
/// and a paste or body-to-component object lists the `Base Feature` scope that
/// it owns.
#[test]
fn the_item_that_names_a_removal_scope_consumes_its_bodies() {
    const TIMELINE_GROUP: &str = "A917FE80-93D6-45AD-B741-93BB1ACA5E61";
    const REMOVAL: u64 = 40;
    const ITEM: u32 = 70;
    const BASE_FEATURE: u64 = 80;
    let moves = [REMOVAL, u64::from(ITEM), BASE_FEATURE];
    for (item, consumers) in [
        (PASTE_BODIES_TYPE_GUID, &moves[..]),
        (BODY_TO_COMPONENT_TYPE_GUID, &moves[..]),
        (COMBINE_TYPE_GUID, &moves[..2]),
        (BOUNDARY_FILL_TYPE_GUID, &moves[..2]),
        (TIMELINE_GROUP, &moves[..1]),
    ] {
        for typed in [false, true] {
            for names_removal in [false, true] {
                let (mut bytes, mut meta) = source(REMOVE_BODY_TYPE_GUID, true, false, false);
                let item_start = bytes.len();
                indexed_header(&mut bytes, *b"259", ITEM);
                bytes.extend_from_slice(&[0; 10]);
                let removal = names_removal.then_some((REMOVAL, REMOVE_BODY_TYPE_GUID));
                for (target, guid) in [(BASE_FEATURE, BASE_FEATURE_TYPE_GUID)]
                    .into_iter()
                    .chain(removal)
                {
                    if typed {
                        bytes.push(1);
                        bytes.extend_from_slice(&target.to_le_bytes());
                        crate::test_support::lp_ascii(&mut bytes, guid);
                        bytes.extend_from_slice(&[0, 0]);
                    } else {
                        local(&mut bytes, target);
                    }
                }
                let base_feature_start = bytes.len();
                indexed_header(&mut bytes, *b"260", 80);
                meta.types.extend([
                    design_type(item, None, 0, "Fusion", vec![u64::from(ITEM)]),
                    design_type(
                        BASE_FEATURE_TYPE_GUID,
                        None,
                        0,
                        "Fusion",
                        vec![BASE_FEATURE],
                    ),
                ]);
                meta.records.extend([
                    primary_record(u64::from(ITEM), item_start),
                    primary_record(BASE_FEATURE, base_feature_start),
                ]);
                let consumed =
                    consumed_body_entities(View::over_retained(&bytes), &meta, |_| false).unwrap();
                let expected = if names_removal {
                    consumers
                } else {
                    &moves[..1]
                };
                assert_eq!(
                    consumed,
                    HashMap::from([(50, expected.iter().copied().collect())]),
                    "{item} typed {typed}"
                );
            }
        }
    }
}

/// A `RemoveBody` scope that a timeline record lists is an item of its own,
/// and a scope that two items name belongs to neither.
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
