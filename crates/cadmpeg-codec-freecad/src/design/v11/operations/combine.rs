// SPDX-License-Identifier: Apache-2.0
//! Booleans and compounds stated from the records their properties stored.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::design::ops::body::Combine;
use cadmpeg_ir::design::ops::shared::ToolDisposition;
use cadmpeg_ir::design::selection::OrderedSelection;

use crate::design::combine::{ReadCombine, ReadCombineOp, ReadOperands};
use crate::design::operand::{ReadSelection, ReadTarget};

use super::{
    pick, unread, Anchor, BooleanOp, FeatureOperation, FreecadLossCode, LossNote, MemberOrder,
    Members, NativeName, NativeNameValue, NonBlankString, PickTarget, Picks, Selection, Stating,
};

/// The design Boolean of `read`, and whether a stored operand is not in it. The
/// target of a `PartDesign` Boolean is its base feature, and its tools are in
/// the current state.
pub(super) fn combine(
    read: &ReadCombine,
    stating: &Stating<'_>,
    losses: &mut Vec<LossNote>,
) -> (FeatureOperation, bool) {
    let mut reading = Reading::new(stating, false);
    let (target, tools) = match &read.operands {
        ReadOperands::TargetTools { target, tools } => {
            let target = reading.operands(target, &stating.anchor);
            (Some(target), reading.operands(tools, &Anchor::Current))
        }
        ReadOperands::Peers(shapes) => (None, reading.operands(shapes, &stating.anchor)),
    };
    if reading.dropped {
        losses.push(FreecadLossCode::FeatureOperandNotTransferred.note(format!(
            "{}: boolean operands have no complete design projection",
            stating.feature
        )));
    }
    let operation = FeatureOperation::Combine(Box::new(Combine {
        target,
        tools,
        op: Some(match read.op {
            ReadCombineOp::Join => BooleanOp::Join,
            ReadCombineOp::Cut => BooleanOp::Cut,
            ReadCombineOp::Intersect => BooleanOp::Intersect,
        }),
        tools_after: Some(if read.keeps_tools {
            ToolDisposition::Kept
        } else {
            ToolDisposition::Consumed
        }),
        new_component: None,
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
    }));
    (operation, reading.skipped)
}

/// The design compound of the objects `read` links, and whether a stored
/// operand is not in it. A compound takes each object once.
pub(super) fn compound(
    read: &ReadSelection,
    stating: &Stating<'_>,
    losses: &mut Vec<LossNote>,
) -> (FeatureOperation, bool) {
    let mut reading = Reading::new(stating, true);
    let tools: OrderedSelection = reading.operands(read, &Anchor::Current);
    if reading.dropped {
        losses.push(FreecadLossCode::FeatureOperandNotTransferred.note(format!(
            "{}: compound members have no complete design projection",
            stating.feature
        )));
    }
    let operation = FeatureOperation::Combine(Box::new(Combine {
        target: None,
        tools,
        op: Some(BooleanOp::Compound),
        tools_after: Some(ToolDisposition::Kept),
        new_component: None,
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
    }));
    (operation, reading.skipped)
}

struct Reading<'a> {
    stating: &'a Stating<'a>,
    /// The operation reads an object once, however often it is linked.
    once: bool,
    /// A link is not stated as it is stored.
    dropped: bool,
    /// A link is not in the selection.
    skipped: bool,
}

impl<'a> Reading<'a> {
    fn new(stating: &'a Stating<'a>, once: bool) -> Self {
        Self {
            stating,
            once,
            dropped: false,
            skipped: false,
        }
    }

    fn operands<O: MemberOrder>(
        &mut self,
        selection: &ReadSelection,
        anchor: &Anchor,
    ) -> Selection<O> {
        let mut picks = Vec::new();
        let mut seen = BTreeSet::new();
        let mut skipped = false;
        for link in &selection.links {
            let Some(link) = link.as_ref().filter(|link| link.subelements.is_empty()) else {
                skipped = true;
                continue;
            };
            if !seen.insert(link.object.as_str()) {
                self.dropped |= !self.once;
                continue;
            }
            let held = link
                .target
                .as_ref()
                .map(ReadTarget::feature)
                .filter(|feature| self.stating.context.stated_features.contains(*feature));
            if let Some(feature) = held {
                picks.push(pick(PickTarget::FeatureResult(feature.clone()), None));
            } else if let Some(name) = NonBlankString::new(link.object.clone()) {
                self.dropped = true;
                picks.push(pick(
                    PickTarget::Native { within: None },
                    Some(NativeName {
                        codec: cadmpeg_ir::codec_id!("fcstd"),
                        value: NativeNameValue::Text(name),
                    }),
                ));
            } else {
                skipped = true;
            }
        }
        self.dropped |= skipped;
        let mut stated = unread(Some(&selection.property), anchor);
        match Members::new(picks) {
            Ok(picks) if !picks.as_slice().is_empty() => {
                stated.picks = Picks::Named(picks);
                self.skipped |= skipped;
            }
            _ => self.dropped = true,
        }
        stated
    }
}
