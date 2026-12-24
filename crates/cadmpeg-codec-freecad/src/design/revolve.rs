// SPDX-License-Identifier: Apache-2.0
//! A revolution or groove as its properties store it.

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::scalar::PositiveAngle;
use cadmpeg_ir::units::UnitVector3;
use cadmpeg_ir::units::{FinitePoint3, NonzeroVector3};

use super::operand::{
    allow_multi, face_maker_class, Links, ReadBoolean, ReadMultiFace, ReadProfile, ReadSelection,
};
use super::{DesignReferenceGraph, PropertyRecord};

/// How far one side of the revolution travels.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum ReadAngular {
    Angle(PositiveAngle),
    ThroughAll,
    ToFirst,
    ToLast,
    /// The `UpToFace` selection.
    ToFace(ReadSelection),
}

/// The extent the angle properties state.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum ReadRevolveExtent {
    OneSided(ReadAngular),
    TwoSided {
        first: ReadAngular,
        second: ReadAngular,
    },
    Symmetric(ReadAngular),
}

/// Slack on a full turn, for angles a degree conversion rounds.
const FULL_TURN_TOLERANCE: f64 = 1.0e-12;

impl ReadRevolveExtent {
    /// Whether the angles of the extent together are at most a full turn.
    fn within_turn(&self) -> bool {
        let angle = |angular: &ReadAngular| match angular {
            ReadAngular::Angle(angle) => angle.get(),
            ReadAngular::ThroughAll
            | ReadAngular::ToFirst
            | ReadAngular::ToLast
            | ReadAngular::ToFace(_) => 0.0,
        };
        let total = match self {
            Self::OneSided(angular) | Self::Symmetric(angular) => angle(angular),
            Self::TwoSided { first, second } => angle(first) + angle(second),
        };
        total <= std::f64::consts::TAU + FULL_TURN_TOLERANCE
    }
}

/// Which body is the first fuse operand, where `FuseOrder` is stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ReadFuseOrder {
    BaseFirst,
    FeatureFirst,
}

/// One revolution or groove.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ReadRevolve {
    /// `None` when the profile link names nothing.
    pub(super) profile: Option<ReadProfile>,
    pub(super) origin: FinitePoint3,
    /// The axis direction after `Reversed`, where that property is stored.
    pub(super) direction: UnitVector3,
    /// The axis-link selection, where one link names it.
    pub(super) reference: Option<ReadSelection>,
    pub(super) extent: ReadRevolveExtent,
    pub(super) solid: bool,
    /// Face-maker class, where a part revolution states one.
    pub(super) face_maker: Option<String>,
    pub(super) fuse_order: Option<ReadFuseOrder>,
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
) -> Result<Option<ReadRevolve>, CodecError> {
    let stored_class = if kind == "Part::Revolution" {
        match super::property(properties, "FaceMakerClass") {
            Some(property) => super::string_property_value(ctx, property)?,
            None => None,
        }
    } else {
        None
    };
    let profile = match links.profile(owner, properties) {
        ReadProfile::Unresolved(_) => None,
        profile => Some(profile),
    };
    let origin = if super::property(properties, "Base").is_some() {
        required!(super::vector_property(ctx, properties, "Base")?).as_point()
    } else {
        FinitePoint3::ZERO
    };
    let axis = required!(super::vector_property(ctx, properties, "Axis")?);
    let mut direction = required!(UnitVector3::normalized(*required!(NonzeroVector3::new(
        axis.get()
    ))));
    let read_angle = |name: &str| -> Result<Option<PositiveAngle>, CodecError> {
        Ok(super::scalar_named(ctx, properties, name)?
            .filter(|angle| angle.get() > 0.0)
            .and_then(|angle| PositiveAngle::new(angle.get().to_radians())))
    };
    let mode = required!(super::enumeration_selector(ctx, properties, "Type", 0)?);
    let midplane = if kind.starts_with("PartDesign::") {
        let midplane = required!(super::bool_selector(ctx, properties, "Midplane", false)?);
        if mode != 0 && midplane {
            return Ok(None);
        }
        midplane
    } else {
        false
    };
    let extent = if kind == "Part::Revolution" {
        let angle = required!(read_angle("Angle")?);
        if required!(super::bool_selector(ctx, properties, "Symmetric", false)?) {
            ReadRevolveExtent::Symmetric(ReadAngular::Angle(angle))
        } else {
            ReadRevolveExtent::OneSided(ReadAngular::Angle(angle))
        }
    } else {
        match mode {
            0 => {
                let angle = required!(read_angle("Angle")?);
                if midplane {
                    ReadRevolveExtent::Symmetric(ReadAngular::Angle(angle))
                } else {
                    ReadRevolveExtent::OneSided(ReadAngular::Angle(angle))
                }
            }
            1 => ReadRevolveExtent::OneSided(if kind == "PartDesign::Groove" {
                ReadAngular::ThroughAll
            } else {
                ReadAngular::ToLast
            }),
            2 => ReadRevolveExtent::OneSided(ReadAngular::ToFirst),
            3 => {
                let face = required!(super::singular_operand(properties, "UpToFace"));
                ReadRevolveExtent::OneSided(ReadAngular::ToFace(links.selection(face)))
            }
            4 => {
                let first = required!(read_angle("Angle")?);
                let second = required!(read_angle("Angle2")?);
                ReadRevolveExtent::TwoSided {
                    first: ReadAngular::Angle(first),
                    second: ReadAngular::Angle(second),
                }
            }
            _ => return Ok(None),
        }
    };
    if !extent.within_turn() {
        return Ok(None);
    }
    let stored = (origin.get(), direction);
    let reversed = kind.starts_with("PartDesign::")
        && required!(super::bool_selector(ctx, properties, "Reversed", false)?);
    if reversed {
        direction = direction.reversed();
    }
    let axis_link = super::property(properties, "AxisLink");
    let reference_axis = super::property(properties, "ReferenceAxis");
    let reference = match (axis_link, reference_axis) {
        (None, None) => None,
        (Some(property), None) | (None, Some(property)) => {
            if property
                .links()
                .iter()
                .any(|link| super::nonempty_link(link.as_ref()))
            {
                if super::singular_reference_link(property).is_none() {
                    return Ok(None);
                }
                let mut pick = super::axis_line::stored_pick(ctx, property, references, stored)?;
                if reversed {
                    pick.reverse();
                }
                Some(super::axis_line::picked(links.selection(property), pick))
            } else {
                None
            }
        }
        (Some(_), Some(_)) => return Ok(None),
    };
    let face_maker =
        if kind == "Part::Revolution" && super::property(properties, "FaceMakerClass").is_some() {
            Some(required!(face_maker_class(stored_class)))
        } else {
            None
        };
    let fuse_order =
        if kind.starts_with("PartDesign::") && super::property(properties, "FuseOrder").is_some() {
            Some(
                match required!(super::integer_property(ctx, properties, "FuseOrder")?) {
                    0 => ReadFuseOrder::BaseFirst,
                    1 => ReadFuseOrder::FeatureFirst,
                    _ => return Ok(None),
                },
            )
        } else {
            None
        };
    let solid = if kind == "Part::Revolution" {
        required!(super::bool_selector(ctx, properties, "Solid", false)?)
    } else {
        true
    };
    let allow_multi = required!(allow_multi(ctx, kind, properties)?);
    let boolean = ReadBoolean::of(kind, links.starts());
    Ok(Some(ReadRevolve {
        profile,
        origin,
        direction,
        reference,
        extent,
        solid,
        face_maker,
        fuse_order,
        allow_multi,
        boolean,
    }))
}
