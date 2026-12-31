// SPDX-License-Identifier: Apache-2.0
//! Traversal of the product occurrences from the roots of the model file.
//!
//! An occurrence shows its own part and sons, else those of its prototype or
//! external data, through as many of them as it takes. The first of those that
//! states a name or a placement gives it to an occurrence that states none.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::{u64_from_index, DecodeContext};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue, SourceAttribute};
use cadmpeg_ir::ids::{AttributeId, BodyId, OccurrenceId, ProductDefinitionId, TessellationId};
use cadmpeg_ir::presentation::PresentationItem;
use cadmpeg_ir::products::{Occurrence, ProductDefinition, ProductDefinitionKind, Storage};
use cadmpeg_ir::references::InstanceTarget;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::CadIr;
use cadmpeg_ir::ExternalDocument;

use crate::ids;
use crate::loss::PrcLossCode;
use crate::model::common::{
    prc_type, AttributeEntry, EntityReference, FileIdentifier, ReferenceData, Uuid128,
};
use crate::model::tree::{ProductOccurrence, RepresentationItem};
use crate::model::PrcStreamModel;
use crate::product::attributes::{self, SemanticProductProps};
use crate::product::graphics::{Graphics, LayerRule, GFX_REMOVED, GFX_SHOW};
use crate::product::items::PartUse;
use crate::product::{node_path, place, Lowered, NodeTarget, ProductTree};

/// Deepest assembly that is followed.
// resource-cap: MAX_PRODUCT_DEPTH = 2
const MAX_PRODUCT_DEPTH: usize = 256;

/// Longest prototype chain that is followed.
// resource-cap: MAX_PROTOTYPE_CHAIN = 2
const MAX_PROTOTYPE_CHAIN: usize = 64;

/// Occurrences that one stream may expand to. Shared sons make the number of
/// occurrences grow faster than the file.
// resource-cap: MAX_OCCURRENCES = 2
const MAX_OCCURRENCES: usize = 1 << 20;

const PRODUCT_SUPPRESSED: i8 = 0x01;
const FLAG_DEFAULT: i8 = 0x01;
const FLAG_INTERNAL: i8 = 0x02;
const FLAG_CONTAINER: i8 = 0x04;
const FLAG_CONFIGURATION: i8 = 0x08;
const FLAG_VIEW: i8 = 0x10;

/// A product occurrence of one file structure.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct OccRef {
    pub(crate) fs: usize,
    pub(crate) index: usize,
}

/// The target of an override: `(file structure, entity type, unique identifier)`.
pub(crate) type EntityKey = (usize, u32, u32);

/// What an entity reference of an ancestor does to its target.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Override {
    pub(crate) hidden: bool,
    /// File structure and biased index of the coordinate system that replaces
    /// the target's own; index 0 keeps it.
    pub(crate) system: (usize, u32),
    /// File structure and biased index of the style that replaces the
    /// target's styles; index 0 keeps them.
    pub(crate) style: (usize, u32),
}

/// An occurrence with its prototype chain resolved.
struct Resolved<'a> {
    name: &'a str,
    /// Name of the first prototype that has one.
    prototype_name: &'a str,
    location: Option<Transform>,
    part: Option<(usize, usize)>,
    /// The occurrence whose sons this one shows.
    sons: Option<OccRef>,
    graphics: Graphics,
    unit: Option<f64>,
    prototype_attributes: Vec<&'a AttributeEntry>,
    added_overrides: Vec<EntityKey>,
}

/// State of one stream's traversal.
pub(crate) struct Walk<'a, 'c> {
    pub(crate) ctx: &'a DecodeContext<'c>,
    /// Position of each body in the document.
    pub(crate) bodies: BTreeMap<BodyId, usize>,
    pub(crate) ir: &'a mut CadIr,
    pub(crate) stream_idx: usize,
    pub(crate) stream: &'a PrcStreamModel,
    pub(crate) unit_mm: f64,
    pub(crate) lowered: Lowered<'a>,
    pub(crate) losses: &'a mut Vec<LossNote>,
    pub(crate) tree: ProductTree,
    structures: BTreeMap<Uuid128, usize>,
    pub(crate) overrides: BTreeMap<EntityKey, Override>,
    pub(crate) rules: Vec<LayerRule>,
    /// Views and markups that a reference hides or moves.
    markup_overrides: BTreeSet<EntityKey>,
    pub(crate) parts: BTreeMap<(usize, usize), PartUse>,
    /// Uses of each lowered mesh by items.
    pub(crate) mesh_uses: BTreeMap<TessellationId, usize>,
    /// Wire bodies that an item holds.
    pub(crate) claimed_wires: BTreeSet<BodyId>,
    groups: BTreeMap<OccRef, ProductDefinitionId>,
    open: BTreeSet<OccRef>,
    definitions: BTreeMap<ProductDefinitionId, usize>,
    properties: BTreeMap<ProductDefinitionId, SemanticProductProps>,
    /// Where the note of each cause stands in `losses`, and how many of the
    /// losses have been folded into those.
    causes: BTreeMap<String, usize>,
    folded: usize,
}

pub(super) fn lower<'a>(
    ctx: &'a DecodeContext<'_>,
    ir: &'a mut CadIr,
    stream_idx: usize,
    stream: &'a PrcStreamModel,
    unit_mm: f64,
    lowered: Lowered<'a>,
    losses: &'a mut Vec<LossNote>,
) -> Result<ProductTree, CodecError> {
    let mut structures = BTreeMap::new();
    for (index, fs) in stream.file_structures.iter().enumerate() {
        structures.entry(fs.uuid).or_insert(index);
    }
    let bodies = ir
        .geometry
        .bodies
        .iter()
        .enumerate()
        .map(|(position, body)| (body.id.clone(), position))
        .collect();
    let folded = losses.len();
    let mut walk = Walk {
        causes: BTreeMap::new(),
        folded,
        ctx,
        bodies,
        ir,
        stream_idx,
        stream,
        unit_mm,
        lowered,
        losses,
        tree: ProductTree {
            unit_mm,
            ..ProductTree::default()
        },
        claimed_wires: BTreeSet::new(),
        structures,
        overrides: BTreeMap::new(),
        rules: Vec::new(),
        markup_overrides: BTreeSet::new(),
        parts: BTreeMap::new(),
        mesh_uses: BTreeMap::new(),
        groups: BTreeMap::new(),
        open: BTreeSet::new(),
        definitions: BTreeMap::new(),
        properties: BTreeMap::new(),
    };
    walk.run()?;
    Ok(walk.tree)
}

impl<'a> Walk<'a, '_> {
    fn run(&mut self) -> Result<(), CodecError> {
        let stream = self.stream;
        let mut document = SemanticProductProps::default();
        let sections = stream
            .model_file
            .iter()
            .map(|model| ("mf".to_owned(), &model.base.attributes))
            .chain(
                stream
                    .file_structures
                    .iter()
                    .enumerate()
                    .flat_map(|(fs, s)| {
                        let globals = s
                            .globals
                            .as_ref()
                            .map(|g| (format!("f{fs}-gl"), &g.base.attributes));
                        let tree = s
                            .tree
                            .as_ref()
                            .map(|t| (format!("f{fs}-tr"), &t.base.attributes));
                        globals.into_iter().chain(tree)
                    }),
            );
        for (section, entries) in sections {
            let prefix = format!("s{}-{section}", self.stream_idx);
            attributes::lower_attributes(
                self.ctx,
                entries,
                &AttributeTarget::Document,
                &prefix,
                self.ir,
                &mut document,
                self.losses,
            )?;
        }
        self.tree.producer = attributes::producer_attributes(stream, self.stream_idx, &document);

        let name = stream
            .model_file
            .as_ref()
            .map(|model| model.base.name.as_str())
            .filter(|name| !name.is_empty());
        let root_id = ids::product_def_model_root_id(self.stream_idx)?;
        let external = ExternalDocument {
            document_id: name.and_then(NonBlankString::new),
            ..ExternalDocument::default()
        };
        let mut root = ProductDefinition::root(root_id.clone(), external);
        root.kind = Some(ProductDefinitionKind::Assembly);
        root.source_name = name.map(str::to_owned);
        root.units = place::unit_system(self.unit_mm);
        let root_position = self.add_definition(root)?;

        let roots = self.roots();
        let any_active = roots.iter().any(|(_, active)| *active);
        let mut occurrences = Vec::new();
        for (slot, (target, active)) in roots.into_iter().enumerate() {
            let mut graphics = Graphics::default();
            graphics.withheld = any_active && !active;
            let id = ids::root_occurrence_id(self.stream_idx, slot, target.fs, target.index)?;
            let prefix = format!("s{}-root{slot}", self.stream_idx);
            if self.occurrence(id.clone(), &prefix, target, graphics, 0)? {
                occurrences.push(id);
            }
        }
        if let Some(root) = self.ir.model.product_definitions.get_mut(root_position) {
            root.occurrences = occurrences;
        }

        if !self.markup_overrides.is_empty() {
            self.losses
                .push(PrcLossCode::TreeOverrideUnsupported.note(format!(
                "PRC stream {}: {} views or markups are hidden or moved by a reference, which is \
                 not applied",
                self.stream_idx,
                self.markup_overrides.len()
            )));
        }

        for (id, props) in std::mem::take(&mut self.properties) {
            let Some(position) = self.definitions.get(&id) else {
                continue;
            };
            let prefix = id.key_str().to_owned();
            let Some(mut definition) = self.ir.model.product_definitions.get(*position).cloned()
            else {
                continue;
            };
            attributes::state_on_definition(&mut definition, props, &prefix, self.ir)?;
            if let Some(slot) = self.ir.model.product_definitions.get_mut(*position) {
                *slot = definition;
            }
        }
        self.fold_losses();
        Ok(())
    }

    /// Makes one counted note of the notes that repeat a cause. An assembly
    /// states a cause once however often it places the part that has it.
    fn fold_losses(&mut self) {
        for note in self.losses.split_off(self.folded) {
            match self
                .causes
                .entry(format!("{:?}\n{}", note.code, note.message))
            {
                Entry::Vacant(slot) => {
                    slot.insert(self.losses.len());
                    self.losses.push(note);
                }
                Entry::Occupied(slot) => {
                    if let Some(first) = self.losses.get_mut(*slot.get()) {
                        first.count = first.count.unwrap_or(1).checked_add(1).or(first.count);
                    }
                }
            }
        }
        self.folded = self.losses.len();
    }

    /// The root occurrences the model file names, each with its active bit. A
    /// stream without a readable model file takes the root that the last file
    /// structure with occurrences names.
    fn roots(&mut self) -> Vec<(OccRef, bool)> {
        let stream = self.stream;
        let mut roots = Vec::new();
        for root in stream
            .model_file
            .iter()
            .flat_map(|model| &model.root_product_occurrences)
        {
            let target = self
                .structures
                .get(&root.file_structure_uuid)
                .copied()
                .and_then(|fs| {
                    let index = usize::try_from(root.root_index.checked_sub(1)?).ok()?;
                    Some(OccRef { fs, index })
                })
                .filter(|target| self.data(*target).is_some());
            match target {
                Some(target) => roots.push((target, root.is_active)),
                None => self
                    .losses
                    .push(PrcLossCode::TreeReferenceUnresolved.note(format!(
                        "PRC stream {}: model file root {} is not in the stream",
                        self.stream_idx, root.root_index
                    ))),
            }
        }
        if roots.is_empty() {
            let fallback =
                stream
                    .file_structures
                    .iter()
                    .enumerate()
                    .rev()
                    .find_map(|(fs, structure)| {
                        let tree = structure.tree.as_ref()?;
                        let last = tree.products.len().checked_sub(1)?;
                        let stated = tree.internal_data.index_product_occurrence;
                        let index = usize::try_from(stated)
                            .ok()
                            .and_then(|i| i.checked_sub(1))
                            .filter(|i| *i <= last)
                            .unwrap_or(last);
                        Some(OccRef { fs, index })
                    });
            roots.extend(fallback.map(|target| (target, true)));
        }
        roots
    }

    fn data(&self, target: OccRef) -> Option<&'a ProductOccurrence> {
        self.stream
            .file_structures
            .get(target.fs)?
            .tree
            .as_ref()?
            .products
            .get(target.index)
    }

    fn structure_of(&self, current: usize, id: Option<&FileIdentifier>) -> Option<usize> {
        match id.and_then(|id| id.file_structure_uuid) {
            Some(uuid) => self.structures.get(&uuid).copied(),
            None => Some(current),
        }
    }

    /// Charges the work of `count` records that are not entities of their own.
    pub(crate) fn ctx_charge(&self, count: usize) -> Result<(), CodecError> {
        let count =
            u64::try_from(count).map_err(|_| CodecError::malformed("PRC count overflow"))?;
        self.ctx.charge_entities(count, "PRC product structure")
    }

    pub(crate) fn add_definition(
        &mut self,
        definition: ProductDefinition,
    ) -> Result<usize, CodecError> {
        self.ctx.charge_entities(1, "PRC product definition")?;
        let position = self.ir.model.product_definitions.len();
        self.definitions.insert(definition.id.clone(), position);
        self.ir.model.product_definitions.push(definition);
        Ok(position)
    }

    pub(crate) fn add_occurrence(&mut self, occurrence: Occurrence) -> Result<(), CodecError> {
        if self.ir.model.occurrences.len() >= MAX_OCCURRENCES {
            return Err(CodecError::malformed(
                "PRC assembly expands to too many occurrences",
            ));
        }
        self.ctx.charge_entities(1, "PRC occurrence")?;
        if let Some(name) = &occurrence.name {
            self.ctx
                .retain_bytes(u64_from_index(name.len()), "PRC occurrence name")?;
        }
        self.ir.model.occurrences.push(occurrence);
        Ok(())
    }

    /// The semantic properties gathered so far for a definition.
    pub(crate) fn properties_of(&mut self, id: &ProductDefinitionId) -> &mut SemanticProductProps {
        self.properties.entry(id.clone()).or_default()
    }

    /// Records the attribute-like facts `values` on `target`.
    pub(crate) fn state(
        &mut self,
        target: AttributeTarget,
        id: &str,
        name: &str,
        values: Vec<Option<AttributeValue>>,
    ) -> Result<(), CodecError> {
        let id = AttributeId::mint(format!("prc:model:attribute#{id}"))
            .map_err(|e| CodecError::malformed(format_args!("prc attribute id: {e}")))?;
        self.ir.model.attributes.push(SourceAttribute {
            values,
            ..SourceAttribute::new(id, InstanceTarget::new(target), name.to_owned())
        });
        Ok(())
    }

    /// The persistent identifiers of an entity.
    pub(crate) fn identifiers(
        &mut self,
        target: &AttributeTarget,
        prefix: &str,
        unique_id: u32,
        cad_id: u32,
    ) -> Result<(), CodecError> {
        for (name, suffix, value) in [
            ("prc.unique_id", "uid", unique_id),
            ("prc.unique_id_cad", "cad", cad_id),
        ] {
            if value != 0 {
                let values = vec![Some(AttributeValue::Integer(i64::from(value)))];
                self.state(target.clone(), &format!("{prefix}-{suffix}"), name, values)?;
            }
        }
        Ok(())
    }

    /// Adds the occurrence `id` of `target` with everything below it. Returns
    /// whether it was added.
    fn occurrence(
        &mut self,
        id: OccurrenceId,
        prefix: &str,
        target: OccRef,
        inherited: Graphics,
        depth: usize,
    ) -> Result<bool, CodecError> {
        let Some(data) = self.data(target) else {
            self.losses
                .push(PrcLossCode::TreeReferenceUnresolved.note(format!(
                    "PRC stream {}: file structure {} has no occurrence {}",
                    self.stream_idx, target.fs, target.index
                )));
            return Ok(false);
        };
        if depth > MAX_PRODUCT_DEPTH || !self.open.insert(target) {
            self.losses
                .push(PrcLossCode::TreeReferenceCycle.note(format!(
                "PRC stream {}: occurrence {} of file structure {} contains itself or is nested \
                 too deeply",
                self.stream_idx, target.index, target.fs
            )));
            return Ok(false);
        }
        let outer_rules = self.rules.len();
        let outer_channels = inherited.channels;
        let outer_layer = inherited.layer;
        let resolved = self.resolve(target, data, inherited)?;
        if resolved.graphics.removed {
            self.losses.push(PrcLossCode::TreeItemRemoved.note(format!(
                "PRC stream {}: occurrence {} of file structure {} is removed; it is kept hidden",
                self.stream_idx, target.index, target.fs
            )));
        }
        let name = if resolved.name.is_empty() {
            resolved.prototype_name
        } else {
            resolved.name
        };
        let base = &data.base.ref_base;
        let uuid = self
            .stream
            .file_structures
            .get(target.fs)
            .map(|fs| fs.uuid)
            .unwrap_or_default();
        let reference =
            node_path::encode_reference(uuid, prc_type::ASM_PRODUCT_OCCURRENCE, base.unique_id);

        let definition = self.definition(target, data, &resolved, &reference, depth)?;
        self.tree
            .occurrence_definitions
            .insert((target.fs, target.index), definition.clone());
        if resolved.graphics.channels != outer_channels
            && resolved.graphics.channels.states_a_style()
        {
            self.tree
                .occurrence_styles
                .push((id.clone(), resolved.graphics.channels));
        }
        if resolved.graphics.layer != outer_layer && resolved.graphics.layer.1 != 0 {
            self.tree.layered.push((
                resolved.graphics.layer.1,
                PresentationItem::Occurrence {
                    occurrence: id.clone(),
                },
            ));
        }

        self.ctx_charge(self.rules.len())?;
        let mut occurrence = Occurrence::new(id.clone(), definition.clone(), resolved.location);
        occurrence.name = (!name.is_empty()).then(|| name.to_owned());
        let layer = resolved.graphics.layer.1;
        occurrence.visible =
            Some(resolved.graphics.shown(true) && self.rules.iter().all(|rule| rule.allows(layer)));
        if data.product_behavior & PRODUCT_SUPPRESSED != 0 {
            occurrence.suppressed = Some(true);
        }
        self.add_occurrence(occurrence)?;
        if let Entry::Vacant(slot) = self
            .tree
            .nodes
            .entry(node_path::occurrence_identifier(name, &reference))
        {
            let node = node_path::occurrence_node_name(name, &reference);
            self.ctx
                .retain_bytes(u64_from_index(node.len()), "PRC scene node name")?;
            slot.insert((node, NodeTarget::Occurrence(id.clone())));
        }

        let attribute_target = AttributeTarget::Occurrence(id);
        let mut own = SemanticProductProps::default();
        attributes::lower_attributes(
            self.ctx,
            &base.base.attributes,
            &attribute_target,
            prefix,
            self.ir,
            &mut own,
            self.losses,
        )?;
        self.properties_of(&definition).fill_from(own);
        self.identifiers(
            &attribute_target,
            prefix,
            base.unique_id,
            base.unique_id_cad,
        )?;

        for key in &resolved.added_overrides {
            self.overrides.remove(key);
        }
        self.rules.truncate(outer_rules);
        self.open.remove(&target);
        self.fold_losses();
        Ok(true)
    }

    /// Follows the prototypes of `data`, gathering what the occurrence takes
    /// from them. The overrides and filter rules of every occurrence on the way
    /// stay in force until the caller drops them.
    fn resolve(
        &mut self,
        target: OccRef,
        data: &'a ProductOccurrence,
        mut graphics: Graphics,
    ) -> Result<Resolved<'a>, CodecError> {
        let outer = self.overrides.get(&(
            target.fs,
            prc_type::ASM_PRODUCT_OCCURRENCE,
            data.base.ref_base.unique_id,
        ));
        let hidden_by_ancestor = outer.is_some_and(|over| over.hidden);
        let outer_style = outer.map(|over| over.style);
        let mut resolved = Resolved {
            name: &data.base.ref_base.base.name,
            prototype_name: "",
            location: None,
            part: None,
            sons: None,
            graphics: Graphics::default(),
            unit: None,
            prototype_attributes: Vec::new(),
            added_overrides: Vec::new(),
        };
        let mut current = target;
        let mut occurrence = data;
        let mut seen = BTreeSet::from([target]);
        for step in 0.. {
            // Each placement reads the occurrence and its prototypes again.
            for rule in occurrence
                .entity_filter
                .iter()
                .chain(&occurrence.display_filters)
            {
                self.ctx_charge(LayerRule::of(rule).map_or(0, |rule| rule.len()))?;
                self.ctx_charge(1)?;
            }
            for entry in &occurrence.base.ref_base.base.attributes {
                self.ctx_charge(entry.pairs.len())?;
                self.ctx_charge(1)?;
            }
            self.ctx_charge(occurrence.entity_references.len())?;
            self.ctx_charge(1)?;
            graphics.withheld |= occurrence.product_behavior & PRODUCT_SUPPRESSED != 0;
            graphics.apply(current.fs, occurrence.base.graphics);
            self.push_overrides(current.fs, &occurrence.entity_references, &mut resolved);
            for rule in occurrence
                .entity_filter
                .iter()
                .chain(&occurrence.display_filters)
            {
                if rule.is_active && !rule.entities.entities.is_empty() {
                    self.losses
                        .push(PrcLossCode::TreeFilterNotApplied.note(format!(
                            "PRC file structure {}: an active filter by entity is not applied",
                            current.fs
                        )));
                }
                if let Some(rule) = LayerRule::of(rule) {
                    self.rules.push(rule);
                }
            }
            if step > 0 {
                if resolved.prototype_name.is_empty() {
                    resolved.prototype_name = &occurrence.base.ref_base.base.name;
                }
                resolved
                    .prototype_attributes
                    .extend(&occurrence.base.ref_base.base.attributes);
            }
            if resolved.location.is_none() {
                if let Some(location) = &occurrence.location {
                    let owner = format_args!(
                        "PRC occurrence {} of file structure {}",
                        current.index, current.fs
                    );
                    resolved.location =
                        place::placement(location, self.unit_mm, &owner, self.losses);
                }
            }
            let information = occurrence.product_information;
            if resolved.unit.is_none() && information.unit_from_cad_file {
                resolved.unit = Some(information.unit);
            }
            let references = &occurrence.references;
            if resolved.part.is_none() && references.biased_index_part != 0 {
                let part = usize::try_from(references.biased_index_part)
                    .ok()
                    .and_then(|i| i.checked_sub(1))
                    .filter(|i| {
                        self.stream
                            .file_structures
                            .get(current.fs)
                            .and_then(|fs| fs.tree.as_ref())
                            .is_some_and(|tree| *i < tree.parts.len())
                    });
                match part {
                    Some(part) => resolved.part = Some((current.fs, part)),
                    None => self
                        .losses
                        .push(PrcLossCode::TreeReferenceUnresolved.note(format!(
                            "PRC file structure {} has no part {}",
                            current.fs, references.biased_index_part
                        ))),
                }
            }
            if resolved.sons.is_none() && !references.child_occurrence_indices.is_empty() {
                resolved.sons = Some(current);
            }

            let (index, file) = if references.biased_index_prototype != 0 {
                (
                    references.biased_index_prototype,
                    references.prototype_file_id.as_ref(),
                )
            } else {
                (
                    references.biased_index_external_data,
                    references.external_data_file_id.as_ref(),
                )
            };
            if index == 0 {
                break;
            }
            let next = self.structure_of(current.fs, file).and_then(|fs| {
                let index = usize::try_from(index.checked_sub(1)?).ok()?;
                Some(OccRef { fs, index })
            });
            let Some((next, data)) = next.and_then(|next| Some((next, self.data(next)?))) else {
                self.losses
                    .push(PrcLossCode::TreeReferenceUnresolved.note(format!(
                    "PRC file structure {}: occurrence {} refers to a prototype that is not in \
                     the stream",
                    current.fs, current.index
                )));
                break;
            };
            if step >= MAX_PROTOTYPE_CHAIN || !seen.insert(next) {
                self.losses
                    .push(PrcLossCode::TreeReferenceCycle.note(format!(
                        "PRC file structure {}: the prototypes of occurrence {} do not end",
                        target.fs, target.index
                    )));
                break;
            }
            current = next;
            occurrence = data;
        }
        graphics.removed |= hidden_by_ancestor;
        if let Some((fs, style)) = outer_style {
            graphics.channels.replace(fs, style);
        }
        resolved.graphics = graphics;
        Ok(resolved)
    }

    /// Takes the removals, hidings, and coordinate systems of `references` into
    /// force. An ancestor's entry for a target stands over a descendant's.
    fn push_overrides(
        &mut self,
        fs: usize,
        references: &[EntityReference],
        resolved: &mut Resolved<'a>,
    ) {
        for reference in references {
            let bits = reference.base.graphics.behavior_bit_field;
            let over = Override {
                hidden: bits & GFX_REMOVED != 0 || bits & GFX_SHOW == 0,
                system: (fs, reference.biased_index_local_coordinate_system),
                style: (fs, reference.base.graphics.biased_index_of_line_style),
            };
            if !over.hidden && over.system.1 == 0 && over.style.1 == 0 {
                continue;
            }
            let Some(ReferenceData::PrcBase(target)) = &reference.reference else {
                self.losses
                    .push(PrcLossCode::TreeOverrideUnsupported.note(format!(
                        "PRC file structure {fs}: a reference that hides or moves a topological \
                     entity is not applied"
                    )));
                continue;
            };
            if (prc_type::MKP_VIEW..=prc_type::MKP_ANNOTATION_REFERENCE)
                .contains(&target.target_type)
            {
                self.markup_overrides
                    .insert((fs, target.target_type, target.unique_id));
                continue;
            }
            let applies = target.target_type == prc_type::ASM_PRODUCT_OCCURRENCE
                || (prc_type::RI_REPRESENTATIONAL_ITEM..=prc_type::RI_COORDINATE_SYSTEM)
                    .contains(&target.target_type);
            let target_fs = match target.file_structure_uuid {
                Some(uuid) => self.structures.get(&uuid).copied(),
                None => Some(fs),
            };
            let Some(target_fs) = target_fs.filter(|_| applies) else {
                self.losses
                    .push(PrcLossCode::TreeReferenceUnresolved.note(format!(
                        "PRC file structure {fs}: the override of entity type {} is not applied",
                        target.target_type
                    )));
                continue;
            };
            let key = (target_fs, target.target_type, target.unique_id);
            if let Entry::Vacant(slot) = self.overrides.entry(key) {
                slot.insert(over);
                resolved.added_overrides.push(key);
            }
        }
    }

    /// The definition that the occurrence `target` places. One with a part and
    /// no sons places the part's definition; any other has its own.
    fn definition(
        &mut self,
        target: OccRef,
        data: &'a ProductOccurrence,
        resolved: &Resolved<'a>,
        reference: &str,
        depth: usize,
    ) -> Result<ProductDefinitionId, CodecError> {
        let name = if resolved.prototype_name.is_empty() {
            resolved.name
        } else {
            resolved.prototype_name
        };
        let units = resolved.unit.and_then(place::unit_system);
        if resolved.sons.is_none() {
            if let Some(part) = resolved.part {
                let (id, new) = self.part(part, name, resolved.graphics, reference)?;
                if new {
                    if let Some(position) = self.definitions.get(&id) {
                        if let Some(d) = self.ir.model.product_definitions.get_mut(*position) {
                            d.units = units;
                        }
                    }
                    self.prototype_attributes(&id, &resolved.prototype_attributes)?;
                }
                return Ok(id);
            }
        }
        if let Some(id) = self.groups.get(&target) {
            return Ok(id.clone());
        }
        let id = ids::product_def_occ_id(self.stream_idx, target.fs, target.index)?;
        let flags = data.product_information.flags;
        let mut definition = ProductDefinition::new(id.clone(), Storage::Embedded);
        definition.kind = Some(if resolved.sons.is_some() || flags & FLAG_CONTAINER != 0 {
            ProductDefinitionKind::Assembly
        } else {
            ProductDefinitionKind::Part
        });
        definition.source_name = (!name.is_empty()).then(|| name.to_owned());
        definition.units = units;
        let position = self.add_definition(definition)?;
        self.groups.insert(target, id.clone());
        self.prototype_attributes(&id, &resolved.prototype_attributes)?;
        self.flags(&id, flags, data.product_information.product_load_status)?;

        let prefix = id.key_str().to_owned();
        let mut occurrences = Vec::new();
        if let Some(part) = resolved.part {
            let (part_id, _) = self.part(part, name, resolved.graphics, reference)?;
            let occurrence = OccurrenceId::mint(format!("prc:model:occurrence#{prefix}-part"))
                .map_err(|e| CodecError::malformed(format_args!("prc occurrence id: {e}")))?;
            self.add_occurrence(Occurrence::new(occurrence.clone(), part_id, None))?;
            occurrences.push(occurrence);
        }
        if let Some(sons) = resolved.sons {
            let children = self
                .data(sons)
                .map_or(&[][..], |data| &data.references.child_occurrence_indices);
            let children: Vec<OccRef> = children
                .iter()
                .filter_map(|index| {
                    Some(OccRef {
                        fs: sons.fs,
                        index: usize::try_from(*index).ok()?,
                    })
                })
                .collect();
            let shown_configuration = self.shown_configuration(&children);
            for (slot, child) in children.into_iter().enumerate() {
                let mut graphics = resolved.graphics;
                if let Some(data) = self.data(child) {
                    let flags = data.product_information.flags;
                    graphics.withheld |= flags & FLAG_VIEW != 0
                        || (flags & FLAG_CONFIGURATION != 0 && shown_configuration != Some(slot));
                }
                let occurrence = ids::child_occurrence_id(
                    self.stream_idx,
                    target.fs,
                    target.index,
                    slot,
                    child.index,
                )?;
                let prefix = format!("{prefix}-c{slot}");
                let next = depth
                    .checked_add(1)
                    .ok_or_else(|| CodecError::malformed("PRC assembly depth overflow"))?;
                if self.occurrence(occurrence.clone(), &prefix, child, graphics, next)? {
                    occurrences.push(occurrence);
                }
            }
        }
        if let Some(definition) = self.ir.model.product_definitions.get_mut(position) {
            definition.occurrences = occurrences;
        }
        Ok(id)
    }

    /// The position of the configuration that is shown among `children`: the
    /// default one, else the first.
    fn shown_configuration(&self, children: &[OccRef]) -> Option<usize> {
        let flags = |child: &OccRef| {
            self.data(*child)
                .map_or(0, |data| data.product_information.flags)
        };
        let configurations = || {
            children
                .iter()
                .enumerate()
                .filter(|(_, child)| flags(child) & FLAG_CONFIGURATION != 0)
        };
        configurations()
            .find(|(_, child)| flags(child) & FLAG_DEFAULT != 0)
            .or_else(|| configurations().next())
            .map(|(slot, _)| slot)
    }

    fn prototype_attributes(
        &mut self,
        definition: &ProductDefinitionId,
        entries: &[&'a AttributeEntry],
    ) -> Result<(), CodecError> {
        let prefix = format!("{}-proto", definition.key_str());
        let mut found = SemanticProductProps::default();
        attributes::lower_attributes(
            self.ctx,
            entries.iter().copied(),
            &AttributeTarget::ProductDefinition(definition.clone()),
            &prefix,
            self.ir,
            &mut found,
            self.losses,
        )?;
        self.properties_of(definition).fill_from(found);
        Ok(())
    }

    /// The product behaviour of an occurrence, as attributes of its definition.
    fn flags(
        &mut self,
        definition: &ProductDefinitionId,
        flags: i8,
        load_status: i32,
    ) -> Result<(), CodecError> {
        let names: Vec<_> = [
            (FLAG_DEFAULT, "default"),
            (FLAG_INTERNAL, "internal"),
            (FLAG_CONTAINER, "container"),
            (FLAG_CONFIGURATION, "configuration"),
            (FLAG_VIEW, "view"),
        ]
        .into_iter()
        .filter_map(|(bit, name)| (flags & bit != 0).then_some(name))
        .collect();
        let target = AttributeTarget::ProductDefinition(definition.clone());
        let prefix = definition.key_str().to_owned();
        if !names.is_empty() {
            let values = vec![Some(AttributeValue::String(names.join(",")))];
            self.state(
                target.clone(),
                &format!("{prefix}-flags"),
                "prc.product_flags",
                values,
            )?;
        }
        if load_status != 0 {
            let values = vec![Some(AttributeValue::Integer(i64::from(load_status)))];
            self.state(target, &format!("{prefix}-load"), "prc.load_status", values)?;
        }
        Ok(())
    }

    /// Items of a part definition.
    pub(crate) fn part_items(&self, part: (usize, usize)) -> &'a [RepresentationItem] {
        self.stream
            .file_structures
            .get(part.0)
            .and_then(|fs| fs.tree.as_ref())
            .and_then(|tree| tree.parts.get(part.1))
            .map_or(&[], |part| &part.representation_items)
    }
}
