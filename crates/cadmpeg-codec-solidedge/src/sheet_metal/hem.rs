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
use cadmpeg_ir::design::selection::{Anchor, OrderedSelection, Picks, Selection};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::Angle;

use super::{code_of, millimetres, option_key};
use crate::extents::{double_slot, is, named_of_class, slot};
use crate::features::{feature_id, feature_indices, part_functions, Listed};
use crate::layout::hem_slots;
use crate::loss::SolidEdgeLossCode;
use crate::proxy::{sheet_edges, PROXY_CLASS, UNREAD_EDGE_RECORD};
use crate::psm::{Cluster, Object, TypeTable};

/// The function of a hem.
const FUNCTION: &str = "JMHemAssocFunction";

/// The form code of a single hem.
const FORM_SINGLE: f64 = 208.0;

fn unread(losses: &mut Vec<LossNote>, object: u32, reason: &str) {
    losses.push(SolidEdgeLossCode::SheetMetalHemFieldUnread.note(format!(
        "the hem of feature object {object:#x} does not state a field: {reason}"
    )));
}

fn edges(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    object: &Object<'_>,
    end: usize,
) -> Result<(OrderedSelection, bool), String> {
    let id = slot(object, end, hem_slots::EDGE)?;
    let proxy = named_of_class(cluster, types, id, "edge", PROXY_CLASS)?;
    sheet_edges(&proxy)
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

/// State each hem feature. A slot that does not read adds
/// `sheet-metal.hem-field-unread`.
pub(crate) fn project(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    listed: &[Listed],
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) {
    let feature_indices = feature_indices(&ir.design.features);
    for (entry, _, object, end) in part_functions(cluster, types, listed, |name| name == FUNCTION) {
        let loss_start = losses.len();
        let edges = match edges(cluster, types, &object, end) {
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
            match double_slot(cluster, types, &object, end, after, what) {
                Ok(metres) => {
                    length_option(&mut native_options, name, metres, losses, entry);
                }
                Err(reason) => unread(losses, entry, &reason),
            }
        }
        match double_slot(cluster, types, &object, end, hem_slots::SIDE, "side") {
            Ok(value) => match code_of(value) {
                Some(side) => {
                    if let Some(key) = option_key("hem_side_code") {
                        native_options.insert(key, NativeOption::Integer(Dimension::Literal(side)));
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
        let form = match double_slot(cluster, types, &object, end, hem_slots::FORM, "form") {
            Ok(code) => match code_of(code) {
                Some(n) => {
                    if let Some(key) = option_key("hem_form_code") {
                        native_options.insert(key, NativeOption::Integer(Dimension::Literal(n)));
                    }
                    if matches!(n, 211 | 213) {
                        for (name, after) in [
                            ("hem_second_radius", hem_slots::SECOND_RADIUS),
                            ("hem_second_length", hem_slots::SECOND_LENGTH),
                        ] {
                            match double_slot(cluster, types, &object, end, after, name) {
                                Ok(value) => {
                                    length_option(&mut native_options, name, value, losses, entry);
                                }
                                Err(reason) => unread(losses, entry, &reason),
                            }
                        }
                        match double_slot(cluster, types, &object, end, hem_slots::SWEEP, "sweep") {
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
        let Some(form) = NonBlankString::new(form) else {
            continue;
        };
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
        let id = feature_id(entry);
        if let Some(feature) = feature_indices
            .get(&id)
            .and_then(|&index| ir.design.features.get_mut(index))
        {
            if incomplete {
                feature.unstated = Some(cadmpeg_ir::topology::Unstated::Members);
            }
            feature.definition.operation = operation;
        }
    }
}

#[cfg(test)]
mod tests;
