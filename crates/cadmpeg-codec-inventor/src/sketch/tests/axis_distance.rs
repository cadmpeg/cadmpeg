// SPDX-License-Identifier: Apache-2.0
//! Distance dimensions measured to an axis line.

use super::{closed_square_inventory, hinted_relation};
use crate::pmdc::{PmDcReference, PmDcReferenceList};
use crate::record_identity::Located;
use crate::sketch::project;
use crate::sketch::{PmDcSketchEntityKind, PmDcSketchEntityPayload, AXIS_LINE_FLAG, SKETCH_TYPE};
use crate::test_support::sketch_relations::as_distance;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_core::serde_erase::json;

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
