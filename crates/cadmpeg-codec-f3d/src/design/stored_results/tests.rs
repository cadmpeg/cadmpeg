// SPDX-License-Identifier: Apache-2.0

use super::{body_producers, read};
use crate::design::feature_project::paste_copy::tests::{component_body, paste_scope};
use crate::design::features::ordinals;
use crate::design::test_support::synthetic_feature_timelines;
use cadmpeg_f3d_native::records::bodies::by_entity::BodyRows;
use cadmpeg_f3d_native::records::bodies::DesignBodyBinding;
use cadmpeg_f3d_native::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use cadmpeg_ir::ids::BodyId;

fn results(scope: &DesignParameterScope, bindings: &[DesignBodyBinding]) -> Option<Vec<BodyId>> {
    let scopes = std::slice::from_ref(scope);
    let timelines = synthetic_feature_timelines(scopes);
    let mut producers = read(
        scopes,
        &timelines,
        &ordinals(scopes, &timelines),
        &BodyRows::new(bindings),
    );
    assert_eq!(producers.len(), 1);
    producers.remove(0).results
}

fn body(id: &str) -> BodyId {
    BodyId::try_from(id).unwrap()
}

#[test]
fn a_paste_results_in_its_copies() {
    let scope = paste_scope(&[20], &[30]);
    let copy = component_body(30, "f3d:model:body#2", 3);
    for source_component in [3, 4] {
        let source = component_body(20, "f3d:model:body#1", source_component);
        assert_eq!(
            results(&scope, &[source, copy.clone()]),
            Some(vec![body("f3d:model:body#2")])
        );
    }
}

#[test]
fn a_base_feature_results_in_the_bodies_that_its_entities_bind() {
    let scope = paste_scope(&[], &[20, 30]);
    let first = component_body(20, "f3d:model:body#1", 3);
    let second = component_body(30, "f3d:model:body#2", 3);
    assert_eq!(
        results(&scope, &[first.clone(), second.clone()]),
        Some(vec![body("f3d:model:body#1"), body("f3d:model:body#2")])
    );
    assert_eq!(results(&scope, std::slice::from_ref(&first)), None);
    let mut shared = second;
    shared.body = first.body.clone();
    assert_eq!(results(&scope, &[first, shared]), None, "one body twice");
}

#[test]
fn a_scope_outside_the_timeline_is_no_producer() {
    let scope = paste_scope(&[], &[20]);
    let placed = DesignParameterScope::try_empty(
        "f3d:Design/BulkStream.dat:design-parameter-scope#11",
        DesignFeatureKind::Extrude,
        11,
    )
    .unwrap();
    let timelines = synthetic_feature_timelines(std::slice::from_ref(&placed));
    let scopes = [scope, placed];
    let binding = component_body(20, "f3d:model:body#1", 3);
    let producers = read(
        &scopes,
        &timelines,
        &ordinals(&scopes, &timelines),
        &BodyRows::new(std::slice::from_ref(&binding)),
    );
    let ids = producers
        .iter()
        .map(|producer| producer.scope.record_index)
        .collect::<Vec<_>>();
    assert_eq!(ids, [11]);
}

#[test]
fn a_feature_produces_bodies_by_its_records_or_by_the_history() {
    let stated = paste_scope(&[], &[20]);
    let extrude = |record: u32| {
        DesignParameterScope::try_empty(
            &format!("f3d:Design/BulkStream.dat:design-parameter-scope#{record}"),
            DesignFeatureKind::Extrude,
            record,
        )
        .unwrap()
    };
    let mut bound = extrude(11);
    bound.output_bodies = vec![body("f3d:model:body#7")];
    let scopes = vec![stated, bound, extrude(12)];
    let expected = scopes[..2]
        .iter()
        .map(crate::record_ids::neutral_feature_id)
        .collect();
    let native = cadmpeg_f3d_native::native::F3dNative {
        design_feature_timelines: synthetic_feature_timelines(&scopes),
        design_parameter_scopes: scopes,
        design_body_bindings: vec![component_body(20, "f3d:model:body#1", 3)],
        ..Default::default()
    };
    assert_eq!(body_producers(&native), expected);
}

#[test]
fn base_history_bindings_keep_the_complete_result_order() {
    let scope = paste_scope(&[], &[20, 30]);
    let first = component_body(20, "f3d:model:body#1", 3);
    let mut second = component_body(30, "f3d:model:body#2", 3);
    second.body = None;
    second.history_only = true;
    let bindings = [first, second];
    let rows = super::history_bindings(&scope, &BodyRows::new(&bindings)).unwrap();
    assert_eq!(
        rows.iter().map(|row| row.entity_suffix).collect::<Vec<_>>(),
        [20, 30]
    );
    assert!(super::history_bindings(&scope, &BodyRows::new(&bindings[..1])).is_none());
    let mut ambiguous = bindings.to_vec();
    ambiguous.push(bindings[1].clone());
    ambiguous[2].asm_body_key += 1;
    assert!(super::history_bindings(&scope, &BodyRows::new(&ambiguous)).is_none());
}
