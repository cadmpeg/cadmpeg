// SPDX-License-Identifier: Apache-2.0
//! The operations of an NX part's feature history, as the decoder reads them.
//!
//! An operation states each operand in the field of its role. `arena` is the
//! copy of the operation that the model arenas hold.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::ids::ArrangementId;
use cadmpeg_ir::design::ops::dressup::StandardSize;
use cadmpeg_ir::features::geometry::{FeatureDirection3, FinitePoint3};
use cadmpeg_ir::features::parameters::ParameterValue;
use cadmpeg_ir::features::{FeatureContent, FeatureId, ParameterId};
use cadmpeg_ir::ids::{BodyId, FaceId, FeatureResultTopologyId};
use cadmpeg_ir::scalar::{InteriorAngle, Length, NonZeroLength, PositiveLength};
use cadmpeg_ir::sketches::{SketchEntityId, SketchId};
use cadmpeg_ir::transform::Transform;

use super::features::FeatureBooleanKind;

mod arena;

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
    pub(crate) uses: Vec<ParameterUse>,
    pub(crate) copy: ArenaCopy,
}

/// What only the arena copy of an operation holds.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct ArenaCopy {
    /// The place of the label in the construction order.
    pub(crate) position: u64,
    pub(crate) dependencies: Vec<FeatureId>,
    pub(crate) source_properties: BTreeMap<String, String>,
    pub(crate) source_content: FeatureContent,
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
    /// The outlines of a text.
    TextCurve {
        content: NonBlankString,
        font: Option<NonBlankString>,
    },
    Loft,
    CurveMesh,
    FreeformSurface,
    Draft,
    FillHole,
    MoveFace,
    MoveObject,
    DeleteFace,
    MirrorFace,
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
        axis: FeatureDirection3,
    },
    /// The entry point and the drilling direction.
    Directed {
        position: FinitePoint3,
        direction: FeatureDirection3,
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
    /// The expression tables of the part, in file order.
    pub(crate) tables: Vec<EquationTable>,
    /// The expressions of the tables, each table in dependency order.
    pub(crate) parameters: Vec<ExpressionParameter>,
    pub(crate) initial: Option<InitialBodies>,
}

impl History {
    /// The ordinal of the initial bodies, which follow the expression tables.
    pub(crate) fn initial_ordinal(&self) -> u64 {
        cadmpeg_core::decode::u64_from_index(self.tables.len())
    }

    /// The ordinal of the first operation.
    pub(crate) fn first_ordinal(&self) -> u64 {
        self.initial_ordinal() + u64::from(self.initial.is_some())
    }
}

/// One expression table of the part.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct EquationTable {
    pub(crate) id: FeatureId,
    pub(crate) parameters: Vec<ParameterId>,
}

/// One expression of a table.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ExpressionParameter {
    pub(crate) id: ParameterId,
    /// The table of the expression.
    pub(crate) owner: FeatureId,
    /// The place of the expression in its table.
    pub(crate) ordinal: u32,
    pub(crate) name: String,
    pub(crate) expression: String,
    pub(crate) value: Option<ParameterValue>,
    pub(crate) dependencies: Vec<ParameterId>,
    pub(crate) properties: BTreeMap<NonBlankString, String>,
    /// The expression record.
    pub(crate) native_ref: String,
}

/// The bodies of the part when the replay of its operations begins.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct InitialBodies {
    pub(crate) id: FeatureId,
    /// The bodies that no operation makes.
    pub(crate) bodies: Vec<BodyId>,
    /// The segment binding records of the bodies.
    pub(crate) bindings: Vec<String>,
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

/// The result state an operation's body write names: the bodies it states and
/// the current members of their GROUPs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ResultState {
    pub(crate) id: FeatureResultTopologyId,
    pub(crate) feature: FeatureId,
    pub(crate) bodies: Vec<NonBlankString>,
    pub(crate) members: ResultMembers,
    pub(crate) native_ref: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct ResultMembers {
    pub(crate) faces: Vec<NonBlankString>,
    pub(crate) edges: Vec<NonBlankString>,
    pub(crate) vertices: Vec<NonBlankString>,
}
