// SPDX-License-Identifier: Apache-2.0
//! Hems (`docs/formats/solidedge.md` §15.4): a `JMHemAssocFunction` feature
//! states the edge it folds and its form. The form is native: the length the
//! stored straight length gives depends on the sheet thickness and is not
//! stated.
//!
//! The inner radius, the straight length and the side code are native options
//! of every form.
//!
//! A slot that does not read adds `sheet-metal.hem-field-unread` and leaves its
//! field unstated and marks the feature incomplete. Stored lengths are metres; the
//! design states millimetres.

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::sheet_metal::{Hem, HemForm, SheetMetal, SheetMetalKind};
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::design::selection::{Anchor, Picks, Selection};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::Angle;

use super::{code_of, millimetres, option_key};
use crate::extents::ScalarSlot::Double;
use crate::extents::{named_of_class, slot, FeatureSlots};
use crate::feature_list::{project_part_functions, Listed};
use crate::layout::hem_slots;
use crate::loss::SolidEdgeLossCode;
use crate::proxy::{sheet_edges, PROXY_CLASS, UNREAD_EDGE_RECORD};
use crate::psm::{Cluster, TypeTable};
use crate::slots::is;

const FUNCTION: &str = "JMHemAssocFunction";

const FORM_SINGLE: f64 = 208.0;

fn unread(losses: &mut Vec<LossNote>, object: u32, reason: &str) {
    losses.push(SolidEdgeLossCode::SheetMetalHemFieldUnread.note(format!(
        "the hem of feature object {object:#x} does not state a field: {reason}"
    )));
}

fn length_option(
    options: &mut NativeOptions,
    name: &str,
    metres: f64,
    losses: &mut Vec<LossNote>,
    object: u32,
) {
    match millimetres(metres).filter(|_| metres > 0.0) {
        Some(length) => {
            if let Some(key) = option_key(name) {
                options.insert(key, NativeOption::Length(Dimension::Literal(length)));
            }
        }
        None => unread(
            losses,
            object,
            &format!("the {name} {metres} is not positive"),
        ),
    }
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
        |_, _, object, end, ir, losses| {
            let entry = object.id;
            let slots = FeatureSlots::new(cluster, types, object, end);
            let loss_start = losses.len();
            let edges = match slot(object, end, hem_slots::EDGE)
                .and_then(|id| named_of_class(cluster, types, id, "edge", PROXY_CLASS))
                .and_then(|proxy| {
                    cluster.charge_scan(&proxy)?;
                    sheet_edges(&proxy)
                }) {
                Ok((edges, stated)) => {
                    if !stated {
                        unread(losses, entry, UNREAD_EDGE_RECORD);
                    }
                    edges
                }
                Err(reason) => {
                    unread(losses, entry, &reason);
                    Selection {
                        at: Anchor::Input,
                        picks: Picks::Unread,
                        native: None,
                    }
                }
            };
            let mut native_options = NativeOptions::new();
            for (name, after, what) in [
                ("hem_inner_radius", hem_slots::RADIUS, "inner radius"),
                (
                    "hem_straight_length",
                    hem_slots::STRAIGHT,
                    "straight length",
                ),
            ] {
                match slots.scalar(after, what, Double) {
                    Ok(metres) => {
                        length_option(&mut native_options, name, metres, losses, entry);
                    }
                    Err(reason) => unread(losses, entry, &reason),
                }
            }
            match slots.scalar(hem_slots::SIDE, "side", Double) {
                Ok(value) => match code_of(value) {
                    Some(side) => {
                        if let Some(key) = option_key("hem_side_code") {
                            native_options
                                .insert(key, NativeOption::Integer(Dimension::Literal(side)));
                        }
                    }
                    None => unread(
                        losses,
                        entry,
                        &format!("the side code {value} does not read as a whole number"),
                    ),
                },
                Err(reason) => unread(losses, entry, &reason),
            }
            let form = match slots.scalar(hem_slots::FORM, "form", Double) {
                Ok(code) => match code_of(code) {
                    Some(n) => {
                        if let Some(key) = option_key("hem_form_code") {
                            native_options
                                .insert(key, NativeOption::Integer(Dimension::Literal(n)));
                        }
                        if matches!(n, 211 | 213) {
                            for (name, after) in [
                                ("hem_second_radius", hem_slots::SECOND_RADIUS),
                                ("hem_second_length", hem_slots::SECOND_LENGTH),
                            ] {
                                match slots.scalar(after, name, Double) {
                                    Ok(value) => {
                                        length_option(
                                            &mut native_options,
                                            name,
                                            value,
                                            losses,
                                            entry,
                                        );
                                    }
                                    Err(reason) => unread(losses, entry, &reason),
                                }
                            }
                            match slots.scalar(hem_slots::SWEEP, "sweep", Double) {
                                Ok(value) => match Angle::new(value) {
                                    Some(angle) => {
                                        if let Some(key) = option_key("hem_sweep_angle") {
                                            native_options.insert(
                                                key,
                                                NativeOption::Angle(Dimension::Literal(angle)),
                                            );
                                        }
                                    }
                                    None => unread(
                                        losses,
                                        entry,
                                        &format!("the sweep angle {value} is not finite"),
                                    ),
                                },
                                Err(reason) => unread(losses, entry, &reason),
                            }
                        }
                        if is(code, FORM_SINGLE) {
                            "solidedge:hem-single".to_owned()
                        } else {
                            format!("solidedge:hem-form-{n}")
                        }
                    }
                    None => {
                        unread(
                            losses,
                            entry,
                            &format!("the form code {code} is not a whole number"),
                        );
                        "solidedge:hem-form".to_owned()
                    }
                },
                Err(reason) => {
                    unread(losses, entry, &reason);
                    "solidedge:hem-form".to_owned()
                }
            };
            let form = NonBlankString::new(form).ok_or_else(|| {
                (
                    SolidEdgeLossCode::SheetMetalHemFieldUnread,
                    format!("the hem form of feature object {entry:#x} has no name"),
                )
            })?;
            let incomplete = losses.len() != loss_start;
            losses.push(SolidEdgeLossCode::SheetMetalHemFieldUnread.note(format!(
                "the hem of feature object {entry:#x} states its form natively; its length, gap, \
             side and position are not stated"
            )));
            let operation = FeatureOperation::SheetMetal(Box::new(SheetMetal {
                kind: SheetMetalKind::Hem(Hem {
                    edges,
                    form: HemForm::Native(form),
                    side: None,
                    position: None,
                    rule: ir
                        .design
                        .sheet_metal_rules
                        .first()
                        .map(|rule| rule.id.clone()),
                }),
                allowance: None,
                native_options,
                source_settings: NativeOptions::new(),
            }));
            Ok((operation, incomplete))
        },
    );
}

#[cfg(test)]
mod tests;
