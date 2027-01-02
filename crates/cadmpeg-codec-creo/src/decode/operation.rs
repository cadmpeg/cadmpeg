// SPDX-License-Identifier: Apache-2.0
//! The operation of a feature, as the decoder reads it from the rows.
//!
//! Each operand has a field of its own. A producer states an operation in the
//! unit of the file; [`Operation::read`] states its lengths in millimetres.

use std::collections::BTreeSet;

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::construction::{FrameValue, PlaneValue};
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
use cadmpeg_ir::ids::{EdgeId, FaceId};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::UnitVector3;
use cadmpeg_ir::scalar::{
    Angle, InteriorAngle, Length, NonZeroLength, PositiveAngle, PositiveLength, PositiveReal,
};
use cadmpeg_ir::scalar::{FinitePoint3, NonzeroVector3};
use cadmpeg_ir::units::Tolerances;

use super::build::units::scale_checked;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Profile {
    Sketch(SketchId),
    Native(String),
    Unread,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum FillBoundary {
    Sketch(SketchId),
    Unread,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Operand<I> {
    Current {
        entities: Vec<I>,
        native: String,
    },
    Generated {
        entities: Vec<(FeatureId, u32)>,
        native: NonBlankString,
    },
    /// Stored or inferred input entities, each with the feature that made it.
    Input {
        entities: Vec<(FeatureId, u32)>,
    },
    Partial {
        ids: Vec<u32>,
        native: NonBlankString,
    },
    Native(String),
    Unread,
}

pub(super) type Faces = Operand<FaceId>;
pub(super) type Edges = Operand<EdgeId>;

impl<I> Operand<I> {
    pub(super) fn generated(entities: Vec<(FeatureId, u32)>, native: String) -> Self {
        let distinct = entities.iter().collect::<BTreeSet<_>>().len() == entities.len();
        match NonBlankString::new(native.clone()) {
            Some(native) if distinct && !entities.is_empty() => {
                Self::Generated { entities, native }
            }
            _ => Self::Native(native),
        }
    }

    pub(super) fn is_native(&self) -> bool {
        matches!(self, Self::Partial { .. } | Self::Native(_))
    }

    pub(super) fn producers(&self) -> impl Iterator<Item = &FeatureId> {
        match self {
            Self::Generated { entities, .. } => entities.as_slice(),
            Self::Current { .. }
            | Self::Input { .. }
            | Self::Partial { .. }
            | Self::Native(_)
            | Self::Unread => &[],
        }
        .iter()
        .map(|(feature, _)| feature)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Effect {
    NewBody,
    Join,
    Cut,
    Unread,
}

impl Effect {
    pub(super) const fn is_inferred(self) -> bool {
        matches!(self, Self::NewBody | Self::Join)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum ExtrudeExtent {
    ThroughAll,
    OneSided(NonZeroLength),
    Symmetric(NonZeroLength),
    TwoSided {
        first: NonZeroLength,
        second: NonZeroLength,
    },
}

pub(super) type SweepTravel = (Option<ExtrudeExtent>, [f64; 3]);

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Travel {
    Vector(NonzeroVector3),
    Indefinite,
    Unread,
}

impl Travel {
    pub(super) fn new(direction: [f64; 3]) -> Self {
        NonzeroVector3::new(Vector3::from(direction)).map_or(Self::Indefinite, Self::Vector)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Extrude {
    pub(super) profile: Profile,
    pub(super) travel: Travel,
    pub(super) extent: Option<ExtrudeExtent>,
    pub(super) measured_from_section: bool,
    pub(super) effect: Effect,
    pub(super) solid: Option<cadmpeg_ir::design::options::BodyForm>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct RevolutionAxis {
    pub(super) origin: FinitePoint3,
    pub(super) direction: NonzeroVector3,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum RevolveAngle {
    OneSided(PositiveAngle),
    Symmetric(PositiveAngle),
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Revolve {
    pub(super) profile: Profile,
    pub(super) axis: Option<RevolutionAxis>,
    pub(super) angle: Option<RevolveAngle>,
    pub(super) effect: Effect,
    pub(super) solid: Option<cadmpeg_ir::design::options::BodyForm>,
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct SweepPath {
    pub(super) sketch: SketchId,
    /// The curves in the order of the path, or `None` where their order is
    /// unread and the path is the sketch.
    pub(super) curves: Option<Vec<SketchEntityId>>,
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Sweep {
    pub(super) profile: Profile,
    pub(super) path: Option<SweepPath>,
    pub(super) effect: Effect,
    pub(super) solid: Option<cadmpeg_ir::design::options::BodyForm>,
    /// Whether only the feature form states the sweep, without its recipe.
    pub(super) form_only: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum HoleForm {
    Simple,
    Drilled {
        point_angle: InteriorAngle,
    },
    Counterbore {
        diameter: Option<PositiveLength>,
        depth: Option<PositiveLength>,
    },
    Unread,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum HolePlacement {
    Directed {
        position: FinitePoint3,
        direction: NonzeroVector3,
    },
    Axis {
        origin: FinitePoint3,
        axis: NonzeroVector3,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Hole {
    pub(super) entry: Option<Faces>,
    pub(super) placements: Vec<HolePlacement>,
    pub(super) direction_from_axis: bool,
    pub(super) form: HoleForm,
    pub(super) diameter: Option<PositiveLength>,
    pub(super) depth: Option<NonZeroLength>,
    pub(super) flat_bottom: bool,
    pub(super) extent: HoleExtent,
}

/// What a hole states about its depth.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum HoleExtent {
    /// A stored dimension gives the depth, or no depth is known.
    Stored,
    /// The depth is measured on the generated geometry.
    Measured,
    /// The depth is the assumed length row of the section of the hole.
    SectionLength,
    /// The hole goes through all; a measured depth is context only.
    ThroughAll,
}

impl Hole {
    pub(super) fn depth_loss(&self) -> Option<crate::loss::CreoLossCode> {
        self.depth?;
        match self.extent {
            HoleExtent::Stored | HoleExtent::ThroughAll => None,
            HoleExtent::Measured => Some(crate::loss::CreoLossCode::FeatureHoleDepthComputed),
            HoleExtent::SectionLength => Some(crate::loss::CreoLossCode::FeatureHoleLengthInferred),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Round {
    pub(super) edges: Edges,
    pub(super) radius: Option<PositiveLength>,
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Chamfer {
    pub(super) edges: Edges,
    pub(super) size: Option<ChamferSize>,
    /// The faces that carry the first value of a two-value size.
    pub(super) reference: Faces,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum ChamferSize {
    Distance(PositiveLength),
    Distances(PositiveLength, PositiveLength),
    DistanceAngle(PositiveLength, InteriorAngle),
}

impl Chamfer {
    pub(super) fn is_incomplete(&self) -> bool {
        self.edges == Operand::Unread
            || self.edges.is_native()
            || match self.size {
                None => true,
                Some(ChamferSize::Distance(_)) => false,
                Some(ChamferSize::Distances(..) | ChamferSize::DistanceAngle(..)) => {
                    self.reference == Operand::Unread
                }
            }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ThickenSide {
    Forward,
    Reverse,
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Thicken {
    pub(super) faces: Faces,
    pub(super) offset: Option<(PositiveLength, ThickenSide)>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct PlaneFrame {
    pub(super) origin: FinitePoint3,
    pub(super) normal: NonzeroVector3,
    pub(super) u_axis: NonzeroVector3,
}

impl PlaneFrame {
    pub(super) fn new(origin: Point3, normal: Vector3, u_axis: Vector3) -> Option<Self> {
        let frame = Self {
            origin: FinitePoint3::new(origin)?,
            normal: NonzeroVector3::new(normal)?,
            u_axis: NonzeroVector3::new(u_axis)?,
        };
        frame
            .value()?
            .is_orthonormal(&Tolerances::default())
            .then_some(frame)
    }

    pub(super) fn value(&self) -> Option<PlaneValue> {
        Some(PlaneValue {
            origin: self.origin,
            normal: UnitVector3::normalized_nonzero(self.normal.into())?,
            x_axis: UnitVector3::normalized_nonzero(self.u_axis.into())?,
        })
    }
}

/// A feature that is the mirror image of an earlier feature.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct MirrorCopy {
    pub(super) source: FeatureId,
    /// The datum plane feature that the record names as the mirror plane.
    pub(super) plane_feature: Option<FeatureId>,
    pub(super) plane: Option<PlaneFrame>,
    /// The profile that the copy has of its own.
    pub(super) profile: Profile,
}

/// The right-handed orthonormal frame of a coordinate system.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct CoordinateFrame {
    pub(super) origin: FinitePoint3,
    pub(super) x_axis: UnitVector3,
    pub(super) y_axis: UnitVector3,
    pub(super) z_axis: UnitVector3,
}

impl CoordinateFrame {
    /// A frame whose three directions are unit, and perpendicular and
    /// right-handed within the tolerances the design layer checks.
    pub(super) fn new(
        origin: Point3,
        x_axis: Vector3,
        y_axis: Vector3,
        z_axis: Vector3,
    ) -> Option<Self> {
        let frame = Self {
            origin: FinitePoint3::new(origin)?,
            x_axis: UnitVector3::new(x_axis)?,
            y_axis: UnitVector3::new(y_axis)?,
            z_axis: UnitVector3::new(z_axis)?,
        };
        frame
            .value()
            .is_orthonormal(&Tolerances::default())
            .then_some(frame)
    }

    pub(super) fn value(&self) -> FrameValue {
        FrameValue {
            origin: self.origin,
            x_axis: self.x_axis,
            y_axis: self.y_axis,
            z_axis: self.z_axis,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Helix {
    pub(super) axis: HelixAxis,
    pub(super) revolutions: PositiveReal,
    pub(super) start_angle: Angle,
    pub(super) clockwise: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub(super) enum HelixAxis {
    Placed {
        origin: FinitePoint3,
        direction: NonzeroVector3,
        reference: NonzeroVector3,
        radius: PositiveLength,
        pitch: NonZeroLength,
    },
    Native {
        radius: PositiveLength,
        rise: Length,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum TreeNode {
    Annotations,
    CrossSections,
    SolidBodies,
    SurfaceBodies,
}

#[derive(Debug, Clone, PartialEq)]
pub(super) enum Operation {
    Sketch(Option<SketchId>),
    DatumPlane(Option<PlaneFrame>),
    CoordinateSystem(Option<CoordinateFrame>),
    StoredGeometry,
    Extrude(Extrude),
    Revolve(Revolve),
    Sweep(Sweep),
    Hole(Hole),
    Round(Round),
    Chamfer(Chamfer),
    Draft {
        neutral: Faces,
    },
    Thicken(Thicken),
    Shell {
        removed: Faces,
        removed_from_reference: bool,
        thickness: Option<PositiveLength>,
        side: Option<cadmpeg_ir::design::options::WallSide>,
    },
    Merge {
        faces: Faces,
    },
    Fill(FillBoundary),
    Wall {
        profile: Profile,
        thickness: Option<NonZeroLength>,
    },
    Flange {
        angle: Option<Angle>,
    },
    BoundaryBlend,
    Intersect,
    Mirror,
    MirrorCopy(MirrorCopy),
    TreeNode(TreeNode),
    ClassStep(super::feature_history::class_steps::ClassStep),
    Helix(Helix),
    CurveEquation {
        frame: Option<CoordinateFrame>,
    },
    Native {
        kind: String,
    },
}

impl Operation {
    pub(super) fn read(
        mut stored: Self,
        length_scale_mm: Option<PositiveReal>,
    ) -> (Self, Vec<&'static str>) {
        let mut dropped = Vec::new();
        let Some(scale) = length_scale_mm else {
            return (stored, dropped);
        };
        match &mut stored {
            Self::DatumPlane(frame) => {
                if let Some(placed) = frame {
                    if scale_checked(&mut placed.origin, scale).is_err() {
                        *frame = None;
                        dropped.push("datum plane origin");
                    }
                }
            }
            Self::MirrorCopy(MirrorCopy { plane, .. }) => {
                if let Some(placed) = plane {
                    if scale_checked(&mut placed.origin, scale).is_err() {
                        *plane = None;
                        dropped.push("mirror plane origin");
                    }
                }
            }
            Self::CoordinateSystem(frame) | Self::CurveEquation { frame } => {
                if let Some(placed) = frame {
                    if scale_checked(&mut placed.origin, scale).is_err() {
                        *frame = None;
                        dropped.push("frame origin");
                    }
                }
            }
            Self::Extrude(extrude) => {
                let overflowed = match &mut extrude.extent {
                    Some(ExtrudeExtent::OneSided(length) | ExtrudeExtent::Symmetric(length)) => {
                        scale_checked(length, scale).is_err()
                    }
                    Some(ExtrudeExtent::TwoSided { first, second }) => {
                        scale_checked(first, scale).is_err()
                            || scale_checked(second, scale).is_err()
                    }
                    Some(ExtrudeExtent::ThroughAll) | None => false,
                };
                if overflowed {
                    extrude.extent = None;
                    dropped.push("extrude extent");
                }
            }
            Self::Wall { thickness, .. } => {
                if let Some(length) = thickness {
                    if scale_checked(length, scale).is_err() {
                        *thickness = None;
                        dropped.push("wall thickness");
                    }
                }
            }
            Self::Revolve(revolve) => {
                if let Some(axis) = &mut revolve.axis {
                    if scale_checked(&mut axis.origin, scale).is_err() {
                        revolve.axis = None;
                        dropped.push("revolve axis origin");
                    }
                }
            }
            Self::Hole(hole) => {
                hole.placements.retain_mut(|placement| {
                    let ok = match placement {
                        HolePlacement::Directed { position, .. } => {
                            scale_checked(position, scale).is_ok()
                        }
                        HolePlacement::Axis { origin, .. } => scale_checked(origin, scale).is_ok(),
                    };
                    if !ok {
                        dropped.push("hole placement");
                    }
                    ok
                });
                if let HoleForm::Counterbore { diameter, depth } = &mut hole.form {
                    if let Some(length) = diameter {
                        if scale_checked(length, scale).is_err() {
                            *diameter = None;
                            dropped.push("counterbore diameter");
                        }
                    }
                    if let Some(length) = depth {
                        if scale_checked(length, scale).is_err() {
                            *depth = None;
                            dropped.push("counterbore depth");
                        }
                    }
                }
                if let Some(diameter) = &mut hole.diameter {
                    if scale_checked(diameter, scale).is_err() {
                        hole.diameter = None;
                        dropped.push("hole diameter");
                    }
                }
                if let Some(depth) = &mut hole.depth {
                    if scale_checked(depth, scale).is_err() {
                        hole.depth = None;
                        dropped.push("hole depth");
                    }
                }
            }
            Self::Round(Round { radius, .. }) => {
                if let Some(length) = radius {
                    if scale_checked(length, scale).is_err() {
                        *radius = None;
                        dropped.push("round radius");
                    }
                }
            }
            Self::Chamfer(Chamfer { size, .. }) => {
                let overflowed = match size {
                    Some(ChamferSize::Distance(length) | ChamferSize::DistanceAngle(length, _)) => {
                        scale_checked(length, scale).is_err()
                    }
                    Some(ChamferSize::Distances(first, second)) => {
                        scale_checked(first, scale).is_err()
                            || scale_checked(second, scale).is_err()
                    }
                    None => false,
                };
                if overflowed {
                    *size = None;
                    dropped.push("chamfer distance");
                }
            }
            Self::Shell { thickness, .. } => {
                if let Some(length) = thickness {
                    if scale_checked(length, scale).is_err() {
                        *thickness = None;
                        dropped.push("shell thickness");
                    }
                }
            }
            Self::Thicken(Thicken { offset, .. }) => {
                if let Some((length, _)) = offset {
                    if scale_checked(length, scale).is_err() {
                        *offset = None;
                        dropped.push("thicken offset");
                    }
                }
            }
            Self::Helix(helix) => {
                let overflowed = match &mut helix.axis {
                    HelixAxis::Placed {
                        origin,
                        radius,
                        pitch,
                        ..
                    } => {
                        scale_checked(origin, scale).is_err()
                            || scale_checked(radius, scale).is_err()
                            || scale_checked(pitch, scale).is_err()
                    }
                    HelixAxis::Native { radius, rise } => {
                        scale_checked(radius, scale).is_err() || scale_checked(rise, scale).is_err()
                    }
                };
                if overflowed {
                    stored = Self::Native {
                        kind: "helix".to_owned(),
                    };
                    dropped.push("helix axis");
                }
            }
            Self::Sketch(_)
            | Self::StoredGeometry
            | Self::Sweep(_)
            | Self::Draft { .. }
            | Self::Merge { .. }
            | Self::Fill(_)
            | Self::Flange { .. }
            | Self::BoundaryBlend
            | Self::Intersect
            | Self::Mirror
            | Self::ClassStep(_)
            | Self::TreeNode(_)
            | Self::Native { .. } => {}
        }
        (stored, dropped)
    }

    pub(super) fn producers(&self) -> Vec<&FeatureId> {
        let mut producers = Vec::new();
        let named: Box<dyn Iterator<Item = &FeatureId>> = match self {
            Self::Hole(Hole {
                entry: Some(faces), ..
            })
            | Self::Thicken(Thicken { faces, .. })
            | Self::Merge { faces }
            | Self::Shell { removed: faces, .. } => Box::new(faces.producers()),
            Self::Round(Round { edges, .. }) | Self::Chamfer(Chamfer { edges, .. }) => {
                Box::new(edges.producers())
            }
            Self::MirrorCopy(MirrorCopy {
                source,
                plane_feature,
                ..
            }) => Box::new(std::iter::once(source).chain(plane_feature)),
            _ => Box::new(std::iter::empty()),
        };
        for feature in named {
            if !producers.contains(&feature) {
                producers.push(feature);
            }
        }
        producers
    }
}
