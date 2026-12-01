// SPDX-License-Identifier: Apache-2.0
//! One feature's operation, as its record states it.
//!
//! Each arm names an operation kind. Its fields are the operands in their
//! roles. [`Operation::resolve`] is the one body-resolution pass.

use std::collections::{HashMap, HashSet};

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::features::geometry::{FeatureDirection3, FinitePoint3, FiniteVector3};
use cadmpeg_ir::features::FeatureId;
use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::{
    Angle, Length, NonNegativeLength, NonZeroLength, PositiveAngle, PositiveLength, SlopeAngle,
};
use cadmpeg_ir::sketches::{SketchEntityId, SketchId};
use cadmpeg_ir::units::UnitVector3;

use super::maps::{BodyOperand, ProfileRead};

pub(crate) mod operands;

use operands::{Bend, ChamferSize, EdgeRead, FaceRead, FilletSet, Hole, PlateSide};

/// Join, cut, or intersection of two existing bodies.
#[derive(Clone, Copy)]
pub(crate) enum CombineOp {
    Cut,
    Join,
    Intersect,
}

/// Boolean effect of a profile feature, including a new body.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BodyBoolean {
    NewBody,
    Cut,
    Join,
    Intersect,
}

/// Side a trim keeps. Unread is the record's own "not read", not a default.
#[derive(Clone, Copy)]
pub(crate) enum TrimSide {
    Unread,
    Forward,
    Reverse,
}

/// Where an extrusion plane came from.
#[derive(Clone, Copy)]
pub(crate) enum PlaneSource {
    WorkPlane,
    WorkPoint,
    FaceSurface,
}

/// A plane the record names, with the frame it resolved.
/// A plane with a direction in it.
#[derive(Clone, Copy)]
pub(crate) struct PlaneFrame {
    pub(crate) origin: FinitePoint3,
    pub(crate) normal: FeatureDirection3,
    pub(crate) u_axis: FeatureDirection3,
}

impl PlaneFrame {
    /// The plane at `origin`, where the origin is finite and both directions
    /// have a length.
    pub(crate) fn new(origin: Point3, normal: Vector3, u_axis: Vector3) -> Option<Self> {
        Some(Self {
            origin: FinitePoint3::new(origin)?,
            normal: FeatureDirection3::new(normal)?,
            u_axis: FeatureDirection3::new(u_axis)?,
        })
    }
}

#[derive(Clone)]
pub(crate) struct PlaneTarget {
    pub(crate) plane: PlaneFrame,
    pub(crate) native: NonBlankString,
    pub(crate) source: PlaneSource,
}

/// Where one side of an extrusion stops.
#[derive(Clone)]
pub(crate) enum Termination {
    ToFirst,
    Unread,
    Blind(NonZeroLength),
    ThroughAll,
    ThroughNext,
    ToPlane(PlaneTarget),
    ToFace { native: String },
}

/// One extrusion side: where it stops, and the draft the record stores.
#[derive(Clone)]
pub(crate) struct Side {
    pub(crate) termination: Termination,
    pub(crate) draft: Option<SlopeAngle>,
}

/// How far an extrusion travels.
#[derive(Clone)]
pub(crate) enum Extent {
    One(Side),
    Two { first: Side, second: Side },
    Symmetric(Side),
}

/// Where an extrusion starts.
#[derive(Clone)]
pub(crate) enum ExtrudeOrigin {
    ProfilePlane,
    Plane(PlaneTarget),
}

/// One pattern seed.
#[derive(Clone)]
pub(crate) enum Seed {
    Feature(FeatureId),
    Bodies(BodyOperand),
}

/// The second direction of a rectangular pattern.
#[derive(Clone)]
pub(crate) struct LinearAxis {
    pub(crate) direction: FeatureDirection3,
    pub(crate) spacing: PositiveLength,
    pub(crate) count: u32,
    pub(crate) symmetric: bool,
}

/// How a pattern repeats its seeds.
#[derive(Clone)]
pub(crate) enum PatternLaw {
    Linear {
        direction: Option<FeatureDirection3>,
        spacing: PositiveLength,
        count: u32,
        symmetric: bool,
        second: Option<LinearAxis>,
        omitted: Vec<[u32; 2]>,
    },
    Mirror {
        origin: FinitePoint3,
        normal: FeatureDirection3,
    },
}

/// A sweep path the record names.
#[derive(Clone)]
pub(crate) enum PathRead {
    Native(String),
    Curves {
        sketch: SketchId,
        curves: Vec<SketchEntityId>,
    },
}

/// What partitions a body.
#[derive(Clone)]
pub(crate) enum SplitTool {
    Plane { plane: FeatureId },
    Surface { native: String },
}

/// The operation a feature record states.
#[derive(Clone)]
pub(crate) enum Operation {
    Combine {
        target: BodyOperand,
        tools: BodyOperand,
        op: CombineOp,
        keep_tools: bool,
    },
    Trim {
        targets: BodyOperand,
        tools: BodyOperand,
        keep: TrimSide,
    },
    TrimAtPlane {
        targets: BodyOperand,
        plane: FeatureId,
        keep: TrimSide,
    },
    SplitBody {
        targets: BodyOperand,
        tool: SplitTool,
        extend: Option<bool>,
    },
    SplitFace {
        targets: String,
        plane: FeatureId,
    },
    MoveBody {
        bodies: BodyOperand,
        translation: FiniteVector3,
        rotation: Option<Turn>,
        copies: u32,
    },
    Pattern {
        seeds: Vec<Seed>,
        law: PatternLaw,
    },
    Stitch {
        bodies: BodyOperand,
        gap: Option<PositiveLength>,
    },
    Extrude {
        profile: ProfileRead,
        direction: UnitVector3,
        origin: ExtrudeOrigin,
        extent: Box<Extent>,
        op: BodyBoolean,
        solid: bool,
    },
    Revolve {
        profile: ProfileRead,
        origin: FinitePoint3,
        direction: FeatureDirection3,
        angle: PositiveAngle,
        op: BodyBoolean,
        unread_control: bool,
    },
    Sweep {
        profile: ProfileRead,
        path: PathRead,
    },
    Loft {
        sections: Vec<ProfileRead>,
        op: BodyBoolean,
        solid: bool,
    },
    /// A contour flange. The thickness is on the right side of the profile.
    Contour {
        profile: ProfileRead,
        direction: UnitVector3,
        distance: PositiveLength,
        thickness: PositiveLength,
        inside_radius: NonNegativeLength,
        neutral: Option<cadmpeg_ir::scalar::FiniteReal>,
    },
    Fillet {
        sets: Vec<FilletSet>,
    },
    Chamfer {
        edges: EdgeRead,
        size: ChamferSize,
        flip: bool,
    },
    Shell {
        removed: FaceRead,
        thickness: PositiveLength,
    },
    Thicken {
        faces: FaceRead,
        thickness: PositiveLength,
    },
    OffsetFaces {
        faces: FaceRead,
        distance: Length,
    },
    MoveFaces {
        faces: FaceRead,
        direction: UnitVector3,
        distance: Length,
    },
    Hole(Box<Hole>),
    Thread {
        face: FaceRead,
        diameter: Option<PositiveLength>,
        pitch: Option<PositiveLength>,
        standard: Option<NonBlankString>,
        designation: Option<NonBlankString>,
    },
    /// Bodies reflected across a plane. The record does not say whether the
    /// source stays.
    MirrorBodies {
        source: BodyOperand,
        origin: FinitePoint3,
        normal: UnitVector3,
        /// The plane record, unless its work plane is a timeline dependency.
        plane: Option<String>,
    },
    /// A flat sheet-metal plate.
    Wall {
        profile: ProfileRead,
        thickness: PositiveLength,
        side: PlateSide,
    },
    /// A flat sheet-metal plate that attaches to edges of the existing sheet.
    AttachedPlate {
        profile: ProfileRead,
        thickness: PositiveLength,
        side: PlateSide,
        attachment: EdgeRead,
    },
    Bend(Box<Bend>),
    /// A corner of a bend that changes no body.
    Corner {
        bend: FeatureId,
    },
    Unfold {
        stationary: String,
        bends: String,
    },
    Refold,
    /// Stored bodies: the wrapper keys of the record, and the bodies they name.
    Stored {
        keys: Vec<String>,
        bodies: Vec<BodyId>,
    },
}

/// One axis-angle turn.
#[derive(Clone)]
pub(crate) struct Turn {
    pub(crate) origin: FinitePoint3,
    pub(crate) direction: FeatureDirection3,
    pub(crate) angle: Angle,
}

impl Operation {
    /// The edge operands of the record, in record order.
    pub(crate) fn edges(&self) -> Vec<&EdgeRead> {
        match self {
            Self::Fillet { sets } => sets.iter().map(|set| &set.edges).collect(),
            Self::Chamfer { edges, .. }
            | Self::AttachedPlate {
                attachment: edges, ..
            } => vec![edges],
            Self::Bend(bend) => vec![&bend.attachment],
            _ => Vec::new(),
        }
    }

    pub(crate) fn edges_mut(&mut self) -> Vec<&mut EdgeRead> {
        match self {
            Self::Fillet { sets } => sets.iter_mut().map(|set| &mut set.edges).collect(),
            Self::Chamfer { edges, .. }
            | Self::AttachedPlate {
                attachment: edges, ..
            } => vec![edges],
            Self::Bend(bend) => vec![&mut bend.attachment],
            _ => Vec::new(),
        }
    }

    /// The operand of a kind that selects faces of its input state.
    pub(crate) fn faces(&self) -> Option<&FaceRead> {
        match self {
            Self::Shell { removed: faces, .. }
            | Self::Thicken { faces, .. }
            | Self::OffsetFaces { faces, .. }
            | Self::MoveFaces { faces, .. }
            | Self::Thread { face: faces, .. } => Some(faces),
            _ => None,
        }
    }

    pub(crate) fn faces_mut(&mut self) -> Option<&mut FaceRead> {
        match self {
            Self::Shell { removed: faces, .. }
            | Self::Thicken { faces, .. }
            | Self::OffsetFaces { faces, .. }
            | Self::MoveFaces { faces, .. }
            | Self::Thread { face: faces, .. } => Some(faces),
            _ => None,
        }
    }

    /// Resolve body operands against the body map and earlier features.
    pub(crate) fn resolve(
        &mut self,
        bodies: &HashMap<String, BodyId>,
        earlier: &HashSet<String>,
        group: Option<&str>,
        qualified_target: bool,
    ) {
        match self {
            Self::Combine { target, tools, .. } => {
                let resolve = |bodies: &HashMap<String, BodyId>| {
                    let (mut target, mut tools) = (target.clone(), tools.clone());
                    target.resolve(bodies, Some(earlier), None);
                    tools.resolve(bodies, Some(earlier), group);
                    (target, tools)
                };
                let (mut named_target, mut named_tools) = resolve(bodies);
                // A body is not combined with itself.
                if named_target.shares_body(&named_tools) {
                    (named_target, named_tools) = resolve(&HashMap::new());
                }
                (*target, *tools) = (named_target, named_tools);
            }
            Self::Trim { targets, tools, .. } => {
                targets.resolve(bodies, Some(earlier), None);
                tools.resolve(bodies, None, None);
            }
            Self::TrimAtPlane { targets, .. } => targets.resolve(bodies, Some(earlier), None),
            Self::SplitBody { targets, .. } => {
                targets.resolve(bodies, qualified_target.then_some(earlier), None);
            }
            Self::MoveBody {
                bodies: operand, ..
            }
            | Self::MirrorBodies {
                source: operand, ..
            } => operand.resolve(bodies, None, None),
            Self::Pattern { seeds, .. } => {
                for seed in seeds {
                    if let Seed::Bodies(operand) = seed {
                        operand.resolve(bodies, None, None);
                    }
                }
            }
            Self::Stored {
                keys,
                bodies: stored,
            } => {
                stored.clear();
                for id in keys.iter().filter_map(|key| bodies.get(key)) {
                    if !stored.contains(id) {
                        stored.push(id.clone());
                    }
                }
            }
            Self::Stitch { .. }
            | Self::SplitFace { .. }
            | Self::Extrude { .. }
            | Self::Revolve { .. }
            | Self::Sweep { .. }
            | Self::Loft { .. }
            | Self::Contour { .. }
            | Self::Fillet { .. }
            | Self::Chamfer { .. }
            | Self::Shell { .. }
            | Self::Thicken { .. }
            | Self::OffsetFaces { .. }
            | Self::MoveFaces { .. }
            | Self::Hole(_)
            | Self::Thread { .. }
            | Self::Wall { .. }
            | Self::AttachedPlate { .. }
            | Self::Bend(_)
            | Self::Corner { .. }
            | Self::Unfold { .. }
            | Self::Refold => {}
        }
    }

    /// The design family used when the typed form cannot be built. `None` for
    /// stored bodies, whose typed form takes any record.
    pub(crate) fn family(&self) -> Option<cadmpeg_ir::design::feature::OperationFamily> {
        use cadmpeg_ir::design::feature::OperationFamily;
        Some(match self {
            Self::Combine { .. } => OperationFamily::Combine,
            Self::Trim { .. }
            | Self::TrimAtPlane { .. }
            | Self::SplitBody { .. }
            | Self::SplitFace { .. } => OperationFamily::Split,
            Self::MoveBody { .. } => OperationFamily::TransformBodies,
            Self::Pattern { .. } => OperationFamily::Pattern,
            Self::Stitch { .. } => OperationFamily::Knit,
            Self::Extrude { .. } => OperationFamily::Extrude,
            Self::Revolve { .. } => OperationFamily::Revolve,
            Self::Sweep { .. } => OperationFamily::Sweep,
            Self::Loft { .. } => OperationFamily::Loft,
            Self::Contour { .. } => OperationFamily::SheetMetal,
            Self::Fillet { .. } => OperationFamily::Fillet,
            Self::Chamfer { .. } => OperationFamily::Chamfer,
            Self::Shell { .. } => OperationFamily::Shell,
            Self::Thicken { .. } => OperationFamily::Thicken,
            Self::OffsetFaces { .. } => OperationFamily::Offset,
            Self::MoveFaces { .. } => OperationFamily::MoveFaces,
            Self::Hole(_) => OperationFamily::Hole,
            Self::Thread { .. } => OperationFamily::Thread,
            Self::MirrorBodies { .. } => OperationFamily::Pattern,
            Self::Wall { .. }
            | Self::AttachedPlate { .. }
            | Self::Bend(_)
            | Self::Corner { .. }
            | Self::Unfold { .. }
            | Self::Refold => OperationFamily::SheetMetal,
            Self::Stored { .. } => return None,
        })
    }

    /// Drop the draft or neutral factor a partial statement retries without.
    /// Returns whether the record held one.
    pub(crate) fn clear_partial(&mut self) -> bool {
        match self {
            Self::Extrude { extent, .. } => {
                let had = extent_has_draft(extent);
                clear_extent_draft(extent);
                had
            }
            Self::Contour { neutral, .. } => neutral.take().is_some(),
            _ => false,
        }
    }

    /// An operand the record holds that this decoder does not read.
    pub(crate) fn marks_unstated(&self) -> bool {
        matches!(
            self,
            Self::Revolve {
                unread_control: true,
                ..
            } | Self::Contour { .. }
                | Self::Shell { .. }
                | Self::Thicken { .. }
                | Self::Thread { .. }
                | Self::Unfold { .. }
                | Self::Refold
        )
    }

    pub(crate) fn needs_produced_before(&self) -> bool {
        matches!(
            self,
            Self::Combine { .. }
                | Self::Trim { .. }
                | Self::TrimAtPlane { .. }
                | Self::SplitBody { .. }
        )
    }

    /// Whether an extrusion profile or a surface-loft section stays a native
    /// selection.
    pub(crate) fn has_native_section(&self) -> bool {
        let native = |profile: &ProfileRead| matches!(profile, ProfileRead::Native(_));
        match self {
            Self::Extrude { profile, .. } => native(profile),
            Self::Loft {
                sections,
                solid: false,
                ..
            } => sections.iter().any(native),
            _ => false,
        }
    }

    /// The body operands of the record.
    pub(crate) fn body_operands(&self) -> Vec<&BodyOperand> {
        match self {
            Self::Combine { target, tools, .. }
            | Self::Trim {
                targets: target,
                tools,
                ..
            } => vec![target, tools],
            Self::TrimAtPlane {
                targets: bodies, ..
            }
            | Self::SplitBody {
                targets: bodies, ..
            }
            | Self::MoveBody { bodies, .. }
            | Self::MirrorBodies { source: bodies, .. }
            | Self::Stitch { bodies, .. } => vec![bodies],
            Self::Pattern { seeds, .. } => seeds
                .iter()
                .filter_map(|seed| match seed {
                    Seed::Bodies(bodies) => Some(bodies),
                    Seed::Feature(_) => None,
                })
                .collect(),
            _ => Vec::new(),
        }
    }

    /// The kind of the operation, as the feature-history-state arena names it.
    pub(crate) fn tag(&self, node: &super::node::Node) -> &'static str {
        use super::history_states::{BASE_TAG, DERIVED_TAG, LOFT_TAG, SPLIT_TAG};
        match self {
            Self::Combine { .. } => "combine",
            Self::Trim { .. } | Self::TrimAtPlane { .. } => "trim_bodies",
            Self::SplitBody { .. } => SPLIT_TAG,
            Self::SplitFace { .. } => "split_face",
            Self::MoveBody { .. } => "move_body",
            Self::MoveFaces { .. } => "move_face",
            Self::Pattern {
                law: PatternLaw::Linear { .. },
                ..
            } => "rectangular_pattern",
            Self::Pattern {
                law: PatternLaw::Mirror { .. },
                ..
            }
            | Self::MirrorBodies { .. } => "mirror",
            Self::Stitch { .. } => super::stitch::TAG,
            Self::Extrude { .. } => "extrude",
            Self::Revolve { .. } => "revolve",
            Self::Sweep { .. } => "sweep",
            Self::Loft { .. } => LOFT_TAG,
            Self::Contour { .. } => "sheet_metal_contour_flange",
            Self::Fillet { .. } => "fillet",
            Self::Chamfer { .. } => "chamfer",
            Self::Shell { .. } => "shell",
            Self::Thicken { .. } | Self::OffsetFaces { .. } => "thicken",
            Self::Hole(_) => "hole",
            Self::Thread { .. } => "thread",
            Self::Wall { .. } => "sheet_metal_face",
            Self::AttachedPlate { .. } => "sheet_metal_attached_plate",
            Self::Bend(_) => "sheet_metal_bend",
            Self::Corner { .. } => "sheet_metal_corner",
            Self::Unfold { .. } => "sheet_metal_unfold",
            Self::Refold => "sheet_metal_refold",
            Self::Stored { .. } if node.is_of(super::composite::CLASS_ID) => {
                super::composite::SOURCE_TAG
            }
            Self::Stored { .. } if node.is_of(super::derived::CLASS_ID) => DERIVED_TAG,
            Self::Stored { .. } => BASE_TAG,
        }
    }

    pub(crate) fn is_combine(&self) -> bool {
        matches!(self, Self::Combine { .. })
    }

    pub(crate) fn is_split_body(&self) -> bool {
        matches!(self, Self::SplitBody { .. })
    }

    /// The native name of a split-body target, for the history-state check.
    pub(crate) fn split_target_native(&self) -> Option<&str> {
        match self {
            Self::SplitBody { targets, .. } => targets.native_name(),
            _ => None,
        }
    }

    /// Datum planes this operation depends on.
    pub(crate) fn plane_dependencies(&self) -> Vec<FeatureId> {
        match self {
            Self::TrimAtPlane { plane, .. } | Self::SplitFace { plane, .. } => {
                vec![plane.clone()]
            }
            Self::SplitBody {
                tool: SplitTool::Plane { plane },
                ..
            } => vec![plane.clone()],
            _ => Vec::new(),
        }
    }
}

/// The operation records, keyed by the record id of their feature.
pub(crate) type Operations = std::collections::BTreeMap<String, Operation>;

/// No operation records. Design tests that build none pass this.
pub(crate) const NO_OPERATIONS: Operations = Operations::new();

fn extent_has_draft(extent: &Extent) -> bool {
    match extent {
        Extent::One(side) | Extent::Symmetric(side) => side.draft.is_some(),
        Extent::Two { first, second } => first.draft.is_some() || second.draft.is_some(),
    }
}

fn clear_extent_draft(extent: &mut Extent) {
    match extent {
        Extent::One(side) | Extent::Symmetric(side) => side.draft = None,
        Extent::Two { first, second } => {
            first.draft = None;
            second.draft = None;
        }
    }
}
