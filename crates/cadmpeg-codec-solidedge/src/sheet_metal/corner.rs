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
use cadmpeg_ir::scalar::{Angle, FiniteReal, NonNegativeLength, PositiveLength};

use super::{code_of, governing_rule_id, option_key};
use crate::extents::{named_of_class, nonnegative_mm, slot, FeatureSlots};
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

/// Tolerance for the square centre position, in millimetres.
const EPS_CENTRE: f64 = 1e-6;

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

struct Seam {
    form: CornerSeamForm,
    relief: Option<CornerRelief>,
    left: String,
    assumptions: Vec<&'static str>,
}

fn seam(options: &NativeOptions) -> Option<Seam> {
    let option = |name: &str| options.get(&option_key(name)?);
    let code = |name: &str| match option(name) {
        Some(NativeOption::Integer(Dimension::Literal(code))) => Some(*code),
        _ => None,
    };
    let native = |what: &str, code: i64| NonBlankString::new(format!("solidedge:{what}:{code}"));
    let length = |name: &str| match option(name) {
        Some(NativeOption::Length(Dimension::Literal(length))) => Some(*length),
        _ => None,
    };
    let size = |name: &str| {
        length(name)
            .and_then(|length| PositiveLength::new(length.get()))
            .map(Dimension::Literal)
    };
    let closure = code("corner_closure_code")?;
    let mut left = vec!["the relief offset and cut angle"];
    let mut assumptions = Vec::new();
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
            assumptions
                .push("the round relief is centred where the developed bend centre lines meet");
            let diameter = size("corner_relief_size");
            if diameter.is_some() {
                assumptions.push("the relief size is the full diameter, not the radius");
            } else {
                left.push("the diameter of the relief");
            }
            Some(CornerRelief::Round { diameter })
        }
        Some(RELIEF_SQUARE) => {
            let undisplaced =
                length("corner_relief_offset").is_some_and(|offset| offset.get() == 0.0);
            let width = size("corner_square_side").filter(|_| !undisplaced);
            if undisplaced {
                assumptions.push("a relief offset of zero does not displace the square");
            }
            if width.is_some() {
                assumptions.push("the square side is its full width, not its half width");
                if length("corner_relief_offset").is_some() {
                    assumptions.push("the relief offset runs from the square's near corner along its bisector to the corner point");
                }
            }
            let displaced = length("corner_square_side")
                .zip(length("corner_relief_offset"))
                .is_some_and(|(side, offset)| {
                    side.get() > 0.0
                        && offset.get() > 0.0
                        && (offset.get() - side.get() * std::f64::consts::FRAC_1_SQRT_2).abs()
                            > EPS_CENTRE
                });
            if displaced {
                left.push("the displaced square relief and its size");
                Some(CornerRelief::Native(native(
                    "corner_relief",
                    RELIEF_SQUARE,
                )?))
            } else {
                assumptions.push("the square is centred where the developed bend centre lines meet, with its sides parallel to those lines");
                if width.is_none() {
                    left.push("the width of the relief");
                }
                Some(CornerRelief::Square { width })
            }
        }
        Some(code) => {
            left.push("the form and the size of the relief");
            Some(CornerRelief::Native(native("corner_relief", code)?))
        }
    };
    Some(Seam {
        form,
        relief,
        left: left.join(", "),
        assumptions,
    })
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
                Ok(NativeOption::Length(Dimension::Literal(
                    nonnegative_mm(metres, what)?.into(),
                )))
            };
            let ratio = |after: usize, what: &str| {
                let stored = slots.scalar(after, what, Double)?;
                FiniteReal::new(stored)
                    .map(|ratio| NativeOption::Real(Dimension::Literal(ratio)))
                    .ok_or_else(|| format!("the {what} {stored} is not finite"))
            };
            let angle = slots
                .scalar(corner_slots::ANGLE, "cut angle", Double)
                .and_then(|value| {
                    Angle::new(value)
                        .map(|angle| NativeOption::Angle(Dimension::Literal(angle)))
                        .ok_or_else(|| format!("the cut angle {value} is not finite"))
                });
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
                (
                    "corner_relief_offset",
                    length(corner_slots::OFFSET, "relief offset"),
                ),
                ("corner_cut_angle", angle),
                (
                    "corner_square_side",
                    length(corner_slots::SIDE, "square side"),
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
            let active_size =
                match option_key("corner_relief_code").and_then(|key| options.get(&key)) {
                    Some(NativeOption::Integer(Dimension::Literal(RELIEF_CIRCULAR))) => {
                        Some("corner_relief_size")
                    }
                    Some(NativeOption::Integer(Dimension::Literal(RELIEF_SQUARE))) => {
                        Some("corner_square_side")
                    }
                    _ => None,
                };
            if let Some(name) = active_size {
                if let Some(NativeOption::Length(Dimension::Literal(size))) =
                    option_key(name).and_then(|key| options.get(&key))
                {
                    if size.get() == 0.0 {
                        losses.push(SolidEdgeLossCode::SheetMetalCornerFieldUnread.note(format!(
                            "the {name} of the close corner of feature object {entry:#x} is zero; the relief size is unstated"
                        )));
                    }
                }
            }
            let incomplete = losses.len() != loss_start;
            let cut_angle_read =
                option_key("corner_cut_angle").is_some_and(|key| options.contains_key(&key));
            let stated = corner_edges(cluster, types, object, end).and_then(|corner| {
                seam(&options)
                    .map(|seam| (corner, seam))
                    .ok_or_else(|| "the closure code does not read".to_owned())
            });
            let mut assumptions = Vec::new();
            let (operation, code, message) = match stated {
                Ok((corner, seam)) => {
                    assumptions = seam.assumptions;
                    let kind = SheetMetalKind::CornerSeam {
                        corners: vec![corner],
                        seam: seam.form,
                        relief: seam.relief,
                        rule: governing_rule_id(ir),
                    };
                    let operation = FeatureOperation::SheetMetal(Box::new(SheetMetal {
                        native_options: options,
                        ..SheetMetal::new(kind)
                    }));
                    let message = format!(
                        "the design does not state {}, which stay native options",
                        seam.left
                    );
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
            if cut_angle_read {
                assumptions.push("the value at offset 392 is the cut angle in radians");
            }
            if !assumptions.is_empty() {
                losses.push(SolidEdgeLossCode::SheetMetalCornerAssumed.note(format!(
                    "the close corner of feature object {entry:#x}: {}",
                    assumptions.join("; ")
                )));
            }
            losses.push(code.note(format!(
                "the close corner of feature object {entry:#x}: {message}"
            )));
            Ok((operation, incomplete))
        },
    );
}

#[cfg(test)]
mod tests;
