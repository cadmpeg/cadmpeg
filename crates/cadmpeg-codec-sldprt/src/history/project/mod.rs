// SPDX-License-Identifier: Apache-2.0
//! Project native Keywords records into the neutral feature arena.

use crate::classification::{classify, FeatureClass};
use crate::records::{Feature, FeatureContent, FeatureHistory};
use cadmpeg_core::CodecError;
use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue, SourceAttribute};
use cadmpeg_ir::features::direct_edit::SplitFaceTool;
use cadmpeg_ir::features::parameters::DesignConfiguration;
use cadmpeg_ir::features::profiles::{PathRef, PlanarProfileRef, ProfileRef};
use cadmpeg_ir::features::{
    ConfigurationId, FeatureDefinition, FeatureId, FeatureOperation, FeatureSourceContent,
    ParameterId, UnresolvedFamily,
};
use cadmpeg_ir::ids::AttributeId;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt::{self, Write};

use crate::history::classify::{
    feature_tree_node_role, is_custom_property, is_semantic_note, principal_plane_in_history,
    HistoryMetadata,
};
use crate::records::FeatureSource;
use crate::resolved_features::datums::{Datums, OffsetReference};

#[cfg(test)]
mod content_tests;
#[cfg(test)]
mod custom_property_tests;
pub(super) mod datum;
#[cfg(test)]
mod dimension_projection_tests;
#[cfg(test)]
mod feature_projection_tests;
pub(crate) mod modify;
pub(crate) mod pattern;
#[cfg(test)]
mod regeneration_tests;
pub(super) mod sketch;
pub(crate) mod solid;
mod spin;
#[cfg(test)]
mod split_and_identity_tests;
mod surface;

use self::datum::{
    copy_datum, project_composite_curve, project_datum_axis, project_datum_coordinate_system,
    project_datum_plane, project_datum_point, project_equation_curve, project_helix,
    project_native_axis_helix, project_offset_plane, project_projected_curve, project_wrap,
};
use self::modify::{
    project_chamfer, project_combine, project_cut_with_surface, project_delete_body,
    project_delete_face, project_dome, project_draft, project_fillet, project_flex,
    project_move_body, project_move_face, project_replace_face, project_scale, project_shell,
    project_thicken,
};
use self::pattern::project_pattern;
use self::sketch::{project_cosmetic_thread, project_split_face, sketch_block_placement};
use self::solid::{project_extrude, project_hole};
use self::spin::{project_loft, project_revolve, project_rib, project_sweep};
use self::surface::{
    project_extend_surface, project_filled_surface, project_knit_surface, project_offset_surface,
    project_ruled_surface, project_trim_surface,
};

const FEATURE_REFERENCE_PROPERTIES: &[&str] = &[
    "Profile",
    "Path",
    "Profiles",
    "Guides",
    "Seeds",
    crate::records::CIRCULAR_PATTERN_SEED_SOURCES,
    "Dependency",
    "Dependencies",
    "ParentFeatures",
    "Planes",
    "DissectableChildren",
    "BlockDefinition",
];

pub(crate) struct FeatureProjection {
    pub(super) features: Vec<cadmpeg_ir::features::Feature>,
    regeneration_parents: Vec<(FeatureId, FeatureId)>,
}

pub(crate) fn neutral_feature_id(native_id: &str) -> Result<FeatureId, CodecError> {
    let key = native_id
        .strip_prefix("sldprt:history:feature#")
        .unwrap_or(native_id);
    let id = format!("sldprt:model:feature#{}", EncodedNativeKey(key));
    FeatureId::mint(id).map_err(CodecError::malformed)
}

pub(crate) fn source_lookup_key(source: FeatureSource) -> String {
    match source {
        FeatureSource::Reserved => "-1".to_owned(),
        FeatureSource::Id(id) => id.value().to_string(),
    }
}

impl FeatureProjection {
    /// Install every projected feature and every regeneration edge the source
    /// states. An edge the model refuses is reported as a loss naming both
    /// features, both ordinals and the model's refusal; nothing is dropped
    /// silently, and the projection recomputes no condition the model owns.
    pub(crate) fn install(
        self,
        model: &mut cadmpeg_ir::document::Model,
        losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
    ) -> Result<(), CodecError> {
        model.features = self.features;
        for (child, parent) in self.regeneration_parents {
            let error = match model.set_feature_regeneration_parent(&child, &parent) {
                Ok(()) => continue,
                Err(CodecError::Malformed(error)) => error,
                Err(error) => return Err(error),
            };
            let ordinal = |id: &FeatureId| {
                model
                    .features
                    .iter()
                    .find(|feature| feature.id == *id)
                    .map(|feature| feature.ordinal)
            };
            let child_ordinal = ordinal(&child);
            let parent_ordinal = ordinal(&parent);
            let message = format!(
                "regeneration edge from child `{child}` (ordinal {}) to parent \
             `{parent}` (ordinal {}) was not installed: {error}",
                FeatureOrdinal(child_ordinal),
                FeatureOrdinal(parent_ordinal),
            );
            losses.push(crate::loss::SldprtLossCode::FeatureIncoherentEdges.note(message));
        }
        Ok(())
    }
}

struct FeatureOrdinal(Option<u64>);

impl fmt::Display for FeatureOrdinal {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0 {
            Some(value) => value.fmt(formatter),
            None => formatter.write_str("missing"),
        }
    }
}

/// Whether the features of `history` are in the order of their source ids.
pub(crate) fn source_ordered(history: &FeatureHistory) -> bool {
    history.features.iter().any(|feature| {
        feature.input_class.is_none()
            && feature.xml_tag.eq_ignore_ascii_case("Extrusion")
            && feature.parameters.len() == 1
            && feature.source_value().is_some_and(|source| source > 0)
    })
}

/// The place of `feature` in its history.
pub(crate) fn feature_ordinal(feature: &Feature, source_ordered: bool) -> u64 {
    source_ordered
        .then(|| feature.source_value().map(u64::from))
        .flatten()
        .filter(|source| *source > 0)
        .unwrap_or(u64::from(feature.ordinal))
}

pub(crate) fn project_feature_model(
    histories: &[FeatureHistory],
    datums: &Datums,
) -> Result<FeatureProjection, cadmpeg_core::CodecError> {
    let (mut features, parents) = histories.iter().try_fold(
        (Vec::new(), Vec::new()),
        |(mut features, mut parents), history| -> Result<_, CodecError> {
            let source_bindings = unique_source_bindings(history)?;
            let mut by_source = HashMap::new();
            let mut native_by_source = HashMap::new();
            for (source, binding) in &source_bindings {
                let Some(SourceBinding { native, neutral }) = binding else {
                    continue;
                };
                by_source.insert(source_lookup_key(*source), neutral.clone());
                native_by_source.insert(source_lookup_key(*source), *native);
            }
            for feature in &history.features {
                by_source.insert(feature.id.clone(), neutral_feature_id(&feature.id)?);
            }
            let mut by_native = HashMap::new();
            let mut features_by_source = HashMap::new();
            let metadata = HistoryMetadata::new(&history.features);
            for feature in &history.features {
                if !metadata.contains(feature) {
                    by_native.insert(feature.id.as_str(), neutral_feature_id(&feature.id)?);
                }
                if let Some(source) = feature.source_id {
                    features_by_source.insert(source, feature);
                }
            }
            let source_ordered = source_ordered(history);
            for feature in history
                .features
                .iter()
                .filter(|feature| !metadata.contains(feature))
            {
                let parent = if let Some(parent) = feature
                    .tree_parent_record_id()
                    .and_then(|parent| by_native.get(parent))
                {
                    Some(parent.clone())
                } else if let Some(source) = feature.parent_source_id() {
                    let key = source_lookup_key(source);
                    by_source.get(&key).cloned()
                } else {
                    None
                };
                let mut source_properties = feature.properties.clone();
                copy_datum(feature, datums, &mut source_properties);
                let mut dependencies =
                    project_feature_dependencies(feature, &source_properties, &by_source)?;
                if let Some(OffsetReference::Plane(plane)) = datums
                    .offsets
                    .get(&feature.id)
                    .and_then(|offset| offset.reference.as_ref())
                {
                    dependencies.insert(neutral_feature_id(plane)?);
                }
                let states_references = FEATURE_REFERENCE_PROPERTIES
                    .iter()
                    .any(|name| source_properties.contains_key(*name));
                if states_references && dependencies.is_empty() {
                    if let Some(marker) =
                        cadmpeg_core::text::NonBlankString::new("dependencies_decoded".to_owned())
                    {
                        source_properties.insert(marker, "false".to_owned());
                    }
                }
                let mut projected = cadmpeg_ir::features::Feature {
                    id: neutral_feature_id(&feature.id)?,
                    ordinal: feature_ordinal(feature, source_ordered),
                    name: (!feature.name.is_empty()).then(|| feature.name.clone()),
                    suppressed: Some(feature.suppressed),
                    dependencies,
                    source_properties,
                    source_tag: Some(feature.xml_tag.clone()),
                    source_text: feature.text.as_deref().map(str::to_owned),
                    source_content: project_feature_content(feature, &by_native)?,
                    evaluation:
                        cadmpeg_ir::features::evaluation::FeatureEvaluation::from_definition(
                            project_definition(
                                feature,
                                datums,
                                &by_source,
                                &native_by_source,
                                &features_by_source,
                                &history.features,
                            )?,
                        ),
                    native_ref: Some(feature.id.clone()),
                    product_definition: None,
                };
                crate::history::extrude_direction::mark_unread_reversal(&mut projected);
                features.push(projected);
                parents.push(parent);
            }
            Ok((features, parents))
        },
    )?;
    let mut regeneration_parents = Vec::new();
    for (child_index, parent) in parents.into_iter().enumerate() {
        let Some(parent) = parent else {
            continue;
        };
        let child_text = features[child_index].id.as_str().to_string();
        let child = FeatureId::mint(child_text).map_err(CodecError::malformed)?;
        let mut tree_parent_index = None;
        for (index, feature) in features.iter().enumerate() {
            if feature.id == parent
                && matches!(
                    feature.evaluation.definition(),
                    FeatureDefinition::Operation(FeatureOperation::TreeNode { .. })
                )
            {
                tree_parent_index = Some(index);
                break;
            }
        }
        let Some(tree_parent_index) = tree_parent_index else {
            regeneration_parents.push((child, parent));
            continue;
        };
        features[tree_parent_index]
            .evaluation
            .edit(|definition, _| {
                if let FeatureDefinition::Operation(FeatureOperation::TreeNode {
                    children, ..
                }) = definition
                {
                    children.insert(child);
                }
            });
    }
    bind_native_construction_features(&mut features, histories);
    Ok(FeatureProjection {
        features,
        regeneration_parents,
    })
}

pub(crate) fn project_features(
    histories: &[FeatureHistory],
    datums: &Datums,
) -> Result<Vec<cadmpeg_ir::features::Feature>, cadmpeg_core::CodecError> {
    project_feature_model(histories, datums).map(|projection| projection.features)
}

/// Project standalone history notes into the semantic-annotation arena.
pub(crate) fn project_semantic_notes(
    histories: &[FeatureHistory],
) -> Result<Vec<cadmpeg_ir::semantic_annotations::SemanticAnnotation>, CodecError> {
    let mut notes = Vec::new();
    for history in histories {
        for feature in &history.features {
            if !is_semantic_note(feature) {
                continue;
            }
            let native_id = feature
                .id
                .strip_prefix("sldprt:history:feature#")
                .unwrap_or(&feature.id);
            let id = format!(
                "sldprt:semantic-annotation:note#{}",
                EncodedNativeKey(native_id)
            );
            let id = cadmpeg_ir::semantic_annotations::SemanticAnnotationId::mint(id)
                .map_err(|_| CodecError::malformed("invalid SLDPRT semantic note ID"))?;
            let mut text = Vec::new();
            if let Some(value) = &feature.text {
                let value = value.to_owned();
                text.push(value);
            }
            notes.push(cadmpeg_ir::semantic_annotations::SemanticAnnotation {
                text,
                references: BTreeMap::new(),
                value: None,
                format: None,
                position: None,
                parameters: BTreeMap::new(),
                assets: Vec::new(),
                ..cadmpeg_ir::semantic_annotations::SemanticAnnotation::new(
                    id,
                    cadmpeg_ir::ids::Identity::try_from(feature.id.as_str())
                        .map_err(|_| CodecError::malformed("invalid SLDPRT feature ID"))?,
                    cadmpeg_ir::semantic_annotations::SemanticAnnotationKind::Text,
                    Some(feature.kind.clone()),
                    Some(feature.id.clone()),
                )
            });
        }
    }
    Ok(notes)
}

fn bind_native_construction_features(
    features: &mut [cadmpeg_ir::features::Feature],
    histories: &[FeatureHistory],
) {
    let mut construction_native_refs = HashSet::new();
    for feature in histories.iter().flat_map(|history| &history.features) {
        if !matches!(
            classify(feature),
            Some(
                FeatureClass::Sketch
                    | FeatureClass::SketchBlockInstance
                    | FeatureClass::EquationCurve
                    | FeatureClass::ProjectedCurve
                    | FeatureClass::CompositeCurve
            )
        ) || construction_native_refs.contains(feature.id.as_str())
        {
            continue;
        }
        construction_native_refs.insert(feature.id.as_str());
    }
    let mut feature_ids_by_native = HashMap::new();
    for feature in features.iter() {
        let Some(native) = feature.native_ref.as_deref() else {
            continue;
        };
        if construction_native_refs.contains(native) {
            let native = native.to_owned();
            let id = feature.id.clone();
            feature_ids_by_native.insert(native, id);
        }
    }

    for feature in features {
        let feature_id = &feature.id;
        let dependencies = &mut feature.dependencies;
        let insert_dependency =
            |dependencies: &mut cadmpeg_ir::features::selections::DistinctMembers<FeatureId>,
             target: &FeatureId| {
                if target != feature_id {
                    dependencies.insert(target.clone());
                }
            };
        let bind_planar = |profile: &mut PlanarProfileRef,
                           dependencies: &mut cadmpeg_ir::features::selections::DistinctMembers<
            FeatureId,
        >| {
            let PlanarProfileRef::Native(native) = profile else {
                return;
            };
            let Some(target) = feature_ids_by_native.get(native.as_str()) else {
                return;
            };
            let target_id = target.clone();
            insert_dependency(dependencies, target);
            *profile = PlanarProfileRef::Feature(target_id);
        };
        let bind = |profile: &mut ProfileRef,
                    dependencies: &mut cadmpeg_ir::features::selections::DistinctMembers<
            FeatureId,
        >| {
            if let ProfileRef::Planar(profile) = profile {
                bind_planar(profile, dependencies);
            }
        };
        feature.evaluation.edit(|definition, _| match definition {
            FeatureDefinition::Operation(FeatureOperation::Extrude { profile, .. }) => {
                bind(profile, dependencies);
            }
            FeatureDefinition::Operation(FeatureOperation::Wrap { profile, .. }) => {
                bind_planar(profile, dependencies);
            }
            FeatureDefinition::Operation(FeatureOperation::Revolve { construction, .. }) => {
                if let Some(profile) = construction.profile_mut() {
                    bind_planar(profile, dependencies);
                }
            }
            FeatureDefinition::Operation(FeatureOperation::Rib { construction, .. }) => {
                if let Some(profile) = &mut construction.profile {
                    bind_planar(profile, dependencies);
                }
            }
            FeatureDefinition::Operation(FeatureOperation::Sweep { shape, .. }) => {
                if let Some(profile) = shape.referenced_profile_mut() {
                    bind_planar(profile, dependencies);
                }
            }
            FeatureDefinition::Operation(FeatureOperation::Loft { sections, .. }) => {
                for section in sections {
                    if let cadmpeg_ir::features::profiles::LoftSection::Profile(profile) = section {
                        bind(profile, dependencies);
                    }
                }
            }
            FeatureDefinition::Operation(FeatureOperation::SplitFace {
                tool: SplitFaceTool::Path(PathRef::Native(native)),
                ..
            }) => {
                if let Some(target) = feature_ids_by_native.get(native.as_str()) {
                    insert_dependency(dependencies, target);
                }
            }
            _ => {}
        });
    }
}

struct EncodedNativeKey<'a>(&'a str);

impl fmt::Display for EncodedNativeKey<'_> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        const HEX: &[u8; 16] = b"0123456789ABCDEF";
        if self.0.is_empty() {
            return formatter.write_str("%EMPTY");
        }
        for character in self.0.chars() {
            if character == '%' || character == '#' || character.is_whitespace() {
                let mut buffer = [0u8; 4];
                for byte in character.encode_utf8(&mut buffer).as_bytes() {
                    formatter.write_str("%")?;
                    formatter.write_char(char::from(HEX[usize::from(byte >> 4)]))?;
                    formatter.write_char(char::from(HEX[usize::from(byte & 0x0f)]))?;
                }
            } else {
                formatter.write_char(character)?;
            }
        }
        Ok(())
    }
}

/// Project Keywords custom-property records into document-owned attributes.
pub(crate) fn custom_property_attributes(
    histories: &[FeatureHistory],
) -> Result<Vec<SourceAttribute>, CodecError> {
    let mut attributes = Vec::new();
    for history in histories {
        for feature in &history.features {
            if !is_custom_property(feature) {
                continue;
            }
            let native_id = feature
                .id
                .strip_prefix("sldprt:history:feature#")
                .unwrap_or(&feature.id);
            let id = format!(
                "sldprt:history:custom-property#{}",
                EncodedNativeKey(native_id)
            );
            let id = AttributeId::mint(id)
                .map_err(|_| CodecError::malformed("invalid SLDPRT custom-property ID"))?;
            let name = feature.name.clone();
            let mut values = Vec::new();
            if let Some(text) = &feature.text {
                values.push(AttributeValue::String(text.clone()));
            }
            attributes.push(SourceAttribute {
                id,
                target: AttributeTarget::Document.into(),
                name,
                values: values.into_iter().map(Some).collect(),
                native_ref: None,
            });
        }
    }
    Ok(attributes)
}

pub(crate) struct SourceBinding<'a> {
    pub(crate) native: &'a str,
    neutral: FeatureId,
}

pub(crate) fn unique_source_bindings(
    history: &FeatureHistory,
) -> Result<HashMap<FeatureSource, Option<SourceBinding<'_>>>, CodecError> {
    let mut bindings = HashMap::new();
    let metadata = HistoryMetadata::new(&history.features);
    for feature in &history.features {
        if metadata.contains(feature) {
            continue;
        }
        let Some(source) = feature.source_id else {
            continue;
        };
        if let Some(existing) = bindings.get_mut(&source) {
            *existing = None;
            continue;
        }
        let binding = SourceBinding {
            native: feature.id.as_str(),
            neutral: neutral_feature_id(&feature.id)?,
        };
        bindings.insert(source, Some(binding));
    }
    Ok(bindings)
}

pub(crate) fn incomplete_history_reference_features(
    histories: &[FeatureHistory],
) -> Result<usize, CodecError> {
    let mut incomplete = 0usize;
    for history in histories {
        let sources = unique_source_bindings(history)?;
        let native_ids = history
            .features
            .iter()
            .map(|feature| feature.id.as_str())
            .collect::<HashSet<_>>();
        for feature in &history.features {
            let owner_id = neutral_feature_id(&feature.id)?;
            let duplicate_source = feature
                .source_id
                .is_some_and(|source| sources.get(&source).is_some_and(Option::is_none));
            let parent_requested = feature.tree_parent.is_some();
            let parent_resolved = feature
                .tree_parent_record_id()
                .is_some_and(|parent| native_ids.contains(parent))
                || feature
                    .parent_source_id()
                    .is_some_and(|source| sources.get(&source).is_some_and(Option::is_some));
            let incomplete_content = feature.content.iter().any(|item| match item {
                FeatureContent::Feature(child) => !native_ids.contains(child.as_str()),
                FeatureContent::Dimension(name) => !feature.parameters.contains_key(name.as_str()),
                FeatureContent::Text(_) => false,
            });
            let unresolved_dependency = FEATURE_REFERENCE_PROPERTIES
                .iter()
                .filter_map(|name| feature.properties.get(*name))
                .flat_map(|value| {
                    value.split(|character: char| {
                        character == ',' || character == ';' || character.is_whitespace()
                    })
                })
                .filter(|reference| !reference.is_empty())
                .any(|reference| {
                    FeatureSource::try_from(reference)
                        .ok()
                        .and_then(|reference| sources.get(&reference))
                        .and_then(Option::as_ref)
                        .is_none_or(|binding| binding.neutral == owner_id)
                });
            if duplicate_source
                || (parent_requested && !parent_resolved)
                || incomplete_content
                || unresolved_dependency
            {
                incomplete += 1;
            }
        }
    }
    Ok(incomplete)
}

/// Duplicate source identities with the source spans that state them.
///
/// Each entry names a restated native `id` and the byte spans of the records
/// carrying it, as retained on the history properties during decode, so the
/// diagnostic retains the evidence instead of counting it.
pub(crate) fn duplicate_history_source_diagnostics(histories: &[FeatureHistory]) -> Vec<String> {
    let mut diagnostics = Vec::new();
    for history in histories {
        if let Some(spans) = history
            .properties
            .iter()
            .find(|(key, _)| key.as_str() == "duplicate_source_spans")
            .map(|(_, value)| value.clone())
        {
            diagnostics.push(spans);
            if diagnostics.len() >= 8 {
                return diagnostics;
            }
        }
    }
    diagnostics
}

fn project_feature_content(
    feature: &Feature,
    by_native: &HashMap<&str, FeatureId>,
) -> Result<cadmpeg_ir::features::FeatureContent, CodecError> {
    if feature.text.is_some() {
        return Ok(cadmpeg_ir::features::FeatureContent::default());
    }
    let mut names = Vec::<&str>::new();
    for content in &feature.content {
        if let FeatureContent::Dimension(name) = content {
            if feature.parameters.contains_key(name.as_str()) && !names.contains(&name.as_str()) {
                names.push(name);
            }
        }
    }
    for name in feature.parameters.keys() {
        if !names.contains(&name.as_str()) {
            names.push(name.as_str());
        }
    }
    let mut result = cadmpeg_ir::features::FeatureContent::default();
    for content in &feature.content {
        let value = match content {
            FeatureContent::Text(text) => FeatureSourceContent::Text(text.to_owned()),
            FeatureContent::Dimension(name) => {
                let Some(ordinal) = names.iter().position(|known| *known == name) else {
                    continue;
                };
                let key = feature
                    .id
                    .strip_prefix("sldprt:history:feature#")
                    .unwrap_or(&feature.id);
                let id = format!("sldprt:model:parameter#{}:{ordinal}", EncodedNativeKey(key));
                let parameter = ParameterId::mint(id).map_err(CodecError::malformed)?;
                if result.iter().any(|value| matches!(value, FeatureSourceContent::Parameter(known) if known == &parameter)) {
                    continue;
                }
                FeatureSourceContent::Parameter(parameter)
            }
            FeatureContent::Feature(id) => {
                let Some(target) = by_native.get(id.as_str()) else {
                    continue;
                };
                FeatureSourceContent::Feature(target.clone())
            }
        };
        result.push(value)?;
    }
    Ok(result)
}

fn project_feature_dependencies(
    feature: &Feature,
    properties: &BTreeMap<cadmpeg_core::text::NonBlankString, String>,
    by_source: &HashMap<String, FeatureId>,
) -> Result<cadmpeg_ir::features::selections::DistinctMembers<FeatureId>, CodecError> {
    let owner = neutral_feature_id(&feature.id)?;
    let mut dependencies = cadmpeg_ir::features::selections::DistinctMembers::default();
    for reference in referenced_sources(properties) {
        let Some(dependency) = by_source.get(reference) else {
            continue;
        };
        if dependency != &owner {
            dependencies.insert(dependency.clone());
        }
    }
    Ok(dependencies)
}

/// The feature source ids that the feature-reference properties of
/// `properties` name, in property order.
pub(crate) fn referenced_sources(
    properties: &BTreeMap<cadmpeg_core::text::NonBlankString, String>,
) -> impl Iterator<Item = &str> {
    FEATURE_REFERENCE_PROPERTIES
        .iter()
        .filter_map(|property| properties.get(*property))
        .flat_map(|value| {
            value.split(|character: char| {
                character == ',' || character == ';' || character.is_whitespace()
            })
        })
        .filter(|reference| !reference.is_empty())
}

/// The neutral identity of the native configuration record `native_id`.
pub(crate) fn neutral_configuration_id(native_id: &str) -> Result<ConfigurationId, CodecError> {
    let key = native_id
        .strip_prefix("sldprt:history:configuration#")
        .unwrap_or(native_id);
    ConfigurationId::mint(format!(
        "sldprt:model:configuration#{}",
        EncodedNativeKey(key)
    ))
    .map_err(|_| CodecError::malformed("invalid SLDPRT configuration ID"))
}

/// Project decoded native configurations into neutral design configurations.
pub(crate) fn project_configurations(
    histories: &[FeatureHistory],
) -> Result<Vec<DesignConfiguration>, CodecError> {
    let mut projected = Vec::new();
    for history in histories {
        for configuration in &history.configurations {
            let id = neutral_configuration_id(&configuration.id)?;
            let properties = configuration.properties.clone();
            let material = configuration.material.clone();
            let native_ref = configuration.id.clone();
            let name = configuration.name.clone();
            projected.push(DesignConfiguration {
                id,
                ordinal: configuration.ordinal,
                active: false,
                source_index: configuration.partition_index(),
                name: Some(name),
                material,
                properties,
                bodies: None,
                parameter_values: BTreeMap::new(),
                feature_states: BTreeMap::new(),
                parameter_overrides: BTreeMap::new(),
                native_ref: Some(native_ref),
            });
        }
    }
    Ok(projected)
}

/// Project every native feature dimension into the neutral parameter arena.
fn project_definition(
    feature: &Feature,
    datums: &Datums,
    by_source: &HashMap<String, FeatureId>,
    native_by_source: &HashMap<String, &str>,
    features_by_source: &HashMap<FeatureSource, &Feature>,
    history_features: &[Feature],
) -> Result<FeatureDefinition, CodecError> {
    if feature.input_class.as_deref() == Some("moBaseBody_c") {
        return Ok(FeatureDefinition::Operation(
            FeatureOperation::StoredGeometry {},
        ));
    }
    if feature.input_class.as_deref() == Some("moPlanarSurface_c") {
        return Ok(FeatureDefinition::Operation(FeatureOperation::Unresolved {
            family: UnresolvedFamily::DatumPlane,
        }));
    }
    if let Some(role) = feature_tree_node_role(feature, history_features) {
        return Ok(FeatureDefinition::Operation(FeatureOperation::TreeNode {
            role,
            children: cadmpeg_ir::features::tree::TreeChildren::default(),
        }));
    }
    let class = classify(feature);
    let projected_pattern = if class == Some(FeatureClass::Pattern) {
        Some(project_pattern(feature, by_source, native_by_source))
    } else {
        None
    };
    if class == Some(FeatureClass::CosmeticThread) {
        return Ok(project_cosmetic_thread(feature));
    }
    if class == Some(FeatureClass::Sketch) {
        return Ok(
            if feature.kind.eq_ignore_ascii_case("3DSketch")
                || feature.input_class.as_deref() == Some("mo3DProfileFeature_c")
            {
                FeatureDefinition::Operation(FeatureOperation::SpatialSketch { sketch: None })
            } else {
                FeatureDefinition::Operation(FeatureOperation::Sketch {
                    sketch: cadmpeg_ir::features::SketchFeatureBinding::Planar(None),
                })
            },
        );
    }
    if class == Some(FeatureClass::SketchBlockDefinition) {
        return Ok(FeatureDefinition::Operation(
            FeatureOperation::SketchBlockDefinition { sketch: None },
        ));
    }
    if class == Some(FeatureClass::SketchBlockInstance) {
        return Ok(FeatureDefinition::Operation(
            FeatureOperation::SketchBlockInstance {
                block: feature
                    .properties
                    .get("BlockDefinition")
                    .and_then(|source| by_source.get(source.as_str()))
                    .cloned(),
                placement: sketch_block_placement(feature),
            },
        ));
    }
    if let Some(offset) = datums.offsets.get(&feature.id) {
        return project_offset_plane(offset);
    }
    if let Some(plane) = principal_plane_in_history(feature, features_by_source, history_features) {
        return Ok(FeatureDefinition::Operation(
            FeatureOperation::DatumPrincipalPlane { plane },
        ));
    }
    if class == Some(FeatureClass::ReferencePlane) {
        return Ok(project_datum_plane(feature, datums).unwrap_or_else(|| {
            if feature.properties.contains_key("NativeRole") {
                native_definition(feature)
            } else {
                FeatureDefinition::Operation(FeatureOperation::Unresolved {
                    family: UnresolvedFamily::DatumPlane,
                })
            }
        }));
    }
    if class == Some(FeatureClass::ReferenceAxis) {
        return Ok(
            project_datum_axis(feature, datums).unwrap_or_else(|| native_definition(feature))
        );
    }
    if class == Some(FeatureClass::ReferencePoint) {
        return Ok(
            project_datum_point(feature, datums).unwrap_or_else(|| native_definition(feature))
        );
    }
    if class == Some(FeatureClass::CoordinateSystem) {
        return Ok(project_datum_coordinate_system(feature, datums).unwrap_or(
            FeatureDefinition::Operation(FeatureOperation::Unresolved {
                family: UnresolvedFamily::DatumCoordinateSystem,
            }),
        ));
    }
    if class == Some(FeatureClass::EquationCurve) {
        return Ok(project_equation_curve(feature).unwrap_or_else(|| native_definition(feature)));
    }
    if class == Some(FeatureClass::ProjectedCurve) {
        return Ok(project_projected_curve(feature, native_by_source)
            .unwrap_or_else(|| native_definition(feature)));
    }
    if class == Some(FeatureClass::CompositeCurve) {
        return Ok(project_composite_curve(feature, native_by_source)
            .unwrap_or_else(|| native_definition(feature)));
    }
    if class == Some(FeatureClass::Helix) {
        return Ok(match project_helix(feature) {
            Some(definition) => definition,
            None => {
                project_native_axis_helix(feature).unwrap_or_else(|| native_definition(feature))
            }
        });
    }
    if class == Some(FeatureClass::Wrap) {
        return Ok(
            project_wrap(feature, native_by_source).unwrap_or_else(|| native_definition(feature))
        );
    }
    Ok(if class == Some(FeatureClass::Extrude) {
        project_extrude(feature, native_by_source, features_by_source)
            .unwrap_or_else(|| native_definition(feature))
    } else if class == Some(FeatureClass::Fillet) {
        project_fillet(feature)
    } else if class == Some(FeatureClass::Chamfer) {
        project_chamfer(feature)
    } else if class == Some(FeatureClass::Shell) {
        project_shell(feature)
    } else if class == Some(FeatureClass::Thicken) {
        project_thicken(feature)
    } else if class == Some(FeatureClass::OffsetSurface) {
        project_offset_surface(feature)
    } else if class == Some(FeatureClass::KnitSurface) {
        project_knit_surface(feature)
    } else if class == Some(FeatureClass::FilledSurface) {
        project_filled_surface(feature)
    } else if class == Some(FeatureClass::TrimSurface) {
        project_trim_surface(feature, native_by_source)
    } else if class == Some(FeatureClass::ExtendSurface) {
        project_extend_surface(feature)
    } else if class == Some(FeatureClass::RuledSurface) {
        project_ruled_surface(feature).unwrap_or_else(|| native_definition(feature))
    } else if class == Some(FeatureClass::Draft) {
        project_draft(feature)
    } else if class == Some(FeatureClass::SplitFace) {
        project_split_face(feature).unwrap_or_else(|| native_definition(feature))
    } else if class == Some(FeatureClass::Combine) {
        project_combine(feature).unwrap_or_else(|| native_definition(feature))
    } else if class == Some(FeatureClass::CutWithSurface) {
        project_cut_with_surface(feature)
    } else if class == Some(FeatureClass::DeleteBody) {
        project_delete_body(feature).unwrap_or_else(|| native_definition(feature))
    } else if class == Some(FeatureClass::DeleteFace) {
        project_delete_face(feature).unwrap_or_else(|| native_definition(feature))
    } else if class == Some(FeatureClass::ReplaceFace) {
        project_replace_face(feature).unwrap_or_else(|| native_definition(feature))
    } else if class == Some(FeatureClass::MoveFace) {
        project_move_face(feature).unwrap_or_else(|| native_definition(feature))
    } else if class == Some(FeatureClass::MoveBody) {
        project_move_body(feature).unwrap_or_else(|| native_definition(feature))
    } else if class == Some(FeatureClass::Dome) {
        project_dome(feature)
    } else if class == Some(FeatureClass::Flex) {
        project_flex(feature)
    } else if class == Some(FeatureClass::Scale) {
        project_scale(feature)
    } else if class == Some(FeatureClass::Hole) {
        project_hole(feature, features_by_source, history_features)?
            .unwrap_or_else(|| native_definition(feature))
    } else if class == Some(FeatureClass::Revolve) {
        project_revolve(feature, native_by_source)
    } else if class == Some(FeatureClass::Pattern) {
        projected_pattern.unwrap_or_else(|| native_definition(feature))
    } else if class == Some(FeatureClass::Sweep) {
        project_sweep(feature, native_by_source).unwrap_or_else(|| native_definition(feature))
    } else if class == Some(FeatureClass::Loft) {
        project_loft(feature, native_by_source).unwrap_or_else(|| native_definition(feature))
    } else if class == Some(FeatureClass::Rib) {
        project_rib(feature, native_by_source)
    } else {
        native_definition(feature)
    })
}

fn parameter_names(feature: &Feature) -> Vec<String> {
    let mut names = Vec::new();
    for content in &feature.content {
        if let FeatureContent::Dimension(name) = content {
            if feature.parameters.contains_key(name.as_str()) {
                let name = name.to_owned();
                names.push(name);
            }
        }
    }
    for name in feature.parameters.keys() {
        if !names.iter().any(|known| known == name.as_str()) {
            let name = name.as_str().to_owned();
            names.push(name);
        }
    }
    names
}

pub(crate) fn projected_parameter_names(feature: &Feature) -> Vec<String> {
    let mut seen = HashSet::new();
    parameter_names(feature)
        .into_iter()
        .filter(|name| seen.insert(name.clone()))
        .collect()
}

pub(crate) fn neutral_parameter_id(
    feature: &Feature,
    ordinal: usize,
) -> Result<ParameterId, CodecError> {
    let key = feature
        .id
        .strip_prefix("sldprt:history:feature#")
        .unwrap_or(&feature.id);
    let id = format!("sldprt:model:parameter#{}:{ordinal}", EncodedNativeKey(key));
    ParameterId::mint(id).map_err(CodecError::malformed)
}

fn native_definition(feature: &Feature) -> FeatureDefinition {
    FeatureDefinition::Operation(FeatureOperation::Native {
        kind: feature.kind.clone().into(),
        parameters: feature.parameters.clone(),
    })
}
