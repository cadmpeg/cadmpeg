// SPDX-License-Identifier: Apache-2.0
//! Mirrored, scaled, and offset shapes as their properties store them.

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::scalar::{NonZeroLength, NonZeroReal};
use cadmpeg_ir::units::FinitePoint3;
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
    /// The `MirrorPlane` selection, where it links an object.
    pub(super) plane: Option<ReadSelection>,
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
        .map(|property| links.selection(property));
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
