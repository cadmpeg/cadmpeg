// SPDX-License-Identifier: Apache-2.0
//! A revolution or groove as its properties store it.

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::scalar::PositiveAngle;
use cadmpeg_ir::scalar::UnitVector3;
use cadmpeg_ir::scalar::{FinitePoint3, NonzeroVector3};

use super::operand::{
    allow_multi, face_maker_class, Links, ReadBoolean, ReadExtent, ReadMultiFace, ReadProfile,
    ReadSelection, ReadTermination,
};
use super::{DesignReferenceGraph, PropertyRecord};

pub(super) type ReadAngular = ReadTermination<PositiveAngle>;

use crate::native::FULL_TURN_CAP_RAD;

fn within_turn(extent: &ReadExtent<ReadAngular>) -> bool {
    let angle = |angular: &ReadAngular| match angular {
        ReadTermination::Blind(angle) => angle.get(),
        ReadTermination::ThroughAll
        | ReadTermination::ToFirst
        | ReadTermination::ToLast
        | ReadTermination::ToFace { .. }
        | ReadTermination::ToShape { .. } => 0.0,
    };
    let total = match extent {
        ReadExtent::OneSided(angular) | ReadExtent::Symmetric(angular) => angle(angular),
        ReadExtent::TwoSided { first, second } => angle(first) + angle(second),
    };
    total <= std::f64::consts::TAU + FULL_TURN_CAP_RAD
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ReadFuseOrder {
    BaseFirst,
    FeatureFirst,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ReadRevolve {
    pub(super) profile: Option<ReadProfile>,
    pub(super) origin: FinitePoint3,
    pub(super) direction: UnitVector3,
    pub(super) reference: Option<ReadSelection>,
    pub(super) extent: ReadExtent<ReadAngular>,
    pub(super) solid: bool,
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
        match crate::native::property(properties, "FaceMakerClass") {
            Some(property) => super::string_property_value(property),
            None => None,
        }
    } else {
        None
    };
    let profile = match links.profile(owner, properties) {
        ReadProfile::Unresolved(_) => None,
        profile => Some(profile),
    };
    let origin = if crate::native::property(properties, "Base").is_some() {
        required!(super::vector_property(properties, "Base")).as_point()
    } else {
        FinitePoint3::ZERO
    };
    let axis = required!(super::vector_property(properties, "Axis"));
    let mut direction = required!(UnitVector3::normalized(*required!(NonzeroVector3::new(
        axis.get()
    ))));
    let read_angle = |name: &str| -> Result<Option<PositiveAngle>, CodecError> {
        Ok(super::scalar_named(properties, name)
            .filter(|angle| angle.get() > 0.0)
            .and_then(|angle| PositiveAngle::new(angle.get().to_radians())))
    };
    let mode = required!(super::enumeration_selector(properties, "Type", 0));
    let midplane = if kind.starts_with("PartDesign::") {
        let midplane = required!(super::bool_selector(properties, "Midplane", false));
        if mode == 4 && midplane {
            return Ok(None);
        }
        midplane
    } else {
        false
    };
    let extent = if kind == "Part::Revolution" {
        let angle = required!(read_angle("Angle")?);
        if required!(super::bool_selector(properties, "Symmetric", false)) {
            ReadExtent::Symmetric(ReadTermination::Blind(angle))
        } else {
            ReadExtent::OneSided(ReadTermination::Blind(angle))
        }
    } else {
        match mode {
            0 => {
                let angle = required!(read_angle("Angle")?);
                if midplane {
                    ReadExtent::Symmetric(ReadTermination::Blind(angle))
                } else {
                    ReadExtent::OneSided(ReadTermination::Blind(angle))
                }
            }
            1 => {
                let end = if kind == "PartDesign::Groove" {
                    ReadTermination::ThroughAll
                } else {
                    ReadTermination::ToLast
                };
                if midplane {
                    ReadExtent::Symmetric(end)
                } else {
                    ReadExtent::OneSided(end)
                }
            }
            2 => {
                if midplane {
                    ReadExtent::Symmetric(ReadTermination::ToFirst)
                } else {
                    ReadExtent::OneSided(ReadTermination::ToFirst)
                }
            }
            3 => {
                let face = required!(super::singular_operand(properties, "UpToFace"));
                let end = ReadTermination::ToFace {
                    selection: links.selection(face),
                    offset: None,
                };
                if midplane {
                    ReadExtent::Symmetric(end)
                } else {
                    ReadExtent::OneSided(end)
                }
            }
            4 => {
                let first = required!(read_angle("Angle")?);
                let second = required!(read_angle("Angle2")?);
                ReadExtent::TwoSided {
                    first: ReadTermination::Blind(first),
                    second: ReadTermination::Blind(second),
                }
            }
            _ => return Ok(None),
        }
    };
    if !within_turn(&extent) {
        return Ok(None);
    }
    let stored = (origin.get(), direction);
    let reversed = kind.starts_with("PartDesign::")
        && required!(super::bool_selector(properties, "Reversed", false));
    if reversed {
        direction = direction.reversed();
    }
    let axis_link = crate::native::property(properties, "AxisLink");
    let reference_axis = crate::native::property(properties, "ReferenceAxis");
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
    let face_maker = if kind == "Part::Revolution"
        && crate::native::property(properties, "FaceMakerClass").is_some()
    {
        Some(required!(face_maker_class(stored_class)))
    } else {
        None
    };
    let fuse_order = if kind.starts_with("PartDesign::")
        && crate::native::property(properties, "FuseOrder").is_some()
    {
        Some(
            match required!(super::integer_property(properties, "FuseOrder")) {
                0 => ReadFuseOrder::BaseFirst,
                1 => ReadFuseOrder::FeatureFirst,
                _ => return Ok(None),
            },
        )
    } else {
        None
    };
    let solid = if kind == "Part::Revolution" {
        required!(super::bool_selector(properties, "Solid", false))
    } else {
        true
    };
    let allow_multi = required!(allow_multi(kind, properties)?);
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
