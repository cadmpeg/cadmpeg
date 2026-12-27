use crate::test_support::placement_construction::{placement, primitive_scope, reflected};
use cadmpeg_core::serde_erase::json;
use cadmpeg_f3d_native::records::feature::scope::{
    DesignFeatureKind, DesignParameterScope, DesignScopePayload,
};

fn scope() -> DesignParameterScope {
    let sphere = json::from_value(cadmpeg_core::json!({
        "placement_record_index": 255,
        "transform": [[1.0,0.0,0.0,0.0],[0.0,1.0,0.0,0.0],[0.0,0.0,1.0,0.0],[0.0,0.0,0.0,1.0]],
        "transform_offset": 20,
        "diameter": 1.7, "diameter_record_index": 259, "diameter_offset": 440,
        "operation": "new_body", "operation_offset": 20
    }))
    .unwrap();
    primitive_scope(
        "f3d:Design/BulkStream.dat:scope#1",
        DesignFeatureKind::SpherePrimitive,
        vec![251, 255, 259, 264],
        cadmpeg_f3d_native::records::feature::primitives::DesignSolidPrimitive::Sphere(sphere),
    )
}

#[test]
fn sphere_retains_dimensions_with_missing_duplicate_foreign_or_unusable_placement() {
    let mut foreign = placement();
    foreign.id = "f3d:Other/BulkStream.dat:placement#0".into();
    let mut unusable = placement();
    unusable.fields.matrix = None;
    unusable.fields.identity = None;
    for candidates in [
        vec![],
        vec![placement(), placement()],
        vec![foreign],
        vec![unusable],
        vec![reflected(placement())],
    ] {
        let mut scope = scope();
        let losses = super::bind(std::slice::from_mut(&mut scope), &candidates);
        assert_eq!(losses.len(), 1);
        assert_eq!(
            losses[0].code,
            crate::loss::F3dLossCode::SpherePlacementFrameAssumed
                .note("")
                .code
        );
        let DesignScopePayload::SpherePrimitive(Some(sphere)) = scope.payload() else {
            panic!()
        };
        assert_eq!(sphere.support_transform, None);
        assert_eq!(sphere.diameter.get(), 1.7);
        assert_eq!(
            sphere.transform,
            cadmpeg_f3d_native::records::sketch_placement::SketchPlacementMatrix::IDENTITY
        );
    }
}

#[test]
fn sphere_keeps_stored_frame_with_unresolved_flags_and_names_scalar_assumptions() {
    let mut placement = placement();
    placement.fields.inferred_x_axis.value = 1;
    placement.fields.z_flip.value = 1;
    let mut scope = scope();
    if let cadmpeg_f3d_native::records::feature::scope::DesignScopePayloadMut::SpherePrimitive(
        Some(sphere),
    ) = scope.payload_mut()
    {
        sphere.diameter_owner_assumed = true;
        sphere.diameter_source_assumed = true;
    }
    let losses = super::bind(std::slice::from_mut(&mut scope), &[placement]);
    assert_eq!(losses.len(), 3);
    for (loss, code) in losses.iter().zip([
        crate::loss::F3dLossCode::SpherePlacementFlagsAssumed,
        crate::loss::F3dLossCode::SphereDiameterOwnerAssumed,
        crate::loss::F3dLossCode::SphereDiameterSourceAssumed,
    ]) {
        assert_eq!(loss.code, code.note("").code);
    }
    let DesignScopePayload::SpherePrimitive(Some(sphere)) = scope.payload() else {
        panic!()
    };
    assert_eq!(sphere.support_transform.unwrap().value[2][3], 0.3);
}

#[test]
fn sphere_local_pose_assumptions_have_distinct_loss_codes() {
    use cadmpeg_f3d_native::records::feature::primitives::DesignSphereLocalFrameAssumption;
    for (assumption, code) in [
        (
            DesignSphereLocalFrameAssumption::Framing,
            crate::loss::F3dLossCode::SphereLocalMatrixFramingAssumed,
        ),
        (
            DesignSphereLocalFrameAssumption::Identity,
            crate::loss::F3dLossCode::SphereLocalFrameAssumed,
        ),
    ] {
        let mut scope = scope();
        if let cadmpeg_f3d_native::records::feature::scope::DesignScopePayloadMut::SpherePrimitive(
            Some(sphere),
        ) = scope.payload_mut()
        {
            sphere.local_frame_assumption = Some(assumption);
        }
        let losses = super::bind(std::slice::from_mut(&mut scope), &[placement()]);
        assert_eq!(losses.len(), 1);
        assert_eq!(losses[0].code, code.kind());
    }
}

#[test]
fn sphere_short_typed_prefix_has_a_distinct_loss_code() {
    let mut scope = scope();
    if let cadmpeg_f3d_native::records::feature::scope::DesignScopePayloadMut::SpherePrimitive(
        Some(sphere),
    ) = scope.payload_mut()
    {
        sphere.prefix_framing_assumed = true;
    }
    let losses = super::bind(std::slice::from_mut(&mut scope), &[placement()]);
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].code,
        crate::loss::F3dLossCode::SpherePrefixFramingAssumed.kind()
    );
}
