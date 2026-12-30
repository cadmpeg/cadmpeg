// SPDX-License-Identifier: Apache-2.0
use super::*;
use crate::feature::node::{Node, NodeKind};
use crate::feature::operation::{operands::FilletSet, Operation};
use crate::feature::result::FeatureResult;
use cadmpeg_asm::test_support::sab::record;

mod native;

pub(super) fn line_edge_records() -> Vec<Record> {
    vec![
        record(
            1,
            "edge",
            vec![
                Token::Ref(-1),
                Token::Long(-1),
                Token::Ref(-1),
                Token::Ref(2),
                Token::Double(1.0),
                Token::Ref(3),
                Token::Double(5.0),
                Token::Ref(-1),
                Token::Ref(6),
                Token::False,
            ],
        ),
        record(
            2,
            "vertex",
            vec![
                Token::Ref(-1),
                Token::Long(-1),
                Token::Ref(-1),
                Token::Ref(1),
                Token::Long(0),
                Token::Ref(4),
            ],
        ),
        record(
            3,
            "vertex",
            vec![
                Token::Ref(-1),
                Token::Long(-1),
                Token::Ref(-1),
                Token::Ref(1),
                Token::Long(1),
                Token::Ref(5),
            ],
        ),
        record(
            4,
            "point",
            vec![
                Token::Ref(-1),
                Token::Long(-1),
                Token::Ref(-1),
                Token::Position([3.0, 0.0, 0.0]),
            ],
        ),
        record(
            5,
            "point",
            vec![
                Token::Ref(-1),
                Token::Long(-1),
                Token::Ref(-1),
                Token::Position([11.0, 0.0, 0.0]),
            ],
        ),
        record(
            6,
            "straight",
            vec![
                Token::Ref(-1),
                Token::Long(-1),
                Token::Ref(-1),
                Token::Position([1.0, 0.0, 0.0]),
                Token::Vector3([2.0, 0.0, 0.0]),
            ],
        ),
    ]
}

fn attribute(index: usize, owner: i64, family: &str, suffix: &[i64]) -> Record {
    let mut tokens = vec![
        Token::Ref(-1),
        Token::Long(-1),
        Token::Ref(-1),
        Token::Ref(-1),
        Token::Ref(owner),
        Token::Str(family.into()),
        Token::Long(1),
        Token::Long(44),
    ];
    tokens.extend(suffix.iter().copied().map(Token::Long));
    Record {
        index,
        name: "ATTRIB_CUSTOM-attrib".into(),
        tokens: tokens.into(),
        offset: 0,
        len: 0,
    }
}

fn records() -> Vec<Record> {
    vec![
        Record {
            index: 140,
            name: "edge".into(),
            tokens: vec![Token::Ref(133)].into(),
            offset: 0,
            len: 0,
        },
        attribute(133, 140, "INV_NMX_MATCHED_ATTRIB", &[1, 150, -1, 7, 0]),
        attribute(
            192,
            140,
            "INV_NMX_SWEEPGENERATED_TAG",
            &[1, 115, -1, 3, 0, 18, 0, 0, 0, 0, 0, 0, 0],
        ),
    ]
}

const NAMED_EDGE: historical::EdgeKey = historical::EdgeKey {
    item: 95,
    source: 150,
};

fn edge_names(
    records: &[Record],
    selectors: &[Selector],
    schema: u32,
) -> (HashMap<historical::EdgeKey, Option<EdgeName>>, usize, usize) {
    let by_index = records_by_index(records);
    let matches = MatchedOwners::of(records, schema, 0, |owner| {
        by_index.get(&owner).is_some_and(|record| is_edge(record))
    });
    names(records, &matches, selectors, schema).expect("valid edge names")
}

#[test]
fn a_selector_without_a_match_takes_no_edge_of_another_item_with_its_source_index() {
    let mut records = line_edge_records();
    records.extend([
        attribute(133, 1, "INV_NMX_MATCHED_ATTRIB", &[1, 150, -1, 7, 0]),
        attribute(
            192,
            1,
            "INV_NMX_SWEEPGENERATED_TAG",
            &[1, 115, -1, 3, 0, 18, 0, 0, 0, 0, 0, 0, 0],
        ),
    ]);
    let joined = Selector {
        edge: NAMED_EDGE,
        generator: 115,
        key: 7,
    };
    let unmatched = Selector {
        edge: historical::EdgeKey {
            item: 96,
            ..NAMED_EDGE
        },
        key: 8,
        ..joined.clone()
    };
    let selectors = [joined, unmatched];
    let by_index = records_by_index(&records);
    let matches = MatchedOwners::of(&records, 44, 0, |owner| {
        by_index.get(&owner).is_some_and(|record| is_edge(record))
    });
    let subtypes = SubtypeTable::from_records(&records);
    let (names, _, _) = names(&records, &matches, &selectors, 44).expect("valid edge names");
    assert_eq!(names.keys().collect::<Vec<_>>(), [&NAMED_EDGE]);
    let sampled = geometry::selected(
        &crate::native::test_ctx(),
        &by_index,
        &matches,
        &subtypes,
        &selectors,
        &names,
    )
    .expect("no resource refusal");
    assert_eq!(sampled.keys().collect::<Vec<_>>(), [&NAMED_EDGE]);
}

#[test]
fn matched_source_and_key_select_an_archived_generated_edge() {
    let (names, _, _) = edge_names(
        &records(),
        &[Selector {
            edge: NAMED_EDGE,
            generator: 115,
            key: 7,
        }],
        44,
    );
    assert_eq!(
        names.get(&NAMED_EDGE),
        Some(&Some(EdgeName {
            generator: 115,
            family: "INV_NMX_SWEEPGENERATED_TAG".into(),
            associative_id: 3,
            role: 18
        }))
    );
}

fn selector_bytes() -> Vec<u8> {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&0_u32.to_le_bytes());
    bytes.extend_from_slice(&1_u16.to_le_bytes());
    for value in [0_u32, 0, 0, 0x8000_0003, 150, u32::MAX] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes.extend_from_slice(&[1, 5]);
    for value in [0x8000_000a_u32, 2, 0, 2] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    for value in [8_u16, 0x3000] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes.extend_from_slice(&1_u32.to_le_bytes());
    for value in [8_u16, 0] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes.extend_from_slice(&115_u32.to_le_bytes());
    for value in [8_u16, 0x3000] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes.extend_from_slice(&0_u32.to_le_bytes());
    bytes.push(0);
    for value in [0x8000_0060_u32, 0x8000_0004, 7] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes
}

fn feature_with_generated_group() -> (Vec<Node>, Operations) {
    let node = |ordinal: u64, key: &str| Node {
        id: cadmpeg_ir::design::ids::FeatureId::mint(format!("inventor:design:feature#{key}"))
            .expect("id"),
        record: format!("inventor:pmdc:feature#{key}"),
        ordinal,
        name: None,
        suppressed: None,
        placed: false,
        below_end: false,
        flat_pattern: false,
        holder: crate::feature::history::WorkGeometryHolder::User,
        inputs: Vec::new(),
        shown: None,
        kind: NodeKind::Feature("InventorFeature".into()),
    };
    let producer = node(0, "test-1");
    let consumer = node(1, "test-2");
    let operation = Operation::Fillet {
        sets: vec![FilletSet {
            stations: Vec::new(),
            edges: EdgeRead::Generated {
                edges: vec![GeneratedEdge {
                    feature: producer.id.clone(),
                    local_id: NonBlankString::new("named-edge").expect("edge"),
                }],
                native: "native-collection".into(),
            },
            radius: cadmpeg_ir::scalar::PositiveLength::new(1.0).expect("radius"),
        }],
    };
    let operations = Operations::from([(consumer.record.clone(), operation)]);
    (vec![producer, consumer], operations)
}

fn result_of(node: &Node, body: &str, native: &str) -> FeatureResult {
    FeatureResult {
        output_of: node.id.clone(),
        bodies: vec![NonBlankString::new(body).expect("body")],
        edges: Vec::new(),
        native_ref: native.to_owned(),
    }
}

#[test]
fn generated_operands_require_a_producer_dependency() {
    let (nodes, mut operations) = feature_with_generated_group();
    let mut results = Vec::new();
    bind_generated(&nodes, &mut operations, &mut results);
    let Some(Operation::Fillet { sets }) = operations.get(&nodes[1].record) else {
        panic!("fillet")
    };
    assert!(
        matches!(&sets[0].edges, EdgeRead::Generated { edges, .. } if edges.len() == 1 && edges[0].feature == nodes[0].id)
    );
    assert!(results.is_empty());
}

#[test]
fn adding_named_edges_keeps_existing_result_members_and_source_reference() {
    let (nodes, mut operations) = feature_with_generated_group();
    let mut results = vec![result_of(&nodes[0], "body", "source-result")];
    bind_generated(&nodes, &mut operations, &mut results);
    bind_generated(&nodes, &mut operations, &mut results);
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].bodies[0].as_str(), "body");
    assert_eq!(results[0].edges.len(), 1);
    assert_eq!(results[0].native_ref, "source-result");
}

#[test]
fn absent_or_later_producers_keep_the_native_group() {
    let producer = cadmpeg_ir::design::ids::FeatureId::compose(
        &cadmpeg_ir::identity_namespace!("inventor", "design", "feature"),
        cadmpeg_ir::ids::IdentityKey::try_new("test-1").expect("valid edge selection fixture"),
    );
    for producers in [
        HashMap::new(),
        HashMap::from([(producer.as_str().to_owned(), 2)]),
    ] {
        let mut selection = EdgeRead::Generated {
            edges: vec![GeneratedEdge {
                feature: producer.clone(),
                local_id: NonBlankString::new("named-edge").expect("valid edge selection fixture"),
            }],
            native: "native-collection".into(),
        };
        retain_producers(&mut selection, 1, &producers);
        assert_eq!(selection, EdgeRead::Native("native-collection".into()));
    }
}

#[test]
fn generated_sources_count_face_and_edge_revisions_without_selector_names() {
    let entity = |index, name: &str| Record {
        index,
        name: name.into(),
        tokens: Vec::new().into(),
        offset: 0,
        len: 0,
    };
    let records = vec![
        entity(0, "face"),
        entity(1, "edge"),
        attribute(2, 0, "INV_NMX_FLANGE_TAG", &[1, 61, -1, 7]),
        attribute(3, 1, "INV_NMX_BEND_TAG", &[1, 61, -1, 9]),
        attribute(4, 1, "INV_NMX_MATCHED_ATTRIB", &[1, 62, -1, 9, 0]),
        attribute(5, 0, "other", &[1, 63, -1, 9]),
    ];
    let (sources, complete) = generated_sources(&records, 44);
    assert!(complete);
    assert_eq!(
        sources.get(&61),
        Some(&SourceNames {
            face_revisions: 1,
            edge_revisions: 1
        })
    );
    assert!(!sources.contains_key(&62));
    assert!(!sources.contains_key(&63));
}

#[test]
fn unknown_generated_name_forms_prevent_an_absence_proof() {
    let mut record = attribute(0, -1, "INV_NMX_FLANGE_TAG", &[1, 61, -1, 7]);
    let (_, complete) = generated_sources(std::slice::from_ref(&record), 44);
    assert!(complete);
    let unknown = attribute(0, -1, "INV_NMX_UNKNOWN", &[1, 61, -1, 7]);
    let (_, complete) = generated_sources(&[unknown], 44);
    assert!(!complete);
    record.tokens = vec![
        Token::Ref(-1),
        Token::Long(-1),
        Token::Ref(-1),
        Token::Ref(-1),
        Token::Ref(-1),
        Token::Str("INV_NMX_FLANGE_TAG".into()),
        Token::Long(99),
    ]
    .into();
    let (_, complete) = generated_sources(&[record], 44);
    assert!(!complete);
}

fn source_keys(records: &[Record]) -> (Vec<u32>, bool) {
    let (sources, complete) = generated_sources(records, 44);
    let mut keys = sources.into_keys().collect::<Vec<_>>();
    keys.sort_unstable();
    (keys, complete)
}

#[test]
fn malformed_pair_vectors_prevent_an_absence_proof() {
    let valid = attribute(0, -1, "INV_NMX_GEN_TAG", &[2, 61, -1, 62, -1]);
    assert_eq!(
        source_keys(std::slice::from_ref(&valid)),
        (vec![61, 62], true)
    );
    for suffix in [
        &[0, 71, -1][..],
        &[-1, 71, -1],
        &[2, 71, -1, 72],
        &[i64::MAX, 71, -1],
        &[2, 71, -1, -72, -1],
        &[2, 71, -1, i64::from(u32::MAX) + 1, -1],
    ] {
        let malformed = attribute(1, -1, "INV_NMX_GEN_TAG", suffix);
        assert_eq!(
            source_keys(&[valid.clone(), malformed]),
            (vec![61, 62], false),
            "{suffix:?}"
        );
    }
    for position in [11, 12] {
        let mut malformed = attribute(1, -1, "INV_NMX_GEN_TAG", &[2, 71, -1, 72, -1]);
        let mut tokens = malformed.tokens.to_vec();
        tokens[position] = Token::Str("72".into());
        malformed.tokens = tokens.into();
        assert_eq!(
            source_keys(&[valid.clone(), malformed]),
            (vec![61, 62], false),
            "{position}"
        );
    }
}

fn legacy_attribute(index: usize, owner: i64, class: &str, schema: i64, suffix: &[i64]) -> Record {
    let mut tokens = vec![
        Token::Ref(-1),
        Token::Long(-1),
        Token::Ref(-1),
        Token::Ref(-1),
        Token::Ref(owner),
        Token::Long(schema),
    ];
    tokens.extend(suffix.iter().copied().map(Token::Long));
    Record {
        index,
        name: format!("{class}-NamingMatching-attrib"),
        tokens: tokens.into(),
        offset: 0,
        len: 0,
    }
}

fn legacy_records(schema: i64) -> Vec<Record> {
    vec![
        Record {
            index: 140,
            name: "edge".into(),
            tokens: vec![Token::Ref(133)].into(),
            offset: 0,
            len: 0,
        },
        legacy_attribute(133, 140, "NMx_Matched_Entity", schema, &[1, 150, -1, 7, 0]),
        legacy_attribute(
            192,
            140,
            "NMx_Sweep_Generated_Brep_tag-NMx_Brep_Name_tag-NMx_Brep_tag",
            schema,
            &[1, 115, -1, 3, 0, 18, 0, 0, 0, 0, 0, 0, 0],
        ),
    ]
}

const LEGACY_SELECTOR: Selector = Selector {
    edge: NAMED_EDGE,
    generator: 115,
    key: 7,
};

#[test]
fn legacy_carriers_join_a_selector_to_the_same_name_as_a_schema_44_carrier() {
    for schema in [38, 40, 41, 42] {
        assert!(legacy_schema(schema));
        let (names, _, _) = edge_names(
            &legacy_records(i64::from(schema)),
            &[LEGACY_SELECTOR],
            schema,
        );
        assert_eq!(
            names.get(&NAMED_EDGE),
            Some(&Some(EdgeName {
                generator: 115,
                family: "NMx_Sweep_Generated_Brep_tag".into(),
                associative_id: 3,
                role: 18
            }))
        );
    }
    for schema in [43, 44, 45] {
        assert!(!legacy_schema(schema));
    }
}

#[test]
fn sweep_names_outside_the_verified_tail_are_admitted_with_the_assumption_flag() {
    let sweep = "NMx_Sweep_Generated_Brep_tag-NMx_Brep_Name_tag-NMx_Brep_tag";
    let verified = legacy_attribute(
        192,
        140,
        sweep,
        38,
        &[1, 115, -1, 3, 0, 18, 0, 0, 0, 0, 0, 0, 0],
    );
    let (owner, name, assumed) = generated(&verified, 38).expect("verified sweep tail");
    assert_eq!((owner, name.role), (140, 18));
    assert!(!assumed);
    for suffix in [
        &[1, 115, -1, 3, 0, 4106, 0, 0, 0, 0, 0, 0, 0][..],
        &[1, 115, -1, 3, 0, 18, 0, 0, 0, 0, 0, 0][..],
        &[1, 115, -1, 3, 0, 18, 0, 0, 0, 1, 0, 0, 0][..],
        &[1, 115, -1, 3, 0, 18, 0, 0, 0, 0, 0, 0, 0, 0][..],
    ] {
        let record = legacy_attribute(192, 140, sweep, 38, suffix);
        let (_, name, assumed) = generated(&record, 38).expect("admitted sweep name");
        assert!(assumed, "{suffix:?}");
        assert_eq!(name.associative_id, 3);
        let record = attribute(192, 140, "INV_NMX_SWEEPGENERATED_TAG", suffix);
        let (_, name, assumed) = generated(&record, 44).expect("admitted sweep name");
        assert!(assumed, "{suffix:?}");
        assert_eq!(name.associative_id, 3);
    }
    let record = legacy_attribute(
        192,
        140,
        sweep,
        38,
        &[1, 115, -1, 3, 0, 2, 0, 0, 0, 0, 0, 0, 0],
    );
    assert!(generated(&record, 38).is_none());
    let record = attribute(
        192,
        140,
        "INV_NMX_SWEEPGENERATED_TAG",
        &[1, 115, -1, 3, 0, 2, 0, 0, 0, 0, 0, 0, 0],
    );
    assert!(generated(&record, 44).is_none());
}

#[test]
fn legacy_selectors_need_the_matching_key_generator_and_edge_owner() {
    let records = legacy_records(38);
    for selector in [
        Selector {
            edge: historical::EdgeKey {
                source: 151,
                ..NAMED_EDGE
            },
            ..LEGACY_SELECTOR
        },
        Selector {
            key: 8,
            ..LEGACY_SELECTOR
        },
        Selector {
            generator: 116,
            ..LEGACY_SELECTOR
        },
    ] {
        assert!(edge_names(&records, &[selector], 38).0.is_empty());
    }
    let mut face_owner = legacy_records(38);
    face_owner[0].name = "face".into();
    assert!(edge_names(&face_owner, &[LEGACY_SELECTOR], 38).0.is_empty());
    assert!(edge_names(&records, &[LEGACY_SELECTOR], 44).0.is_empty());
    let mut conflicting = legacy_records(38);
    conflicting.push(legacy_attribute(
        200,
        140,
        "NMx_Generated_Brep_tag-NMx_Brep_Name_tag-NMx_Brep_tag",
        38,
        &[1, 115, -1, 8, 0, 2],
    ));
    assert!(edge_names(&conflicting, &[LEGACY_SELECTOR], 38)
        .0
        .is_empty());
}

fn selector_bytes_without_qualifier() -> Vec<u8> {
    let with = selector_bytes();
    let at = with
        .windows(8)
        .position(|window| window == [2, 0, 0, 0, 0, 0, 0, 0])
        .expect("topology and qualifier");
    let mut bytes = with[..14].to_vec();
    bytes.extend_from_slice(&with[18..at + 4]);
    bytes.extend_from_slice(&with[at + 8..]);
    bytes
}

#[test]
fn versions_16_17_and_19_to_21_omit_the_qualifier_word() {
    let expected = Selector {
        edge: NAMED_EDGE,
        generator: 115,
        key: 7,
    };
    let without = selector_bytes_without_qualifier();
    assert_eq!(without.len() + 8, selector_bytes().len());
    for version in [16, 17, 19, 20, 21] {
        assert!(!selector_has_qualifier(version));
        assert_eq!(
            selector(View::over_retained(&without), version).expect("no qualifier"),
            Some(expected.clone())
        );
    }
    assert_eq!(
        selector(View::over_retained(&selector_bytes()), 29).expect("version 29"),
        Some(expected)
    );
    for version in [22, 23, 29, 31] {
        assert!(selector_has_qualifier(version));
    }
    assert!(selector(View::over_retained(&selector_bytes()), 19)
        .map_or(true, |parsed| parsed.is_none()));
    assert!(selector(View::over_retained(&without), 29).map_or(true, |parsed| parsed.is_none()));
}
