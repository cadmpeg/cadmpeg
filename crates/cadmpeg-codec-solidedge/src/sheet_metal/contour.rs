// SPDX-License-Identifier: Apache-2.0
//! Base contour flanges (`docs/formats/solidedge.md` §15.5): a
//! `JMBaseContourFlangeFunction` feature states its open profile, its inside
//! bend radius, its neutral factor, its thickness, its projection side
//! and its finite extent as a typed contour flange with native controls.
//!
//! A feature whose profile is not a stated sketch stays unresolved and adds
//! `sheet-metal.contour-flange-unread`. Its readable scalar fields remain
//! native options of the unresolved operation. Stored lengths are metres; the design
//! states millimetres.

use cadmpeg_core::decode::View;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::shared::{Limit, Span};
use cadmpeg_ir::design::ops::sheet_metal::{BendSpec, RadiusSide, SheetMetal, SheetMetalKind};
use cadmpeg_ir::design::options::SymmetricMeasure;
use cadmpeg_ir::design::options::{NativeOption, NativeOptions, Thickness};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{FiniteReal, NonNegativeLength, PositiveLength};

use super::millimetres;
use super::option_key;
use super::positive;
use crate::extents::ScalarSlot::{Double, Measure};
use crate::extents::{positive_depth, FeatureSlots, KIND_FINITE};
use crate::feature_list::{project_part_functions, Listed};
use crate::layout::contour_slots;
use crate::loss::SolidEdgeLossCode;
use crate::psm::{Cluster, TypeTable};
use crate::slots::is;

mod side;

const FUNCTION: &str = "JMBaseContourFlangeFunction";

const THICKNESS_SIDES: [(f64, i64); 2] = [(1.0, 1), (2.0, 2)];
const LEFT_OF_WALK: i64 = 1;
/// The side values of the projection side slot (§6.2).
const PROJECTION_SIDES: [(f64, i64); 3] = [(1.0, 1), (2.0, 2), (3.0, 3)];

fn unread(losses: &mut Vec<LossNote>, object: u32, reason: &str) {
    losses.push(
        SolidEdgeLossCode::SheetMetalContourFlangeUnread.note(format!(
            "the contour flange of feature object {object:#x} does not state a field: {reason}"
        )),
    );
}

fn rule_thickness(ir: &CadIr) -> Option<Dimension<PositiveLength>> {
    ir.design
        .sheet_metal_rules
        .first()
        .and_then(|rule| rule.thickness.clone())
}

pub(crate) fn project(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    listed: &[Listed],
    variables: &super::VariableObjects,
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
            let profile_id = end
                .checked_add(contour_slots::PROFILE)
                .and_then(|at| View::u32_le_at(object.bytes, at));
            let profile = match profile_id
                .ok_or_else(|| "the profile is not a stated sketch".to_owned())
                .and_then(|profile| {
                    crate::sketches::profiles_selection(
                        ir,
                        cluster,
                        types,
                        &feature.id,
                        &[profile],
                        false,
                        "contour flange",
                    )
                }) {
                Ok(profile) => Some(profile),
                Err(reason) => {
                    losses.push(
                        SolidEdgeLossCode::SheetMetalContourFlangeUnread.note(format!(
                        "the contour flange of feature object {entry:#x} does not read: {reason}; \
                     the feature stays unresolved"
                    )),
                    );
                    None
                }
            };
            let mut native_options = NativeOptions::new();
            let has_profile = profile.is_some();
            let typed_profile = profile.clone();
            let mut radius_value = None;
            let mut distance = None;
            let mut projection = None;
            let mut thickness_side = None;
            if let (Some(key), Some(profile)) = (option_key("profile"), profile) {
                native_options.insert(key, NativeOption::OrderedSelection(profile));
            }
            let slots = FeatureSlots::new(cluster, types, object, end);
            match slots.scalar(contour_slots::RADIUS, "radius", Double) {
                Ok(metres) => match millimetres(metres).filter(|_| metres > 0.0) {
                    Some(radius) => {
                        radius_value = NonNegativeLength::new(radius.get());
                        if let Some(key) = option_key("inside_bend_radius") {
                            native_options
                                .insert(key, NativeOption::Length(Dimension::Literal(radius)));
                        }
                    }
                    None => unread(
                        losses,
                        entry,
                        &format!("the bend radius {metres} is not positive"),
                    ),
                },
                Err(reason) => unread(losses, entry, &reason),
            }
            let mut neutral_factor_read = false;
            match slots.scalar(contour_slots::NEUTRAL_FACTOR, "neutral factor", Double) {
                Ok(stored) => match FiniteReal::new(stored) {
                    Some(factor) => {
                        neutral_factor_read = true;
                        if let Some(key) = option_key("neutral_factor") {
                            native_options
                                .insert(key, NativeOption::Real(Dimension::Literal(factor)));
                        }
                    }
                    None => unread(losses, entry, "the neutral factor is not finite"),
                },
                Err(reason) => unread(losses, entry, &format!("the neutral factor: {reason}")),
            }
            for (name, after, what, allowed) in [
                (
                    "thickness_side",
                    contour_slots::THICKNESS_SIDE,
                    "thickness side",
                    &THICKNESS_SIDES[..],
                ),
                (
                    "projection_side",
                    contour_slots::PROJECTION_SIDE,
                    "projection side",
                    &PROJECTION_SIDES[..],
                ),
            ] {
                match slots.scalar(after, what, Double) {
                    Ok(side) => match allowed.iter().find(|(stored, _)| is(side, *stored)) {
                        Some((_, code)) => {
                            if name == "thickness_side" {
                                thickness_side = Some(*code);
                            }
                            if name == "projection_side" {
                                projection = Some(*code);
                            }
                            if let Some(key) = option_key(name) {
                                native_options
                                    .insert(key, NativeOption::Integer(Dimension::Literal(*code)));
                            }
                        }
                        None => unread(losses, entry, &format!("the {what} {side} is not stated")),
                    },
                    Err(reason) => unread(losses, entry, &reason),
                }
            }
            let extent = slots
                .scalar(contour_slots::KIND, "extent kind", Double)
                .and_then(|kind| {
                    if !is(kind, KIND_FINITE) {
                        return Err(format!("the extent kind {kind} is not 13"));
                    }
                    let metres = slots.scalar(contour_slots::WIDTH, "extent", Measure)?;
                    positive_depth(metres, "extent")
                });
            match extent {
                Ok(length) => {
                    if let Some(key) = option_key("extent_distance") {
                        native_options.insert(key, NativeOption::Length(length.clone()));
                    }
                    distance = Some(length);
                }
                Err(reason) => unread(losses, entry, &reason),
            }
            let typed =
                has_profile && radius_value.is_some() && distance.is_some() && projection.is_some();
            let mut assumed = Vec::new();
            let thickness = match slots
                .scalar(contour_slots::THICKNESS, "thickness", Double)
                .and_then(|metres| {
                    positive(metres)
                        .zip(millimetres(metres))
                        .ok_or_else(|| format!("the thickness {metres} is not positive"))
                }) {
                Ok((thickness, length)) => {
                    if let Some(key) = option_key("thickness") {
                        native_options
                            .insert(key, NativeOption::Length(Dimension::Literal(length)));
                    }
                    Some(thickness)
                }
                Err(reason) => {
                    let rule = rule_thickness(ir).filter(|_| typed);
                    if rule.is_some() {
                        assumed.push(SolidEdgeLossCode::SheetMetalContourThicknessAssumed.note(
                            format!(
                            "the contour flange of feature object {entry:#x} does not state its \
                             thickness: {reason}; it is assumed to have the thickness of the \
                             sheet-metal rule"
                        ),
                        ));
                    } else {
                        unread(losses, entry, &reason);
                    }
                    rule
                }
            };
            let wall_side =
                thickness_side
                    .filter(|_| typed)
                    .zip(profile_id)
                    .and_then(|(code, profile)| {
                        match side::thickness_side(
                            ir,
                            cluster,
                            types,
                            profile,
                            code == LEFT_OF_WALK,
                        ) {
                            Ok((side, start)) => {
                                assumed.push(
                                    SolidEdgeLossCode::SheetMetalContourThicknessAssumed.note(
                                        format!(
                                    "the thickness side of the contour flange of feature object \
                                 {entry:#x} is assumed: {start}"
                                ),
                                    ),
                                );
                                Some(side)
                            }
                            Err(reason) => {
                                unread(losses, entry, &format!("the thickness side: {reason}"));
                                None
                            }
                        }
                    });
            let mut controls = super::contour_controls::Reader {
                cluster,
                types,
                object,
                end,
                options: NativeOptions::new(),
                unread: Vec::new(),
                native: Vec::new(),
            };
            let has_controls =
                crate::extents::optional_slot(object, end, contour_slots::MITER_POSITION)
                    .is_ok_and(|position| position.is_some());
            let method_absent =
                crate::extents::optional_slot(object, end, contour_slots::BEND_METHOD)
                    .is_ok_and(|method| method.is_none());
            let rule_named = if method_absent && !has_controls {
                true
            } else {
                controls.method(false, variables, !ir.design.sheet_metal_rules.is_empty())
                    || (method_absent && variables[super::BEND_METHOD].is_none())
            };
            if has_controls {
                controls.miter(false);
                match controls.code(contour_slots::FIRST_CODE, "contour_code") {
                    Some(57) => {}
                    Some(code) => controls.unread.push(format!("unknown contour code {code}")),
                    None => {}
                }
            }
            for reason in &controls.unread {
                unread(losses, entry, reason);
            }
            native_options.extend(controls.options);
            let incomplete = losses.len() != loss_start;
            losses.extend(controls.native);
            losses.extend(assumed);
            if !has_profile {
                let mut operation = feature.definition.operation.clone();
                if let FeatureOperation::Unresolved {
                    native_options: options,
                    ..
                } = &mut operation
                {
                    options.extend(native_options);
                }
                return Ok((operation, incomplete));
            }
            let neutral_factor_note = if neutral_factor_read {
                "its native neutral factor is retained"
            } else {
                "its neutral factor is not stated"
            };
            if !has_controls {
                losses.push(SolidEdgeLossCode::SheetMetalContourFlangeUnread.note(format!(
                    "the contour flange of feature object {entry:#x} states its profile, bend radius and extent; {neutral_factor_note}; its end controls are not stated"
                )));
            }
            let operation = if let (Some(profile), Some(radius), Some(amount), Some(side)) =
                (typed_profile, radius_value, distance, projection)
            {
                let extent = match side {
                    1 => Span::one_side(Limit::Amount(amount)).turned(),
                    3 => Span::symmetric(amount, SymmetricMeasure::Total),
                    _ => Span::one_side(Limit::Amount(amount)),
                };
                FeatureOperation::SheetMetal(Box::new(SheetMetal {
                    native_options,
                    ..SheetMetal::new(SheetMetalKind::ContourFlange {
                        profile,
                        edges: None,
                        width: None,
                        extent: Some(extent),
                        thickness: (thickness.is_some() || wall_side.is_some()).then_some(
                            Thickness::OneSide {
                                value: thickness,
                                side: wall_side,
                            },
                        ),
                        bend: BendSpec {
                            radius: Some(Dimension::Literal(radius)),
                            radius_side: Some(RadiusSide::Inside),
                            ..BendSpec::new()
                        },
                        vertex_bends: Vec::new(),
                        rule: ir
                            .design
                            .sheet_metal_rules
                            .first()
                            .filter(|_| rule_named)
                            .map(|rule| rule.id.clone()),
                    })
                }))
            } else if let Some(kind) = option_key(FUNCTION) {
                FeatureOperation::Native {
                    kind,
                    marker: None,
                    native_options,
                    source_settings: NativeOptions::new(),
                }
            } else {
                feature.definition.operation.clone()
            };
            Ok((operation, incomplete))
        },
    );
}

#[cfg(test)]
mod tests;
