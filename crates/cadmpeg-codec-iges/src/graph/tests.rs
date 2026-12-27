// SPDX-License-Identifier: Apache-2.0

use super::ReferenceOrigin;
use crate::graph::expectation::{ExpectationLabel, ReferenceExpectation};
use std::collections::BTreeMap;
use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions};

use super::{
    build, cyclic_transform_nodes, ParameterResolver, Pointer, ReferenceEdge, ReferenceKind,
    Resolution, MAX_POINTER_SEQUENCE,
};
use crate::loss::IgesLossCode;
use crate::test_support::directory_target;
use crate::test_support::test_cards::{
    card, directory_card, fixed_ascii_with_global, global_card_count, parameter_card,
};
use crate::IgesCodec;

#[test]
fn parameter_pointers_enforce_the_seven_digit_sequence_limit() {
    let maximum = u32::try_from(MAX_POINTER_SEQUENCE).unwrap();
    let directory = [directory_target(maximum, 116)];
    let resolver = ParameterResolver::new(&directory);

    assert_eq!(
        resolver.resolve(
            1,
            0,
            i64::from(maximum),
            ReferenceExpectation::Named(ExpectationLabel::ExistingDirectoryEntry),
            |_| true
        ),
        Some(maximum)
    );
    assert_eq!(
        resolver.resolve(
            1,
            1,
            i64::from(maximum) + 1,
            ReferenceExpectation::Named(ExpectationLabel::ExistingDirectoryEntry),
            |_| true
        ),
        None
    );
    assert_eq!(
        resolver.resolve(
            2,
            0,
            Pointer::Negated(-i64::from(maximum)),
            ReferenceExpectation::Named(ExpectationLabel::ExistingDirectoryEntry),
            |_| true
        ),
        Some(maximum)
    );
    assert_eq!(
        resolver.resolve(
            2,
            1,
            Pointer::Negated(-i64::from(maximum) - 1),
            ReferenceExpectation::Named(ExpectationLabel::ExistingDirectoryEntry),
            |_| true
        ),
        None
    );

    let mut graph = BTreeMap::new();
    resolver.append_to(&mut graph);
    assert_eq!(
        graph[&1]
            .iter()
            .map(|edge| edge.resolution)
            .collect::<Vec<_>>(),
        vec![Resolution::Resolved(maximum), Resolution::OutOfRange]
    );
    assert_eq!(
        graph[&2]
            .iter()
            .map(|edge| edge.resolution)
            .collect::<Vec<_>>(),
        vec![Resolution::Resolved(maximum), Resolution::OutOfRange]
    );
}

#[test]
fn directory_pointers_enforce_the_seven_digit_sequence_limit() {
    let maximum = u32::try_from(MAX_POINTER_SEQUENCE).unwrap();
    let mut source = directory_target(1, 116);
    source.transform = i64::from(maximum);
    let graph = build(&[source, directory_target(maximum, 124)]);
    let edge = graph[&1]
        .iter()
        .find(|edge| edge.origin == ReferenceOrigin::Directory(ReferenceKind::Transform))
        .unwrap();
    assert_eq!(edge.resolution, Resolution::Resolved(maximum));

    let mut source = directory_target(1, 116);
    source.transform = i64::from(maximum) + 1;
    let graph = build(&[source]);
    let edge = graph[&1]
        .iter()
        .find(|edge| edge.origin == ReferenceOrigin::Directory(ReferenceKind::Transform))
        .unwrap();
    assert_eq!(edge.resolution, Resolution::OutOfRange);
    assert!(edge.resolution.target_sequence().is_none());
}

#[test]
fn transform_cycle_detection_does_not_rewalk_a_long_acyclic_prefix() {
    let chain_length = 100_000_u32;
    let edges = (1..=chain_length)
        .map(|source| {
            let target = source + 1;
            (
                source,
                vec![ReferenceEdge {
                    origin: ReferenceOrigin::Directory(ReferenceKind::Transform),
                    raw_pointer: i64::from(target),
                    resolution: Resolution::Resolved(target),
                    expected: ReferenceExpectation::Type {
                        entity_type: 124,
                        forms: vec![],
                    },
                }],
            )
        })
        .collect::<BTreeMap<_, _>>();

    assert!(cyclic_transform_nodes(&edges).is_empty());
}

#[test]
fn inspect_preserves_transform_cycles_as_named_reference_states() {
    let global = b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,32,38,6,308,15,0H,1.0,2,2HMM,1,1.0,15H20260714.000000,0.001,1000.0,6Hauthor,3Horg,11,0,0H,0H;";
    let mut bytes = fixed_ascii_with_global(global);
    bytes.truncate(bytes.len() - 81);
    bytes.extend(directory_card(
        ["124", "1", "0", "0", "0", "0", "3", "0", "00000000"],
        1,
    ));
    bytes.extend(directory_card(
        ["124", "0", "0", "1", "0", "", "", "XFORM", "1"],
        2,
    ));
    bytes.extend(directory_card(
        ["124", "2", "0", "0", "0", "0", "1", "0", "00000000"],
        3,
    ));
    bytes.extend(directory_card(
        ["124", "0", "0", "1", "0", "", "", "XFORM", "2"],
        4,
    ));
    let matrix = b"124,1.,0.,0.,0.,1.,0.,0.,0.,1.,0.,0.,0.;";
    bytes.extend(parameter_card(matrix, 1, 1));
    bytes.extend(parameter_card(matrix, 3, 2));
    let global_cards = global_card_count(global);
    bytes.extend(card(
        format!("S0000001G{global_cards:07}D0000004P0000002").as_bytes(),
        b'T',
        1,
    ));

    let summary = IgesCodec
        .inspect(
            &mut Cursor::new(bytes.as_slice()),
            &cadmpeg_core::decode::InspectOptions::default(),
        )
        .unwrap();

    assert!(summary.notes.contains(&"references.cyclic=2".into()));

    let decoded = IgesCodec
        .decode(
            &mut Cursor::new(bytes.as_slice()),
            &DecodeOptions::default(),
        )
        .unwrap();
    let cycle_losses = decoded
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == IgesLossCode::PointerUnresolved.kind())
        .collect::<Vec<_>>();
    assert_eq!(cycle_losses.len(), 2);
    assert_eq!(
        cycle_losses
            .iter()
            .map(|loss| loss.message.as_str())
            .collect::<Vec<_>>(),
        [
            "IGES Directory Entry D1 Transform pointer 3 has cyclic resolution; expected type-124",
            "IGES Directory Entry D3 Transform pointer 1 has cyclic resolution; expected type-124",
        ],
    );
}

#[test]
fn zero_pointer_absence_creates_no_reference_edge() {
    let directory = [directory_target(1, 116)];
    let mut graph = build(&directory);
    assert!(graph[&1].is_empty());
    let resolver = ParameterResolver::new(&directory);
    let expectation = ReferenceExpectation::Named(ExpectationLabel::ExistingDirectoryEntry);
    assert_eq!(
        resolver.resolve(1, 1, 0, expectation.clone(), |_| panic!("absent target")),
        None
    );
    assert_eq!(
        resolver.resolve(1, 2, Pointer::Negated(0), expectation, |_| panic!(
            "absent target"
        )),
        None
    );
    resolver.append_to(&mut graph);
    assert!(graph[&1].is_empty());
    assert!(super::summary_notes(&graph).is_empty());
}

#[test]
fn reference_target_id_streams_once_with_native_retained_limit() {
    use cadmpeg_test_support::native_serialization::assert_native_limit;
    use serde::Serialize;

    #[derive(Serialize)]
    struct Row<'a> {
        id: &'static str,
        edge: &'a super::ReferenceEdge,
    }

    let edge = super::ReferenceEdge {
        origin: super::ReferenceOrigin::Directory(super::ReferenceKind::Transform),
        raw_pointer: 1,
        resolution: super::Resolution::Resolved(1),
        expected: ReferenceExpectation::Named(ExpectationLabel::Type124Transformation),
    };
    let record = Row {
        id: "iges:reference:edge#1",
        edge: &edge,
    };
    assert_native_limit(
        &record,
        cadmpeg_core::json!({
            "id": "iges:reference:edge#1",
            "edge": {
                "kind": "transform", "raw_pointer": 1,
                "target": "iges:entity:directory#1", "resolution": "resolved",
                "expected": "type-124-transformation"
            }
        }),
    );
}

#[test]
fn graph_build_parallel_matches_serial() {
    let mut directory = Vec::with_capacity(600);
    for i in 0..600_u32 {
        let seq = i * 2 + 1;
        let mut entry = if i % 10 == 0 {
            directory_target(seq, 124)
        } else {
            directory_target(seq, 116)
        };
        entry.transform = match i % 7 {
            0 => i64::from(((i / 10) * 10) * 2 + 1),
            1 if i >= 10 => i64::from((i - 1) * 2 + 1),
            2 => 2,
            3 => 9_999_999,
            4 => 10_000_001,
            _ => 0,
        };
        directory.push(entry);
    }
    directory[0].transform = 21;
    directory[10].transform = 1;

    let parallel_graph = build(&directory);
    let serial_index = crate::directory::seq_index(directory.iter());
    let mut serial_graph = BTreeMap::new();
    for entry in &directory {
        serial_graph.insert(
            entry.sequence,
            super::build_entry_edges(entry, &serial_index),
        );
    }
    for source in cyclic_transform_nodes(&serial_graph) {
        if let Some(edge) = serial_graph.get_mut(&source).and_then(|edges| {
            edges
                .iter_mut()
                .find(|edge| edge.origin == ReferenceOrigin::Directory(ReferenceKind::Transform))
        }) {
            if let Resolution::Resolved(seq) = edge.resolution {
                edge.resolution = Resolution::Cyclic(seq);
            }
        }
    }
    assert_eq!(parallel_graph, serial_graph);
    assert!(parallel_graph[&1]
        .iter()
        .any(|edge| matches!(edge.resolution, Resolution::Cyclic(21))));
    assert!(parallel_graph[&21]
        .iter()
        .any(|edge| matches!(edge.resolution, Resolution::Cyclic(1))));
}

#[test]
fn a_target_of_a_wrong_form_is_reported_with_the_forms_the_field_accepts() {
    let mut source = directory_target(1, 116);
    source.line_font = Some(-3);
    source.color = Some(-5);
    let mut color = directory_target(5, 314);
    color.form = 1;
    let graph = build(&[source, directory_target(3, 304), color]);

    let edges = graph[&1]
        .iter()
        .map(|edge| (edge.resolution, edge.expected.to_string()))
        .collect::<Vec<_>>();
    assert_eq!(
        edges,
        [
            (Resolution::WrongType(3), "type-304-form-1-or-2".to_owned()),
            (Resolution::WrongType(5), "type-314-form-0".to_owned()),
        ]
    );
}
