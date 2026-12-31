// SPDX-License-Identifier: Apache-2.0
//! An additive or subtractive helix as its properties store it.

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::scalar::UnitVector3;
use cadmpeg_ir::scalar::{Angle, FiniteReal, Length, NonNegativeLength, PositiveReal};

use super::operand::{
    allow_multi, Links, ReadBoolean, ReadLinePick, ReadMultiFace, ReadProfile, ReadSelection,
};
use super::{DesignReferenceGraph, PropertyRecord};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ReadHelixMode {
    PitchHeightAngle,
    PitchTurnsAngle,
    HeightTurnsAngle,
    HeightTurnsGrowth,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ReadHelicalSweep {
    pub(super) profile: ReadProfile,
    pub(super) axis_origin: FinitePoint3,
    pub(super) axis_direction: UnitVector3,
    pub(super) reference: Option<ReadSelection>,
    pub(super) mode: ReadHelixMode,
    pub(super) pitch: NonNegativeLength,
    pub(super) height: Length,
    pub(super) growth: Length,
    pub(super) turns: PositiveReal,
    pub(super) angle: Angle,
    pub(super) left_handed: bool,
    pub(super) reversed: bool,
    pub(super) tolerance: Option<PositiveReal>,
    pub(super) allow_multi: ReadMultiFace,
    pub(super) boolean: ReadBoolean,
}

pub(super) fn read(
    ctx: &DecodeContext<'_>,
    kind: &str,
    owner: &str,
    properties: &[&PropertyRecord],
    links: &Links<'_>,
    references: DesignReferenceGraph<'_>,
) -> Result<Option<ReadHelicalSweep>, CodecError> {
    let scalar = |name: &str| Ok::<_, CodecError>(super::scalar_named(properties, name));
    let flag = |name: &str| super::bool_selector(ctx, properties, name, false);
    let mode = match required!(super::enumeration_selector(properties, "Mode", 0)) {
        0 => ReadHelixMode::PitchHeightAngle,
        1 => ReadHelixMode::PitchTurnsAngle,
        2 => ReadHelixMode::HeightTurnsAngle,
        3 => ReadHelixMode::HeightTurnsGrowth,
        _ => return Ok(None),
    };
    let linked = crate::native::property(properties, "ReferenceAxis").filter(|property| {
        property
            .links()
            .iter()
            .any(|link| super::nonempty_link(link.as_ref()))
    });
    let (axis_origin, axis_direction, pick) = match super::vector_property(ctx, properties, "Base")?
        .zip(super::vector_property(ctx, properties, "Axis")?)
    {
        Some((origin, direction)) => {
            let origin = origin.as_point();
            let direction = required!(UnitVector3::normalized(direction.get()));
            let pick = match linked {
                Some(property) => {
                    let stored = (origin.get(), direction);
                    super::axis_line::stored_pick(ctx, property, references, stored)?
                }
                None => ReadLinePick::None,
            };
            (origin, direction, pick)
        }
        None => {
            let axis = required!(super::axis_reference(
                ctx,
                properties,
                "ReferenceAxis",
                references,
                super::axis_line::Edges::Lines
            )?);
            (
                required!(FinitePoint3::new(axis.origin)),
                axis.direction,
                axis.pick,
            )
        }
    };
    let profile = match links.profile(owner, properties) {
        ReadProfile::Unresolved(_) => return Ok(None),
        profile => profile,
    };
    let pitch = required!(NonNegativeLength::from_finite_assigned_real(required!(
        scalar("Pitch")?
    )));
    let height = Length::from_assigned_real(required!(scalar("Height")?));
    let growth = Length::from_assigned_real(required!(scalar("Growth")?));
    let turns = required!(PositiveReal::from_finite(required!(scalar("Turns")?)));
    let angle = required!(Angle::new(required!(scalar("Angle")?).get().to_radians()));
    let left_handed = required!(flag("LeftHanded")?);
    let reversed = required!(flag("Reversed")?);
    if height.get() == 0.0 && growth.get() == 0.0 {
        return Ok(None);
    }
    let tolerance = match crate::native::property(properties, "Tolerance") {
        Some(_) => Some(required!(PositiveReal::from_finite(required!(
            super::finite_float_selector(
                ctx,
                properties,
                "Tolerance",
                "App::PropertyFloatConstraint",
                FiniteReal::ZERO,
            )?
        )))),
        None => None,
    };
    let allow_multi = required!(allow_multi(ctx, kind, properties)?);
    let boolean = if kind.ends_with("SubtractiveHelix") && required!(flag("Outside")?) {
        ReadBoolean::Intersect
    } else {
        ReadBoolean::of(kind, links.starts())
    };
    let reference =
        linked.map(|property| super::axis_line::picked(links.selection(property), pick));
    Ok(Some(ReadHelicalSweep {
        profile,
        axis_origin,
        axis_direction,
        reference,
        mode,
        pitch,
        height,
        growth,
        turns,
        angle,
        left_handed,
        reversed,
        tolerance,
        allow_multi,
        boolean,
    }))
}
