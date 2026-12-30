// SPDX-License-Identifier: Apache-2.0
use crate::records::feature::fillet_set::DesignFilletSetList;
use cadmpeg_core::serde_erase::json;

fn wire(sets: &serde_json::Value) -> serde_json::Value {
    cadmpeg_core::json!({"form": "compact", "rolling_ball_corner": true, "sets": sets})
}

fn set() -> serde_json::Value {
    cadmpeg_core::json!({
        "record_index": 283,
        "byte_offset": 35020,
        "frame_length": 93,
        "group_record_index": 284,
        "law": {"kind": "chordal", "chord_length_owner_record_index": 295},
        "tangency_weight_owner_record_index": 292,
        "tangent_chain": true
    })
}

#[test]
fn fillet_set_list_refuses_an_empty_set_run_and_unknown_keys() {
    assert!(json::from_value::<DesignFilletSetList>(wire(&cadmpeg_core::json!([]))).is_err());
    let mut extra = set();
    extra["radius"] = cadmpeg_core::json!(1.0);
    assert!(json::from_value::<DesignFilletSetList>(wire(&cadmpeg_core::json!([extra]))).is_err());
}

#[test]
fn a_set_list_takes_precedence_over_fixed_lanes() {
    use crate::records::feature::fillet_set::DesignFilletScope;
    let list: DesignFilletSetList = json::from_value(wire(&cadmpeg_core::json!([set()]))).unwrap();
    let fixed = json::from_value(cadmpeg_core::json!({"groups": [{
        "radii": [0.2], "radius_offsets": [2020], "radius_record_indexes": [202]
    }]}))
    .unwrap();
    let both = DesignFilletScope::admit(Some(fixed), Some(list.clone()));
    assert!(both.fixed.is_none());
    assert_eq!(both.sets, Some(list));
    let fixed = json::from_value(cadmpeg_core::json!({"groups": [{
        "radii": [0.2], "radius_offsets": [2020], "radius_record_indexes": [202]
    }]}))
    .unwrap();
    assert!(DesignFilletScope::admit(Some(fixed), None).fixed.is_some());
}

#[test]
fn a_set_list_with_an_unnamed_weight_keeps_the_fixed_lanes() {
    use crate::records::feature::fillet_set::DesignFilletScope;
    let unnamed = cadmpeg_core::json!({
        "record_index": 300, "byte_offset": 0, "frame_length": 80, "group_record_index": 100,
        "law": {"kind": "constant", "radius_owner_record_index": 20},
        "tangent_chain": true
    });
    let list: DesignFilletSetList =
        json::from_value(wire(&cadmpeg_core::json!([unnamed]))).unwrap();
    assert!(list.treating_sets().is_empty());
    let fixed = json::from_value(cadmpeg_core::json!({"groups": [{
        "radii": [0.2], "radius_offsets": [2020], "radius_record_indexes": [202]
    }]}))
    .unwrap();
    let both = DesignFilletScope::admit(Some(fixed), Some(list.clone()));
    assert!(both.fixed.is_some());
    assert_eq!(both.sets, Some(list));
}
