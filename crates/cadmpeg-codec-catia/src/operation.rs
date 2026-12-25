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

/// A feature the decoder admits from a design object.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Record {
    pub(crate) id: FeatureId,
    /// The design object.
    pub(crate) native_ref: String,
    /// The byte offset of the design object's first field: its place in the
    /// source.
    pub(crate) ordinal: u64,
    pub(crate) operation: Operation,
    /// The earlier admitted features that the design object's payload
    /// relations select, in relation order.
    pub(crate) parents: Vec<FeatureId>,
}

/// The quantity of a scalar that a feature owns.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ScalarKind {
    Length,
    Angle,
    Real,
    Integer,
}

/// A scalar that a feature owns.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct OwnedScalar {
    pub(crate) id: ParameterId,
    pub(crate) native_ref: String,
    /// The name of the scalar's record.
    pub(crate) role: String,
    pub(crate) kind: ScalarKind,
    /// The stored magnitude. An angle is in degrees.
    pub(crate) stored: f64,
    /// The tolerance deviations of the scalar in canonical units.
    pub(crate) tolerance: Option<Tolerance>,
    /// Native options retained when the tolerance cannot be stated neutrally.
    pub(crate) options: NativeOptions,
}

/// What the label of a selection record names.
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

/// The datum that a record is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DatumKind {
    Point,
    Plane,
    AxisSystem,
}

/// A record that an operand selects.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Target {
    pub(crate) entity_id: u32,
    /// The identity of the record as a feature. The design states that
    /// feature only when the record is one.
    pub(crate) feature: FeatureId,
    /// The object record.
    pub(crate) native_ref: String,
    pub(crate) datum: Option<DatumKind>,
    /// The record is a datum, a sketch, or a user feature, which has no
    /// result of its own.
    pub(crate) stateless: bool,
    /// What the label of the record names, or the whole sketch that the record
    /// is.
    pub(crate) selected: Option<Box<Selected>>,
    /// The axis of the part's own frame that the record is.
    pub(crate) principal: Option<PrincipalEntity>,
    /// The record stands for an element of another document.
    pub(crate) external: bool,
    /// The record belongs to a sketch that the feature takes no pick of.
    pub(crate) withheld: bool,
}

impl Target {
    /// The sketch that the record is, or that has the element it names.
    pub(crate) fn sketch(&self) -> Option<&SketchId> {
        match self.selected.as_deref() {
            Some(Selected::Sketch(pick)) => Some(&pick.sketch),
            Some(Selected::Entity { .. } | Selected::Frame { .. }) | None => None,
        }
    }

    /// Leave the target with its record alone.
    pub(crate) fn withhold(&mut self) {
        self.datum = None;
        self.stateless = false;
        self.selected = None;
        self.principal = None;
        self.withheld = true;
    }

    /// The record is a plane, or selects a plane of a frame.
    pub(crate) fn is_plane(&self) -> bool {
        use PrincipalEntity::{XyPlane, XzPlane, YzPlane};
        let entity = match self.selected.as_deref() {
            Some(Selected::Frame { entity, .. }) => Some(*entity),
            Some(Selected::Entity { .. } | Selected::Sketch(_)) | None => self.principal,
        };
        self.datum == Some(DatumKind::Plane) || matches!(entity, Some(XyPlane | YzPlane | XzPlane))
    }
}

/// One pick of a definition.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Pick {
    Record(Target),
    /// An element of the part's own frame, which no record selects.
    Principal(PrincipalEntity),
}

/// What an input of a definition refers to.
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

/// One input of the definition of a datum or a line.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Input {
    pub(crate) role: InputRole,
    pub(crate) reference: Option<Reference>,
    pub(crate) value: Option<ScalarDimension>,
    pub(crate) reversed: Option<bool>,
}

/// The definition and the position of a datum or a line.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Definition {
    pub(crate) inputs: Vec<Input>,
    pub(crate) at: Option<Placed>,
    /// The inputs state every stored operand.
    pub(crate) complete: bool,
}

/// A sketch, or a part of one, that an operand selects.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SketchPick {
    pub(crate) sketch: SketchId,
    pub(crate) target: PickTarget,
}

impl SketchPick {
    /// The whole of `sketch`.
    pub(crate) fn whole(sketch: SketchId) -> Self {
        Self {
            target: PickTarget::Sketch(sketch.clone()),
            sketch,
        }
    }
}

/// The curve or the region that a feature sweeps, follows, or turns about.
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

/// One end of an extrude or a hole.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum End {
    Limit(Limit<Length>),
    /// The element that the feature runs up to, and the offset from it.
    Element {
        target: Target,
        offset: Option<ParameterId>,
    },
}

/// The two ends of an extrude.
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

    /// The same two ends measured against the direction, where both are
    /// lengths.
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

/// The ends and the sense of an extrude whose limits store `lengths`, the start
/// and the end. Where the end lies before the start, both take the opposite
/// sense, so that the depth is positive.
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

/// The edges of a blend that share one size.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct EdgeSet<S> {
    pub(crate) edges: Vec<Target>,
    pub(crate) size: Option<S>,
}

/// The radius of the edges of a rolling-ball fillet.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum BallRadius {
    Constant(ParameterId),
    /// The radius at each of two or more points of the edges.
    Variable(Vec<RadiusAt>),
}

/// The radius of a fillet at a point of its edges.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct RadiusAt {
    pub(crate) point: Target,
    /// The position of the point.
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

/// The faces of a fillet that three faces define.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct RoundFaces {
    pub(crate) first: Target,
    pub(crate) center: Target,
    pub(crate) second: Target,
}

/// The slope of a draft.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Slope {
    pub(crate) angle: Option<Dimension<SlopeAngle>>,
    pub(crate) pull: Option<UnitVector3>,
    pub(crate) neutral: Option<Target>,
}

/// One direction of a rectangular pattern.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct DirectedRun {
    pub(crate) direction: Target,
    pub(crate) run: PatternRun<Length>,
}

/// How a pattern places its instances.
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

/// The operands of a pattern.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PatternOperands {
    /// The features that repeat. Empty where the body repeats.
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

/// The entry of a hole and the slope of its wall.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Recess {
    pub(crate) head: Option<HoleHead>,
    /// The cone between the head and the bore.
    pub(crate) neck: Option<Cone>,
    /// The angle of the wall to the axis. A positive angle narrows the bore
    /// toward its bottom.
    pub(crate) taper: Option<Dimension<SlopeAngle>>,
}

/// The operands that a feature's records establish. Each fills one field of
/// the feature's operation.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Operands {
    /// The section that a swept feature sweeps, or the sketch or the face of a
    /// sheet-metal feature.
    pub(crate) profile: Option<Drawn>,
    pub(crate) direction: Option<Heading>,
    /// Whether an extrude runs against its direction.
    pub(crate) reversed: Option<bool>,
    pub(crate) ends: Option<Ends>,
    pub(crate) turn: Option<Span<Angle>>,
    pub(crate) axis: Option<Drawn>,
    pub(crate) path: Option<Drawn>,
    /// The edge sets of a fillet, each with its rolling-ball radius.
    pub(crate) fillets: Vec<EdgeSet<BallRadius>>,
    pub(crate) chamfers: Vec<EdgeSet<ChamferSize>>,
    pub(crate) round: Option<RoundFaces>,
    /// The sketch whose points place a hole.
    pub(crate) hole_positions: Option<SketchId>,
    /// The internal section sketch owned by a hole.
    pub(crate) hole_section: Option<SketchId>,
    pub(crate) hole_direction: Option<HoleDirection>,
    pub(crate) hole_diameter: Option<ParameterId>,
    pub(crate) hole_extent: Option<End>,
    pub(crate) hole_bottom: Option<HoleBottom>,
    pub(crate) hole_recess: Recess,
    /// The thread of a hole or of a thread feature.
    pub(crate) thread: Option<Box<ThreadSpec>>,
    /// The face that a thread starts from.
    pub(crate) thread_start: Option<Target>,
    /// The faces that a shell opens, or that a draft, an offset, a thread, or
    /// a removal changes, and the edges, the lines, the walls, or the bend
    /// faces of a sheet-metal feature.
    pub(crate) faces: Vec<Target>,
    /// The wall of a shell, a stiffener, a thickened surface, or a thin
    /// extrude or revolve.
    pub(crate) thickness: Option<Thickness>,
    pub(crate) offset: Option<ParameterId>,
    pub(crate) slope: Option<Slope>,
    /// The surface that cuts, closes, thickens, or joins a body, and the
    /// element that limits a flange, that a stamp acts on, or that an unfold
    /// keeps.
    pub(crate) tool: Option<Target>,
    /// The side of the tool's normal that a split keeps: true for the side
    /// that the normal does not point to.
    pub(crate) kept_against: Option<bool>,
    pub(crate) pattern: Option<Box<PatternOperands>>,
    /// The plane or the face that a sketch lies on.
    pub(crate) support: Option<Target>,
    /// The records that the elements of a sketch are projections of, by their
    /// entity.
    pub(crate) sources: BTreeMap<u32, Target>,
    /// The definition of a point, a plane, an axis system, or a line.
    pub(crate) datum: Option<Box<Definition>>,
    /// The operands of a surface, wireframe, or transform feature.
    pub(crate) shape: Option<Box<ShapeOperands>>,
    /// The kind and the values of a sheet-metal feature. Its selections are
    /// unread: `profile`, `ends`, `faces`, and `tool` hold what they select.
    pub(crate) sheet: Option<Box<SheetMetalKind>>,
    /// The defaults that a sheet-metal part states.
    pub(crate) rule: Option<Box<SheetMetalRule>>,
    /// Stored values that no other operand states, by field or property name.
    pub(crate) options: Vec<(String, OptionValue)>,
}

impl Operands {
    /// The records that the feature selects, without the seeds of a pattern.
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

    /// The sketches that the feature needs before it.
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

/// One of the part's principal planes.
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
    /// The feature leaves a stored operand unread.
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

    /// The feature leaves the solid of the body that lists it as it is. A
    /// thread changes no face of the solid.
    pub(crate) fn keeps_solid(&self) -> bool {
        self.leaves_solid() || matches!(self, Self::Thread)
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
