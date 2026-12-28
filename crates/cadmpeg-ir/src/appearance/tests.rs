// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::serde_erase::json;

#[test]
fn occurrence_and_record_targets_and_a_bindings_native_ref_read_back() {
    use crate::appearance::{AppearanceBinding, AppearanceTarget};
    use cadmpeg_core::decode::ResourceLimits;
    use cadmpeg_core::json;
    use serde_json::Value;

    let read = |wire: &Value| {
        crate::design::read::from_str::<AppearanceBinding>(
            &wire.to_string(),
            &ResourceLimits::desktop(),
        )
    };
    for target in [
        json!({"kind": "occurrence", "value": "test:model:occurrence#1"}),
        json!({"kind": "record", "value": {"arena": "point_clouds", "id": "test:model:cloud#1"}}),
    ] {
        let wire = json!({
            "id": "test:model:appearance-binding#1",
            "target": {"entity": target},
            "appearance": "test:model:appearance#1",
            "channels": {},
            "native_ref": "test:native:record#1"
        });
        let binding = read(&wire).unwrap();
        assert!(matches!(
            binding.target.entity,
            AppearanceTarget::Occurrence(_) | AppearanceTarget::Record { .. }
        ));
        assert_eq!(json::to_value(&binding).unwrap(), wire);
        let mut null_ref = wire.clone();
        null_ref["native_ref"] = Value::Null;
        assert!(read(&null_ref).is_err());
    }
    assert!(read(&json!({
        "id": "test:model:appearance-binding#1",
        "target": {"entity": {"kind": "record", "value": {"arena": "", "id": "x"}}},
        "appearance": "test:model:appearance#1",
        "channels": {}
    }))
    .is_err());
}

#[test]
fn a_binding_states_its_precedence_and_a_definition_target_by_name() {
    use super::{AppearanceBinding, AppearanceTarget};
    use crate::design::configuration::AppearancePrecedence;
    let wire = cadmpeg_core::json!({
        "id": "test:model:appearance-binding#1",
        "target": {"entity": {"kind": "definition", "value": "test:model:product#assembly"}},
        "appearance": "test:model:appearance#1",
        "precedence": "outer",
        "channels": {},
    });
    let binding: AppearanceBinding = json::from_value(wire.clone()).unwrap();
    assert_eq!(binding.precedence, Some(AppearancePrecedence::Outer));
    assert_eq!(
        binding.target.entity,
        AppearanceTarget::Definition("test:model:product#assembly".try_into().unwrap())
    );
    assert_eq!(json::to_value(&binding).unwrap(), wire);

    let mut nearest = wire.clone();
    nearest["precedence"] = cadmpeg_core::json!("nearest");
    let binding: AppearanceBinding = json::from_value(nearest).unwrap();
    assert_eq!(binding.precedence, Some(AppearancePrecedence::Nearest));

    let mut unstated = wire.clone();
    unstated.as_object_mut().unwrap().remove("precedence");
    let binding: AppearanceBinding = json::from_value(unstated.clone()).unwrap();
    assert_eq!(binding.precedence, None);
    assert_eq!(json::to_value(&binding).unwrap(), unstated);

    for refused in [serde_json::Value::Null, cadmpeg_core::json!("closest")] {
        let mut wire = wire.clone();
        wire["precedence"] = refused;
        assert!(json::from_value::<AppearanceBinding>(wire).is_err());
    }
}

#[test]
fn an_arrangement_appearance_states_its_precedence_with_its_appearance() {
    use crate::design::configuration::ArrangementAppearance;
    let path = cadmpeg_core::json!([{"occurrence": {"kind": "occurrence", "value": "test:model:occurrence#0"}}]);
    let wire = cadmpeg_core::json!({
        "path": path,
        "appearance": {"appearance": "test:model:appearance#1", "precedence": "outer"},
    });
    let read: ArrangementAppearance = json::from_value(wire.clone()).unwrap();
    assert_eq!(
        read.appearance
            .as_ref()
            .map(|appearance| appearance.precedence),
        Some(crate::design::configuration::AppearancePrecedence::Outer)
    );
    assert_eq!(json::to_value(&read).unwrap(), wire);

    let transparency_only = cadmpeg_core::json!({"path": path, "transparency": 0.5});
    let read: ArrangementAppearance = json::from_value(transparency_only).unwrap();
    assert!(read.appearance.is_none());

    let bare = cadmpeg_core::json!({"path": path, "appearance": "test:model:appearance#1"});
    assert!(json::from_value::<ArrangementAppearance>(bare).is_err());
    let unordered = cadmpeg_core::json!({"path": path, "appearance": {"appearance": "test:model:appearance#1"}});
    assert!(json::from_value::<ArrangementAppearance>(unordered).is_err());
}

#[test]
fn unstated_texture_controls_are_omitted_and_null_is_refused() {
    use crate::appearance::{BumpMap, TextureMap2d};

    let mapping = cadmpeg_core::json!({});
    let read = json::from_value::<TextureMap2d>(mapping.clone()).unwrap();
    assert_eq!(json::to_value(read).unwrap(), mapping);
    for key in [
        "map_channel",
        "uvw_source",
        "u_offset",
        "v_offset",
        "u_scale",
        "v_scale",
        "rotation",
        "repeat_u",
        "repeat_v",
        "real_world_offset_x",
        "real_world_offset_y",
        "real_world_scale_x",
        "real_world_scale_y",
    ] {
        let mut invalid = mapping.clone();
        invalid[key] = serde_json::Value::Null;
        assert!(json::from_value::<TextureMap2d>(invalid).is_err(), "{key}");
    }
    let bump = cadmpeg_core::json!({"normal_map": true});
    let read = json::from_value::<BumpMap>(bump.clone()).unwrap();
    assert_eq!(json::to_value(read).unwrap(), bump);
    for key in ["normal_map", "depth", "normal_scale"] {
        let mut invalid = bump.clone();
        invalid[key] = serde_json::Value::Null;
        assert!(json::from_value::<BumpMap>(invalid).is_err(), "{key}");
    }
}

#[test]
fn decompose_uv_linear_preserves_first_column_and_signed_area() {
    use super::decompose_uv_linear;
    let (scale, rotation, exact) = decompose_uv_linear([3.0, 4.0], [-8.0, 6.0], 1e-12);
    assert!(exact);
    assert!((scale[0] - 5.0).abs() <= 1e-12);
    assert!((scale[1] - 10.0).abs() <= 1e-12);
    assert!((rotation - 4.0_f64.atan2(3.0)).abs() <= 1e-12);

    let (scale, rotation, exact) = decompose_uv_linear([2.0, 0.0], [1.0, 3.0], 1e-12);
    assert!(!exact);
    assert!((scale[0] - 2.0).abs() <= 1e-12);
    assert!((scale[1] - 3.0).abs() <= 1e-12);
    assert!((scale[0] * scale[1] - 6.0).abs() <= 1e-12);
    assert!(rotation.abs() <= 1e-12);

    let (scale, _, exact) = decompose_uv_linear([1.0, 0.0], [0.0, -2.0], 1e-12);
    assert!(exact);
    assert!((scale[1] + 2.0).abs() <= 1e-12);
}
