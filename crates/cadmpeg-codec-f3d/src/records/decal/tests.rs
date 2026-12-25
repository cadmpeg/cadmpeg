// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::serde_erase::json;

fn decal_wire_fixture() -> serde_json::Value {
    let base = cadmpeg_core::json!({
        "id": "decal", "scope_record_index": 23, "scope_layout": "compact", "asset_reference_offset": 222,
        "scope_code": 96, "scope_code_offset": 232, "target_group_record_index": 24,
        "target_group_reference_offset": 234, "asset_class_tag": "258", "asset_record_index": 17,
        "asset_byte_offset": 100, "asset_frame_length": 30, "asset_entity_suffix": 50,
        "asset_entity_reference_offset": 120, "name_class_tag": "279", "name_record_index": 18,
        "name_byte_offset": 130, "name_frame_length": 41, "asset_name": "mark.png", "asset_name_offset": 155
    });
    base
}

fn decal_image_fixture() -> super::DesignDecalImage {
    let mut wire = decal_wire_fixture();
    wire["id"] = cadmpeg_core::json!("f3d:native:decal#0");
    json::from_value(wire).unwrap()
}

#[test]
fn decal_image_borrowed_wire_matches_owned_wire_bytes() {
    let image = decal_image_fixture();
    let owned = super::DesignDecalImageWire::from(image.clone());
    assert_eq!(json::to_vec(&image).unwrap(), json::to_vec(&owned).unwrap());
}

#[test]
fn decal_image_native_retained_limit_refuses_before_record_clone() {
    let image = decal_image_fixture();
    crate::test_support::native_fixture::assert_borrowed_native_retained_limit(
        &image,
        "design_decal_images",
        &super::DECAL_IMAGE_CLONE_COUNT,
    );
}

#[test]
fn placement_normal_is_parallel_to_the_axes_within_the_tolerance() {
    let u = [1.0f64, 2.0, 0.5];
    let v = [-0.3f64, 0.4, 2.0];
    let cross = [3.8f64, -2.15, 1.0];
    let length = cross.iter().map(|value| value * value).sum::<f64>().sqrt();
    let unit = cross.map(|value| value / length);
    let u_length = u.iter().map(|value| value * value).sum::<f64>().sqrt();
    let in_plane = u.map(|value| value / u_length);
    let placement = |normal: [f64; 3], u_axis: [f64; 3]| {
        json::from_value::<crate::records::decal::DesignDecalPlacement>(cadmpeg_core::json!({
            "byte_offset": 40, "class_tag": "267", "vertex_count": 3, "ordinal": 1,
            "u_axis": u_axis, "v_axis": v, "flag_bytes": "010000",
            "scalar_separator": 1, "reference_separator": 1, "normal_gap": 4,
            "normal": normal, "origin": [1.0, 2.0, 0.0], "image_name": "mark",
            "triangle_index_count": 3
        }))
        .expect("placement wire")
    };
    let tilted = |degrees: f64| {
        let angle = degrees.to_radians();
        [0, 1, 2].map(|lane| angle.cos() * unit[lane] + angle.sin() * in_plane[lane])
    };
    assert!(placement(unit, u).normal_is_parallel_to_axes());
    assert!(placement(unit.map(|value| -value), u).normal_is_parallel_to_axes());
    assert!(placement(tilted(0.01), u).normal_is_parallel_to_axes());
    assert!(!placement(tilted(0.2), u).normal_is_parallel_to_axes());
    assert!(!placement(in_plane, u).normal_is_parallel_to_axes());
    assert!(!placement(unit, v).normal_is_parallel_to_axes());
}
