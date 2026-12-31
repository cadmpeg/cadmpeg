// SPDX-License-Identifier: Apache-2.0
//! Presentation state and layer validation.

use cadmpeg_core::graph::keyed_cycles;

use super::record_finding;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::index::{ModelIndex, StandardIndex};
use cadmpeg_ir::report::check::{Check, Finding};
use cadmpeg_ir::report::Severity;

pub(super) fn check_presentation(ids: &ModelIndex<'_>, findings: &mut Vec<Finding>) {
    let ir: &CadIr = ids.ir();
    if ir.model.presentation_layers.is_empty() {
        return;
    }
    let mut parents = Vec::new();
    for layer in &ir.model.presentation_layers {
        if let Some(parent) = &layer.parent {
            if ids
                .presentation_layers(parent.as_str(), StandardIndex)
                .is_some()
            {
                parents.push((layer.id.as_str(), [parent.as_str()]));
            }
        }
    }
    for layer in keyed_cycles(parents).members() {
        record_finding(
            findings,
            Check::Presentation,
            Severity::Error,
            Some(layer),
            cadmpeg_ir::rule!(
                "presentation.presentation-layer-own-ancestor-through-parent",
                "presentation layer is its own ancestor through `parent`"
            ),
        );
    }
}
