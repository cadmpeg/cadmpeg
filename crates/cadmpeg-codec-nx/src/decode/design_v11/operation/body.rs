// SPDX-License-Identifier: Apache-2.0
//! Design operations on bodies.

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::body::{
    Combine, DeleteBodies, Extract, Retention, Split, SplitMode, SplitTool,
};
use cadmpeg_ir::design::ops::shared::ToolDisposition;
use cadmpeg_ir::design::ops::surface::Knit;
use cadmpeg_ir::design::options::{BooleanOp, NativeOptions};
use cadmpeg_ir::design::refs::EntityRef;
use cadmpeg_ir::design::selection::{MemberOrder, Selection, SetSelection};

use super::{pick, selected, sheet_output, unread, Operands, Stated};
use crate::native::features::FeatureBooleanKind;
use crate::native::operation::BodyOperand;

/// The bodies of `operand`, one pick for each body object it names.
pub(super) fn selection<O: MemberOrder>(operand: &BodyOperand) -> Selection<O> {
    match operand {
        BodyOperand::Unread => unread(),
        BodyOperand::Native(native) => selected(native, None),
        BodyOperand::Local { bodies, native } => {
            selected(native, bodies.iter().map(|name| pick(name, None)).collect())
        }
        BodyOperand::Resolved { bodies, native } => selected(
            native,
            bodies
                .iter()
                .map(|(name, body)| pick(name, Some(vec![EntityRef::Body(body.clone())])))
                .collect(),
        ),
    }
}

/// A Boolean of bodies. A tool in the current geometry was not consumed by
/// the operation, and the record states no disposition of its own.
pub(super) fn combine(
    kind: FeatureBooleanKind,
    target: &BodyOperand,
    tools: &BodyOperand,
) -> Stated {
    let current = matches!(tools, BodyOperand::Resolved { .. });
    let operands = if current {
        Operands::PartlyRead
    } else if target.known().is_none() || tools.known().is_none() {
        Operands::InputUnread
    } else {
        Operands::Read
    };
    Stated::new(
        FeatureOperation::Combine(Box::new(Combine {
            target: Some(selection(target)),
            tools: selection(tools),
            op: Some(match kind {
                FeatureBooleanKind::Unite => BooleanOp::Join,
                FeatureBooleanKind::Subtract => BooleanOp::Cut,
                FeatureBooleanKind::Intersect => BooleanOp::Intersect,
            }),
            tools_after: (!current).then_some(ToolDisposition::Consumed),
            new_component: None,
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
        })),
        operands,
    )
}

pub(super) fn split(targets: SetSelection, tools: SetSelection) -> FeatureOperation {
    FeatureOperation::Split(Box::new(Split {
        mode: SplitMode::ByTools {
            targets: Some(targets),
            tools: SplitTool::Geometry {
                tools,
                extend: None,
            },
            method: None,
            kept: None::<cadmpeg_ir::design::ops::body::Kept<Dimension<bool>>>,
        },
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    }))
}

/// `operation`, whose one operand is `operand`.
pub(super) fn of(operand: &BodyOperand, operation: FeatureOperation) -> Stated {
    if operand.known().is_none() {
        Stated::input_unread(operation)
    } else {
        Stated::read(operation)
    }
}

pub(super) fn delete(bodies: &BodyOperand) -> FeatureOperation {
    FeatureOperation::DeleteBodies(Box::new(DeleteBodies {
        bodies: selection(bodies),
        retain: Some(Retention::DeleteSelected),
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    }))
}

pub(super) fn extract(source: SetSelection) -> FeatureOperation {
    FeatureOperation::Extract(Box::new(Extract {
        source,
        reversed: None,
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    }))
}

pub(super) fn knit(bodies: &BodyOperand) -> FeatureOperation {
    FeatureOperation::Knit(Box::new(Knit {
        elements: selection(bodies),
        tolerance: None,
        simplify: None,
        healing: None,
        federation: None,
        output: sheet_output(),
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    }))
}
