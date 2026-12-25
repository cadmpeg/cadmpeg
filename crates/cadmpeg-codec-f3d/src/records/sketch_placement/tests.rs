// SPDX-License-Identifier: Apache-2.0

use super::{DesignSketchPlacement, DesignSketchPlacementWire, SKETCH_PLACEMENT_CLONE_COUNT};
use crate::records::identity::DesignEntityId;
use cadmpeg_core::serde_erase::json;

fn placement(member: bool) -> DesignSketchPlacement {
    let (frame_length, paired_byte_offset, member_run_head) = if member {
        (34, 150, r#","member_run_head":true"#)
    } else {
        (201, 301, "")
    };
    serde_json::from_str(&format!(
        r#"{{"id":"f3d:native:sketch-placement#0","entity_id":"0_35","byte_offset":100,"class_tag":"305","record_index":5,"frame_length":{frame_length},"transform":[[1.0,0.0,0.0,0.0],[0.0,1.0,0.0,0.0],[0.0,0.0,1.0,0.0],[0.0,0.0,0.0,1.0]],"paired_class_tag":"306","paired_byte_offset":{paired_byte_offset}{member_run_head}}}"#
    ))
    .unwrap()
}

#[test]
fn sketch_placement_borrowed_wire_matches_owned_wire_bytes() {
    for record in [placement(false), placement(true)] {
        let owned = DesignSketchPlacementWire::from(record.clone());
        assert_eq!(
            json::to_vec(&record).unwrap(),
            json::to_vec(&owned).unwrap()
        );
    }
}

#[test]
fn null_reference_head_wire_preserves_its_matrix_and_extent() {
    let transform = [
        [1.0, 0.0, 0.0, 1.0],
        [0.0, 0.0, 1.0, 2.0],
        [0.0, -1.0, 0.0, 3.0],
        [0.0, 0.0, 0.0, 1.0],
    ];
    let mut wire = json::to_value(placement(true)).unwrap();
    wire["frame_length"] = cadmpeg_core::json!(152);
    wire["transform"] = cadmpeg_core::json!(transform);
    wire["transform_offset"] = cadmpeg_core::json!(122);
    wire["paired_byte_offset"] = cadmpeg_core::json!(50);
    let record: DesignSketchPlacement = json::from_value(wire.clone()).unwrap();
    assert_eq!(record.frame_length(), 152);
    assert_eq!(*record.transform(), transform);
    assert_eq!(json::to_value(&record).unwrap(), wire);
    assert_eq!(
        json::to_vec(&record).unwrap(),
        json::to_vec(&DesignSketchPlacementWire::from(record)).unwrap()
    );
}

#[test]
fn sketch_placement_native_retained_limit_refuses_before_record_clone() {
    let record = placement(true);
    crate::test_support::native_fixture::assert_borrowed_native_retained_limit(
        &record,
        "design_sketch_placements",
        &SKETCH_PLACEMENT_CLONE_COUNT,
    );
}

#[test]
fn sketch_visibility_collection_wire_requires_omission_or_a_positive_identity() {
    let mut visibility =
        super::DesignSketchVisibility::new(std::num::NonZeroU32::new(2).unwrap(), 30, false)
            .unwrap();
    visibility.ordinal_collection = std::num::NonZeroU64::new(300);
    let wire = json::to_value(visibility).unwrap();
    assert_eq!(
        json::from_value::<super::DesignSketchVisibility>(wire.clone()).unwrap(),
        visibility
    );
    let mut omitted = wire.clone();
    omitted
        .as_object_mut()
        .unwrap()
        .remove("ordinal_collection");
    assert!(json::from_value::<super::DesignSketchVisibility>(omitted)
        .unwrap()
        .ordinal_collection
        .is_none());
    for invalid in [serde_json::Value::Null, cadmpeg_core::json!(0)] {
        let mut invalid_wire = wire.clone();
        invalid_wire["ordinal_collection"] = invalid;
        assert!(json::from_value::<super::DesignSketchVisibility>(invalid_wire).is_err());
    }
}

#[test]
fn sketch_visibility_sketch_flag_wire_reads_back() {
    let mut visibility =
        super::DesignSketchVisibility::new(std::num::NonZeroU32::new(2).unwrap(), 30, false)
            .unwrap();
    let cleared = json::to_value(visibility).unwrap();
    assert!(cleared.get("sketch_flag").is_none());
    assert!(
        !json::from_value::<super::DesignSketchVisibility>(cleared)
            .unwrap()
            .sketch_flag
    );
    visibility.sketch_flag = true;
    let wire = json::to_value(visibility).unwrap();
    assert_eq!(wire["sketch_flag"], cadmpeg_core::json!(true));
    let read = json::from_value::<super::DesignSketchVisibility>(wire).unwrap();
    assert!(read.sketch_flag);
    assert_eq!(read, visibility);
}

#[test]
fn sketch_placement_display_name_wire_validates_non_blank_non_control_bounds() {
    let mut record = placement(false);
    record.display_name = Some("MountingHoles".into());
    let valid = json::to_value(&record).unwrap();
    assert_eq!(
        json::from_value::<DesignSketchPlacement>(valid.clone())
            .unwrap()
            .display_name
            .as_deref(),
        Some("MountingHoles")
    );
    for bad in ["", "   ", "Bad\nName", &"x".repeat(257)] {
        let mut invalid = valid.clone();
        invalid["display_name"] = cadmpeg_core::json!(bad);
        assert!(json::from_value::<DesignSketchPlacement>(invalid).is_err());
    }
}

#[test]
fn a_repeated_sketch_has_no_sole_placement() {
    let at = |stream: &str, prefix: &str| DesignSketchPlacement {
        id: format!("f3d:{stream}:placement#1"),
        entity_id: DesignEntityId::from_parts(prefix, 42),
        ..placement(false)
    };
    let placements = [at("A", "0"), at("A", "1"), at("B", "0")];
    let entity = DesignEntityId::from_parts("0", 42);
    let of_sketch = |placements| {
        DesignSketchPlacement::sole_of_sketch(placements, "f3d:A", &entity)
            .map(|placement| placement.id.as_str())
    };
    assert_eq!(of_sketch(&placements), Some("f3d:A:placement#1"));
    assert!(DesignSketchPlacement::sole_of_suffix(&placements, "f3d:A", 42).is_none());
    assert!(DesignSketchPlacement::sole_of_suffix(&placements, "f3d:B", 42).is_some());
    assert_eq!(of_sketch(&[at("A", "0"), at("A", "0")]), None);
}
