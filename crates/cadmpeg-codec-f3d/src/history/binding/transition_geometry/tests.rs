// SPDX-License-Identifier: Apache-2.0
use super::*;
use crate::history_records::tail::{payload, same_content};
use crate::history_records::{AsmHistoricalEntityDelta, AsmHistoricalTopology, AsmStateSnapshot};

fn record(attribute: i64, carrier: i64) -> Record {
    Record {
        index: 1,
        name: "face".into(),
        tokens: vec![
            Token::Ref(attribute),
            Token::Long(-1),
            Token::Ref(-1),
            Token::Ref(-1),
            Token::Ref(-1),
            Token::Ref(-1),
            Token::Ref(-1),
            Token::Ref(carrier),
            Token::False,
            Token::False,
        ]
        .into(),
        offset: 0,
        len: 0,
    }
}

#[test]
fn transition_geometry_compares_updated_record_content() {
    let topology = AsmHistoricalTopology {
        faces: vec![1],
        ..Default::default()
    };
    let older = BTreeMap::from([(1, 10)]);
    let newer = BTreeMap::from([(1, 11)]);
    let mut transition = AsmHistoricalTransition::between(
        Some(AsmStateSnapshot {
            state_id: 0,
            topology: &topology,
            versions: &older,
        }),
        AsmStateSnapshot {
            state_id: 1,
            topology: &topology,
            versions: &newer,
        },
    )
    .unwrap();
    let mut archive = HistoricalRecordArchive::from([(10, record(20, 30)), (11, record(21, 30))]);
    assert!(unchanged(&transition, &older, &newer, &archive));
    archive.insert(11, record(21, 31));
    assert!(!unchanged(&transition, &older, &newer, &archive));
    archive.0[10] = None;
    assert!(!unchanged(&transition, &older, &newer, &archive));
    transition.topology.faces = AsmHistoricalEntityDelta {
        inserted: vec![1],
        ..Default::default()
    };
    assert!(!unchanged(&transition, &older, &newer, &archive));
}

#[test]
fn transition_geometry_compares_positions_parameters_and_senses() {
    for (old, new) in [
        (
            Token::Position([0.0, 2.0, 3.0]),
            Token::Position([1.0, 2.0, 3.0]),
        ),
        (Token::Vector2([0.0, 1.0]), Token::Vector2([0.0, 2.0])),
        (Token::Double(1.0), Token::Double(2.0)),
        (Token::False, Token::True),
        (Token::Ref(2), Token::Ref(3)),
    ] {
        let mut before = record(20, 30);
        let mut after = record(21, 30);
        before.tokens = vec![Token::Ref(20), old].into();
        after.tokens = vec![Token::Ref(21), new].into();
        assert!(!same_content(&before, &after));
    }
}

#[test]
fn transition_geometry_requires_matching_record_type_and_prefix() {
    let before = record(20, 30);
    let mut after = record(21, 30);
    after.name = "edge".into();
    assert!(!same_content(&before, &after));
    after.name = "face".into();
    after.tokens = before.tokens[1..].to_vec().into();
    assert!(!same_content(&before, &after));
}

fn named(name: &str, tokens: Vec<Token>) -> Record {
    Record {
        index: 1,
        name: name.into(),
        tokens: tokens.into(),
        offset: 0,
        len: 0,
    }
}

fn free_edge(coedge: i64) -> Record {
    named(
        "edge",
        vec![
            Token::Ref(-1),
            Token::Long(-1),
            Token::Ref(-1),
            Token::Ref(6),
            Token::Double(0.0),
            Token::Ref(7),
            Token::Double(1.0),
            Token::Ref(coedge),
            Token::Ref(8),
            Token::False,
            Token::Str("unknown".into()),
        ],
    )
}

fn free_vertex(point: i64) -> Record {
    named(
        "vertex",
        vec![
            Token::Ref(-1),
            Token::Long(-1),
            Token::Ref(5),
            Token::Ref(point),
        ],
    )
}

fn free_edge_topology(extra_vertex: bool) -> AsmHistoricalTopology {
    let mut vertices = vec![6, 7];
    if extra_vertex {
        vertices.push(11);
    }
    AsmHistoricalTopology {
        bodies: vec![5],
        regions: vec![5],
        shells: vec![5],
        faces: vec![1],
        edges: vec![5],
        vertices,
        curves: vec![8],
        points: vec![9, 10],
        ..Default::default()
    }
}

fn free_edge_archive(coedge: i64, carrier: i64) -> HistoricalRecordArchive {
    HistoricalRecordArchive::from([
        (10, record(20, 30)),
        (11, record(21, carrier)),
        (50, free_edge(coedge)),
        (60, free_vertex(9)),
        (70, free_vertex(10)),
        (
            80,
            named(
                "straight-curve",
                vec![
                    Token::Ref(-1),
                    Token::Long(-1),
                    Token::Ref(-1),
                    Token::Position([0.0, 0.0, 0.0]),
                    Token::Position([1.0, 0.0, 0.0]),
                ],
            ),
        ),
        (
            90,
            named(
                "point",
                vec![
                    Token::Ref(-1),
                    Token::Long(-1),
                    Token::Ref(-1),
                    Token::Position([0.0, 0.0, 0.0]),
                ],
            ),
        ),
        (
            100,
            named(
                "point",
                vec![
                    Token::Ref(-1),
                    Token::Long(-1),
                    Token::Ref(-1),
                    Token::Position([1.0, 0.0, 0.0]),
                ],
            ),
        ),
        (110, free_vertex(9)),
    ])
}

fn free_edge_versions(extra_vertex: bool) -> BTreeMap<i64, i64> {
    let mut versions = BTreeMap::from([
        (1, 11),
        (5, 50),
        (6, 60),
        (7, 70),
        (8, 80),
        (9, 90),
        (10, 100),
    ]);
    if extra_vertex {
        versions.insert(11, 110);
    }
    versions
}

fn free_edge_unchanged(insert: bool, extra_vertex: bool, coedge: i64, carrier: i64) -> bool {
    let faces = AsmHistoricalTopology {
        faces: vec![1],
        ..Default::default()
    };
    let with_edge = free_edge_topology(extra_vertex);
    let face_versions = BTreeMap::from([(1, 10)]);
    let edge_versions = free_edge_versions(extra_vertex);
    let (older, newer) = if insert {
        ((&faces, &face_versions), (&with_edge, &edge_versions))
    } else {
        ((&with_edge, &edge_versions), (&faces, &face_versions))
    };
    let transition = AsmHistoricalTransition::between(
        Some(AsmStateSnapshot {
            state_id: 0,
            topology: older.0,
            versions: older.1,
        }),
        AsmStateSnapshot {
            state_id: 1,
            topology: newer.0,
            versions: newer.1,
        },
    )
    .unwrap();
    unchanged(
        &transition,
        older.1,
        newer.1,
        &free_edge_archive(coedge, carrier),
    )
}

#[test]
fn transition_geometry_admits_inserted_saved_free_edges() {
    assert!(free_edge_unchanged(true, false, -1, 30));
}

#[test]
fn transition_geometry_refuses_geometric_change_beside_saved_free_edges() {
    // A face carrier change still refuses the transition.
    assert!(!free_edge_unchanged(true, false, -1, 31));
    // An edge that a coedge uses belongs to a face loop.
    assert!(!free_edge_unchanged(true, false, 3, 30));
    // An inserted vertex that no inserted free edge uses.
    assert!(!free_edge_unchanged(true, true, -1, 30));
    // Deleted saved free edges stay refused.
    assert!(!free_edge_unchanged(false, false, -1, 30));
}

/// One SAB name chain: each part before the last a sub-identifier.
fn name_chain(bytes: &mut Vec<u8>, chain: &[&str]) {
    for (index, part) in chain.iter().enumerate() {
        let tag = if index + 1 == chain.len() { 0x0d } else { 0x0e };
        bytes.extend_from_slice(&[tag, u8::try_from(part.len()).unwrap()]);
        bytes.extend_from_slice(part.as_bytes());
    }
}

/// The framed history record with name `chain` and entity `references`,
/// wrapped by the `End-of-ASM-History-Section` chain when `wrapped`.
fn framed_history_record(wrapped: bool, chain: &[&str], references: &[i64]) -> Record {
    let mut bytes = Vec::new();
    if wrapped {
        name_chain(&mut bytes, &["End", "of", "ASM", "History", "Section"]);
    }
    name_chain(&mut bytes, chain);
    for reference in references {
        bytes.push(0x0c);
        bytes.extend_from_slice(&reference.to_le_bytes());
    }
    bytes.push(0x11);
    let mut records = crate::test_support::with_decode_context(|ctx| {
        cadmpeg_asm::sab::frame_history(
            ctx,
            &bytes,
            0,
            bytes.len(),
            cadmpeg_asm::kernel_header::RefWidth::Eight,
            None,
        )
        .unwrap()
    });
    assert_eq!(records.len(), 1);
    records.remove(0)
}

#[test]
fn transition_geometry_reads_the_wrapped_snapshot_record_after_its_name_chain() {
    let active = framed_history_record(false, &["body"], &[61, -1, 8, -1, -1]);
    let snapshot = framed_history_record(true, &["body"], &[70, -1, 8, -1, -1]);
    assert_eq!(snapshot.name, "body");
    assert!(same_content(&snapshot, &active));
    assert!(same_content(&active, &snapshot));
    let moved = framed_history_record(true, &["body"], &[70, -1, 9, -1, -1]);
    assert!(!same_content(&moved, &active));
    let surface = framed_history_record(false, &["plane", "surface"], &[61, -1, 8]);
    let snapshot_surface = framed_history_record(true, &["plane", "surface"], &[70, -1, 8]);
    assert_eq!(snapshot_surface.name, "plane-surface");
    assert!(same_content(&snapshot_surface, &surface));
}

#[test]
fn transition_geometry_keeps_a_payload_identifier_that_is_not_the_record_name() {
    let before = named("body", vec![Token::Ident("lump".into()), Token::Ref(3)]);
    let after = named("body", vec![Token::Ref(3)]);
    assert!(!same_content(&before, &after));
}

#[test]
fn transition_geometry_admits_a_timestamp_change_on_the_wrapped_snapshot_body() {
    let topology = AsmHistoricalTopology {
        bodies: vec![5],
        ..Default::default()
    };
    let older = BTreeMap::from([(5, 50), (7, 52), (9, 53)]);
    let newer = BTreeMap::from([(5, 5), (6, 6), (7, 7)]);
    let mut transition = AsmHistoricalTransition::between(
        Some(AsmStateSnapshot {
            state_id: 0,
            topology: &topology,
            versions: &older,
        }),
        AsmStateSnapshot {
            state_id: 1,
            topology: &topology,
            versions: &newer,
        },
    )
    .unwrap();
    transition.records = AsmHistoricalEntityDelta {
        inserted: vec![6],
        deleted: vec![9],
        updated: vec![5, 7],
    };
    transition.topology.bodies = AsmHistoricalEntityDelta {
        updated: vec![5],
        ..Default::default()
    };
    let wrapped_body = framed_history_record(true, &["body"], &[9, -1, 8, -1, -1]);
    let attribute = |next: i64, previous: i64| {
        named(
            "ATTRIB_CUSTOM-attrib",
            vec![
                Token::Ref(-1),
                Token::Long(-1),
                Token::Ref(next),
                Token::Ref(previous),
                Token::Ref(5),
                Token::Str("Timestamp_attrib_def".into()),
            ],
        )
    };
    let archive = HistoricalRecordArchive::from([
        (50, wrapped_body),
        (
            5,
            framed_history_record(false, &["body"], &[6, -1, 8, -1, -1]),
        ),
        (53, attribute(7, -1)),
        (6, attribute(7, -1)),
        (52, attribute(-1, 9)),
        (7, attribute(-1, 6)),
    ]);
    assert!(unchanged(&transition, &older, &newer, &archive));
}

#[test]
fn a_wrapped_name_can_contain_hyphens_inside_an_identifier() {
    let mut wrapped = record(1, 2);
    wrapped.name = "a-b-c-d".into();
    wrapped.tokens = vec![
        Token::SubIdent("a-b".into()),
        Token::Ident("c-d".into()),
        Token::Long(7),
    ]
    .into();
    assert_eq!(payload(&wrapped), &[Token::Long(7)]);
    wrapped.name = "a-bc-d".into();
    assert_eq!(payload(&wrapped), wrapped.tokens.as_ref());
}

#[test]
fn an_archived_body_name_is_framing_in_the_geometry_flag() {
    let archived = named(
        "body",
        vec![Token::Ident("body".into()), Token::Ref(9), Token::Ref(3)],
    );
    let live = named("body", vec![Token::Ref(2), Token::Ref(3)]);
    assert!(same_content(&archived, &live));
    assert!(same_content(&live, &archived));
    let changed = named("body", vec![Token::Ref(2), Token::Ref(5)]);
    assert!(!same_content(&archived, &changed));
    assert!(!same_content(&changed, &archived));
}
