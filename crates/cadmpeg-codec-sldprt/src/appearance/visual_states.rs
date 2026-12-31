// SPDX-License-Identifier: Apache-2.0
//! Scoped native appearance ownership.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::brep::Topology;
use cadmpeg_ir::ids::{BodyId, FaceId};
use cadmpeg_ir::topology::Color;

use super::AppearanceDefinition;
use crate::brep::attrib::NativeIdentity;
use crate::brep::feature_source::FeatureSourceId;
use crate::container::{ContainerScan, Section};
use crate::design_read::configurations::Configuration;
use crate::design_read::DesignRead;
use crate::framed_string;
use crate::layout::{
    identity_hop_body as hop, visual_component_body_prefix as body_prefix,
    visual_states_feature_appearance_prefix as record,
};
use crate::records::{FeatureHistory, FeatureInputLane};
use crate::resolved_features::hops;
use crate::resolved_features::scalars::FeatureObjects;
use crate::sole::sole;
use crate::word::CLASS_TAG_BIT;

/// The most own words an identity class writes (`sldprt.md` §2.3).
const IDENTITY_OWN_WORDS: usize = 3;

#[derive(Clone, Copy)]
pub(crate) struct Inputs<'a> {
    pub(crate) geometry: &'a Topology,
    pub(crate) read: &'a DesignRead,
    pub(crate) histories: &'a [FeatureHistory],
    pub(crate) lanes: &'a [FeatureInputLane],
    pub(crate) faces: &'a [NativeIdentity<FaceId>],
    pub(crate) bodies: &'a [NativeIdentity<BodyId>],
}

#[derive(Clone)]
pub(crate) struct Choice {
    pub(crate) rank: u8,
    pub(crate) ordinal: usize,
    pub(crate) definition: Option<AppearanceDefinition>,
}

#[derive(Default)]
pub(crate) struct Plan {
    pub(crate) faces: BTreeMap<FaceId, Choice>,
    pub(crate) feature_sources: BTreeSet<FeatureSourceId>,
    pub(crate) unresolved: usize,
    pub(crate) unresolved_details: Vec<super::UnresolvedAppearanceBinding>,
    pub(crate) assumed: Vec<super::AssumedFaceTarget>,
    /// The features whose colour no face can take: the scope has none of their faces, or each
    /// stores a colour.
    pub(crate) settled_sources: BTreeSet<FeatureSourceId>,
    /// The colours that are taken from a display state that the stream does not state as shown.
    pub(crate) assumed_states: Vec<String>,
    /// The texture images that faces lack, which have the colour below the image.
    pub(crate) images: Vec<String>,
}

pub(super) fn merge(choices: &mut BTreeMap<FaceId, Choice>, face: FaceId, incoming: Choice) {
    match choices.entry(face) {
        std::collections::btree_map::Entry::Vacant(entry) => {
            entry.insert(incoming);
        }
        std::collections::btree_map::Entry::Occupied(mut entry) => {
            let previous = entry.get_mut();
            if incoming.rank > previous.rank {
                *previous = incoming;
            } else if incoming.rank == previous.rank
                && previous.definition.as_ref().map(|d| d.color)
                    != incoming.definition.as_ref().map(|d| d.color)
            {
                previous.definition = None;
            }
        }
    }
}

pub(super) fn named_configuration<'a>(
    configurations: &'a [Configuration],
    key: &str,
) -> Option<&'a Configuration> {
    let matches: Vec<_> = configurations
        .iter()
        .filter(|configuration| {
            configuration.name.as_deref().is_some_and(|name| {
                [format!("{name}_"), format!("<{name}>_")]
                    .iter()
                    .any(|prefix| {
                        key.strip_prefix(prefix)
                            .is_some_and(|display| !display.is_empty())
                    })
            })
        })
        .collect();
    match matches.as_slice() {
        [configuration] => Some(*configuration),
        _ => None,
    }
}

pub(super) fn selected_bodies(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    configurations: &[Configuration],
) -> Result<Option<BTreeSet<BodyId>>, CodecError> {
    let classes = crate::tessellation::class_intervals(bytes);
    let mut keys = Vec::new();
    for class in classes
        .iter()
        .filter(|class| class.name == "visStateKeyData_c")
    {
        let part = &bytes[class.content.start()..class.content.end()];
        for (at, marker) in part.windows(3).enumerate() {
            if marker != framed_string::MARKER {
                continue;
            }
            if let Some((key, _)) = framed_string::string_at(ctx, part, at)? {
                if !key.is_empty() {
                    keys.push(key);
                }
            }
        }
    }
    let mut selected: Option<&Configuration> = None;
    for key in &keys {
        let Some(configuration) = named_configuration(configurations, key) else {
            continue;
        };
        match selected {
            Some(previous) if previous.ordinal != configuration.ordinal => return Ok(None),
            Some(_) => {}
            None => selected = Some(configuration),
        }
    }
    let Some(configuration) = selected else {
        return Ok(None);
    };
    if !configuration.active {
        return Ok(None);
    }
    Ok(configuration
        .bodies
        .as_deref()
        .map(|bodies| bodies.iter().cloned().collect()))
}

pub(super) fn faces_of_bodies(geometry: &Topology, bodies: &BTreeSet<BodyId>) -> BTreeSet<FaceId> {
    geometry
        .faces_of_bodies(|body| bodies.contains(body))
        .map(|face| face.id.clone())
        .collect()
}

fn body_identity(bytes: &[u8]) -> Option<u32> {
    const ZERO_PADDING_END: usize =
        body_prefix::ZERO_PADDING + body_prefix::ZERO_PADDING_VALUE.len();
    let bytes = bytes.get(..body_prefix::LEN)?;
    let token = View::u16_le_at(bytes, body_prefix::CLASS_TOKEN)?;
    let identity = View::u32_le_at(bytes, body_prefix::IDENTITY)?;
    (token > 0x8000
        && token != u16::MAX
        && bytes.get(body_prefix::ZERO_PADDING..ZERO_PADDING_END)
            == Some(&body_prefix::ZERO_PADDING_VALUE)
        && FeatureSourceId::try_from(identity).is_ok()
        && View::u32_le_at(bytes, body_prefix::IDENTITY_COPY) == Some(identity))
    .then_some(identity)
}

fn record_definition(
    section: Section<'_>,
    bytes: &[u8],
    at: usize,
) -> Option<AppearanceDefinition> {
    let value = bytes.get(at..at.checked_add(record::LEN)?)?;
    if View::u32_le_at(value, record::SELECTOR_ONE_A) != Some(record::SELECTOR_ONE_A_VALUE)
        || View::u32_le_at(value, record::SELECTOR_ONE_B) != Some(record::SELECTOR_ONE_B_VALUE)
        || View::u32_le_at(value, record::SELECTOR_TWO) != Some(record::SELECTOR_TWO_VALUE)
        || value.get(record::INSTANCE_PREFIX..record::MARKER)
            != Some(&record::INSTANCE_PREFIX_VALUE)
        || value.get(record::MARKER..record::PACKED_COLOR) != Some(&record::MARKER_VALUE)
    {
        return None;
    }
    let packed = View::u32_le_at(value, record::PACKED_COLOR)?;
    (packed >> 24 == 0).then(|| AppearanceDefinition {
        name: "SolidWorks scoped appearance".into(),
        color: super::packed_rgb(packed),
        packed_hex: format!("{packed:08x}"),
        source_name: section.source_stream().clone(),
        record_offset: at,
    })
}

fn identity_head(bytes: &[u8], head: usize) -> Option<(u32, u32)> {
    if View::u16_le_at(bytes, head.checked_add(hop::ZERO)?)? != hop::ZERO_VALUE {
        return None;
    }
    let tag = View::u16_le_at(bytes, head.checked_add(hop::RECORD_TAG)?)?;
    let document = View::u16_le_at(bytes, head.checked_add(hop::DOCUMENT)?)?;
    if tag & CLASS_TAG_BIT == 0 || document & CLASS_TAG_BIT != 0 || document == 0 {
        return None;
    }
    let producer = View::u32_le_at(bytes, head.checked_add(hop::PRODUCER)?)
        .filter(|value| FeatureSourceId::try_from(*value).is_ok())?;
    let timestamp = View::u32_le_at(bytes, head.checked_add(hop::TIMESTAMP)?)
        .filter(|value| FeatureSourceId::try_from(*value).is_ok())?;
    Some((producer, timestamp))
}

fn abutting_identity<'a>(
    bytes: &[u8],
    at: usize,
    declared: &BTreeMap<usize, &'a str>,
) -> Option<(usize, Option<&'a str>)> {
    let mut unclassified = None;
    for words in 0..=IDENTITY_OWN_WORDS {
        let Some(head) = words
            .checked_mul(4_usize)
            .and_then(|word_bytes| hop::LEN.checked_add(word_bytes))
            .and_then(|total| at.checked_sub(total))
        else {
            continue;
        };
        if identity_head(bytes, head).is_none() {
            continue;
        }
        if let Some(&name) = declared.get(&head) {
            return Some((head, Some(name)));
        }
        unclassified.get_or_insert(head);
    }
    unclassified.map(|head| (head, None))
}

fn faces_with_list(faces: &[NativeIdentity<FaceId>], list: &[u32]) -> BTreeSet<FaceId> {
    faces
        .iter()
        .filter(|identity| {
            identity.values.len() >= list.len() && identity.values[..list.len()] == *list
        })
        .map(|identity| identity.target.clone())
        .collect()
}

/// The faces whose `FACE_ID_2001` list carries `producer`, `timestamp` and the
/// own words the identity object writes, whatever class that is.
///
/// A list that carries further path fields still carries the own words before
/// them (`sldprt.md` §8).
fn faces_with_words(
    faces: &[NativeIdentity<FaceId>],
    producer: u32,
    timestamp: u32,
    own: &[u8],
) -> BTreeSet<FaceId> {
    let words = own.len() / 4;
    faces
        .iter()
        .filter(|identity| {
            let values = identity.values.as_slice();
            values
                .len()
                .checked_sub(4_usize)
                .is_some_and(|tail| tail > 0 && tail >= words)
                && values.get(1) == Some(&producer)
                && values.get(2) == Some(&timestamp)
                && (0..words).all(|field| {
                    let Some(off) = field.checked_mul(4_usize) else {
                        return false;
                    };
                    let Some(val_idx) = field.checked_add(4_usize) else {
                        return false;
                    };
                    View::u32_le_at(own, off) == values.get(val_idx).copied()
                })
        })
        .map(|identity| identity.target.clone())
        .collect()
}

/// The words of an identity object's own-word run, longest first, at least one
/// word. The object can end up to two words before the record it targets
/// (`sldprt.md` §8). A run that compares no word names a face on the producer
/// and the timestamp alone, which the record does not state.
pub(super) fn own_word_runs(own: &[u8]) -> impl Iterator<Item = &[u8]> {
    (1..=own.len() / 4).rev().map(move |words| {
        match words.checked_mul(4_usize).and_then(|end| own.get(..end)) {
            Some(slice) => slice,
            None => own,
        }
    })
}

enum FaceScope {
    Face {
        face: FaceId,
        identity: String,
        confirmed: bool,
    },
    Unresolved(String, &'static str),
}

fn appearance_face(
    bytes: &[u8],
    at: usize,
    declared: &BTreeMap<usize, &str>,
    inputs: &Inputs<'_>,
    colour: Color,
) -> FaceScope {
    let Some((head, class)) = abutting_identity(bytes, at, declared) else {
        return FaceScope::Unresolved(String::new(), "the record carries no identity object");
    };
    let Some((producer, timestamp)) = identity_head(bytes, head) else {
        return FaceScope::Unresolved(String::new(), "the identity object has no head");
    };
    let identity = format!("{producer}:{timestamp}");
    let Some(own) = head
        .checked_add(hop::LEN)
        .and_then(|start| bytes.get(start..at))
    else {
        return FaceScope::Unresolved(identity, "the identity object runs past the record");
    };
    let named = match class {
        Some(name) => {
            let Some(run) = hops::own_words(name)
                .and_then(|words| words.checked_mul(4_usize))
                .and_then(|end| own.get(..end))
            else {
                return FaceScope::Unresolved(
                    identity,
                    "the class of the identity object writes other own words",
                );
            };
            match hops::face_id_list(name, producer, timestamp, run) {
                Some(list) => faces_with_list(inputs.faces, &list),
                None => {
                    return FaceScope::Unresolved(
                        identity,
                        "the class of the identity object writes other own words",
                    );
                }
            }
        }
        None => own_word_runs(own)
            .find_map(|run| {
                let faces = faces_with_words(inputs.faces, producer, timestamp, run);
                (faces.len() == 1).then_some(faces)
            })
            .unwrap_or_default(),
    };
    let Some(face) = sole(named) else {
        return FaceScope::Unresolved(identity, "the identity object names no single current face");
    };
    match inputs
        .geometry
        .faces
        .iter()
        .find(|row| row.id == face)
        .and_then(|row| row.color)
    {
        None => FaceScope::Face {
            face,
            identity,
            confirmed: false,
        },
        Some(stored) if stored == colour => FaceScope::Face {
            face,
            identity,
            confirmed: true,
        },
        Some(_) => FaceScope::Unresolved(
            identity,
            "the appearance colour differs from the colour stored on the face it names",
        ),
    }
}

pub(super) fn bump_unresolved(plan: &mut Plan, by: usize) {
    if let Some(next) = plan.unresolved.checked_add(by) {
        plan.unresolved = next;
    } else {
        debug_assert!(false, "unresolved appearance counter overflow");
    }
}

fn unresolved_face_scope(
    plan: &mut Plan,
    owner_class: &str,
    at: usize,
    packed_hex: String,
    (identity, reason): (String, &'static str),
) {
    bump_unresolved(plan, 1_usize);
    plan.unresolved_details
        .push(super::UnresolvedAppearanceBinding {
            owner_class: owner_class.to_owned(),
            identity,
            appearance_index: 0,
            reason: reason.to_owned(),
            source_offset: at,
            packed_hex: Some(packed_hex),
        });
}

#[derive(Clone, Default)]
pub(super) struct FeatureFaces {
    pub(super) resolved: BTreeSet<FaceId>,
    pub(super) uncertain: BTreeSet<FaceId>,
}

/// The faces that the feature made and those that its object can name. `None` where the feature made
/// no face, or where it or its object is not unique.
pub(super) fn feature_faces(
    inputs: &Inputs<'_>,
    source: u32,
    timestamp: u32,
) -> Option<FeatureFaces> {
    let object = feature_object(inputs, source)?;
    let faces: BTreeSet<_> = inputs
        .faces
        .iter()
        .filter(|identity| {
            identity.values.get(1) == Some(&source) && identity.values.get(2) == Some(&timestamp)
        })
        .map(|identity| identity.target.clone())
        .collect();
    (!faces.is_empty()).then(|| FeatureFaces {
        uncertain: object.other_faces(inputs, &faces),
        resolved: faces,
    })
}

/// The faces that the object of a feature without a face of its own can name. `None` where the
/// feature or its object is not unique.
pub(super) fn faces_of_others(inputs: &Inputs<'_>, source: u32) -> Option<FeatureFaces> {
    let resolved = BTreeSet::new();
    let uncertain = feature_object(inputs, source)?.other_faces(inputs, &resolved);
    Some(FeatureFaces {
        resolved,
        uncertain,
    })
}

/// The producers and timestamps of the faces that the one object of a feature names.
struct FeatureObject {
    uncertain_sources: BTreeSet<(u32, u32)>,
    unsupported_path: bool,
}

impl FeatureObject {
    fn other_faces(&self, inputs: &Inputs<'_>, faces: &BTreeSet<FaceId>) -> BTreeSet<FaceId> {
        inputs
            .faces
            .iter()
            .filter(|identity| {
                !faces.contains(&identity.target)
                    && (self.unsupported_path
                        || identity
                            .values
                            .get(1)
                            .zip(identity.values.get(2))
                            .is_some_and(|(source, timestamp)| {
                                self.uncertain_sources.contains(&(*source, *timestamp))
                            }))
            })
            .map(|identity| identity.target.clone())
            .collect()
    }
}

fn feature_object(inputs: &Inputs<'_>, source: u32) -> Option<FeatureObject> {
    let candidates = inputs
        .histories
        .iter()
        .flat_map(|history| &history.features)
        .filter(|feature| feature.source_value() == Some(source));
    let feature = sole(candidates)?;
    let nodes = inputs
        .read
        .nodes
        .iter()
        .filter(|node| node.native_ref == feature.id);
    sole(nodes)?;
    let mut objects = Vec::new();
    for lane in inputs.lanes {
        if let Some(span) = FeatureObjects::new(inputs.histories, lane).span(feature) {
            objects.push(&lane.native_payload[span]);
        }
    }
    let [object] = objects.as_slice() else {
        return None;
    };
    let mut uncertain_sources = BTreeSet::new();
    let mut unsupported_path = false;
    for class in crate::tessellation::class_intervals(object)
        .into_iter()
        .filter(|class| class.name == "moCompFace_c")
    {
        let part = &object[..class.content.end()];
        let mut paths = 0_usize;
        let content = class.content.start()..class.content.end();
        for at in crate::resolved_features::selections::component_vector_markers(part, content) {
            if let Some(components) =
                crate::resolved_features::selections::component_vector_path_at(part, at)
            {
                if let Some(next) = paths.checked_add(1_usize) {
                    paths = next;
                } else {
                    debug_assert!(false, "component path counter overflow");
                }
                for component in components {
                    if let Some(pair) = View::u32_le_at(component.type_signature.as_ref(), 4)
                        .zip(View::u32_le_at(component.type_signature.as_ref(), 8))
                    {
                        uncertain_sources.insert(pair);
                    }
                }
            } else {
                unsupported_path = true;
            }
        }
        unsupported_path |= paths == 0;
    }
    Some(FeatureObject {
        uncertain_sources,
        unsupported_path,
    })
}

pub(super) fn sections<'a>(scan: &'a ContainerScan<'_>) -> impl Iterator<Item = Section<'a>> {
    scan.sections().filter(|section| {
        matches!(
            section.name(),
            Some("ThirdPtyStore/VisualStates" | "ThirdPtyStore/VisualStates__ZLB")
        )
    })
}

pub(crate) fn resolve(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan,
    inputs: Inputs<'_>,
) -> Result<Plan, CodecError> {
    super::component_colours::resolve(ctx, scan, inputs)
}

/// The colours that a search for appearance records finds in `sections`, for the streams that
/// [`super::component_colours`] does not read.
pub(super) fn search(
    ctx: &DecodeContext<'_>,
    sections: &[Section<'_>],
    inputs: Inputs<'_>,
) -> Result<Plan, CodecError> {
    let mut plan = Plan::default();
    let eligible_pairs: BTreeSet<_> = inputs
        .faces
        .iter()
        .filter_map(|identity| Some((*identity.values.get(1)?, *identity.values.get(2)?)))
        .collect();
    let mut feature_cache = BTreeMap::<(u32, u32), Option<FeatureFaces>>::new();
    for &section in sections {
        let bytes = section.payload();
        let classes = crate::tessellation::class_intervals(bytes);
        let Some(bodies) = selected_bodies(ctx, bytes, &inputs.read.configurations)? else {
            bump_unresolved(&mut plan, 1_usize);
            plan.unresolved_details
                .push(super::UnresolvedAppearanceBinding {
                    owner_class: "VisualStates".to_owned(),
                    identity: section
                        .name()
                        .unwrap_or("ThirdPtyStore/VisualStates")
                        .to_owned(),
                    appearance_index: 0,
                    reason: "display-state scope does not resolve to active configuration bodies"
                        .to_owned(),
                    source_offset: 0,
                    packed_hex: None,
                });
            continue;
        };
        let scope = faces_of_bodies(inputs.geometry, &bodies);
        let declared: BTreeMap<usize, &str> = classes
            .iter()
            .map(|class| (class.content.start(), class.name.as_str()))
            .collect();
        for (index, class) in classes.iter().enumerate() {
            if class.name == "moVisualProperties_c" {
                let previous: Vec<_> = classes[..index]
                    .iter()
                    .rev()
                    .take(4)
                    .map(|class| class.name.as_str())
                    .collect();
                let chain = previous.starts_with(&[
                    "visStateVisualPropertiesAttribute_c",
                    "moUnitComponent_c",
                    "moCompHolder_c",
                ]) || previous.starts_with(&[
                    "visStateVisualStateAttribute_c",
                    "visStateVisualPropertiesAttribute_c",
                    "moUnitComponent_c",
                    "moCompHolder_c",
                ]) || previous.starts_with(&[
                    "moCompHolder_c",
                    "visStateVisualStateAttribute_c",
                    "visStateVisualPropertiesAttribute_c",
                    "moUnitComponent_c",
                ]);
                let attribute = classes[..index]
                    .iter()
                    .rev()
                    .find(|class| class.name == "visStateVisualPropertiesAttribute_c");
                let attribute_valid = attribute
                    .and_then(|class| bytes.get(class.content.start()..class.content.end()))
                    .is_some_and(|payload| {
                        payload == [1, 0, 0, 0] || payload == [1, 0, 0, 0, 0, 0]
                    });
                if chain && attribute_valid {
                    if let Some(definition) = super::definition_at(
                        ctx,
                        section,
                        class.content.start(),
                        class.class_offset,
                    )? {
                        for face in &scope {
                            merge(
                                &mut plan.faces,
                                face.clone(),
                                Choice {
                                    rank: 1,
                                    ordinal: section.ordinal(),
                                    definition: Some(definition.clone()),
                                },
                            );
                        }
                    }
                }
            }
            let rank = match class.name.as_str() {
                "moCompHolder_c" => 1,
                "moCompSolidBody_c" => 2,
                "moCompFeature_c" => 3,
                "moCompFace_c" => 4,
                name if crate::word::is_surf_id_rep_class(name) => 4,
                _ => continue,
            };
            let Some(last_record) = class.content.end().checked_sub(record::LEN - 1) else {
                continue;
            };
            for at in class.content.start()..last_record {
                let Some(definition) = record_definition(section, bytes, at) else {
                    continue;
                };
                if rank == 4 {
                    let resolved = match appearance_face(
                        bytes,
                        at,
                        &declared,
                        &inputs,
                        definition.color,
                    ) {
                        FaceScope::Face {
                            face,
                            identity,
                            confirmed,
                        } if scope.contains(&face) => {
                            if !confirmed {
                                plan.assumed.push(super::AssumedFaceTarget {
                                    owner_class: class.name.clone(),
                                    identity,
                                    reason: super::NO_STORED_COLOUR,
                                    source_offset: at,
                                    packed_hex: definition.packed_hex.clone(),
                                });
                            }
                            merge(
                                &mut plan.faces,
                                face.clone(),
                                Choice {
                                    rank: 4,
                                    ordinal: section.ordinal(),
                                    definition: Some(definition),
                                },
                            );
                            Some(face)
                        }
                        FaceScope::Face { face, .. } => {
                            unresolved_face_scope(&mut plan, &class.name, at, definition.packed_hex,
                                (face.as_str().to_owned(),
                                 "the face it names lies outside the active configuration's geometry"));
                            None
                        }
                        FaceScope::Unresolved(identity, reason) => {
                            unresolved_face_scope(
                                &mut plan,
                                &class.name,
                                at,
                                definition.packed_hex,
                                (identity, reason),
                            );
                            None
                        }
                    };
                    if resolved.is_none() {
                        for target in &scope {
                            merge(
                                &mut plan.faces,
                                target.clone(),
                                Choice {
                                    rank: 4,
                                    ordinal: section.ordinal(),
                                    definition: None,
                                },
                            );
                        }
                    }
                    continue;
                }
                let targets = match rank {
                    1 => Some(scope.clone()),
                    2 => body_identity(&bytes[class.content.start()..class.content.end()])
                        .and_then(|value| {
                            let candidates: BTreeSet<_> = inputs
                                .bodies
                                .iter()
                                .filter(|identity| {
                                    identity.values.as_slice() == [value]
                                        && bodies.contains(&identity.target)
                                })
                                .map(|identity| identity.target.clone())
                                .collect();
                            (candidates.len() == 1)
                                .then(|| faces_of_bodies(inputs.geometry, &candidates))
                        }),
                    3 => {
                        let source = at
                            .checked_add(record::FEATURE_SOURCE_ID)
                            .and_then(|off| View::u32_le_at(bytes, off));
                        let timestamp = at
                            .checked_add(record::FEATURE_TIMESTAMP)
                            .and_then(|off| View::u32_le_at(bytes, off));
                        source.zip(timestamp).and_then(|(source, timestamp)| {
                            if !eligible_pairs.contains(&(source, timestamp)) {
                                return None;
                            }
                            let faces = feature_cache
                                .entry((source, timestamp))
                                .or_insert_with(|| feature_faces(&inputs, source, timestamp))
                                .clone()?;
                            if !faces.uncertain.is_empty() {
                                bump_unresolved(&mut plan, 1_usize);
                                plan.unresolved_details.push(
                                    super::UnresolvedAppearanceBinding {
                                        owner_class: "moCompFace_c".to_owned(),
                                        identity: format!("{source}:{timestamp}"),
                                        appearance_index: 0,
                                        reason:
                                            "feature faces contain uncertain members outside the resolved set"
                                                .to_owned(),
                                        source_offset: at,
                                        packed_hex: Some(format!(
                                            "{packed:08x}",
                                            packed = at
                                                .checked_add(record::PACKED_COLOR)
                                                .and_then(|off| View::u32_le_at(bytes, off))
                                                .unwrap_or(0)
                                        )),
                                    },
                                );
                            }
                            for face in faces.uncertain.intersection(&scope) {
                                merge(
                                    &mut plan.faces,
                                    face.clone(),
                                    Choice {
                                        rank: 3,
                                        ordinal: section.ordinal(),
                                        definition: None,
                                    },
                                );
                            }
                            if let Ok(source) = FeatureSourceId::try_from(source) {
                                plan.feature_sources.insert(source);
                            }
                            Some(faces.resolved)
                        })
                    }
                    _ => None,
                };
                if let Some(targets) = targets {
                    for target in targets.intersection(&scope) {
                        merge(
                            &mut plan.faces,
                            target.clone(),
                            Choice {
                                rank,
                                ordinal: section.ordinal(),
                                definition: Some(definition.clone()),
                            },
                        );
                    }
                } else {
                    bump_unresolved(&mut plan, 1_usize);
                    plan.unresolved_details
                        .push(super::UnresolvedAppearanceBinding {
                            owner_class: class.name.clone(),
                            identity: match rank {
                                2 => "body".to_owned(),
                                3 => at
                                    .checked_add(record::FEATURE_SOURCE_ID)
                                    .and_then(|off| View::u32_le_at(bytes, off))
                                    .map(|source| source.to_string())
                                    .unwrap_or_default(),
                                _ => "face".to_owned(),
                            },
                            appearance_index: 0,
                            reason: "appearance target does not resolve to in-scope faces"
                                .to_owned(),
                            source_offset: at,
                            packed_hex: at
                                .checked_add(record::PACKED_COLOR)
                                .and_then(|off| View::u32_le_at(bytes, off))
                                .map(|packed| format!("{packed:08x}")),
                        });
                    for target in &scope {
                        merge(
                            &mut plan.faces,
                            target.clone(),
                            Choice {
                                rank,
                                ordinal: section.ordinal(),
                                definition: None,
                            },
                        );
                    }
                }
            }
        }
    }
    let missing = plan
        .faces
        .values()
        .filter(|choice| choice.definition.is_none())
        .count();
    bump_unresolved(&mut plan, missing);
    Ok(plan)
}

#[cfg(test)]
mod tests;
