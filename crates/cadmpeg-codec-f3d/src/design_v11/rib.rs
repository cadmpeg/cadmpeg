// SPDX-License-Identifier: Apache-2.0
//! A `Rib` or `Web` wall in the v11 design layer (f3d.md §3.1).

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::expr::{Expression, Neutral, Node};
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::shared::Limit;
use cadmpeg_ir::design::ops::swept::{Rib, RibGrowth};
use cadmpeg_ir::design::options::{
    Boolean, BooleanOp, NativeOption, NativeOptions, Targets, Thickness,
};
use cadmpeg_ir::design::parameter::{DesignParameter, ParameterDefinition, ParameterValue};
use cadmpeg_ir::design::units::{Quantity, ValueKind};
use cadmpeg_ir::scalar::{Angle, Length, PositiveLength};

use super::body::{Source, MM_PER_CM};
use crate::loss::F3dLossCode;
use crate::records::feature::rib::DesignRibOperation;
use crate::records::topology::extrude_selection::DesignOperandRole;

const CURVES: &str = "the curves of the wall";
const BODY: &str = "the body that the wall joins";

/// The wall of a `Rib`, which grows in the sketch plane of its curves, or of a
/// `Web`, which grows normal to that plane.
pub(super) fn rib(
    stored: &DesignRibOperation,
    growth: RibGrowth,
    source: &mut Source<'_>,
) -> FeatureOperation {
    let profile = if stored
        .profile_groups
        .iter()
        .all(|group| grouped(source, group.value, DesignOperandRole::ROLE_0X21))
    {
        source.listed(
            stored.profile_groups.iter().map(|group| group.value),
            CURVES,
        )
    } else {
        source.unread(CURVES)
    };
    let value = owned(
        source,
        stored.thickness_owner.value,
        "Thickness",
        Quantity::LENGTH,
        positive,
    );
    if value.is_none() {
        source.unstated("the thickness");
    }
    let thickness = if stored.symmetric.value {
        value.map(Thickness::Symmetric)
    } else {
        source.unstated("the side of the wall");
        Some(Thickness::OneSide { value, side: None })
    };
    let extent = match stored.depth_owner {
        None => Some(Limit::Next),
        Some(owner) => {
            let depth = owned(source, owner.value, "Depth", Quantity::LENGTH, length);
            if depth.is_none() {
                source.unstated("the depth");
            }
            depth.map(Limit::Amount)
        }
    };
    let mut native_options = wall_finish(stored, source);
    wall_controls(stored, source, &mut native_options);
    let targets = if grouped(source, stored.body_group.value, DesignOperandRole::BODIES_A) {
        source.listed([stored.body_group.value], BODY)
    } else {
        source.unread(BODY)
    };
    FeatureOperation::Rib(Box::new(Rib {
        profile,
        thickness,
        growth: Some(growth),
        flipped: Some(Dimension::Literal(stored.flipped.value)),
        extent,
        draft: None,
        thickness_at: None,
        root_fillet: None,
        extend_profile: stored
            .extended
            .map(|extended| Dimension::Literal(extended.value)),
        boolean: Some(Boolean::Apply {
            op: BooleanOp::Join,
            targets: Some(Targets::Selected(targets)),
        }),
        native_options,
        source_settings: NativeOptions::new(),
    }))
}

/// Whether `record` is a group of the scope with `role`.
fn grouped(source: &Source<'_>, record: u32, role: DesignOperandRole) -> bool {
    source
        .read
        .groups(source.scope)
        .iter()
        .any(|group| group.record_index == record && group.role() == role)
}

/// The value of owner record `record`, unless a parameter of another role
/// holds it.
fn owned<T>(
    source: &mut Source<'_>,
    record: u32,
    role: &str,
    quantity: Quantity,
    literal: impl Fn(f64) -> Option<T>,
) -> Option<Dimension<T>> {
    if source
        .owner(record, &ValueKind::Quantity(quantity))
        .is_some_and(|parameter| !super::pattern::has_role(parameter, role))
    {
        return None;
    }
    source.scalar(record, quantity, literal)
}

/// The draft angle and the root fillet radius. A zero value is the wall finish
/// that `draft: None` and `root_fillet: None` state, so the native options keep
/// only its parameter. The native options keep every other value, and the
/// draft or the root fillet stays unstated.
fn wall_finish(stored: &DesignRibOperation, source: &mut Source<'_>) -> NativeOptions {
    let mut options = NativeOptions::new();
    let mut kept = Vec::new();
    let draft = stored.draft_owner.value;
    let mut draft_zero = false;
    match owned(source, draft, "DraftAngle", Quantity::ANGLE, Angle::new) {
        Some(angle) => {
            let zero = states_zero(source, draft, Quantity::ANGLE, &angle);
            draft_zero = zero;
            if !zero {
                kept.push(format!("the draft angle of owner record {draft}"));
            }
            if !zero || !matches!(angle, Dimension::Literal(_)) {
                options.insert(
                    cadmpeg_ir::codec_name!("f3d:draft_angle"),
                    NativeOption::Angle(angle),
                );
            }
        }
        None => source.unstated("the draft angle"),
    }
    let fillet = stored.fillet_owner.value;
    let mut fillet_zero = false;
    match owned(source, fillet, "FilletRadius", Quantity::LENGTH, length) {
        Some(radius) => {
            let zero = states_zero(source, fillet, Quantity::LENGTH, &radius);
            fillet_zero = zero;
            if !zero {
                kept.push(format!("the root fillet radius of owner record {fillet}"));
            }
            if !zero || !matches!(radius, Dimension::Literal(_)) {
                options.insert(
                    cadmpeg_ir::codec_name!("f3d:root_fillet_radius"),
                    NativeOption::Length(radius),
                );
            }
        }
        None => source.unstated("the root fillet radius"),
    }
    if !draft_zero {
        source.unstated("the draft");
    }
    if !fillet_zero {
        source.unstated("the root fillet");
    }
    if !kept.is_empty() {
        let verb = if kept.len() == 1 { "stays" } else { "stay" };
        source.assume(
            F3dLossCode::FeatureRibWallFinishNative,
            format_args!(
                "{} {verb} in the native options (DR-1250)",
                kept.join(" and ")
            ),
        );
    }
    options
}

/// The set wall-control bytes and the curve entries with flag `0`, whose effect
/// is not established. The native options keep each set byte, and the wall reads
/// as if the byte were `0` and the flag `1`.
fn wall_controls(
    stored: &DesignRibOperation,
    source: &mut Source<'_>,
    options: &mut NativeOptions,
) {
    let names = [
        ("0", cadmpeg_ir::codec_name!("f3d:wall_control_0")),
        ("2", cadmpeg_ir::codec_name!("f3d:wall_control_2")),
        ("4", cadmpeg_ir::codec_name!("f3d:wall_control_4")),
    ];
    let mut set = Vec::new();
    for ((byte, name), control) in names.into_iter().zip(&stored.wall_controls) {
        if control.value {
            set.push(byte);
            options.insert(name, NativeOption::Bool(Dimension::Literal(true)));
        }
    }
    if stored.curves.iter().any(|curve| !curve.flag.value) {
        source.assume(
            F3dLossCode::FeatureRibWallControlAssumed,
            "the wall is read as if every curve entry stored flag 1 (DR-1250)",
        );
    }
    if !set.is_empty() {
        source.assume(
            F3dLossCode::FeatureRibWallControlAssumed,
            format_args!(
                "the wall is read as if wall-control byte {} were 0 (DR-1250)",
                set.join(" and ")
            ),
        );
    }
}

/// Whether `stated`, the value of owner record `record`, is 0: the owner record
/// stores the evaluated value 0, and a parameter that states the value is the
/// literal 0.
fn states_zero<T>(
    source: &Source<'_>,
    record: u32,
    quantity: Quantity,
    stated: &Dimension<T>,
) -> bool {
    let cached = source
        .read
        .scalar_owner(source.scope, record)
        .is_some_and(|owner| owner.evaluated_value().get() == 0.0);
    cached
        && match stated {
            Dimension::Literal(_) => true,
            Dimension::Parameter(id) => source
                .owner(record, &ValueKind::Quantity(quantity))
                .is_some_and(|parameter| parameter.id == *id && literal_zero(parameter)),
            Dimension::Negated(_) => false,
        }
}

/// Whether `parameter` is defined as the literal 0 and caches 0.
fn literal_zero(parameter: &DesignParameter) -> bool {
    matches!(&parameter.value, Some(ParameterValue::Number(value)) if value.get() == 0.0)
        && matches!(
            &parameter.definition,
            ParameterDefinition::Expression(Expression::Neutral(Neutral(Node::Number { value, .. })))
                if value.get() == 0.0
        )
}

fn positive(cm: f64) -> Option<PositiveLength> {
    PositiveLength::new(cm * MM_PER_CM)
}

fn length(cm: f64) -> Option<Length> {
    Length::new(cm * MM_PER_CM)
}

#[cfg(test)]
mod tests;
