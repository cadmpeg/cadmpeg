// SPDX-License-Identifier: Apache-2.0
//! Native relation fallbacks for unresolved constraint maps and parameter
//! bindings.

use super::{closed_square_inventory, hinted_relation, test_entity, test_line};
use crate::pmdc::{PmDcReference, PmDcReferenceList};
use crate::record_identity::Located;
use crate::sketch::read;
use crate::sketch::{project, project_constraint, NativeFallback, SketchProjection};
use crate::sketch::{PmDcSketchConstraint, SKETCH_TYPE};
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::design::ops::sketch::SketchRelation;

/// The hinted relation read as a distance dimension driven by parameter
/// reference 5.
fn as_distance(relation: &PmDcSketchConstraint) -> PmDcSketchConstraint {
    let mut wire = json::to_value(relation).expect("relation wire");
    wire["kind"] = cadmpeg_core::json!({
        "form": "distance",
        "first": wire["kind"]["first"].clone(),
        "second": wire["kind"]["second"].clone(),
        "value": 0,
        "values": [0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
    });
    wire["header"]["parameter"] = cadmpeg_core::json!({"index": 5, "qualified": true});
    json::from_value(wire).expect("distance wire")
}

/// Projects the closed square with the relation listed by the sketch,
/// against no projected parameters.
fn project_square_with(relation: PmDcSketchConstraint) -> SketchProjection {
    let (mut inventory, sketch) = closed_square_inventory();
    inventory.constraints.push(relation);
    let (marker, metadata, mut references) = sketch.entities.clone().into_parts();
    references.push(PmDcReference::new(12, false).expect("test reference index fits 31 bits"));
    let mut sketch = sketch;
    sketch.entities =
        PmDcReferenceList::new(marker, metadata, references).expect("extended entity list");
    inventory.sketches[0] = Located::new(
        sketch,
        crate::record_identity::RecordTypeId::from_bytes(SKETCH_TYPE),
        cadmpeg_ir::identity_key!("segment"),
        2,
    );
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service())
        .expect("projection context");
    project(&ctx, &inventory, &[]).expect("sketch projection")
}

#[test]
fn a_distance_whose_parameter_did_not_project_transfers_as_a_native_relation() {
    let projected = project_square_with(as_distance(&hinted_relation(0)));
    assert_eq!(projected.unresolved_sketches, 0);
    assert_eq!(projected.unresolved_constraints, 0);
    assert_eq!(projected.relation_parameter_native, 1);
    assert_eq!(projected.relation_map_native, 0);
    assert_eq!(projected.reads.constraints.len(), 1);
    let relation = &projected.reads.constraints[0].design.relation;
    let SketchRelation::Native { kind, values, .. } = relation else {
        panic!("native relation")
    };
    assert_eq!(kind.as_str(), "inventor:distance");
    assert!(values.is_empty());
}

#[test]
fn a_map_blocked_distance_keeps_its_resolved_parameter_binding() {
    // Hint code 3 exceeds the distance maximum of 0, so the maps stay
    // unresolved while the parameter binding still resolves.
    let distance = as_distance(&hinted_relation(3));
    let first = test_entity(7, test_line());
    let second = test_entity(3, test_line());
    let entities =
        std::collections::HashMap::from([(("segment", 7), &first), (("segment", 3), &second)]);
    let parameter = cadmpeg_ir::design::ids::ParameterId::mint("inventor:test:parameter#1")
        .expect("parameter id");
    let parameters = std::collections::HashMap::from([(
        "inventor:pmdc:parameter#segment-4".to_owned(),
        parameter.clone(),
    )]);
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service())
        .expect("projection context");
    let projected = project_constraint(
        &ctx,
        &distance,
        &entities,
        &parameters,
        &std::collections::HashSet::new(),
    )
    .expect("distance operands resolve")
    .expect("distance projection");
    assert_eq!(projected.fallback, Some(NativeFallback::Map));
    let kinds = std::collections::BTreeMap::from([(
        parameter,
        cadmpeg_ir::design::units::Quantity::LENGTH,
    )]);
    let design = read::design_constraint(
        &projected.relation,
        &[first, second],
        &kinds,
        &std::collections::BTreeMap::new(),
    );
    let SketchRelation::Native { kind, values, .. } = &design.design.relation else {
        panic!("native relation")
    };
    assert_eq!(kind.as_str(), "inventor:distance");
    assert_eq!(values.len(), 1);
}

#[test]
fn a_map_blocked_relation_with_an_unresolved_operand_stays_refused() {
    let mut wire = json::to_value(hinted_relation(3)).expect("relation wire");
    wire["kind"] = cadmpeg_core::json!({
        "form": "perpendicular",
        "first": wire["kind"]["first"].clone(),
        "second": {"index": 9, "qualified": true},
        "orientation": 0,
    });
    let relation: PmDcSketchConstraint = json::from_value(wire).expect("perpendicular wire");
    let first = test_entity(7, test_line());
    let entities = std::collections::HashMap::from([(("segment", 7), &first)]);
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service())
        .expect("projection context");
    assert!(project_constraint(
        &ctx,
        &relation,
        &entities,
        &std::collections::HashMap::new(),
        &std::collections::HashSet::new(),
    )
    .is_none());
}
