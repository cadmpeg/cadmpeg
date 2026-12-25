// SPDX-License-Identifier: Apache-2.0
//! Boundary fills in the v11 design layer (§6.5).

use std::num::NonZeroU32;

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::shared::ToolDisposition;
use cadmpeg_ir::design::ops::surface::BoundaryFill;
use cadmpeg_ir::design::options::{Boolean, BooleanOp, NativeOptions, Targets};
use cadmpeg_ir::design::selection::{Anchor, SetSelection};

use super::body::Source;
use crate::loss::F3dLossCode;
use crate::records::feature::boundary_fill::{DesignBoundaryFill, DesignBoundaryFillOperands};

/// A fill of the cells that the body and plane tools bound. A cell is a record
/// of the cell list.
pub(super) fn boundary_fill(
    stored: Option<&DesignBoundaryFill>,
    source: &mut Source<'_>,
) -> FeatureOperation {
    let operands = stored.and_then(|stored| stored.operands.as_ref());
    let tools = match operands {
        Some(operands) => listed_tools(operands, source),
        None => assumed_tools(source),
    };
    let mut cells = operands
        .map_or(&[][..], |operands| &operands.cells)
        .iter()
        .map(|cell| source.records(cell.map(NonZeroU32::get), "a cell"))
        .collect::<Vec<_>>();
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
    if matches!(boolean, Some(Some(_))) && !source.scope.enters_empty_state() {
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
        merge: operands.map(|_| Dimension::Literal(true)),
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

/// The members of the body groups and the plane groups that the scope lists,
/// then those of its other groups.
fn listed_tools(operands: &DesignBoundaryFillOperands, source: &mut Source<'_>) -> SetSelection {
    let mut records = Vec::new();
    for (list, slot) in [
        (&operands.body_groups, "a body tool"),
        (&operands.plane_tools, "a plane tool"),
    ] {
        for group in list {
            match group {
                Some(group) => records.push(group.get()),
                None => source.unstated(slot),
            }
        }
    }
    let unlisted = source
        .read
        .groups(source.scope)
        .iter()
        .filter(|group| !group.members().is_empty())
        .map(|group| group.record_index)
        .filter(|record| !records.contains(record))
        .collect::<Vec<_>>();
    if !unlisted.is_empty() {
        source.assume(
            F3dLossCode::FeatureBoundaryFillToolsAssumed,
            format_args!(
                "the operand lists of the scope do not name the groups {unlisted:?}; their members are read as tools (DR-597)"
            ),
        );
        records.extend(unlisted);
    }
    let named = operands
        .removal
        .iter()
        .flat_map(|removal| removal.references.iter().flatten().flatten())
        .filter(|record| !operands.cells.contains(&Some(**record)))
        .map(|record| record.get())
        .filter(|record| !records.contains(record))
        .collect::<Vec<_>>();
    if !named.is_empty() {
        source.assume(
            F3dLossCode::FeatureBoundaryFillToolsAssumed,
            format_args!(
                "the two lists before the body-group list of the scope name the records {named:?}; they are assumed to be no tools, and the fill does not state them (DR-597)"
            ),
        );
    }
    source.listed(records, "the tools")
}

/// The members of every group of a scope whose operand lists are unread.
fn assumed_tools(source: &mut Source<'_>) -> SetSelection {
    if !source.read.groups(source.scope).is_empty() {
        source.assume(
            F3dLossCode::FeatureBoundaryFillToolsAssumed,
            "the operand lists of the scope are unread; the members of its groups are read as tools, and whether cells that touch merge is not stated (DR-597)",
        );
    }
    source.role_members(|_| true, "the tools")
}

#[cfg(test)]
mod tests;
