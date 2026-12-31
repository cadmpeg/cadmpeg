// SPDX-License-Identifier: Apache-2.0
//! Faces and edges that naming selectors select.

use std::collections::{HashMap, HashSet};

use cadmpeg_ir::ids::EdgeId;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::pmi::PmiTarget;

use super::super::names::{
    generated_name, Axis, BodyNames, EntityKind, NameFamily, BOUNDARY_PATCH_NAME, EDGE_NAME,
    FLANGE_NAME, GENERATED_NAME, HOLE_NAME, LOFT_NAME,
};
use super::super::records::{AXIS_SELECTOR, EDGE_SELECTOR, FACE_SELECTOR, WORK_AXIS};
use super::super::Selections;
use super::{
    body_names, bounded_face_selector, face_target, generated_name_record, has_note,
    hole_attribute, hole_name, name_prefix, naming_table_record, push_fields, push_i32, push_u32,
    qref, refused, relation, run_on, state_header, AttributeName, Fixture, InventorLossCode, Label,
    View, BODY_AT, FACE, INTENT_AT, ITEM_AT, KEY, NAME_AT, NAMING_TABLE, OTHER_FACE, OWNER_AT,
    RELATION_AT, SECOND_KEY, SECOND_NAME_AT, SELECTOR_AT, SIZE_RELATION, TABLE_AT,
};

const SPLIT_FACE: &str = "inventor:brep:entity#12";
const NEAR_EDGE: &str = "inventor:brep:entity#20";
const FAR_EDGE: &str = "inventor:brep:entity#21";
const LONE_EDGE: &str = "inventor:brep:entity#22";
const EDGE_KEY: u32 = 110;
const DEAD_EDGE_KEY: u32 = 111;
const EDGE_NAME_AT: u32 = 62;
const DEAD_EDGE_NAME_AT: u32 = 63;
const ABSENT_KEY: u32 = 112;
const ABSENT_NAME_AT: u32 = 64;

/// Face name `KEY` names both `FACE` and `SPLIT_FACE`; `SECOND_KEY` names
/// `OTHER_FACE`. Edge name `EDGE_KEY` lies between the two names, and
/// `DEAD_EDGE_KEY` between `KEY` and a name without a face.
fn split_names<'m>(face_edges: &[(&'m str, &[&'m str])]) -> BodyNames<'m> {
    let mut names = body_names();
    let (pairs, attribute) = hole_attribute(SPLIT_FACE, 945);
    names.by_pairs.entry(pairs).or_default().push(attribute);
    names.face_edges = face_edges
        .iter()
        .map(|(face, edges)| (*face, edges.iter().copied().collect::<HashSet<_>>()))
        .collect::<HashMap<_, _>>();
    names
}

fn edge_name_record(faces: [u32; 2]) -> Vec<u8> {
    let mut bytes = name_prefix(1);
    push_fields(
        &mut bytes,
        "u32:0 u32:0 u32:0 u32:0 00 u16:2 u16:0x3000 u32:0 u32:0 u32:2",
    );
    for face in faces {
        push_u32(&mut bytes, qref(TABLE_AT));
        push_u32(&mut bytes, face);
    }
    bytes
}

fn split_fixture(entities: &[u32]) -> Fixture {
    let mut fixture = Fixture::dimension(6, 0, 0.015, -0.015);
    fixture
        .put(
            SELECTOR_AT,
            FACE_SELECTOR,
            bounded_face_selector(3809, 2, KEY, entities),
        )
        .put(
            TABLE_AT,
            NAMING_TABLE,
            naming_table_record(&[
                (KEY, NAME_AT),
                (SECOND_KEY, SECOND_NAME_AT),
                (EDGE_KEY, EDGE_NAME_AT),
                (DEAD_EDGE_KEY, DEAD_EDGE_NAME_AT),
                (ABSENT_KEY, ABSENT_NAME_AT),
            ]),
        )
        .put(ABSENT_NAME_AT, HOLE_NAME, hole_name(&[(777, -1)], 1, 7))
        .put(EDGE_NAME_AT, EDGE_NAME, edge_name_record([KEY, SECOND_KEY]))
        .put(
            DEAD_EDGE_NAME_AT,
            EDGE_NAME,
            edge_name_record([KEY, ABSENT_KEY]),
        );
    fixture
}

fn labels() -> [Label; 1] {
    [Label {
        owner: OWNER_AT,
        name: None,
        participants: Vec::new(),
    }]
}

fn targets(fixture: &Fixture, selections: &Selections, names: &BodyNames<'_>) -> Vec<PmiTarget> {
    let (annotations, outcome) = run_on(fixture, &labels(), selections, names);
    let targets: Vec<_> = annotations[0]
        .targets
        .iter()
        .map(|target| target.entity.clone())
        .collect();
    assert_eq!(
        targets.is_empty(),
        has_note(&outcome, InventorLossCode::PmiTargetUnresolved)
    );
    targets
}

const ONE_PIECE_AT_THE_EDGE: [(&str, &[&str]); 3] = [
    (FACE, &[NEAR_EDGE, LONE_EDGE]),
    (SPLIT_FACE, &[LONE_EDGE]),
    (OTHER_FACE, &[NEAR_EDGE]),
];

#[test]
fn a_named_boundary_edge_selects_the_piece_of_a_split_face() {
    let names = split_names(&ONE_PIECE_AT_THE_EDGE);
    let selections = Selections::default();
    for entities in [&[EDGE_KEY][..], &[DEAD_EDGE_KEY, 55, EDGE_KEY]] {
        assert_eq!(
            targets(&split_fixture(entities), &selections, &names),
            [face_target()]
        );
    }
}

#[test]
fn a_split_face_without_one_bounded_piece_gives_no_target() {
    let selections = Selections::default();
    let names = split_names(&ONE_PIECE_AT_THE_EDGE);
    for entities in [&[][..], &[DEAD_EDGE_KEY], &[SECOND_KEY]] {
        assert!(targets(&split_fixture(entities), &selections, &names).is_empty());
    }
    let both_pieces = split_names(&[
        (FACE, &[NEAR_EDGE]),
        (SPLIT_FACE, &[FAR_EDGE]),
        (OTHER_FACE, &[NEAR_EDGE, FAR_EDGE]),
    ]);
    assert!(targets(&split_fixture(&[EDGE_KEY]), &selections, &both_pieces).is_empty());
}

fn item_selector(source: u32, key: u32) -> Vec<u8> {
    let mut bytes = state_header(source);
    push_i32(&mut bytes, -1);
    push_fields(&mut bytes, "01 05");
    push_u32(&mut bytes, qref(BODY_AT));
    push_fields(
        &mut bytes,
        "u32:77 u32:0 u32:77 u16:8 u16:0x3000 u32:0 u16:8 u16:0x3000 u32:0 00",
    );
    push_u32(&mut bytes, qref(ITEM_AT));
    push_u32(&mut bytes, qref(TABLE_AT));
    push_u32(&mut bytes, key);
    bytes
}

#[test]
fn an_edge_between_split_faces_is_the_only_edge_that_their_pieces_share() {
    let mut fixture = split_fixture(&[]);
    let mut selector = item_selector(3809, EDGE_KEY);
    selector.push(0);
    fixture.put(SELECTOR_AT, EDGE_SELECTOR, selector);
    let selections = Selections::default();
    assert_eq!(
        targets(&fixture, &selections, &split_names(&ONE_PIECE_AT_THE_EDGE)),
        [PmiTarget::Edge {
            edge: EdgeId::mint(NEAR_EDGE).expect("edge id"),
        }]
    );
    let two_edges = split_names(&[
        (FACE, &[NEAR_EDGE]),
        (SPLIT_FACE, &[FAR_EDGE]),
        (OTHER_FACE, &[NEAR_EDGE, FAR_EDGE]),
    ]);
    assert!(targets(&fixture, &selections, &two_edges).is_empty());
}

fn axis_fixture(selector: Vec<u8>) -> Fixture {
    let mut fixture = Fixture::dimension(6, 0, 0.015, -0.015);
    fixture
        .put(ITEM_AT, WORK_AXIS, Vec::new())
        .put(RELATION_AT, SIZE_RELATION, relation(INTENT_AT, &[ITEM_AT]))
        .put(SELECTOR_AT, AXIS_SELECTOR, selector);
    fixture
}

fn line(origin: [f64; 3], span: [f64; 3]) -> Axis {
    Axis {
        origin: Point3::from(origin),
        span: Vector3::from(span),
    }
}

#[test]
fn an_axis_selector_selects_the_named_cylinder_about_its_work_axis() {
    let fixture = axis_fixture(item_selector(3809, KEY));
    let read = |axis: Option<Axis>, cylinder: Option<Axis>| {
        let mut names = body_names();
        names
            .cylinders
            .extend(cylinder.map(|cylinder| (FACE, cylinder)));
        let selections = Selections {
            axes: axis.map(|axis| (ITEM_AT, axis)).into_iter().collect(),
            ..Selections::default()
        };
        targets(&fixture, &selections, &names)
    };
    let cylinder = line([10.0, 20.0, 0.0], [0.0, 0.0, 1.0]);
    let reversed = line([10.0, 20.0, 35.0], [0.0, 0.0, -4.0]);
    assert_eq!(read(Some(reversed), Some(cylinder)), [face_target()]);
    for axis in [
        line([10.0, 20.001, 0.0], [0.0, 0.0, 1.0]),
        line([10.0, 20.0, 0.0], [0.0, 1.0e-3, 1.0]),
        line([10.0, 20.0, 0.0], [0.0, 0.0, 0.0]),
    ] {
        assert!(read(Some(axis), Some(cylinder)).is_empty());
    }
    assert!(read(Some(reversed), None).is_empty());
    assert!(read(None, Some(cylinder)).is_empty());
}

#[test]
fn an_axis_selector_with_a_further_byte_is_malformed() {
    let mut selector = item_selector(3809, KEY);
    selector.push(0);
    let (_, outcome) = run_on(
        &axis_fixture(selector),
        &labels(),
        &Selections::default(),
        &body_names(),
    );
    assert_eq!(refused(&outcome), [(SELECTOR_AT, None)]);
}

fn matched(type_id: [u8; 16], tail: &[u8], attribute: &[i64]) -> bool {
    let family = NameFamily::of(type_id).expect("name family");
    let record = generated_name_record(&[(945, -1)], tail);
    let name = generated_name(family, View::over_retained(&record)).expect("generated name");
    let mut names = BodyNames::default();
    names.by_pairs.insert(
        vec![(945, -1)],
        vec![AttributeName {
            kind: EntityKind::Face,
            entity: FACE,
            family,
            tail: attribute.to_vec(),
        }],
    );
    names.matches(&name, EntityKind::Face) == [FACE]
}

fn fields(text: &str) -> Vec<u8> {
    let mut bytes = Vec::new();
    push_fields(&mut bytes, text);
    bytes
}

#[test]
fn a_generated_name_matches_its_second_word() {
    let tail = fields("u32:0 u32:2 u32:31 u32:20");
    assert!(matched(GENERATED_NAME, &tail, &[31, 2, 20]));
    assert!(!matched(GENERATED_NAME, &tail, &[31, 0, 20]));
}

#[test]
fn a_flange_name_matches_the_attribute_with_its_swapped_values() {
    let tail = fields("u32:0 01 02 03 u32:40 u32:50 u32:60 u32:70");
    assert!(matched(FLANGE_NAME, &tail, &[1, 2, 3, 40, 60, 50, 70]));
    assert!(!matched(FLANGE_NAME, &tail, &[1, 2, 3, 40, 50, 60, 70]));
    let long = fields("u32:0 01 02 03 u32:40 u32:50 u32:60 u32:70 00");
    assert!(!matched(FLANGE_NAME, &long, &[1, 2, 3, 40, 60, 50, 70]));
}

#[test]
fn a_boundary_patch_name_matches_only_the_patch_face() {
    assert!(matched(BOUNDARY_PATCH_NAME, &[0; 21], &[0; 6]));
    let mut edge = [0; 21];
    edge[4] = 1;
    assert!(!matched(BOUNDARY_PATCH_NAME, &edge, &[0; 6]));
    assert!(!matched(BOUNDARY_PATCH_NAME, &[0; 21], &[0, 0, 0, 0, 0, 1]));
}

#[test]
fn a_loft_name_matches_every_section() {
    let section = "u32:1 u32:2 u32:3 u32:4 u32:5";
    let tail = fields(&format!(
        "u32:0 u16:2 u16:0x3000 u32:2 u32:9 u32:9 {section} {section}"
    ));
    let mut attribute = vec![2];
    attribute.extend([2, 1, 3, 4, 5].repeat(2));
    assert!(matched(LOFT_NAME, &tail, &attribute));
    attribute[7] = 9;
    assert!(!matched(LOFT_NAME, &tail, &attribute));
}

#[test]
fn failed_relation_intent_adds_one_unresolved_target() {
    let mut fixture = Fixture::dimension(6, 0, 0.015, -0.015);
    let mut bad_relation = relation(INTENT_AT, &[ITEM_AT]);
    // Non-zero relation link makes relation() fail while keeping the intent
    // reference at relation_intent_offset.
    bad_relation[22..26].copy_from_slice(&1_u32.to_le_bytes());
    fixture.put(RELATION_AT, SIZE_RELATION, bad_relation);
    let (_, outcome) = run_on(&fixture, &labels(), &Selections::default(), &body_names());
    assert_eq!(outcome.unresolved_targets, 1);
}
