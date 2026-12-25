// SPDX-License-Identifier: Apache-2.0

use crate::writer::{archive_body_len, archive_final_size, native_i32_count, wire_index};
use cadmpeg_ir::math::Point3;

#[test]
fn admitted_native_counts_outside_i32_lanes_are_writer_limits() {
    let count = usize::try_from(i32::MAX).expect("i32 fits usize") + 1;
    let count_error = native_i32_count(count, "NURBS count exceeds native lane".into())
        .expect_err("the native lane is signed 32-bit");
    let index_error = wire_index(count).expect_err("the native index lane is signed 32-bit");
    assert!(matches!(
        count_error,
        cadmpeg_core::CodecError::NotImplemented(_)
    ));
    assert!(matches!(
        index_error,
        cadmpeg_core::CodecError::NotImplemented(_)
    ));
}

#[test]
fn admitted_archive_sizes_outside_native_lanes_are_writer_limits() {
    let body_error = archive_body_len(u64::MAX).expect_err("the body lane is signed 64-bit");
    let size_error =
        archive_final_size(u64::MAX).expect_err("the final size must include a footer");
    assert!(matches!(
        body_error,
        cadmpeg_core::CodecError::NotImplemented(_)
    ));
    assert!(matches!(
        size_error,
        cadmpeg_core::CodecError::NotImplemented(_)
    ));
}

#[test]
fn name_with_null_character_is_written_up_to_it_and_named() {
    let mut ir = super::polygon_sheet(&[
        Point3::new(0.0, 0.0, 0.0),
        Point3::new(1.0, 0.0, 0.0),
        Point3::new(0.0, 1.0, 0.0),
    ]);
    ir.geometry.bodies[0].name = Some("left\0right".into());
    let body = ir.geometry.bodies[0].id.as_str().to_owned();
    let (written, losses) = super::written(&ir);
    assert_eq!(written.geometry.bodies.len(), 1);
    assert_eq!(written.geometry.bodies[0].name.as_deref(), Some("left"));
    assert!(
        losses
            .iter()
            .any(|loss| loss.starts_with("rhino/writer.attributes-omitted") && loss.contains(&body)),
        "{losses:?}"
    );
}

/// Sets `field` on the first record of the decoded `rhino` arena `arena` and
/// returns the identity of that record.
fn set_first_record_field(
    decoded: &mut cadmpeg_test_support::EditableDecodeResult,
    arena: &str,
    what: &str,
    field: &str,
    value: serde_json::Value,
) -> String {
    let mut ir = decoded.ir_mut();
    let records = ir
        .native
        .namespace_any_mut(cadmpeg_ir::codec_id!("rhino"))
        .arenas_mut()
        .get_mut(arena)
        .unwrap_or_else(|| panic!("decoded {what}"));
    let original = records
        .first()
        .unwrap_or_else(|| panic!("decoded {what} record"));
    let id = original.id().to_string();
    let mut fields = original.fields().unwrap().clone();
    fields.insert(field.into(), value);
    records[0] = cadmpeg_ir::NativeRecord::new(
        cadmpeg_ir::ids::Identity::new(id.clone()).expect("valid identity"),
        fields,
    )
    .expect("valid native identity");
    id
}

#[test]
fn nonempty_user_string_presentation_is_omitted_and_named() {
    let mut decoded = super::decoded_point("cadir:model:point#user-strings");
    let omitted = set_first_record_field(
        &mut decoded,
        "object_presentation",
        "object presentation",
        "user_strings",
        cadmpeg_core::json!([{ "key": "name", "value": "value" }]),
    );
    super::assert_record_omitted(&decoded, &omitted);
}

#[test]
fn nonempty_mesh_modifier_presentation_is_omitted_and_named() {
    let mut decoded = super::decoded_point("cadir:model:point#mesh-modifiers");
    let omitted = set_first_record_field(
        &mut decoded,
        "object_presentation",
        "object presentation",
        "mesh_modifiers",
        cadmpeg_core::json!({ "displacement": { "on": true } }),
    );
    super::assert_record_omitted(&decoded, &omitted);
}

#[test]
fn nonempty_layer_per_viewport_settings_are_omitted_and_named() {
    let mut decoded = super::decoded_point("cadir:model:point#layer-settings");
    let omitted = set_first_record_field(
        &mut decoded,
        "layers",
        "layer presentation",
        "per_viewport_settings",
        cadmpeg_core::json!([{
            "viewport_uuid": "01020304-0506-0708-090a-0b0c0d0e0f10",
            "settings_mask": 3,
            "color": "0a141e28"
        }]),
    );
    super::assert_record_omitted(&decoded, &omitted);
}
