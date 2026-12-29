// SPDX-License-Identifier: Apache-2.0
//! One feature's operation, as its record states it.
//!
//! Each arm names an operation kind. Its fields are the operands in their
//! roles. [`Operation::resolve`] is the one body-resolution pass.

use std::collections::{HashMap, HashSet};

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::UnitVector3;
use cadmpeg_ir::scalar::{
    Angle, Length, NonNegativeLength, NonZeroLength, PositiveAngle, PositiveLength, SlopeAngle,
};
use cadmpeg_ir::scalar::{FinitePoint3, FiniteVector3, NonzeroVector3};

use super::maps::{BodyOperand, ProfileRead};

pub(crate) mod operands;

use operands::{Bend, ChamferSize, EdgeRead, FaceRead, FilletSet, Hole, PlateSide};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BodyBoolean {
    NewBody,
    Cut,
    Join,
    Intersect,
}

impl BodyBoolean {
    pub(crate) fn from_code(code: u16) -> Option<Self> {
        Some(match code {
            1 => Self::NewBody,
            2 => Self::Cut,
            3 => Self::Join,
            4 => Self::Intersect,
            _ => return None,
        })
    }

    pub(crate) fn boolean_op(self) -> Option<cadmpeg_ir::design::options::BooleanOp> {
        use cadmpeg_ir::design::options::BooleanOp;
        match self {
            Self::NewBody => None,
            Self::Cut => Some(BooleanOp::Cut),
            Self::Join => Some(BooleanOp::Join),
            Self::Intersect => Some(BooleanOp::Intersect),
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) enum TrimSide {
    Unread,
    Forward,
    Reverse,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum PatchRead {
    Profile(ProfileRead),
    Loop(Vec<SketchEntityId>),
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum PlaneSource {
    WorkPlane,
    WorkPoint,
    FaceSurface,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct PlaneFrame {
    pub(crate) origin: FinitePoint3,
    pub(crate) normal: UnitVector3,
    pub(crate) u_axis: UnitVector3,
}

impl PlaneFrame {
    pub(crate) fn new(origin: Point3, normal: Vector3, u_axis: Vector3) -> Option<Self> {
        let unit = |axis| UnitVector3::normalized_nonzero(NonzeroVector3::new(axis)?.into());
        Some(Self {
            origin: FinitePoint3::new(origin)?,
            normal: unit(normal)?,
            u_axis: unit(u_axis)?,
        })
    }
}

#[derive(Clone, PartialEq, Debug)]
pub(crate) struct PlaneTarget {
    pub(crate) plane: PlaneFrame,
    pub(crate) native: NonBlankString,
    pub(crate) source: PlaneSource,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum FaceSelection {
    Surface,
    Item,
}

#[derive(Clone, PartialEq, Debug)]
pub(crate) enum Termination {
    ToFirst,
    Unread,
    Blind(NonZeroLength),
    ThroughAll,
    ToPlane(PlaneTarget),
    JoinedFace(FaceRead),
    ToFace {
        native: String,
        source: FaceSelection,
    },
}

#[derive(Clone, PartialEq, Debug)]
pub(crate) struct Side {
    pub(crate) termination: Termination,
    pub(crate) draft: Option<SlopeAngle>,
}

#[derive(Clone, PartialEq, Debug)]
pub(crate) enum Extent {
    One(Side),
    Two { first: Side, second: Side },
    Symmetric(Side),
}

#[derive(Clone, PartialEq, Debug)]
pub(crate) enum ExtrudeOrigin {
    ProfilePlane,
    Plane(PlaneTarget),
}

#[derive(Clone, PartialEq, Debug)]
pub(crate) enum DraftHold {
    Edges(EdgeRead),
    Plane(PlaneTarget),
    Face { native: String },
}

#[derive(Clone)]
pub(crate) enum Seed {
    Feature(FeatureId),
    Bodies(BodyOperand),
}

#[derive(Clone)]
pub(crate) struct LinearAxis {
    pub(crate) direction: NonzeroVector3,
    pub(crate) spacing: PositiveLength,
    pub(crate) count: u32,
    pub(crate) count_parameter: Option<cadmpeg_ir::design::ids::ParameterId>,
    pub(crate) symmetric: bool,
    pub(crate) whole_length: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct MirrorPlane {
    pub(crate) origin: FinitePoint3,
    pub(crate) normal: UnitVector3,
    pub(crate) record: String,
}

#[derive(Clone)]
pub(crate) enum PatternLaw {
    Linear {
        direction: Option<NonzeroVector3>,
        spacing: PositiveLength,
        count: u32,
        count_parameter: Option<cadmpeg_ir::design::ids::ParameterId>,
        symmetric: bool,
        second: Option<LinearAxis>,
        omitted: Vec<[u32; 2]>,
        whole_length: bool,
    },
    Mirror(MirrorPlane),
    Circular {
        origin: FinitePoint3,
        direction: NonzeroVector3,
        angle: Angle,
        count: u32,
        count_parameter: Option<cadmpeg_ir::design::ids::ParameterId>,
        step: bool,
        omitted: Vec<u32>,
    },
}

#[derive(Clone)]
pub(crate) enum PathRead {
    Native(String),
    Curves {
        curves: Vec<SketchEntityId>,
    },
    Wire {
        native: String,
        edges: Vec<WireEdge>,
    },
}

#[derive(Clone)]
pub(crate) struct WireEdge {
    pub(crate) name: i64,
    pub(crate) geometry: crate::feature::edge_selection::geometry::EdgeGeometry,
}

#[derive(Clone)]
pub(crate) enum SplitTool {
    Plane {
        plane: FeatureId,
    },
    Surface {
        native: String,
    },
    Sketch {
        native: String,
        curves: Vec<cadmpeg_ir::design::ids::SketchEntityId>,
    },
}

#[derive(Clone)]
pub(crate) enum SplitFaceTool {
    Plane {
        plane: FeatureId,
    },
    Sketch {
        native: String,
        curves: Vec<cadmpeg_ir::design::ids::SketchEntityId>,
    },
}

#[derive(Clone)]
pub(crate) enum Operation {
    Combine {
        target: BodyOperand,
        tools: BodyOperand,
        op: cadmpeg_ir::design::options::BooleanOp,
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
    TrimAtSketch {
        targets: BodyOperand,
        native: String,
        curves: Vec<cadmpeg_ir::design::ids::SketchEntityId>,
        keep: TrimSide,
    },
    SplitBody {
        targets: BodyOperand,
        tool: SplitTool,
        extend: Option<bool>,
    },
    SplitFace {
        targets: String,
        tool: SplitFaceTool,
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
    Patch {
        bounds: PatchRead,
    },
    Extrude {
        profile_normal: Option<bool>,
        profile: ProfileRead,
        direction: UnitVector3,
        origin: ExtrudeOrigin,
        extent: Box<Extent>,
        op: BodyBoolean,
        solid: bool,
        bodies: BodyOperand,
    },
    Coil {
        profile: ProfileRead,
        helix: Box<cadmpeg_ir::design::ops::swept::Helix>,
        op: BodyBoolean,
        options: cadmpeg_ir::design::options::NativeOptions,
    },
    Revolve {
        profile: ProfileRead,
        origin: FinitePoint3,
        direction: NonzeroVector3,
        angle: PositiveAngle,
        symmetric: bool,
        op: BodyBoolean,
        unread_control: bool,
    },
    Sweep {
        profile: ProfileRead,
        path: PathRead,
        op: BodyBoolean,
    },
    Loft {
        sections: Vec<ProfileRead>,
        op: BodyBoolean,
        solid: bool,
    },
    Contour {
        profile: ProfileRead,
        direction: UnitVector3,
        distance: PositiveLength,
        thickness: PositiveLength,
        inside_radius: NonNegativeLength,
        neutral: Option<cadmpeg_ir::scalar::FiniteReal>,
        attachment: Option<operands::ContourAttachment>,
        side: operands::PlateSide,
    },
    Fillet {
        sets: Vec<FilletSet>,
    },
    Chamfer {
        edges: EdgeRead,
        size: ChamferSize,
        flip: bool,
    },
    Draft {
        faces: FaceRead,
        hold: DraftHold,
        pull: UnitVector3,
        angle: SlopeAngle,
    },
    Shell {
        direction: Option<u16>,
        overrides: Vec<(FaceRead, PositiveLength, String)>,
        removed: FaceRead,
        thickness: PositiveLength,
    },
    Thicken {
        controls: Option<(Option<u16>, u16)>,
        faces: FaceRead,
        thickness: PositiveLength,
    },
    OffsetFaces {
        unread_controls: bool,
        faces: FaceRead,
        distance: Length,
    },
    DeleteFaces {
        faces: FaceRead,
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
        decimal_comma_assumed: bool,
    },
    MirrorBodies {
        source: BodyOperand,
        plane: MirrorPlane,
    },
    Wall {
        profile: ProfileRead,
        thickness: PositiveLength,
        side: PlateSide,
    },
    WallWithUnreadAttachment {
        profile: ProfileRead,
        thickness: PositiveLength,
        side: Option<PlateSide>,
        attachment: String,
        selection: Option<EdgeRead>,
    },
    BendWithUnreadLine {
        native: String,
        inside_radius: NonNegativeLength,
        plate: Option<operands::UnattachedPlate>,
        controls: Option<operands::BendControls>,
    },
    UnchangedBend {
        plate: operands::UnattachedPlate,
        inside_radius: NonNegativeLength,
        controls: Option<operands::BendControls>,
    },
    AttachedPlate {
        profile: ProfileRead,
        thickness: PositiveLength,
        side: PlateSide,
        attachment: EdgeRead,
    },
    Bend(Box<Bend>),
    CornerSeam {
        edges: EdgeRead,
        seam: Option<Box<operands::SeamRead>>,
    },
    Corner {
        bend: FeatureId,
    },
    Unfold {
        stationary: String,
        bends: String,
    },
    Refold,
    Stored {
        keys: Vec<String>,
        bodies: Vec<BodyId>,
    },
}

#[derive(Clone)]
pub(crate) struct Turn {
    pub(crate) origin: FinitePoint3,
    pub(crate) direction: NonzeroVector3,
    pub(crate) angle: Angle,
}

impl Operation {
    pub(crate) fn edges(&self) -> Vec<&EdgeRead> {
        match self {
            Self::Fillet { sets } => sets.iter().map(|set| &set.edges).collect(),
            Self::Chamfer { edges, .. }
            | Self::Draft {
                hold: DraftHold::Edges(edges),
                ..
            }
            | Self::AttachedPlate {
                attachment: edges, ..
            }
            | Self::WallWithUnreadAttachment {
                selection: Some(edges),
                ..
            } => vec![edges],
            Self::Bend(bend) => vec![&bend.attachment],
            _ => Vec::new(),
        }
    }

    pub(crate) fn edges_mut(&mut self) -> Vec<&mut EdgeRead> {
        match self {
            Self::Fillet { sets } => sets.iter_mut().map(|set| &mut set.edges).collect(),
            Self::Chamfer { edges, .. }
            | Self::Draft {
                hold: DraftHold::Edges(edges),
                ..
            }
            | Self::AttachedPlate {
                attachment: edges, ..
            }
            | Self::WallWithUnreadAttachment {
                selection: Some(edges),
                ..
            } => vec![edges],
            Self::Bend(bend) => vec![&mut bend.attachment],
            _ => Vec::new(),
        }
    }

    pub(crate) fn faces(&self) -> Option<&FaceRead> {
        match self {
            Self::Shell { removed: faces, .. }
            | Self::Thicken { faces, .. }
            | Self::OffsetFaces { faces, .. }
            | Self::DeleteFaces { faces }
            | Self::MoveFaces { faces, .. }
            | Self::Draft { faces, .. }
            | Self::Thread { face: faces, .. } => Some(faces),
            _ => None,
        }
    }

    pub(crate) fn all_faces(&self) -> Vec<&FaceRead> {
        let mut faces: Vec<_> = self.faces().into_iter().collect();
        if let Self::Shell { overrides, .. } = self {
            faces.extend(overrides.iter().map(|(faces, _, _)| faces));
        }
        if let Self::Extrude { extent, .. } = self {
            let sides = match extent.as_ref() {
                Extent::One(side) | Extent::Symmetric(side) => vec![side],
                Extent::Two { first, second } => vec![first, second],
            };
            faces.extend(
                sides
                    .into_iter()
                    .filter_map(|side| match &side.termination {
                        Termination::JoinedFace(face) => Some(face),
                        _ => None,
                    }),
            );
        }
        faces
    }

    pub(crate) fn faces_mut(&mut self) -> Vec<&mut FaceRead> {
        match self {
            Self::Shell {
                removed, overrides, ..
            } => std::iter::once(removed)
                .chain(overrides.iter_mut().map(|(faces, _, _)| faces))
                .collect(),
            Self::Thicken { faces, .. }
            | Self::OffsetFaces { faces, .. }
            | Self::DeleteFaces { faces }
            | Self::MoveFaces { faces, .. }
            | Self::Draft { faces, .. }
            | Self::Thread { face: faces, .. } => vec![faces],
            _ => Vec::new(),
        }
    }

    pub(crate) fn resolves_bodies(&self, current_bodies: usize) -> bool {
        current_bodies > 1 || !matches!(self, Self::Extrude { .. })
    }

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
                if named_target.shares_body(&named_tools) {
                    (named_target, named_tools) = resolve(&HashMap::new());
                }
                (*target, *tools) = (named_target, named_tools);
            }
            Self::Trim { targets, tools, .. } => {
                targets.resolve(bodies, Some(earlier), None);
                tools.resolve(bodies, None, None);
            }
            Self::TrimAtPlane { targets, .. } | Self::TrimAtSketch { targets, .. } => {
                targets.resolve(bodies, Some(earlier), None);
            }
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
            Self::Extrude {
                op,
                bodies: operand,
                ..
            } => {
                if *op != BodyBoolean::NewBody {
                    operand.resolve(bodies, None, None);
                }
            }
            Self::Stitch { .. }
            | Self::Patch { .. }
            | Self::SplitFace { .. }
            | Self::Coil { .. }
            | Self::Revolve { .. }
            | Self::Sweep { .. }
            | Self::Loft { .. }
            | Self::Contour { .. }
            | Self::Fillet { .. }
            | Self::Chamfer { .. }
            | Self::Draft { .. }
            | Self::Shell { .. }
            | Self::Thicken { .. }
            | Self::OffsetFaces { .. }
            | Self::DeleteFaces { .. }
            | Self::MoveFaces { .. }
            | Self::Hole(_)
            | Self::Thread { .. }
            | Self::Wall { .. }
            | Self::WallWithUnreadAttachment { .. }
            | Self::BendWithUnreadLine { .. }
            | Self::UnchangedBend { .. }
            | Self::AttachedPlate { .. }
            | Self::Bend(_)
            | Self::CornerSeam { .. }
            | Self::Corner { .. }
            | Self::Unfold { .. }
            | Self::Refold => {}
        }
    }

    pub(crate) fn family(&self) -> Option<cadmpeg_ir::design::feature::OperationFamily> {
        use cadmpeg_ir::design::feature::OperationFamily;
        Some(match self {
            Self::Combine { .. } => OperationFamily::Combine,
            Self::Trim { .. }
            | Self::TrimAtPlane { .. }
            | Self::TrimAtSketch { .. }
            | Self::SplitBody { .. }
            | Self::SplitFace { .. } => OperationFamily::Split,
            Self::MoveBody { .. } => OperationFamily::TransformBodies,
            Self::Pattern { .. } => OperationFamily::Pattern,
            Self::Stitch { .. } => OperationFamily::Knit,
            Self::Patch { .. } => OperationFamily::Patch,
            Self::Extrude { .. } => OperationFamily::Extrude,
            Self::Coil { .. } => OperationFamily::HelicalSweep,
            Self::Revolve { .. } => OperationFamily::Revolve,
            Self::Sweep { .. } => OperationFamily::Sweep,
            Self::Loft { .. } => OperationFamily::Loft,
            Self::Contour { .. } => OperationFamily::SheetMetal,
            Self::Fillet { .. } => OperationFamily::Fillet,
            Self::Chamfer { .. } => OperationFamily::Chamfer,
            Self::Draft { .. } => OperationFamily::Draft,
            Self::Shell { .. } => OperationFamily::Shell,
            Self::Thicken { .. } => OperationFamily::Thicken,
            Self::OffsetFaces { .. } => OperationFamily::Offset,
            Self::DeleteFaces { .. } => OperationFamily::DeleteFaces,
            Self::MoveFaces { .. } => OperationFamily::MoveFaces,
            Self::Hole(_) => OperationFamily::Hole,
            Self::Thread { .. } => OperationFamily::Thread,
            Self::MirrorBodies { .. } => OperationFamily::Pattern,
            Self::Wall { .. }
            | Self::WallWithUnreadAttachment { .. }
            | Self::BendWithUnreadLine { .. }
            | Self::UnchangedBend { .. }
            | Self::AttachedPlate { .. }
            | Self::Bend(_)
            | Self::CornerSeam { .. }
            | Self::Corner { .. }
            | Self::Unfold { .. }
            | Self::Refold => OperationFamily::SheetMetal,
            Self::Stored { .. } => return None,
        })
    }

    pub(crate) fn marks_unstated(&self) -> bool {
        matches!(
            self,
            Self::Revolve {
                unread_control: true,
                ..
            } | Self::Contour { .. }
                | Self::WallWithUnreadAttachment { .. }
                | Self::BendWithUnreadLine { .. }
                | Self::Shell { .. }
                | Self::DeleteFaces { .. }
                | Self::Thicken { .. }
                | Self::OffsetFaces {
                    unread_controls: true,
                    ..
                }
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
                | Self::TrimAtSketch { .. }
                | Self::SplitBody { .. }
        )
    }

    pub(crate) fn has_native_section(&self) -> bool {
        let native = |profile: &ProfileRead| matches!(profile, ProfileRead::Native(_));
        match self {
            Self::Extrude { profile, .. } => native(profile),
            Self::Patch {
                bounds: PatchRead::Profile(profile),
            } => native(profile),
            Self::Patch {
                bounds: PatchRead::Loop(_),
            } => false,
            Self::Loft {
                sections,
                solid: false,
                ..
            } => sections.iter().any(native),
            _ => false,
        }
    }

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
            | Self::TrimAtSketch {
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

    pub(crate) fn tag(&self, node: &super::node::Node) -> &'static str {
        use super::history_states::{BASE_TAG, DERIVED_TAG, LOFT_TAG, SPLIT_TAG};
        match self {
            Self::Combine { .. } => "combine",
            Self::Trim { .. } | Self::TrimAtPlane { .. } | Self::TrimAtSketch { .. } => {
                "trim_bodies"
            }
            Self::SplitBody { .. } => SPLIT_TAG,
            Self::SplitFace { .. } => "split_face",
            Self::MoveBody { .. } => "move_body",
            Self::MoveFaces { .. } => "move_face",
            Self::DeleteFaces { .. } => "delete_face",
            Self::Pattern {
                law: PatternLaw::Linear { .. },
                ..
            } => "rectangular_pattern",
            Self::Pattern {
                law: PatternLaw::Mirror(_),
                ..
            }
            | Self::MirrorBodies { .. } => "mirror",
            Self::Pattern {
                law: PatternLaw::Circular { .. },
                ..
            } => "circular_pattern",
            Self::Stitch { .. } => super::stitch::TAG,
            Self::Patch { .. } => "boundary_patch",
            Self::Extrude { .. } => "extrude",
            Self::Coil { .. } => "helical_sweep",
            Self::Revolve { .. } => "revolve",
            Self::Sweep { .. } => "sweep",
            Self::Loft { .. } => LOFT_TAG,
            Self::Contour { .. } => "sheet_metal_contour_flange",
            Self::Fillet { .. } => "fillet",
            Self::Chamfer { .. } => "chamfer",
            Self::Draft { .. } => "face_draft",
            Self::Shell { .. } => "shell",
            Self::Thicken { .. } | Self::OffsetFaces { .. } => "thicken",
            Self::Hole(_) => "hole",
            Self::Thread { .. } => "thread",
            Self::Wall { .. } | Self::WallWithUnreadAttachment { .. } => "sheet_metal_face",
            Self::AttachedPlate { .. } => "sheet_metal_attached_plate",
            Self::Bend(_) | Self::BendWithUnreadLine { .. } | Self::UnchangedBend { .. } => {
                "sheet_metal_bend"
            }
            Self::CornerSeam { .. } => "sheet_metal_corner_seam",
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

    pub(crate) fn split_target_native(&self) -> Option<&str> {
        match self {
            Self::SplitBody { targets, .. } => targets.native_name(),
            _ => None,
        }
    }
}

pub(crate) type Operations = std::collections::BTreeMap<String, Operation>;

pub(crate) const NO_OPERATIONS: Operations = Operations::new();
