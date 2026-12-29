// SPDX-License-Identifier: Apache-2.0
//! Neutral identity builders derived from typed Fusion records.

use cadmpeg_f3d_native::ids::{
    derived, identity_key_component, length_prefixed, native_stream, neutral_feature_id_parts,
    neutral_parameter_id_of, occurrence_id, stream_scoped_key, DEFAULT_STREAM,
};
use cadmpeg_f3d_native::records::feature::combine::{
    DesignCombineExternalBodyIdentity, DesignCombineLegacyExternalBodyIdentity,
};
use cadmpeg_f3d_native::records::feature::{
    assembly::{DesignAssemblyAxialSelectorIdentity, DesignAssemblyLegacySelection},
    scope::DesignParameterScope,
};
use cadmpeg_f3d_native::records::mesh::{DesignRelaxedGuidText, OccurrenceIdentity};
use cadmpeg_f3d_native::records::{
    parameters::DesignParameter, sketch_placement::DesignSketchPlacement,
};

pub(crate) fn neutral_component_id(
    guid: &DesignRelaxedGuidText,
) -> cadmpeg_ir::ids::ProductDefinitionId {
    cadmpeg_ir::ids::ProductDefinitionId::compose(
        &cadmpeg_ir::identity_namespace!("f3d", "model", "component"),
        guid.identity_key(),
    )
}

pub(crate) fn neutral_component_occurrence_id(
    guid: &impl OccurrenceIdentity,
) -> cadmpeg_ir::ids::OccurrenceId {
    occurrence_id(guid.occurrence_identity_key())
}

pub(crate) fn stream_component_occurrence_id(
    stream: &str,
    key: &impl OccurrenceIdentity,
) -> cadmpeg_ir::ids::OccurrenceId {
    occurrence_id(stream_scoped_key(stream, key.occurrence_identity_key()))
}

pub(crate) fn stream_root_occurrence_id(
    stream: &str,
    context: &DesignRelaxedGuidText,
) -> cadmpeg_ir::ids::OccurrenceId {
    occurrence_id(stream_scoped_key(
        stream,
        cadmpeg_ir::identity_key!("root").dash(context.identity_key()),
    ))
}

pub(crate) fn neutral_root_occurrence_id(
    context_uuid: &DesignRelaxedGuidText,
) -> cadmpeg_ir::ids::OccurrenceId {
    occurrence_id(cadmpeg_ir::identity_key!("root").dash(context_uuid.identity_key()))
}

pub(crate) fn neutral_component_insert_occurrence_id(
    scope: &DesignParameterScope,
) -> cadmpeg_ir::ids::OccurrenceId {
    let key = cadmpeg_ir::identity_key!("component-insert-")
        .then(length_prefixed(
            native_stream(&scope.id).unwrap_or(DEFAULT_STREAM),
        ))
        .then(scope.feature_ordinal.get())
        .colon(scope.record_index);
    occurrence_id(key)
}

fn assembly_joint_key(
    scope: &DesignParameterScope,
) -> (
    cadmpeg_ir::ids::IdentityNamespace,
    cadmpeg_ir::ids::IdentityKey,
) {
    let (namespace, stream) = derived(
        native_stream(&scope.id).unwrap_or(DEFAULT_STREAM),
        cadmpeg_ir::identity_namespace!("f3d", "model", "joint"),
    );
    (namespace, length_prefixed(&stream).then(scope.record_index))
}

pub(crate) fn neutral_assembly_joint_id(
    scope: &DesignParameterScope,
) -> cadmpeg_ir::products::JointId {
    let (namespace, key) = assembly_joint_key(scope);
    cadmpeg_ir::products::JointId::compose(&namespace, key)
}

pub(crate) fn neutral_assembly_group_joint_id(
    scope: &DesignParameterScope,
    member: usize,
) -> cadmpeg_ir::products::JointId {
    let (namespace, key) = assembly_joint_key(scope);
    cadmpeg_ir::products::JointId::compose(
        &namespace,
        key.then(cadmpeg_ir::identity_key!("m")).then(member),
    )
}

pub(crate) fn neutral_feature_id(
    scope: &DesignParameterScope,
) -> cadmpeg_ir::design::ids::FeatureId {
    neutral_feature_id_parts(
        native_stream(&scope.id).unwrap_or(DEFAULT_STREAM),
        scope.source_kind_name(),
        scope.feature_ordinal.get(),
        scope.record_index,
    )
}

pub(crate) fn neutral_combine_external_body_id(
    identity: &DesignCombineExternalBodyIdentity,
) -> String {
    let (selector, document) = (identity.selector(), identity.document());
    let selector_asset = identity_key_component(selector.selector_asset_id.as_str());
    let selector_context = identity_key_component(selector.selector_context_id.as_str());
    let link_name = identity_key_component(&document.external_link_name);
    let property_key = document
        .external_version
        .as_ref()
        .map(|version| identity_key_component(version.property_key.value.as_str()))
        .unwrap_or_default();
    let version_urn = document
        .external_version
        .as_ref()
        .map(|version| identity_key_component(version.version_urn.value.as_str()))
        .unwrap_or_default();
    format!(
            "f3d:feature-input:body#combine-external:{}:{}:{}:{}:{}:{}:{}:{}:{}:{}:{}:{}:{}:{}:{}:{}:{}",
            selector_asset.len(), selector_asset, selector_context.len(), selector_context,
            selector.occurrence_reference, identity.external_body_reference(),
            document.external_segment, selector_asset.len(), selector_asset,
            link_name.len(), link_name, u8::from(document.external_version.is_some()),
            property_key.len(), property_key,
            u8::from(document.external_version.is_some()), version_urn.len(), version_urn,
        )
}

pub(crate) fn neutral_combine_legacy_external_body_id(
    identity: &DesignCombineLegacyExternalBodyIdentity,
) -> String {
    let selector_asset = identity_key_component(identity.selector_asset_id.as_str());
    let selector_context = identity_key_component(identity.selector_context_id.as_str());
    format!(
        "f3d:feature-input:body#combine-legacy-external:{}:{}:{}:{}:{}:{}:{}",
        selector_asset.len(),
        selector_asset,
        selector_context.len(),
        selector_context,
        identity.occurrence_reference,
        identity.browser_node_entity,
        identity.source_occurrence_identity,
    )
}

pub(crate) fn neutral_assembly_axial_object_id(
    identity: &DesignAssemblyAxialSelectorIdentity,
) -> String {
    let selector_asset = identity_key_component(
        &identity
            .selector
            .selector_asset_id
            .as_str()
            .to_ascii_lowercase(),
    );
    let selector_context = identity_key_component(
        &identity
            .selector
            .selector_context_id
            .as_str()
            .to_ascii_lowercase(),
    );
    let external_asset = identity_key_component(
        &identity
            .document
            .external_asset_id
            .as_str()
            .to_ascii_lowercase(),
    );
    let link_name = identity_key_component(&identity.document.external_link_name);
    let property_key = identity
        .document
        .external_version
        .as_ref()
        .map(|version| version.property_key.value.as_str())
        .map(|value| identity_key_component(&value.to_ascii_lowercase()))
        .unwrap_or_default();
    let version_urn = identity
        .document
        .external_version
        .as_ref()
        .map(|version| version.version_urn.value.as_str())
        .map(identity_key_component)
        .unwrap_or_default();
    format!(
        "f3d:feature-input:connector#assembly-axial:{}:{}:{}:{}:{}:{}:{}:{}:{}:{}:{}:{}:{}:{}:{}:{}",
        selector_asset.len(),
        selector_asset,
        selector_context.len(),
        selector_context,
        identity.external_object_reference,
        identity.document.external_segment,
        external_asset.len(),
        external_asset,
        link_name.len(),
        link_name,
        u8::from(identity.document.external_version.is_some()),
        property_key.len(),
        property_key,
        u8::from(identity.document.external_version.is_some()),
        version_urn.len(),
        version_urn,
    )
}

pub(crate) fn neutral_assembly_legacy_object_id(
    selection: &DesignAssemblyLegacySelection,
) -> String {
    let asset = identity_key_component(&selection.asset_id.as_str().to_ascii_lowercase());
    let context = identity_key_component(&selection.context_id.as_str().to_ascii_lowercase());
    let recipe = identity_key_component(&selection.recipe_id.to_ascii_lowercase());
    format!(
        "f3d:feature-input:connector#assembly-legacy:{}:{}:{}:{}:{}:{}:{}:{}",
        asset.len(),
        asset,
        context.len(),
        context,
        recipe.len(),
        recipe,
        selection.record_index,
        selection.recipe_record_index,
    )
}

pub(crate) fn neutral_parameter_id(
    parameter: &DesignParameter,
) -> cadmpeg_ir::design::ids::ParameterId {
    neutral_parameter_id_of(&parameter.id, parameter.record_index)
}

pub(crate) fn neutral_sketch_id(
    placement: &DesignSketchPlacement,
) -> cadmpeg_ir::design::ids::SketchId {
    let (namespace, key) = sketch_placement_parts(
        placement,
        cadmpeg_ir::identity_namespace!("f3d", "model", "sketch"),
    );
    cadmpeg_ir::design::ids::SketchId::compose(&namespace, key)
}

/// The sketch that an Extrude owns, in place of the Sketch that its profile
/// names and the design does not hold.
pub(crate) fn neutral_cap_sketch_id(
    scope: &DesignParameterScope,
) -> cadmpeg_ir::design::ids::SketchId {
    let (namespace, stream) = derived(
        native_stream(&scope.id).unwrap_or(DEFAULT_STREAM),
        cadmpeg_ir::identity_namespace!("f3d", "model", "sketch"),
    );
    let key = cadmpeg_ir::identity_key!("cap@")
        .then(scope.record_index)
        .with_prefix(&cadmpeg_ir::ids::IdentityKeyTail::percent_encode(&stream));
    cadmpeg_ir::design::ids::SketchId::compose(&namespace, key)
}

pub(crate) fn neutral_spatial_sketch_id(
    placement: &DesignSketchPlacement,
) -> cadmpeg_ir::design::ids::SpatialSketchId {
    let (namespace, key) = sketch_placement_parts(
        placement,
        cadmpeg_ir::identity_namespace!("f3d", "model", "spatial-sketch"),
    );
    cadmpeg_ir::design::ids::SpatialSketchId::compose(&namespace, key)
}

fn sketch_placement_parts(
    placement: &DesignSketchPlacement,
    namespace: cadmpeg_ir::ids::IdentityNamespace,
) -> (
    cadmpeg_ir::ids::IdentityNamespace,
    cadmpeg_ir::ids::IdentityKey,
) {
    let (namespace, stream) = derived(
        native_stream(&placement.id).unwrap_or(DEFAULT_STREAM),
        namespace,
    );
    let key = cadmpeg_ir::identity_key!("@")
        .then(placement.entity_id.suffix())
        .with_prefix(&cadmpeg_ir::ids::IdentityKeyTail::percent_encode(&stream));
    (namespace, key)
}

#[cfg(test)]
mod tests {
    use cadmpeg_core::serde_erase::json;
    use cadmpeg_f3d_native::ids::{
        neutral_parameter_id_parts, neutral_sketch_record_id, neutral_sketch_text_id, qualify,
    };

    #[test]
    fn a_record_of_an_archive_member_states_the_ids_that_the_merge_gives() {
        use cadmpeg_core::json;
        use cadmpeg_f3d_native::records::sketch_placement::DesignSketchPlacement;

        let stream = "f3d:FusionAssetName[Active]/Design1/BulkStream.dat";
        let key = "0574d3e0-934b-4a4e-a78b-7f54f53c2287.f3d/xref/b";
        let ids = |stream: &str| {
            let scope =
                cadmpeg_f3d_native::records::feature::scope::DesignParameterScope::try_empty(
                    &format!("{stream}:design-parameter-scope#10"),
                    cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind::AsBuilt,
                    10,
                )
                .unwrap();
            let placement: DesignSketchPlacement = json::from_value(json!({
                "id": format!("{stream}:sketch-placement#0"), "entity_id": "0_35",
                "byte_offset": 100, "class_tag": "305", "record_index": 5, "frame_length": 201,
                "transform": [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0],
                    [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]],
                "paired_class_tag": "306", "paired_byte_offset": 301
            }))
            .unwrap();
            let sketch = super::neutral_sketch_id(&placement);
            [
                super::neutral_feature_id(&scope).as_str().to_owned(),
                super::neutral_assembly_joint_id(&scope).as_str().to_owned(),
                super::neutral_assembly_group_joint_id(&scope, 12)
                    .as_str()
                    .to_owned(),
                neutral_parameter_id_parts(stream, 11).as_str().to_owned(),
                sketch.as_str().to_owned(),
                super::neutral_spatial_sketch_id(&placement)
                    .as_str()
                    .to_owned(),
                neutral_sketch_record_id(&sketch, 12).as_str().to_owned(),
                neutral_sketch_text_id(&sketch, 13).as_str().to_owned(),
            ]
        };
        let merged = ids(stream).map(|id| qualify(&id, key).unwrap());
        assert_eq!(ids(&qualify(stream, key).unwrap()), merged);
    }

    #[test]
    fn combine_external_body_ids_ignore_guid_case() {
        use cadmpeg_f3d_native::records::feature::combine::{
            DesignCombineExternalBodyIdentity, DesignCombineExternalBodyIdentityWire,
            DesignCombineLegacyExternalBodyIdentity, DesignExternalDocument,
            DesignExternalSelectorHead, DesignExternalVersion,
        };
        use cadmpeg_f3d_native::records::located::Located;

        let guid = |text: &str| text.to_owned().try_into().expect("GUID");
        let modern = |asset: &str, context: &str, ext_asset: &str, prop: &str| {
            DesignCombineExternalBodyIdentity::try_from(DesignCombineExternalBodyIdentityWire {
                selector: DesignExternalSelectorHead {
                    selector_asset_id: guid(asset),
                    selector_asset_id_offset: 44,
                    selector_context_id: guid(context),
                    selector_context_id_offset: 120,
                    occurrence_reference: 500,
                    occurrence_reference_offset: 205,
                },
                external_body_reference: 700,
                external_body_reference_offset: 220,
                document: DesignExternalDocument {
                    external_segment: 2,
                    external_segment_offset: 229,
                    external_asset_id: guid(ext_asset),
                    external_asset_id_offset: 237,
                    external_link_name: "component-body-link".into(),
                    external_link_name_offset: 314,
                    external_version: Some(DesignExternalVersion {
                        property_key: Located::new(guid(prop), 360),
                        version_urn: Located::new("urn:adsk.wipprod:fs.file:vf.AbC".into(), 440),
                    }),
                },
                tail_values: [0, 0],
                tail_value_offsets: [506, 518],
            })
            .unwrap()
        };
        let lower = modern(
            "11111111-aaaa-4111-8111-111111111111",
            "22222222-bbbb-4222-8222-222222222222",
            "11111111-aaaa-4111-8111-111111111111",
            "33333333-cccc-4333-8333-333333333333",
        );
        let upper = modern(
            "11111111-AAAA-4111-8111-111111111111",
            "22222222-BBBB-4222-8222-222222222222",
            "11111111-AAAA-4111-8111-111111111111",
            "33333333-CCCC-4333-8333-333333333333",
        );
        assert_eq!(
            super::neutral_combine_external_body_id(&lower),
            super::neutral_combine_external_body_id(&upper)
        );

        let legacy = |asset: &str, context: &str| DesignCombineLegacyExternalBodyIdentity {
            selector_asset_id: guid(asset),
            selector_asset_id_offset: 44,
            selector_context_id: guid(context),
            selector_context_id_offset: 120,
            occurrence_reference: 500,
            occurrence_reference_offset: 205,
            browser_node_entity: 303,
            browser_node_entity_offset: 220,
            source_occurrence_identity: 1,
            source_occurrence_identity_offset: 229,
            tail_values: [0, 0],
            tail_value_offsets: [285, 297],
        };
        assert_eq!(
            super::neutral_combine_legacy_external_body_id(&legacy(
                "11111111-aaaa-4111-8111-111111111111",
                "22222222-bbbb-4222-8222-222222222222",
            )),
            super::neutral_combine_legacy_external_body_id(&legacy(
                "11111111-AAAA-4111-8111-111111111111",
                "22222222-BBBB-4222-8222-222222222222",
            ))
        );
    }
}
