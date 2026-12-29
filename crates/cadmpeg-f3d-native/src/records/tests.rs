// SPDX-License-Identifier: Apache-2.0

use crate::native::test_support::assert_native_arena_preserves;

mod graphics;
mod placement_matrix;

#[test]
fn sketch_relation_runs_reject_partial_resolution_and_preserve_atomic_binding() {
    use crate::records::sketch_relations::{
        SketchRelationMembers, SketchRelationOperand, SketchRelationReturnMembers,
    };
    let unresolved = SketchRelationMembers::from_indices([(1, 25, 3), (2, 40, 5)]).unwrap();
    let mut resolved = unresolved.clone();
    resolved.resolve(|record_index| SketchRelationOperand::Record { record_index });
    for (row, (index, offset, ordinal)) in resolved.iter().zip([(1, 25, 3), (2, 40, 5)]) {
        assert_eq!(row.reference.record_index(), index);
        assert_eq!(
            row.reference.resolved(),
            Some(&SketchRelationOperand::Record {
                record_index: index
            })
        );
        assert_eq!((row.offset, row.relation_ordinal), (offset, Some(ordinal)));
    }
    assert!(
        SketchRelationMembers::try_from(vec![unresolved[0].clone(), resolved[1].clone()]).is_err()
    );
    assert!(
        SketchRelationMembers::try_from(vec![resolved[0].clone(), unresolved[1].clone()]).is_err()
    );
    let unresolved_return = SketchRelationReturnMembers::from_indices([(2, 60), (1, 75)]).unwrap();
    let mut resolved_return = unresolved_return.clone();
    resolved_return.resolve(|record_index| SketchRelationOperand::Record { record_index });
    assert!(SketchRelationReturnMembers::try_from(vec![
        unresolved_return[0].clone(),
        resolved_return[1].clone()
    ])
    .is_err());
    assert!(SketchRelationReturnMembers::try_from(vec![
        resolved_return[0].clone(),
        unresolved_return[1].clone()
    ])
    .is_err());
    let mut interrupted = unresolved.clone();
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        interrupted.resolve(|record_index| {
            assert_ne!(record_index, 2, "interrupt the second resolution");
            SketchRelationOperand::Record { record_index }
        });
    }));
    assert!(result.is_err());
    assert_eq!(interrupted, unresolved);
    let mut interrupted_return = unresolved_return.clone();
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        interrupted_return.resolve(|record_index| {
            assert_ne!(record_index, 1, "interrupt the second resolution");
            SketchRelationOperand::Record { record_index }
        });
    }));
    assert!(result.is_err());
    assert_eq!(interrupted_return, unresolved_return);
}

#[test]
fn null_locus_arena_preserves_base_wire_fields_and_order() {
    let entry = r#"{"id":"f3d:test:dimension-locus-pair#0","companion_record_index":1,"governing_companion_record_index":2,"byte_offset":10,"class_tag":"274","record_index":3,"frame_length":80,"null_reference_offset":35,"null_role":0,"null_role_offset":45,"geometry_record_index":41,"geometry_reference_offset":50,"geometry_role":1,"geometry_role_offset":60,"paired_class_tag":"273","paired_byte_offset":90}"#;
    let wire = format!(r#"{{"design_dimension_null_locus_pairs":[{entry}]}}"#);
    let native: crate::native::F3dNative = serde_json::from_str(&wire).unwrap();
    assert_native_arena_preserves::<crate::records::dimension_null_locus_wire::Wire>(
        &native,
        "design_dimension_null_locus_pairs",
        entry,
    );
}

#[test]
fn a_sketch_relation_locates_every_reference() {
    use crate::records::sketch_relations::SketchRelation;

    let wire = cadmpeg_core::json!({
        "id": "f3d:test:sketch-relation#0", "record_index": 1, "class_tag": "274",
        "byte_offset": 0, "state_offset": 20, "owner_reference": 9,
        "owner_reference_offset": 30, "auxiliary_references": [],
        "auxiliary_reference_offsets": [],
        "members": [3, 4], "member_offsets": [40, 50], "state": 1,
        "entity_genesis": null, "pattern": null,
        "return_members": [4, 3], "return_member_offsets": [60, 70],
        "raw_bytes": cadmpeg_ir::native::bytes::NativeBytes::from([0u8; 80].to_vec())
    });
    cadmpeg_core::serde_erase::json::from_value::<SketchRelation>(wire.clone()).unwrap();
    for column in [
        "member_offsets",
        "return_member_offsets",
        "owner_reference_offset",
    ] {
        let mut missing = wire.clone();
        if let Some(fields) = missing.as_object_mut() {
            fields.remove(column);
        }
        assert!(
            cadmpeg_core::serde_erase::json::from_value::<SketchRelation>(missing).is_err(),
            "{column}"
        );
    }
}
