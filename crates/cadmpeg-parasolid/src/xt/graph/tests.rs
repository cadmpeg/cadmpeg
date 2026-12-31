// SPDX-License-Identifier: Apache-2.0
//! Per-stream parse cache tests.

use crate::test_support::transmit::transmit_header_of;
use std::collections::BTreeSet;

use crate::test_support::sequence::F;
use crate::xt::graph::{pair_stream_indices, prepare_topology_streams, ParsedStreams};
use crate::xt::issue::XtLoss;
use crate::xt::layout::{ChartLayout, NurbsLayout};
use crate::xt::record::FixedLayout;
use crate::xt::{XtKind, XtOrigin, XtStream};
use crate::{Carrier, OwnedSchemaToken};

struct FixtureLayout;

impl FixedLayout for FixtureLayout {
    fn kind(&self, _tag: u8) -> Option<u16> {
        None
    }

    fn fixed_len(&self, _kind: u16) -> Option<usize> {
        None
    }

    fn payload_shift(
        &self,
        _bytes: &[u8],
        _at: usize,
        _kind: u16,
        _header_shift: usize,
    ) -> Option<usize> {
        None
    }

    fn record_base(&self, _kind: u16) -> Option<usize> {
        None
    }

    fn analytic_base(&self) -> usize {
        0
    }

    fn nurbs(&self) -> NurbsLayout {
        NurbsLayout::default()
    }

    fn chart(&self) -> ChartLayout {
        ChartLayout::default()
    }
}

fn owned_schema(text: &str) -> OwnedSchemaToken {
    OwnedSchemaToken::try_from(text).expect("the fixture text is a schema token")
}

fn xt_stream(kind: XtKind, schema: Option<&OwnedSchemaToken>, file_offset: usize) -> XtStream<'_> {
    XtStream {
        mesh_file: None,
        bytes: &[],
        origin: XtOrigin {
            carrier: Carrier::new(format!("stream@{file_offset}")),
            offset: file_offset,
            compressed: true,
        },
        kind,
        schema,
    }
}

#[test]
fn segment_order_pairs_delta_across_intervening_non_history_stream() {
    let schema_a = owned_schema("SCH_A");
    let schema_b = owned_schema("SCH_B");
    let streams = vec![
        xt_stream(XtKind::Partition, Some(&schema_a), 10),
        xt_stream(XtKind::Preview, None, 20),
        xt_stream(XtKind::Deltas, Some(&schema_a), 30),
        xt_stream(XtKind::Partition, Some(&schema_b), 40),
        xt_stream(XtKind::Deltas, Some(&schema_a), 50),
        xt_stream(XtKind::Deltas, Some(&schema_b), 60),
    ];
    let eligible = BTreeSet::from([2usize, 5]);
    assert_eq!(
        pair_stream_indices(&streams, Some(&eligible)),
        std::collections::BTreeMap::from([(0, vec![2]), (3, vec![5])])
    );
}

#[test]
fn unchanged_stream_views_borrow_the_inflated_bytes() {
    let inflated = vec![1, 2, 3];
    let schema = owned_schema("SCH_TEST_1_9999");
    let streams = vec![XtStream {
        mesh_file: None,
        bytes: &inflated,
        origin: XtOrigin {
            carrier: Carrier::new("stream@0".to_owned()),
            offset: 0,
            compressed: true,
        },
        kind: XtKind::Partition,
        schema: Some(&schema),
    }];

    let topology = prepare_topology_streams(&streams).expect("test topology streams");
    let parsed = ParsedStreams::parse(&streams, &FixtureLayout).expect("test parsed streams");

    assert!(std::ptr::eq(topology[0].source, inflated.as_slice()));
    assert!(std::ptr::eq(parsed.stream(0).source, inflated.as_slice()));
}

fn header_with_base(schema: &str, embedded: bool) -> Vec<u8> {
    transmit_header_of(
        b": TRANSMIT FILE (partition) created by test",
        schema.as_bytes(),
        embedded.then_some(250),
    )
}

fn stream_with<'a>(kind: XtKind, bytes: &'a [u8], schema: &'a OwnedSchemaToken) -> XtStream<'a> {
    XtStream {
        mesh_file: None,
        bytes,
        origin: XtOrigin {
            carrier: Carrier::new("stream@0".to_owned()),
            offset: 0,
            compressed: false,
        },
        kind,
        schema: Some(schema),
    }
}

#[track_caller]
fn assert_embedded_base_retained(kind: XtKind, bytes: &[u8], schema: &str) {
    let schema = owned_schema(schema);
    let streams = vec![stream_with(kind, bytes, &schema)];
    let parsed = ParsedStreams::parse(&streams, &FixtureLayout)
        .expect("the unestablished base parses by fixed scan");
    let retained = parsed
        .stream(0)
        .graph
        .unestablished_base()
        .expect("the stream retains its base");
    assert_eq!(retained.base, 12006);
    assert_eq!(retained.offset, bytes.len());
    assert!(retained.embedded);
    assert!(parsed.primary_facts().is_empty());
}

#[track_caller]
fn assert_direct_base_reported(kind: XtKind, bytes: &[u8], schema: &str) {
    let schema = owned_schema(schema);
    let streams = vec![stream_with(kind, bytes, &schema)];
    let parsed = ParsedStreams::parse(&streams, &FixtureLayout)
        .expect("the unestablished base parses by fixed scan");
    let retained = parsed
        .stream(0)
        .graph
        .unestablished_base()
        .expect("the stream retains its base");
    assert!(!retained.embedded);
    let facts = parsed.primary_facts();
    assert_eq!(facts.len(), 1, "{facts:?}");
    assert!(matches!(
        facts.as_slice(),
        [XtLoss::SchemaBaseUnestablished {
            stream: 0,
            base: 12006,
            offset,
        }] if *offset == bytes.len()
    ));
}

#[test]
fn an_embedded_unestablished_base_is_retained_without_a_primary_loss() {
    assert_embedded_base_retained(
        XtKind::Partition,
        &header_with_base("SCH_999_999_12006", true),
        "SCH_999_999_12006",
    );
}

#[test]
fn a_direct_unestablished_base_is_reported_once() {
    assert_direct_base_reported(
        XtKind::Partition,
        &header_with_base("SCH_999_12006", false),
        "SCH_999_12006",
    );
}

fn assembly_fields() -> Vec<crate::test_support::sequence::F> {
    use crate::test_support::sequence::F;
    vec![
        F::I(20),
        F::P(1),
        F::P(1),
        F::P(1),
        F::P(1),
        F::P(1),
        F::P(1),
        F::P(1),
        F::R(1.0e-8),
        F::R(1.0e-8),
        F::P(1),
        F::P(1),
        F::P(1),
        F::B(1),
        F::P(1),
        F::B(1),
        F::P(1),
    ]
}

fn instance_fields() -> Vec<crate::test_support::sequence::F> {
    use crate::test_support::sequence::F;
    vec![
        F::I(30),
        F::P(1),
        F::B(1),
        F::P(1),
        F::P(1),
        F::P(1),
        F::P(1),
        F::P(1),
        F::P(1),
        F::P(1),
    ]
}

fn family_facts(parsed: &ParsedStreams<'_>) -> Vec<(u16, u32)> {
    parsed
        .primary_facts()
        .into_iter()
        .filter_map(|fact| match fact {
            XtLoss::PrimaryFamilyUnread { kind, count, .. } => Some((kind, count)),
            _ => None,
        })
        .collect()
}

#[track_caller]
fn sequence_family_facts(bytes: &[u8]) -> Vec<(u16, u32)> {
    let schema = owned_schema("SCH_999_999_13006");
    let streams = vec![stream_with(XtKind::Partition, bytes, &schema)];
    let parsed = ParsedStreams::parse(&streams, &FixtureLayout).expect("the family fixture parses");
    family_facts(&parsed)
}

#[test]
fn repeated_unread_family_nodes_aggregate_into_one_fact() {
    let (bytes, _) = crate::test_support::sequence::sequence_of(&[
        (10, 2, assembly_fields()),
        (10, 4, assembly_fields()),
        (11, 3, instance_fields()),
    ]);
    assert_eq!(sequence_family_facts(&bytes), [(10, 2), (11, 1)]);
}

#[test]
fn a_stopped_sequence_still_reports_its_framed_unread_families() {
    let (mut bytes, _) = crate::test_support::sequence::sequence_of(&[(10, 2, assembly_fields())]);
    bytes.truncate(bytes.len() - 4);
    assert_eq!(sequence_family_facts(&bytes), [(10, 1)]);
}

#[test]
fn a_consumed_sequence_reports_no_unread_family() {
    let (bytes, _) = crate::test_support::sequence::topology_sequence();
    assert!(sequence_family_facts(&bytes).is_empty());
}

fn list_fields() -> Vec<F> {
    use F::{I, L, P};
    vec![
        I(20),
        P(2),
        P(1),
        P(1),
        I(3),
        I(3),
        I(1),
        I(2),
        P(21),
        P(21),
        I(0),
        L(false),
    ]
}

fn pointer_list_block_fields() -> Vec<F> {
    use F::{Pointers, I, P};
    vec![I(20), P(1), Pointers(vec![2, 3])]
}

fn world_fields() -> Vec<F> {
    use F::{I, L, P};
    vec![
        P(1),
        P(1),
        P(2),
        P(1),
        P(1),
        P(1),
        P(1),
        L(true),
        P(1),
        I(20),
        I(20),
    ]
}

fn geometric_owner_fields() -> Vec<F> {
    use F::P;
    vec![P(2), P(1), P(1), P(31)]
}

#[test]
fn the_families_that_name_nodes_and_hold_no_value_report_no_fact() {
    let (bytes, _) = crate::test_support::sequence::sequence_of(&[
        (70, 20, list_fields()),
        (74, 21, pointer_list_block_fields()),
        (101, 22, world_fields()),
        (141, 23, geometric_owner_fields()),
    ]);
    assert!(sequence_family_facts(&bytes).is_empty());
}

#[test]
fn primary_facts_report_eof_stop_and_nonzero_user_fields() {
    let schema = owned_schema("SCH_999_999_13006");
    let (mut eof_cut, _) =
        crate::test_support::sequence::sequence_of(&[(10, 2, assembly_fields())]);
    eof_cut.truncate(eof_cut.len() - 4);
    let streams = vec![stream_with(XtKind::Partition, &eof_cut, &schema)];
    let parsed = ParsedStreams::parse(&streams, &FixtureLayout).expect("parses");
    assert!(
        parsed.primary_facts().iter().any(|fact| matches!(
            fact,
            XtLoss::PrimaryFramingStopped { stream: 0, offset } if *offset == eof_cut.len()
        )),
        "facts: {:?}",
        parsed.primary_facts()
    );

    // Build a minimal neutral-binary stream with user_fields = 1 and a nonzero trailer word.
    let mut with_uf = crate::test_support::transmit::transmit_header_of(
        b": TRANSMIT FILE (partition) uf",
        b"SCH_999_13006",
        None,
    );
    // Replace trailing 0_u32 user_fields word in header with 1_u32.
    let hlen = with_uf.len();
    with_uf[hlen - 4..hlen].copy_from_slice(&1_u32.to_be_bytes());
    // Type 29 POINT node + 4-byte nonzero user field + terminator.
    with_uf.extend_from_slice(&29_u16.to_be_bytes());
    with_uf.extend_from_slice(&[0, 2]);
    with_uf.extend_from_slice(&7_u32.to_be_bytes());
    for _ in 0..4 {
        with_uf.extend_from_slice(&[0, 1]);
    }
    for value in [1.0_f64, 2.0, 3.0] {
        with_uf.extend_from_slice(&value.to_be_bytes());
    }
    with_uf.extend_from_slice(&[0, 0, 0, 9]);
    with_uf.extend_from_slice(&[0, 1, 0, 1]);
    let uf_streams = vec![stream_with(XtKind::Partition, &with_uf, &schema)];
    let uf_parsed = ParsedStreams::parse(&uf_streams, &FixtureLayout).expect("parses");
    assert!(
        uf_parsed.primary_facts().iter().any(|fact| matches!(
            fact,
            XtLoss::PrimaryUserFieldsUnread {
                stream: 0,
                words: 1
            }
        )),
        "uf facts: {:?}",
        uf_parsed.primary_facts()
    );
}
