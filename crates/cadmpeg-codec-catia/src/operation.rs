// SPDX-License-Identifier: Apache-2.0
//! The operation of a feature, as the decoder reads it.
//!
//! Each operand has a field of its role. The design feature is built from
//! this record. [`Record::arena`] is the copy the feature arena still
//! carries for the writers that read it.

use cadmpeg_ir::design::ids::ContainerId;
use cadmpeg_ir::features::FeatureId;

use crate::sketch::record::SketchRecord;

mod arena;

/// A feature the decoder admits from a design object.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Record {
    pub(crate) id: FeatureId,
    /// The design object.
    pub(crate) native_ref: String,
    /// The byte offset of the design object's first field: its place in the
    /// source.
    pub(crate) ordinal: u64,
    /// The class the admission read.
    pub(crate) class: String,
    pub(crate) operation: Operation,
    /// The nearest admitted feature on the design object's owner chain.
    pub(crate) owner: Option<FeatureId>,
    /// The earlier admitted features that the design object's payload
    /// relations select, in relation order.
    pub(crate) parents: Vec<FeatureId>,
}

/// One of the part's principal planes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PrincipalPlane {
    Xy,
    Yz,
    Zx,
}

/// What a solid swept feature does with the material it builds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Effect {
    Add,
    Remove,
}

/// The combination a Boolean feature's class names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BooleanKind {
    Add,
    Remove,
    Intersect,
    Assemble,
}

/// The body a Boolean absorbs.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ToolBody {
    pub(crate) object_record: String,
    /// The design identity of that body.
    pub(crate) container: ContainerId,
}

/// The curve a feature's class establishes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Curve {
    Line,
    Helix,
    Spiral,
    Intersection,
    Projection,
    Combined,
}

/// One feature's operation. A feature of a class whose payload the decoder
/// does not read holds the kind the class establishes and no operand.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Operation {
    /// The feature owns this sketch. The sketch's entities are stored and not read.
    Sketch(Box<SketchRecord>),
    /// A sketch record the decoder admits no sketch for.
    UnreadSketch,
    /// An origin plane, coincident with one principal plane.
    Origin {
        plane: PrincipalPlane,
    },
    Point,
    Plane,
    AxisSystem,
    Curve(Curve),
    Extrude {
        effect: Effect,
    },
    SurfaceExtrude,
    Revolve {
        effect: Effect,
    },
    Sweep {
        effect: Effect,
    },
    Stiffener,
    Loft,
    EdgeFillet,
    TritangentFillet,
    Chamfer,
    Shell,
    Draft,
    ThickSurface,
    OffsetSurface,
    Thickness,
    Hole,
    Thread,
    Pattern,
    Template,
    /// The target is the body that lists the feature. `tool` is the body it
    /// absorbs; `None` where that body is stored and not read.
    Boolean {
        kind: BooleanKind,
        tool: Option<ToolBody>,
    },
    /// A body cut by a surface. The target is the body that lists the feature.
    Split,
    SurfaceSplit,
    Trim,
    RemoveFace,
    Fill,
    Join,
    CloseSurface,
    SewSurface,
    Extract,
    Extrapolate,
    Transform,
    Wall,
    SheetMetal,
    /// A class with no known family. The file does not establish an operand.
    Native {
        class: String,
    },
    /// A member whose record is not read.
    Unread,
}

impl Operation {
    /// The feature leaves a stored operand unread.
    pub(crate) fn unread_operand(&self) -> bool {
        !matches!(
            self,
            Self::Origin { .. } | Self::Native { .. } | Self::Boolean { tool: Some(_), .. }
        )
    }

    /// The feature neither adds material to the body that lists it nor
    /// changes that body's material.
    pub(crate) fn leaves_solid(&self) -> bool {
        matches!(
            self,
            Self::Sketch(_)
                | Self::UnreadSketch
                | Self::Origin { .. }
                | Self::Point
                | Self::Plane
                | Self::AxisSystem
                | Self::Curve(_)
                | Self::SurfaceExtrude
                | Self::Loft
                | Self::OffsetSurface
                | Self::SurfaceSplit
                | Self::Trim
                | Self::Fill
                | Self::Join
                | Self::Extract
                | Self::Extrapolate
        )
    }
}
