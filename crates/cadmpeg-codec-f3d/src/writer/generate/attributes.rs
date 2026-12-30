// SPDX-License-Identifier: Apache-2.0
//! Source-less attribute, link, and tag encoders.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeSet, HashMap, HashSet};

use cadmpeg_core::CodecError;
use cadmpeg_f3d_native::native::F3dNative;
use cadmpeg_f3d_native::records::{
    recipes::CreationTimestamp,
    sketch_links::{
        PersistentDesignLink, PersistentSubentityTag, SketchCurveLink,
        SKETCH_LINK_SENSE_UNCONSTRAINED,
    },
};
use cadmpeg_ir::attributes::AttributeTarget;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::topology::{Body, Color, Edge, Face};

use super::native_bytes::{
    native_f64, native_i64, native_ident, native_record_index, native_ref, native_string,
    native_subident,
};

struct IndexedTimestamp<'a> {
    source: &'a CreationTimestamp,
    ordinal: Option<usize>,
}

/// The entities whose attribute chains hold sketch-curve links (asm.md,
/// `sketch_attrib_def`), in the order of the written link records.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(super) enum LinkOwner {
    Edge,
    Coedge,
    Vertex,
}

impl LinkOwner {
    pub(super) fn of(target: &AttributeTarget) -> Option<(Self, &str)> {
        match target {
            AttributeTarget::Edge(id) => Some((Self::Edge, id.as_str())),
            AttributeTarget::Coedge(id) => Some((Self::Coedge, id.as_str())),
            AttributeTarget::Vertex(id) => Some((Self::Vertex, id.as_str())),
            _ => None,
        }
    }
}

struct RecordCounts<'a> {
    body_colors: Vec<usize>,
    face_colors: Vec<usize>,
    colors: usize,
    body_names: HashMap<&'a str, usize>,
    face_names: HashMap<&'a str, usize>,
    names: usize,
    links: usize,
}

impl<'a> RecordCounts<'a> {
    fn new(target: &'a CadIr, links: usize) -> Result<Self, CodecError> {
        let geometry = &target.geometry;
        let mut colors = 0_usize;
        let mut before = |colored: bool| -> Result<usize, CodecError> {
            let preceding = colors;
            colors = colors.checked_add(usize::from(colored)).ok_or_else(|| {
                CodecError::NotImplemented("attribute color count overflows usize".into())
            })?;
            Ok(preceding)
        };
        let body_colors = geometry
            .bodies
            .iter()
            .map(|body| before(body.color.is_some()))
            .collect::<Result<Vec<_>, _>>()?;
        let face_colors = geometry
            .faces
            .iter()
            .map(|face| before(face.color.is_some()))
            .collect::<Result<Vec<_>, _>>()?;
        let mut names = 0_usize;
        let mut body_names = HashMap::with_capacity(geometry.bodies.len());
        for body in &geometry.bodies {
            body_names.entry(body.id.as_str()).or_insert(names);
            names = names
                .checked_add(usize::from(body.name.is_some()))
                .ok_or_else(|| {
                    CodecError::NotImplemented("attribute name count overflows usize".into())
                })?;
        }
        let mut face_names = HashMap::with_capacity(geometry.faces.len());
        for face in &geometry.faces {
            face_names.entry(face.id.as_str()).or_insert(names);
            names = names
                .checked_add(usize::from(face.name.is_some()))
                .ok_or_else(|| {
                    CodecError::NotImplemented("attribute name count overflows usize".into())
                })?;
        }
        Ok(Self {
            body_colors,
            face_colors,
            colors,
            body_names,
            face_names,
            names,
            links,
        })
    }
}

pub(super) struct AttributeIndex<'a> {
    counts: RecordCounts<'a>,
    before_body_groups: usize,
    before_face_groups: usize,
    before_edge_groups: usize,
    before_sketch_links: usize,
    before_timestamps: usize,
    creation_timestamps: &'a [CreationTimestamp],
    body_group_ordinals: HashMap<String, usize>,
    face_group_ordinals: HashMap<String, (usize, usize)>,
    edge_group_ordinals: HashMap<String, (usize, usize)>,
    sketch_ordinals: HashMap<(LinkOwner, &'a str), usize>,
    body_links: HashMap<&'a str, Vec<&'a PersistentDesignLink>>,
    face_tags: HashMap<&'a str, Vec<&'a PersistentSubentityTag>>,
    edge_tags: HashMap<&'a str, Vec<&'a PersistentSubentityTag>>,
    body_timestamps: HashMap<&'a str, IndexedTimestamp<'a>>,
    face_timestamps: HashMap<&'a str, IndexedTimestamp<'a>>,
    edge_timestamps: HashMap<&'a str, IndexedTimestamp<'a>>,
    coedge_timestamps: HashMap<&'a str, IndexedTimestamp<'a>>,
    vertex_timestamps: HashMap<&'a str, IndexedTimestamp<'a>>,
    sketch_links: HashMap<LinkOwner, HashMap<&'a str, Vec<&'a SketchCurveLink>>>,
    body_keys: HashMap<&'a str, i64>,
}

#[derive(Clone, Copy)]
pub(super) struct AttributeOwnerStarts {
    pub(super) body: i64,
    pub(super) face: i64,
    pub(super) coedge: i64,
    pub(super) edge: i64,
    pub(super) vertex: i64,
}

impl<'a> AttributeIndex<'a> {
    /// The index with the ASM body key of each body of `target` set to
    /// `key` of its ordinal: a Base Feature design keys its history stream's
    /// bodies from `0` and its snapshot stream's bodies `-1` (f3d.md §3.1,
    /// "Archive members of a Base Feature design").
    pub(super) fn with_body_keys(mut self, target: &'a CadIr, key: impl Fn(i64) -> i64) -> Self {
        self.body_keys = (0..)
            .zip(&target.geometry.bodies)
            .map(|(ordinal, body)| (body.id.as_str(), key(ordinal)))
            .collect();
        self
    }

    pub(super) fn new(target: &'a CadIr, native: &'a F3dNative) -> Result<Self, CodecError> {
        let mut body_links: HashMap<_, Vec<_>> = HashMap::new();
        let body_keys = emitted_body_keys(target, native);
        for link in &native.persistent_design_links {
            if let cadmpeg_ir::attributes::AttributeTarget::Body(id) = &link.target {
                body_links.entry(id.as_str()).or_default().push(link);
            }
        }
        for group in body_links.values_mut() {
            group.sort_by_key(|link| link.ordinal);
        }
        let mut face_tags: HashMap<_, Vec<_>> = HashMap::new();
        let mut edge_tags: HashMap<_, Vec<_>> = HashMap::new();
        for tag in &native.persistent_subentity_tags {
            match &tag.target {
                cadmpeg_ir::attributes::AttributeTarget::Face(id) => {
                    face_tags.entry(id.as_str()).or_default().push(tag);
                }
                cadmpeg_ir::attributes::AttributeTarget::Edge(id) => {
                    edge_tags.entry(id.as_str()).or_default().push(tag);
                }
                _ => {}
            }
        }
        for group in face_tags.values_mut().chain(edge_tags.values_mut()) {
            group.sort_by_key(|tag| (tag.attribute_id(), tag.ordinal));
        }
        let mut body_timestamps = HashMap::new();
        let mut face_timestamps = HashMap::new();
        let mut edge_timestamps = HashMap::new();
        let mut coedge_timestamps = HashMap::new();
        let mut vertex_timestamps = HashMap::new();
        for timestamp in &native.creation_timestamps {
            match &timestamp.target {
                cadmpeg_ir::attributes::AttributeTarget::Body(id) => {
                    body_timestamps
                        .entry(id.as_str())
                        .or_insert(IndexedTimestamp {
                            source: timestamp,
                            ordinal: None,
                        });
                }
                cadmpeg_ir::attributes::AttributeTarget::Face(id) => {
                    face_timestamps
                        .entry(id.as_str())
                        .or_insert(IndexedTimestamp {
                            source: timestamp,
                            ordinal: None,
                        });
                }
                cadmpeg_ir::attributes::AttributeTarget::Edge(id) => {
                    edge_timestamps
                        .entry(id.as_str())
                        .or_insert(IndexedTimestamp {
                            source: timestamp,
                            ordinal: None,
                        });
                }
                cadmpeg_ir::attributes::AttributeTarget::Coedge(id) => {
                    coedge_timestamps
                        .entry(id.as_str())
                        .or_insert(IndexedTimestamp {
                            source: timestamp,
                            ordinal: None,
                        });
                }
                cadmpeg_ir::attributes::AttributeTarget::Vertex(id) => {
                    vertex_timestamps
                        .entry(id.as_str())
                        .or_insert(IndexedTimestamp {
                            source: timestamp,
                            ordinal: None,
                        });
                }
                _ => {}
            }
        }
        let mut sketch_links: HashMap<_, HashMap<_, Vec<_>>> = HashMap::new();
        for link in &native.sketch_curve_links {
            if let Some((owner, id)) = LinkOwner::of(&link.target) {
                sketch_links
                    .entry(owner)
                    .or_default()
                    .entry(id)
                    .or_default()
                    .push(link);
            }
        }
        let mut split_ordinal = 0_usize;
        macro_rules! split_timestamp_ordinals {
            ($items:expr, $timestamps:expr) => {
                for item in $items {
                    if let Some(timestamp) = $timestamps.get_mut(item.id.as_str()) {
                        timestamp.ordinal = Some(split_ordinal);
                        split_ordinal = split_ordinal.checked_add(1_usize).ok_or_else(|| {
                            CodecError::NotImplemented(
                                "creation timestamp count overflows usize".into(),
                            )
                        })?;
                    }
                }
            };
        }
        split_timestamp_ordinals!(&target.geometry.bodies, body_timestamps);
        split_timestamp_ordinals!(&target.geometry.faces, face_timestamps);
        split_timestamp_ordinals!(&target.geometry.edges, edge_timestamps);
        split_timestamp_ordinals!(&target.geometry.coedges, coedge_timestamps);
        split_timestamp_ordinals!(&target.geometry.vertices, vertex_timestamps);
        let body_group_ordinals: HashMap<String, usize> = target
            .geometry
            .bodies
            .iter()
            .filter(|body| body_links.contains_key(body.id.as_str()))
            .enumerate()
            .map(|(ordinal, body)| (body.id.as_str().to_owned(), ordinal))
            .collect();
        let mut face_group_ordinals = HashMap::new();
        let mut face_group_count = 0_usize;
        for face in &target.geometry.faces {
            if let Some(tags) = face_tags.get(face.id.as_str()) {
                let count = tag_group_count(tags);
                face_group_ordinals.insert(face.id.as_str().to_owned(), (face_group_count, count));
                face_group_count = face_group_count.checked_add(count).ok_or_else(|| {
                    CodecError::NotImplemented("face tag group count overflows usize".into())
                })?;
            }
        }
        let mut edge_group_ordinals = HashMap::new();
        let mut edge_group_count = 0_usize;
        for edge in &target.geometry.edges {
            if let Some(tags) = edge_tags.get(edge.id.as_str()) {
                let count = tag_group_count(tags);
                edge_group_ordinals.insert(edge.id.as_str().to_owned(), (edge_group_count, count));
                edge_group_count = edge_group_count.checked_add(count).ok_or_else(|| {
                    CodecError::NotImplemented("edge tag group count overflows usize".into())
                })?;
            }
        }
        let links = sketch_links
            .values()
            .flat_map(HashMap::values)
            .try_fold(0_usize, |total, group| total.checked_add(group.len()))
            .ok_or_else(|| {
                CodecError::NotImplemented("sketch link count overflows usize".into())
            })?;
        let mut sketch_ordinals = HashMap::new();
        let mut preceding = 0_usize;
        let owners = target
            .geometry
            .edges
            .iter()
            .map(|edge| (LinkOwner::Edge, edge.id.as_str()))
            .chain(
                target
                    .geometry
                    .coedges
                    .iter()
                    .map(|coedge| (LinkOwner::Coedge, coedge.id.as_str())),
            )
            .chain(
                target
                    .geometry
                    .vertices
                    .iter()
                    .map(|vertex| (LinkOwner::Vertex, vertex.id.as_str())),
            );
        for (owner, id) in owners {
            if let Some(links) = sketch_links.get(&owner).and_then(|links| links.get(id)) {
                sketch_ordinals.insert((owner, id), preceding);
                preceding = preceding.checked_add(links.len()).ok_or_else(|| {
                    CodecError::NotImplemented("sketch link ordinal overflows usize".into())
                })?;
            }
        }
        let counts = RecordCounts::new(target, links)?;
        let overflow =
            || CodecError::NotImplemented("attribute record count overflows usize".into());
        let before_body_groups = counts
            .colors
            .checked_add(counts.names)
            .ok_or_else(overflow)?;
        let before_face_groups = before_body_groups
            .checked_add(body_group_ordinals.len())
            .ok_or_else(overflow)?;
        let before_edge_groups = before_face_groups
            .checked_add(face_group_count)
            .ok_or_else(overflow)?;
        let before_sketch_links = before_edge_groups
            .checked_add(edge_group_count)
            .ok_or_else(overflow)?;
        let before_timestamps = before_sketch_links
            .checked_add(counts.links)
            .ok_or_else(overflow)?;
        Ok(Self {
            counts,
            before_body_groups,
            before_face_groups,
            before_edge_groups,
            before_sketch_links,
            before_timestamps,
            creation_timestamps: &native.creation_timestamps,
            body_group_ordinals,
            face_group_ordinals,
            edge_group_ordinals,
            sketch_ordinals,
            body_links,
            face_tags,
            edge_tags,
            body_timestamps,
            face_timestamps,
            edge_timestamps,
            coedge_timestamps,
            vertex_timestamps,
            sketch_links,
            body_keys,
        })
    }

    fn indexed_timestamp(
        &self,
        target: &cadmpeg_ir::attributes::AttributeTarget,
    ) -> Option<&IndexedTimestamp<'a>> {
        use cadmpeg_ir::attributes::AttributeTarget;
        match target {
            AttributeTarget::Body(id) => self.body_timestamps.get(id.as_str()),
            AttributeTarget::Face(id) => self.face_timestamps.get(id.as_str()),
            AttributeTarget::Edge(id) => self.edge_timestamps.get(id.as_str()),
            AttributeTarget::Coedge(id) => self.coedge_timestamps.get(id.as_str()),
            AttributeTarget::Vertex(id) => self.vertex_timestamps.get(id.as_str()),
            _ => None,
        }
    }
    fn timestamp(&self, target: &AttributeTarget) -> Option<&'a CreationTimestamp> {
        self.indexed_timestamp(target)
            .map(|timestamp| timestamp.source)
    }

    fn timestamp_ordinal(&self, target: &AttributeTarget) -> Option<usize> {
        self.indexed_timestamp(target)
            .and_then(|timestamp| timestamp.ordinal)
    }
}

pub(super) fn source_less_body_key(
    index: &AttributeIndex<'_>,
    body: &Body,
) -> Result<i64, CodecError> {
    index
        .body_keys
        .get(body.id.as_str())
        .copied()
        .ok_or_else(|| {
            CodecError::malformed(format_args!(
                "body {} has no ASM body key in the written document",
                body.id
            ))
        })
}

fn emitted_body_keys<'a>(target: &'a CadIr, native: &'a F3dNative) -> HashMap<&'a str, i64> {
    let mut retained = HashMap::new();
    for key in &native.body_native_keys {
        retained
            .entry(key.body.as_str())
            .or_insert(key.asm_body_key);
    }
    let bodies = &target.geometry.bodies;
    let mut keys = HashMap::with_capacity(bodies.len());
    let mut used = HashSet::new();
    for body in bodies {
        match retained.get(body.id.as_str()) {
            Some(None) => {
                keys.insert(body.id.as_str(), -1);
            }
            Some(Some(key)) => {
                if let Ok(key) = i64::try_from(*key) {
                    if used.insert(key) {
                        keys.insert(body.id.as_str(), key);
                    }
                }
            }
            None => {}
        }
    }
    let highest = used.iter().copied().max().unwrap_or(0);
    let mut next = i64::try_from(bodies.len())
        .ok()
        .map(|count| count.max(highest));
    for (ordinal, body) in bodies.iter().enumerate() {
        if keys.contains_key(body.id.as_str()) {
            continue;
        }
        let Some(key) = i64::try_from(ordinal)
            .ok()
            .and_then(|ordinal| ordinal.checked_add(1))
            .filter(|key| !used.contains(key))
            .or_else(|| {
                let key = next?.checked_add(1)?;
                next = Some(key);
                Some(key)
            })
        else {
            continue;
        };
        used.insert(key);
        keys.insert(body.id.as_str(), key);
    }
    keys
}

#[derive(Clone, Copy)]
enum ColorOwner {
    Body,
    Face,
}

fn color_attribute_ref(
    index: &AttributeIndex<'_>,
    ordinal: usize,
    owner: ColorOwner,
    attribute_start: i64,
) -> Result<i64, CodecError> {
    let preceding = match owner {
        ColorOwner::Body => index.counts.body_colors[ordinal],
        ColorOwner::Face => index.counts.face_colors[ordinal],
    };
    native_record_index(attribute_start, preceding)
}

fn creation_timestamp<'a>(
    index: &'a AttributeIndex<'_>,
    entity: &cadmpeg_ir::attributes::AttributeTarget,
) -> Option<&'a CreationTimestamp> {
    index.timestamp(entity)
}

fn timestamp_attribute_ordinal(
    index: &AttributeIndex<'_>,
    entity: &cadmpeg_ir::attributes::AttributeTarget,
) -> Option<usize> {
    index.timestamp_ordinal(entity)
}

pub(super) fn timestamp_attribute_ref(
    index: &AttributeIndex<'_>,
    entity: &cadmpeg_ir::attributes::AttributeTarget,
    attribute_start: i64,
) -> Result<Option<i64>, CodecError> {
    timestamp_attribute_ordinal(index, entity)
        .map(|ordinal| {
            let record = index
                .before_timestamps
                .checked_add(ordinal)
                .ok_or_else(|| {
                    CodecError::NotImplemented(
                        "timestamp attribute record index overflows usize".into(),
                    )
                })?;
            native_record_index(attribute_start, record)
        })
        .transpose()
}

fn body_persistent_links<'i, 'n>(
    index: &'i AttributeIndex<'n>,
    body: &Body,
) -> &'i [&'n PersistentDesignLink] {
    index
        .body_links
        .get(body.id.as_str())
        .map_or(&[], Vec::as_slice)
}

fn face_persistent_tags<'i, 'n>(
    index: &'i AttributeIndex<'n>,
    face: &Face,
) -> &'i [&'n PersistentSubentityTag] {
    index
        .face_tags
        .get(face.id.as_str())
        .map_or(&[], Vec::as_slice)
}

fn edge_persistent_tags<'i, 'n>(
    index: &'i AttributeIndex<'n>,
    edge: &Edge,
) -> &'i [&'n PersistentSubentityTag] {
    index
        .edge_tags
        .get(edge.id.as_str())
        .map_or(&[], Vec::as_slice)
}

fn body_persistent_attribute_ref(
    index: &AttributeIndex<'_>,
    body: &Body,
    attribute_start: i64,
) -> Result<Option<i64>, CodecError> {
    if body_persistent_links(index, body).is_empty() {
        return Ok(None);
    }
    let ordinal = index.body_group_ordinals[body.id.as_str()];
    let record = index
        .before_body_groups
        .checked_add(ordinal)
        .ok_or_else(|| {
            CodecError::NotImplemented("body group record index overflows usize".into())
        })?;
    native_record_index(attribute_start, record).map(Some)
}

fn body_name_attribute_ref(
    index: &AttributeIndex<'_>,
    body: &Body,
    attribute_start: i64,
) -> Result<Option<i64>, CodecError> {
    if body.name.is_none() {
        return Ok(None);
    }
    let ordinal = index.counts.body_names[body.id.as_str()];
    let record = index.counts.colors.checked_add(ordinal).ok_or_else(|| {
        CodecError::NotImplemented("name attribute record index overflows usize".into())
    })?;
    native_record_index(attribute_start, record).map(Some)
}

#[derive(Clone, Copy)]
pub(super) enum AttributeOwner<'a> {
    Body(&'a Body),
    Face(&'a Face),
}

pub(super) fn owner_attribute_ref(
    index: &AttributeIndex<'_>,
    owner: AttributeOwner<'_>,
    ordinal: usize,
    attribute_start: i64,
) -> Result<i64, CodecError> {
    let (has_color, color_owner) = match owner {
        AttributeOwner::Body(body) => (body.color.is_some(), ColorOwner::Body),
        AttributeOwner::Face(face) => (face.color.is_some(), ColorOwner::Face),
    };
    if has_color {
        return color_attribute_ref(index, ordinal, color_owner, attribute_start);
    }
    let name = match owner {
        AttributeOwner::Body(body) => body_name_attribute_ref(index, body, attribute_start),
        AttributeOwner::Face(face) => face_name_attribute_ref(index, face, attribute_start),
    }?;
    if let Some(reference) = name {
        return Ok(reference);
    }
    let persistent = match owner {
        AttributeOwner::Body(body) => body_persistent_attribute_ref(index, body, attribute_start),
        AttributeOwner::Face(face) => tag_group_ref(
            &index.face_group_ordinals,
            index.before_face_groups,
            face.id.as_str(),
            attribute_start,
            false,
        ),
    }?;
    if let Some(reference) = persistent {
        return Ok(reference);
    }
    let entity = match owner {
        AttributeOwner::Body(body) => AttributeTarget::Body(body.id.clone()),
        AttributeOwner::Face(face) => AttributeTarget::Face(face.id.clone()),
    };
    Ok(timestamp_attribute_ref(index, &entity, attribute_start)?.unwrap_or(-1))
}

fn tag_group_count(tags: &[&PersistentSubentityTag]) -> usize {
    tags.chunk_by(|a, b| a.attribute_id() == b.attribute_id())
        .count()
}

fn tag_group_ref(
    ordinals: &HashMap<String, (usize, usize)>,
    base: usize,
    id: &str,
    attribute_start: i64,
    last: bool,
) -> Result<Option<i64>, CodecError> {
    let Some(&(ordinal, count)) = ordinals.get(id) else {
        return Ok(None);
    };
    let offset = if last {
        count
            .checked_sub(1_usize)
            .and_then(|step| ordinal.checked_add(step))
            .ok_or_else(|| CodecError::NotImplemented("tag group offset overflows usize".into()))?
    } else {
        ordinal
    };
    let record = base.checked_add(offset).ok_or_else(|| {
        CodecError::NotImplemented("tag group record index overflows usize".into())
    })?;
    native_record_index(attribute_start, record).map(Some)
}

fn face_name_attribute_ref(
    index: &AttributeIndex<'_>,
    face: &Face,
    attribute_start: i64,
) -> Result<Option<i64>, CodecError> {
    if face.name.is_none() {
        return Ok(None);
    }
    let ordinal = index.counts.face_names[face.id.as_str()];
    let record = index.counts.colors.checked_add(ordinal).ok_or_else(|| {
        CodecError::NotImplemented("name attribute record index overflows usize".into())
    })?;
    native_record_index(attribute_start, record).map(Some)
}

pub(super) fn edge_persistent_attribute_ref(
    index: &AttributeIndex<'_>,
    edge: &Edge,
    _edge_ordinal: usize,
    attribute_start: i64,
) -> Result<Option<i64>, CodecError> {
    tag_group_ref(
        &index.edge_group_ordinals,
        index.before_edge_groups,
        edge.id.as_str(),
        attribute_start,
        false,
    )
}

fn sketch_links<'i, 'n>(
    index: &'i AttributeIndex<'n>,
    owner: LinkOwner,
    id: &str,
) -> &'i [&'n SketchCurveLink] {
    index
        .sketch_links
        .get(&owner)
        .and_then(|links| links.get(id))
        .map_or(&[], Vec::as_slice)
}

fn sketch_link_ref(
    index: &AttributeIndex<'_>,
    owner: LinkOwner,
    id: &str,
    link: usize,
    attribute_start: i64,
) -> Result<i64, CodecError> {
    let offset = index
        .before_sketch_links
        .checked_add(index.sketch_ordinals[&(owner, id)])
        .and_then(|base| base.checked_add(link))
        .ok_or_else(|| {
            CodecError::NotImplemented("sketch link record index overflows usize".into())
        })?;
    native_record_index(attribute_start, offset)
}

fn last_sketch_link_ref(
    index: &AttributeIndex<'_>,
    owner: LinkOwner,
    id: &str,
    attribute_start: i64,
) -> Result<Option<i64>, CodecError> {
    match sketch_links(index, owner, id).len() {
        0 => Ok(None),
        links => {
            let last = links.checked_sub(1_usize).ok_or_else(|| {
                CodecError::NotImplemented("sketch link ordinal underflows usize".into())
            })?;
            sketch_link_ref(index, owner, id, last, attribute_start).map(Some)
        }
    }
}

pub(super) fn link_chain_attribute_ref(
    index: &AttributeIndex<'_>,
    entity: &AttributeTarget,
    attribute_start: i64,
) -> Result<i64, CodecError> {
    if let Some((owner, id)) = LinkOwner::of(entity) {
        if !sketch_links(index, owner, id).is_empty() {
            return sketch_link_ref(index, owner, id, 0, attribute_start);
        }
    }
    Ok(timestamp_attribute_ref(index, entity, attribute_start)?.unwrap_or(-1))
}

fn attribute_before_timestamp(
    target: &CadIr,
    index: &AttributeIndex<'_>,
    entity: &AttributeTarget,
    owner_ordinal: usize,
    attribute_start: i64,
) -> Result<i64, CodecError> {
    match entity {
        AttributeTarget::Body(id) => {
            let body = target
                .geometry
                .bodies
                .get(owner_ordinal)
                .filter(|body| body.id == *id)
                .ok_or_else(|| CodecError::malformed(format_args!("missing F3D body {id}")))?;
            if let Some(reference) = body_persistent_attribute_ref(index, body, attribute_start)? {
                return Ok(reference);
            }
            if let Some(reference) = body_name_attribute_ref(index, body, attribute_start)? {
                return Ok(reference);
            }
            if body.color.is_none() {
                Ok(-1)
            } else {
                color_attribute_ref(index, owner_ordinal, ColorOwner::Body, attribute_start)
            }
        }
        AttributeTarget::Face(id) => {
            let face = target
                .geometry
                .faces
                .get(owner_ordinal)
                .filter(|face| face.id == *id)
                .ok_or_else(|| CodecError::malformed(format_args!("missing F3D face {id}")))?;
            if let Some(reference) = tag_group_ref(
                &index.face_group_ordinals,
                index.before_face_groups,
                face.id.as_str(),
                attribute_start,
                true,
            )? {
                return Ok(reference);
            }
            if let Some(reference) = face_name_attribute_ref(index, face, attribute_start)? {
                return Ok(reference);
            }
            if face.color.is_none() {
                Ok(-1)
            } else {
                color_attribute_ref(index, owner_ordinal, ColorOwner::Face, attribute_start)
            }
        }
        AttributeTarget::Edge(id) => {
            let edge = target
                .geometry
                .edges
                .get(owner_ordinal)
                .filter(|edge| edge.id == *id)
                .ok_or_else(|| CodecError::malformed(format_args!("missing F3D edge {id}")))?;
            if let Some(reference) =
                last_sketch_link_ref(index, LinkOwner::Edge, id.as_str(), attribute_start)?
            {
                return Ok(reference);
            }
            Ok(tag_group_ref(
                &index.edge_group_ordinals,
                index.before_edge_groups,
                edge.id.as_str(),
                attribute_start,
                true,
            )?
            .unwrap_or(-1))
        }
        AttributeTarget::Coedge(id) => {
            let coedge = target
                .geometry
                .coedges
                .get(owner_ordinal)
                .filter(|coedge| coedge.id == *id)
                .ok_or_else(|| CodecError::malformed(format_args!("missing F3D coedge {id}")))?;
            Ok(last_sketch_link_ref(
                index,
                LinkOwner::Coedge,
                coedge.id.as_str(),
                attribute_start,
            )?
            .unwrap_or(-1))
        }
        AttributeTarget::Vertex(id) => {
            if target
                .geometry
                .vertices
                .get(owner_ordinal)
                .is_some_and(|vertex| vertex.id == *id)
            {
                Ok(
                    last_sketch_link_ref(index, LinkOwner::Vertex, id.as_str(), attribute_start)?
                        .unwrap_or(-1),
                )
            } else {
                Err(CodecError::malformed(format_args!(
                    "missing F3D vertex {id}"
                )))
            }
        }
        _ => Err(CodecError::NotImplemented(
            "source-less F3D timestamp has an unsupported attribute target".into(),
        )),
    }
}

fn native_attribute_base(records: &mut Vec<u8>, next: i64, previous: i64, owner: i64) {
    native_ref(records, -1);
    native_i64(records, -1);
    native_ref(records, next);
    native_ref(records, previous);
    native_ref(records, owner);
}

fn native_persistent_design_attribute(
    records: &mut Vec<u8>,
    links: &[&PersistentDesignLink],
    next: i64,
    previous: i64,
    owner: i64,
) -> Result<(), CodecError> {
    native_subident(records, "ATTRIB_CUSTOM")?;
    native_ident(records, "attrib")?;
    native_attribute_base(records, next, previous, owner);
    native_string(records, "generic_tag_attrib_def")?;
    for value in [3, 3, -1] {
        native_i64(records, value);
    }
    native_string(records, "generic_tag_attrib_def ")?;
    native_i64(
        records,
        i64::try_from(links.len())
            .map_err(|_| CodecError::NotImplemented("too many persistent body IDs".into()))?,
    );
    for link in links {
        let design_id = link.design_id.as_str();
        native_i64(
            records,
            i64::try_from(design_id.len())
                .map_err(|_| CodecError::NotImplemented("persistent body ID length".into()))?,
        );
        native_string(records, design_id)?;
        for value in [link.design_reference, 0, 0] {
            native_i64(records, value);
        }
    }
    Ok(())
}

fn encode_tag_groups(
    records: &mut Vec<u8>,
    tags: &[&PersistentSubentityTag],
    attribute_start: i64,
    (group_base, count): (usize, usize),
    (before_all, after_all): (i64, i64),
    owner: i64,
) -> Result<(), CodecError> {
    for (group_index, group) in tags
        .chunk_by(|a, b| a.attribute_id() == b.attribute_id())
        .enumerate()
    {
        let previous = if group_index == 0 {
            before_all
        } else {
            let prev_offset = group_index
                .checked_sub(1_usize)
                .and_then(|step| group_base.checked_add(step))
                .ok_or_else(|| {
                    CodecError::NotImplemented("tag group previous index overflows usize".into())
                })?;
            native_record_index(attribute_start, prev_offset)?
        };
        let next_index = group_index.checked_add(1_usize).ok_or_else(|| {
            CodecError::NotImplemented("tag group next ordinal overflows usize".into())
        })?;
        let next = if next_index < count {
            let next_offset = group_base.checked_add(next_index).ok_or_else(|| {
                CodecError::NotImplemented("tag group next index overflows usize".into())
            })?;
            native_record_index(attribute_start, next_offset)?
        } else {
            after_all
        };
        native_persistent_subentity_attribute(records, group, next, previous, owner)?;
        records.push(0x11);
    }
    Ok(())
}

fn native_persistent_subentity_attribute(
    records: &mut Vec<u8>,
    tags: &[&PersistentSubentityTag],
    next: i64,
    previous: i64,
    owner: i64,
) -> Result<(), CodecError> {
    native_subident(records, "ATTRIB_CUSTOM")?;
    native_ident(records, "attrib")?;
    native_attribute_base(records, next, previous, owner);
    native_string(records, "generic_tag_attrib_def")?;
    for value in [3, 3, -1] {
        native_i64(records, value);
    }
    native_string(records, "generic_tag_attrib_def ")?;
    native_i64(
        records,
        i64::try_from(tags.len())
            .map_err(|_| CodecError::NotImplemented("too many persistent subentity tags".into()))?,
    );
    for tag in tags {
        native_i64(records, tag.selector);
        native_string(records, tag.token.as_str())?;
        native_i64(records, i64::from(tag.token_integer));
        native_i64(
            records,
            i64::try_from(tag.design_references.len()).map_err(|_| {
                CodecError::NotImplemented("too many persistent subentity references".into())
            })?,
        );
        for reference in &tag.design_references {
            native_i64(records, *reference);
        }
        native_i64(records, i64::from(tag.discriminator));
    }
    Ok(())
}

fn native_sketch_link_attribute(
    records: &mut Vec<u8>,
    link: &SketchCurveLink,
    next: i64,
    previous: i64,
    owner: i64,
) -> Result<(), CodecError> {
    native_subident(records, "ATTRIB_CUSTOM")?;
    native_ident(records, "attrib")?;
    native_attribute_base(records, next, previous, owner);
    native_string(records, "sketch_attrib_def")?;
    for value in [1, 1, 3] {
        native_i64(records, value);
    }
    native_string(
        records,
        &format!(
            "{} {} {} 0 {} {}",
            link.sketch_curve_id,
            link.ref_b,
            link.sense
                .map_or(SKETCH_LINK_SENSE_UNCONSTRAINED, i64::from),
            link.role,
            link.closure
        ),
    )
}

pub(super) fn encode_source_less_attributes(
    records: &mut Vec<u8>,
    target: &CadIr,
    index: &AttributeIndex<'_>,
    attribute_start: i64,
    owners: AttributeOwnerStarts,
) -> Result<(), CodecError> {
    let geometry = &target.geometry;
    let mut timestamped = BTreeSet::new();
    for timestamp in index.creation_timestamps {
        if !timestamped.insert(&timestamp.target) {
            return Err(CodecError::malformed(format_args!(
                "multiple F3D creation timestamps target the same entity: {}",
                timestamp.id
            )));
        }
        if timestamp_attribute_ordinal(index, &timestamp.target).is_none() {
            return Err(CodecError::NotImplemented(format!(
                "F3D creation timestamp has an unsupported or missing target: {}",
                timestamp.id
            )));
        }
    }
    for (body_ordinal, body, color) in geometry
        .bodies
        .iter()
        .enumerate()
        .filter_map(|(ordinal, body)| Some((ordinal, body, body.color?)))
    {
        let owner_target = AttributeTarget::Body(body.id.clone());
        let next = if let Some(reference) = body_name_attribute_ref(index, body, attribute_start)? {
            reference
        } else if let Some(reference) = body_persistent_attribute_ref(index, body, attribute_start)?
        {
            reference
        } else {
            timestamp_attribute_ref(index, &owner_target, attribute_start)?.unwrap_or(-1)
        };
        native_color_attribute(
            records,
            color,
            next,
            native_record_index(owners.body, body_ordinal)?,
        )?;
        records.push(0x11);
    }
    for (face_ordinal, face, color) in geometry
        .faces
        .iter()
        .enumerate()
        .filter_map(|(ordinal, face)| Some((ordinal, face, face.color?)))
    {
        let owner_target = AttributeTarget::Face(face.id.clone());
        let next = if let Some(reference) = face_name_attribute_ref(index, face, attribute_start)? {
            reference
        } else if let Some(reference) = tag_group_ref(
            &index.face_group_ordinals,
            index.before_face_groups,
            face.id.as_str(),
            attribute_start,
            false,
        )? {
            reference
        } else {
            timestamp_attribute_ref(index, &owner_target, attribute_start)?.unwrap_or(-1)
        };
        native_color_attribute(
            records,
            color,
            next,
            native_record_index(owners.face, face_ordinal)?,
        )?;
        records.push(0x11);
    }
    for (body_ordinal, body, name) in geometry
        .bodies
        .iter()
        .enumerate()
        .filter_map(|(ordinal, body)| Some((ordinal, body, body.name.as_deref()?)))
    {
        let owner_target = AttributeTarget::Body(body.id.clone());
        let next =
            if let Some(reference) = body_persistent_attribute_ref(index, body, attribute_start)? {
                reference
            } else {
                timestamp_attribute_ref(index, &owner_target, attribute_start)?.unwrap_or(-1)
            };
        let previous = if body.color.is_none() {
            -1
        } else {
            color_attribute_ref(index, body_ordinal, ColorOwner::Body, attribute_start)?
        };
        native_name_attribute(
            records,
            name,
            next,
            previous,
            native_record_index(owners.body, body_ordinal)?,
        )?;
        records.push(0x11);
    }
    for (face_ordinal, face, name) in geometry
        .faces
        .iter()
        .enumerate()
        .filter_map(|(ordinal, face)| Some((ordinal, face, face.name.as_deref()?)))
    {
        let owner_target = AttributeTarget::Face(face.id.clone());
        let next = if let Some(reference) = tag_group_ref(
            &index.face_group_ordinals,
            index.before_face_groups,
            face.id.as_str(),
            attribute_start,
            false,
        )? {
            reference
        } else {
            timestamp_attribute_ref(index, &owner_target, attribute_start)?.unwrap_or(-1)
        };
        let previous = if face.color.is_none() {
            -1
        } else {
            color_attribute_ref(index, face_ordinal, ColorOwner::Face, attribute_start)?
        };
        native_name_attribute(
            records,
            name,
            next,
            previous,
            native_record_index(owners.face, face_ordinal)?,
        )?;
        records.push(0x11);
    }
    for (body_ordinal, body) in geometry.bodies.iter().enumerate() {
        let links = body_persistent_links(index, body);
        if links.is_empty() {
            continue;
        }
        let next = timestamp_attribute_ref(
            index,
            &AttributeTarget::Body(body.id.clone()),
            attribute_start,
        )?
        .unwrap_or(-1);
        let previous =
            if let Some(reference) = body_name_attribute_ref(index, body, attribute_start)? {
                reference
            } else if body.color.is_none() {
                -1
            } else {
                color_attribute_ref(index, body_ordinal, ColorOwner::Body, attribute_start)?
            };
        native_persistent_design_attribute(
            records,
            links,
            next,
            previous,
            native_record_index(owners.body, body_ordinal)?,
        )?;
        records.push(0x11);
    }
    for (face_ordinal, face) in geometry.faces.iter().enumerate() {
        let tags = face_persistent_tags(index, face);
        if tags.is_empty() {
            continue;
        }
        let after_all = timestamp_attribute_ref(
            index,
            &AttributeTarget::Face(face.id.clone()),
            attribute_start,
        )?
        .unwrap_or(-1);
        let before_all =
            if let Some(reference) = face_name_attribute_ref(index, face, attribute_start)? {
                reference
            } else if face.color.is_none() {
                -1
            } else {
                color_attribute_ref(index, face_ordinal, ColorOwner::Face, attribute_start)?
            };
        let (start_ordinal, count) = index.face_group_ordinals[face.id.as_str()];
        let group_base = index
            .before_face_groups
            .checked_add(start_ordinal)
            .ok_or_else(|| {
                CodecError::NotImplemented("face group base index overflows usize".into())
            })?;
        encode_tag_groups(
            records,
            tags,
            attribute_start,
            (group_base, count),
            (before_all, after_all),
            native_record_index(owners.face, face_ordinal)?,
        )?;
    }
    for (edge_ordinal, edge) in geometry.edges.iter().enumerate() {
        let tags = edge_persistent_tags(index, edge);
        if tags.is_empty() {
            continue;
        }
        let after_all = link_chain_attribute_ref(
            index,
            &AttributeTarget::Edge(edge.id.clone()),
            attribute_start,
        )?;
        let (start_ordinal, count) = index.edge_group_ordinals[edge.id.as_str()];
        let group_base = index
            .before_edge_groups
            .checked_add(start_ordinal)
            .ok_or_else(|| {
                CodecError::NotImplemented("edge group base index overflows usize".into())
            })?;
        encode_tag_groups(
            records,
            tags,
            attribute_start,
            (group_base, count),
            (-1, after_all),
            native_record_index(owners.edge, edge_ordinal)?,
        )?;
    }
    let link_owners = geometry
        .edges
        .iter()
        .enumerate()
        .map(|(ordinal, edge)| -> Result<_, CodecError> {
            Ok((
                AttributeTarget::Edge(edge.id.clone()),
                native_record_index(owners.edge, ordinal)?,
                tag_group_ref(
                    &index.edge_group_ordinals,
                    index.before_edge_groups,
                    edge.id.as_str(),
                    attribute_start,
                    true,
                )?
                .unwrap_or(-1),
            ))
        })
        .chain(geometry.coedges.iter().enumerate().map(
            |(ordinal, coedge)| -> Result<_, CodecError> {
                Ok((
                    AttributeTarget::Coedge(coedge.id.clone()),
                    native_record_index(owners.coedge, ordinal)?,
                    -1,
                ))
            },
        ))
        .chain(geometry.vertices.iter().enumerate().map(
            |(ordinal, vertex)| -> Result<_, CodecError> {
                Ok((
                    AttributeTarget::Vertex(vertex.id.clone()),
                    native_record_index(owners.vertex, ordinal)?,
                    -1,
                ))
            },
        ));
    for owner in link_owners {
        let (entity, owner_record, before) = owner?;
        let Some((kind, id)) = LinkOwner::of(&entity) else {
            continue;
        };
        let links = sketch_links(index, kind, id);
        if links.is_empty() {
            continue;
        }
        let timestamp = timestamp_attribute_ref(index, &entity, attribute_start)?.unwrap_or(-1);
        for (ordinal, link) in links.iter().enumerate() {
            let next_ordinal = ordinal.checked_add(1_usize).ok_or_else(|| {
                CodecError::NotImplemented("sketch link next ordinal overflows usize".into())
            })?;
            let next = if next_ordinal < links.len() {
                sketch_link_ref(index, kind, id, next_ordinal, attribute_start)?
            } else {
                timestamp
            };
            let previous = match ordinal {
                0 => before,
                _ => {
                    let prev_ordinal = ordinal.checked_sub(1_usize).ok_or_else(|| {
                        CodecError::NotImplemented(
                            "sketch link previous ordinal underflows usize".into(),
                        )
                    })?;
                    sketch_link_ref(index, kind, id, prev_ordinal, attribute_start)?
                }
            };
            native_sketch_link_attribute(records, link, next, previous, owner_record)?;
            records.push(0x11);
        }
    }
    for (entity, owner_start, owner_ordinal) in
        geometry
            .bodies
            .iter()
            .enumerate()
            .map(|(ordinal, item)| (AttributeTarget::Body(item.id.clone()), owners.body, ordinal))
            .chain(geometry.faces.iter().enumerate().map(|(ordinal, item)| {
                (AttributeTarget::Face(item.id.clone()), owners.face, ordinal)
            }))
            .chain(geometry.edges.iter().enumerate().map(|(ordinal, item)| {
                (AttributeTarget::Edge(item.id.clone()), owners.edge, ordinal)
            }))
            .chain(geometry.coedges.iter().enumerate().map(|(ordinal, item)| {
                (
                    AttributeTarget::Coedge(item.id.clone()),
                    owners.coedge,
                    ordinal,
                )
            }))
            .chain(geometry.vertices.iter().enumerate().map(|(ordinal, item)| {
                (
                    AttributeTarget::Vertex(item.id.clone()),
                    owners.vertex,
                    ordinal,
                )
            }))
    {
        let Some(timestamp) = creation_timestamp(index, &entity) else {
            continue;
        };
        let previous =
            attribute_before_timestamp(target, index, &entity, owner_ordinal, attribute_start)?;
        native_subident(records, "ATTRIB_CUSTOM")?;
        native_ident(records, "attrib")?;
        native_attribute_base(
            records,
            -1,
            previous,
            native_record_index(owner_start, owner_ordinal)?,
        );
        native_string(records, "Timestamp_attrib_def")?;
        native_i64(records, 1);
        native_f64(records, timestamp.unix_microseconds.get());
        records.push(0x11);
    }
    Ok(())
}

fn native_name_attribute(
    records: &mut Vec<u8>,
    name: &str,
    next: i64,
    previous: i64,
    owner: i64,
) -> Result<(), CodecError> {
    if name.is_empty() {
        return Err(CodecError::NotImplemented(
            "source-less F3D display name must not be empty".into(),
        ));
    }
    native_subident(records, "string_attrib")?;
    native_subident(records, "name_attrib")?;
    native_subident(records, "gen")?;
    native_ident(records, "attrib")?;
    native_attribute_base(records, next, previous, owner);
    for flag in [1, 1, 1, 1] {
        native_i64(records, flag);
    }
    native_string(records, "name")?;
    native_string(records, name)
}

fn native_color_attribute(
    records: &mut Vec<u8>,
    color: Color,
    next: i64,
    owner: i64,
) -> Result<(), CodecError> {
    if color.a() != 1.0 {
        return Err(CodecError::NotImplemented(
            "source-less F3D direct color requires opaque RGB channels".into(),
        ));
    }
    native_subident(records, "rgb_color")?;
    native_subident(records, "st")?;
    native_ident(records, "attrib")?;
    native_attribute_base(records, next, -1, owner);
    native_f64(records, color.r());
    native_f64(records, color.g());
    native_f64(records, color.b());
    native_f64(records, 1.0);
    Ok(())
}
