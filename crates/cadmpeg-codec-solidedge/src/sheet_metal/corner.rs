// SPDX-License-Identifier: Apache-2.0
//! Close corners (`docs/formats/solidedge.md` §15.7). Stored lengths are
//! metres; the design states millimetres.

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::sheet_metal::{
    CornerRelief, CornerSeamForm, SheetMetal, SheetMetalKind,
};
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::design::selection::{Anchor, Members, Picks, Selection, SetSelection};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{FiniteReal, Length, NonNegativeLength};

use super::{code_of, governing_rule_id, option_key};
use crate::extents::{named_of_class, nonnegative_length, slot, FeatureSlots};
use crate::feature_list::{project_part_functions, Listed};
use crate::layout::corner_slots;
use crate::loss::SolidEdgeLossCode;
use crate::proxy::{edge_selection, PROXY_CLASS};
use crate::psm::{Cluster, Object, TypeTable};
use crate::slots::ScalarSlot::{Double, Measure};

const FUNCTION: &str = "JMCloseCornerAssocFunction";
const CLOSURE_OVERLAP: i64 = 104;
const RELIEF_NONE: i64 = 105;
const RELIEF_CIRCULAR: i64 = 107;
const RELIEF_SQUARE: i64 = 222;

/// The two edges of the corner, where its proxy names two.
fn corner_edges(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    object: &Object<'_>,
    end: usize,
) -> Result<[SetSelection; 2], String> {
    let id = slot(object, end, corner_slots::CORNER)?;
    let proxy = named_of_class(cluster, types, id, "corner", PROXY_CLASS)?;
    let (selection, stated): (SetSelection, bool) = edge_selection(&proxy);
    if !stated {
        return Err("the corner selection does not read in full".to_owned());
    }
    let edges = match selection.picks {
        Picks::Named(edges) => edges.into_vec(),
        _ => Vec::new(),
    };
    let found = edges.len();
    let [first, second] = <[_; 2]>::try_from(edges)
        .map_err(|_| format!("the corner selection names {found} edges and not two"))?;
    let one = |edge| {
        Members::new(vec![edge])
            .map(|edge| Selection::new(Anchor::Input, Picks::Named(edge)))
            .map_err(str::to_owned)
    };
    Ok([one(first)?, one(second)?])
}

/// The seam and the relief that the stored codes and the gap state (§15.7),
/// with the stored values that they do not hold.
fn seam(options: &NativeOptions) -> Option<(CornerSeamForm, Option<CornerRelief>, String)> {
    let option = |name: &str| options.get(&option_key(name)?);
    let code = |name: &str| match option(name) {
        Some(NativeOption::Integer(Dimension::Literal(code))) => Some(*code),
        _ => None,
    };
    let native = |what: &str, code: i64| NonBlankString::new(format!("solidedge:{what}:{code}"));
    let closure = code("corner_closure_code")?;
    let mut left = Vec::new();
    let form = if closure == CLOSURE_OVERLAP {
        left.push("which wall overlaps, that the gap is square to it, and the overlap ratio");
        let gap = match option("corner_gap") {
            Some(NativeOption::Length(Dimension::Literal(gap))) => {
                NonNegativeLength::new(gap.get()).map(Dimension::Literal)
            }
            _ => None,
        };
        CornerSeamForm::Overlap { gap, over: None }
    } else {
        left.push("the seam form and its gap");
        CornerSeamForm::Native(native("corner_closure", closure)?)
    };
    let relief = match code("corner_relief_code") {
        None => None,
        Some(RELIEF_NONE) => Some(CornerRelief::Absent),
        Some(RELIEF_CIRCULAR) => {
            left.push("the diameter of the relief");
            Some(CornerRelief::Round { diameter: None })
        }
        Some(RELIEF_SQUARE) => {
            left.push("the width of the relief");
            Some(CornerRelief::Square { width: None })
        }
        Some(code) => {
            left.push("the form and the size of the relief");
            Some(CornerRelief::Native(native("corner_relief", code)?))
        }
    };
    Some((form, relief, left.join(", ")))
}

pub(crate) fn project(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    listed: &[Listed],
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) {
    project_part_functions(
        cluster,
        types,
        listed,
        |name| name == FUNCTION,
        ir,
        losses,
        |feature, _, object, end, ir, losses| {
            let entry = object.id;
            let loss_start = losses.len();
            let slots = FeatureSlots::new(cluster, types, object, end);
            let code = |after: usize, what: &str| {
                let stored = slots.scalar(after, what, Double)?;
                code_of(stored)
                    .map(|code| NativeOption::Integer(Dimension::Literal(code)))
                    .ok_or_else(|| format!("the {what} {stored} is not an integer"))
            };
            let length = |after: usize, what: &str| {
                let metres = slots.scalar(after, what, Measure)?;
                let Dimension::Literal(length) = nonnegative_length(metres, what)? else {
                    return Err(format!("the {what} {metres} is not a length"));
                };
                Length::new(length.get())
                    .map(|length| NativeOption::Length(Dimension::Literal(length)))
                    .ok_or_else(|| format!("the {what} {metres} is not finite"))
            };
            let ratio = |after: usize, what: &str| {
                let stored = slots.scalar(after, what, Double)?;
                FiniteReal::new(stored)
                    .map(|ratio| NativeOption::Real(Dimension::Literal(ratio)))
                    .ok_or_else(|| format!("the {what} {stored} is not finite"))
            };
            let mut options = NativeOptions::new();
            for (name, value) in [
                (
                    "corner_closure_code",
                    code(corner_slots::CLOSURE, "closure code"),
                ),
                (
                    "corner_relief_code",
                    code(corner_slots::RELIEF, "treatment code"),
                ),
                (
                    "corner_relief_size",
                    length(corner_slots::SIZE, "relief size"),
                ),
                ("corner_gap", length(corner_slots::GAP, "corner gap")),
                (
                    "corner_overlap_ratio",
                    ratio(corner_slots::OVERLAP, "overlap ratio"),
                ),
            ] {
                match value {
                    Ok(value) => {
                        if let Some(key) = option_key(name) {
                            options.insert(key, value);
                        }
                    }
                    Err(reason) => {
                        losses.push(SolidEdgeLossCode::SheetMetalCornerFieldUnread.note(format!(
                    "the {name} of the close corner of feature object {entry:#x} does not read: {reason}"
                )));
                    }
                }
            }
            let incomplete = losses.len() != loss_start;
            let stated = corner_edges(cluster, types, object, end).and_then(|corner| {
                seam(&options)
                    .map(|seam| (corner, seam))
                    .ok_or_else(|| "the closure code does not read".to_owned())
            });
            let (operation, code, message) = match stated {
                Ok((corner, (seam, relief, left))) => {
                    let kind = SheetMetalKind::CornerSeam {
                        corners: vec![corner],
                        seam,
                        relief,
                        rule: governing_rule_id(ir),
                    };
                    let operation = FeatureOperation::SheetMetal(Box::new(SheetMetal {
                        native_options: options,
                        ..SheetMetal::new(kind)
                    }));
                    let message =
                        format!("the design does not state {left}, which stay native options");
                    (
                        operation,
                        SolidEdgeLossCode::SheetMetalCornerUnstated,
                        message,
                    )
                }
                Err(reason) => {
                    let mut operation = feature.definition.operation.clone();
                    if let FeatureOperation::Native { native_options, .. } = &mut operation {
                        native_options.extend(options);
                    }
                    let message = format!("it stays a native operation: {reason}");
                    (operation, SolidEdgeLossCode::FeatureKindUnknown, message)
                }
            };
            losses.push(code.note(format!(
                "the close corner of feature object {entry:#x}: {message}"
            )));
            Ok((operation, incomplete))
        },
    );
}

#[cfg(test)]
mod tests;
