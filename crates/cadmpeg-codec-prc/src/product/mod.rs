// SPDX-License-Identifier: Apache-2.0
//! Product structure of one ISO 14739-1 PRC stream: definitions and their
//! occurrences, placement, visibility, representation items, attributes, and
//! the names by which a PDF view refers to them.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

mod attributes;
mod graphics;
mod items;
mod layers;
mod node_path;
mod place;
mod views;
mod walk;

#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::{u64_from_index, ArenaClass, DecodeContext};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::ids::{BodyId, OccurrenceId, PointCloudId, ProductDefinitionId, TessellationId};
use cadmpeg_ir::presentation::PresentationItem;
use cadmpeg_ir::products::{Occurrence, ProductDefinition, ProductDefinitionKind, Storage};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::tessellation::{Meshed, Tessellation};
use cadmpeg_ir::CadIr;
use cadmpeg_ir::ExternalDocument;

use crate::loss::PrcLossCode;

use crate::ids;

use crate::model::PrcStreamModel;

pub(crate) use graphics::{Channels, StyleRef};
pub(crate) use layers::add_layers;
pub(crate) use place::stream_unit_mm;
pub(crate) use views::{apply_view_nodes, ViewNode};

/// The bodies and meshes that the geometry and tessellation passes lowered. An
/// item that names another one stays without it.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Lowered<'a> {
    pub(crate) bodies: &'a BTreeSet<BodyId>,
    pub(crate) tessellations: &'a BTreeSet<TessellationId>,
    /// Wire bodies of wire tessellations, keyed by the tessellation.
    pub(crate) wires: &'a BTreeMap<TessellationId, BodyId>,
}

/// One representation item and what shows it.
#[derive(Debug, Clone)]
pub(crate) struct ItemBinding {
    /// The definition that holds the item.
    pub(crate) definition: ProductDefinitionId,
    pub(crate) name: Option<String>,
    pub(crate) visible: bool,
    pub(crate) body: Option<BodyId>,
    /// The lowered mesh of the item, and the identity its use here takes. The
    /// two differ for the second and later items that show one mesh.
    pub(crate) mesh: Option<(TessellationId, TessellationId)>,
    /// The styles of the item within its part.
    pub(crate) channels: Channels,
    /// File structure and position of the tessellation entry of the mesh.
    pub(crate) entry: Option<(usize, usize)>,
    /// File structure, context and body of the exact body.
    pub(crate) exact: Option<(usize, usize, usize)>,
}

/// What a PDF view node name stands for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum NodeTarget {
    Occurrence(OccurrenceId),
    /// Position in [`ProductTree::items`].
    Item(usize),
    PointCloud(PointCloudId),
}

/// The product structure of one stream, as far as other passes need it.
#[derive(Debug, Default)]
pub(crate) struct ProductTree {
    /// Millimetres per length unit of the stream.
    pub(crate) unit_mm: f64,
    pub(crate) items: Vec<ItemBinding>,
    /// PDF node names and their targets, keyed by the identifier that ends the
    /// name.
    pub(crate) nodes: BTreeMap<String, (String, NodeTarget)>,
    /// Items by file structure and unique identifier.
    pub(crate) item_entities: BTreeMap<(usize, u32), usize>,
    /// The definition that each product occurrence record places, by file
    /// structure and position.
    pub(crate) occurrence_definitions: BTreeMap<(usize, usize), ProductDefinitionId>,
    /// Styles that an occurrence states above what its definition holds.
    pub(crate) occurrence_styles: Vec<(OccurrenceId, Channels)>,
    /// The layer number of every placed entity that states one.
    pub(crate) layered: Vec<(u32, PresentationItem)>,
    /// Producer and version of the source program.
    pub(crate) producer: Vec<(NonBlankString, String)>,
}

/// Lowers the product structure of `stream` into `ir`. Bodies and meshes that
/// `lowered` names must be in place before [`attach_meshes`] is called.
pub(crate) fn lower_stream_tree(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    stream_idx: usize,
    stream: &PrcStreamModel,
    unit_mm: f64,
    lowered: Lowered<'_>,
    losses: &mut Vec<LossNote>,
) -> Result<ProductTree, CodecError> {
    walk::lower(ctx, ir, stream_idx, stream, unit_mm, lowered, losses)
}

/// Puts the root definitions of `streams` streams below one root of the
/// document, where there are several.
pub(crate) fn join_stream_roots(ir: &mut CadIr, streams: usize) -> Result<(), CodecError> {
    if streams < 2 {
        return Ok(());
    }
    let mut occurrences = Vec::new();
    for stream in 0..streams {
        let root = ids::product_def_model_root_id(stream)?;
        if let Some(definition) = ir
            .model
            .product_definitions
            .iter_mut()
            .find(|definition| definition.id == root)
        {
            definition.storage = Storage::Embedded;
        }
        let id = OccurrenceId::mint(format!("prc:model:occurrence#stream-{stream}"))
            .map_err(|e| CodecError::malformed(format_args!("prc occurrence id: {e}")))?;
        let mut occurrence = Occurrence::new(id.clone(), root, None);
        occurrence.visible = Some(true);
        ir.model.occurrences.push(occurrence);
        occurrences.push(id);
    }
    let id = ProductDefinitionId::mint("prc:model:product-definition#document")
        .map_err(|e| CodecError::malformed(format_args!("prc definition id: {e}")))?;
    let mut document = ProductDefinition::root(id, ExternalDocument::default());
    document.kind = Some(ProductDefinitionKind::Assembly);
    document.occurrences = occurrences;
    ir.model.product_definitions.push(document);
    Ok(())
}

/// Gives a document whose tree is damaged the root that its records need: a
/// root definition where no stream made one, and below the root each body that
/// no definition lists.
pub(crate) fn complete_root(ir: &mut CadIr, losses: &mut Vec<LossNote>) -> Result<(), CodecError> {
    let position = ir
        .model
        .product_definitions
        .iter()
        .position(ProductDefinition::is_root);
    let listed: BTreeSet<&BodyId> = ir
        .model
        .product_definitions
        .iter()
        .flat_map(|definition| {
            let instanced = definition.instance_bodies.iter();
            definition
                .bodies
                .iter()
                .chain(instanced.flat_map(|entry| entry.bodies.iter()))
        })
        .collect();
    let orphans: Vec<BodyId> = ir
        .geometry
        .bodies
        .iter()
        .filter(|body| !listed.contains(&body.id))
        .map(|body| body.id.clone())
        .collect();
    if position.is_none() && ir.populated_arena(ArenaClass::Model).is_none() {
        return Ok(());
    }
    let position = match position {
        Some(position) => position,
        None => {
            let id = ProductDefinitionId::mint("prc:model:product-definition#document")
                .map_err(|e| CodecError::malformed(format_args!("prc definition id: {e}")))?;
            let mut root = ProductDefinition::root(id, ExternalDocument::default());
            root.kind = Some(ProductDefinitionKind::Assembly);
            let position = ir.model.product_definitions.len();
            ir.model.product_definitions.push(root);
            position
        }
    };
    if orphans.is_empty() {
        return Ok(());
    }
    losses.push(PrcLossCode::TreeReferenceUnresolved.note(format!(
        "PRC: {} bodies that no readable part lists stand below the document root",
        orphans.len()
    )));
    if let Some(root) = ir.model.product_definitions.get_mut(position) {
        root.bodies.extend(orphans);
    }
    Ok(())
}

/// Puts the meshes of the items into the document, each as a display of its
/// item's body, or else as geometry of its item's definition. A mesh that
/// several items show is repeated under the identity of each use. Returns the
/// meshes that no item shows.
pub(crate) fn attach_meshes(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    tree: &ProductTree,
    mut meshes: BTreeMap<TessellationId, Tessellation>,
) -> Result<Vec<Tessellation>, CodecError> {
    let mut used = BTreeSet::new();
    for item in &tree.items {
        let Some((source, id)) = &item.mesh else {
            continue;
        };
        let Some(mesh) = meshes.get(source) else {
            continue;
        };
        // A repeat is a whole copy of the mesh.
        if !used.insert(source.clone()) {
            for count in [mesh.vertex_count(), mesh.triangle_count()] {
                ctx.charge_entities(u64_from_index(count), "PRC repeated mesh")?;
            }
        }
        let mut mesh = mesh.clone();
        mesh.id = id.clone();
        mesh.of = match &item.body {
            Some(body) => Meshed::Body {
                body: body.clone(),
                faces: match mesh.of {
                    Meshed::Body { faces, .. } => faces,
                    _ => Vec::new(),
                },
            },
            None => Meshed::Definition {
                definition: item.definition.clone(),
                name: item.name.as_deref().and_then(NonBlankString::new),
                color: None,
                visible: Some(item.visible),
            },
        };
        ir.model.tessellations.push(mesh);
    }
    meshes.retain(|id, _| !used.contains(id));
    Ok(meshes.into_values().collect())
}
