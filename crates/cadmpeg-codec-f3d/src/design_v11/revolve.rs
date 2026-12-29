// SPDX-License-Identifier: Apache-2.0
//! Revolutions in the v11 design layer (§6.3).

use cadmpeg_ir::design::construction::{
    AxisValue, Construction, ConstructionInput, InputReference,
};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::shared::{Limit, Span};
use cadmpeg_ir::design::ops::swept::Revolve;
use cadmpeg_ir::design::options::{NativeOption, NativeOptions, SymmetricMeasure};
use cadmpeg_ir::design::selection::{Members, NativeOwner, PickTarget, Picked, Picks};
use cadmpeg_ir::design::units::Quantity;
use cadmpeg_ir::scalar::{Angle, NonZeroAngle};
use cadmpeg_ir::Exactness;

use super::body::{output, Source};
use super::extrude::{
    body_form, charge_unconfirmed_work_plane, profile, profile_place, targets, travel_plane,
};
use super::read::Read;
use crate::loss::F3dLossCode;
use cadmpeg_f3d_native::records::feature::path_features::{
    DesignRevolveConstruction, DesignRevolveTravel,
};
use cadmpeg_f3d_native::records::feature::swept_selection::DesignAxisSense;
use cadmpeg_f3d_native::records::topology::extrude_selection::DesignOperandRole;

const TARGET: &str = "the target of the extent";
const BETWEEN_TARGETS: &str = "the span between the two targets of the extent";

pub(super) fn revolve(
    stored: &DesignRevolveConstruction,
    source: &mut Source<'_>,
) -> FeatureOperation {
    let mut profile = profile(source);
    let axis = source.group(DesignOperandRole::ROLE_0X21);
    let mut line = ConstructionInput::coincident(source.members(axis, "the axis selection"));
    let selected = source.scope.swept_selection.as_ref();
    let axis = selected.and_then(|selected| selected.axis.clone());
    let sense = selected.and_then(|selected| selected.axis_sense);
    let lost_line = selected.is_some_and(|selected| selected.axis_stored);
    let mut native_options = NativeOptions::new();
    match &axis {
        None => source.unstated("the axis"),
        Some(value) => {
            if lost_line {
                assume_line(&mut line, value, source);
            }
            line.reversed = opposes(&line, value, source.read).then_some(true);
            if !stored.turns_full() {
                let exactness = if sense.is_some() || lost_line {
                    Exactness::Inferred
                } else {
                    Exactness::Derived
                };
                if !lost_line {
                    source.mark("value.axis.resolved.direction", exactness);
                }
                if line.reversed.is_some() {
                    source.mark("value.axis.inputs.0.reversed", exactness);
                }
            }
            if lost_line && stored.turns_full() && line.reversed.is_some() {
                source.mark("value.axis.inputs.0.reversed", Exactness::Inferred);
            }
            if let Some(sense) = sense {
                assume_sense(sense, stored, source);
                let against = stored
                    .starts_against()
                    .filter(|_| sense != DesignAxisSense::NewBody);
                if let Some(against) = against {
                    native_options.insert(
                        cadmpeg_ir::codec_name!("f3d:turns_against_normal"),
                        NativeOption::Bool(Dimension::Literal(against)),
                    );
                }
            }
        }
    }
    profile_place::state_revolve(&mut profile, &mut line, &mut native_options, source);
    let span = span(stored, &mut native_options, source);
    let body = match body_form(stored.solid) {
        None => source.form(stored.operation),
        stated => stated,
    };
    let targets = targets(stored.operation, source);
    FeatureOperation::Revolve(Box::new(Revolve {
        axis: Some(Construction::new(vec![line], axis)),
        span: Some(span),
        native_options,
        ..Revolve::new(profile, output(stored.operation, body, targets))
    }))
}

/// Charge the axis that is the line that its selection stores. A native pick in a
/// Sketch then names the only line of the Sketch on that line.
fn assume_line(line: &mut ConstructionInput, axis: &AxisValue, source: &mut Source<'_>) {
    source.mark("value.axis.resolved", Exactness::Inferred);
    let named = match sole_pick(line).map(|pick| &pick.target) {
        Some(PickTarget::Native {
            within: Some(NativeOwner::Sketch(sketch)),
        }) => source.read.sole_line_on(sketch, axis),
        _ => None,
    };
    let cause = match sole_pick(line).map(|pick| &pick.target) {
        None | Some(PickTarget::Native { .. }) => "the axis selection identifies no line",
        Some(_) => {
            "the entity that the axis selection names does not state the line that the selection stores"
        }
    };
    let mut pick = "";
    if let (Some(entity), Some(InputReference::Picks(selection))) = (named, &mut line.reference) {
        if let Picks::Named(picks) = &selection.picks {
            let picks = picks.as_slice().iter().map(|pick| Picked {
                target: PickTarget::SketchEntity(entity.clone()),
                ..pick.clone()
            });
            if let Ok(members) = Members::new(picks.collect()) {
                selection.picks = Picks::Named(members);
                source.mark("value.axis.inputs.0.reference", Exactness::Inferred);
                pick = ", and its pick names the only line of the Sketch on that line";
            }
        }
    }
    source.assume(
        F3dLossCode::FeatureRevolveAxisStoredLineAssumed,
        format_args!("{cause}, so the axis is the line that the selection stores{pick} (DR-1041)"),
    );
}

fn sole_pick(line: &ConstructionInput) -> Option<&Picked> {
    let Some(InputReference::Picks(selection)) = &line.reference else {
        return None;
    };
    let Picks::Named(picks) = &selection.picks else {
        return None;
    };
    let [pick] = picks.as_slice() else {
        return None;
    };
    Some(pick)
}

fn assume_sense(
    sense: DesignAxisSense,
    stored: &DesignRevolveConstruction,
    source: &mut Source<'_>,
) {
    let basis = match sense {
        DesignAxisSense::NamedCurves => {
            "the side of the axis with most of the curves that the profile selection names"
        }
        DesignAxisSense::SketchCurves => {
            "the side of the axis with most of the curves of the profile sketch"
        }
        DesignAxisSense::SelectedLine => "the direction of the selected line",
        DesignAxisSense::NewBody => {
            source.mark("value.axis.resolved", Exactness::Inferred);
            source.assume(
                F3dLossCode::FeatureRevolveAxisTransitionAssumed,
                "the axis selection resolves to no line, so the axis is the one about which each face of the new body turns (DR-4294)",
            );
            return;
        }
    };
    let start = stored.starts_against().map(|against| {
        let toward = if against { "against" } else { "toward" };
        let (turn, body) = match (stored.travel, stored.second_side) {
            (DesignRevolveTravel::Angle(travel), Some(second))
                if second.symmetric || second.angle == NonZeroAngle::from(travel) =>
            {
                (
                    "side one of the turn",
                    "; both directions sweep the same body",
                )
            }
            (_, Some(_)) => ("side one of the turn", ""),
            (_, None) => ("the turn", ""),
        };
        format!(", and {turn} starts {toward} the normal of the profile plane{body}")
    });
    let start = start.unwrap_or_default();
    source.assume(
        F3dLossCode::FeatureRevolveAxisSenseAssumed,
        format_args!(
            "the direction of the axis is open, because the profile shows no side of the axis; it follows {basis}{start}"
        ),
    );
}

fn opposes(line: &ConstructionInput, axis: &AxisValue, read: &Read<'_>) -> bool {
    const EPS_AXIS_OPPOSED: f64 = 1e-9;
    let Some(pick) = sole_pick(line) else {
        return false;
    };
    let along = read
        .line_direction(pick)
        .or_else(|| read.datum_direction(pick));
    along.is_some_and(|along| {
        crate::design::face_resolve::parallel_vectors(
            along,
            *axis.direction.as_raw(),
            EPS_AXIS_OPPOSED,
        ) == Some(cadmpeg_ir::topology::Sense::Reversed)
    })
}

fn span(
    stored: &DesignRevolveConstruction,
    native_options: &mut NativeOptions,
    source: &mut Source<'_>,
) -> Span<Angle> {
    let angle = |angle: Angle, record, source: &Source<'_>| {
        source.owned(angle, angle.get(), Quantity::ANGLE, record)
    };
    let (start, end) = match (stored.travel, stored.second_side) {
        (DesignRevolveTravel::Angle(travel), None) => (
            Limit::AtOrigin,
            Limit::Amount(angle(travel.into(), stored.angle_record_index, source)),
        ),
        (DesignRevolveTravel::Angle(travel), Some(second)) if second.symmetric => {
            return Span::symmetric(
                angle(travel.into(), stored.angle_record_index, source),
                SymmetricMeasure::PerSide,
            )
        }
        (DesignRevolveTravel::Angle(travel), Some(second)) => (
            Limit::Amount(angle(
                second.angle.into(),
                second.angle_record_index,
                source,
            )),
            Limit::Amount(angle(travel.into(), stored.angle_record_index, source)),
        ),
        (DesignRevolveTravel::ToTargets(targets), _) => match targets.side_two {
            None => (Limit::AtOrigin, target(targets.side_one.value, source)),
            // The span starts away from the profile, and a pair of limits
            // starts at it (DR-206).
            Some(side_two) => {
                source.unread.push(BETWEEN_TARGETS);
                for (key, record) in [
                    (
                        cadmpeg_ir::codec_name!("f3d:side_one_target"),
                        targets.side_one.value,
                    ),
                    (
                        cadmpeg_ir::codec_name!("f3d:side_two_target"),
                        side_two.value,
                    ),
                ] {
                    let group = source.read.group_at(source.scope, record);
                    if let Some(group) = group {
                        charge_unconfirmed_work_plane(group, TARGET, source);
                    }
                    let selection = source.members(group, TARGET);
                    native_options.insert(key, NativeOption::Selection(selection));
                }
                (Limit::Unread, Limit::Unread)
            }
        },
    };
    Span::between(start, end)
}

fn target(record: u32, source: &mut Source<'_>) -> Limit<Angle> {
    let group = source.read.group_at(source.scope, record);
    if let Some(plane) = group.and_then(|group| travel_plane(group, TARGET, source)) {
        return Limit::ToPlane(plane);
    }
    Limit::ToGeometry {
        target: source.members(group, TARGET),
        offset: None,
        extend: None,
        far: None,
    }
}

#[cfg(test)]
mod tests;
