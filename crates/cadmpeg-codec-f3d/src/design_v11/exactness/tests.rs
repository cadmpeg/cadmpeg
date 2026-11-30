// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::design::names::NameKind;
use cadmpeg_ir::design::ops::dressup::FilletSet;
use cadmpeg_ir::design::selection::SelectionRule;
use cadmpeg_ir::features::geometry::FinitePoint3;
use cadmpeg_ir::math::Point3;

use super::*;
use crate::design_v11::body::ruled;
use crate::design_v11::body::tests::{edge_at, group, scope, state, Document, Stated};
use crate::records::feature::scope::DesignFeatureKind;
use crate::records::topology::construction::DesignGroupEntity;
use crate::records::topology::extrude_selection::DesignOperandRole;

const HELD: &[(i64, f64)] = &[(7, 1.0), (8, 2.0)];

/// A fillet of a group whose one member selects the edge 7, and which selects
/// `slots` together in a state that holds the edges of `held`, each a slot with
/// the place of its middle.
fn fillet(slots: &[i64], inferred: bool, held: &[(i64, f64)]) -> Stated {
    let mut scope = scope(DesignFeatureKind::Fillet);
    scope
        .try_edit(|draft| {
            draft.previous_history_state_id = Some(4);
            draft.layout_fixture_tail();
        })
        .unwrap();
    let edge = |(slot, x): &(i64, f64)| {
        edge_at(*slot, FinitePoint3::new(Point3::new(*x, 0.0, 0.0)).unwrap())
    };
    let held = held.iter().map(edge).collect();
    scope.input_states = vec![state(4, held)];
    let mut edges = group(0, 100, &[101], DesignOperandRole::BODIES_B);
    edges.selected = Some(DesignGroupSelection {
        entity: DesignGroupEntity::Edge,
        state_id: 4,
        member_slots: vec![Some(7)],
        slots: slots.to_vec(),
        inferred,
    });
    Document::new([scope]).groups([edges]).stated()
}

/// The last step of each marked path, with its exactness.
fn fields(stated: &Stated) -> Vec<(&str, Exactness)> {
    assert_eq!(stated.inexact().len(), stated.marks.len());
    let marks = stated.marks.iter();
    marks
        .map(|mark| (mark.field.rsplit('.').next().unwrap(), mark.exactness))
        .collect()
}

fn omits(stated: &Stated) -> bool {
    stated
        .losses
        .iter()
        .any(|loss| loss.message.contains("the entities that a group selects"))
}

#[test]
fn the_entities_that_the_history_shows_are_derived_and_inferred_where_it_assumes_them() {
    let alone = fillet(&[7], false, HELD);
    assert!(alone.marks.is_empty() && !omits(&alone));
    let together = fillet(&[7, 8], false, HELD);
    assert_eq!(fields(&together), [("resolved", Exactness::Derived)]);
    assert!(!omits(&together));

    let alone = fillet(&[7], true, HELD);
    assert_eq!(fields(&alone), [("witness", Exactness::Inferred)]);
    let together = fillet(&[7, 8], true, HELD);
    let mut marked = fields(&together);
    marked.sort_by_key(|(field, _)| *field);
    assert_eq!(
        marked,
        [
            ("resolved", Exactness::Inferred),
            ("witness", Exactness::Inferred)
        ]
    );
}

#[test]
fn a_set_that_the_operation_leaves_out_is_charged() {
    let lost = fillet(&[7, 8], false, &HELD[..1]);
    assert!(lost.marks.is_empty());
    assert!(omits(&lost));
    // Two entities with one witness are no list of members.
    let alike = fillet(&[7, 8], false, &[(7, 1.0), (8, 1.0)]);
    assert!(alike.marks.is_empty());
    assert!(omits(&alike));
    // Members that select no set are picks of their own.
    assert!(!omits(&fillet(&[], false, HELD)));
}

#[test]
fn a_mark_names_the_field_of_the_feature() {
    let stated = fillet(&[7, 8], false, HELD);
    let [mark] = stated.marks.as_slice() else {
        panic!("expected one mark")
    };
    let mut annotations = Annotations::default();
    annotate(&mut annotations, stated.marks.clone()).unwrap();
    let note = annotations.exactness().values().next().unwrap();
    assert_eq!(
        note.fields()
            .iter()
            .map(|(field, exactness)| (field.as_str().to_owned(), *exactness))
            .collect::<Vec<_>>(),
        [(
            format!("definition.operation.{}", mark.field),
            Exactness::Derived
        )]
    );
}

/// A fillet of the edges of its picks states the same set under another rule.
#[test]
fn the_set_is_marked_under_each_rule_of_its_members() {
    let mut operation = fillet(&[7, 8], false, HELD).operation;
    let FeatureOperation::Fillet(stated) = &mut operation else {
        panic!("expected a fillet")
    };
    let FilletSet::Edges { edges, .. } = &mut stated.sets[0] else {
        panic!("expected a set of edges")
    };
    let of = SelectionRule::Of {
        kind: NameKind::Edge,
    };
    *edges = ruled(edges.clone(), &of);
    let mut members = group(0, 100, &[101], DesignOperandRole::BODIES_B);
    members.selected = Some(DesignGroupSelection {
        entity: DesignGroupEntity::Edge,
        state_id: 4,
        member_slots: vec![Some(7)],
        slots: vec![7, 8],
        inferred: true,
    });
    let found = selected(&operation, &[&members]).unwrap();
    assert!(!found.omitted);
    let resolved = |(field, exactness): &(String, Exactness)| {
        field.ends_with("resolved") && *exactness == Exactness::Inferred
    };
    assert!(found.marks.iter().any(resolved));
}
