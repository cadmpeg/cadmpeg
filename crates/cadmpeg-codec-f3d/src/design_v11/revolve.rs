// SPDX-License-Identifier: Apache-2.0
//! Revolutions in the v11 design layer (§6.3).

use cadmpeg_ir::design::construction::{
    AxisValue, Construction, ConstructionInput, InputReference, Relation, Subject,
};
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::shared::{Limit, Span};
use cadmpeg_ir::design::ops::swept::Revolve;
use cadmpeg_ir::design::options::{NativeOptions, SymmetricMeasure};
use cadmpeg_ir::design::selection::Picks;
use cadmpeg_ir::design::units::Quantity;
use cadmpeg_ir::scalar::{Angle, PositiveAngle};
use cadmpeg_ir::Exactness;

use super::body::{input, output, Source};
use super::extrude::{body_form, plane, profile, profile_place, targets};
use super::read::Read;
use crate::loss::F3dLossCode;
use crate::records::feature::path_features::{DesignRevolveConstruction, DesignRevolveTravel};
use crate::records::topology::extrude_selection::DesignOperandRole;

const TARGET: &str = "the target of the extent";

pub(super) fn revolve(
    stored: &DesignRevolveConstruction,
    source: &mut Source<'_>,
) -> FeatureOperation {
    let mut profile = profile(source);
    let axis = source.group(DesignOperandRole::ROLE_0X21);
    let mut line = input(
        source.members(axis, "the axis selection"),
        Some((Subject::Whole, Relation::Coincident)),
    );
    let axis = source
        .scope
        .swept_selection
        .as_ref()
        .and_then(|selected| selected.axis.clone());
    match &axis {
        None => source.unstated("the axis"),
        Some(value) => {
            line.reversed = opposes(&line, value, source.read).then_some(true);
            // The side of the profile directs the axis.
            if !stored.turns_full() {
                source.mark("value.axis.resolved.direction", Exactness::Derived);
                if line.reversed.is_some() {
                    source.mark("value.axis.inputs.0.reversed", Exactness::Derived);
                }
            }
        }
    }
    let mut native_options = NativeOptions::new();
    profile_place::state_revolve(&mut profile, &mut line, &mut native_options, source);
    let span = span(stored, source);
    let body = body_form(stored.solid);
    let targets = targets(stored.operation, source);
    FeatureOperation::Revolve(Box::new(Revolve {
        profile,
        loops: None,
        axis: Some(Construction::new(vec![line], axis)),
        span: Some(span),
        fit: None,
        output: output(stored.operation, body, targets),
        native_options,
        source_settings: NativeOptions::new(),
    }))
}

/// Whether `axis` points against the one line that `line` selects.
fn opposes(line: &ConstructionInput, axis: &AxisValue, read: &Read<'_>) -> bool {
    const EPS_AXIS_OPPOSED: f64 = 1e-9;
    let Some(InputReference::Picks(selection)) = &line.reference else {
        return false;
    };
    let Picks::Named(picks) = &selection.picks else {
        return false;
    };
    let [pick] = picks.as_slice() else {
        return false;
    };
    read.line_direction(pick)
        .is_some_and(|along| along.dot(*axis.direction.as_raw()) <= EPS_AXIS_OPPOSED - 1.0)
}

fn span(stored: &DesignRevolveConstruction, source: &mut Source<'_>) -> Span<Angle> {
    let angle = |angle: PositiveAngle, record, source: &Source<'_>| {
        source.owned(Angle::from(angle), angle.get(), Quantity::ANGLE, record)
    };
    let (start, end) = match (stored.travel, stored.second_side) {
        (DesignRevolveTravel::Angle(travel), None) => (
            Limit::AtOrigin,
            Limit::Amount(angle(travel, stored.angle_record_index, source)),
        ),
        (DesignRevolveTravel::Angle(travel), Some(second)) if second.symmetric => {
            return Span::Symmetric {
                amount: Some(angle(travel, stored.angle_record_index, source)),
                measure: Some(SymmetricMeasure::PerSide),
                limit: None,
            }
        }
        (DesignRevolveTravel::Angle(travel), Some(second)) => (
            Limit::Amount(angle(second.angle, second.angle_record_index, source)),
            Limit::Amount(angle(travel, stored.angle_record_index, source)),
        ),
        (DesignRevolveTravel::ToTargets(targets), _) => match targets.side_two {
            None => (Limit::AtOrigin, target(targets.side_one.value, source)),
            // The records state no side for either target.
            Some(_) => {
                source.unread.push(TARGET);
                (Limit::Unread, Limit::Unread)
            }
        },
    };
    Span::Between {
        start: Box::new(start),
        end: Box::new(end),
    }
}

fn target(record: u32, source: &mut Source<'_>) -> Limit<Angle> {
    let groups = source.read.groups(source.scope);
    let group = groups.iter().find(|group| group.record_index == record);
    if let Some(plane) = group.and_then(|group| plane(group, TARGET, source)) {
        let plane_scope = group
            .and_then(|group| group.members().first())
            .and_then(|member| source.read.named_work_plane(source.scope, member.value));
        if let Some(work_plane) = plane_scope {
            source.assume(
                F3dLossCode::FeatureRevolvePlaneWorkPlaneAssumed,
                format_args!(
                    "the target plane is read from work plane scope {}, the record after the identity of its selection (DR-400)",
                    work_plane.record_index
                ),
            );
        }
        return Limit::ToPlane(plane);
    }
    Limit::ToGeometry {
        target: source.members(group.copied(), TARGET),
        offset: None,
        extend: None,
        far: None,
    }
}

#[cfg(test)]
mod tests;
