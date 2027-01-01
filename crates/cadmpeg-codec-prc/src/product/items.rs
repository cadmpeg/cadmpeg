// SPDX-License-Identifier: Apache-2.0
//! Part definitions and their representation items.
//!
//! A part definition becomes one definition however many occurrences place it.
//! An item with a coordinate system of its own gets a definition and an
//! occurrence below the part, so that the shared geometry stays in its own
//! coordinates.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::btree_map::Entry;

use cadmpeg_core::decode::u64_from_index;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue};
use cadmpeg_ir::ids::{OccurrenceId, ProductDefinitionId, TessellationId};
use cadmpeg_ir::point_cloud::PointCloud;
use cadmpeg_ir::presentation::PresentationItem;
use cadmpeg_ir::products::{Occurrence, ProductDefinition, ProductDefinitionKind, Storage};
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::transform::Transform;

use crate::ids;
use crate::loss::PrcLossCode;
use crate::model::common::{prc_type, RepresentationItemContent, MAX_ENTITY_DEPTH};
use crate::model::tree::RepresentationItem;
use crate::product::attributes;
use crate::product::graphics::{Graphics, LayerRule, GFX_SHOW};
use crate::product::walk::{EntityKey, Override, Walk};
use crate::product::{node_path, place, ItemBinding, NodeTarget};
use crate::space;

/// Differences from identity that are rounding, not a placement.
const IDENTITY_LINEAR_TOL: f64 = 1.0e-9;
const IDENTITY_OFFSET_TOL: f64 = 1.0e-12;

/// What the occurrences above a part say about its items.
#[derive(PartialEq, Eq)]
struct Context {
    graphics: Graphics,
    rules: Vec<LayerRule>,
    overrides: Vec<(EntityKey, Override)>,
}

/// A part that has its definition.
pub(crate) struct PartUse {
    id: ProductDefinitionId,
    context: Context,
    /// Entity type, identifier, name, and target of each item a view can name.
    nodes: Vec<(u32, u32, String, NodeTarget)>,
    differences_reported: bool,
}

/// The part whose items are being lowered.
struct Scope {
    fs: usize,
    part: usize,
    definition: ProductDefinitionId,
    bodies: Vec<cadmpeg_ir::ids::BodyId>,
    occurrences: Vec<OccurrenceId>,
    nodes: Vec<(u32, u32, String, NodeTarget)>,
}

/// State an item hands to the items below it.
#[derive(Clone, Copy)]
struct Placed {
    graphics: Graphics,
    system: Option<Transform>,
}

impl Walk<'_, '_> {
    /// The definition of a part placed with the inherited state `graphics`, and
    /// whether this call made it. `reference` is the node reference of the
    /// placing occurrence.
    pub(crate) fn part(
        &mut self,
        (fs, part): (usize, usize),
        fallback_name: &str,
        graphics: Graphics,
        reference: &str,
    ) -> Result<(ProductDefinitionId, bool), CodecError> {
        let mut graphics = graphics.of_definition();
        if self.rules.is_empty() {
            graphics.layer = (0, 0);
        }
        // Every use of a part gathers the state above it again.
        for rule in &self.rules {
            self.ctx_charge(rule.len())?;
            self.ctx_charge(1)?;
        }
        let of_structure = self.overrides.range((fs, 0, 0)..=(fs, u32::MAX, u32::MAX));
        self.ctx_charge(of_structure.clone().count())?;
        let context = Context {
            graphics,
            rules: self.rules.clone(),
            overrides: of_structure
                .filter(|(key, _)| key.1 != prc_type::ASM_PRODUCT_OCCURRENCE)
                .map(|(key, over)| (*key, *over))
                .collect(),
        };
        let uuid = self
            .stream
            .file_structures
            .get(fs)
            .map(|fs| fs.uuid)
            .unwrap_or_default();
        let (id, new) = match self.parts.get_mut(&(fs, part)) {
            Some(known) => {
                if known.context != context && !known.differences_reported {
                    known.differences_reported = true;
                    self.losses
                        .push(PrcLossCode::TreeOverrideUnsupported.note(format!(
                        "PRC file structure {fs}: occurrences show part {part} differently; its \
                         items show the state of the first one"
                    )));
                }
                (known.id.clone(), false)
            }
            None => {
                let use_ = self.lower_part(fs, part, fallback_name, context)?;
                let id = use_.id.clone();
                self.parts.insert((fs, part), use_);
                (id, true)
            }
        };
        if let Some(known) = self.parts.get(&(fs, part)) {
            for (entity_type, unique_id, name, target) in &known.nodes {
                // The units grow with the name, which every use writes again.
                for units in [name.len() / 64, 1] {
                    self.ctx
                        .charge_entities(u64_from_index(units), "PRC scene node")?;
                }
                let item = node_path::encode_reference(uuid, *entity_type, *unique_id);
                let node = node_path::item_node_name(name, &item, reference);
                let Some(identifier) = node_path::identifier_of(&node) else {
                    continue;
                };
                if let Entry::Vacant(slot) = self.tree.nodes.entry(identifier.to_owned()) {
                    self.ctx
                        .retain_bytes(u64_from_index(node.len()), "PRC scene node name")?;
                    slot.insert((node, target.clone()));
                }
            }
        }
        Ok((id, new))
    }

    fn lower_part(
        &mut self,
        fs: usize,
        part: usize,
        fallback_name: &str,
        context: Context,
    ) -> Result<PartUse, CodecError> {
        let data = self
            .stream
            .file_structures
            .get(fs)
            .and_then(|fs| fs.tree.as_ref())
            .and_then(|tree| tree.parts.get(part))
            .ok_or_else(|| CodecError::malformed("PRC part index out of range"))?;
        let base = &data.base.ref_base;
        let id = ids::product_def_part_id(self.stream_idx, fs, part)?;
        let mut definition = ProductDefinition::new(id.clone(), Storage::Embedded);
        definition.kind = Some(ProductDefinitionKind::Part);
        let name = if base.base.name.is_empty() {
            fallback_name
        } else {
            &base.base.name
        };
        definition.source_name = (!name.is_empty()).then(|| name.to_owned());
        let position = self.add_definition(definition)?;

        let prefix = id.key_str().to_owned();
        let target = AttributeTarget::ProductDefinition(id.clone());
        let mut found = attributes::SemanticProductProps::default();
        attributes::lower_attributes(
            self.ctx,
            &base.base.attributes,
            &target,
            &prefix,
            self.ir,
            &mut found,
            self.losses,
        )?;
        self.properties_of(&id).fill_from(found);
        self.identifiers(&target, &prefix, base.unique_id, base.unique_id_cad)?;

        let mut graphics = context.graphics;
        graphics.apply(fs, data.base.graphics);
        let mut scope = Scope {
            fs,
            part,
            definition: id.clone(),
            bodies: Vec::new(),
            occurrences: Vec::new(),
            nodes: Vec::new(),
        };
        let placed = Placed {
            graphics,
            system: None,
        };
        for (index, item) in self.part_items((fs, part)).iter().enumerate() {
            self.item(&mut scope, item, &mut vec![index], placed)?;
        }
        if let Some(definition) = self.ir.model.product_definitions.get_mut(position) {
            definition.bodies = scope.bodies;
            definition.occurrences = scope.occurrences;
        }
        Ok(PartUse {
            id,
            context,
            nodes: scope.nodes,
            differences_reported: false,
        })
    }

    /// Visibility and coordinate system of an item below `above`.
    fn place(
        &mut self,
        fs: usize,
        entity_type: u32,
        content: &RepresentationItemContent,
        above: Placed,
    ) -> Result<(Placed, bool), CodecError> {
        let gfx = content.base.graphics;
        let mut graphics = above.graphics;
        graphics.apply(fs, gfx);
        let over = self
            .overrides
            .get(&(fs, entity_type, content.base.ref_base.unique_id))
            .copied();
        graphics.withheld |= over.is_some_and(|over| over.hidden);
        if let Some((style_fs, style)) = over.map(|over| over.style) {
            graphics.channels.replace(style_fs, style);
        }
        let (system_fs, index) = over
            .map(|over| over.system)
            .filter(|(_, index)| *index != 0)
            .unwrap_or((fs, content.biased_index_local_coordinate_system));
        let own =
            place::coordinate_system(self.stream, system_fs, index, self.unit_mm, self.losses);
        let layer = graphics.layer.1;
        self.ctx_charge(self.rules.len())?;
        let visible = graphics.shown(gfx.behavior_bit_field & GFX_SHOW != 0)
            && self.rules.iter().all(|rule| rule.allows(layer));
        let owner = format_args!(
            "PRC item {} of file structure {fs}",
            content.base.ref_base.unique_id
        );
        let placed = Placed {
            graphics,
            system: place::compose(above.system, own, &owner, self.losses),
        };
        Ok((placed, visible))
    }

    fn item(
        &mut self,
        scope: &mut Scope,
        item: &RepresentationItem,
        path: &mut Vec<usize>,
        above: Placed,
    ) -> Result<(), CodecError> {
        if path.len() > MAX_ENTITY_DEPTH {
            self.losses
                .push(PrcLossCode::TreeReferenceCycle.note(format!(
                    "PRC file structure {}: representation items of part {} are nested too deeply",
                    scope.fs, scope.part
                )));
            return Ok(());
        }
        let (entity_type, content) = match item {
            RepresentationItem::Wrapper { content, .. } => {
                (prc_type::RI_REPRESENTATIONAL_ITEM, content)
            }
            RepresentationItem::BrepModel { content, .. } => (prc_type::RI_BREP_MODEL, content),
            RepresentationItem::Curve { content, .. } => (prc_type::RI_CURVE, content),
            RepresentationItem::Direction { content, .. } => (prc_type::RI_DIRECTION, content),
            RepresentationItem::Plane { content, .. } => (prc_type::RI_PLANE, content),
            RepresentationItem::PointSet { content, .. } => (prc_type::RI_POINT_SET, content),
            RepresentationItem::PolyBrepModel { content, .. } => {
                (prc_type::RI_POLY_BREP_MODEL, content)
            }
            RepresentationItem::PolyWire { content, .. } => (prc_type::RI_POLY_WIRE, content),
            RepresentationItem::Set { content, .. } => (prc_type::RI_SET, content),
            RepresentationItem::CoordinateSystem(system) => {
                (prc_type::RI_COORDINATE_SYSTEM, &system.item_content)
            }
        };
        let (placed, visible) = self.place(scope.fs, entity_type, content, above)?;
        let base = &content.base.ref_base;
        let name = (!base.base.name.is_empty()).then(|| base.base.name.clone());
        let key = format!(
            "{}-r{}",
            scope.definition.key_str(),
            path.iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join(".")
        );

        let exact = match item {
            RepresentationItem::Wrapper { inner, .. } => {
                path.push(0);
                self.item(scope, inner, path, placed)?;
                path.pop();
                return Ok(());
            }
            RepresentationItem::Set { items, .. } => {
                for (index, child) in items.iter().enumerate() {
                    path.push(index);
                    self.item(scope, child, path, placed)?;
                    path.pop();
                }
                return Ok(());
            }
            RepresentationItem::Direction {
                origin, direction, ..
            } => {
                let origin = origin
                    .map(|origin| space::scale_point_mm(origin, self.unit_mm))
                    .transpose()?
                    .map(|p| [p.x, p.y, p.z]);
                return self.construction(
                    scope,
                    &key,
                    "direction",
                    [
                        name.map(AttributeValue::String),
                        Some(AttributeValue::Boolean(visible)),
                    ]
                    .into_iter()
                    .chain([
                        origin.and_then(AttributeValue::vector),
                        AttributeValue::vector(*direction),
                    ])
                    .chain([placed.system.and_then(flat)])
                    .collect(),
                );
            }
            RepresentationItem::CoordinateSystem(system) => {
                let owner = format_args!("PRC coordinate system item of part {}", scope.part);
                let own = place::placement(&system.transform, self.unit_mm, &owner, self.losses);
                let values = vec![
                    name.map(AttributeValue::String),
                    Some(AttributeValue::Boolean(visible)),
                    place::compose(placed.system, own, &owner, self.losses).and_then(flat),
                ];
                return self.construction(scope, &key, "coordinate_system", values);
            }
            RepresentationItem::PointSet { points, .. } => {
                let mut positions = Vec::new();
                self.ctx_charge(points.len())?;
                for point in points {
                    let mut point = space::scale_point_mm(*point, self.unit_mm)?;
                    if let Some(system) = placed.system {
                        match system.apply_point(point) {
                            Some(moved) => point = moved.get(),
                            None => continue,
                        }
                    }
                    positions.extend(FinitePoint3::new(point));
                }
                if positions.len() != points.len() {
                    self.losses
                        .push(PrcLossCode::TreeEntityMalformed.note(format!(
                            "PRC file structure {}: a point set of part {} has non-finite points",
                            scope.fs, scope.part
                        )));
                }
                let id = ids::point_cloud_id(self.stream_idx, scope.fs, scope.part, path)?;
                let mut cloud = PointCloud::new(id.clone(), scope.definition.clone());
                cloud.positions = positions;
                cloud.name = name.as_deref().and_then(NonBlankString::new);
                cloud.visible = Some(visible);
                if placed.graphics.layer.1 != 0 {
                    self.tree.layered.push((
                        placed.graphics.layer.1,
                        PresentationItem::PointCloud {
                            point_cloud: id.clone(),
                        },
                    ));
                }
                self.ir.model.point_clouds.push(cloud);
                scope.nodes.push((
                    entity_type,
                    base.unique_id,
                    base.base.name.clone(),
                    NodeTarget::PointCloud(id),
                ));
                return self.item_attributes(
                    &AttributeTarget::ProductDefinition(scope.definition.clone()),
                    content,
                    &key,
                );
            }
            RepresentationItem::BrepModel { exact_geometry, .. }
            | RepresentationItem::Curve { exact_geometry, .. }
            | RepresentationItem::Plane { exact_geometry, .. } => *exact_geometry,
            RepresentationItem::PolyBrepModel { .. } | RepresentationItem::PolyWire { .. } => None,
        };

        let mut exact_key = None;
        let body = match exact {
            Some((context, body)) => {
                let position = |biased: u32| usize::try_from(biased.checked_sub(1)?).ok();
                match position(context).zip(position(body)) {
                    Some((context, body)) => {
                        let id = ids::body_id(self.stream_idx, scope.fs, context, body)?;
                        let found = self.lowered.bodies.contains(&id);
                        if !self.holds_body(scope.fs, context, body) {
                            self.losses
                                .push(PrcLossCode::TreeReferenceUnresolved.note(format!(
                                    "PRC file structure {}: an item of part {} refers to body \
                                     {body} of context {context}, which its geometry does not hold",
                                    scope.fs, scope.part
                                )));
                        }
                        exact_key = found.then_some((scope.fs, context, body));
                        found.then_some(id)
                    }
                    None => None,
                }
            }
            None => None,
        };
        let mesh = self.mesh(scope.fs, content.biased_index_tessellation)?;
        let entry = content
            .biased_index_tessellation
            .checked_sub(1)
            .and_then(|i| usize::try_from(i).ok())
            .map(|index| (scope.fs, index));
        let body = match (body, entry) {
            (None, Some((fs, index))) => {
                let source = ids::tessellation_id(self.stream_idx, fs, index)?;
                match self.lowered.wires.get(&source) {
                    Some(wire) if self.claimed_wires.insert(wire.clone()) => Some(wire.clone()),
                    Some(_) => {
                        self.losses
                            .push(PrcLossCode::TreeEntityMalformed.note(format!(
                                "PRC file structure {fs}: several items show the wire of \
                                 tessellation {index}; it is kept once"
                            )));
                        return Ok(());
                    }
                    None => None,
                }
            }
            (body, _) => body,
        };
        if body.is_none() && mesh.is_none() {
            if entity_type == prc_type::RI_PLANE {
                let values = vec![
                    name.map(AttributeValue::String),
                    Some(AttributeValue::Boolean(visible)),
                    placed.system.and_then(flat),
                ];
                return self.construction(scope, &key, "plane", values);
            }
            if exact.is_none() && content.biased_index_tessellation == 0 {
                self.losses
                    .push(PrcLossCode::TreeEntityMalformed.note(format!(
                        "PRC file structure {}: an item of part {} has no geometry",
                        scope.fs, scope.part
                    )));
                return Ok(());
            }
        }

        if let Some(position) = body.as_ref().and_then(|id| self.bodies.get(id)) {
            if let Some(body) = self.ir.geometry.bodies.get_mut(*position) {
                body.visible = Some(visible);
                if body.name.is_none() {
                    body.name.clone_from(&name);
                }
            }
        }
        let target = match (&body, &mesh) {
            (Some(body), _) => AttributeTarget::Body(body.clone()),
            (None, Some((_, id))) => AttributeTarget::Tessellation(id.clone()),
            (None, None) => AttributeTarget::ProductDefinition(scope.definition.clone()),
        };
        self.item_attributes(&target, content, &key)?;

        let moved = placed.system.filter(|system| {
            (body.is_some() || mesh.is_some())
                && !system.agrees_with(
                    Transform::identity(),
                    IDENTITY_LINEAR_TOL,
                    IDENTITY_OFFSET_TOL,
                )
        });
        let definition = match moved {
            Some(system) => {
                let id = ProductDefinitionId::mint(format!("prc:model:product-definition#{key}"))
                    .map_err(|e| CodecError::malformed(format_args!("prc item id: {e}")))?;
                let occurrence_id = OccurrenceId::mint(format!("prc:model:occurrence#{key}"))
                    .map_err(|e| CodecError::malformed(format_args!("prc item id: {e}")))?;
                let mut definition = ProductDefinition::new(id.clone(), Storage::Embedded);
                definition.kind = Some(ProductDefinitionKind::Part);
                definition.source_name.clone_from(&name);
                definition.bodies.extend(body.clone());
                self.add_definition(definition)?;
                let mut occurrence =
                    Occurrence::new(occurrence_id.clone(), id.clone(), Some(system));
                occurrence.name.clone_from(&name);
                occurrence.visible = Some(visible);
                self.add_occurrence(occurrence)?;
                scope.occurrences.push(occurrence_id);
                id
            }
            None => {
                scope.bodies.extend(body.clone());
                scope.definition.clone()
            }
        };
        let layer = placed.graphics.layer.1;
        if layer != 0 {
            if let Some(body) = &body {
                self.tree
                    .layered
                    .push((layer, PresentationItem::Body { body: body.clone() }));
            }
            if let Some((_, tessellation)) = &mesh {
                self.tree.layered.push((
                    layer,
                    PresentationItem::Tessellation {
                        tessellation: tessellation.clone(),
                    },
                ));
            }
        }
        self.tree
            .item_entities
            .entry((scope.fs, base.unique_id))
            .or_insert(self.tree.items.len());
        scope.nodes.push((
            entity_type,
            base.unique_id,
            base.base.name.clone(),
            NodeTarget::Item(self.tree.items.len()),
        ));
        self.tree.items.push(ItemBinding {
            definition,
            name,
            visible,
            body,
            mesh,
            channels: placed.graphics.channels,
            entry,
            exact: exact_key,
        });
        Ok(())
    }

    /// Whether the geometry that was read holds body `body` of context
    /// `context`.
    fn holds_body(&self, fs: usize, context: usize, body: usize) -> bool {
        self.stream
            .file_structures
            .get(fs)
            .and_then(|fs| fs.geometry.as_ref())
            .and_then(|geometry| geometry.contexts.get(context))
            .is_some_and(|context| body < context.bodies.len())
    }

    /// The lowered mesh at the biased index `index` and the identity of this
    /// use of it.
    fn mesh(
        &mut self,
        fs: usize,
        index: u32,
    ) -> Result<Option<(TessellationId, TessellationId)>, CodecError> {
        let Some(index) = index.checked_sub(1).and_then(|i| usize::try_from(i).ok()) else {
            return Ok(None);
        };
        let source = ids::tessellation_id(self.stream_idx, fs, index)?;
        if !self.lowered.tessellations.contains(&source) {
            let stated = self
                .stream
                .file_structures
                .get(fs)
                .and_then(|fs| fs.tessellation.as_ref())
                .is_some_and(|tess| index < tess.items.len() || tess.unread.is_some());
            if !stated {
                self.losses
                    .push(PrcLossCode::TreeReferenceUnresolved.note(format!(
                        "PRC file structure {fs}: an item refers to tessellation {index}, which \
                         its tessellations do not hold"
                    )));
            }
            return Ok(None);
        }
        let uses = self.mesh_uses.entry(source.clone()).or_default();
        let id = if *uses == 0 {
            source.clone()
        } else {
            TessellationId::mint(format!("{}-u{uses}", source.as_str()))
                .map_err(|e| CodecError::malformed(format_args!("prc mesh id: {e}")))?
        };
        *uses = uses
            .checked_add(1)
            .ok_or_else(|| CodecError::malformed("PRC mesh use count overflow"))?;
        Ok(Some((source, id)))
    }

    fn item_attributes(
        &mut self,
        target: &AttributeTarget,
        content: &RepresentationItemContent,
        key: &str,
    ) -> Result<(), CodecError> {
        let base = &content.base.ref_base;
        attributes::lower_attributes(
            self.ctx,
            &base.base.attributes,
            target,
            key,
            self.ir,
            &mut attributes::SemanticProductProps::default(),
            self.losses,
        )?;
        self.identifiers(target, key, base.unique_id, base.unique_id_cad)
    }

    /// Records construction geometry that the document has no carrier for.
    fn construction(
        &mut self,
        scope: &Scope,
        key: &str,
        kind: &str,
        values: Vec<Option<AttributeValue>>,
    ) -> Result<(), CodecError> {
        self.state(
            AttributeTarget::ProductDefinition(scope.definition.clone()),
            &format!("{key}-construction"),
            &format!("prc.construction.{kind}"),
            values,
        )?;
        self.losses
            .push(PrcLossCode::TreeConstructionItemNotGeometry.note(format!(
                "PRC file structure {}: a {kind} item of part {} is kept as an attribute",
                scope.fs, scope.part
            )));
        Ok(())
    }
}

/// The twelve entries of a placement, row by row.
fn flat(transform: Transform) -> Option<AttributeValue> {
    AttributeValue::vector(transform.affine_rows().into_iter().flatten())
}
