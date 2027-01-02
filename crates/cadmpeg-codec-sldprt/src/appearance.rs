// SPDX-License-Identifier: Apache-2.0
//! `SolidWorks` appearance definitions, assignments, and resolution.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet, HashMap};

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_ir::topology::Color;
use cadmpeg_ir::StreamName;

use crate::brep::feature_source::FeatureSourceId;
use crate::container::{ContainerScan, Section};
use crate::framed_string::visual_head;
use crate::layout::display_lists_inline_visual_properties_prefix as inline_visual;
use crate::layout::visual_states_feature_appearance_prefix as feature_visual;
use crate::sole::sole;
use crate::tessellation::DisplayFace;

pub(crate) mod component_colours;
pub(crate) mod face_colors;
pub(crate) mod visual_states;

const VISUAL_PROPERTIES_CLASS: &[u8] = b"moVisualProperties_c";

#[derive(Debug, Clone)]
pub(crate) struct AppearanceDefinition {
    pub(crate) name: String,
    pub(crate) color: Color,
    pub(crate) packed_hex: String,
    pub(crate) source_name: StreamName,
    pub(crate) record_offset: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum DisplayAppearanceTarget {
    Body(Vec<usize>),
    Face(usize),
}

#[derive(Debug, Clone)]
struct DisplayAppearanceAssignment {
    target: DisplayAppearanceTarget,
    definition: Option<AppearanceDefinition>,
}

/// The layer that states a colour, lowest first (`sldprt.md`, effective appearance precedence).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Layer {
    /// The appearance of a cosmetic thread, which a face takes last.
    Thread,
    Part,
    Body,
    Feature,
    Face,
}

#[derive(Debug, Clone)]
pub(crate) struct Choice {
    pub(crate) layer: Layer,
    pub(crate) ordinal: usize,
    /// `None` where the layer states a colour but no unique one.
    pub(crate) definition: Option<AppearanceDefinition>,
}

impl Choice {
    /// Takes `incoming` where its layer is higher, and states whether it does. Two different
    /// statements of one layer give no colour.
    fn merge(&mut self, incoming: &Self) -> bool {
        let colour = |choice: &Self| choice.definition.as_ref().map(|row| row.color);
        let order = incoming.layer.cmp(&self.layer);
        match order {
            Ordering::Greater => self.clone_from(incoming),
            Ordering::Equal if colour(self) != colour(incoming) => self.definition = None,
            Ordering::Equal | Ordering::Less => {}
        }
        order.is_gt()
    }
}

/// Keeps the statement of the highest layer.
pub(crate) fn merge<K: Ord>(choices: &mut BTreeMap<K, Choice>, key: K, incoming: Choice) {
    match choices.entry(key) {
        std::collections::btree_map::Entry::Vacant(entry) => {
            entry.insert(incoming);
        }
        std::collections::btree_map::Entry::Occupied(mut entry) => {
            entry.get_mut().merge(&incoming);
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct FeatureAppearanceAssignment {
    pub(crate) feature_source_id: FeatureSourceId,
    feature_timestamp: u32,
    packed_color: u32,
    packed_hex: String,
    color: Color,
    source_name: StreamName,
    record_offset: usize,
    /// The loss of a colour whose display state is an assumption.
    assumed: Option<String>,
}

#[derive(Debug, Clone)]
pub(crate) struct UnresolvedAppearanceBinding {
    pub(crate) owner_class: String,
    pub(crate) identity: String,
    pub(crate) appearance_index: usize,
    pub(crate) reason: String,
    pub(crate) source_offset: usize,
    pub(crate) packed_hex: Option<String>,
}

/// One face-scope appearance record that the plan joins to a face on an
/// assumption (`sldprt.md` §8). The diagnostic charges the assumption.
#[derive(Debug, Clone)]
pub(crate) struct AssumedFaceTarget {
    pub(crate) owner_class: String,
    pub(crate) identity: String,
    pub(crate) reason: &'static str,
    pub(crate) source_offset: usize,
    pub(crate) packed_hex: String,
}

/// The stored colour of the face does not confirm the join.
const NO_STORED_COLOUR: &str = "the face it names stores no colour";

pub(crate) struct ResolvedDisplayDefinition {
    pub(crate) definition: AppearanceDefinition,
}

pub(crate) struct ResolvedDisplayAppearances {
    pub(crate) by_face: BTreeMap<usize, ResolvedDisplayDefinition>,
    pub(crate) matched_feature_sources: BTreeSet<FeatureSourceId>,
    /// The losses of the features whose colour the display faces take on an assumption.
    pub(crate) assumed_states: BTreeSet<String>,
    pub(crate) unresolved: Vec<UnresolvedAppearanceBinding>,
}

fn packed_rgb(packed: u32) -> Color {
    let [red, green, blue, _] = packed.to_le_bytes();
    Color::from_rgba8(red, green, blue, 255)
}

pub(crate) fn definitions(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan,
) -> Result<Vec<AppearanceDefinition>, cadmpeg_core::CodecError> {
    let mut definitions = Vec::new();
    for section in scan.sections() {
        let bytes = section.payload();
        for offset in memchr::memmem::find_iter(bytes, VISUAL_PROPERTIES_CLASS) {
            let Some(packed_offset) = offset.checked_add(VISUAL_PROPERTIES_CLASS.len()) else {
                continue;
            };
            if let Some(definition) = definition_at(ctx, section, packed_offset, offset)? {
                definitions.push(definition);
            }
        }
    }
    Ok(definitions)
}

fn definition_at(
    _ctx: &DecodeContext<'_>,
    section: Section<'_>,
    packed_offset: usize,
    record_offset: usize,
) -> Result<Option<AppearanceDefinition>, cadmpeg_core::CodecError> {
    let bytes = section.payload();
    let Some((packed_color, name_range, _)) = visual_head(bytes, packed_offset) else {
        return Ok(None);
    };
    let Some(raw_name) = bytes.get(name_range) else {
        return Ok(None);
    };
    let count = raw_name.len() / 2;
    let decoded = match cadmpeg_core::decode::utf16le_text(raw_name, count, false) {
        Ok(text) => text,
        Err(cadmpeg_core::CodecError::Malformed(_)) => return Ok(None),
        Err(error) => return Err(error),
    };
    let trimmed = decoded.trim();
    let name = if trimmed.is_empty() {
        "SolidWorks appearance".to_owned()
    } else {
        trimmed.to_owned()
    };
    let source_name = section.source_stream().clone();
    Ok(Some(AppearanceDefinition {
        name,
        color: packed_rgb(packed_color),
        packed_hex: format!("{packed_color:08x}"),
        source_name,
        record_offset,
    }))
}

fn inline_definitions(
    ctx: &DecodeContext<'_>,
    section: Section<'_>,
    start: usize,
    end: usize,
) -> Result<Vec<AppearanceDefinition>, cadmpeg_core::CodecError> {
    let Some(bytes) = section.payload().get(start..end) else {
        return Ok(Vec::new());
    };
    let mut definitions = Vec::new();
    for relative in 0..bytes.len() {
        let Some(tag) = View::u16_le_at(bytes, relative) else {
            break;
        };
        let index = tag & 0x00ff;
        if tag & 0xff00 != 0x8000 || index == 0 || index == 0xff {
            continue;
        }
        let Some(offset) = start.checked_add(relative) else {
            break;
        };
        let Some(packed_offset) = offset.checked_add(inline_visual::PACKED_COLOR) else {
            continue;
        };
        if let Some(definition) = definition_at(ctx, section, packed_offset, offset)? {
            definitions.push(definition);
        }
    }
    Ok(definitions)
}

fn display_assignments(
    ctx: &DecodeContext<'_>,
    section: Section<'_>,
    faces: &[DisplayFace],
) -> Result<
    (
        Vec<DisplayAppearanceAssignment>,
        Vec<UnresolvedAppearanceBinding>,
    ),
    cadmpeg_core::CodecError,
> {
    let classes = crate::tessellation::class_intervals(section.payload());
    let mut assignments = Vec::new();
    let mut unresolved = Vec::new();
    let mut pick = |definitions: Vec<AppearanceDefinition>,
                    owner_class: &str,
                    identity: String,
                    appearance_index: usize| {
        if definitions.len() > 1 {
            let first = &definitions[0];
            // Compare the full 32-bit packed colour (matching
            // `resolve_display_appearances`) so a differing top byte is not
            // silently treated as equal.
            if definitions
                .iter()
                .all(|definition| definition.packed_hex == first.packed_hex)
            {
                return Some(Some(first.clone()));
            }
            let offsets = definitions
                .iter()
                .map(|definition| definition.record_offset.to_string())
                .collect::<Vec<_>>()
                .join(",");
            unresolved.push(UnresolvedAppearanceBinding {
                owner_class: owner_class.to_owned(),
                identity,
                appearance_index,
                reason: format!(
                    "conflicting inline visual-property definitions disagree on color at offsets {offsets}"
                ),
                source_offset: first.record_offset,
                packed_hex: Some(first.packed_hex.clone()),
            });
            return Some(None);
        }
        sole(definitions).map(Some)
    };
    for (table_index, face) in faces.iter().enumerate() {
        let Some(class) = classes
            .get(classes.partition_point(|class| class.content.end() <= face.table.start()))
            .filter(|class| {
                class.name == "uoTempFaceTessData_c"
                    && class.content.start() <= face.table.start()
                    && face.table.start() < class.content.end()
            })
        else {
            continue;
        };
        let definitions = inline_definitions(
            ctx,
            section,
            face.metadata.start(),
            face.metadata.end().min(class.content.end()),
        )?;
        if let Some(definition) = pick(
            definitions,
            "uoTempFaceTessData_c",
            format!(
                "{}::DisplayFace[{table_index}]",
                section.source_stream().as_str()
            ),
            table_index,
        ) {
            assignments.push(DisplayAppearanceAssignment {
                target: DisplayAppearanceTarget::Face(table_index),
                definition,
            });
        }
    }
    let mut by_start: Vec<_> = faces.iter().enumerate().collect();
    by_start.sort_unstable_by_key(|(index, face)| (face.table.start(), *index));
    let mut body_end = 0;
    for class in &classes {
        if class.name != "uoBodyPropInfo_c" {
            continue;
        }
        let previous_body_end = std::mem::replace(&mut body_end, class.content.end());
        let definitions =
            inline_definitions(ctx, section, class.content.start(), class.content.end())?;
        let Some(definition) = pick(
            definitions,
            "uoBodyPropInfo_c",
            format!(
                "{}@{}",
                section.source_stream().as_str(),
                class.class_offset
            ),
            0,
        ) else {
            continue;
        };
        let first = by_start.partition_point(|(_, face)| face.table.start() < previous_body_end);
        let mut face_indexes: Vec<_> = by_start[first..]
            .iter()
            .take_while(|(_, face)| face.table.start() <= class.class_offset)
            .filter(|(_, face)| face.table.end() <= class.class_offset)
            .map(|(index, _)| *index)
            .collect();
        face_indexes.sort_unstable();
        if !face_indexes.is_empty() {
            assignments.push(DisplayAppearanceAssignment {
                target: DisplayAppearanceTarget::Body(face_indexes),
                definition,
            });
        }
    }
    Ok((assignments, unresolved))
}

pub(crate) fn feature_assignments(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan,
    configurations: &[crate::design_read::configurations::Configuration],
) -> Result<Vec<FeatureAppearanceAssignment>, cadmpeg_core::CodecError> {
    let mut assignments = Vec::new();
    for section in scan.sections().filter(|section| {
        matches!(
            section.name(),
            Some("ThirdPtyStore/VisualStates" | "ThirdPtyStore/VisualStates__ZLB")
        )
    }) {
        let (read, whole) = component_colours::feature_assignments(ctx, section, configurations)?;
        let given: BTreeSet<_> = read.iter().map(|row| row.feature_source_id).collect();
        assignments.extend(read);
        if whole {
            continue;
        }
        let bytes = section.payload();
        if !configurations.is_empty()
            && visual_states::selected_bodies(ctx, bytes, configurations)?.is_none()
        {
            continue;
        }
        let classes = crate::tessellation::class_intervals(bytes);
        let finder = memchr::memmem::Finder::new(&feature_visual::MARKER_VALUE);
        let mut cursor = 0;
        while let Some(rel) = finder.find(&bytes[cursor..]) {
            let Some(marker_offset) = cursor.checked_add(rel) else {
                break;
            };
            let Some(next_cursor) = marker_offset.checked_add(1) else {
                break;
            };
            cursor = next_cursor;
            let Some(record_offset) = marker_offset.checked_sub(feature_visual::MARKER) else {
                continue;
            };
            let Some(record_end) = record_offset.checked_add(feature_visual::LEN) else {
                continue;
            };
            let Some(record) = bytes.get(record_offset..record_end) else {
                continue;
            };
            let Some(prefix_end) = feature_visual::INSTANCE_PREFIX
                .checked_add(feature_visual::INSTANCE_PREFIX_VALUE.len())
            else {
                continue;
            };
            if !classes
                .get(classes.partition_point(|class| class.content.end() <= record_offset))
                .is_some_and(|class| {
                    class.name == "moCompFeature_c"
                        && class.content.start() <= record_offset
                        && record_end <= class.content.end()
                })
                || View::u32_le_at(record, feature_visual::SELECTOR_ONE_A)
                    != Some(feature_visual::SELECTOR_ONE_A_VALUE)
                || View::u32_le_at(record, feature_visual::SELECTOR_ONE_B)
                    != Some(feature_visual::SELECTOR_ONE_B_VALUE)
                || View::u32_le_at(record, feature_visual::SELECTOR_TWO)
                    != Some(feature_visual::SELECTOR_TWO_VALUE)
                || record.get(feature_visual::INSTANCE_PREFIX..prefix_end)
                    != Some(feature_visual::INSTANCE_PREFIX_VALUE.as_slice())
            {
                continue;
            }
            let Some(feature_source_id) =
                View::u32_le_at(record, feature_visual::FEATURE_SOURCE_ID)
                    .and_then(|value| FeatureSourceId::try_from(value).ok())
                    .filter(|source| !given.contains(source))
            else {
                continue;
            };
            let Some(feature_timestamp) =
                View::u32_le_at(record, feature_visual::FEATURE_TIMESTAMP)
                    .filter(|value| FeatureSourceId::try_from(*value).is_ok())
            else {
                continue;
            };
            let Some(packed_color) = View::u32_le_at(record, feature_visual::PACKED_COLOR)
                .filter(|value| value >> 24 == 0)
            else {
                continue;
            };
            let source_name = section.source_stream().clone();
            assignments.push(FeatureAppearanceAssignment {
                feature_source_id,
                feature_timestamp,
                packed_color,
                packed_hex: format!("{packed_color:08x}"),
                color: packed_rgb(packed_color),
                source_name,
                record_offset,
                assumed: None,
            });
        }
    }
    Ok(assignments)
}

pub(crate) fn resolve_display_appearances(
    ctx: &DecodeContext<'_>,
    features: &[FeatureAppearanceAssignment],
    section: Section<'_>,
    faces: &[DisplayFace],
    eligible_features: &BTreeSet<FeatureSourceId>,
) -> Result<ResolvedDisplayAppearances, cadmpeg_core::CodecError> {
    let (native_assignments, mut unresolved) = display_assignments(ctx, section, faces)?;
    let mut by_face = BTreeMap::new();
    let mut state = |face: usize, layer, definition| {
        merge(
            &mut by_face,
            face,
            Choice {
                layer,
                ordinal: section.ordinal(),
                definition,
            },
        );
    };
    for assignment in &native_assignments {
        match &assignment.target {
            DisplayAppearanceTarget::Body(face_indexes) => {
                for &face in face_indexes {
                    state(face, Layer::Body, assignment.definition.clone());
                }
            }
            DisplayAppearanceTarget::Face(face) => {
                state(*face, Layer::Face, assignment.definition.clone());
            }
        }
    }

    let mut feature_by_source: HashMap<FeatureSourceId, Vec<&FeatureAppearanceAssignment>> =
        HashMap::new();
    for assignment in features
        .iter()
        .filter(|assignment| eligible_features.contains(&assignment.feature_source_id))
    {
        feature_by_source
            .entry(assignment.feature_source_id)
            .or_default()
            .push(assignment);
    }
    let mut matched_feature_sources = BTreeSet::new();
    let mut assumed_states = BTreeMap::new();
    let mut faces_by_source = BTreeMap::<FeatureSourceId, Vec<usize>>::new();
    for (table_index, face) in faces.iter().enumerate() {
        if let Some(source_id) = face.feature_source_id() {
            faces_by_source
                .entry(source_id)
                .or_default()
                .push(table_index);
        }
    }
    for (source_id, face_indexes) in faces_by_source {
        const FEATURE_APPEARANCE_NAME: &str = "SolidWorks feature appearance";

        let Some(candidates) = feature_by_source.get(&source_id) else {
            continue;
        };
        let Some(first) = candidates.first() else {
            continue;
        };
        let agreed = candidates.iter().all(|candidate| {
            candidate.feature_timestamp == first.feature_timestamp
                && candidate.packed_color == first.packed_color
        });
        if !agreed {
            let offsets = candidates
                .iter()
                .map(|candidate| candidate.record_offset.to_string())
                .collect::<Vec<_>>()
                .join(",");
            unresolved.push(UnresolvedAppearanceBinding {
                owner_class: "moCompFeature_c".to_owned(),
                identity: source_id.value().to_string(),
                appearance_index: 0,
                reason: format!(
                    "conflicting feature appearance records disagree on timestamp or color at offsets {offsets}"
                ),
                source_offset: first.record_offset,
                packed_hex: Some(first.packed_hex.clone()),
            });
            for face_index in face_indexes {
                state(face_index, Layer::Feature, None);
            }
            continue;
        }
        let assignment = first;
        matched_feature_sources.insert(source_id);
        let assumed = candidates
            .iter()
            .all(|candidate| candidate.assumed.is_some());
        let assumed = assignment.assumed.as_ref().filter(|_| assumed);
        let name = FEATURE_APPEARANCE_NAME.to_owned();
        let definition = AppearanceDefinition {
            name,
            color: assignment.color,
            packed_hex: assignment.packed_hex.clone(),
            source_name: assignment.source_name.clone(),
            record_offset: assignment.record_offset,
        };
        for face_index in face_indexes {
            if let Some(message) = assumed {
                assumed_states.insert(face_index, message.clone());
            }
            state(face_index, Layer::Feature, Some(definition.clone()));
        }
    }
    assumed_states.retain(|face, _| {
        by_face
            .get(face)
            .is_some_and(|choice| choice.layer == Layer::Feature && choice.definition.is_some())
    });
    let by_face = by_face
        .into_iter()
        .filter_map(|(face, choice)| {
            let definition = choice.definition?;
            Some((face, ResolvedDisplayDefinition { definition }))
        })
        .collect();
    Ok(ResolvedDisplayAppearances {
        by_face,
        matched_feature_sources,
        assumed_states: assumed_states.into_values().collect(),
        unresolved,
    })
}

#[cfg(test)]
mod tests;
