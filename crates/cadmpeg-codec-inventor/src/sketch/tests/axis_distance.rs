// SPDX-License-Identifier: Apache-2.0
//! Distance dimensions measured to an axis line.

use super::{closed_square_inventory, hinted_relation, test_entity, test_line};
use crate::pmdc::{PmDcReference, PmDcReferenceList};
use crate::record_identity::Located;
use crate::sketch::project;
use crate::sketch::{
    PmDcSketchConstraint, PmDcSketchEntityKind, PmDcSketchEntityPayload, AXIS_LINE_FLAG,
    SKETCH_TYPE,
};
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_core::serde_erase::json;

/// The same record read as a distance dimension driven by parameter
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

/// Project a distance dimension between entities at ordinals 7 and 3,
/// where the lines named in `axis` carry the axis-line flag.
fn distance_definition(axis: &[u32]) -> serde_json::Value {
    let distance = as_distance(&hinted_relation(0));
    let native = |ordinal: u32| format!("inventor:pmdc:sketch-entity#segment-{ordinal}");
    let mut first = test_entity(7, test_line());
    let mut second = test_entity(3, test_line());
    first.native_ref = Some(native(7));
    second.native_ref = Some(native(3));
    let entities =
        std::collections::HashMap::from([(("segment", 7), &first), (("segment", 3), &second)]);
    let parameters = std::collections::HashMap::from([(
        "inventor:pmdc:parameter#segment-4".to_owned(),
        cadmpeg_ir::design::ids::ParameterId::mint("inventor:test:parameter#1")
            .expect("parameter id"),
    )]);
    let axis_lines = axis.iter().map(|ordinal| native(*ordinal)).collect();
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service())
        .expect("projection context");
    let projected =
        crate::sketch::project_constraint(&ctx, &distance, &entities, &parameters, &axis_lines)
            .expect("distance operands resolve")
            .expect("distance projection");
    let id = parameters.values().next().unwrap().clone();
    let kinds =
        std::collections::BTreeMap::from([(id, cadmpeg_ir::design::units::Quantity::LENGTH)]);
    let relation = crate::sketch::read::design_constraint(
        &projected.relation,
        &[first, second],
        &kinds,
        &std::collections::BTreeMap::new(),
    );
    json::to_value(relation.design.relation).expect("definition wire")
}

#[test]
fn a_projected_distance_to_an_axis_line_is_doubled() {
    for flagged in [true, false] {
        let (mut inventory, sketch) = closed_square_inventory();
        if flagged {
            let line = inventory
                .entities
                .iter()
                .position(|entity| matches!(entity.kind, PmDcSketchEntityKind::Line { .. }))
                .expect("square side");
            let mut payload = PmDcSketchEntityPayload::clone(&inventory.entities[line]);
            payload.entity_flags = AXIS_LINE_FLAG;
            assert!(payload.is_axis_line());
            let identity = inventory.entities[line].identity.clone();
            inventory.entities[line] = Located::new(
                payload,
                identity.type_id.clone(),
                identity.segment_token.clone(),
                identity.record_ordinal,
            );
        }
        inventory.constraints.push(as_distance(&hinted_relation(0)));
        let mut sketch = sketch;
        let (marker, metadata, mut references) = sketch.entities.clone().into_parts();
        references.push(PmDcReference::new(12, false).expect("test reference index fits 31 bits"));
        sketch.entities =
            PmDcReferenceList::new(marker, metadata, references).expect("extended entity list");
        inventory.sketches[0] = Located::new(
            sketch,
            crate::record_identity::RecordTypeId::from_bytes(SKETCH_TYPE),
            cadmpeg_ir::identity_key!("segment"),
            2,
        );
        let parameter = crate::design::ReadParameter {
            id: cadmpeg_ir::design::ids::ParameterId::mint("inventor:test:parameter#4")
                .expect("parameter id"),
            owner: None,
            source_ordinal: 0,
            closure_ordinal: 0,
            name: "d0".into(),
            expression: "1".into(),
            dependencies: Vec::new(),
            dimension: crate::design::PmDcUnitDimension::Length,
            number: None,
            symbol: None,
            native_ref: "inventor:pmdc:parameter#segment-4".into(),
        };
        let arena = DecodeArena::new();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service())
            .expect("projection context");
        let projected = project(&ctx, &inventory, &[parameter]).expect("sketch projection");
        assert_eq!(projected.reads.constraints.len(), 1);
        let definition =
            json::to_value(&projected.reads.constraints[0].design.relation).expect("wire");
        assert_eq!(definition["kind"], "distance");
        assert_eq!(
            definition["value"]["doubled"].as_bool(),
            flagged.then_some(true)
        );
    }
}

#[test]
fn a_distance_to_an_axis_line_is_twice_the_distance() {
    let plain = distance_definition(&[]);
    assert_eq!(plain["kind"], "distance");
    assert!(plain["value"].get("doubled").is_none(), "{plain}");
    for axis in [&[7][..], &[3], &[7, 3]] {
        let definition = distance_definition(axis);
        assert_eq!(definition["kind"], "distance", "{definition}");
        assert_eq!(definition["value"]["doubled"], true, "{definition}");
        assert_eq!(definition["value"]["along"]["kind"], "aligned");
        assert_eq!(definition["value"]["value"]["kind"], "parameter");
        assert_eq!(
            definition["value"]["value"]["value"],
            "inventor:test:parameter#1"
        );
    }
}

#[test]
fn the_axis_line_flag_marks_only_lines() {
    let (inventory, _) = closed_square_inventory();
    let point = inventory
        .entities
        .iter()
        .find(|entity| matches!(entity.kind, PmDcSketchEntityKind::Point { .. }))
        .expect("square corner");
    let mut payload = PmDcSketchEntityPayload::clone(point);
    payload.entity_flags = AXIS_LINE_FLAG;
    assert!(!payload.is_axis_line());
}
