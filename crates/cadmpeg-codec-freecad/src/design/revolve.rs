// SPDX-License-Identifier: Apache-2.0
//! A revolution or groove as its properties store it.
//!
//! [`ReadRevolve::arena`] is the feature-arena copy. The design statement
//! matches this record.

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::features::extents::AngularTermination;
use cadmpeg_ir::features::geometry::{FeatureDirection3, FinitePoint3};
use cadmpeg_ir::features::operation_settings::BooleanOp;
use cadmpeg_ir::features::profiles::PathRef;
use cadmpeg_ir::features::revolve::{
    PartialRevolveConstruction, RevolutionAxis, RevolutionFuseOrder, RevolveConstruction,
    RevolveExtent,
};
use cadmpeg_ir::features::selections::FaceSelection;
use cadmpeg_ir::features::sweeps::FaceMaker;
use cadmpeg_ir::features::{FeatureDefinition, FeatureOperation};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::scalar::PositiveAngle;
use cadmpeg_ir::units::UnitVector3;

use super::extrude::{ReadBoolean, ReadProfile};
use super::PropertyRecord;

macro_rules! required {
    ($value:expr) => {
        match $value {
            Some(value) => value,
            None => return Ok(None),
        }
    };
}

/// How far one side of the revolution travels.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum ReadAngular {
    Angle(PositiveAngle),
    ThroughAll,
    ToFirst,
    ToLast,
    /// The `UpToFace` property.
    ToFace(String),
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
    pub(super) origin: Point3,
    /// The axis direction after `Reversed`, where that property is stored.
    pub(super) direction: UnitVector3,
    /// The axis-link property, where one link names it.
    pub(super) reference: Option<String>,
    pub(super) extent: ReadRevolveExtent,
    pub(super) solid: bool,
    /// Face-maker class, where a part revolution states one.
    pub(super) face_maker: Option<String>,
    pub(super) fuse_order: Option<ReadFuseOrder>,
    pub(super) allow_multi: Option<bool>,
    pub(super) boolean: ReadBoolean,
}

impl ReadRevolve {
    /// The feature-arena copy.
    pub(super) fn arena(&self) -> FeatureDefinition {
        let axis = RevolutionAxis {
            origin: FinitePoint3::new(self.origin).unwrap_or(FinitePoint3::ZERO),
            direction: FeatureDirection3::from(self.direction),
            reference: self
                .reference
                .as_ref()
                .map(|id| PathRef::Native(id.clone())),
        };
        let extent = arena_extent(&self.extent);
        let face_maker = self
            .face_maker
            .as_ref()
            .and_then(|class| FaceMaker::new(class.clone()));
        let fuse_order = self.fuse_order.map(|order| match order {
            ReadFuseOrder::BaseFirst => RevolutionFuseOrder::BaseFirst,
            ReadFuseOrder::FeatureFirst => RevolutionFuseOrder::FeatureFirst,
        });
        let solid = Some(self.solid);
        let allow_multi_profile_faces = self.allow_multi;
        let construction = match &self.profile {
            Some(profile) => RevolveConstruction::Resolved {
                profile: super::extrude::as_planar(profile),
                axis,
                extent,
                solid,
                face_maker,
                fuse_order,
                allow_multi_profile_faces,
            },
            None => RevolveConstruction::Unresolved(PartialRevolveConstruction::Profile {
                axis: Some(axis),
                extent: Some(extent),
                solid,
                face_maker,
                fuse_order,
                allow_multi_profile_faces,
            }),
        };
        FeatureDefinition::Operation(FeatureOperation::Revolve {
            construction,
            op: match self.boolean {
                ReadBoolean::NewBody => BooleanOp::NewBody,
                ReadBoolean::Join => BooleanOp::Join,
                ReadBoolean::Cut => BooleanOp::Cut,
            },
        })
    }
}

/// Whether `definition` still carries the revolution. A cycle or a malformed
/// refine replaces it, and the design then has no revolution record.
pub(super) fn holds_revolve(definition: &FeatureDefinition) -> bool {
    matches!(
        definition,
        FeatureDefinition::Operation(FeatureOperation::Revolve { .. })
            | FeatureDefinition::PostProcess {
                operation: FeatureOperation::Revolve { .. },
                ..
            }
    )
}

pub(super) fn read(
    ctx: &DecodeContext<'_>,
    kind: &str,
    owner: &str,
    properties: &[&PropertyRecord],
    links: &super::extrude::Links<'_>,
) -> Result<Option<ReadRevolve>, CodecError> {
    let face_maker_class = if kind == "Part::Revolution" {
        match super::property(properties, "FaceMakerClass") {
            Some(property) => super::string_property_value(ctx, property)?,
            None => None,
        }
    } else {
        None
    };
    let profile =
        match super::extrude::read_link(owner, properties, links.sketch_ids, links.dependencies) {
            ReadProfile::Unresolved(_) => None,
            profile => Some(profile),
        };
    let origin = if super::property(properties, "Base").is_some() {
        required!(super::vector_property(ctx, properties, "Base")?)
            .as_point()
            .get()
    } else {
        FinitePoint3::ZERO.get()
    };
    let axis = required!(super::vector_property(ctx, properties, "Axis")?);
    let mut direction = required!(UnitVector3::normalized(*required!(FeatureDirection3::new(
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
                ReadRevolveExtent::OneSided(ReadAngular::ToFace(face.id.clone()))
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
    if !arena_extent(&extent).angles_within_turn() {
        return Ok(None);
    }
    if kind.starts_with("PartDesign::")
        && required!(super::bool_selector(ctx, properties, "Reversed", false)?)
    {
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
                Some(property.id.clone())
            } else {
                None
            }
        }
        (Some(_), Some(_)) => return Ok(None),
    };
    let face_maker =
        if kind == "Part::Revolution" && super::property(properties, "FaceMakerClass").is_some() {
            let class = required!(face_maker_class);
            let maker = required!(FaceMaker::new(class));
            Some(maker.as_str().to_owned())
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
    let allow_multi = if kind.starts_with("PartDesign::") {
        Some(required!(super::bool_selector(
            ctx,
            properties,
            "AllowMultiFace",
            false
        )?))
    } else {
        None
    };
    let boolean = super::recorded_boolean(kind, links.starts_body);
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

fn arena_extent(extent: &ReadRevolveExtent) -> RevolveExtent {
    let termination = |angular: &ReadAngular| match angular {
        ReadAngular::Angle(angle) => AngularTermination::Angle { angle: *angle },
        ReadAngular::ThroughAll => AngularTermination::ThroughAll {},
        ReadAngular::ToFirst => AngularTermination::ToFirst {},
        ReadAngular::ToLast => AngularTermination::ToLast {},
        ReadAngular::ToFace(property) => AngularTermination::ToFace {
            face: FaceSelection::Native(property.clone()),
            offset: None,
        },
    };
    match extent {
        ReadRevolveExtent::OneSided(angular) => RevolveExtent::OneSided {
            termination: termination(angular),
        },
        ReadRevolveExtent::TwoSided { first, second } => RevolveExtent::TwoSided {
            first: termination(first),
            second: termination(second),
        },
        ReadRevolveExtent::Symmetric(angular) => RevolveExtent::Symmetric {
            termination: termination(angular),
        },
    }
}
