// SPDX-License-Identifier: Apache-2.0
//! The operations of an NX part's feature history, as the decoder reads them.
//!
//! An operation states each operand in the field of its role.

#![cfg_attr(not(test), deny(clippy::disallowed_methods))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::construction::{AxisValue, FrameValue, PlaneValue};
use cadmpeg_ir::design::ids::ArrangementId;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ids::{SketchConstraintId, SketchEntityId, SketchId};
use cadmpeg_ir::design::ops::dressup::StandardSize;
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::ids::{BodyId, FaceId};
use cadmpeg_ir::scalar::{FinitePoint3, NonzeroVector3, UnitVector3};
use cadmpeg_ir::scalar::{InteriorAngle, Length, NonNegativeLength, NonZeroLength, PositiveLength};
use cadmpeg_ir::transform::Transform;

use super::features::FeatureBooleanKind;
use crate::om::datum_definitions::extrudes::{DirectionSource, ThinOffsets};
use crate::om::datum_definitions::{DatumInput, DatumTarget};
use crate::om::feature_constructions::{
    FeatureBooleanMode, ResolvedChamfer, ResolvedExtrudeLimits, ResolvedHole, ResolvedPattern,
    ResolvedThicken,
};
use crate::om::operation_state::OperationState;
use crate::om::sketch_constraints::{
    DistanceDirection, ResolvedConstraintKind, ResolvedConstraintOperand, SketchVertexRole,
};

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Operation {
    pub(crate) id: FeatureId,
    pub(crate) label: String,
    pub(crate) native_ref: String,
    pub(crate) definition: Definition,
    /// `None` where the operation has no single state frame.
    pub(crate) state: Option<OperationState>,
    pub(crate) outputs: Vec<BodyId>,
    pub(crate) parents: Vec<FeatureId>,
    pub(crate) uses: Vec<ParameterUse>,
    pub(crate) combined: CombinedResults,
}

/// The bodies that an operation combines, each by the feature that wrote it
/// last. `None` where one of a list is not read.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct CombinedResults {
    pub(crate) targets: Option<Vec<FeatureId>>,
    pub(crate) tools: Option<Vec<FeatureId>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ParameterUse {
    pub(crate) id: String,
    pub(crate) expression: String,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Definition {
    Block(Block),
    Sphere(Sphere),
    ResolvedSphere {
        center: FinitePoint3,
        diameter_expression: String,
        mode: Option<PrimitiveMode>,
    },
    UnreadSphere {
        mode: Option<PrimitiveMode>,
    },
    Cylinder(Cylinder),
    Cone {
        mode: Option<PrimitiveMode>,
    },
    Combine {
        kind: FeatureBooleanKind,
        target: BodyOperand,
        tools: BodyOperand,
    },
    TrimBody {
        target: BodyOperand,
        tools: BodyOperand,
    },
    TrimSheet,
    DeleteBody {
        bodies: BodyOperand,
    },
    ExtractBody {
        source: BodyOperand,
    },
    ExtractFace,
    CopyFace,
    LinkedFace(Option<WaveSource>),
    Sew {
        bodies: BodyOperand,
    },
    Extrude(Box<Extrude>),
    Thicken {
        faces: FaceOperand,
        thickness: Option<PositiveLength>,
        side: Option<ThickenSide>,
        resolved: Option<ResolvedThicken>,
    },
    Offset {
        faces: FaceOperand,
        distance: Option<Length>,
    },
    SymbolicThread(SymbolicThread),
    Thread,
    DetailedThread,
    StoredBrep,
    Brep,
    Snapshot,
    Sketch(SketchRecord),
    HistoryNode,
    EdgeBlend(EdgeBlend),
    FaceBlend,
    Datum(DatumKind),
    /// A datum whose inputs are read.
    ConstructedDatum(Box<ConstructedDatum>),
    BridgeCurve,
    ProjectedCurve,
    CombinedProjection {
        parameters: BTreeMap<NonBlankString, String>,
    },
    IntersectionCurve,
    AssociativeLine,
    TextCurve {
        content: NonBlankString,
        font: Option<NonBlankString>,
    },
    Loft,
    Revolve(Revolve),
    Sweep(Sweep),
    RuledSurface,
    BoundedPlane,
    CurveMesh,
    FreeformSurface,
    Draft(DraftRecord),
    FillHole,
    MoveFace,
    MoveObject,
    DeleteFace,
    MirrorFace,
    MirrorFeature(MirrorFeatureRecord),
    Subdivision,
    TopologyOptimization,
    Rib,
    Shell(ShellRecord),
    ExtendSheet,
    Chamfer(ChamferRecord),
    Pattern {
        geometry: bool,
        resolved: Option<ResolvedPattern>,
        repeats: Option<PatternRecord>,
    },
    Hole(Hole),
    Native {
        parameters: BTreeMap<NonBlankString, String>,
    },
}

impl Definition {
    pub(crate) fn bodies(&self) -> Vec<&BodyOperand> {
        match self {
            Self::Combine { target, tools, .. } | Self::TrimBody { target, tools } => {
                vec![target, tools]
            }
            Self::DeleteBody { bodies } | Self::Sew { bodies } => vec![bodies],
            Self::ExtractBody { source } => vec![source],
            _ => Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct Block {
    pub(crate) size: Option<BlockSize>,
    pub(crate) placement: Option<Transform>,
    pub(crate) new_body: bool,
    pub(crate) resolved_expressions: Option<[String; 3]>,
    pub(crate) resolved_frame: Option<FrameValue>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct BlockSize {
    pub(crate) values: [PositiveLength; 3],
    pub(crate) expressions: [String; 3],
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Sphere {
    pub(crate) center: FinitePoint3,
    pub(crate) radius: PositiveLength,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PrimitiveMode {
    Create,
    Unite,
    Subtract,
}

impl PrimitiveMode {
    pub(crate) fn named(mode: &str) -> Option<Self> {
        Some(match mode {
            "create" => Self::Create,
            "unite" => Self::Unite,
            "subtract" => Self::Subtract,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct Extrude {
    pub(crate) profile: Option<String>,
    pub(crate) sketch: Option<SketchId>,
    pub(crate) direction: Option<UnitVector3>,
    /// What gives `direction`.
    pub(crate) source: Option<DirectionSource<PickedFace, SketchId>>,
    pub(crate) limits: Option<ResolvedExtrudeLimits>,
    /// The face at the start limit and the one at the end limit.
    pub(crate) until: [Option<NamedDatumTarget>; 2],
    pub(crate) wall: Option<ThinOffsets>,
    /// The expression of the angle of a taper.
    pub(crate) taper: Option<String>,
    /// Nothing of the operands has a loss.
    pub(crate) operands_read: bool,
    pub(crate) boolean: Option<FeatureBooleanMode>,
    pub(crate) new_body: bool,
    pub(crate) form: Option<cadmpeg_ir::design::options::BodyForm>,
    /// The curves of the profile in loop order, where they are a part of the
    /// curves of `sketch` or lie in several sketches.
    pub(crate) curves: Vec<SketchEntityId>,
    /// The sketch curve that makes a face, by the label of the face.
    pub(crate) sides: BTreeMap<u32, SketchEntityId>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct Revolve {
    pub(crate) sketch: Option<SketchId>,
    pub(crate) axis: Option<AxisValue>,
    pub(crate) start_angle_expression: Option<String>,
    pub(crate) end_angle_expression: Option<String>,
    pub(crate) boolean: Option<FeatureBooleanMode>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct Sweep {
    pub(crate) tube: Option<TubeSection>,
    pub(crate) boolean: Option<FeatureBooleanMode>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TubeSection {
    pub(crate) outer_diameter_expression: String,
    pub(crate) inner_diameter_expression: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct EdgeBlend {
    pub(crate) radius_expression: Option<String>,
    pub(crate) edges: Option<Vec<PickedEdge>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct ChamferRecord {
    pub(crate) size: Option<ResolvedChamfer>,
    pub(crate) edges: Option<Vec<PickedEdge>>,
}

/// What a pattern of features repeats.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PatternRecord {
    pub(crate) seeds: Vec<FeatureId>,
    /// The index of each instance and its features, one for each seed in the
    /// order of the seeds. `None` where the instances are not read.
    pub(crate) members: Option<Vec<(Vec<i32>, Vec<FeatureId>)>>,
}

/// An edge that an operation picks, by the two faces beside it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PickedEdge {
    pub(crate) faces: [PickedFace; 2],
    /// The number of the edge among the edges of the same two faces.
    pub(crate) number: u32,
}

/// A face beside a picked edge.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PickedFace {
    /// The feature that made the face.
    pub(crate) feature: FeatureId,
    /// The label of the face in the feature.
    pub(crate) label: u32,
    /// The sketch curve that the feature made the face from.
    pub(crate) curve: Option<SketchEntityId>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct ShellRecord {
    pub(crate) thickness_expression: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct DraftRecord {
    pub(crate) angle_expression: Option<String>,
    pub(crate) pull: Option<UnitVector3>,
    pub(crate) neutral: Option<PlaneValue>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct MirrorFeatureRecord {
    pub(crate) plane: Option<PlaneValue>,
    pub(crate) repeats: Option<PatternRecord>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct Cylinder {
    pub(crate) mode: Option<PrimitiveMode>,
    pub(crate) origin: Option<FinitePoint3>,
    pub(crate) axis: Option<UnitVector3>,
    pub(crate) diameter_expression: Option<String>,
    pub(crate) height_expression: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ThickenSide {
    Outside,
    Inside,
    Both,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct SymbolicThread {
    pub(crate) face: FaceOperand,
    pub(crate) diameter: Option<PositiveLength>,
    pub(crate) pitch: Option<PositiveLength>,
    pub(crate) standard: Option<StandardSize>,
    pub(crate) mode: Option<NonBlankString>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct WaveSource {
    pub(crate) face: String,
}

impl Definition {
    /// The value of a datum, with or without its inputs.
    pub(crate) fn datum(&self) -> Option<&DatumKind> {
        match self {
            Self::Datum(kind) => Some(kind),
            Self::ConstructedDatum(datum) => Some(&datum.kind),
            _ => None,
        }
    }
}

pub(crate) type NamedDatumTarget = DatumTarget<PickedFace, PickedEdge, FeatureId>;

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ConstructedDatum {
    /// The value at the last save.
    pub(crate) kind: DatumKind,
    /// A fixed datum has none.
    pub(crate) inputs: Vec<DatumInput<NamedDatumTarget>>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum DatumKind {
    Plane(Option<PlaneValue>),
    Axis(Option<AxisValue>),
    Point(Option<FinitePoint3>),
    CoordinateSystem(Option<FrameValue>),
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Hole {
    pub(crate) head: HoleHead,
    pub(crate) near_chamfer: Option<HoleChamfer>,
    pub(crate) far_chamfer: Option<HoleChamfer>,
    pub(crate) diameter: Option<PositiveLength>,
    pub(crate) extent: Option<HoleExtent>,
    pub(crate) positions: Vec<HolePosition>,
    pub(crate) resolved: Option<ResolvedHole>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum HoleHead {
    Unread,
    Plain,
    Counterbore(Option<Counterbore>),
    Countersink,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Counterbore {
    pub(crate) diameter: PositiveLength,
    pub(crate) depth: PositiveLength,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum HoleChamfer {
    Unread,
    Measured(ChamferSize),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct ChamferSize {
    pub(crate) diameter: PositiveLength,
    pub(crate) angle: InteriorAngle,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum HoleExtent {
    Through,
    Blind(NonZeroLength),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum HolePosition {
    Axis {
        origin: FinitePoint3,
        axis: NonzeroVector3,
    },
    Directed {
        position: FinitePoint3,
        direction: NonzeroVector3,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum BodyOperand {
    Unread,
    Native(String),
    Local {
        bodies: Vec<String>,
        native: String,
    },
    Resolved {
        bodies: Vec<(String, BodyId)>,
        native: String,
    },
}

impl BodyOperand {
    fn is_distinct_nonempty<'a, T, K: Ord>(
        bodies: &'a [T],
        key: impl Fn(&'a T) -> Option<K>,
    ) -> bool {
        let mut seen = BTreeSet::new();
        !bodies.is_empty()
            && bodies
                .iter()
                .all(|body| key(body).is_some_and(|k| seen.insert(k)))
    }

    pub(crate) fn local(bodies: Vec<String>, native: String) -> Self {
        if Self::is_distinct_nonempty(&bodies, |body| {
            (!body.trim().is_empty()).then_some(body.as_str())
        }) {
            Self::Local { bodies, native }
        } else {
            Self::Native(native)
        }
    }

    pub(crate) fn resolved(bodies: Vec<(String, BodyId)>, native: String) -> Self {
        if Self::is_distinct_nonempty(&bodies, |(_, body)| Some(body)) {
            Self::Resolved { bodies, native }
        } else {
            Self::Native(native)
        }
    }

    pub(crate) fn current(&self) -> &[(String, BodyId)] {
        match self {
            Self::Unread | Self::Native(_) | Self::Local { .. } => &[],
            Self::Resolved { bodies, .. } => bodies,
        }
    }

    pub(crate) fn known(&self) -> Option<usize> {
        match self {
            Self::Unread | Self::Native(_) => None,
            Self::Local { bodies, .. } => Some(bodies.len()),
            Self::Resolved { bodies, .. } => Some(bodies.len()),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) enum FaceOperand {
    #[default]
    Unread,
    Native(String),
    Resolved {
        faces: Vec<FaceId>,
        native: String,
    },
}

#[derive(Debug, Default)]
pub(crate) struct History {
    pub(crate) operations: Vec<Operation>,
    pub(crate) arrangements: Vec<ArrangementRecord>,
    pub(crate) results: Vec<ResultState>,
    pub(crate) redundant_marks: BTreeSet<(usize, u32)>,
    pub(crate) lineages: BTreeMap<String, EntityLineage>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct EntityLineage {
    pub(crate) maker: FeatureId,
    pub(crate) modifiers: Vec<FeatureId>,
    pub(crate) collectors: BTreeSet<FeatureId>,
}

impl EntityLineage {
    pub(crate) fn accounts_for(&self, features: &BTreeSet<&FeatureId>) -> bool {
        features.iter().all(|&feature| {
            *feature == self.maker
                || self.modifiers.contains(feature)
                || self.collectors.contains(feature)
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SketchRecord {
    pub(crate) id: SketchId,
    pub(crate) name: Option<String>,
    pub(crate) plane: Option<FrameValue>,
    pub(crate) native_ref: String,
    pub(crate) entities: Vec<SketchEntityRecord>,
    /// Whether the sketch has entities that are not read.
    pub(crate) entities_unprojected: bool,
    /// Decoded constraints and dimensions owned by this sketch.
    pub(crate) constraints: Vec<SketchConstraintRecord>,
    /// Whether the sketch's constraint list header and references were read.
    pub(crate) constraint_list_decoded: bool,
    /// Count of constraints or dimensions on this sketch left unread.
    pub(crate) unread_constraint_count: usize,
    /// The earlier coordinate system whose frame is the plane of the sketch.
    pub(crate) frame: Option<FeatureId>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum SketchConstraintOperand {
    Entity(SketchEntityId),
    FrameOrigin,
    FrameXAxis,
    FrameYAxis,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum SketchPatternLayoutRecord {
    Linear {
        angle: cadmpeg_ir::scalar::Angle,
        pitch: PositiveLength,
        count: u32,
    },
    Circular {
        center: SketchConstraintOperand,
        pitch: cadmpeg_ir::scalar::Angle,
        count: u32,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SketchPatternInstanceRecord {
    pub(crate) index: i32,
    pub(crate) entities: Vec<SketchEntityId>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum SketchConstraintKind {
    Coincident(SketchConstraintOperand, SketchConstraintOperand),
    Concentric(SketchEntityId, SketchEntityId),
    Horizontal(SketchEntityId),
    Vertical(SketchEntityId),
    Parallel(SketchEntityId, SketchEntityId),
    Perpendicular(SketchEntityId, SketchEntityId),
    Collinear(SketchEntityId, SketchEntityId),
    Tangent(SketchEntityId, SketchEntityId),
    Equal(SketchEntityId, SketchEntityId),
    EqualDistance {
        first: [SketchConstraintOperand; 2],
        second: [SketchConstraintOperand; 2],
    },
    Symmetric {
        a: SketchConstraintOperand,
        b: SketchConstraintOperand,
        about: SketchConstraintOperand,
    },
    Fixed(SketchEntityId),
    Distance {
        a: SketchConstraintOperand,
        b: SketchConstraintOperand,
        along: DistanceDirection,
        value: NonNegativeLength,
    },
    Radial {
        entity: SketchEntityId,
        diameter: bool,
        value: PositiveLength,
    },
    Angle {
        a: SketchConstraintOperand,
        b: SketchConstraintOperand,
        value: cadmpeg_ir::scalar::Angle,
    },
    Offset {
        pairs: Vec<[SketchEntityId; 2]>,
        distance: cadmpeg_ir::scalar::Length,
    },
    Pattern {
        seeds: Vec<SketchEntityId>,
        layout: SketchPatternLayoutRecord,
        instances: Vec<SketchPatternInstanceRecord>,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SketchConstraintRecord {
    pub(crate) id: SketchConstraintId,
    pub(crate) kind: SketchConstraintKind,
    pub(crate) source_offset: u64,
}

impl SketchConstraintOperand {
    pub(crate) fn resolve(
        operand: ResolvedConstraintOperand,
        by_oid: &BTreeMap<u32, SketchEntityId>,
        by_vertex_oid: &BTreeMap<u32, SketchEntityId>,
    ) -> Option<Self> {
        match operand {
            ResolvedConstraintOperand::Entity(oid) => by_oid.get(&oid).cloned().map(Self::Entity),
            ResolvedConstraintOperand::Vertex(oid) => {
                by_vertex_oid.get(&oid).cloned().map(Self::Entity)
            }
            ResolvedConstraintOperand::FrameOrigin => Some(Self::FrameOrigin),
            ResolvedConstraintOperand::FrameXAxis => Some(Self::FrameXAxis),
            ResolvedConstraintOperand::FrameYAxis => Some(Self::FrameYAxis),
        }
    }
}

impl SketchConstraintKind {
    pub(crate) fn resolve(
        kind: &ResolvedConstraintKind,
        by_oid: &BTreeMap<u32, SketchEntityId>,
        by_vertex_oid: &BTreeMap<u32, SketchEntityId>,
    ) -> Option<Self> {
        Some(match kind {
            ResolvedConstraintKind::Coincident(a, b) => Self::Coincident(
                SketchConstraintOperand::resolve(*a, by_oid, by_vertex_oid)?,
                SketchConstraintOperand::resolve(*b, by_oid, by_vertex_oid)?,
            ),
            ResolvedConstraintKind::Concentric(a, b) => {
                Self::Concentric(by_oid.get(a)?.clone(), by_oid.get(b)?.clone())
            }
            ResolvedConstraintKind::Horizontal(oid) => Self::Horizontal(by_oid.get(oid)?.clone()),
            ResolvedConstraintKind::Vertical(oid) => Self::Vertical(by_oid.get(oid)?.clone()),
            ResolvedConstraintKind::Parallel(a, b) => {
                Self::Parallel(by_oid.get(a)?.clone(), by_oid.get(b)?.clone())
            }
            ResolvedConstraintKind::Perpendicular(a, b) => {
                Self::Perpendicular(by_oid.get(a)?.clone(), by_oid.get(b)?.clone())
            }
            ResolvedConstraintKind::Collinear(a, b) => {
                Self::Collinear(by_oid.get(a)?.clone(), by_oid.get(b)?.clone())
            }
            ResolvedConstraintKind::Tangent(a, b) => {
                Self::Tangent(by_oid.get(a)?.clone(), by_oid.get(b)?.clone())
            }
            ResolvedConstraintKind::Equal(a, b) => {
                Self::Equal(by_oid.get(a)?.clone(), by_oid.get(b)?.clone())
            }
            ResolvedConstraintKind::EqualDistance { first, second } => Self::EqualDistance {
                first: [
                    SketchConstraintOperand::resolve(first[0], by_oid, by_vertex_oid)?,
                    SketchConstraintOperand::resolve(first[1], by_oid, by_vertex_oid)?,
                ],
                second: [
                    SketchConstraintOperand::resolve(second[0], by_oid, by_vertex_oid)?,
                    SketchConstraintOperand::resolve(second[1], by_oid, by_vertex_oid)?,
                ],
            },
            ResolvedConstraintKind::Symmetric { a, b, about } => Self::Symmetric {
                a: SketchConstraintOperand::resolve(*a, by_oid, by_vertex_oid)?,
                b: SketchConstraintOperand::resolve(*b, by_oid, by_vertex_oid)?,
                about: SketchConstraintOperand::resolve(*about, by_oid, by_vertex_oid)?,
            },
            ResolvedConstraintKind::Fixed(op) => {
                match SketchConstraintOperand::resolve(*op, by_oid, by_vertex_oid)? {
                    SketchConstraintOperand::Entity(id) => Self::Fixed(id),
                    _ => return None,
                }
            }
            ResolvedConstraintKind::Distance { a, b, along, value } => Self::Distance {
                a: SketchConstraintOperand::resolve(*a, by_oid, by_vertex_oid)?,
                b: SketchConstraintOperand::resolve(*b, by_oid, by_vertex_oid)?,
                along: *along,
                value: *value,
            },
            ResolvedConstraintKind::Radial {
                object_id,
                diameter,
                value,
            } => Self::Radial {
                entity: by_oid.get(object_id)?.clone(),
                diameter: *diameter,
                value: *value,
            },
            ResolvedConstraintKind::Angle { a, b, value } => Self::Angle {
                a: SketchConstraintOperand::resolve(*a, by_oid, by_vertex_oid)?,
                b: SketchConstraintOperand::resolve(*b, by_oid, by_vertex_oid)?,
                value: *value,
            },
            ResolvedConstraintKind::Offset { pairs, distance } => {
                let mut resolved = Vec::new();
                for [src, dst] in pairs {
                    resolved.push([by_oid.get(src)?.clone(), by_oid.get(dst)?.clone()]);
                }
                Self::Offset {
                    pairs: resolved,
                    distance: *distance,
                }
            }
            ResolvedConstraintKind::Pattern {
                seeds,
                layout,
                instances,
            } => {
                let resolve_entity = |op: &ResolvedConstraintOperand| -> Option<SketchEntityId> {
                    match SketchConstraintOperand::resolve(*op, by_oid, by_vertex_oid)? {
                        SketchConstraintOperand::Entity(id) => Some(id),
                        _ => None,
                    }
                };
                let seeds = seeds
                    .iter()
                    .map(resolve_entity)
                    .collect::<Option<Vec<_>>>()?;
                let layout = match layout {
                    crate::om::sketch_constraints::ResolvedPatternLayout::Linear {
                        angle,
                        pitch,
                        count,
                    } => SketchPatternLayoutRecord::Linear {
                        angle: *angle,
                        pitch: *pitch,
                        count: *count,
                    },
                    crate::om::sketch_constraints::ResolvedPatternLayout::Circular {
                        center,
                        pitch,
                        count,
                    } => SketchPatternLayoutRecord::Circular {
                        center: SketchConstraintOperand::resolve(*center, by_oid, by_vertex_oid)?,
                        pitch: *pitch,
                        count: *count,
                    },
                };
                let instances = instances
                    .iter()
                    .map(|inst| {
                        Some(SketchPatternInstanceRecord {
                            index: inst.index,
                            entities: inst
                                .entities
                                .iter()
                                .map(resolve_entity)
                                .collect::<Option<Vec<_>>>()?,
                        })
                    })
                    .collect::<Option<Vec<_>>>()?;
                Self::Pattern {
                    seeds,
                    layout,
                    instances,
                }
            }
        })
    }
}

impl SketchRecord {
    /// Whether the plane and every curve are read.
    pub(crate) fn is_solved(&self) -> bool {
        self.plane.is_some()
            && !self.entities_unprojected
            && self
                .entities
                .iter()
                .all(|entity| matches!(entity.content, SketchEntityContent::Solved(_)))
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SketchEntityRecord {
    pub(crate) id: SketchEntityId,
    pub(crate) content: SketchEntityContent,
    pub(crate) roles: Vec<(SketchEntityId, SketchVertexRole)>,
    pub(crate) native_ref: Option<String>,
    pub(crate) source_offset: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum SketchEntityContent {
    Native(SketchEntityKind),
    Solved(PlanarCurve),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SketchEntityKind {
    PointGroup,
    CoordinatePair,
    FixedPoint,
}

impl SketchEntityKind {
    pub(crate) const fn name(self) -> &'static str {
        match self {
            Self::PointGroup => "nx-point-group",
            Self::CoordinatePair => "nx-coordinate-pair",
            Self::FixedPoint => "nx-fixed-point",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ArrangementRecord {
    pub(crate) id: ArrangementId,
    pub(crate) name: String,
    pub(crate) native_ref: String,
    pub(crate) active_use: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ResultState {
    pub(crate) feature: FeatureId,
    pub(crate) members: ResultMembers,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct ResultMembers {
    pub(crate) faces: Vec<NonBlankString>,
    pub(crate) edges: Vec<NonBlankString>,
    pub(crate) vertices: Vec<NonBlankString>,
}
