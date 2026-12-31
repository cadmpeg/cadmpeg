// SPDX-License-Identifier: Apache-2.0
//! Identity lookup for markups, leaders, linked items and annotation entities,
//! and the resolution of what they point at.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::names::NativeName;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{FaceId, ProductDefinitionId};
use cadmpeg_ir::pmi::PmiTarget;

use crate::ids;
use crate::model::common::{
    prc_type, MarkupLinkedItem, ReferenceData, ReferenceOnPrcBase, ReferenceOnTopology, Uuid128,
};
use crate::model::tree::{AnnotationEntity, Leader, Markup, MarkupData};
use crate::model::PrcStreamModel;
use crate::product::ProductTree;

/// Deepest annotation set nesting that is followed.
// resource-cap: MAX_ANNOTATION_DEPTH = 1
const MAX_ANNOTATION_DEPTH: usize = 64;

/// The part definition or product occurrence that owns a markup block.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Owner {
    pub(crate) file_structure: usize,
    pub(crate) kind: &'static str,
    pub(crate) index: usize,
}

/// One entity identified inside a file structure.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Key {
    pub(crate) file_structure: usize,
    pub(crate) unique_id: u32,
}

/// A record together with its place in its owner's list.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Placed<'a, T> {
    pub(crate) owner: Owner,
    pub(crate) item: usize,
    pub(crate) record: &'a T,
}

/// Every markup record of one stream, addressable by reference.
#[derive(Default)]
pub(crate) struct Index<'a> {
    file_structures: BTreeMap<Uuid128, usize>,
    pub(crate) markups: BTreeMap<Key, Placed<'a, Markup>>,
    pub(crate) leaders: BTreeMap<Key, Placed<'a, Leader>>,
    linked_items: BTreeMap<Key, &'a MarkupLinkedItem>,
    annotations: BTreeMap<Key, &'a AnnotationEntity>,
    /// Names of the annotation sets that hold each markup.
    pub(crate) sets_of: BTreeMap<Key, BTreeSet<String>>,
    parts: BTreeMap<Key, usize>,
    occurrences: BTreeMap<Key, usize>,
    /// The product definitions and faces of the document.
    definitions: BTreeSet<ProductDefinitionId>,
    faces: BTreeSet<FaceId>,
    /// `(file structure, context, body)` of the bodies whose face order the
    /// file does not state, so a face index names none of their faces.
    unordered_bodies: BTreeSet<(usize, usize, usize)>,
}

/// What one reference points at.
#[derive(Default)]
pub(crate) struct Links {
    pub(crate) targets: Vec<PmiTarget>,
    /// Markups that the reference names.
    pub(crate) markups: Vec<Key>,
    /// References that have no neutral target.
    pub(crate) unresolved: usize,
    /// Faces found by taking the face index as the position of the face in its
    /// body.
    pub(crate) faces_by_order: usize,
    /// The written form of every target, so that none is listed twice.
    listed: BTreeSet<String>,
}

impl Links {
    fn target(&mut self, target: PmiTarget) {
        if self.listed.insert(format!("{target:?}")) {
            self.targets.push(target);
        }
    }

    fn unresolved(&mut self, native: String) {
        let Some(text) = NonBlankString::new(native) else {
            return;
        };
        let target = PmiTarget::Unresolved {
            native: NativeName::text(cadmpeg_ir::codec_id!("prc"), text),
        };
        if self.listed.insert(format!("{target:?}")) {
            self.targets.push(target);
            super::add(&mut self.unresolved, 1);
        }
    }
}

impl<'a> Index<'a> {
    pub(crate) fn new(model: &'a PrcStreamModel, ir: &CadIr) -> Self {
        let mut index = Self {
            definitions: ir
                .model
                .product_definitions
                .iter()
                .map(|definition| definition.id.clone())
                .collect(),
            faces: ir
                .geometry
                .faces
                .iter()
                .map(|face| face.id.clone())
                .collect(),
            ..Self::default()
        };
        for (fs, structure) in model.file_structures.iter().enumerate() {
            index.file_structures.insert(structure.uuid, fs);
            let contexts = structure
                .geometry
                .iter()
                .flat_map(|geometry| geometry.contexts.iter());
            for (context, topology) in contexts.enumerate() {
                for (body, topo_body) in topology.bodies.iter().enumerate() {
                    if !topo_body.states_face_order() {
                        index.unordered_bodies.insert((fs, context, body));
                    }
                }
            }
            let Some(tree) = structure.tree.as_ref() else {
                continue;
            };
            for (position, part) in tree.parts.iter().enumerate() {
                index.parts.insert(
                    Key {
                        file_structure: fs,
                        unique_id: part.base.ref_base.unique_id,
                    },
                    position,
                );
                index.add(owner(fs, "part", position), &part.markups);
            }
            for (position, product) in tree.products.iter().enumerate() {
                index.occurrences.insert(
                    Key {
                        file_structure: fs,
                        unique_id: product.base.ref_base.unique_id,
                    },
                    position,
                );
                index.add(owner(fs, "occ", position), &product.markups);
            }
        }
        index
    }

    fn add(&mut self, owner: Owner, data: &'a MarkupData) {
        let key = |unique_id| Key {
            file_structure: owner.file_structure,
            unique_id,
        };
        for item in &data.linked_items {
            self.linked_items
                .insert(key(item.base.ref_base.unique_id), item);
        }
        for (item, record) in data.leaders.iter().enumerate() {
            self.leaders.insert(
                key(record.base.ref_base.unique_id),
                Placed {
                    owner,
                    item,
                    record,
                },
            );
        }
        for (item, record) in data.markups.iter().enumerate() {
            self.markups.insert(
                key(record.base.ref_base.unique_id),
                Placed {
                    owner,
                    item,
                    record,
                },
            );
        }
        for entity in &data.annotation_entities {
            self.add_annotation(owner.file_structure, entity, None, 0);
        }
    }

    fn add_annotation(
        &mut self,
        fs: usize,
        entity: &'a AnnotationEntity,
        set: Option<&str>,
        depth: usize,
    ) {
        let base = match entity {
            AnnotationEntity::Item { base, .. }
            | AnnotationEntity::Set { base, .. }
            | AnnotationEntity::Reference { base, .. } => base,
        };
        self.annotations.insert(
            Key {
                file_structure: fs,
                unique_id: base.ref_base.unique_id,
            },
            entity,
        );
        match entity {
            AnnotationEntity::Item { markup_ref, .. } => {
                if let Some(name) = set {
                    let key = self.key(fs, markup_ref);
                    self.sets_of.entry(key).or_default().insert(name.to_owned());
                }
            }
            AnnotationEntity::Set { entities, .. } => {
                if depth < MAX_ANNOTATION_DEPTH {
                    let name = base.ref_base.base.name.trim();
                    let name = (!name.is_empty()).then_some(name).or(set);
                    if let Some(deeper) = depth.checked_add(1) {
                        for child in entities {
                            self.add_annotation(fs, child, name, deeper);
                        }
                    }
                }
            }
            AnnotationEntity::Reference { .. } => {}
        }
    }

    /// Whether the document holds the product definition `id`.
    pub(crate) fn has_definition(&self, id: &ProductDefinitionId) -> bool {
        self.definitions.contains(id)
    }

    /// The identity a reference made inside file structure `from` names.
    pub(crate) fn key(&self, from: usize, reference: &ReferenceOnPrcBase) -> Key {
        Key {
            file_structure: reference
                .file_structure_uuid
                .and_then(|uuid| self.file_structures.get(&uuid).copied())
                .unwrap_or(from),
            unique_id: reference.unique_id,
        }
    }

    /// The markups an annotation entity names, through nested sets. An
    /// entity already in `walked` adds nothing.
    pub(crate) fn annotated_markups(
        &self,
        key: Key,
        walked: &mut BTreeSet<Key>,
        out: &mut BTreeSet<Key>,
    ) {
        if !walked.insert(key) {
            return;
        }
        if let Some(entity) = self.annotations.get(&key) {
            self.markups_below(key.file_structure, entity, 0, out);
        }
    }

    fn markups_below(
        &self,
        fs: usize,
        entity: &AnnotationEntity,
        depth: usize,
        out: &mut BTreeSet<Key>,
    ) {
        match entity {
            AnnotationEntity::Item { markup_ref, .. } => {
                out.insert(self.key(fs, markup_ref));
            }
            AnnotationEntity::Set { entities, .. } => {
                if let Some(deeper) = depth
                    .checked_add(1)
                    .filter(|_| depth < MAX_ANNOTATION_DEPTH)
                {
                    for child in entities {
                        self.markups_below(fs, child, deeper, out);
                    }
                }
            }
            AnnotationEntity::Reference { .. } => {}
        }
    }

    pub(crate) fn linked_item(&self, key: Key) -> Option<&'a MarkupLinkedItem> {
        self.linked_items.get(&key).copied()
    }

    /// Resolves a reference held by a markup or a leader of file structure
    /// `from` against the records already in `ir`.
    pub(crate) fn resolve(
        &self,
        (stream, from): (usize, usize),
        tree: &ProductTree,
        reference: &ReferenceOnPrcBase,
        links: &mut Links,
    ) {
        if reference.target_type != prc_type::MISC_MARKUP_LINKED_ITEM {
            self.resolve_base(stream, tree, from, reference, links);
            return;
        }
        let key = self.key(from, reference);
        let Some(item) = self.linked_item(key) else {
            links.unresolved(native_base(key, reference.target_type));
            return;
        };
        // The extended reference names the occurrence that holds the item. It
        // is the target only when the item states no other.
        match item.reference.as_ref().or(item.extended_reference.as_ref()) {
            Some(ReferenceData::PrcBase(base)) => {
                self.resolve_base(stream, tree, key.file_structure, base, links);
            }
            Some(ReferenceData::Topology(topology)) => {
                self.resolve_topology(stream, key.file_structure, topology, links);
            }
            None => {}
        }
    }

    fn resolve_base(
        &self,
        stream: usize,
        tree: &ProductTree,
        from: usize,
        reference: &ReferenceOnPrcBase,
        links: &mut Links,
    ) {
        let key = self.key(from, reference);
        let definition = match reference.target_type {
            prc_type::MKP_MARKUP if self.markups.contains_key(&key) => {
                links.markups.push(key);
                return;
            }
            prc_type::ASM_PART_DEFINITION => self.parts.get(&key).and_then(|&position| {
                ids::product_def_part_id(stream, key.file_structure, position).ok()
            }),
            prc_type::ASM_PRODUCT_OCCURRENCE => self.occurrences.get(&key).and_then(|&position| {
                tree.occurrence_definitions
                    .get(&(key.file_structure, position))
                    .cloned()
            }),
            prc_type::RI_REPRESENTATIONAL_ITEM..=prc_type::RI_COORDINATE_SYSTEM => {
                let item = tree
                    .item_entities
                    .get(&(key.file_structure, key.unique_id))
                    .and_then(|&position| tree.items.get(position));
                if let Some(body) = item.and_then(|item| item.body.clone()) {
                    links.target(PmiTarget::Body { body });
                    return;
                }
                item.map(|item| item.definition.clone())
            }
            _ => None,
        };
        let definition = definition.filter(|id| self.has_definition(id));
        match definition {
            Some(product) => links.target(PmiTarget::Product { product }),
            None => links.unresolved(native_base(key, reference.target_type)),
        }
    }

    fn resolve_topology(
        &self,
        stream: usize,
        from: usize,
        topology: &ReferenceOnTopology,
        links: &mut Links,
    ) {
        let Some(data) = topology.target.as_ref() else {
            return;
        };
        let fs = data
            .file_structure_uuid
            .and_then(|uuid| self.file_structures.get(&uuid).copied())
            .unwrap_or(from);
        // The context and body indices count from one. The face index counts
        // from zero, in the connex, shell and face order of the body.
        let context = position(data.topo_context_index);
        let body = position(data.body_index);
        let face = match (context, body, &data.indices[..]) {
            (Some(context), Some(body), &[face])
                if topology.target_type == prc_type::TOPO_FACE
                    && !self.unordered_bodies.contains(&(fs, context, body)) =>
            {
                usize::try_from(face)
                    .ok()
                    .and_then(|face| ids::face_id(stream, fs, context, body, face).ok())
                    .filter(|id| self.faces.contains(id))
            }
            _ => None,
        };
        if let Some(face) = face {
            super::add(&mut links.faces_by_order, 1);
            links.target(PmiTarget::Face { face });
            return;
        }
        let indices: Vec<String> = data.indices.iter().map(u32::to_string).collect();
        links.unresolved(format!(
            "{}:f{fs}:c{}:b{}:{}",
            prc_type::name(topology.target_type),
            data.topo_context_index,
            data.body_index,
            indices.join(".")
        ));
    }
}

/// The position that an index counting from one names; zero names nothing.
fn position(index: u32) -> Option<usize> {
    usize::try_from(index.checked_sub(1)?).ok()
}

fn owner(file_structure: usize, kind: &'static str, index: usize) -> Owner {
    Owner {
        file_structure,
        kind,
        index,
    }
}

fn native_base(key: Key, target_type: u32) -> String {
    format!(
        "{}:f{}:{}",
        prc_type::name(target_type),
        key.file_structure,
        key.unique_id
    )
}
