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
use cadmpeg_ir::scalar::{
    Angle, Length, NonNegativeLength, NonZeroLength, PositiveAngle, PositiveLength, SlopeAngle,
};
use cadmpeg_ir::units::UnitVector3;
use cadmpeg_ir::units::{FinitePoint3, FiniteVector3, NonzeroVector3};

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

impl BodyBoolean {
    /// The operation that a part-operation code states.
    pub(crate) fn from_code(code: u16) -> Option<Self> {
        Some(match code {
            1 => Self::NewBody,
            2 => Self::Cut,
            3 => Self::Join,
            4 => Self::Intersect,
            _ => return None,
        })
    }
}

/// Side a trim keeps. Unread is the record's own "not read", not a default.
#[derive(Clone, Copy)]
pub(crate) enum TrimSide {
    Unread,
    Forward,
    Reverse,
}

/// Where an extrusion plane came from.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum PlaneSource {
    WorkPlane,
    WorkPoint,
    FaceSurface,
}

/// A plane the record names, with the frame it resolved.
/// A plane with a direction in it.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct PlaneFrame {
    pub(crate) origin: FinitePoint3,
    pub(crate) normal: UnitVector3,
    pub(crate) u_axis: UnitVector3,
}

impl PlaneFrame {
    /// The plane at `origin`, its directions normalized, where the origin is
    /// finite and both directions have a length.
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

/// The stored record that names a face termination.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum FaceSelection {
    /// A parametric surface record whose class parameters do not identify the
    /// selected face.
    Surface,
    /// A face item that names the selected face by its stored selector.
    Item,
}

/// Where one side of an extrusion stops.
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

/// One extrusion side: where it stops, and the draft the record stores.
#[derive(Clone, PartialEq, Debug)]
pub(crate) struct Side {
    pub(crate) termination: Termination,
    pub(crate) draft: Option<SlopeAngle>,
}

/// How far an extrusion travels.
#[derive(Clone, PartialEq, Debug)]
pub(crate) enum Extent {
    One(Side),
    Two { first: Side, second: Side },
    Symmetric(Side),
}

/// Where an extrusion starts.
#[derive(Clone, PartialEq, Debug)]
pub(crate) enum ExtrudeOrigin {
    ProfilePlane,
    Plane(PlaneTarget),
}

/// What a face draft leaves in place.
#[derive(Clone, PartialEq, Debug)]
pub(crate) enum DraftHold {
    /// Edges of the drafted faces.
    Edges(EdgeRead),
    /// The plane that the drafted faces turn about.
    Plane(PlaneTarget),
    /// A model face, named by its face item. The record does not say whether
    /// it is a fixed plane or a parting tool.
    Face { native: String },
}

/// One pattern seed.
#[derive(Clone)]
pub(crate) enum Seed {
    Feature(FeatureId),
    Bodies(BodyOperand),
}

/// One direction of a rectangular pattern.
#[derive(Clone)]
pub(crate) struct LinearAxis {
    pub(crate) direction: NonzeroVector3,
    /// The distance from one instance to the next, or the distance from the
    /// first instance to the last where `whole_length` is true.
    pub(crate) spacing: PositiveLength,
    pub(crate) count: u32,
    /// The parameter that drives `count`, where the record binds one.
    pub(crate) count_parameter: Option<cadmpeg_ir::design::ids::ParameterId>,
    pub(crate) symmetric: bool,
    /// The stored spacing is the distance from the first instance to the last.
    pub(crate) whole_length: bool,
}

/// The plane of a mirror, in the part coordinate system.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct MirrorPlane {
    pub(crate) origin: FinitePoint3,
    pub(crate) normal: UnitVector3,
    /// The plane record.
    pub(crate) record: String,
}

/// How a pattern repeats its seeds.
#[derive(Clone)]
pub(crate) enum PatternLaw {
    Linear {
        direction: Option<NonzeroVector3>,
        /// The distance from one instance to the next along `direction`, or the
        /// distance from the first instance to the last where `whole_length` is
        /// true.
        spacing: PositiveLength,
        count: u32,
        /// The parameter that drives `count` along `direction`, where the
        /// record binds one.
        count_parameter: Option<cadmpeg_ir::design::ids::ParameterId>,
        symmetric: bool,
        second: Option<LinearAxis>,
        omitted: Vec<[u32; 2]>,
        /// The stored `spacing` is the distance from the first instance to the
        /// last.
        whole_length: bool,
    },
    Mirror(MirrorPlane),
    Circular {
        origin: FinitePoint3,
        direction: NonzeroVector3,
        /// The angle the record states: the whole angle of the run, or the
        /// step from one instance to the next when `step` is set.
        angle: Angle,
        count: u32,
        /// The parameter that drives the count.
        count_parameter: Option<cadmpeg_ir::design::ids::ParameterId>,
        step: bool,
        /// The copies the pattern does not make, counted from zero along the
        /// ring.
        omitted: Vec<u32>,
    },
}

/// A sweep path the record names.
#[derive(Clone)]
pub(crate) enum PathRead {
    Native(String),
    Curves {
        curves: Vec<SketchEntityId>,
    },
    /// The stored wire edges, each a straight line, in chain order from the
    /// first end of the path. They join no sketch curve.
    Wire {
        native: String,
        edges: Vec<WireEdge>,
    },
}

/// One straight edge of a stored sweep path wire, run from its start to its
/// end along the path.
#[derive(Clone)]
pub(crate) struct WireEdge {
    pub(crate) name: i64,
    pub(crate) geometry: crate::feature::edge_selection::geometry::EdgeGeometry,
}

/// What partitions a body.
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

/// What divides selected faces.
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
    /// A sheet that fills the profile.
    Patch {
        profile: ProfileRead,
    },
    Extrude {
        profile_normal: Option<bool>,
        profile: ProfileRead,
        direction: UnitVector3,
        origin: ExtrudeOrigin,
        extent: Box<Extent>,
        op: BodyBoolean,
        solid: bool,
        /// The bodies the result collection names: the body a new body makes,
        /// or the bodies a cut, join, or intersection changes.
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
    /// A contour flange. A forward `side` puts the thickness on the right side
    /// of the profile.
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
    /// Faces tilted by `angle` about what `hold` leaves in place.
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
        controls: Option<(u16, u16)>,
        faces: FaceRead,
        thickness: PositiveLength,
    },
    OffsetFaces {
        unread_controls: bool,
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
        plane: MirrorPlane,
    },
    /// A flat sheet-metal plate.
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
        /// The plate of the wall that the bend joins to the sheet.
        plate: Option<operands::UnattachedPlate>,
        /// The bend's own relief and transition.
        controls: Option<operands::BendControls>,
    },
    /// A flat sheet-metal plate that attaches to edges of the existing sheet.
    AttachedPlate {
        profile: ProfileRead,
        thickness: PositiveLength,
        side: PlateSide,
        attachment: EdgeRead,
    },
    Bend(Box<Bend>),
    /// A separate Corner Seam. `seam` is set for two resolved edges and a
    /// seam reading.
    CornerSeam {
        edges: EdgeRead,
        seam: Option<Box<operands::SeamRead>>,
    },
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
    pub(crate) direction: NonzeroVector3,
    pub(crate) angle: Angle,
}

impl Operation {
    /// The edge operands of the record, in record order.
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

    /// The operand of a kind that selects faces of its input state.
    pub(crate) fn faces(&self) -> Option<&FaceRead> {
        match self {
            Self::Shell { removed: faces, .. }
            | Self::Thicken { faces, .. }
            | Self::OffsetFaces { faces, .. }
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
            | Self::MoveFaces { faces, .. }
            | Self::Draft { faces, .. }
            | Self::Thread { face: faces, .. } => vec![faces],
            _ => Vec::new(),
        }
    }

    /// Whether the reader resolves an operation's body operands against the
    /// current bodies. An extrusion's result collection names the bodies a
    /// cut, join, or intersection changes, and the reader states them as
    /// targets only where the current state holds several bodies: with one
    /// body the list names no choice, and the targets stay unread.
    pub(crate) fn resolves_bodies(&self, current_bodies: usize) -> bool {
        current_bodies > 1 || !matches!(self, Self::Extrude { .. })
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
            // A new body's list names the body it makes, which the result
            // states; the other operations name the bodies they change.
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
            | Self::MoveFaces { .. }
            | Self::Hole(_)
            | Self::Thread { .. }
            | Self::Wall { .. }
            | Self::WallWithUnreadAttachment { .. }
            | Self::BendWithUnreadLine { .. }
            | Self::AttachedPlate { .. }
            | Self::Bend(_)
            | Self::CornerSeam { .. }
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
            Self::MoveFaces { .. } => OperationFamily::MoveFaces,
            Self::Hole(_) => OperationFamily::Hole,
            Self::Thread { .. } => OperationFamily::Thread,
            Self::MirrorBodies { .. } => OperationFamily::Pattern,
            Self::Wall { .. }
            | Self::WallWithUnreadAttachment { .. }
            | Self::BendWithUnreadLine { .. }
            | Self::AttachedPlate { .. }
            | Self::Bend(_)
            | Self::CornerSeam { .. }
            | Self::Corner { .. }
            | Self::Unfold { .. }
            | Self::Refold => OperationFamily::SheetMetal,
            Self::Stored { .. } => return None,
        })
    }

    /// An operand the record holds that this decoder does not read.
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

    /// Whether an extrusion profile or a surface-loft section stays a native
    /// selection.
    pub(crate) fn has_native_section(&self) -> bool {
        let native = |profile: &ProfileRead| matches!(profile, ProfileRead::Native(_));
        match self {
            Self::Extrude { profile, .. } | Self::Patch { profile } => native(profile),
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

    /// The kind of the operation, as the feature-history-state arena names it.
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
            Self::Bend(_) | Self::BendWithUnreadLine { .. } => "sheet_metal_bend",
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

    /// The native name of a split-body target, for the history-state check.
    pub(crate) fn split_target_native(&self) -> Option<&str> {
        match self {
            Self::SplitBody { targets, .. } => targets.native_name(),
            _ => None,
        }
    }
}

/// The operation records, keyed by the record id of their feature.
pub(crate) type Operations = std::collections::BTreeMap<String, Operation>;

/// No operation records. Design tests that build none pass this.
pub(crate) const NO_OPERATIONS: Operations = Operations::new();
