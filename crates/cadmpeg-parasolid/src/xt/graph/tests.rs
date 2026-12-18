// SPDX-License-Identifier: Apache-2.0
//! Per-stream parse cache tests.

use std::collections::BTreeSet;

use crate::test_support::parasolid::sequence::F;
use crate::test_support::test_pmarks;
use crate::xt::graph::{pair_stream_indices, prepare_topology_streams, ParsedStreams};
use crate::xt::issue::XtLoss;
use crate::xt::layout::{ChartLayout, NurbsLayout};
use crate::xt::record::FixedLayout;
use crate::xt::{XtKind, XtOrigin, XtStream};
use crate::{Carrier, OwnedSchemaToken};

/// A fixed-record profile that names no record.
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

fn one_delta_pair(schema: &OwnedSchemaToken) -> Vec<XtStream<'_>> {
    vec![
        xt_stream(XtKind::Partition, Some(schema), 0),
        xt_stream(XtKind::Deltas, Some(schema), 1),
    ]
}

#[test]
fn delta_pairing_matches_the_nearest_preceding_partition() {
    let pair_schema = owned_schema("SCH_PAIR");
    let mut streams = vec![xt_stream(XtKind::Preview, None, 10)];
    streams.extend(one_delta_pair(&pair_schema));

    assert_eq!(
        pair_stream_indices(&streams, None),
        std::collections::BTreeMap::from([(1, vec![2])])
    );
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

/// One complete transmit header naming `schema` with no body.
fn header_with_base(schema: &str, embedded: bool) -> Vec<u8> {
    let description = b": TRANSMIT FILE (partition) created by test";
    let mut bytes = b"PS".to_vec();
    bytes.extend_from_slice(&u32::try_from(description.len()).unwrap().to_be_bytes());
    bytes.extend_from_slice(description);
    bytes.extend_from_slice(&u32::try_from(schema.len()).unwrap().to_be_bytes());
    bytes.extend_from_slice(schema.as_bytes());
    if embedded {
        bytes.extend_from_slice(&250u16.to_be_bytes());
    }
    bytes.extend_from_slice(&0u32.to_be_bytes());
    bytes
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

#[test]
fn an_embedded_unestablished_base_is_retained_without_a_primary_loss() {
    let bytes = header_with_base("SCH_999_999_12006", true);
    let body_offset = bytes.len();
    let schema = owned_schema("SCH_999_999_12006");
    let streams = vec![stream_with(XtKind::Partition, &bytes, &schema)];
    let parsed = ParsedStreams::parse(&streams, &FixtureLayout)
        .expect("the unestablished base parses by fixed scan");
    let retained = parsed
        .stream(0)
        .graph
        .unestablished_base()
        .expect("the stream retains its base");
    assert_eq!(retained.base, 12006);
    assert_eq!(retained.offset, body_offset);
    assert!(retained.embedded);
    assert!(parsed.primary_facts().is_empty());
}

#[test]
fn a_direct_unestablished_base_is_reported_once() {
    let bytes = header_with_base("SCH_999_12006", false);
    let body_offset = bytes.len();
    let schema = owned_schema("SCH_999_12006");
    let streams = vec![stream_with(XtKind::Partition, &bytes, &schema)];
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
        }] if *offset == body_offset
    ));
}

#[test]
fn an_embedded_unestablished_delta_base_is_retained_without_a_primary_loss() {
    let mut bytes = test_pmarks::header();
    let at = bytes
        .windows(5)
        .position(|window| window == b"13006")
        .expect("the fixture names base 13006");
    bytes[at..at + 5].copy_from_slice(b"12006");
    let body_offset = test_pmarks::header().len();
    let schema = owned_schema("SCH_3501171_35102_12006");
    let streams = vec![stream_with(XtKind::Deltas, &bytes, &schema)];
    let parsed = ParsedStreams::parse(&streams, &FixtureLayout).expect("the Deltas owner parses");
    let retained = parsed
        .stream(0)
        .graph
        .unestablished_base()
        .expect("the Deltas stream retains its base");
    assert_eq!(retained.base, 12006);
    assert_eq!(retained.offset, body_offset);
    assert!(retained.embedded);
    assert!(parsed.primary_facts().is_empty());
}

#[test]
fn a_direct_unestablished_delta_base_is_reported_once() {
    let bytes = header_with_base("SCH_3501171_12006", false);
    let body_offset = bytes.len();
    let schema = owned_schema("SCH_3501171_12006");
    let streams = vec![stream_with(XtKind::Deltas, &bytes, &schema)];
    let parsed = ParsedStreams::parse(&streams, &FixtureLayout).expect("the Deltas owner parses");
    let retained = parsed
        .stream(0)
        .graph
        .unestablished_base()
        .expect("the Deltas stream retains its base");
    assert!(!retained.embedded);
    let facts = parsed.primary_facts();
    assert_eq!(facts.len(), 1, "{facts:?}");
    assert!(matches!(
        facts.as_slice(),
        [XtLoss::SchemaBaseUnestablished {
            stream: 0,
            base: 12006,
            offset,
        }] if *offset == body_offset
    ));
}

/// The base-schema fields of one ASSEMBLY node.
fn assembly_fields() -> Vec<crate::test_support::parasolid::sequence::F> {
    use crate::test_support::parasolid::sequence::F;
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

/// The base-schema fields of one INSTANCE node.
fn instance_fields() -> Vec<crate::test_support::parasolid::sequence::F> {
    use crate::test_support::parasolid::sequence::F;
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

#[test]
fn framed_unread_families_are_reported_once_per_kind_in_ascending_order() {
    let (bytes, _) = crate::test_support::parasolid::sequence::sequence_of(&[
        (11, 3, instance_fields()),
        (10, 2, assembly_fields()),
    ]);
    let schema = owned_schema("SCH_999_999_13006");
    let streams = vec![stream_with(XtKind::Partition, &bytes, &schema)];
    let parsed = ParsedStreams::parse(&streams, &FixtureLayout).expect("the family fixture parses");
    assert_eq!(family_facts(&parsed), [(10, 1), (11, 1)]);
}

#[test]
fn repeated_unread_family_nodes_aggregate_into_one_fact() {
    let (bytes, _) = crate::test_support::parasolid::sequence::sequence_of(&[
        (10, 2, assembly_fields()),
        (10, 4, assembly_fields()),
        (11, 3, instance_fields()),
    ]);
    let schema = owned_schema("SCH_999_999_13006");
    let streams = vec![stream_with(XtKind::Partition, &bytes, &schema)];
    let parsed = ParsedStreams::parse(&streams, &FixtureLayout).expect("the family fixture parses");
    assert_eq!(family_facts(&parsed), [(10, 2), (11, 1)]);
}

#[test]
fn a_stopped_sequence_still_reports_its_framed_unread_families() {
    let (mut bytes, _) =
        crate::test_support::parasolid::sequence::sequence_of(&[(10, 2, assembly_fields())]);
    bytes.truncate(bytes.len() - 4);
    let schema = owned_schema("SCH_999_999_13006");
    let streams = vec![stream_with(XtKind::Partition, &bytes, &schema)];
    let parsed =
        ParsedStreams::parse(&streams, &FixtureLayout).expect("the stopped fixture parses");
    assert_eq!(family_facts(&parsed), [(10, 1)]);
}

#[test]
fn a_consumed_sequence_reports_no_unread_family() {
    let (bytes, _) = crate::test_support::parasolid::sequence::topology_sequence();
    let schema = owned_schema("SCH_999_999_13006");
    let streams = vec![stream_with(XtKind::Partition, &bytes, &schema)];
    let parsed =
        ParsedStreams::parse(&streams, &FixtureLayout).expect("the topology fixture parses");
    assert!(family_facts(&parsed).is_empty());
}

#[test]
fn a_fixed_scan_stream_reports_no_unread_family() {
    let bytes = header_with_base("SCH_999_12006", false);
    let schema = owned_schema("SCH_999_12006");
    let streams = vec![stream_with(XtKind::Partition, &bytes, &schema)];
    let parsed = ParsedStreams::parse(&streams, &FixtureLayout)
        .expect("the unestablished base parses by fixed scan");
    assert!(family_facts(&parsed).is_empty());
}

/// The base-schema fields of one LIST node.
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

/// The base-schema fields of one `POINTER_LIS_BLOCK` node.
fn pointer_list_block_fields() -> Vec<F> {
    use F::{Pointers, I, P};
    vec![I(20), P(1), Pointers(vec![2, 3])]
}

/// The base-schema fields of one WORLD node.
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

/// The base-schema fields of one `GEOMETRIC_OWNER` node.
fn geometric_owner_fields() -> Vec<F> {
    use F::P;
    vec![P(2), P(1), P(1), P(31)]
}

/// The base-schema fields of one `PE_SURF` node.
fn pe_surface_fields() -> Vec<F> {
    use F::{Pointers, C, I, P};
    vec![
        I(20),
        P(1),
        P(1),
        P(1),
        P(1),
        P(1),
        C(b'+'),
        C(b'0'),
        P(1),
        P(1),
        Pointers(vec![]),
    ]
}

#[test]
fn the_families_that_name_nodes_and_hold_no_value_report_no_fact() {
    let (bytes, _) = crate::test_support::parasolid::sequence::sequence_of(&[
        (70, 20, list_fields()),
        (74, 21, pointer_list_block_fields()),
        (101, 22, world_fields()),
        (141, 23, geometric_owner_fields()),
    ]);
    let schema = owned_schema("SCH_999_999_13006");
    let streams = vec![stream_with(XtKind::Partition, &bytes, &schema)];
    let parsed = ParsedStreams::parse(&streams, &FixtureLayout).expect("the link fixture parses");
    assert!(family_facts(&parsed).is_empty());
}

#[test]
fn a_model_content_family_reports_its_fact_among_the_reference_families() {
    let (bytes, _) = crate::test_support::parasolid::sequence::sequence_of(&[
        (74, 21, pointer_list_block_fields()),
        (120, 22, pe_surface_fields()),
    ]);
    let schema = owned_schema("SCH_999_999_13006");
    let streams = vec![stream_with(XtKind::Partition, &bytes, &schema)];
    let parsed =
        ParsedStreams::parse(&streams, &FixtureLayout).expect("the carrier fixture parses");
    assert_eq!(family_facts(&parsed), [(120, 1)]);
}
