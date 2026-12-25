// SPDX-License-Identifier: Apache-2.0
use super::*;
use crate::feature::node::{Node, NodeKind};
use crate::feature::operation::{
    operands::{FilletSet, PlateSide},
    Operation,
};
use crate::feature::result::FeatureResult;
use cadmpeg_asm::test_support::sab::record;

mod native;

/// The content header of a `PmDc` record that carries `source`.
fn header(source: u32) -> Vec<u8> {
    let mut bytes = 0_u32.to_le_bytes().to_vec();
    bytes.extend_from_slice(&1_u16.to_le_bytes());
    for word in [0_u32, 0, 0x8000_0003, source] {
        bytes.extend_from_slice(&word.to_le_bytes());
    }
    bytes
}

/// The edge inventory and its issues for a part whose record 1 is `selector`
/// and whose record 0 has `type_id` and the source index 3. The records at
/// ordinals 3, 7 and 9 are the context, item and body that the selector names.
fn selector_inventory(type_id: [u8; 16], selector: Vec<u8>) -> (EdgeInventory, usize) {
    let mut design = vec![([0; 16], Vec::new()); 10];
    design[0] = (type_id, header(3));
    design[1] = (SELECTOR_TYPE, selector);
    design[3] = (crate::feature::face_selection::CONTEXT_TYPE, header(0));
    design[7] = (crate::feature::EDGE_ITEM_TYPE, header(0));
    design[9] = (crate::feature::face_selection::BODY_TYPE, header(2));
    let envelope = crate::test_support::test_fixtures::primary_envelope_fixture_with_design(
        &crate::test_support::test_fixtures::acis_sphere_kernel_stream(21_800),
        &design,
    );
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, root) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &envelope,
        &arena,
        &cadmpeg_core::decode::DecodePolicy::service(),
    )
    .expect("context");
    let mut container =
        crate::container::InventorContainer::open(&ctx, root).expect("framed envelope");
    let ActiveCarrierState::Selected(carrier) = &mut container.rse.active_carrier else {
        panic!("a selected carrier")
    };
    carrier.schema = 44;
    let mut issues = Vec::new();
    let edges = inventory(&ctx, &container.rse, &mut issues).expect("edge inventory");
    (edges, issues.len())
}

#[test]
fn a_secondary_name_may_be_the_source_of_a_circular_pattern() {
    let selector = crate::test_support::selector::DirectSelector::new().bytes(18);
    let (edges, _) = selector_inventory(
        crate::feature::CIRCULAR_PATTERN_FEATURE_TYPE,
        selector.clone(),
    );
    assert!(!matches!(edges.unavailable, Some(Unavailable::Selectors)));
    let (edges, _) = selector_inventory(crate::feature::BOOLEAN_TYPE, selector);
    assert!(matches!(edges.unavailable, Some(Unavailable::Selectors)));
}

#[test]
fn a_selector_that_does_not_parse_is_recorded() {
    let mut selector = crate::test_support::selector::DirectSelector::new().bytes(18);
    selector.push(0);
    let (_, issues) = selector_inventory(crate::feature::BOOLEAN_TYPE, selector);
    assert_eq!(issues, 1);
}

/// The records of an edge on a straight carrier with its two vertices.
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

#[test]
fn matched_source_and_key_select_an_archived_generated_edge() {
    let (names, _, _) = names(
        &records(),
        &[Selector {
            source: 150,
            generator: 115,
            key: 7,
        }],
        44,
    );
    assert_eq!(
        names.get(&150),
        Some(&Some(EdgeName {
            generator: 115,
            family: "INV_NMX_SWEEPGENERATED_TAG".into(),
            associative_id: 3,
            role: 18
        }))
    );
}

#[test]
fn matching_requires_both_source_and_key_and_the_declared_generator() {
    for selector in [
        Selector {
            source: 151,
            generator: 115,
            key: 7,
        },
        Selector {
            source: 150,
            generator: 115,
            key: 8,
        },
        Selector {
            source: 150,
            generator: 116,
            key: 7,
        },
    ] {
        assert!(names(&records(), &[selector], 44).0.is_empty());
    }
}

#[test]
fn face_and_vertex_matches_do_not_select_edges() {
    let mut records = records();
    records[0].name = "vertex".into();
    assert!(names(
        &records,
        &[Selector {
            source: 150,
            generator: 115,
            key: 7
        }],
        44
    )
    .0
    .is_empty());
}

#[test]
fn conflicting_generated_names_keep_the_selection_native() {
    let mut records = records();
    records.push(attribute(
        200,
        140,
        "INV_NMX_GEN_TAG",
        &[1, 115, -1, 8, 0, 2],
    ));
    assert!(names(
        &records,
        &[Selector {
            source: 150,
            generator: 115,
            key: 7
        }],
        44
    )
    .0
    .is_empty());
}

#[test]
fn generic_generated_names_keep_distinct_edge_roles() {
    for role in [2, 10, 18] {
        let record = attribute(192, 140, "INV_NMX_GEN_TAG", &[1, 115, -1, 3, 0, role]);
        assert_eq!(
            generated(&record, 44).expect("known generated role").1.role,
            role
        );
    }
}

#[test]
fn untyped_records_and_unknown_families_do_not_supply_a_join() {
    let mut record = attribute(192, 140, "INV_NMX_GEN_TAG", &[1, 115, -1, 3, 0, 2]);
    record.name = "untyped".into();
    assert!(generated(&record, 44).is_none());
    assert!(generated(&attribute(192, 140, "other", &[1, 115, -1, 3, 0, 2]), 44).is_none());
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

#[test]
fn selector_names_its_source_index_generator_and_matching_key() {
    let bytes = selector_bytes();
    assert_eq!(
        selector(View::over_retained(&bytes), 29).expect("direct selector fixture"),
        Some(Selector {
            source: 150,
            generator: 115,
            key: 7
        })
    );
}

#[test]
fn truncated_selector_cannot_supply_a_persistent_name() {
    let bytes = selector_bytes();
    assert!(selector(View::over_retained(&bytes[..bytes.len() - 1]), 29).is_err());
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
fn base_flange_result_carries_the_selected_generated_edge() {
    let (nodes, mut operations) = feature_with_generated_group();
    operations.insert(
        nodes[0].record.clone(),
        Operation::Wall {
            profile: crate::feature::maps::ProfileRead::Native("profile".into()),
            thickness: cadmpeg_ir::scalar::PositiveLength::new(3.0).expect("thickness"),
            side: PlateSide::Forward,
        },
    );
    let mut results = vec![result_of(&nodes[0], "plate-body", "plate-collection")];
    bind_generated(&nodes, &mut operations, &mut results);
    let Some(Operation::Fillet { sets }) = operations.get(&nodes[1].record) else {
        panic!("fillet")
    };
    let EdgeRead::Generated { edges, .. } = &sets[0].edges else {
        panic!("generated edges")
    };
    assert_eq!(edges[0].feature, nodes[0].id);
    assert_eq!(results[0].output_of, edges[0].feature);
    assert_eq!(results[0].edges[0], edges[0].local_id);
    assert_eq!(results[0].bodies[0].as_str(), "plate-body");
    assert_eq!(results[0].native_ref, "plate-collection");
}

#[test]
fn history_section_wrapper_retains_the_first_edge_revision_identity() {
    let mut records = records();
    records[0].name = "End-of-ASM-History-Section".into();
    let mut tokens = vec![Token::Ident("edge".into())];
    tokens.extend(records[0].tokens.iter().cloned());
    records[0].tokens = tokens.into();
    assert!(names(
        &records,
        &[Selector {
            source: 150,
            generator: 115,
            key: 7
        }],
        44
    )
    .0
    .get(&150)
    .is_some_and(Option::is_some));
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
fn legacy_names_preserve_every_source_pair_and_require_the_full_family_tail() {
    for (family, tail_len) in [
        ("NMx_Generated_Brep_tag", 3),
        ("NMx_Sweep_Generated_Brep_tag", 10),
        ("NMx_flange_tag", 7),
        ("NMx_blend_tag", 7),
        ("NMx_bend_tag", 8),
        ("NMx_Hole_Brep_tag", 2),
    ] {
        let mut record = Record {
            index: 2,
            name: format!("{family}-NMx_Brep_Name_tag-NMx_Brep_tag-NamingMatching-attrib"),
            tokens: vec![
                Token::Ref(-1),
                Token::Long(-1),
                Token::Ref(-1),
                Token::Ref(-1),
                Token::Ref(0),
                Token::Long(38),
                Token::Long(2),
                Token::Long(61),
                Token::Long(7),
                Token::Long(63),
                Token::Long(-1),
            ]
            .into(),
            offset: 0,
            len: 0,
        };
        let mut tokens = record.tokens.to_vec();
        tokens.extend(std::iter::repeat_n(Token::Long(0), tail_len));
        record.tokens = tokens.clone().into();
        assert_eq!(
            source_names(&record, 38).map(|(owner, _, sources)| (owner, sources)),
            Some((0, HashSet::from([61, 63])))
        );
        tokens.pop();
        record.tokens = tokens.into();
        assert!(source_names(&record, 38).is_none());
    }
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
fn feature_dependency_attributes_do_not_prevent_an_absence_proof() {
    let records = [
        attribute(0, -1, "INV_NMX_FLANGE_TAG", &[1, 61, -1, 7]),
        attribute(1, -1, "INV_NMX_FEATURE_DEPENDENCY_ATTRIB", &[1, 1658]),
    ];
    assert_eq!(source_keys(&records), (vec![61], true));
}

#[test]
fn schema_44_names_keep_every_source_of_the_stated_count() {
    for (suffix, expected) in [
        (&[1, 1181, 66, 5][..], &[1181][..]),
        (&[2, 1277, 66, 1179, -1, 5, 0, 18], &[1179, 1277]),
        (
            &[3, 1277, 36, 1202, 15, 1179, -1, 11, 0, 20],
            &[1179, 1202, 1277],
        ),
    ] {
        let record = attribute(0, -1, "INV_NMX_SWEEPGENERATED_TAG", suffix);
        assert_eq!(source_keys(&[record]), (expected.to_vec(), true));
    }
}

#[test]
fn schema_44_feature_and_split_tags_supply_source_pairs() {
    for family in [
        "INV_NMX_FEATURE_TAG",
        "INV_NMX_SPLIT_VERTEX_TAG",
        "INV_NMX_SPLIT_EDGE_TAG",
        "INV_NMX_SPLIT_FACE_TAG",
    ] {
        let record = attribute(0, -1, family, &[2, 1181, -1, 1202, 15, 7]);
        assert_eq!(source_keys(&[record]), (vec![1181, 1202], true), "{family}");
    }
}

#[test]
fn a_tail_after_the_source_pairs_can_hold_other_values() {
    let mut record = attribute(0, -1, "INV_NMX_SPLIT_FACE_TAG", &[2, 61, -1, 62, -1]);
    let mut tokens = record.tokens.to_vec();
    tokens.push(Token::Str("tail".into()));
    record.tokens = tokens.into();
    assert_eq!(source_keys(&[record]), (vec![61, 62], true));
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
    // Index 8 is the count; index 11 is the second source, index 12 its name value.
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

#[test]
fn duplicate_qualifiers_need_a_separate_generated_name_on_the_same_owner() {
    let face = Record {
        index: 0,
        name: "face".into(),
        tokens: Vec::new().into(),
        offset: 0,
        len: 0,
    };
    let generated = attribute(1, 0, "INV_NMX_GEN_TAG", &[1, 61, -1, 7, 0, 2]);
    let duplicate = attribute(2, 0, "INV_NMX_DUP", &[31, 37, 41, 43]);
    let (sources, complete) = generated_sources(&[face.clone(), generated, duplicate.clone()], 44);
    assert!(complete);
    assert_eq!(
        sources.get(&61),
        Some(&SourceNames {
            face_revisions: 1,
            edge_revisions: 0
        })
    );
    assert!(!sources.contains_key(&31));
    let (_, complete) = generated_sources(&[face, duplicate], 44);
    assert!(!complete);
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
    source: 150,
    generator: 115,
    key: 7,
};

#[test]
fn legacy_carriers_join_a_selector_to_the_same_name_as_a_schema_44_carrier() {
    for schema in [38, 40, 41, 42] {
        assert!(legacy_schema(schema));
        let (names, _, _) = names(
            &legacy_records(i64::from(schema)),
            &[LEGACY_SELECTOR],
            schema,
        );
        assert_eq!(
            names.get(&150),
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
fn legacy_generic_names_keep_distinct_edge_roles() {
    for role in [2, 10, 18] {
        let record = legacy_attribute(
            192,
            140,
            "NMx_Generated_Brep_tag-NMx_Brep_Name_tag-NMx_Brep_tag",
            38,
            &[1, 115, -1, 3, 0, role],
        );
        let (owner, name, tail_assumed) = generated(&record, 38).expect("generic role");
        assert!(!tail_assumed);
        assert_eq!(
            (owner, name.role, name.family.as_str()),
            (140, role, "NMx_Generated_Brep_tag")
        );
    }
    let bad_role = legacy_attribute(
        192,
        140,
        "NMx_Generated_Brep_tag-NMx_Brep_Name_tag-NMx_Brep_tag",
        38,
        &[1, 115, -1, 3, 0, 3],
    );
    assert!(generated(&bad_role, 38).is_none());
}

#[test]
fn legacy_names_with_several_sources_or_other_tails_do_not_name_one_generator() {
    let sweep = "NMx_Sweep_Generated_Brep_tag-NMx_Brep_Name_tag-NMx_Brep_tag";
    let generic = "NMx_Generated_Brep_tag-NMx_Brep_Name_tag-NMx_Brep_tag";
    let cases: [(&str, &[i64]); 5] = [
        // Two source pairs.
        (generic, &[2, 508, 2, 115, -1, 3, 0, 2]),
        // The only pair has another name value.
        (generic, &[1, 115, 2, 3, 0, 2]),
        // A negative associative identifier.
        (generic, &[1, 115, -1, -3, 0, 2]),
        // The zero word is not zero.
        (generic, &[1, 115, -1, 3, 1, 2]),
        // A sweep with the generic-only role.
        (sweep, &[1, 115, -1, 3, 0, 2, 0, 0, 0, 0, 0, 0, 0]),
    ];
    for (class, suffix) in cases {
        let record = legacy_attribute(192, 140, class, 38, suffix);
        assert!(generated(&record, 38).is_none(), "{suffix:?}");
    }
    // The stored schema equals the carrier schema.
    let record = legacy_attribute(192, 140, generic, 40, &[1, 115, -1, 3, 0, 2]);
    assert!(generated(&record, 38).is_none());
    assert!(generated(&record, 40).is_some());
    // Other classes of the family carry no edge name.
    let flange = legacy_attribute(
        192,
        140,
        "NMx_flange_tag-NMx_Brep_Name_tag-NMx_Brep_tag",
        38,
        &[1, 115, -1, 3, 0, 2],
    );
    assert!(generated(&flange, 38).is_none());
}

#[test]
fn sweep_names_outside_the_verified_tail_are_admitted_with_the_assumption_flag() {
    let sweep = "NMx_Sweep_Generated_Brep_tag-NMx_Brep_Name_tag-NMx_Brep_tag";
    // The verified form: role 10 or 18 with seven zero trailing integers.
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
    // A far-cap role and tails of another length or content are admitted and
    // flagged, in the class-chain and the custom form alike.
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
    // A role outside 10, 18, and 4106 is still refused.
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
fn legacy_matching_requires_the_pinned_fields_and_the_carrier_schema() {
    let matched_with = |schema: i64, suffix: &[i64]| {
        matched_qualified(
            &legacy_attribute(133, 140, "NMx_Matched_Entity", schema, suffix),
            38,
        )
    };
    assert_eq!(
        matched_with(38, &[1, 150, -1, 7, 0]),
        Some((150, 7, 140, 0))
    );
    // The qualifier is read and returned, not filtered.
    assert_eq!(
        matched_with(38, &[1, 150, -1, 7, 1]),
        Some((150, 7, 140, 1))
    );
    assert!(matched_with(40, &[1, 150, -1, 7, 0]).is_none());
    assert!(matched_with(38, &[2, 150, -1, 7, 0]).is_none());
    assert!(matched_with(38, &[1, 150, 0, 7, 0]).is_none());
    assert!(matched_with(38, &[1, 150, -1, 7]).is_none());
    assert!(matched_with(38, &[1, -2, -1, 7, 0]).is_none());
    let other_class = legacy_attribute(133, 140, "NMx_Dup_Attrib", 38, &[1, 150, -1, 7, 0]);
    assert!(matched_qualified(&other_class, 38).is_none());
    let negative_owner = legacy_attribute(133, -1, "NMx_Matched_Entity", 38, &[1, 150, -1, 7, 0]);
    assert!(matched_qualified(&negative_owner, 38).is_none());
    // Each form belongs to its own carrier schemas.
    let custom_form = attribute(133, 140, "INV_NMX_MATCHED_ATTRIB", &[1, 150, -1, 7, 0]);
    assert!(matched_qualified(&custom_form, 44).is_some());
    assert!(matched_qualified(&custom_form, 38).is_none());
    assert!(matched_qualified(
        &legacy_attribute(133, 140, "NMx_Matched_Entity", 44, &[1, 150, -1, 7, 0]),
        44
    )
    .is_none());
}

#[test]
fn legacy_history_snapshots_join_like_active_records() {
    let mut records = legacy_records(38);
    for record in &mut records[1..] {
        let family = record.name.split('-').next().expect("class").to_owned();
        record.name = "End-of-ASM-History-Section".into();
        let mut tokens = vec![Token::SubIdent(family.into())];
        tokens.extend(record.tokens.iter().cloned());
        record.tokens = tokens.into();
    }
    assert!(names(&records, &[LEGACY_SELECTOR], 38)
        .0
        .get(&150)
        .is_some_and(Option::is_some));
}

#[test]
fn legacy_selectors_need_the_matching_key_generator_and_edge_owner() {
    let records = legacy_records(38);
    for selector in [
        Selector {
            source: 151,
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
        assert!(names(&records, &[selector], 38).0.is_empty());
    }
    let mut face_owner = legacy_records(38);
    face_owner[0].name = "face".into();
    assert!(names(&face_owner, &[LEGACY_SELECTOR], 38).0.is_empty());
    // A carrier schema 44 does not read the class-chain form.
    assert!(names(&records, &[LEGACY_SELECTOR], 44).0.is_empty());
    // A second generated name on the owner keeps the selection native.
    let mut conflicting = legacy_records(38);
    conflicting.push(legacy_attribute(
        200,
        140,
        "NMx_Generated_Brep_tag-NMx_Brep_Name_tag-NMx_Brep_tag",
        38,
        &[1, 115, -1, 8, 0, 2],
    ));
    assert!(names(&conflicting, &[LEGACY_SELECTOR], 38).0.is_empty());
}

#[test]
fn class_chain_matching_attributes_of_schema_43_read_like_schema_38() {
    for schema in [38, 40, 41, 42, 43] {
        let records = legacy_records(i64::from(schema));
        assert_eq!(
            matched_qualified(&records[1], schema),
            Some((150, 7, 140, 0))
        );
    }
    // The stored schema equals the carrier schema.
    assert_eq!(matched_qualified(&legacy_records(43)[1], 42), None);
    // Other carrier schemas do not read the class-chain form.
    for schema in [0, 37, 39, 45] {
        assert_eq!(
            matched_qualified(&legacy_records(i64::from(schema))[1], schema),
            None
        );
    }
    // The qualifier is returned; the edge join filters owners by kind.
    let vertex = legacy_attribute(133, 140, "NMx_Matched_Entity", 43, &[1, 150, -1, 7, 1]);
    assert_eq!(matched_qualified(&vertex, 43), Some((150, 7, 140, 1)));
}

#[test]
fn the_selector_join_runs_for_legacy_carriers_only_with_a_flange() {
    assert!(names_joined(44, false));
    assert!(names_joined(44, true));
    for schema in [38, 40, 41, 42] {
        assert!(!names_joined(schema, false));
        assert!(names_joined(schema, true));
    }
    for schema in [0, 37, 39, 43, 45] {
        assert!(!names_joined(schema, true));
    }
    for schema in [38, 40, 41, 42, 43, 44] {
        assert!(!corner_names_joined(schema, false));
        assert!(corner_names_joined(schema, true));
    }
    for schema in [0, 37, 39, 45] {
        assert!(!corner_names_joined(schema, true));
    }
}

/// The version-19 layout: no flags extension word and no qualifier word.
fn selector_bytes_without_qualifier() -> Vec<u8> {
    let with = selector_bytes();
    // The topology word is followed by the qualifier word and the naming form.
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
        source: 150,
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
    // The other version's layout does not parse as a selector.
    assert!(selector(View::over_retained(&selector_bytes()), 19)
        .map_or(true, |parsed| parsed.is_none()));
    assert!(selector(View::over_retained(&without), 29).map_or(true, |parsed| parsed.is_none()));
}

#[test]
fn schema_41_dispatches_generated_names_by_record_family() {
    let mut records = legacy_records(41);
    records[2] = attribute(
        192,
        140,
        "INV_NMX_SWEEPGENERATED_TAG",
        &[1, 115, -1, 3, 0, 18, 0, 0, 0, 0, 0, 0, 0],
    );
    assert_eq!(
        names(&records, &[LEGACY_SELECTOR], 41).0.get(&150),
        Some(&Some(EdgeName {
            generator: 115,
            family: "INV_NMX_SWEEPGENERATED_TAG".into(),
            associative_id: 3,
            role: 18
        }))
    );
    assert_eq!(
        source_names(&records[2], 41).map(|(owner, _, sources)| (owner, sources)),
        Some((140, HashSet::from([115])))
    );
    assert_eq!(matched_qualified(&legacy_records(38)[1], 41), None);
    assert!(historical::supported_schema(41));
}

#[test]
fn custom_matching_requires_schema_44_for_edges_and_faces() {
    for qualifier in [0, 1] {
        let record = attribute(
            133,
            140,
            "INV_NMX_MATCHED_ATTRIB",
            &[1, 150, -1, 7, qualifier],
        );
        assert_eq!(
            matched_qualified(&record, 44),
            Some((150, 7, 140, qualifier))
        );
        for schema in [0, 37, 38, 39, 40, 41, 42, 43, 45] {
            assert_eq!(matched_qualified(&record, schema), None);
        }
    }
}
