// SPDX-License-Identifier: Apache-2.0
//! Node visibility that the default view of a PDF states.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::ids::{OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::tessellation::Meshed;
use cadmpeg_ir::CadIr;

use crate::loss::PrcLossCode;
use crate::product::{node_path, NodeTarget, ProductTree};

/// One node entry of a view.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ViewNode<'a> {
    pub(crate) name: &'a str,
    pub(crate) visible: bool,
}

/// Applies the node visibility of the view a document opens with, so that what
/// a viewer does not show by default is hidden.
///
/// A node can name one use of a shared definition. An item is hidden only when
/// its definition has one occurrence; other such entries are counted in a loss.
pub(crate) fn apply_view_nodes<'a>(
    ir: &mut CadIr,
    tree: &mut ProductTree,
    nodes: impl IntoIterator<Item = ViewNode<'a>>,
    losses: &mut Vec<LossNote>,
) {
    let mut occurrences: Vec<(OccurrenceId, bool)> = Vec::new();
    let mut unmatched: Vec<&str> = Vec::new();
    let mut shared: Vec<&str> = Vec::new();
    let mut uses: BTreeMap<ProductDefinitionId, usize> = BTreeMap::new();
    let bodies: BTreeMap<_, _> = ir
        .geometry
        .bodies
        .iter()
        .enumerate()
        .map(|(at, body)| (body.id.clone(), at))
        .collect();
    let clouds: BTreeMap<_, _> = ir
        .model
        .point_clouds
        .iter()
        .enumerate()
        .map(|(at, cloud)| (cloud.id.clone(), at))
        .collect();
    let meshes: BTreeMap<_, _> = ir
        .model
        .tessellations
        .iter()
        .enumerate()
        .map(|(at, mesh)| (mesh.id.clone(), at))
        .collect();
    for occurrence in &ir.model.occurrences {
        uses.entry(occurrence.prototype.clone())
            .and_modify(|count| *count = count.checked_add(1).unwrap_or(*count))
            .or_insert(1);
    }
    for node in nodes {
        match node_path::resolve_pdf_node(node.name, &tree.nodes) {
            Some(NodeTarget::Occurrence(id)) => occurrences.push((id.clone(), node.visible)),
            Some(NodeTarget::Item(position)) => {
                let Some(item) = tree.items.get_mut(*position) else {
                    continue;
                };
                if item.visible == node.visible {
                    continue;
                }
                if uses.get(&item.definition).is_some_and(|count| *count > 1) {
                    shared.push(node.name);
                    continue;
                }
                item.visible = node.visible;
                if let Some(id) = &item.body {
                    if let Some(body) = bodies
                        .get(id)
                        .and_then(|&at| ir.geometry.bodies.get_mut(at))
                    {
                        body.visible = Some(node.visible);
                    }
                }
                // A mesh without a body holds its own copy of the state.
                if let Some(mesh) = item
                    .mesh
                    .as_ref()
                    .and_then(|(_, id)| meshes.get(id))
                    .and_then(|&at| ir.model.tessellations.get_mut(at))
                {
                    if let Meshed::Definition { visible, .. } = &mut mesh.of {
                        *visible = Some(node.visible);
                    }
                }
            }
            Some(NodeTarget::PointCloud(id)) => {
                if let Some(cloud) = clouds
                    .get(id)
                    .and_then(|&at| ir.model.point_clouds.get_mut(at))
                {
                    cloud.visible = Some(node.visible);
                }
            }
            None => unmatched.push(node.name),
        }
    }
    let changed: BTreeSet<_> = occurrences.iter().map(|(id, _)| id).collect();
    if !changed.is_empty() {
        let state: BTreeMap<_, _> = occurrences.iter().cloned().collect();
        for occurrence in &mut ir.model.occurrences {
            if let Some(visible) = state.get(&occurrence.id) {
                occurrence.visible = Some(*visible);
            }
        }
    }
    if !unmatched.is_empty() || !shared.is_empty() {
        losses.push(PrcLossCode::TreeReferenceUnresolved.note(format!(
            "PDF default view: {} node names match no entity and {} name one use of a shared \
             item; their visibility is not applied",
            unmatched.len(),
            shared.len()
        )));
    }
}
