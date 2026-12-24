// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::design::names::NameKind;
use cadmpeg_ir::design::ops::dressup::FilletSet;
use cadmpeg_ir::design::selection::SelectionRule;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::units::FinitePoint3;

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
        member_evidence: Vec::new(),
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
    // Two entities with one witness are two members: their slots name them.
    let alike = fillet(&[7, 8], false, &[(7, 1.0), (8, 1.0)]);
    assert_eq!(fields(&alike), [("resolved", Exactness::Derived)]);
    assert!(!omits(&alike));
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
    annotate(
        &cadmpeg_ir::CadIr::empty(),
        &mut annotations,
        stated.marks.clone(),
    )
    .unwrap();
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
        member_evidence: Vec::new(),
    });
    let found = selected(&operation, &[&members]).unwrap();
    assert!(!found.omitted);
    let resolved = |(field, exactness): &(String, Exactness)| {
        field.ends_with("resolved") && *exactness == Exactness::Inferred
    };
    assert!(found.marks.iter().any(resolved));
}

/// The set of two operands: an edge that stands alone, and a group that
/// selects more than its members.
#[test]
fn a_set_of_several_operands_is_marked_from_each_of_its_groups() {
    let operation = fillet(&[7, 8], false, HELD).operation;
    let mut wire = cadmpeg_core::serde_erase::json::to_value(&operation).unwrap();
    let seeds = |wire: &mut Value, change: &dyn Fn(&mut Vec<Value>)| {
        let mut open = vec![wire];
        while let Some(value) = open.pop() {
            match value {
                Value::Object(fields) => {
                    if let Some(Value::Array(seeds)) = fields.get_mut("seeds") {
                        change(seeds);
                        return;
                    }
                    open.extend(fields.values_mut());
                }
                Value::Array(items) => open.extend(items),
                _ => {}
            }
        }
        panic!("expected seeds");
    };
    seeds(&mut wire, &|seeds| {
        let mut first = seeds[0].clone();
        first["native"]["value"]["value"] = cadmpeg_core::json!([201]);
        seeds.insert(0, first);
    });
    let operation: FeatureOperation = cadmpeg_core::serde_erase::json::from_value(wire).unwrap();
    let alone = group(1, 200, &[201], DesignOperandRole::BODIES_B);
    for inferred in [false, true] {
        let mut together = group(0, 100, &[101], DesignOperandRole::BODIES_B);
        together.selected = Some(DesignGroupSelection {
            entity: DesignGroupEntity::Edge,
            state_id: 4,
            member_slots: vec![Some(7)],
            slots: vec![7, 8],
            inferred,
            member_evidence: Vec::new(),
        });
        let found = selected(&operation, &[&alone, &together]).unwrap();
        assert!(!found.omitted);
        let exactness = if inferred {
            Exactness::Inferred
        } else {
            Exactness::Derived
        };
        let set = |(field, _): &&(String, Exactness)| field.ends_with("resolved");
        assert_eq!(found.marks.iter().find(set).unwrap().1, exactness);
    }
}

#[test]
fn sketch_annotations_keep_only_entities_the_design_states() {
    use cadmpeg_ir::annotations::{AnnotationBuilder, StreamHandle};
    use cadmpeg_ir::design::evaluation::EvaluationStatus;
    use cadmpeg_ir::design::ids::FeatureId;
    use cadmpeg_ir::design::ids::SketchId;
    use cadmpeg_ir::design::ops::sketch::{Sketch, SketchPlane, SketchSolve};
    use cadmpeg_ir::ids::Identity;

    let held = SketchId::mint("f3d:model:sketch#held").unwrap();
    let omitted = Identity::new("f3d:model:sketch-entity#omitted").unwrap();
    let native = Identity::new("f3d:design:sketch-point#native").unwrap();
    let mut ir = cadmpeg_ir::CadIr::empty();
    ir.design.sketches.push(Sketch {
        loops: Vec::new(),
        id: held.clone(),
        owner: FeatureId::mint("f3d:model:feature#owner").unwrap(),
        name: None,
        plane: SketchPlane::Block,
        origin: None,
        solve: SketchSolve {
            state: None,
            status: EvaluationStatus::Current,
        },
        native_options: std::collections::BTreeMap::default(),
        source_settings: std::collections::BTreeMap::default(),
        native_ref: None,
    });
    let line =
        cadmpeg_ir::design::ids::SketchEntityId::mint("f3d:model:sketch-entity#line").unwrap();
    let point =
        |x| cadmpeg_ir::units::FinitePoint2::new(cadmpeg_ir::math::Point2::new(x, 0.0)).unwrap();
    let entity = cadmpeg_ir::design::ops::sketch::SketchEntity {
        id: line.clone(),
        sketch: held.clone(),
        definition: cadmpeg_ir::design::ops::sketch::EntityDefinition::Free(
            cadmpeg_ir::design::ops::sketch::PlanarCurve::Line {
                start: point(0.0),
                end: point(1.0),
            },
        ),
        roles: Vec::new(),
        construction: Some(false),
        centerline: None,
        native: None,
        native_options: std::collections::BTreeMap::default(),
        source_settings: std::collections::BTreeMap::default(),
        native_ref: None,
    };
    let wire = cadmpeg_core::serde_erase::json::to_value(&entity).unwrap();
    assert!(wire.pointer("/definition/value/value/start").is_some());
    ir.design.sketch_entities.push(entity);
    let stream = StreamHandle::new(cadmpeg_ir::stream_name!("f3d:native"));
    let mut builder = AnnotationBuilder::new();
    builder.note(&held, &stream, 0, Some("sketch"));
    builder.note(&line, &stream, 1, Some("sketch_entity"));
    builder.derived(&line, "geometry.start").unwrap();
    builder.derived(&line, "geometry.end").unwrap();
    builder.note(&omitted, &stream, 1, Some("sketch_entity"));
    builder.exactness(&omitted, Exactness::Derived);
    builder.note(&native, &stream, 2, Some("sketch_point"));
    let mut annotations = builder.build();
    annotate(&ir, &mut annotations, Vec::new()).unwrap();
    assert!(annotations.provenance.contains_key(held.as_str()));
    assert!(!annotations.provenance.contains_key(omitted.as_str()));
    assert!(!annotations.exactness().contains_key(omitted.as_str()));
    assert!(annotations.provenance.contains_key(native.as_str()));
    let fields = annotations.exactness()[line.as_str()].fields();
    assert_eq!(
        fields.get("definition.value.value.start"),
        Some(&Exactness::Derived)
    );
    assert_eq!(
        fields.get("definition.value.value.end"),
        Some(&Exactness::Derived)
    );
    assert!(!fields.contains_key("geometry.start"));
}
