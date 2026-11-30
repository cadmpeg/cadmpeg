// SPDX-License-Identifier: Apache-2.0
//! Mirrored, scaled, and offset shapes as their properties store them.
//!
//! `arena` is the feature-arena copy. The design statement matches the record.

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::features::direct_edit::{ScaleCenter, ScaleFactors};
use cadmpeg_ir::features::geometry::FinitePoint3;
use cadmpeg_ir::features::selections::{BodySelection, DistinctMembers, FaceSelection};
use cadmpeg_ir::features::FeatureOperation;
use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::scalar::{NonZeroLength, NonZeroReal};
use cadmpeg_ir::units::UnitVector3;

use super::dressup::{ReadOffsetJoin, ReadOffsetMode};
use super::operand::{Links, ReadSelection};
use super::PropertyRecord;

/// A `Part::Mirroring`.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ReadMirror {
    pub(super) source: ReadSelection,
    /// The bodies of the current model the source holds. Distinct, and empty
    /// where they are not read.
    pub(super) resolved: Vec<BodyId>,
    pub(super) origin: FinitePoint3,
    pub(super) normal: UnitVector3,
    /// The `MirrorPlane` property, where it links an object.
    pub(super) plane: Option<String>,
}

impl ReadMirror {
    /// The feature-arena copy.
    pub(super) fn arena(&self) -> FeatureOperation {
        let native = self.source.property.clone();
        let source = match DistinctMembers::try_from(self.resolved.clone()) {
            Ok(bodies) if !self.resolved.is_empty() => BodySelection::Resolved { bodies, native },
            _ => BodySelection::Native(native),
        };
        FeatureOperation::MirrorShape {
            source,
            plane_origin: self.origin,
            plane_normal: self.normal,
            plane_reference: self.plane.clone().map(FaceSelection::Native),
        }
    }
}

pub(super) fn read_mirror(
    ctx: &DecodeContext<'_>,
    properties: &[&PropertyRecord],
    links: &Links<'_>,
) -> Result<Option<ReadMirror>, CodecError> {
    let source = required!(super::property(properties, "Source"));
    if source.links().len() != 1 {
        return Ok(None);
    }
    let origin = required!(super::vector_property(ctx, properties, "Base")?);
    let normal = required!(super::vector_property(ctx, properties, "Normal")?
        .and_then(|normal| UnitVector3::normalized(normal.get())));
    let plane = super::property(properties, "MirrorPlane")
        .filter(|property| {
            property
                .links()
                .iter()
                .any(|link| super::nonempty_link(link.as_ref()))
        })
        .map(|property| property.id.clone());
    Ok(Some(ReadMirror {
        source: links.selection(source),
        resolved: Vec::new(),
        origin: origin.as_point(),
        normal,
        plane,
    }))
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum ReadFactors {
    Uniform(NonZeroReal),
    PerAxis([NonZeroReal; 3]),
}

/// A `Part::Scale`, about the model origin.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ReadScale {
    pub(super) base: ReadSelection,
    pub(super) factors: ReadFactors,
}

impl ReadScale {
    /// The feature-arena copy.
    pub(super) fn arena(&self) -> FeatureOperation {
        FeatureOperation::Scale {
            bodies: BodySelection::Native(self.base.property.clone()),
            center: Some(ScaleCenter::ModelOrigin),
            factors: match self.factors {
                ReadFactors::Uniform(factor) => ScaleFactors::Uniform { factor },
                ReadFactors::PerAxis(factors) => ScaleFactors::PerAxis { factors },
            },
        }
    }
}

pub(super) fn read_scale(
    ctx: &DecodeContext<'_>,
    properties: &[&PropertyRecord],
    links: &Links<'_>,
) -> Result<Option<ReadScale>, CodecError> {
    let base = required!(super::singular_operand(properties, "Base"));
    let factor = |name: &str| -> Result<_, CodecError> {
        Ok(super::scalar_named(ctx, properties, name)?.and_then(NonZeroReal::from_finite))
    };
    let uniform = required!(super::bool_selector(ctx, properties, "Uniform", true)?);
    let factors = if uniform {
        ReadFactors::Uniform(required!(factor("UniformScale")?))
    } else {
        ReadFactors::PerAxis([
            required!(factor("XScale")?),
            required!(factor("YScale")?),
            required!(factor("ZScale")?),
        ])
    };
    Ok(Some(ReadScale {
        base: links.selection(base),
        factors,
    }))
}

/// What an offset moves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ReadOffsetExtent {
    /// The faces of a shape.
    Spatial,
    /// The edges of a planar shape, in its plane.
    Planar,
}

/// A `Part::Offset` or a `Part::Offset2D`.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ReadOffset {
    pub(super) source: ReadSelection,
    pub(super) distance: NonZeroLength,
    pub(super) mode: Option<ReadOffsetMode>,
    pub(super) join: ReadOffsetJoin,
    pub(super) intersection: Option<bool>,
    pub(super) self_intersection: Option<bool>,
    /// The gap between the source and its offset is filled.
    pub(super) fill: Option<bool>,
    pub(super) extent: ReadOffsetExtent,
}

impl ReadOffset {
    /// The feature-arena copy.
    pub(super) fn arena(&self) -> FeatureOperation {
        let absent = match self.extent {
            ReadOffsetExtent::Spatial => ReadOffsetMode::Skin,
            ReadOffsetExtent::Planar => ReadOffsetMode::Pipe,
        };
        FeatureOperation::OffsetShape {
            source: BodySelection::Native(self.source.property.clone()),
            distance: self.distance,
            mode: self.mode.unwrap_or(absent).arena(),
            join: self.join.arena(),
            resolve_intersections: self.intersection.unwrap_or(false),
            allow_self_intersections: self.self_intersection.unwrap_or(false),
            fill: self.fill.unwrap_or(false),
            planar: self.extent == ReadOffsetExtent::Planar,
        }
    }
}

pub(super) fn read_offset(
    ctx: &DecodeContext<'_>,
    kind: &str,
    properties: &[&PropertyRecord],
    links: &Links<'_>,
) -> Result<Option<ReadOffset>, CodecError> {
    let source = required!(super::singular_operand(properties, "Source"));
    let distance =
        required!(super::scalar_named(ctx, properties, "Value")?
            .and_then(NonZeroLength::from_assigned_real));
    let mode = match super::property(properties, "Mode") {
        Some(_) => Some(required!(super::dressup::offset_mode(
            ctx, kind, properties
        )?)),
        None => None,
    };
    let join = required!(super::dressup::offset_join(ctx, kind, properties)?);
    let flag = |name: &str| super::bool_property(ctx, properties, name);
    Ok(Some(ReadOffset {
        source: links.selection(source),
        distance,
        mode,
        join,
        intersection: flag("Intersection")?,
        self_intersection: flag("SelfIntersection")?,
        fill: flag("Fill")?,
        extent: if kind == "Part::Offset2D" {
            ReadOffsetExtent::Planar
        } else {
            ReadOffsetExtent::Spatial
        },
    }))
}
