// SPDX-License-Identifier: Apache-2.0
//! Close corners (`docs/formats/solidedge.md` §15.7): the IR holds no
//! operation that closes the corner between two flanges, so a
//! `JMCloseCornerAssocFunction` feature stays a native operation and the
//! stored closure code, relief code, relief size, corner gap and overlap ratio
//! are its native options.
//! Stored lengths are metres; the design states millimetres.

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::FiniteReal;

use super::{code_of, millimetres, option_key};
use crate::extents::FeatureSlots;
use crate::extents::ScalarSlot::{Double, Measure};
use crate::feature_list::{project_part_functions, Listed};
use crate::layout::corner_slots;
use crate::loss::SolidEdgeLossCode;
use crate::psm::{Cluster, TypeTable};

const FUNCTION: &str = "JMCloseCornerAssocFunction";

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
        |feature, _, object, end, _, losses| {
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
                millimetres(metres)
                    .filter(|_| metres >= 0.0)
                    .map(|length| NativeOption::Length(Dimension::Literal(length)))
                    .ok_or_else(|| format!("the {what} {metres} is not a length"))
            };
            let ratio = |after: usize, what: &str| {
                let stored = slots.scalar(after, what, Double)?;
                FiniteReal::new(stored)
                    .map(|ratio| NativeOption::Real(Dimension::Literal(ratio)))
                    .ok_or_else(|| format!("the {what} {stored} is not finite"))
            };
            let mut operation = feature.definition.operation.clone();
            let mut native_options = match &mut operation {
                FeatureOperation::Native { native_options, .. } => Some(native_options),
                _ => None,
            };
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
                        if let (Some(options), Some(key)) = (&mut native_options, option_key(name))
                        {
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
            Ok((operation, losses.len() != loss_start))
        },
    );
}

#[cfg(test)]
mod tests;
