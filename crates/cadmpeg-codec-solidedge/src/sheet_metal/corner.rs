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

use super::{code_of, features_of, millimetres, option_key};
use crate::extents::{double_slot, measure_slot};
use crate::features::{feature_id, Listed};
use crate::loss::SolidEdgeLossCode;
use crate::psm::{Cluster, TypeTable};

/// The function of a close corner.
const FUNCTION: &str = "JMCloseCornerAssocFunction";

/// Bytes after the function name of each slot (§15.7).
const CLOSURE_AFTER_NAME: usize = 124;
const RELIEF_AFTER_NAME: usize = 152;
const SIZE_AFTER_NAME: usize = 180;
const GAP_AFTER_NAME: usize = 244;
const OVERLAP_AFTER_NAME: usize = 272;

/// Add the stored close-corner fields to the native options of each close
/// corner. A field that does not read is left out and adds
/// `sheet-metal.corner-field-unread`.
pub(crate) fn project(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    listed: &[Listed],
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) {
    for (entry, object, end) in features_of(cluster, types, listed, FUNCTION) {
        let code = |after: usize, what: &str| {
            let stored = double_slot(cluster, types, &object, end, after, what)?;
            code_of(stored)
                .map(|code| NativeOption::Integer(Dimension::Literal(code)))
                .ok_or_else(|| format!("the {what} {stored} is not an integer"))
        };
        let length = |after: usize, what: &str| {
            let metres = measure_slot(cluster, types, &object, end, after, what)?;
            millimetres(metres)
                .filter(|_| metres >= 0.0)
                .map(|length| NativeOption::Length(Dimension::Literal(length)))
                .ok_or_else(|| format!("the {what} {metres} is not a length"))
        };
        let ratio = |after: usize, what: &str| {
            let stored = double_slot(cluster, types, &object, end, after, what)?;
            FiniteReal::new(stored)
                .map(|ratio| NativeOption::Real(Dimension::Literal(ratio)))
                .ok_or_else(|| format!("the {what} {stored} is not finite"))
        };
        let mut found = Vec::new();
        for (name, value) in [
            (
                "corner_closure_code",
                code(CLOSURE_AFTER_NAME, "closure code"),
            ),
            (
                "corner_relief_code",
                code(RELIEF_AFTER_NAME, "treatment code"),
            ),
            ("corner_relief_size", length(SIZE_AFTER_NAME, "relief size")),
            ("corner_gap", length(GAP_AFTER_NAME, "corner gap")),
            (
                "corner_overlap_ratio",
                ratio(OVERLAP_AFTER_NAME, "overlap ratio"),
            ),
        ] {
            match value {
                Ok(value) => found.push((name, value)),
                Err(reason) => {
                    losses.push(SolidEdgeLossCode::SheetMetalCornerFieldUnread.note(format!(
                    "the {name} of the close corner of feature object {entry:#x} does not read: {reason}"
                )));
                }
            }
        }
        let id = feature_id(entry);
        let Some(FeatureOperation::Native { native_options, .. }) = ir
            .design
            .features
            .iter_mut()
            .find(|f| f.id == id)
            .map(|feature| &mut feature.definition.operation)
        else {
            continue;
        };
        for (name, value) in found {
            if let Some(key) = option_key(name) {
                native_options.insert(key, value);
            }
        }
    }
}

#[cfg(test)]
mod tests;
