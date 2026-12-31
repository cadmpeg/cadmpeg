// SPDX-License-Identifier: Apache-2.0
//! Shared decoder state for ASCII, ZLIB, binary, and extended-binary Whip!
//! `W2D` streams. Kept in its own leaf module beneath `w2d` and `w2d_binary`
//! so module dependencies remain strictly acyclic.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;

use cadmpeg_core::decode::WorkBudget;

use crate::planar::{Affine2, PlanarLayer2, PlanarSheet, StrokeStyle};

// resource-cap: MAX_W2D_WORK = 4
pub(crate) const MAX_W2D_WORK: usize = 250_000;

/// Outcome of decoding a single legacy DWF or embedded `.w2d` stream.
#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct W2dDecodeOutput {
    pub(crate) sheet: PlanarSheet,
    pub(crate) has_unsupported: bool,
    pub(crate) unsupported_reason: Option<String>,
    pub(crate) saw_zlib: bool,
    pub(crate) opcode_count: u64,
    pub(crate) units_label: Option<String>,
}

impl W2dDecodeOutput {
    pub(crate) fn note_unsupported(&mut self, reason: impl Into<String>) {
        self.has_unsupported = true;
        if self.unsupported_reason.is_none() {
            self.unsupported_reason = Some(reason.into());
        }
    }
}

/// Mutable Whip! graphics state tracked across ASCII, binary, and extended opcodes.
pub(crate) struct W2dState {
    pub(crate) default_scale_mm: f64,
    pub(crate) transform: Affine2,
    pub(crate) style: StrokeStyle,
    pub(crate) origin: [i32; 2],
    pub(crate) current_node_id: Option<String>,
    layers: Vec<PlanarLayer2>,
    layer_by_id: BTreeMap<String, usize>,
    active_layer: usize,
    pub(crate) output: W2dDecodeOutput,
    pub(crate) budget: WorkBudget,
    pub(crate) stopped: bool,
}

impl W2dState {
    pub(crate) fn new(name: Option<String>, default_scale_mm: f64) -> Self {
        let mut output = W2dDecodeOutput::default();
        output.sheet.name = name;
        let scale = if default_scale_mm.is_finite() && default_scale_mm > 0.0 {
            default_scale_mm
        } else {
            1.0
        };
        Self {
            default_scale_mm: scale,
            transform: Affine2::uniform_scale(scale),
            style: StrokeStyle::default(),
            origin: [0, 0],
            current_node_id: None,
            layers: vec![PlanarLayer2::default()],
            layer_by_id: BTreeMap::new(),
            active_layer: 0,
            output,
            budget: WorkBudget::new(MAX_W2D_WORK),
            stopped: false,
        }
    }

    pub(crate) fn current_layer_mut(&mut self) -> &mut PlanarLayer2 {
        if self.active_layer >= self.layers.len() {
            self.active_layer = 0;
        }
        &mut self.layers[self.active_layer]
    }

    pub(crate) fn select_layer(&mut self, id: &str, name: Option<String>) {
        if let Some(&idx) = self.layer_by_id.get(id) {
            self.active_layer = idx;
            if let Some(new_name) = name {
                if self.layers[idx].name.is_none() {
                    self.layers[idx].name = Some(new_name);
                }
            }
            return;
        }
        let idx = self.layers.len();
        self.layers.push(PlanarLayer2 {
            name: name.or_else(|| Some(id.to_owned())),
            is_explicit: true,
            ..PlanarLayer2::default()
        });
        self.layer_by_id.insert(id.to_owned(), idx);
        self.active_layer = idx;
    }

    pub(crate) fn finish(mut self) -> W2dDecodeOutput {
        self.output.sheet.layers = self.layers;
        self.output
    }
}
