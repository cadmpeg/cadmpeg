// SPDX-License-Identifier: Apache-2.0
//! Neutral identity builders derived from typed Fusion records.

use crate::ids::{
    derived, identity_key_component, native_stream, neutral_feature_id_parts,
    neutral_parameter_id_of, DEFAULT_STREAM,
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
    cadmpeg_ir::ids::OccurrenceId::compose(
        &cadmpeg_ir::identity_namespace!("f3d", "model", "occurrence"),
        guid.occurrence_identity_key(),
    )
}

/// Neutral occurrence whose native key also occurs in another Design stream.
pub(crate) fn stream_component_occurrence_id(
    stream: &str,
    key: &impl OccurrenceIdentity,
) -> cadmpeg_ir::ids::OccurrenceId {
    cadmpeg_ir::ids::OccurrenceId::compose(
        &cadmpeg_ir::identity_namespace!("f3d", "model", "occurrence"),
        cadmpeg_ir::identity_key!("stream")
            .with_hex_bytes(stream.as_bytes())
            .colon(key.occurrence_identity_key()),
    )
}

/// Neutral root occurrence for a context shared by several Design streams.
pub(crate) fn stream_root_occurrence_id(
    stream: &str,
    context: &DesignRelaxedGuidText,
) -> cadmpeg_ir::ids::OccurrenceId {
    cadmpeg_ir::ids::OccurrenceId::compose(
        &cadmpeg_ir::identity_namespace!("f3d", "model", "occurrence"),
        cadmpeg_ir::identity_key!("stream")
            .with_hex_bytes(stream.as_bytes())
            .colon(cadmpeg_ir::identity_key!("root").dash(context.identity_key())),
    )
}

/// Neutral root occurrence of a Design stream, keyed by the root component's
/// naming-space UUID.
pub(crate) fn neutral_root_occurrence_id(
    context_uuid: &DesignRelaxedGuidText,
) -> cadmpeg_ir::ids::OccurrenceId {
    cadmpeg_ir::ids::OccurrenceId::compose(
        &cadmpeg_ir::identity_namespace!("f3d", "model", "occurrence"),
        cadmpeg_ir::identity_key!("root").dash(context_uuid.identity_key()),
    )
}

/// Neutral occurrence identity for an external component-insert scope whose
/// target document is not present in the container.
pub(crate) fn neutral_component_insert_occurrence_id(
    scope: &DesignParameterScope,
) -> cadmpeg_ir::ids::OccurrenceId {
    let stream = identity_key_component(native_stream(&scope.id).unwrap_or(DEFAULT_STREAM));
    let stream_len = stream.len();
    let key = cadmpeg_ir::identity_key!("component-insert-")
        .then(stream_len)
        .then(cadmpeg_ir::identity_key!(":"))
        .with_tail(&cadmpeg_ir::ids::IdentityKeyTail::percent_encode(
            native_stream(&scope.id).unwrap_or(DEFAULT_STREAM),
        ))
        .then(scope.feature_ordinal.get())
        .colon(scope.record_index);
    cadmpeg_ir::ids::OccurrenceId::compose(
        &cadmpeg_ir::identity_namespace!("f3d", "model", "occurrence"),
        key,
    )
}

/// Neutral assembly-joint key projected from one Design parameter scope.
pub(crate) fn neutral_assembly_joint_id(
    scope: &DesignParameterScope,
) -> cadmpeg_ir::products::JointId {
    let (namespace, stream) = derived(
        native_stream(&scope.id).unwrap_or(DEFAULT_STREAM),
        cadmpeg_ir::identity_namespace!("f3d", "model", "joint"),
    );
    let stream = cadmpeg_ir::ids::IdentityKeyTail::percent_encode(&stream);
    let key = cadmpeg_ir::ids::IdentityKey::from(stream.as_str().len())
        .then(cadmpeg_ir::identity_key!(":"))
        .with_tail(&stream)
        .then(scope.record_index);
    cadmpeg_ir::products::JointId::compose(&namespace, key)
}

/// The joint that ties rigid-group member `member` (2 or more) to the group's
/// first member.
pub(crate) fn neutral_assembly_group_joint_id(
    scope: &DesignParameterScope,
    member: usize,
) -> cadmpeg_ir::products::JointId {
    let (namespace, stream) = derived(
        native_stream(&scope.id).unwrap_or(DEFAULT_STREAM),
        cadmpeg_ir::identity_namespace!("f3d", "model", "joint"),
    );
    let stream = cadmpeg_ir::ids::IdentityKeyTail::percent_encode(&stream);
    let key = cadmpeg_ir::ids::IdentityKey::from(stream.as_str().len())
        .then(cadmpeg_ir::identity_key!(":"))
        .with_tail(&stream)
        .then(scope.record_index)
        .then(cadmpeg_ir::identity_key!("m"))
        .then(member);
    cadmpeg_ir::products::JointId::compose(&namespace, key)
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
    let (namespace, stream) = derived(
        native_stream(&placement.id).unwrap_or(DEFAULT_STREAM),
        cadmpeg_ir::identity_namespace!("f3d", "model", "sketch"),
    );
    cadmpeg_ir::design::ids::SketchId::compose(&namespace, sketch_placement_key(&stream, placement))
}

/// The neutral spatial-sketch key for a sketch `placement`.
pub(crate) fn neutral_spatial_sketch_id(
    placement: &DesignSketchPlacement,
) -> cadmpeg_ir::design::ids::SpatialSketchId {
    let (namespace, stream) = derived(
        native_stream(&placement.id).unwrap_or(DEFAULT_STREAM),
        cadmpeg_ir::identity_namespace!("f3d", "model", "spatial-sketch"),
    );
    cadmpeg_ir::design::ids::SpatialSketchId::compose(
        &namespace,
        sketch_placement_key(&stream, placement),
    )
}

/// The shared body of a sketch or spatial-sketch placement key: the placement's
/// stream, escaped, joined to its entity suffix by `@`.
fn sketch_placement_key(
    stream: &str,
    placement: &DesignSketchPlacement,
) -> cadmpeg_ir::ids::IdentityKey {
    cadmpeg_ir::identity_key!("@")
        .then(placement.entity_id.suffix())
        .with_prefix(&cadmpeg_ir::ids::IdentityKeyTail::percent_encode(stream))
}

#[cfg(test)]
mod tests {
    use super::neutral_assembly_legacy_object_id;
    use crate::ids::{
        appearance_id, assembly_group_member, neutral_parameter_id_parts, neutral_sketch_record_id,
        neutral_sketch_text_id, qualify,
    };
    use crate::records::{
        feature::assembly::DesignAssemblyLegacySelection, recipes::ConstructionRecipeKind,
    };
    use cadmpeg_core::serde_erase::json;

    #[test]
    fn a_group_member_joint_names_its_member_under_an_archive_qualifier() {
        let scope = crate::records::feature::scope::DesignParameterScope::empty(
            "f3d:Design/BulkStream.dat:design-parameter-scope#10",
            crate::records::feature::scope::DesignFeatureKind::AsBuilt,
            10,
        );
        let group = super::neutral_assembly_joint_id(&scope);
        let member = super::neutral_assembly_group_joint_id(&scope, 12);
        assert_eq!(assembly_group_member(&group, &member), Some(12));
        let qualified = |id: &cadmpeg_ir::products::JointId| {
            cadmpeg_ir::products::JointId::mint(qualify(id.as_str(), "member").unwrap()).unwrap()
        };
        assert_eq!(
            assembly_group_member(&qualified(&group), &qualified(&member)),
            Some(12)
        );
        assert_eq!(assembly_group_member(&group, &group), None);
        assert_eq!(assembly_group_member(&group, &qualified(&member)), None);
    }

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

    #[test]
    fn empty_stream_remains_empty_before_the_sketch_entity_suffix() {
        let placement = crate::records::sketch_placement::DesignSketchPlacement {
            id: ":record#4".into(),
            scope_record_index: None,
            entity_id: crate::records::identity::DesignEntityId::from_parts("sketch", 7),
            visibility: None,
            class_tag: "330".to_owned().try_into().unwrap(),
            record_index: 4,
            paired_class_tag: "330".to_owned().try_into().unwrap(),
            display_name: None,
            frame: crate::records::sketch_placement::DesignSketchFrame::new(
                0,
                crate::records::sketch_placement::DesignSketchFrameForm::ScopeCompact,
            )
            .unwrap(),
        };
        assert_eq!(
            super::neutral_sketch_id(&placement).as_str(),
            "f3d:model:sketch#@7"
        );
        assert_eq!(
            crate::ids::neutral_sketch_constraint_id(&placement.id, 4).as_str(),
            "f3d:model:sketch-constraint#@4"
        );
    }

    #[test]
    fn admitted_guid_and_visual_tokens_retain_source_spelling() {
        let text = "AAAAAAAA-BBBB-4CCC-8DDD-EEEEEEEEEEEE";
        let guid: crate::records::mesh::DesignRelaxedGuidText = text.to_owned().try_into().unwrap();
        assert_eq!(
            super::neutral_component_id(&guid).as_str(),
            "f3d:model:component#aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee"
        );
        assert_eq!(
            json::to_string(&guid).unwrap(),
            json::to_string(text).unwrap()
        );
        let token_text = format!("{text}_Post2015_Post2015");
        let token: crate::records::references::DesignVisualToken =
            token_text.clone().try_into().unwrap();
        assert_eq!(
            appearance_id(token.identity_key()).as_str(),
            format!("f3d:design:appearance#{token_text}")
        );
        assert_eq!(
            json::to_string(&token).unwrap(),
            json::to_string(&token_text).unwrap()
        );
        assert!(crate::records::mesh::DesignRelaxedGuidText::try_from(String::new()).is_err());
        assert!(crate::records::references::DesignVisualToken::try_from(String::new()).is_err());
    }

    #[test]
    fn legacy_assembly_connector_key_is_namespace_and_recipe_scoped() {
        let selection = DesignAssemblyLegacySelection {
            record_index: 7,
            byte_offset: 100,
            class_tag: crate::records::references::DesignClassTag::try_from("264".to_owned())
                .unwrap(),
            asset_id: "AAAAAAAA-AAAA-4AAA-8AAA-AAAAAAAAAAAA"
                .to_owned()
                .try_into()
                .unwrap(),
            asset_id_offset: 110,
            context_id: "BBBBBBBB-BBBB-4BBB-8BBB-BBBBBBBBBBBB"
                .to_owned()
                .try_into()
                .unwrap(),
            context_id_offset: 120,
            serialization_form:
                crate::records::topology::entity_selection::SelectionSerializationForm::Zero,
            recipe_record_index: 8,
            recipe_record_byte_offset: 130,
            recipe_id: "Recipe:1".into(),
            recipe_kind: ConstructionRecipeKind::Face,
            recipe_references: Vec::new(),
            next_byte_offset: 140,
        };
        assert_eq!(
            neutral_assembly_legacy_object_id(&selection),
            "f3d:feature-input:connector#assembly-legacy:36:aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa:36:bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb:10:recipe%3A1:7:8"
        );
        let mut second = selection.clone();
        second.record_index += 1;
        assert_ne!(
            neutral_assembly_legacy_object_id(&selection),
            neutral_assembly_legacy_object_id(&second)
        );
    }
}
