// SPDX-License-Identifier: Apache-2.0
//! The operations of an NX part's feature history, as the decoder reads them.
//!
//! An operation states each operand in the field of its role.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::ids::ArrangementId;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
use cadmpeg_ir::design::ops::dressup::StandardSize;
use cadmpeg_ir::ids::{BodyId, FaceId};
use cadmpeg_ir::scalar::{InteriorAngle, Length, NonZeroLength, PositiveLength};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::units::{FinitePoint3, NonzeroVector3};

use super::features::FeatureBooleanKind;

/// One labeled operation of the feature history.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Operation {
    pub(crate) id: FeatureId,
    /// The operation's stored label, which is its only stored name.
    pub(crate) label: String,
    /// The operation label record.
    pub(crate) native_ref: String,
    pub(crate) definition: Definition,
    /// The result bodies the operation record relates to it.
    pub(crate) outputs: Vec<BodyId>,
    /// Earlier operations that supply a body or construction used by this operation.
    pub(crate) parents: Vec<FeatureId>,
    pub(crate) uses: Vec<ParameterUse>,
}

/// One expression the operation consumes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ParameterUse {
    /// The parameter use record.
    pub(crate) id: String,
    /// The expression record the use names.
    pub(crate) expression: String,
}

/// What an operation does, with the operands the decoder reads of it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Definition {
    Block(Block),
    /// A sphere that makes a new body, recognized from the result body.
    Sphere(Sphere),
    /// A body-writing sphere whose construction is unread.
    UnreadSphere {
        mode: Option<PrimitiveMode>,
    },
    Cylinder {
        mode: Option<PrimitiveMode>,
    },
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
    Extrude(Extrude),
    Thicken {
        faces: FaceOperand,
        thickness: Option<PositiveLength>,
        side: Option<ThickenSide>,
    },
    Offset {
        faces: FaceOperand,
        distance: Option<Length>,
    },
    SymbolicThread(SymbolicThread),
    Thread,
    DetailedThread,
    /// Boundary geometry the operation stores, whose result bodies are
    /// resolved.
    StoredBrep,
    /// A body-writing boundary operation whose result bodies are not resolved.
    Brep,
    /// A captured result.
    Snapshot,
    Sketch(SketchRecord),
    /// A history record with no modeling relation.
    HistoryNode,
    EdgeBlend,
    FaceBlend,
    Datum(DatumKind),
    BridgeCurve,
    ProjectedCurve,
    /// A curve of two projected curve sections, with the expressions it
    /// consumes by name.
    CombinedProjection {
        parameters: BTreeMap<NonBlankString, String>,
    },
    IntersectionCurve,
    /// A line segment that a construction builds from references.
    AssociativeLine,
    /// The outlines of a text.
    TextCurve {
        content: NonBlankString,
        font: Option<NonBlankString>,
    },
    Loft,
    /// A revolution whose profile, axis and extent are unread.
    Revolve,
    /// A sweep whose profile and path are unread.
    Sweep,
    /// A ruled surface between two section strings whose inputs are unread.
    RuledSurface,
    /// A planar sheet bounded by one closed string whose boundary is unread.
    BoundedPlane,
    CurveMesh,
    FreeformSurface,
    Draft,
    FillHole,
    MoveFace,
    MoveObject,
    DeleteFace,
    MirrorFace,
    MirrorFeature,
    Subdivision,
    TopologyOptimization,
    Rib,
    Shell,
    ExtendSheet,
    Chamfer,
    Pattern,
    Hole(Hole),
    /// An operation whose label assigns no construction, with the expressions
    /// it consumes by name.
    Native {
        parameters: BTreeMap<NonBlankString, String>,
    },
}

impl Definition {
    /// The body operands.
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

/// A rectangular block.
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct Block {
    pub(crate) size: Option<BlockSize>,
    /// The proper rigid frame recognized from the result body.
    pub(crate) placement: Option<Transform>,
    pub(crate) new_body: bool,
}

/// The ordered dimension set of a block.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct BlockSize {
    pub(crate) values: [PositiveLength; 3],
    /// The expression record of each dimension.
    pub(crate) expressions: [String; 3],
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Sphere {
    pub(crate) center: FinitePoint3,
    pub(crate) radius: PositiveLength,
}

/// The Boolean mode a primitive's complete core stores.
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
    /// The construction profile record.
    pub(crate) profile: Option<String>,
    pub(crate) new_body: bool,
    pub(crate) form: Option<ExtrudeForm>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ExtrudeForm {
    Solid,
    Sheet,
}

/// The side of the thickened faces that the wall lies on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ThickenSide {
    /// Along the face normals.
    Outside,
    /// Against the face normals.
    Inside,
    Both,
}

/// A symbolic thread. `face` is the cylinder recognized at the construction
/// point.
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct SymbolicThread {
    pub(crate) face: FaceOperand,
    pub(crate) diameter: Option<PositiveLength>,
    pub(crate) pitch: Option<PositiveLength>,
    pub(crate) standard: Option<StandardSize>,
    /// The text of the mode frame.
    pub(crate) mode: Option<NonBlankString>,
}

/// The source a WAVE link's cache names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct WaveSource {
    /// The handle of the source face.
    pub(crate) face: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DatumKind {
    Plane,
    Axis,
    Point,
    CoordinateSystem,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Hole {
    pub(crate) head: HoleHead,
    pub(crate) near_chamfer: Option<HoleChamfer>,
    pub(crate) far_chamfer: Option<HoleChamfer>,
    pub(crate) diameter: Option<PositiveLength>,
    pub(crate) extent: Option<HoleExtent>,
    /// The positions recognized from the result body.
    pub(crate) positions: Vec<HolePosition>,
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

/// A chamfer the hole's template states.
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
    /// A line the hole lies on, with no drilling direction.
    Axis {
        origin: FinitePoint3,
        axis: NonzeroVector3,
    },
    /// The entry point and the drilling direction.
    Directed {
        position: FinitePoint3,
        direction: NonzeroVector3,
    },
}

/// A body operand. `native` is the operand's stored object indices.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum BodyOperand {
    Unread,
    Native(String),
    /// The feature input records of the bodies.
    Local {
        bodies: Vec<String>,
        native: String,
    },
    /// The object record of each body, with its current body.
    Resolved {
        bodies: Vec<(String, BodyId)>,
        native: String,
    },
}

impl BodyOperand {
    /// The operand with the input records `bodies`, or with only its object
    /// indices where the records do not name distinct bodies.
    pub(crate) fn local(bodies: Vec<String>, native: String) -> Self {
        let mut seen = BTreeSet::new();
        let named = !bodies.is_empty()
            && bodies
                .iter()
                .all(|body| !body.trim().is_empty() && seen.insert(body.as_str()));
        if named {
            Self::Local { bodies, native }
        } else {
            Self::Native(native)
        }
    }

    /// The operand with the current bodies `bodies`, or with only its object
    /// indices where they are not distinct bodies.
    pub(crate) fn resolved(bodies: Vec<(String, BodyId)>, native: String) -> Self {
        let mut seen = BTreeSet::new();
        if !bodies.is_empty() && bodies.iter().all(|(_, body)| seen.insert(body)) {
            Self::Resolved { bodies, native }
        } else {
            Self::Native(native)
        }
    }

    /// The bodies that the operand finds in the current geometry, each with
    /// its object record.
    pub(crate) fn current(&self) -> &[(String, BodyId)] {
        match self {
            Self::Unread | Self::Native(_) | Self::Local { .. } => &[],
            Self::Resolved { bodies, .. } => bodies,
        }
    }

    /// The number of bodies the operand names.
    pub(crate) fn known(&self) -> Option<usize> {
        match self {
            Self::Unread | Self::Native(_) => None,
            Self::Local { bodies, .. } => Some(bodies.len()),
            Self::Resolved { bodies, .. } => Some(bodies.len()),
        }
    }
}

/// A face operand recognized from the support surfaces of the result body.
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

/// The records of the feature history that the design layer is stated from.
#[derive(Debug, Default)]
pub(crate) struct History {
    /// The operations in construction order.
    pub(crate) operations: Vec<Operation>,
    pub(crate) arrangements: Vec<ArrangementRecord>,
    pub(crate) results: Vec<ResultState>,
    /// The Deltas stream ordinal and node index of each stored mark whose
    /// state is the current partition or holds no topology.
    pub(crate) redundant_marks: BTreeSet<(usize, u32)>,
    /// The lineage of each current entity, by identity, that several result
    /// GROUPs hold in an order the main line of its partition states.
    pub(crate) lineages: BTreeMap<String, EntityLineage>,
}

/// What each feature whose result GROUP holds a current entity did to it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct EntityLineage {
    /// The feature whose change creates the entity.
    pub(crate) maker: FeatureId,
    /// The later features that take the entity into their results, in
    /// main-line order.
    pub(crate) modifiers: Vec<FeatureId>,
    /// The earlier features whose results collect the entity.
    pub(crate) collectors: BTreeSet<FeatureId>,
}

impl EntityLineage {
    /// Whether the lineage states the part of each of `features`.
    pub(crate) fn accounts_for(&self, features: &BTreeSet<&FeatureId>) -> bool {
        features.iter().all(|&feature| {
            *feature == self.maker
                || self.modifiers.contains(feature)
                || self.collectors.contains(feature)
        })
    }
}

/// The decoded records of one `SKETCH` operation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SketchRecord {
    pub(crate) id: SketchId,
    /// The operation label record.
    pub(crate) native_ref: String,
    /// The entities in file order, empty where the decoder reads none.
    pub(crate) entities: Vec<SketchEntityRecord>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SketchEntityRecord {
    pub(crate) id: SketchEntityId,
    pub(crate) kind: SketchEntityKind,
    pub(crate) native_ref: String,
    pub(crate) source_offset: u64,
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

/// One NX arrangement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ArrangementRecord {
    pub(crate) id: ArrangementId,
    pub(crate) name: String,
    pub(crate) native_ref: String,
    /// The attribute use that names the arrangement as the active one.
    pub(crate) active_use: Option<String>,
}

/// The current members of the GROUPs that an operation's body writes name.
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
