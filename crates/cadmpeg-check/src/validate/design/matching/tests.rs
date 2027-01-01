// SPDX-License-Identifier: Apache-2.0
//! The matching rule of §5.7 on the fixture's cube: `Bounded` and `Meeting`
//! names through the state's adjacency, and the narrowing by `index`.

use cadmpeg_core::serde_erase::json;
use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::json;

use super::super::selections::Stored;
use super::super::states::States;
use super::Matchers;
use cadmpeg_ir::design::evaluation::StateBase;
use cadmpeg_ir::design::names::{NameEntry, NameTable, SplitSide, TopoName};
use cadmpeg_ir::design::refs::{EntityRef, RecordRef};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::FaceId;
use cadmpeg_ir::test_support::design::document;

fn face_name(face: usize, index: Option<u32>) -> TopoName {
    let mut value = json!({"kind": "face", "feature": "test:design:feature#extrude", "role": {"kind": "other", "value": format!("test:face{face}")}});
    if let Some(index) = index {
        value["index"] = json!(index);
    }
    json::from_value(json!({"kind": "generated", "value": value})).unwrap()
}

fn bounded(faces: &[TopoName], ends: &[TopoName]) -> TopoName {
    TopoName::Bounded {
        faces: faces.iter().cloned().collect(),
        ends: ends.iter().cloned().collect(),
        index: None,
    }
}

fn meeting(faces: &[TopoName]) -> TopoName {
    TopoName::Meeting {
        faces: faces.iter().cloned().collect(),
        index: None,
    }
}

fn named() -> CadIr {
    let mut ir = document();
    let entries: BTreeMap<EntityRef, NameEntry> = ir
        .geometry
        .faces
        .iter()
        .enumerate()
        .map(|(at, face)| {
            (
                EntityRef::Face(face.id.clone()),
                NameEntry {
                    name: Some(face_name(at, None)),
                    ..NameEntry::new()
                },
            )
        })
        .collect();
    ir.design.names = NameTable::from(entries);
    ir
}

fn edge_faces(ir: &CadIr) -> Vec<BTreeSet<usize>> {
    let face_at: BTreeMap<&FaceId, usize> = ir
        .geometry
        .faces
        .iter()
        .enumerate()
        .map(|(at, face)| (&face.id, at))
        .collect();
    ir.geometry
        .edges
        .iter()
        .map(|edge| {
            ir.geometry
                .coedges
                .iter()
                .filter(|coedge| coedge.edge == edge.id)
                .filter_map(|coedge| {
                    let record = ir
                        .geometry
                        .loops
                        .iter()
                        .find(|record| record.id == coedge.owner_loop)?;
                    face_at.get(&record.face).copied()
                })
                .collect()
        })
        .collect()
}

fn adjacent_and_opposite(ir: &CadIr) -> (usize, usize, usize) {
    let sides = edge_faces(ir);
    let pair: Vec<usize> = sides[0].iter().copied().collect();
    let (first, second) = (pair[0], pair[1]);
    let opposite = (0..ir.geometry.faces.len())
        .find(|face| {
            *face != first
                && !sides
                    .iter()
                    .any(|side| side.contains(&first) && side.contains(face))
        })
        .unwrap();
    (first, second, opposite)
}

#[track_caller]
fn assert_matches(ir: &CadIr, name: &TopoName, expected: bool) {
    let states = States::new(ir);
    let matchers = Matchers::new(&states);
    let extents = states.extents.clone();
    let matcher = matchers.get(&Stored::Extents(extents)).unwrap();
    assert_eq!(matcher.matches_any(name), expected, "{name:?}");
    let evaluation = ir.design.evaluations[0].id.as_str();
    let matcher = matchers.get(&Stored::Evaluation(evaluation)).unwrap();
    assert_eq!(
        matcher.matches_any(name),
        expected,
        "{name:?} in {evaluation}"
    );
}

#[test]
fn a_bounded_name_matches_the_edge_between_its_faces() {
    let ir = named();
    let (first, second, opposite) = adjacent_and_opposite(&ir);
    let edge = bounded(&[face_name(first, None), face_name(second, None)], &[]);
    assert_matches(&ir, &edge, true);
    let states = States::new(&ir);
    let matchers = Matchers::new(&states);
    let matcher = matchers
        .get(&Stored::Extents(states.extents.clone()))
        .unwrap();
    assert_eq!(
        matcher.matched(&edge).into_iter().collect::<Vec<_>>(),
        vec![ir.geometry.edges[0].id.as_str()]
    );
    assert_matches(
        &ir,
        &bounded(&[face_name(first, None), face_name(opposite, None)], &[]),
        false,
    );
}

#[test]
fn ends_narrow_only_among_several_candidates_and_ignore_unknown_faces() {
    let ir = named();
    let (first, second, opposite) = adjacent_and_opposite(&ir);
    let one_side = bounded(&[face_name(first, None)], &[]);
    let states = States::new(&ir);
    let matchers = Matchers::new(&states);
    let matcher = matchers
        .get(&Stored::Extents(states.extents.clone()))
        .unwrap();
    assert_eq!(matcher.matched(&one_side).len(), 4);
    let narrowed = bounded(&[face_name(first, None)], &[face_name(second, None)]);
    assert_eq!(matcher.matched(&narrowed).len(), 3);
    let unknown = bounded(&[face_name(first, None)], &[face_name(99, None)]);
    assert_eq!(matcher.matched(&unknown).len(), 4);
    let single = bounded(
        &[face_name(first, None), face_name(second, None)],
        &[face_name(opposite, None)],
    );
    assert_eq!(matcher.matched(&single).len(), 1);
}

#[test]
fn a_meeting_name_matches_the_vertex_where_its_faces_meet() {
    let ir = named();
    let sides = edge_faces(&ir);
    let (first, second, opposite) = adjacent_and_opposite(&ir);
    let third = (0..ir.geometry.faces.len())
        .find(|face| {
            ![first, second, opposite].contains(face)
                && sides
                    .iter()
                    .any(|side| side.contains(&first) && side.contains(face))
                && sides
                    .iter()
                    .any(|side| side.contains(&second) && side.contains(face))
        })
        .unwrap();
    let corner = meeting(&[
        face_name(first, None),
        face_name(second, None),
        face_name(third, None),
    ]);
    assert_matches(&ir, &corner, true);
    let states = States::new(&ir);
    let matchers = Matchers::new(&states);
    let matcher = matchers
        .get(&Stored::Extents(states.extents.clone()))
        .unwrap();
    assert_eq!(matcher.matched(&corner).len(), 1);
    assert_matches(
        &ir,
        &meeting(&[face_name(first, None), face_name(opposite, None)]),
        false,
    );
}

#[test]
fn an_index_narrows_only_where_an_entry_states_one() {
    let mut ir = named();
    let unindexed = face_name(0, Some(3));
    assert_matches(&ir, &unindexed, true);

    let mut entries = ir.design.names.entries().clone();
    for (at, entry) in entries.values_mut().take(2).enumerate() {
        entry.name = Some(face_name(0, Some(u32::try_from(at).unwrap())));
    }
    ir.design.names = entries.into();
    assert_matches(&ir, &face_name(0, Some(1)), true);
    assert_matches(&ir, &face_name(0, Some(3)), false);
    assert_matches(&ir, &face_name(0, None), true);
}

#[test]
fn a_nested_index_narrows_only_where_an_entry_states_one() {
    let mut ir = named();
    let modified = |index| TopoName::Modified {
        feature: cadmpeg_ir::test_support::design::feature("fillet"),
        from: Box::new(face_name(0, index)),
    };
    let mut entries = ir.design.names.entries().clone();
    entries.values_mut().next().unwrap().name = Some(modified(None));
    ir.design.names = entries.into();
    assert_matches(&ir, &modified(Some(2)), true);

    let mut entries = ir.design.names.entries().clone();
    entries.values_mut().next().unwrap().name = Some(modified(Some(1)));
    ir.design.names = entries.into();
    assert_matches(&ir, &modified(Some(1)), true);
    assert_matches(&ir, &modified(Some(2)), false);
    assert_matches(&ir, &modified(None), true);
}

#[test]
fn each_index_place_is_judged_against_all_candidates() {
    let mut ir = named();
    let blend = |first, second| TopoName::Blend {
        feature: cadmpeg_ir::test_support::design::feature("fillet"),
        between: vec![face_name(0, first), face_name(1, second)],
        index: None,
    };
    let mut entries = ir.design.names.entries().clone();
    let mut values = entries.values_mut();
    values.next().unwrap().name = Some(blend(Some(1), None));
    values.next().unwrap().name = Some(blend(Some(9), Some(2)));
    ir.design.names = entries.into();
    assert_matches(&ir, &blend(Some(1), Some(2)), false);
    assert_matches(&ir, &blend(Some(9), Some(2)), true);
}

#[test]
fn set_names_equal_without_indexes_share_one_place() {
    let mut ir = named();
    let merged = |indexes: &[Option<u32>]| TopoName::Merged {
        feature: None,
        from: indexes.iter().map(|&index| face_name(0, index)).collect(),
    };
    let mut entries = ir.design.names.entries().clone();
    entries.values_mut().next().unwrap().name = Some(merged(&[None]));
    ir.design.names = entries.into();
    assert_matches(&ir, &merged(&[Some(1), Some(2)]), true);

    let mut entries = ir.design.names.entries().clone();
    entries.values_mut().next().unwrap().name = Some(merged(&[Some(1), Some(2)]));
    ir.design.names = entries.into();
    assert_matches(&ir, &merged(&[Some(1), Some(2)]), true);
    assert_matches(&ir, &merged(&[Some(1)]), false);
}

#[test]
fn ends_narrow_after_indexes_on_a_bounded_name() {
    let mut ir = named();
    let (first, second, _) = adjacent_and_opposite(&ir);
    let (far_id, ordered): (String, Vec<String>) = {
        let states = States::new(&ir);
        let matchers = Matchers::new(&states);
        let base_matcher = matchers
            .get(&Stored::Extents(states.extents.clone()))
            .unwrap();
        let all = base_matcher.matched(&bounded(&[face_name(first, None)], &[]));
        let near = base_matcher.matched(&bounded(
            &[face_name(first, None)],
            &[face_name(second, None)],
        ));
        let far_edge = (*all.difference(&near).next().unwrap()).to_owned();
        let mut ordered = vec![far_edge.clone()];
        ordered.extend(near.into_iter().map(str::to_owned));
        (far_edge, ordered)
    };
    let mut entries = ir.design.names.entries().clone();
    for (index, edge_id) in ordered.iter().enumerate() {
        let edge_id = ir
            .geometry
            .edges
            .iter()
            .find(|edge| edge.id.as_str() == edge_id)
            .unwrap()
            .id
            .clone();
        entries.insert(
            EntityRef::Edge(edge_id),
            NameEntry {
                name: Some(TopoName::Bounded {
                    faces: BTreeSet::from([face_name(first, None)]),
                    ends: BTreeSet::new(),
                    index: Some(u32::try_from(index).unwrap()),
                }),
                ..NameEntry::new()
            },
        );
    }
    ir.design.names = entries.into();
    let pick = TopoName::Bounded {
        faces: BTreeSet::from([face_name(first, None)]),
        ends: BTreeSet::from([face_name(second, None)]),
        index: Some(0),
    };
    let states = States::new(&ir);
    let matchers = Matchers::new(&states);
    let matcher = matchers
        .get(&Stored::Extents(states.extents.clone()))
        .unwrap();
    assert_eq!(
        matcher.matched(&pick).into_iter().collect::<Vec<_>>(),
        vec![far_id.as_str()]
    );
}

#[test]
fn a_face_a_delta_removes_bounds_no_edge_in_that_state() {
    let mut ir = named();
    let (first, second, _) = adjacent_and_opposite(&ir);
    let removed = ir.geometry.faces[second].id.clone();
    let content = ir.design.evaluations[0].content.as_mut().unwrap();
    assert!(matches!(content.base, StateBase::Current(_)));
    content.delta.removed.push(RecordRef::Face(removed));
    let edge = bounded(&[face_name(first, None), face_name(second, None)], &[]);
    let states = States::new(&ir);
    let matchers = Matchers::new(&states);
    let current = matchers
        .get(&Stored::Extents(states.extents.clone()))
        .unwrap();
    assert!(current.matches_any(&edge));
    let evaluation = matchers
        .get(&Stored::Evaluation(ir.design.evaluations[0].id.as_str()))
        .unwrap();
    assert!(!evaluation.matches_any(&edge));
}

#[test]
fn index_stripping_keeps_a_split_side_and_its_piece() {
    let name = TopoName::Split {
        feature: None,
        from: Box::new(face_name(1, Some(4))),
        piece: Some(2),
        side: Some(SplitSide::Outside),
    };
    let stripped = super::stripped(&name);
    let TopoName::Split {
        feature: None,
        from,
        piece: Some(2),
        side: Some(SplitSide::Outside),
    } = stripped
    else {
        panic!("side and piece survive stripping: {stripped:?}");
    };
    assert!(matches!(*from, TopoName::Generated { index: None, .. }));
}

#[test]
fn empty_faces_bounded_or_meeting_matches_nothing() {
    let ir = named();
    let states = States::new(&ir);
    let matchers = Matchers::new(&states);
    let matcher = matchers
        .get(&Stored::Extents(states.extents.clone()))
        .unwrap();
    assert!(matcher.matched(&bounded(&[], &[])).is_empty());
    assert!(matcher.matched(&meeting(&[])).is_empty());
}

#[test]
fn a_side_that_matches_no_face_leaves_only_the_entries_of_the_name() {
    let mut ir = named();
    let (first, second, _) = adjacent_and_opposite(&ir);
    let absent = face_name(ir.geometry.faces.len(), None);
    let edge = bounded(&[face_name(first, None), absent.clone()], &[]);
    let vertex = meeting(&[face_name(first, None), face_name(second, None), absent]);
    assert_matches(&ir, &edge, false);
    assert_matches(&ir, &vertex, false);

    let mut entries = ir.design.names.entries().clone();
    for (entity, name) in [
        (EntityRef::Edge(ir.geometry.edges[0].id.clone()), &edge),
        (
            EntityRef::Vertex(ir.geometry.vertices[0].id.clone()),
            &vertex,
        ),
    ] {
        entries.insert(
            entity,
            NameEntry {
                name: Some(name.clone()),
                ..NameEntry::new()
            },
        );
    }
    ir.design.names = NameTable::from(entries);
    assert_matches(&ir, &edge, true);
    assert_matches(&ir, &vertex, true);
}
