// SPDX-License-Identifier: Apache-2.0
//! Presentation layers. PRC numbers a layer and gives it no name.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::presentation::{PresentationItem, PresentationLayer};
use cadmpeg_ir::references::InstanceTarget;
use cadmpeg_ir::CadIr;

use crate::ids;
use crate::product::ProductTree;

/// Adds one layer for each layer number that an entity of `tree` states.
pub(crate) fn add_layers(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    stream_idx: usize,
    tree: &ProductTree,
) -> Result<(), CodecError> {
    let mut layers: BTreeMap<u32, BTreeSet<InstanceTarget<PresentationItem>>> = BTreeMap::new();
    for (biased, item) in &tree.layered {
        layers
            .entry(*biased)
            .or_default()
            .insert(InstanceTarget::new(item.clone()));
    }
    for (biased, items) in layers {
        // The stored index counts from one; zero is no layer.
        let Some(number) = biased.checked_sub(1) else {
            continue;
        };
        ctx.charge_entities(1, "PRC layer")?;
        ir.model.presentation_layers.push(PresentationLayer {
            items,
            ..PresentationLayer::new(
                ids::layer_id(stream_idx, 0, number)?,
                format!("Layer {number}"),
            )
        });
    }
    Ok(())
}
