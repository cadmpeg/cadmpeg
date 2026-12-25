// SPDX-License-Identifier: Apache-2.0
//! The operation of a feature, as the decoder reads it.
//!
//! Each operand has a field of its role. The design feature is built from
//! this record.

use std::collections::BTreeMap;

use cadmpeg_ir::design::construction::{InputRole, ScalarDimension};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::OperationFamily;
use cadmpeg_ir::design::ids::ContainerId;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ids::{ParameterId, SketchId};
use cadmpeg_ir::design::names::TopoName;
use cadmpeg_ir::design::ops::dressup::{ChamferSize, Cone, HoleBottom, HoleHead, ThreadSpec};
use cadmpeg_ir::design::ops::shared::{Limit, PatternRun, Span};
use cadmpeg_ir::design::ops::sheet_metal::{SheetMetalKind, SheetMetalRule};
use cadmpeg_ir::design::options::{NativeOptions, Thickness};
use cadmpeg_ir::design::parameter::Tolerance;
use cadmpeg_ir::design::selection::{PickTarget, PrincipalEntity};
use cadmpeg_ir::scalar::{Angle, Length, SlopeAngle};
use cadmpeg_ir::units::{FinitePoint3, UnitVector3};

use self::shape::{Heading, OptionValue, ShapeOperands};
use crate::design_v11::placements::Placed;
use crate::sketch::record::SketchRecord;

pub(crate) mod shape;

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Record {
    pub(crate) id: FeatureId,
    pub(crate) native_ref: String,
    pub(crate) ordinal: u64,
    pub(crate) operation: Operation,
    pub(crate) parents: Vec<FeatureId>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ScalarKind {
    Length,
    Angle,
    Real,
    Integer,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct OwnedScalar {
    pub(crate) id: ParameterId,
    pub(crate) native_ref: String,
    pub(crate) role: String,
    pub(crate) kind: ScalarKind,
    pub(crate) stored: f64,
    pub(crate) tolerance: Option<Tolerance>,
    pub(crate) options: NativeOptions,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Selected {
    /// A face, an edge, or a vertex.
    Entity {
        name: TopoName,
        /// The feature that makes the entity, where the state that the
        /// selection reads does not list it.
        maker: Option<FeatureId>,
    },
    /// A sketch, or an element of one.
    Sketch(SketchPick),
    /// A plane, an axis, or the origin of an axis system.
    Frame {
        feature: FeatureId,
        entity: PrincipalEntity,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DatumKind {
    Point,
    Plane,
    AxisSystem,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Target {
    pub(crate) entity_id: u32,
    pub(crate) feature: FeatureId,
    pub(crate) native_ref: String,
    pub(crate) datum: Option<DatumKind>,
    pub(crate) stateless: bool,
    pub(crate) selected: Option<Box<Selected>>,
    pub(crate) principal: Option<PrincipalEntity>,
    pub(crate) external: bool,
    pub(crate) withheld: bool,
}

impl Target {
    pub(crate) fn sketch(&self) -> Option<&SketchId> {
        match self.selected.as_deref() {
            Some(Selected::Sketch(pick)) => Some(&pick.sketch),
            Some(Selected::Entity { .. } | Selected::Frame { .. }) | None => None,
        }
    }

    pub(crate) fn withhold(&mut self) {
        self.datum = None;
        self.stateless = false;
        self.selected = None;
        self.principal = None;
        self.withheld = true;
    }

    pub(crate) fn is_plane(&self) -> bool {
        use PrincipalEntity::{XyPlane, XzPlane, YzPlane};
        let entity = match self.selected.as_deref() {
            Some(Selected::Frame { entity, .. }) => Some(*entity),
            Some(Selected::Entity { .. } | Selected::Sketch(_)) | None => self.principal,
        };
        self.datum == Some(DatumKind::Plane) || matches!(entity, Some(XyPlane | YzPlane | XzPlane))
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Pick {
    Record(Target),
    /// An element of the part's own frame, which no record selects.
    Principal(PrincipalEntity),
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Reference {
    Picks(Vec<Pick>),
    /// A direction that its own inputs define.
    Direction(Vec<Input>),
    /// A frame that its own inputs define.
    Frame(Vec<Input>),
}

impl Reference {
    fn targets_mut<'s>(&'s mut self, targets: &mut Vec<&'s mut Target>) {
        match self {
            Self::Picks(picks) => targets.extend(picks.iter_mut().filter_map(|pick| match pick {
                Pick::Record(target) => Some(target),
                Pick::Principal(_) => None,
            })),
            Self::Direction(inputs) | Self::Frame(inputs) => {
                for reference in inputs.iter_mut().filter_map(|it| it.reference.as_mut()) {
                    reference.targets_mut(targets);
                }
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Input {
    pub(crate) role: InputRole,
    pub(crate) reference: Option<Reference>,
    pub(crate) value: Option<ScalarDimension>,
    pub(crate) reversed: Option<bool>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Definition {
    pub(crate) inputs: Vec<Input>,
    pub(crate) at: Option<Placed>,
    pub(crate) complete: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SketchPick {
    pub(crate) sketch: SketchId,
    pub(crate) target: PickTarget,
}

impl SketchPick {
    pub(crate) fn whole(sketch: SketchId) -> Self {
        Self {
            target: PickTarget::Sketch(sketch.clone()),
            sketch,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Drawn {
    Sketch(SketchPick),
    Record(Target),
}

impl Drawn {
    pub(crate) const fn sketch(&self) -> Option<&SketchId> {
        match self {
            Self::Sketch(pick) => Some(&pick.sketch),
            Self::Record(_) => None,
        }
    }

    fn record_mut(&mut self) -> Option<&mut Target> {
        match self {
            Self::Sketch(_) => None,
            Self::Record(target) => Some(target),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum End {
    Limit(Limit<Length>),
    /// The element that the feature runs up to, and the offset from it.
    Element {
        target: Target,
        offset: Option<ParameterId>,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Ends {
    pub(crate) start: End,
    pub(crate) end: End,
}

impl Ends {
    fn targets_mut(&mut self) -> impl Iterator<Item = &mut Target> {
        [&mut self.start, &mut self.end]
            .into_iter()
            .filter_map(|end| match end {
                End::Element { target, .. } => Some(target),
                End::Limit(_) => None,
            })
    }

    pub(crate) fn turned(&self) -> Option<Self> {
        let turned = |end: &End| match end {
            End::Limit(Limit::Amount(Dimension::Parameter(length))) => Some(End::Limit(
                Limit::Amount(Dimension::Negated(length.clone())),
            )),
            _ => None,
        };
        Some(Self {
            start: turned(&self.start)?,
            end: turned(&self.end)?,
        })
    }
}

pub(crate) fn forward(
    ends: Ends,
    reversed: Option<bool>,
    lengths: Option<[f64; 2]>,
) -> (Ends, Option<bool>) {
    match (reversed, ends.turned(), lengths) {
        (Some(reversed), Some(turned), Some([start, end])) if start + end < 0.0 => {
            (turned, Some(!reversed))
        }
        _ => (ends, reversed),
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct EdgeSet<S> {
    pub(crate) edges: Vec<Target>,
    pub(crate) size: Option<S>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum BallRadius {
    Constant(ParameterId),
    /// The radius at each of two or more points of the edges.
    Variable(Vec<RadiusAt>),
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct RadiusAt {
    pub(crate) point: Target,
    pub(crate) at: Option<FinitePoint3>,
    pub(crate) radius: Option<ParameterId>,
}

impl EdgeSet<BallRadius> {
    fn targets_mut(&mut self) -> impl Iterator<Item = &mut Target> {
        let stations = match &mut self.size {
            Some(BallRadius::Variable(stations)) => stations.as_mut_slice(),
            Some(BallRadius::Constant(_)) | None => &mut [],
        };
        self.edges
            .iter_mut()
            .chain(stations.iter_mut().map(|station| &mut station.point))
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct RoundFaces {
    pub(crate) first: Target,
    pub(crate) center: Target,
    pub(crate) second: Target,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Slope {
    pub(crate) angle: Option<Dimension<SlopeAngle>>,
    pub(crate) pull: Option<UnitVector3>,
    pub(crate) neutral: Option<Target>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct DirectedRun {
    pub(crate) direction: Target,
    pub(crate) run: PatternRun<Length>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Layout {
    Rectangular {
        first: DirectedRun,
        second: Option<DirectedRun>,
    },
    Circular {
        axis: Target,
        angular: PatternRun<Angle>,
        radial: PatternRun<Length>,
    },
    Mirror {
        plane: Target,
    },
    /// An instance at each point.
    Points {
        points: Vec<Target>,
        /// The point of the seed that lies on each point.
        anchor: Option<Target>,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PatternOperands {
    pub(crate) seeds: Vec<Target>,
    pub(crate) layout: Layout,
}

/// The drilling direction of a hole.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum HoleDirection {
    /// The axial unit vector of the hole's section sketch.
    Vector(UnitVector3),
    /// Normal to the positioning sketch plane; `reversed` is true for `Rev` 1
    /// and false for `Rev` -1.
    SketchNormal {
        sketch: SketchId,
        reversed: bool,
        resolved: Option<UnitVector3>,
    },
}

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Recess {
    pub(crate) head: Option<HoleHead>,
    pub(crate) neck: Option<Cone>,
    pub(crate) taper: Option<Dimension<SlopeAngle>>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Operands {
    pub(crate) profile: Option<Drawn>,
    pub(crate) direction: Option<Heading>,
    pub(crate) reversed: Option<bool>,
    pub(crate) ends: Option<Ends>,
    pub(crate) turn: Option<Span<Angle>>,
    pub(crate) axis: Option<Drawn>,
    pub(crate) path: Option<Drawn>,
    pub(crate) fillets: Vec<EdgeSet<BallRadius>>,
    pub(crate) chamfers: Vec<EdgeSet<ChamferSize>>,
    pub(crate) round: Option<RoundFaces>,
    pub(crate) hole_positions: Option<SketchId>,
    /// The internal section sketch owned by a hole.
    pub(crate) hole_section: Option<SketchId>,
    pub(crate) hole_direction: Option<HoleDirection>,
    pub(crate) hole_diameter: Option<ParameterId>,
    pub(crate) hole_extent: Option<End>,
    pub(crate) hole_bottom: Option<HoleBottom>,
    pub(crate) hole_recess: Recess,
    pub(crate) thread: Option<Box<ThreadSpec>>,
    pub(crate) thread_start: Option<Target>,
    pub(crate) faces: Vec<Target>,
    pub(crate) thickness: Option<Thickness>,
    pub(crate) offset: Option<ParameterId>,
    pub(crate) slope: Option<Slope>,
    pub(crate) tool: Option<Target>,
    pub(crate) kept_against: Option<bool>,
    pub(crate) pattern: Option<Box<PatternOperands>>,
    pub(crate) support: Option<Target>,
    pub(crate) sources: BTreeMap<u32, Target>,
    pub(crate) datum: Option<Box<Definition>>,
    pub(crate) shape: Option<Box<ShapeOperands>>,
    pub(crate) sheet: Option<Box<SheetMetalKind>>,
    pub(crate) rule: Option<Box<SheetMetalRule>>,
    pub(crate) options: Vec<(String, OptionValue)>,
}

impl Operands {
    pub(crate) fn targets_mut(&mut self) -> Vec<&mut Target> {
        let mut targets = Vec::new();
        targets.extend(self.profile.as_mut().and_then(Drawn::record_mut));
        if let Some(Heading::Element(direction)) = &mut self.direction {
            targets.push(direction);
        }
        targets.extend(self.axis.as_mut().and_then(Drawn::record_mut));
        targets.extend(self.ends.iter_mut().flat_map(Ends::targets_mut));
        if let Some(End::Element { target, .. }) = &mut self.hole_extent {
            targets.push(target);
        }
        targets.extend(self.path.as_mut().and_then(Drawn::record_mut));
        targets.extend(self.fillets.iter_mut().flat_map(EdgeSet::targets_mut));
        targets.extend(self.chamfers.iter_mut().flat_map(|set| &mut set.edges));
        if let Some(round) = &mut self.round {
            targets.extend([&mut round.first, &mut round.center, &mut round.second]);
        }
        targets.extend(&mut self.faces);
        targets.extend(&mut self.thread_start);
        targets.extend(self.slope.iter_mut().flat_map(|slope| &mut slope.neutral));
        targets.extend(&mut self.tool);
        if let Some(pattern) = &mut self.pattern {
            match &mut pattern.layout {
                Layout::Rectangular { first, second } => {
                    targets.push(&mut first.direction);
                    targets.extend(second.iter_mut().map(|second| &mut second.direction));
                }
                Layout::Circular { axis, .. } => targets.push(axis),
                Layout::Mirror { plane } => targets.push(plane),
                Layout::Points { points, anchor } => {
                    targets.extend(points.iter_mut().chain(anchor));
                }
            }
        }
        targets.extend(&mut self.support);
        targets.extend(self.sources.values_mut());
        if let Some(definition) = &mut self.datum {
            for reference in definition
                .inputs
                .iter_mut()
                .filter_map(|input| input.reference.as_mut())
            {
                reference.targets_mut(&mut targets);
            }
        }
        if let Some(shape) = &mut self.shape {
            shape.targets_mut(&mut targets);
        }
        for (_, value) in &mut self.options {
            value.targets_mut(&mut targets);
        }
        targets
    }

    pub(crate) fn sketches(&self) -> impl Iterator<Item = &SketchId> {
        [&self.profile, &self.axis, &self.path]
            .into_iter()
            .flatten()
            .filter_map(Drawn::sketch)
            .chain(&self.hole_positions)
            .chain(self.shape.iter().flat_map(|shape| &shape.sketches))
            .chain(
                self.pattern
                    .iter()
                    .flat_map(|pattern| match &pattern.layout {
                        Layout::Points { points, .. } => points.as_slice(),
                        _ => &[],
                    })
                    .filter_map(Target::sketch),
            )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PrincipalPlane {
    Xy,
    Yz,
    Zx,
}

impl PrincipalPlane {
    /// The principal plane a class name states (§7.3).
    pub(crate) fn from_class(name: &str) -> Option<Self> {
        match name {
            "xy-plane" => Some(Self::Xy),
            "yz-plane" => Some(Self::Yz),
            "zx-plane" => Some(Self::Zx),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Effect {
    Add,
    Remove,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BooleanKind {
    Add,
    Remove,
    Intersect,
    Assemble,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ToolBody {
    pub(crate) object_record: String,
    pub(crate) container: ContainerId,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Curve {
    Line,
    Helix,
    Spiral,
    Intersection,
    Projection,
    Combined,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Operation {
    /// The feature owns this sketch.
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
    FaceFillet,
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
    /// A surface or wireframe feature that its operands state.
    Shape(OperationFamily),
    /// The stored geometry of a surface, a curve, or a point.
    Stored,
    /// The stored geometry of a solid.
    StoredSolid,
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
    pub(crate) fn unread_operand(&self) -> bool {
        !matches!(
            self,
            Self::Origin { .. }
                | Self::Native { .. }
                | Self::Stored
                | Self::StoredSolid
                | Self::Boolean { tool: Some(_), .. }
        )
    }

    pub(crate) fn keeps_solid(&self) -> bool {
        self.leaves_solid() || matches!(self, Self::Thread)
    }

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
                | Self::OffsetSurface
                | Self::SurfaceSplit
                | Self::Trim
                | Self::Fill
                | Self::Join
                | Self::Extract
                | Self::Extrapolate
                | Self::Transform
                | Self::Shape(_)
                | Self::Stored
        )
    }
}
