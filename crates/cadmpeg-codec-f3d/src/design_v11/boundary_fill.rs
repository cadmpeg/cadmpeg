// SPDX-License-Identifier: Apache-2.0
//! Boundary fills in the v11 design layer (§6.5).

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::shared::ToolDisposition;
use cadmpeg_ir::design::ops::surface::BoundaryFill;
use cadmpeg_ir::design::options::{Boolean, BooleanOp, NativeOptions, Targets};
use cadmpeg_ir::design::selection::Anchor;

use super::body::Source;
use crate::records::feature::boundary_fill::DesignBoundaryFill;
use crate::records::topology::extrude_selection::DesignOperandRole;

/// A fill of the cells that the body and plane tools bound. A cell is the
/// group of one body region or a record of the cell list.
pub(super) fn boundary_fill(
    stored: Option<&DesignBoundaryFill>,
    source: &mut Source<'_>,
) -> FeatureOperation {
    let operands = stored.and_then(|stored| stored.operands.as_ref());
    let (tools, regions) = match source.read.groups(source.scope) {
        [tools, regions @ ..]
            if tools.scope_reference_ordinal == 0
                && tools.role() == DesignOperandRole::BODIES_A =>
        {
            (Some(*tools), regions)
        }
        regions => (None, regions),
    };
    let planes = operands.map_or(&[][..], |operands| &operands.plane_tools);
    let mut picks = tools.map_or_else(Vec::new, |tools| source.read.members(source.scope, tools));
    for plane in planes {
        match plane {
            Some(record) => picks.push(source.read.pick(source.scope, record.get())),
            None => source.unstated("a plane tool"),
        }
    }
    let tools = source.selection(picks, "the tools");
    let mut cells = regions
        .iter()
        .filter(|group| group.role() == DesignOperandRole::ROLE_0X5)
        .map(|region| source.members(Some(region), "a cell"))
        .collect::<Vec<_>>();
    if cells.is_empty() {
        cells = operands
            .map_or(&[][..], |operands| &operands.cells)
            .iter()
            .map(|cell| source.records(cell.map(std::num::NonZeroU32::get), "a cell"))
            .collect();
    }
    if cells.is_empty() {
        cells.push(source.unread("the cells"));
    }
    let boolean = match stored.map(|stored| stored.operation_word) {
        Some(1) => Some(Some(BooleanOp::Join)),
        Some(2) => Some(Some(BooleanOp::Cut)),
        Some(3) => Some(Some(BooleanOp::Intersect)),
        Some(4) => Some(None),
        _ => None,
    };
    if boolean.is_none() {
        source.unstated("the result operation");
    }
    if matches!(boolean, Some(Some(_))) {
        source.unread.push("the target bodies");
    }
    let tools_after = operands
        .and_then(|operands| operands.removal.as_ref())
        .map(|removal| {
            if removal.remove_tools {
                ToolDisposition::Consumed
            } else {
                ToolDisposition::Kept
            }
        });
    FeatureOperation::BoundaryFill(Box::new(BoundaryFill {
        tools,
        cells,
        regions: None,
        cap_planar: None,
        merge: Some(Dimension::Literal(false)),
        tools_after,
        boolean: boolean.map(|op| match op {
            Some(op) => Boolean::Apply {
                op,
                targets: Some(Targets::unread(Anchor::Input)),
            },
            None => Boolean::NewBody,
        }),
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    }))
}

#[cfg(test)]
mod tests;
