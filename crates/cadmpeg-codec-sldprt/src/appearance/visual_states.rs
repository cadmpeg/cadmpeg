// SPDX-License-Identifier: Apache-2.0
//! Scoped native appearance ownership.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::Topology;
use cadmpeg_ir::ids::{BodyId, FaceId};
use cadmpeg_ir::topology::Color;

use super::AppearanceDefinition;
use crate::brep::attrib::NativeIdentity;
use crate::brep::feature_source::FeatureSourceId;
use crate::container::{ContainerScan, Section};
use crate::design_read::configurations::Configuration;
use crate::design_read::DesignRead;
use crate::layout::{
    identity_hop_body as hop, visual_component_body_prefix as body_prefix,
    visual_states_feature_appearance_prefix as record,
};
use crate::records::{FeatureHistory, FeatureInputLane};
use crate::resolved_features::hops;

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
}

fn merge(choices: &mut BTreeMap<FaceId, Choice>, face: FaceId, incoming: Choice) {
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

fn framed_string(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    at: usize,
) -> Result<Option<(String, usize)>, CodecError> {
    let Some(marker_end) = at.checked_add(3) else {
        return Ok(None);
    };
    if bytes.get(at..marker_end) != Some(&[0xff, 0xfe, 0xff]) {
        return Ok(None);
    }
    let Some(count) = bytes.get(at + 3).map(|n| usize::from(*n)) else {
        return Ok(None);
    };
    let end = at + 4 + count * 2;
    let Some(raw) = bytes.get(at + 4..end) else {
        return Ok(None);
    };
    match ctx.utf16le_text(raw, count, false, "decode native appearance state key") {
        Ok(value) => Ok(Some((value, end))),
        Err(CodecError::Malformed(_)) => Ok(None),
        Err(error) => Err(error),
    }
}

/// The configuration whose exact name prefixes `key`, where that name is the
/// only one that does.
fn named_configuration<'a>(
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

fn selected_bodies(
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
            if marker != [0xff, 0xfe, 0xff] {
                continue;
            }
            if let Some((key, _)) = framed_string(ctx, part, at)? {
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

fn faces_of_bodies(geometry: &Topology, bodies: &BTreeSet<BodyId>) -> BTreeSet<FaceId> {
    let shells: BTreeSet<_> = geometry
        .regions
        .iter()
        .filter(|region| bodies.contains(&region.body))
        .flat_map(cadmpeg_ir::topology::Region::stated_shells)
        .collect();
    geometry
        .faces
        .iter()
        .filter(|face| shells.contains(&face.shell))
        .map(|face| face.id.clone())
        .collect()
}

fn body_identity(bytes: &[u8]) -> Option<u32> {
    let bytes = bytes.get(..body_prefix::LEN)?;
    let token = View::u16_le_at(bytes, body_prefix::CLASS_TOKEN)?;
    let identity = View::u32_le_at(bytes, body_prefix::IDENTITY)?;
    (token > 0x8000
        && token != u16::MAX
        && bytes.get(
            body_prefix::ZERO_PADDING
                ..body_prefix::ZERO_PADDING + body_prefix::ZERO_PADDING_VALUE.len(),
        ) == Some(&body_prefix::ZERO_PADDING_VALUE)
        && identity != 0
        && identity != u32::MAX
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

/// The head of an identity object: the producer and the timestamp it names.
fn identity_head(bytes: &[u8], head: usize) -> Option<(u32, u32)> {
    if View::u16_le_at(bytes, head + hop::ZERO)? != hop::ZERO_VALUE {
        return None;
    }
    let tag = View::u16_le_at(bytes, head + hop::RECORD_TAG)?;
    let document = View::u16_le_at(bytes, head + hop::DOCUMENT)?;
    if tag & 0x8000 == 0 || document & 0x8000 != 0 || document == 0 {
        return None;
    }
    let producer = View::u32_le_at(bytes, head + hop::PRODUCER)
        .filter(|value| *value != 0 && *value != u32::MAX)?;
    let timestamp = View::u32_le_at(bytes, head + hop::TIMESTAMP)
        .filter(|value| *value != 0 && *value != u32::MAX)?;
    Some((producer, timestamp))
}

/// The identity object that ends at `at`, and the class that opens it where a
/// declaration does.
fn abutting_identity<'a>(
    bytes: &[u8],
    at: usize,
    declared: &BTreeMap<usize, &'a str>,
) -> Option<(usize, Option<&'a str>)> {
    let mut unclassified = None;
    for words in 0..=IDENTITY_OWN_WORDS {
        let Some(head) = at.checked_sub(hop::LEN + 4 * words) else {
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

/// The faces whose `FACE_ID_2001` list starts with `list`. A list that carries
/// further path fields still carries the words before them.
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
            values.len() > 4
                && values.len() - 4 >= words
                && values.get(1) == Some(&producer)
                && values.get(2) == Some(&timestamp)
                && (0..words)
                    .all(|field| View::u32_le_at(own, 4 * field) == Some(values[4 + field]))
        })
        .map(|identity| identity.target.clone())
        .collect()
}

/// The words of an identity object's own-word run, longest first, at least one
/// word. The object can end up to two words before the record it targets
/// (`sldprt.md` §8). A run that compares no word names a face on the producer
/// and the timestamp alone, which the record does not state.
fn own_word_runs(own: &[u8]) -> impl Iterator<Item = &[u8]> {
    (1..=own.len() / 4)
        .rev()
        .map(move |words| &own[..4 * words])
}

/// What a face-scope appearance record names.
enum FaceScope {
    /// The one face its identity object names, the identity it carries, and
    /// whether the colour stored on that face confirms the join.
    Face {
        face: FaceId,
        identity: String,
        confirmed: bool,
    },
    /// The identity it carries or the reason no face follows from it.
    Unresolved(String, &'static str),
}

/// The face a face-scope appearance record at `at` of `colour` names among
/// `faces`, and whether that face stores `colour`.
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
    let Some(own) = bytes.get(head + hop::LEN..at) else {
        return FaceScope::Unresolved(identity, "the identity object runs past the record");
    };
    let named = match class {
        Some(name) => {
            let Some(run) = hops::own_words(name).and_then(|words| own.get(..4 * words)) else {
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
    let mut named = named.into_iter();
    let (Some(face), None) = (named.next(), named.next()) else {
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

/// Count a face-scope instance that names no face, and keep its record.
fn unresolved_face_scope(
    plan: &mut Plan,
    owner_class: &str,
    at: usize,
    packed_hex: String,
    (identity, reason): (String, &'static str),
) {
    plan.unresolved += 1;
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

#[derive(Clone)]
struct FeatureFaces {
    resolved: BTreeSet<FaceId>,
    uncertain: BTreeSet<FaceId>,
}

fn feature_faces(inputs: &Inputs<'_>, source: u32, timestamp: u32) -> Option<FeatureFaces> {
    let candidates: Vec<_> = inputs
        .histories
        .iter()
        .flat_map(|history| &history.features)
        .filter(|feature| feature.source_value() == Some(source))
        .collect();
    let [feature] = candidates.as_slice() else {
        return None;
    };
    let mut nodes = inputs
        .read
        .nodes
        .iter()
        .filter(|node| node.native_ref == feature.id);
    nodes.next()?;
    if nodes.next().is_some() {
        return None;
    }
    let mut objects = Vec::new();
    for lane in inputs.lanes {
        if let Some(name) =
            crate::resolved_features::scalars::FeatureObjectNames::new(&lane.names).of(feature)
        {
            objects.push((lane, name));
        }
    }
    let [(lane, name)] = objects.as_slice() else {
        return None;
    };
    let start = usize::try_from(name.offset).ok()?;
    let names = crate::resolved_features::scalars::FeatureObjectNames::new(&lane.names);
    let end = crate::resolved_features::scalars::FeatureObjectStarts::new(inputs.histories, &names)
        .end(name.offset, lane.native_payload.len());
    let object = lane.native_payload.get(start..end)?;
    let faces: BTreeSet<_> = inputs
        .faces
        .iter()
        .filter(|identity| {
            identity.values.get(1) == Some(&source) && identity.values.get(2) == Some(&timestamp)
        })
        .map(|identity| identity.target.clone())
        .collect();
    let mut uncertain_sources = BTreeSet::new();
    let mut unsupported_path = false;
    for class in crate::tessellation::class_intervals(object)
        .into_iter()
        .filter(|class| class.name == "moCompFace_c")
    {
        let part = &object[..class.content.end()];
        let mut paths = 0;
        let Some(last_marker) = class.content.end().checked_sub(15) else {
            continue;
        };
        for at in class.content.start()..last_marker {
            if part.get(at..at + 16)
                != Some(&crate::resolved_features::selections::COMPACT_EDGE_VECTOR_MARKER)
            {
                continue;
            }
            if let Some(components) =
                crate::resolved_features::selections::component_vector_path_at(part, at)
            {
                paths += 1;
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
    let uncertain = inputs
        .faces
        .iter()
        .filter(|identity| {
            !faces.contains(&identity.target)
                && (unsupported_path
                    || identity
                        .values
                        .get(1)
                        .zip(identity.values.get(2))
                        .is_some_and(|(source, timestamp)| {
                            uncertain_sources.contains(&(*source, *timestamp))
                        }))
        })
        .map(|identity| identity.target.clone())
        .collect();
    (!faces.is_empty()).then_some(FeatureFaces {
        resolved: faces,
        uncertain,
    })
}

pub(crate) fn resolve(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan,
    inputs: Inputs<'_>,
) -> Result<Plan, CodecError> {
    let mut plan = Plan::default();
    let eligible_pairs: BTreeSet<_> = inputs
        .faces
        .iter()
        .filter_map(|identity| Some((*identity.values.get(1)?, *identity.values.get(2)?)))
        .collect();
    let mut feature_cache = BTreeMap::<(u32, u32), Option<FeatureFaces>>::new();
    for section in scan.sections().filter(|section| {
        matches!(
            section.name(),
            Some("ThirdPtyStore/VisualStates" | "ThirdPtyStore/VisualStates__ZLB")
        )
    }) {
        let bytes = section.payload();
        let classes = crate::tessellation::class_intervals(bytes);
        let Some(bodies) = selected_bodies(ctx, bytes, &inputs.read.configurations)? else {
            plan.unresolved += 1;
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
                name if name.ends_with("SurfIdRep_c") => 4,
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
                    for target in &scope {
                        if resolved.as_ref() == Some(target) {
                            continue;
                        }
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
                        let source = View::u32_le_at(bytes, at + record::FEATURE_SOURCE_ID);
                        let timestamp = View::u32_le_at(bytes, at + record::FEATURE_TIMESTAMP);
                        source.zip(timestamp).and_then(|(source, timestamp)| {
                            if !eligible_pairs.contains(&(source, timestamp)) {
                                return None;
                            }
                            let faces = feature_cache
                                .entry((source, timestamp))
                                .or_insert_with(|| feature_faces(&inputs, source, timestamp))
                                .clone()?;
                            if !faces.uncertain.is_empty() {
                                plan.unresolved += 1;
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
                                            packed = View::u32_le_at(
                                                bytes,
                                                at + record::PACKED_COLOR
                                            )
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
                    plan.unresolved += 1;
                    plan.unresolved_details
                        .push(super::UnresolvedAppearanceBinding {
                            owner_class: class.name.clone(),
                            identity: match rank {
                                2 => "body".to_owned(),
                                3 => View::u32_le_at(bytes, at + record::FEATURE_SOURCE_ID)
                                    .map(|source| source.to_string())
                                    .unwrap_or_default(),
                                _ => "face".to_owned(),
                            },
                            appearance_index: 0,
                            reason: "appearance target does not resolve to in-scope faces"
                                .to_owned(),
                            source_offset: at,
                            packed_hex: View::u32_le_at(bytes, at + record::PACKED_COLOR)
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
    plan.unresolved += plan
        .faces
        .values()
        .filter(|choice| choice.definition.is_none())
        .count();
    Ok(plan)
}

#[cfg(test)]
mod tests;
