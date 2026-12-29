// SPDX-License-Identifier: Apache-2.0

use super::{records, States};
use cadmpeg_ir::test_support::design::document;
use cadmpeg_ir::test_support::topology::cube_with_every_use;

#[test]
fn a_state_on_the_current_geometry_holds_each_record_that_its_bodies_name() {
    let mut ir = document();
    ir.geometry = cube_with_every_use();
    let states = States::new(&ir);
    states.check_read().unwrap();
    let evaluation = ir.design.evaluations[0].id.as_str();
    for (arena, id, _) in records(&ir.geometry) {
        assert_eq!(
            states.holds_id(evaluation, arena.label(), id),
            Some(true),
            "{id}"
        );
    }
}

#[test]
fn an_ordered_container_rollback_naming_no_member_has_no_built_extent() {
    use crate::validate::design::index::{DesignIndex, StateAt};
    use cadmpeg_ir::design::container::{Container, Rollback};
    use cadmpeg_ir::design::refs::{Member, Position};
    use cadmpeg_ir::queries::design::DesignRecords;
    use cadmpeg_ir::test_support::design::feature;
    use std::sync::Arc;
    let mut ir = document();
    if let Container::Ordered { rollback, .. } = &mut ir.design.containers[0] {
        *rollback = Some(Rollback::Before(Member::Feature(feature("missing"))));
    }
    let container_id = ir.design.containers[0].id().clone();
    let records = Arc::new(DesignRecords::new(&ir));
    let index = DesignIndex::with_records(records);
    let after = Position::After(Member::Container(container_id));
    assert!(index.state_features(StateAt::Position(&after)).is_none());
}

#[test]
fn unproduced_and_instance_bodies_populate_without_current_states() {
    use cadmpeg_ir::design::refs::EntityRef;
    use cadmpeg_ir::design::selection::{OccurrencePath, PathStep, StepRef};
    use cadmpeg_ir::products::InstanceBodies;
    let mut ir = document();
    let body_id = ir.geometry.bodies[0].id.clone();
    ir.design.scopes[0].current.clear();
    ir.design.scopes[0].unproduced.insert(body_id.clone());
    ir.model.product_definitions[0]
        .instance_bodies
        .push(InstanceBodies {
            bodies: vec![body_id.clone()],
            ..InstanceBodies::new(OccurrencePath(vec![PathStep::new(StepRef::Occurrence(
                cadmpeg_ir::test_support::design::id("occurrence", "occ"),
            ))]))
        });
    let states = States::new(&ir);
    states.check_read().unwrap();
    let scope = ir.design.scopes[0].definition.as_str();
    assert!(states.unproduced_holds(scope, &EntityRef::Body(body_id.clone())));
    assert!(states
        .instances
        .iter()
        .any(|inst| inst.records.contains(body_id.as_str())));
}

#[test]
fn removed_checks_arena_kind_and_reinsertion_in_one_delta() {
    use cadmpeg_ir::design::names::NameEntry;
    use cadmpeg_ir::design::refs::{EntityRef, RecordRef};
    let mut ir = document();
    let face = ir.geometry.faces[0].clone();
    let face_id = face.id.clone();
    let body_id = ir.geometry.bodies[0].id.clone();
    let eval_id = ir.design.evaluations[0].id.clone();
    let face_entity = EntityRef::Face(face_id.clone());
    let wrong_kind_edge = cadmpeg_ir::ids::EdgeId::mint(face_id.as_str()).unwrap();
    let mut names = std::mem::take(&mut ir.design.names).into_entries();
    names.insert(face_entity.clone(), NameEntry::new());
    ir.design.names = names.into();
    let delta = &mut ir.design.evaluations[0].content.as_mut().unwrap().delta;
    delta.removed.push(RecordRef::Edge(wrong_kind_edge));
    let states = States::new(&ir);
    assert_eq!(
        states.holds_id(eval_id.as_str(), "faces", face_id.as_str()),
        Some(true)
    );
    assert!(states
        .table(eval_id.as_str())
        .is_some_and(|table| table.contains_key(&face_entity)));
    assert_eq!(
        states
            .resolve_topology_records(eval_id.as_str(), &[face_id.as_str()])
            .map(|recs| recs.len()),
        Some(1)
    );
    // Larger pending set than delta entries + removals exercises the scan-delta branch.
    let many_ids = [face_id.as_str(), "missing-a", "missing-b", "missing-c"];
    assert_eq!(
        states
            .resolve_topology_records(eval_id.as_str(), &many_ids)
            .map(|recs| recs.len()),
        Some(1)
    );

    let mut ir = document();
    let face = ir.geometry.faces[0].clone();
    let face_id = face.id.clone();
    let eval_id = ir.design.evaluations[0].id.clone();
    let face_entity = EntityRef::Face(face_id.clone());
    let mut names = std::mem::take(&mut ir.design.names).into_entries();
    names.insert(face_entity.clone(), NameEntry::new());
    ir.design.names = names.into();
    let delta = &mut ir.design.evaluations[0].content.as_mut().unwrap().delta;
    delta.removed.push(RecordRef::Face(face_id.clone()));
    delta.records.faces.push(face);
    let states = States::new(&ir);
    assert_eq!(
        states.holds_id(eval_id.as_str(), "faces", face_id.as_str()),
        Some(true)
    );
    assert_eq!(
        states.body_of_face(eval_id.as_str(), face_id.as_str()),
        Some(body_id.as_str())
    );
    assert!(states
        .table(eval_id.as_str())
        .is_some_and(|table| table.contains_key(&face_entity)));
    assert_eq!(
        states
            .resolve_topology_records(eval_id.as_str(), &[face_id.as_str()])
            .map(|recs| recs.len()),
        Some(1)
    );
    assert_eq!(
        states
            .resolve_topology_records(eval_id.as_str(), &many_ids)
            .map(|recs| recs.len()),
        Some(1)
    );
}
