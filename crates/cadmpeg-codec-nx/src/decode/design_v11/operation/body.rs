// SPDX-License-Identifier: Apache-2.0
//! Design operations on bodies.

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::body::{
    Combine, DeleteBodies, Extract, Retention, Split, SplitMode, SplitTool,
};
use cadmpeg_ir::design::ops::shared::ToolDisposition;
use cadmpeg_ir::design::ops::surface::Knit;
use cadmpeg_ir::design::options::BooleanOp;
use cadmpeg_ir::design::selection::{MemberOrder, Selection, SetSelection};

use super::{feature_results, pick, selected, sheet_output, unread, Operands, Stated};
use crate::native::features::FeatureBooleanKind;
use crate::native::operation::{BodyOperand, CombinedResults};

pub(super) fn selection<O: MemberOrder>(operand: &BodyOperand) -> Selection<O> {
    match operand {
        BodyOperand::Unread => unread(),
        BodyOperand::Native(native) => selected(native, None),
        BodyOperand::Local { bodies, native } => {
            selected(native, bodies.iter().map(|name| pick(name)).collect())
        }
        BodyOperand::Resolved { bodies, native } => {
            selected(native, bodies.iter().map(|(name, _)| pick(name)).collect())
        }
    }
}

pub(super) fn combine(
    kind: FeatureBooleanKind,
    target: &BodyOperand,
    tools: &BodyOperand,
    combined: &CombinedResults,
) -> Stated {
    let current = matches!(tools, BodyOperand::Resolved { .. });
    let operands = if current {
        Operands::PartlyRead
    } else if (target.known().is_none() && combined.targets.is_none())
        || (tools.known().is_none() && combined.tools.is_none())
    {
        Operands::InputUnread
    } else {
        Operands::Read
    };
    Stated::new(
        FeatureOperation::Combine(Box::new(Combine {
            target: Some(match target {
                BodyOperand::Unread => feature_results(combined.targets.as_deref()),
                _ => selection(target),
            }),
            op: Some(match kind {
                FeatureBooleanKind::Unite => BooleanOp::Join,
                FeatureBooleanKind::Subtract => BooleanOp::Cut,
                FeatureBooleanKind::Intersect => BooleanOp::Intersect,
            }),
            tools_after: (!current).then_some(ToolDisposition::Consumed),
            ..Combine::new(match tools {
                BodyOperand::Unread => feature_results(combined.tools.as_deref()),
                _ => selection(tools),
            })
        })),
        operands,
    )
}

pub(super) fn split(targets: SetSelection, tools: SetSelection) -> FeatureOperation {
    FeatureOperation::Split(Box::new(Split::new(SplitMode::ByTools {
        targets: Some(targets),
        tools: SplitTool::Geometry {
            tools,
            extend: None,
        },
        method: None,
        kept: None::<cadmpeg_ir::design::ops::body::Kept<Dimension<bool>>>,
    })))
}

pub(super) fn of(operand: &BodyOperand, operation: FeatureOperation) -> Stated {
    if operand.known().is_none() {
        Stated::input_unread(operation)
    } else {
        Stated::read(operation)
    }
}

pub(super) fn delete(bodies: &BodyOperand) -> FeatureOperation {
    FeatureOperation::DeleteBodies(Box::new(DeleteBodies {
        retain: Some(Retention::DeleteSelected),
        ..DeleteBodies::new(selection(bodies))
    }))
}

pub(super) fn extract(source: SetSelection) -> FeatureOperation {
    FeatureOperation::Extract(Box::new(Extract::new(source)))
}

pub(super) fn knit(bodies: &BodyOperand) -> FeatureOperation {
    FeatureOperation::Knit(Box::new(Knit::new(selection(bodies), sheet_output())))
}
