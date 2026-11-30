// SPDX-License-Identifier: Apache-2.0
//! An additive or subtractive helix as its properties store it.
//!
//! [`ReadHelicalSweep::arena`] is the feature-arena copy. The design statement
//! matches this record.

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::features::geometry::FinitePoint3;
use cadmpeg_ir::features::sweeps::{HelicalSweepConstruction, HelicalSweepLaw, HelicalSweepTravel};
use cadmpeg_ir::features::FeatureOperation;
use cadmpeg_ir::scalar::{Angle, FiniteReal, Length, NonNegativeLength, PositiveReal};
use cadmpeg_ir::units::UnitVector3;

use super::operand::{allow_multi, Links, ReadBoolean, ReadMultiFace, ReadProfile};
use super::{DesignReferenceGraph, PropertyRecord};

const DEFAULT_TOLERANCE: f64 = 0.1;

/// The values `Mode` drives; the others follow from them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ReadHelixMode {
    PitchHeightAngle,
    PitchTurnsAngle,
    HeightTurnsAngle,
    HeightTurnsGrowth,
}

/// One additive or subtractive helix.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ReadHelicalSweep {
    /// Never `Unresolved`.
    pub(super) profile: ReadProfile,
    pub(super) axis_origin: FinitePoint3,
    /// The axis direction before `Reversed`.
    pub(super) axis_direction: UnitVector3,
    /// The `ReferenceAxis` property, where it links an object.
    pub(super) reference: Option<String>,
    pub(super) mode: ReadHelixMode,
    pub(super) pitch: NonNegativeLength,
    /// `Height` and `Growth` are not both zero.
    pub(super) height: Length,
    pub(super) growth: Length,
    pub(super) turns: PositiveReal,
    pub(super) angle: Angle,
    pub(super) left_handed: bool,
    pub(super) reversed: bool,
    /// `None` where `Tolerance` is not stored.
    pub(super) tolerance: Option<PositiveReal>,
    pub(super) allow_multi: ReadMultiFace,
    pub(super) boolean: ReadBoolean,
}

impl ReadHelicalSweep {
    /// The feature-arena copy. `None` where the arena refuses the travel.
    pub(super) fn arena(&self) -> Option<FeatureOperation> {
        Some(FeatureOperation::HelicalSweep {
            construction: HelicalSweepConstruction {
                profile: self.profile.planar(),
                axis_origin: self.axis_origin,
                axis_direction: self.axis_direction,
                law: match self.mode {
                    ReadHelixMode::PitchHeightAngle => HelicalSweepLaw::PitchHeightAngle,
                    ReadHelixMode::PitchTurnsAngle => HelicalSweepLaw::PitchTurnsAngle,
                    ReadHelixMode::HeightTurnsAngle => HelicalSweepLaw::HeightTurnsAngle,
                    ReadHelixMode::HeightTurnsGrowth => HelicalSweepLaw::HeightTurnsGrowth,
                },
                pitch: self.pitch,
                travel: HelicalSweepTravel::new(self.height, self.growth)?,
                turns: self.turns,
                cone_angle: self.angle,
                left_handed: self.left_handed,
                reversed: self.reversed,
                tolerance: Some(match self.tolerance {
                    Some(tolerance) => tolerance,
                    None => PositiveReal::new(DEFAULT_TOLERANCE)?,
                }),
                allow_multi_profile_faces: self.allow_multi.arena(),
            },
            op: self.boolean.arena(),
        })
    }
}

pub(super) fn read(
    ctx: &DecodeContext<'_>,
    kind: &str,
    owner: &str,
    properties: &[&PropertyRecord],
    links: &Links<'_>,
    references: DesignReferenceGraph<'_>,
) -> Result<Option<ReadHelicalSweep>, CodecError> {
    let scalar = |name: &str| super::scalar_named(ctx, properties, name);
    let flag = |name: &str| super::bool_selector(ctx, properties, name, false);
    let mode = match required!(super::enumeration_selector(ctx, properties, "Mode", 0)?) {
        0 => ReadHelixMode::PitchHeightAngle,
        1 => ReadHelixMode::PitchTurnsAngle,
        2 => ReadHelixMode::HeightTurnsAngle,
        3 => ReadHelixMode::HeightTurnsGrowth,
        _ => return Ok(None),
    };
    let (axis_origin, axis_direction) = match super::vector_property(ctx, properties, "Base")?
        .zip(super::vector_property(ctx, properties, "Axis")?)
    {
        Some((origin, direction)) => (
            origin.as_point(),
            required!(UnitVector3::normalized(direction.get())),
        ),
        None => {
            let (origin, direction) = required!(super::axis_reference(
                ctx,
                properties,
                "ReferenceAxis",
                references.objects,
                references.properties_by_owner
            )?);
            (required!(FinitePoint3::new(origin)), direction)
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
    // A helix with no rise and no growth is no curve.
    if height.get() == 0.0 && growth.get() == 0.0 {
        return Ok(None);
    }
    let tolerance = match super::property(properties, "Tolerance") {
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
    let reference = super::property(properties, "ReferenceAxis")
        .filter(|property| {
            property
                .links()
                .iter()
                .any(|link| super::nonempty_link(link.as_ref()))
        })
        .map(|property| property.id.clone());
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
