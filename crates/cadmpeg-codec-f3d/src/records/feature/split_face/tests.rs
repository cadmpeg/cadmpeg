use super::{DesignSplitFaceDirectionReference, DesignSplitFaceOperation};
use cadmpeg_core::serde_erase::json;

#[test]
fn split_face_optional_wire_fields_use_omission_and_nullable_references() {
    let wire = cadmpeg_core::json!({"method_offset": 19, "direction_reference": {"kind": "null"}});
    let value: DesignSplitFaceOperation = json::from_value(wire.clone()).unwrap();
    assert_eq!(
        json::to_value(value).unwrap(),
        cadmpeg_core::json!({
            "method_offset": 19, "direction_reference": {"kind": "null"}, "inputs_complete": false
        })
    );
    for field in ["control", "carrier_frame", "direction", "input_count"] {
        let mut invalid = wire.clone();
        invalid[field] = serde_json::Value::Null;
        assert!(json::from_value::<DesignSplitFaceOperation>(invalid)
            .unwrap_err()
            .to_string()
            .contains(field));
    }
    let reference = cadmpeg_core::json!({"kind":"local","target":{"value":55,"offset":22},"inline_type_guid":null});
    assert!(json::from_value::<DesignSplitFaceDirectionReference>(reference.clone()).is_ok());
    let mut missing = reference;
    missing.as_object_mut().unwrap().remove("inline_type_guid");
    assert!(json::from_value::<DesignSplitFaceDirectionReference>(missing).is_err());
}
