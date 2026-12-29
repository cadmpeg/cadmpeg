// SPDX-License-Identifier: Apache-2.0
use cadmpeg_parasolid::records::node_type::{FACE, GROUP};
use cadmpeg_parasolid::test_support::replay::{embedded_partition, DeltasStream, Mark, TestNode};
use cadmpeg_parasolid::xt::layout_profile::ParasolidFixedLayout;
use cadmpeg_parasolid::xt::XtKind;

use super::*;
use crate::parasolid::StreamBody;

const B: Mark = Mark {
    xmt: 100,
    preceding: 101,
    identifier: 5,
};
const A: Mark = Mark {
    xmt: 101,
    preceding: 1,
    identifier: 3,
};

fn stream(subtype: XtKind, inflated: Vec<u8>) -> Stream {
    Stream {
        mesh_file: None,
        file_offset: 0,
        consumed: 0,
        compressed: true,
        inflated,
        body: StreamBody::Parasolid {
            subtype,
            schema: Some(cadmpeg_parasolid::OwnedSchemaToken::try_from("SCH_1_1_13006").unwrap()),
        },
    }
}

fn partition() -> Stream {
    stream(
        XtKind::Partition,
        embedded_partition(&[TestNode::bare(FACE, 20), TestNode::group(10, 1)]),
    )
}

fn deltas(created: &[(u32, u16)]) -> Vec<u8> {
    DeltasStream::embedded(B)
        .delta(&[], created, &[])
        .marks(&[A])
        .terminator()
        .finish()
}

const CREATED: [(u32, u16); 2] = [(10, GROUP), (20, FACE)];

fn lines(streams: &[Stream], pairs: &[(usize, &[usize])]) -> MainLines {
    let xt_streams = crate::parasolid::xt_streams(streams);
    let parsed = ParsedStreams::parse(&xt_streams, &ParasolidFixedLayout).unwrap();
    let pairs = pairs
        .iter()
        .map(|(partition, deltas)| (*partition, deltas.to_vec()))
        .collect();
    MainLines::read(streams, &parsed, &pairs).unwrap()
}

fn unresolved(lines: &MainLines) -> Vec<(usize, &str)> {
    lines
        .unresolved()
        .iter()
        .map(|(ordinal, reason)| (*ordinal, reason.as_str()))
        .collect()
}

#[test]
fn a_stream_that_replays_to_its_initial_mark_is_the_history_of_its_partition() {
    let streams = [partition(), stream(XtKind::Deltas, deltas(&CREATED))];
    let lines = lines(&streams, &[(0, &[1])]);
    assert_eq!(unresolved(&lines), []);
    assert_eq!(
        lines.redundant_marks(),
        BTreeSet::from([(1, B.xmt), (1, A.xmt)])
    );
    let history = lines.history(0).unwrap();
    assert!(history.created(20).is_some());
    assert!(lines.history(1).is_none());
}

#[test]
fn an_unpaired_stream_and_a_shared_partition_state_no_history() {
    let streams = [
        partition(),
        stream(XtKind::Deltas, deltas(&CREATED)),
        stream(XtKind::Deltas, deltas(&CREATED)),
    ];
    let unpaired = lines(&streams, &[(0, &[1])]);
    assert_eq!(
        unresolved(&unpaired),
        [(2, "no partition pairs with the stream")]
    );
    let shared = lines(&streams, &[(0, &[1, 2])]);
    assert_eq!(
        unresolved(&shared),
        [
            (1, "its partition pairs with several Deltas streams"),
            (2, "its partition pairs with several Deltas streams"),
        ]
    );
    assert!(shared.history(0).is_none());
}

#[test]
fn a_stream_that_does_not_apply_to_its_partition_states_no_history() {
    let streams = [
        partition(),
        stream(XtKind::Deltas, deltas(&[(10, GROUP), (21, FACE)])),
    ];
    let lines = lines(&streams, &[(0, &[1])]);
    assert_eq!(
        unresolved(&lines),
        [(1, "delta of mark 5 removes absent node 21")]
    );
    assert!(lines.redundant_marks().is_empty());
}

#[test]
fn unread_bytes_after_the_main_line_stay_unresolved() {
    let mut bytes = deltas(&CREATED);
    let offset = bytes.len();
    bytes.extend([0xff; 12]);
    let streams = [partition(), stream(XtKind::Deltas, bytes)];
    let lines = lines(&streams, &[(0, &[1])]);
    let [(1, reason)] = unresolved(&lines)[..] else {
        panic!("one unresolved stream");
    };
    assert_eq!(
        reason,
        format!("the main line replays to the initial mark, and the 12 byte(s) from offset {offset} are unread")
    );
    assert!(lines.history(0).is_some());
}

#[test]
fn a_paired_deltas_stream_that_does_not_parse_states_why() {
    let streams = [partition(), stream(XtKind::Deltas, b"not deltas".to_vec())];
    let parsed = ParsedStreams::parse(&[], &ParasolidFixedLayout).unwrap();
    let pairs = BTreeMap::from([(0, vec![1])]);
    let lines = MainLines::read(&streams, &parsed, &pairs).unwrap();
    assert_eq!(
        unresolved(&lines),
        [(1, "its Deltas stream does not frame")]
    );
    assert!(lines.history(0).is_none());
}
