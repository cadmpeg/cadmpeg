// SPDX-License-Identifier: Apache-2.0
//! Identities and document records read from Keywords histories.

use crate::records::{Feature, FeatureContent, FeatureHistory};
use cadmpeg_core::CodecError;
use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue, SourceAttribute};
use cadmpeg_ir::design::ids::{ConfigurationId, FeatureId, ParameterId};
use cadmpeg_ir::ids::{AttributeId, PmiId};
use cadmpeg_ir::pmi::{PmiAnnotation, PmiDefinition, Presentation, PresentationForm};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt::{self, Write};

use crate::history::classify::{is_custom_property, is_note, HistoryMetadata};
use crate::records::FeatureSource;

#[cfg(test)]
mod content_tests;
#[cfg(test)]
mod custom_property_tests;
#[cfg(test)]
mod dimension_projection_tests;
#[cfg(test)]
mod feature_projection_tests;
pub(crate) mod modify;
pub(crate) mod pattern;
pub(crate) mod sketch;
#[cfg(test)]
mod split_and_identity_tests;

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

/// The presentations of the standalone notes of `histories`.
pub(crate) fn project_notes(
    histories: &[FeatureHistory],
) -> Result<Vec<PmiAnnotation>, CodecError> {
    histories
        .iter()
        .flat_map(|history| &history.features)
        .filter(|feature| is_note(feature))
        .map(|feature| {
            let native_id = feature
                .id
                .strip_prefix("sldprt:history:feature#")
                .unwrap_or(&feature.id);
            let id = PmiId::mint(format!(
                "sldprt:history:note#{}",
                EncodedNativeKey(native_id)
            ))
            .map_err(|_| CodecError::malformed("invalid SLDPRT note ID"))?;
            let text = feature
                .text
                .as_ref()
                .map(|text| text.replace("\r\n", "\n").replace('\r', "\n"));
            let mut presentation = Presentation::new(text, None, Vec::new());
            presentation.form = Some(PresentationForm::Note);
            let mut note =
                PmiAnnotation::new(id, Vec::new(), PmiDefinition::Presentation(presentation));
            note.name = Some(feature.name.clone()).filter(|name| !name.is_empty());
            note.native_ref = cadmpeg_ir::native::native_record_id(feature.id.clone());
            Ok(note)
        })
        .collect()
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
            });
        }
    }
    Ok(attributes)
}

pub(crate) struct SourceBinding<'a> {
    pub(crate) native: &'a str,
    pub(crate) neutral: FeatureId,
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
        let Some(source) = feature.source_id.filter(|_| feature.names_object()) else {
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
                .object_identity()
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

/// Count the `KeyWords` identifiers that name history elements of more than one tag.
pub(crate) fn tag_scoped_history_source_ids(histories: &[FeatureHistory]) -> usize {
    histories
        .iter()
        .map(|history| {
            let mut tags: HashMap<FeatureSource, HashSet<&str>> = HashMap::new();
            for feature in &history.features {
                if let Some(source) = feature.source_id {
                    tags.entry(source)
                        .or_default()
                        .insert(feature.xml_tag.as_str());
                }
            }
            tags.values().filter(|tags| tags.len() > 1).count()
        })
        .sum()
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
