// SPDX-License-Identifier: Apache-2.0
//! Neutral identity builders derived from typed Fusion records.

use crate::ids::{
    derived, identity_key_component, length_prefixed, native_stream, neutral_feature_id_parts,
    neutral_parameter_id_of, occurrence_id, stream_scoped_key, DEFAULT_STREAM,
};
use crate::records::feature::combine::{
    DesignCombineExternalBodyIdentity, DesignCombineLegacyExternalBodyIdentity,
};
use crate::records::feature::{
    assembly::{DesignAssemblyAxialSelectorIdentity, DesignAssemblyLegacySelection},
    scope::DesignParameterScope,
};
use crate::records::mesh::{DesignRelaxedGuidText, OccurrenceIdentity};
use crate::records::{parameters::DesignParameter, sketch_placement::DesignSketchPlacement};

/// Neutral local component definition projected from its stable Design GUID.
pub(crate) fn neutral_component_id(
    guid: &DesignRelaxedGuidText,
) -> cadmpeg_ir::ids::ProductDefinitionId {
    cadmpeg_ir::ids::ProductDefinitionId::compose(
        &cadmpeg_ir::identity_namespace!("f3d", "model", "component"),
        guid.identity_key(),
    )
}

/// Neutral local occurrence projected from its stable Design occurrence key.
pub(crate) fn neutral_component_occurrence_id(
    guid: &impl OccurrenceIdentity,
) -> cadmpeg_ir::ids::OccurrenceId {
    occurrence_id(guid.occurrence_identity_key())
}

/// Neutral occurrence whose native key also occurs in another Design stream.
pub(crate) fn stream_component_occurrence_id(
    stream: &str,
    key: &impl OccurrenceIdentity,
) -> cadmpeg_ir::ids::OccurrenceId {
    occurrence_id(stream_scoped_key(stream, key.occurrence_identity_key()))
}

/// Neutral root occurrence for a context shared by several Design streams.
pub(crate) fn stream_root_occurrence_id(
    stream: &str,
    context: &DesignRelaxedGuidText,
) -> cadmpeg_ir::ids::OccurrenceId {
    occurrence_id(stream_scoped_key(
        stream,
        cadmpeg_ir::identity_key!("root").dash(context.identity_key()),
    ))
}

/// Neutral root occurrence of a Design stream, keyed by the root component's
/// naming-space UUID.
pub(crate) fn neutral_root_occurrence_id(
    context_uuid: &DesignRelaxedGuidText,
) -> cadmpeg_ir::ids::OccurrenceId {
    occurrence_id(cadmpeg_ir::identity_key!("root").dash(context_uuid.identity_key()))
}

/// Neutral occurrence identity for an external component-insert scope whose
/// target document is not present in the container.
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

/// The joint namespace and the key of the joint that `scope` states.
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

/// Neutral assembly-joint key projected from one Design parameter scope.
pub(crate) fn neutral_assembly_joint_id(
    scope: &DesignParameterScope,
) -> cadmpeg_ir::products::JointId {
    let (namespace, key) = assembly_joint_key(scope);
    cadmpeg_ir::products::JointId::compose(&namespace, key)
}

/// The joint that ties rigid-group member `member` (2 or more) to the group's
/// first member.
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

/// The neutral feature key for a parameter `scope`.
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

/// Feature-input-local body key for one complete external `Combine` selector path.
pub(crate) fn neutral_combine_external_body_id(
    identity: &DesignCombineExternalBodyIdentity,
) -> String {
    let selector_asset = identity_key_component(identity.selector_asset_id().as_str());
    let selector_context = identity_key_component(identity.selector_context_id().as_str());
    let external_asset = identity_key_component(identity.external_asset_id().as_str());
    let link_name = identity_key_component(identity.external_link_name());
    let property_key = identity
        .external_version()
        .map(|version| identity_key_component(version.property_key.value.as_str()))
        .unwrap_or_default();
    let version_urn = identity
        .external_version()
        .map(|version| identity_key_component(version.version_urn.value.as_str()))
        .unwrap_or_default();
    format!(
            "f3d:feature-input:body#combine-external:{}:{}:{}:{}:{}:{}:{}:{}:{}:{}:{}:{}:{}:{}:{}:{}:{}",
            selector_asset.len(), selector_asset, selector_context.len(), selector_context,
            identity.occurrence_reference(), identity.external_body_reference(),
            identity.external_segment(), external_asset.len(), external_asset,
            link_name.len(), link_name, u8::from(identity.external_version().is_some()),
            property_key.len(), property_key,
            u8::from(identity.external_version().is_some()), version_urn.len(), version_urn,
        )
}

/// Feature-input-local body key for one complete legacy external `Combine`
/// selector path.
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

/// Feature-input-local connector key for one pathless axial assembly selector.
pub(crate) fn neutral_assembly_axial_object_id(
    identity: &DesignAssemblyAxialSelectorIdentity,
) -> String {
    let selector_asset =
        identity_key_component(&identity.selector_asset_id.as_str().to_ascii_lowercase());
    let selector_context =
        identity_key_component(&identity.selector_context_id.as_str().to_ascii_lowercase());
    let external_asset =
        identity_key_component(&identity.external_asset_id.as_str().to_ascii_lowercase());
    let link_name = identity_key_component(&identity.external_link_name);
    let property_key = identity
        .external_version
        .as_ref()
        .map(|version| version.property_key.value.as_str())
        .map(|value| identity_key_component(&value.to_ascii_lowercase()))
        .unwrap_or_default();
    let version_urn = identity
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
        identity.external_segment,
        external_asset.len(),
        external_asset,
        link_name.len(),
        link_name,
        u8::from(identity.external_version.is_some()),
        property_key.len(),
        property_key,
        u8::from(identity.external_version.is_some()),
        version_urn.len(),
        version_urn,
    )
}

/// Feature-input-local connector key for one direct legacy `As-built` face
/// selection.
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

/// The neutral parameter key for a design `parameter`.
pub(crate) fn neutral_parameter_id(
    parameter: &DesignParameter,
) -> cadmpeg_ir::design::ids::ParameterId {
    neutral_parameter_id_of(&parameter.id, parameter.record_index)
}

/// The neutral planar-sketch key for a sketch `placement`.
pub(crate) fn neutral_sketch_id(
    placement: &DesignSketchPlacement,
) -> cadmpeg_ir::design::ids::SketchId {
    let (namespace, key) = sketch_placement_parts(
        placement,
        cadmpeg_ir::identity_namespace!("f3d", "model", "sketch"),
    );
    cadmpeg_ir::design::ids::SketchId::compose(&namespace, key)
}

/// The neutral spatial-sketch key for a sketch `placement`.
pub(crate) fn neutral_spatial_sketch_id(
    placement: &DesignSketchPlacement,
) -> cadmpeg_ir::design::ids::SpatialSketchId {
    let (namespace, key) = sketch_placement_parts(
        placement,
        cadmpeg_ir::identity_namespace!("f3d", "model", "spatial-sketch"),
    );
    cadmpeg_ir::design::ids::SpatialSketchId::compose(&namespace, key)
}

/// The namespace and key of a sketch or spatial-sketch placement: the
/// placement's stream, escaped, joined to its entity suffix by `@`.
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
    use crate::ids::{
        neutral_parameter_id_parts, neutral_sketch_record_id, neutral_sketch_text_id, qualify,
    };
    use cadmpeg_core::serde_erase::json;

    /// The merge qualifies the neutral ids of an archive member with the key
    /// of the member, and a record of the merged namespace states the same
    /// ids.
    #[test]
    fn a_record_of_an_archive_member_states_the_ids_that_the_merge_gives() {
        use crate::records::sketch_placement::DesignSketchPlacement;
        use cadmpeg_core::json;

        let stream = "f3d:FusionAssetName[Active]/Design1/BulkStream.dat";
        let key = "0574d3e0-934b-4a4e-a78b-7f54f53c2287.f3d/xref/b";
        let ids = |stream: &str| {
            let scope = crate::records::feature::scope::DesignParameterScope::empty(
                &format!("{stream}:design-parameter-scope#10"),
                crate::records::feature::scope::DesignFeatureKind::AsBuilt,
                10,
            );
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
}
