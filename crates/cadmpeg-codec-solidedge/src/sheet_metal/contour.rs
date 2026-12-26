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
use crate::extents::{double_slot, is, measure_slot};
use crate::features::{feature_id, feature_indices, part_functions, Listed};
use crate::layout::contour_slots;
use crate::loss::SolidEdgeLossCode;
use crate::psm::{Cluster, TypeTable};

mod side;

const FUNCTION: &str = "JMBaseContourFlangeFunction";

const KIND_FINITE: f64 = 13.0;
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
    let feature_indices = feature_indices(&ir.design.features);
    for (entry, _, object, end) in part_functions(cluster, types, listed, |name| name == FUNCTION) {
        let loss_start = losses.len();
        let id = feature_id(entry);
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
                    &id,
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
        match double_slot(
            cluster,
            types,
            &object,
            end,
            contour_slots::RADIUS,
            "radius",
        ) {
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
        match double_slot(
            cluster,
            types,
            &object,
            end,
            contour_slots::NEUTRAL_FACTOR,
            "neutral factor",
        ) {
            Ok(stored) => match FiniteReal::new(stored) {
                Some(factor) => {
                    neutral_factor_read = true;
                    if let Some(key) = option_key("neutral_factor") {
                        native_options.insert(key, NativeOption::Real(Dimension::Literal(factor)));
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
            match double_slot(cluster, types, &object, end, after, what) {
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
        match double_slot(
            cluster,
            types,
            &object,
            end,
            contour_slots::KIND,
            "extent kind",
        ) {
            Ok(kind) if is(kind, KIND_FINITE) => {
                match measure_slot(cluster, types, &object, end, contour_slots::WIDTH, "extent")
                    .map(|metres| (metres, millimetres(metres)))
                {
                    Ok((metres, Some(length))) if metres > 0.0 => {
                        distance = Some(length);
                        if let Some(key) = option_key("extent_distance") {
                            native_options
                                .insert(key, NativeOption::Length(Dimension::Literal(length)));
                        }
                    }
                    Ok((metres, _)) => {
                        unread(
                            losses,
                            entry,
                            &format!("the extent {metres} is not positive"),
                        );
                    }
                    Err(reason) => unread(losses, entry, &reason),
                }
            }
            Ok(kind) => unread(losses, entry, &format!("the extent kind {kind} is not 13")),
            Err(reason) => unread(losses, entry, &reason),
        }
        let typed =
            has_profile && radius_value.is_some() && distance.is_some() && projection.is_some();
        let mut assumed = Vec::new();
        let thickness = match double_slot(
            cluster,
            types,
            &object,
            end,
            contour_slots::THICKNESS,
            "thickness",
        )
        .and_then(|metres| {
            positive(metres)
                .zip(millimetres(metres))
                .ok_or_else(|| format!("the thickness {metres} is not positive"))
        }) {
            Ok((thickness, length)) => {
                if let Some(key) = option_key("thickness") {
                    native_options.insert(key, NativeOption::Length(Dimension::Literal(length)));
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
                    match side::thickness_side(ir, cluster, types, profile, code == LEFT_OF_WALK) {
                        Ok((side, start)) => {
                            assumed.push(
                                SolidEdgeLossCode::SheetMetalContourThicknessAssumed.note(format!(
                                    "the thickness side of the contour flange of feature object \
                                 {entry:#x} is assumed: {start}"
                                )),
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
            object: &object,
            end,
            options: NativeOptions::new(),
            unread: Vec::new(),
            native: Vec::new(),
        };
        let rule_named = controls.method(false, variables, !ir.design.sheet_metal_rules.is_empty());
        let has_controls = crate::extents::slot(&object, end, contour_slots::MITER_POSITION)
            .is_ok_and(|id| id != 0);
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
        if incomplete {
            if let Some(feature) = feature_indices
                .get(&id)
                .and_then(|&i| ir.design.features.get_mut(i))
            {
                feature.unstated = Some(cadmpeg_ir::topology::Unstated::Members);
            }
        }
        if !has_profile {
            if let Some(FeatureOperation::Unresolved {
                native_options: options,
                ..
            }) = feature_indices
                .get(&id)
                .and_then(|&i| ir.design.features.get_mut(i))
                .map(|feature| &mut feature.definition.operation)
            {
                options.extend(native_options);
            }
            continue;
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
        if let Some(feature) = feature_indices
            .get(&id)
            .and_then(|&i| ir.design.features.get_mut(i))
        {
            if let (Some(profile), Some(radius), Some(amount), Some(side)) =
                (typed_profile, radius_value, distance, projection)
            {
                let amount = Dimension::Literal(amount);
                let extent = match side {
                    1 => Span::one_side(Limit::Amount(amount)).turned(),
                    3 => Span::symmetric(amount, SymmetricMeasure::Total),
                    _ => Span::one_side(Limit::Amount(amount)),
                };
                feature.definition.operation = FeatureOperation::SheetMetal(Box::new(SheetMetal {
                    kind: SheetMetalKind::ContourFlange {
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
                            relief: None,
                        },
                        vertex_bends: Vec::new(),
                        rule: rule_named.then(|| ir.design.sheet_metal_rules[0].id.clone()),
                    },
                    allowance: None,
                    native_options,
                    source_settings: NativeOptions::new(),
                }));
            } else if let Some(kind) = option_key(FUNCTION) {
                feature.definition.operation = FeatureOperation::Native {
                    kind,
                    marker: None,
                    native_options,
                    source_settings: NativeOptions::new(),
                };
            }
        }
    }
}

#[cfg(test)]
mod tests;
