// SPDX-License-Identifier: Apache-2.0
//! Binds the appearances of one stream to what its product structure placed.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::appearance::AppearanceTarget;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::CadIr;

use crate::product::{Channels, ProductTree};

use super::bind::{Looks, MeshEntry, StreamSource};

/// What the style tables need to know about one exact body.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ExactBody {
    /// Faces that the source lists for the body.
    pub(crate) faces: usize,
}

/// Binds the styles of the occurrences, items, meshes, and faces of `tree`.
/// `exact` lists every body of every topological context by file structure,
/// context, and body.
pub(crate) fn apply(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    source: &StreamSource<'_>,
    tree: &ProductTree,
    exact: &BTreeMap<(usize, usize, usize), ExactBody>,
    picture_bytes: &mut usize,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let model = source.model;
    let mut looks = Looks::resolve(ctx, source, picture_bytes, ir, losses)?;
    for (occurrence, channels) in &tree.occurrence_styles {
        let target = AppearanceTarget::Occurrence(occurrence.clone());
        looks.bind(ctx, ir, target, channels, losses)?;
    }
    let mut body_channels: BTreeMap<(usize, usize, usize), Channels> = BTreeMap::new();
    for item in &tree.items {
        if let Some(key) = item.exact {
            body_channels.entry(key).or_insert(item.channels);
        }
        if let Some(body) = &item.body {
            let target = AppearanceTarget::Body(body.clone());
            looks.bind(ctx, ir, target, &item.channels, losses)?;
        }
        let entry = item.entry.and_then(|(fs, index)| {
            let tessellation = model.file_structures.get(fs)?.tessellation.as_ref()?;
            Some((fs, tessellation.items.get(index)?))
        });
        if let (Some((_, mesh)), Some((fs, entry))) = (&item.mesh, entry) {
            let mesh = MeshEntry {
                file_structure: fs,
                tessellation: mesh,
                entry,
            };
            looks.bind_mesh(ctx, ir, &mesh, &item.channels, losses)?;
        }
    }

    // The face styles of one context count through its bodies in order.
    let mut contexts: BTreeMap<(usize, usize), Vec<(usize, Channels)>> = BTreeMap::new();
    for (&(fs, context, body), found) in exact {
        let channels = body_channels
            .get(&(fs, context, body))
            .copied()
            .unwrap_or_default();
        contexts
            .entry((fs, context))
            .or_default()
            .push((found.faces, channels));
    }
    for ((fs, context), bodies) in contexts {
        let Some(extra) = model
            .file_structures
            .get(fs)
            .and_then(|structure| structure.extra_geometry.as_ref())
        else {
            continue;
        };
        looks.bind_exact_faces(ctx, ir, (fs, context), &bodies, extra, losses)?;
    }
    looks.finish(ir);
    Ok(())
}
