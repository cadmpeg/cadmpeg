use crate::records::sketch_placement::SketchPlacementMatrix;
use cadmpeg_core::serde_erase::json;
use serde::Deserialize;

fn rejects_transform<T: for<'de> Deserialize<'de>>(mut wire: serde_json::Value, field: &str) {
    wire[field] = json::to_value(SketchPlacementMatrix::IDENTITY).unwrap();
    let admitted = json::from_value::<T>(wire.clone());
    assert!(admitted.is_ok(), "valid matrix route: {:?}", admitted.err());
    let mut rows = SketchPlacementMatrix::IDENTITY.rows();
    rows[1][1] = 2.0;
    wire[field] = json::to_value(rows).unwrap();
    assert!(json::from_value::<T>(wire).is_err());
}

#[test]
fn placement_record_serde_routes_reject_unchecked_matrices() {
    use crate::records::{
        feature::{
            assembly::{DesignAssemblyOperandFrame, DesignAssemblySolvedFrame},
            assembly_features::DesignCopyPasteComponentOperation,
            coil::DesignCoilTransform,
            direct_face::DesignMoveOperation,
            primitives::{DesignSpherePrimitive, DesignTorusPrimitive},
            scope::{DesignJointOriginTransform, DesignWorkPlaneTransform},
        },
        topology::{
            construction::DesignConstructionOperandDualTransform,
            construction::DesignConstructionOperandTransform,
        },
    };
    rejects_transform::<DesignAssemblyOperandFrame>(
        cadmpeg_core::json!({
            "reference_record_index":1, "reference_offset":20, "transform_offset":40,
        }),
        "transform",
    );
    rejects_transform::<DesignAssemblySolvedFrame>(
        cadmpeg_core::json!({
            "reference_record_index":1, "reference_offset":20, "record_byte_offset":30,
            "class_tag":"123", "transform_offset":40,
        }),
        "transform",
    );
    rejects_transform::<DesignCoilTransform>(
        cadmpeg_core::json!({"transform_offset":40}),
        "transform",
    );
    rejects_transform::<DesignWorkPlaneTransform>(
        cadmpeg_core::json!({"work_plane_transform_offset":40}),
        "work_plane_transform",
    );
    rejects_transform::<DesignJointOriginTransform>(
        cadmpeg_core::json!({"joint_origin_transform_offset":40}),
        "joint_origin_transform",
    );
    rejects_transform::<DesignSpherePrimitive>(
        cadmpeg_core::json!({
            "transform_offset":40, "diameter":1.0, "diameter_record_index":1,
            "diameter_offset":200, "operation":"join", "operation_offset":220,
        }),
        "transform",
    );
    rejects_transform::<DesignTorusPrimitive>(
        cadmpeg_core::json!({
            "placement_record_index":3, "position":"on_center",
            "transform_offset":40, "major_diameter":2.0, "major_diameter_record_index":1,
            "major_diameter_offset":200, "minor_diameter":1.0, "minor_diameter_record_index":2,
            "minor_diameter_offset":208, "operation":"join", "operation_offset":220,
        }),
        "transform",
    );
    rejects_transform::<DesignMoveOperation>(
        cadmpeg_core::json!({
            "transform_offset":40, "transform_record_index":1, "form":1, "form_offset":20,
        }),
        "transform",
    );
    let single = cadmpeg_core::json!({
        "record_index":1, "byte_offset":0, "class_tag":"123", "transform_offset":22,
        "following_record_index":2, "following_byte_offset":152, "following_class_tag":"124",
    });
    rejects_transform::<DesignConstructionOperandTransform>(single, "transform");
    for field in ["first_transform", "second_transform"] {
        rejects_transform::<DesignConstructionOperandDualTransform>(
            cadmpeg_core::json!({
                "record_index":1, "byte_offset":0, "class_tag":"123",
                "first_transform":SketchPlacementMatrix::IDENTITY.rows(), "first_transform_offset":40,
                "second_transform":SketchPlacementMatrix::IDENTITY.rows(), "second_transform_offset":168,
            }),
            field,
        );
    }
    for field in ["source_transform", "copied_transform"] {
        rejects_transform::<DesignCopyPasteComponentOperation>(
            cadmpeg_core::json!({
                "relation_record_index":1,"source_occurrence_record_index":2,"copied_occurrence_record_index":3,
                "component_guid":"00000000-0000-0000-0000-000000000001",
                "source_occurrence_guid":"00000000-0000-0000-0000-000000000002",
                "copied_occurrence_guid":"00000000-0000-0000-0000-000000000003",
                "source_transform":SketchPlacementMatrix::IDENTITY.rows(),"source_transform_offset":40,
                "copied_transform":SketchPlacementMatrix::IDENTITY.rows(),"copied_transform_offset":168,
            }),
            field,
        );
    }
}

#[test]
fn a_native_placement_is_affine_and_invertible() {
    use crate::records::identity::DesignAffineTransform;
    use crate::records::sketch_relations::SketchGlyphTransform;

    let identity = SketchPlacementMatrix::IDENTITY.rows();
    let mut projective = identity;
    projective[3][3] = 2.0;
    let mut singular = identity;
    singular[2][2] = 0.0;
    assert!(DesignAffineTransform::try_from(identity).is_ok());
    assert!(SketchGlyphTransform::try_from(identity).is_ok());
    for rows in [projective, singular] {
        assert!(DesignAffineTransform::try_from(rows).is_err(), "{rows:?}");
        assert!(SketchGlyphTransform::try_from(rows).is_err(), "{rows:?}");
    }
}
