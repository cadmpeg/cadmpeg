// SPDX-License-Identifier: Apache-2.0
//! Booleans and compounds stated from the records their properties stored.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::design::ops::body::Combine;
use cadmpeg_ir::design::ops::shared::ToolDisposition;
use cadmpeg_ir::design::selection::{OrderedSelection, SetSelection};

use crate::design::combine::{ReadCombine, ReadCombineOp, ReadOperands};
use crate::design::operand::ReadSelection;

use super::{
    name_pick, pick, unread, Anchor, BooleanOp, FeatureOperation, FreecadLossCode, LossNote,
    MemberOrder, Members, Picked, Picks, ReadTarget, Selection, Stating,
};

/// The design Boolean of `read`, and whether a stored operand is not in it. The
/// target of a `PartDesign` Boolean is its base feature, and its tools are in
/// the current state. A tool that is also the target is left out. It changes
/// nothing in a join or an intersection, and a cut by it leaves nothing.
pub(super) fn combine(
    read: &ReadCombine,
    stating: &Stating<'_>,
    losses: &mut Vec<LossNote>,
) -> (FeatureOperation, bool) {
    let mut reading = Reading::new(stating, false);
    let (target, tools) = match &read.operands {
        ReadOperands::TargetTools { target, tools } => {
            let target: SetSelection = reading.operands(target, &stating.anchor);
            if let Picks::Named(picks) = &target.picks {
                reading.targets = picks.as_slice().to_vec();
            }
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
    let unstated = reading.skipped || (reading.repeated > 0 && read.op == ReadCombineOp::Cut);
    (operation, unstated)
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
    /// The picks of the target, which no tool repeats.
    targets: Vec<Picked>,
    /// The tools left out because they repeat the target.
    repeated: usize,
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
            targets: Vec::new(),
            repeated: 0,
            dropped: false,
            skipped: false,
        }
    }

    fn operands<O: MemberOrder>(
        &mut self,
        selection: &ReadSelection,
        anchor: &Anchor,
    ) -> Selection<O> {
        let at = self.stating.place_of(anchor, selection);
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
                .filter(|target| !self.stating.is_unheld(&at, target))
                .and_then(|target| self.stating.result(target));
            let picked = held.map(|target| pick(target, None)).or_else(|| {
                self.dropped = true;
                name_pick(&link.object, None)
            });
            match picked {
                Some(picked) if self.targets.contains(&picked) => {
                    self.repeated += 1;
                    self.dropped = true;
                }
                Some(picked) => picks.push(picked),
                None => skipped = true,
            }
        }
        self.dropped |= skipped;
        let mut stated = unread(Some(&selection.property), &at);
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
