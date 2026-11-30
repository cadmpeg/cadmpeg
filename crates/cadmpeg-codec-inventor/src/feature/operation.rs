// SPDX-License-Identifier: Apache-2.0
//! One feature's operation, as its record states it.
//!
//! Each arm names an operation kind. Its fields are the operands in their
//! roles. [`Operation::arena`] copies the record into the v10 operation the
//! `SolidWorks` and Fusion writers still read. [`Operation::resolve`] is the
//! one body-resolution pass, and it runs before that copy is written.

use std::collections::{HashMap, HashSet};

use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::features::direct_edit::{AxisAngle, FaceMotion, SplitBodyTool, SplitFaceTool};
use cadmpeg_ir::features::extents::{
    AngularTermination, ExtrudeDirection, ExtrudeExtent, ExtrudeSide, ExtrudeStart,
    ExtrusionDirectionSource, LinearTermination, PlaneTargetSource,
};
use cadmpeg_ir::features::geometry::{
    FeatureDirection3, FeatureSupportPlaneFrame, FinitePoint3, FiniteVector3,
};
use cadmpeg_ir::features::operation_settings::{
    BodyTrimSide, BooleanKind, BooleanOp, CombineDestination,
};
use cadmpeg_ir::features::patterns::{
    LinearPatternDirection, PatternKind, PatternSeed, PatternTransform,
};
use cadmpeg_ir::features::profiles::{LoftSection, PathRef, ProfileRef};
use cadmpeg_ir::features::revolve::{RevolutionAxis, RevolveConstruction, RevolveExtent};
use cadmpeg_ir::features::selections::FaceSelection;
use cadmpeg_ir::features::sheet_metal::{
    SheetMetalContourFlangeConstruction, SheetMetalRefoldConstruction, SheetMetalUnfoldConstruction,
};
use cadmpeg_ir::features::sheet_metal_forms::SheetMetalCornerEffect;
use cadmpeg_ir::features::sweeps::{SolidSweepOperation, SweepSection, SweepShape};
use cadmpeg_ir::features::{
    CombineOperands, Feature, FeatureDefinition, FeatureId, FeatureOperation, SewBodySelection,
    TrimBodyOperands,
};
use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::scalar::{
    Angle, Length, NonNegativeLength, NonZeroLength, PositiveAngle, PositiveLength, SlopeAngle,
};
use cadmpeg_ir::sketches::{SketchEntityId, SketchId};
use cadmpeg_ir::units::UnitVector3;

use super::maps::{BodyDecision, BodyOperand, ProfileRead};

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
#[derive(Clone, Copy)]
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
#[derive(Clone)]
pub(crate) struct PlaneTarget {
    pub(crate) plane: FeatureSupportPlaneFrame,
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

/// Which side of an open profile the sheet thickness lies on.
#[derive(Clone, Copy)]
pub(crate) enum ContourSide {
    Centered,
    Left,
    Right,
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
    Contour {
        profile: ProfileRead,
        direction: UnitVector3,
        distance: PositiveLength,
        thickness: PositiveLength,
        inside_radius: NonNegativeLength,
        side: ContourSide,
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

/// One axis-angle turn. The v10 `AxisAngle` is rebuilt in [`Operation::arena`].
#[derive(Clone)]
pub(crate) struct Turn {
    pub(crate) origin: FinitePoint3,
    pub(crate) direction: FeatureDirection3,
    pub(crate) angle: Angle,
}

impl Operation {
    /// The v10 operation copied from this record. `None` when a checked
    /// constructor refuses the operands, which a reader treats as unread.
    pub(crate) fn arena(&self) -> Option<FeatureOperation> {
        Some(match self {
            Self::Combine {
                target,
                tools,
                op,
                keep_tools,
            } => FeatureOperation::Combine {
                operands: CombineOperands::new(target.arena()?, tools.arena()?)
                    .ok()?,
                op: match op {
                    CombineOp::Cut => BooleanKind::Cut,
                    CombineOp::Join => BooleanKind::Join,
                    CombineOp::Intersect => BooleanKind::Intersect,
                },
                keep_tools: *keep_tools,
                destination: CombineDestination::default(),
            },
            Self::Trim {
                targets,
                tools,
                keep,
            } => FeatureOperation::TrimBodies {
                operands: TrimBodyOperands::new(targets.arena()?, tools.arena()?).ok()?,
                keep: trim_side(*keep),
            },
            Self::TrimAtPlane {
                targets,
                plane,
                keep,
            } => FeatureOperation::TrimBodiesAtPlane {
                targets: targets.arena()?,
                plane: plane.clone(),
                keep: trim_side(*keep),
            },
            Self::SplitBody {
                targets,
                tool,
                extend,
            } => FeatureOperation::SplitBody {
                targets: targets.arena()?,
                tool: match tool {
                    SplitTool::Plane { plane } => SplitBodyTool::Plane {
                        plane: plane.clone(),
                    },
                    SplitTool::Surface { native } => {
                        SplitBodyTool::Faces(FaceSelection::Native(native.clone()))
                    }
                },
                extend_tool: *extend,
            },
            Self::SplitFace { targets, plane } => FeatureOperation::SplitFace {
                targets: FaceSelection::Native(targets.clone()),
                tool: SplitFaceTool::Plane {
                    plane: plane.clone(),
                },
                method: cadmpeg_ir::features::surfaces::SplitFaceMethod::default(),
            },
            Self::MoveBody {
                bodies,
                translation,
                rotation,
                copies,
            } => FeatureOperation::MoveBody {
                bodies: bodies.arena()?,
                translation: *translation,
                rotation: rotation.as_ref().map(|turn| AxisAngle {
                    origin: turn.origin,
                    direction: turn.direction,
                    angle: turn.angle,
                }),
                copies: *copies,
            },
            Self::Pattern { seeds, law } => FeatureOperation::Pattern {
                seeds: seeds
                    .iter()
                    .map(|seed| match seed {
                        Seed::Feature(id) => Some(PatternSeed::Feature(id.clone())),
                        Seed::Bodies(bodies) => Some(PatternSeed::Bodies(bodies.arena()?)),
                    })
                    .collect::<Option<_>>()?,
                pattern: PatternKind::new(match law {
                    PatternLaw::Linear {
                        direction,
                        spacing,
                        count,
                        symmetric,
                        second,
                        omitted,
                    } => PatternTransform::Linear {
                        direction: *direction,
                        spacing: *spacing,
                        count: *count,
                        symmetric: *symmetric,
                        second: second.as_ref().map(|axis| LinearPatternDirection {
                            direction: axis.direction,
                            spacing: axis.spacing,
                            count: axis.count,
                            symmetric: axis.symmetric,
                        }),
                        omitted_instances: omitted.clone(),
                    },
                    PatternLaw::Mirror { origin, normal } => PatternTransform::Mirror {
                        plane_origin: *origin,
                        plane_normal: *normal,
                    },
                })
                .ok()?,
            },
            Self::Stitch { bodies, gap } => FeatureOperation::SewBodies {
                bodies: SewBodySelection::try_from(bodies.arena()?).ok()?,
                gap_tolerance: *gap,
            },
            Self::Extrude {
                profile,
                direction,
                origin,
                extent,
                op,
                solid,
            } => FeatureOperation::Extrude {
                profile: ProfileRef::Planar(profile.arena_planar()?),
                direction: ExtrudeDirection::Explicit {
                    vector: FeatureDirection3::from(*direction),
                    source: Some(ExtrusionDirectionSource::Custom {}),
                },
                start: match origin {
                    ExtrudeOrigin::ProfilePlane => ExtrudeStart::ProfilePlane {},
                    ExtrudeOrigin::Plane(target) => ExtrudeStart::FromPlane {
                        plane: target.plane,
                        native: target.native.clone(),
                        source: Some(plane_source(target.source)),
                    },
                },
                extent: extent_arena(extent),
                op: boolean_op(*op),
                solid: Some(*solid),
                face_maker: None,
                inner_wire_taper: None,
                length_along_profile_normal: None,
                allow_multi_profile_faces: None,
            },
            Self::Revolve {
                profile,
                origin,
                direction,
                angle,
                op,
                unread_control: _,
            } => FeatureOperation::Revolve {
                construction: RevolveConstruction::Resolved {
                    profile: profile.arena_planar()?,
                    axis: RevolutionAxis {
                        origin: *origin,
                        direction: *direction,
                        reference: None,
                    },
                    extent: RevolveExtent::OneSided {
                        termination: AngularTermination::Angle { angle: *angle },
                    },
                    solid: Some(true),
                    face_maker: None,
                    fuse_order: None,
                    allow_multi_profile_faces: None,
                },
                op: boolean_op(*op),
            },
            Self::Sweep { profile, path } => FeatureOperation::Sweep {
                shape: SweepShape::Solid {
                    op: SolidSweepOperation::NewBody,
                    section: SweepSection::Profile(profile.arena_planar()?),
                    sections: Vec::new(),
                },
                path: Some(match path {
                    PathRead::Native(native) => PathRef::Native(native.clone()),
                    PathRead::Curves { sketch, curves } => {
                        PathRef::sketch_curves(sketch.clone(), curves.clone()).ok()?
                    }
                }),
                orientation: None,
                transition: None,
                transformation: None,
                path_tangent: false,
                linearize: false,
                twist: None,
                path_extent: None,
                guide_rail: None,
                taper: None,
                scale: None,
                allow_multi_profile_faces: None,
            },
            Self::Loft {
                sections,
                op,
                solid,
            } => FeatureOperation::Loft {
                sections: sections
                    .iter()
                    .map(|section| {
                        Some(LoftSection::Profile(ProfileRef::Planar(
                            section.arena_planar()?,
                        )))
                    })
                    .collect::<Option<_>>()?,
                guidance: cadmpeg_ir::features::LoftGuidance::default(),
                op: boolean_op(*op),
                closed: false,
                solid: *solid,
                ruled: false,
                linearize: false,
                max_degree: None,
                allow_multi_profile_faces: None,
            },
            Self::Contour {
                profile,
                direction,
                distance,
                thickness,
                inside_radius,
                side,
                neutral,
            } => FeatureOperation::SheetMetalContourFlange {
                construction: SheetMetalContourFlangeConstruction {
                    profile: Some(profile.arena_planar()?),
                    direction: Some(FeatureDirection3::from(*direction)),
                    extent: Some(ExtrudeExtent::OneSided {
                        side: ExtrudeSide {
                            termination: LinearTermination::Blind {
                                length: NonZeroLength::new(distance.get())?,
                            },
                            draft: None,
                        },
                    }),
                    thickness: Some(*thickness),
                    inside_radius: Some(*inside_radius),
                    side: Some(match side {
                        ContourSide::Centered => {
                            cadmpeg_ir::features::sheet_metal::SheetMetalContourThicknessSide::Centered
                        }
                        ContourSide::Left => {
                            cadmpeg_ir::features::sheet_metal::SheetMetalContourThicknessSide::Left
                        }
                        ContourSide::Right => {
                            cadmpeg_ir::features::sheet_metal::SheetMetalContourThicknessSide::Right
                        }
                    }),
                    neutral_factor: *neutral,
                },
            },
            Self::Fillet { sets } => FeatureOperation::Fillet {
                groups: sets
                    .iter()
                    .map(FilletSet::arena)
                    .collect::<Option<Vec<_>>>()?
                    .try_into()
                    .ok()?,
            },
            Self::Chamfer { edges, size, flip } => operands::chamfer_arena(edges, size, *flip)?,
            Self::Shell { removed, thickness } => FeatureOperation::Shell {
                bodies: None,
                removed_faces: removed.arena()?,
                thickness: Some(*thickness),
                outward: None,
                mode: None,
                join: None,
                resolve_intersections: None,
                allow_self_intersections: None,
            },
            Self::Thicken { faces, thickness } => {
                FeatureOperation::thicken(faces.arena()?, Some(*thickness), None)
            }
            Self::OffsetFaces { faces, distance } => FeatureOperation::MoveFace {
                faces: faces.arena()?,
                motion: FaceMotion::Offset {
                    distance: *distance,
                },
            },
            Self::MoveFaces {
                faces,
                direction,
                distance,
            } => FeatureOperation::MoveFace {
                faces: faces.arena()?,
                motion: FaceMotion::Translate {
                    direction: FeatureDirection3::from(*direction),
                    distance: *distance,
                },
            },
            Self::Hole(hole) => hole.arena()?,
            Self::Thread {
                face,
                diameter,
                pitch,
                standard,
                designation,
            } => FeatureOperation::CosmeticThread {
                face: face.arena()?,
                diameter: *diameter,
                extent: None,
                standard: standard.clone(),
                designation: designation.clone(),
                pitch: *pitch,
                modeled: None,
            },
            Self::MirrorBodies {
                source,
                origin,
                normal,
                plane,
            } => FeatureOperation::MirrorShape {
                source: source.arena()?,
                plane_origin: *origin,
                plane_normal: *normal,
                plane_reference: plane.clone().map(FaceSelection::Native),
            },
            Self::Wall {
                profile,
                thickness,
                side,
            } => FeatureOperation::SheetMetalBaseFlange {
                profile: profile.arena_planar()?,
                thickness: Some(*thickness),
                side: Some(side.arena()),
            },
            Self::AttachedPlate {
                profile,
                thickness,
                side,
                attachment,
            } => FeatureOperation::SheetMetalAttachedPlate {
                profile: profile.arena_planar()?,
                thickness: *thickness,
                side: side.arena(),
                attachment: attachment.arena()?,
            },
            Self::Bend(bend) => bend.arena()?,
            Self::Corner { bend } => FeatureOperation::SheetMetalCorner {
                bend: bend.clone(),
                effect: SheetMetalCornerEffect::Unchanged,
            },
            Self::Unfold { stationary, bends } => FeatureOperation::SheetMetalUnfold {
                construction: SheetMetalUnfoldConstruction {
                    stationary: Some(FaceSelection::Native(stationary.clone())),
                    bends: Some(FaceSelection::Native(bends.clone())),
                    all_bends: None,
                    neutral_factor: None,
                },
            },
            Self::Refold => FeatureOperation::SheetMetalRefold {
                construction: SheetMetalRefoldConstruction::default(),
            },
            Self::Stored { .. } => FeatureOperation::StoredGeometry {},
        })
    }

    /// The v10 definition copied from this record.
    pub(crate) fn definition(&self) -> Result<FeatureDefinition, CodecError> {
        self.arena()
            .map(FeatureDefinition::Operation)
            .ok_or_else(|| CodecError::malformed("an Inventor operation record has no copy"))
    }

    /// Writes the v10 copy of this record to its feature.
    pub(crate) fn copy_to(&self, feature: &mut Feature) -> Result<(), CodecError> {
        feature.evaluation.set_definition(self.definition()?);
        Ok(())
    }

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
    /// A decision is written only when the operand pair still installs.
    pub(crate) fn resolve(
        &mut self,
        bodies: &HashMap<String, BodyId>,
        earlier: &HashSet<String>,
        group: Option<&str>,
        qualified_target: bool,
    ) {
        match self {
            Self::Combine { target, tools, .. } => {
                let target_named = target.phase_named(bodies, None);
                let tools_named = tools.phase_named(bodies, group);
                if pair_installs(target, &target_named, tools, &tools_named, false) {
                    let target_local = if target_named.still_unresolved() {
                        target.local_upgrade(earlier, None)
                    } else {
                        target_named.clone()
                    };
                    let tools_local = if tools_named.still_unresolved() {
                        tools.local_upgrade(earlier, group)
                    } else {
                        tools_named.clone()
                    };
                    if (target_named.still_unresolved() || tools_named.still_unresolved())
                        && pair_installs(target, &target_local, tools, &tools_local, false)
                    {
                        target.decision = target_local;
                        tools.decision = tools_local;
                    } else {
                        target.decision = target_named;
                        tools.decision = tools_named;
                    }
                } else {
                    let target_local = target.local_upgrade(earlier, None);
                    let tools_local = tools.local_upgrade(earlier, group);
                    if pair_installs(target, &target_local, tools, &tools_local, false) {
                        target.decision = target_local;
                        tools.decision = tools_local;
                    }
                }
            }
            Self::Trim { targets, tools, .. } => {
                let target_named = targets.phase_named(bodies, None);
                let tools_named = tools.phase_named(bodies, None);
                if pair_installs(targets, &target_named, tools, &tools_named, true) {
                    let target_local = if target_named.still_unresolved() {
                        targets.local_upgrade(earlier, None)
                    } else {
                        target_named.clone()
                    };
                    if target_named.still_unresolved()
                        && pair_installs(targets, &target_local, tools, &tools_named, true)
                    {
                        targets.decision = target_local;
                        tools.decision = tools_named;
                    } else {
                        targets.decision = target_named;
                        tools.decision = tools_named;
                    }
                } else {
                    let target_local = targets.local_upgrade(earlier, None);
                    if pair_installs(targets, &target_local, tools, &tools.decision, true) {
                        targets.decision = target_local;
                    }
                }
            }
            Self::TrimAtPlane { targets, .. } => {
                resolve_one(targets, bodies, earlier, true);
            }
            Self::SplitBody { targets, .. } => {
                resolve_one(targets, bodies, earlier, qualified_target);
            }
            Self::MoveBody {
                bodies: operand, ..
            } => {
                resolve_one(operand, bodies, earlier, false);
            }
            Self::Pattern { seeds, .. } => {
                for seed in seeds {
                    if let Seed::Bodies(operand) = seed {
                        resolve_named(operand, bodies);
                    }
                }
            }
            Self::MirrorBodies { source, .. } => resolve_named(source, bodies),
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

    /// Admit the extrusion the parser closed, or refuse a shape it does not build.
    pub(crate) fn extrude(
        profile: ProfileRead,
        direction: UnitVector3,
        start: &ExtrudeStart,
        extent: &ExtrudeExtent,
        op: BooleanOp,
        solid: bool,
    ) -> Option<Self> {
        Some(Self::Extrude {
            profile,
            direction,
            origin: origin_of(start)?,
            extent: Box::new(extent_of(extent)?),
            op: boolean_of(op)?,
            solid,
        })
    }

    /// Admit a revolution the parser closed.
    pub(crate) fn revolve(
        profile: ProfileRead,
        axis: &RevolutionAxis,
        extent: &RevolveExtent,
        op: BooleanOp,
        unread_control: bool,
    ) -> Option<Self> {
        let RevolveExtent::OneSided {
            termination: AngularTermination::Angle { angle },
        } = extent
        else {
            return None;
        };
        if axis.reference.is_some() {
            return None;
        }
        Some(Self::Revolve {
            profile,
            origin: axis.origin,
            direction: axis.direction,
            angle: *angle,
            op: boolean_of(op)?,
            unread_control,
        })
    }

    /// Admit a loft the parser closed.
    pub(crate) fn loft(sections: Vec<ProfileRead>, op: BooleanOp, solid: bool) -> Option<Self> {
        Some(Self::Loft {
            sections,
            op: boolean_of(op)?,
            solid,
        })
    }

    /// Admit a linear or mirror pattern. Any other layout is unread.
    pub(crate) fn pattern(seeds: Vec<Seed>, kind: &PatternKind) -> Option<Self> {
        let law = match kind.definition() {
            PatternTransform::Linear {
                direction,
                spacing,
                count,
                symmetric,
                second,
                omitted_instances,
            } => PatternLaw::Linear {
                direction: *direction,
                spacing: *spacing,
                count: *count,
                symmetric: *symmetric,
                second: second.as_ref().map(|axis| LinearAxis {
                    direction: axis.direction,
                    spacing: axis.spacing,
                    count: axis.count,
                    symmetric: axis.symmetric,
                }),
                omitted: omitted_instances.clone(),
            },
            PatternTransform::Mirror {
                plane_origin,
                plane_normal,
            } => PatternLaw::Mirror {
                origin: *plane_origin,
                normal: *plane_normal,
            },
            _ => return None,
        };
        Some(Self::Pattern { seeds, law })
    }

    /// The path a sweep's `PathRef` states. Any other path form is unread.
    pub(crate) fn path_of(path: &PathRef) -> Option<PathRead> {
        match path {
            PathRef::Native(native) => Some(PathRead::Native(native.clone())),
            PathRef::SketchCurves { sketch, curves } => Some(PathRead::Curves {
                sketch: sketch.clone(),
                curves: curves.iter().cloned().collect(),
            }),
            _ => None,
        }
    }
}

/// The operation records, keyed by the record id of their feature.
pub(crate) type Operations = std::collections::BTreeMap<String, Operation>;

/// No operation records. Design tests that build none pass this.
pub(crate) const NO_OPERATIONS: Operations = Operations::new();

fn resolve_named(operand: &mut BodyOperand, bodies: &HashMap<String, BodyId>) {
    let named = operand.phase_named(bodies, None);
    if operand.with_decision(&named).arena().is_some() {
        operand.decision = named;
    }
}

fn resolve_one(
    operand: &mut BodyOperand,
    bodies: &HashMap<String, BodyId>,
    earlier: &HashSet<String>,
    single_local: bool,
) {
    let named = operand.phase_named(bodies, None);
    if !named.still_unresolved() {
        if operand.with_decision(&named).arena().is_some() {
            operand.decision = named;
        }
        return;
    }
    let decision = if single_local {
        operand.local_upgrade(earlier, None)
    } else {
        operand.decision.clone()
    };
    if operand.with_decision(&decision).arena().is_some() {
        operand.decision = decision;
    }
}

fn pair_installs(
    first: &BodyOperand,
    first_decision: &BodyDecision,
    second: &BodyOperand,
    second_decision: &BodyDecision,
    trim: bool,
) -> bool {
    let (Some(first), Some(second)) = (
        first.with_decision(first_decision).arena(),
        second.with_decision(second_decision).arena(),
    ) else {
        return false;
    };
    if trim {
        TrimBodyOperands::new(first, second).is_ok()
    } else {
        CombineOperands::new(first, second).is_ok()
    }
}

fn trim_side(side: TrimSide) -> BodyTrimSide {
    match side {
        TrimSide::Unread => BodyTrimSide::Unresolved,
        TrimSide::Forward => BodyTrimSide::Forward,
        TrimSide::Reverse => BodyTrimSide::Reverse,
    }
}

fn plane_source(source: PlaneSource) -> PlaneTargetSource {
    match source {
        PlaneSource::WorkPlane => PlaneTargetSource::WorkPlane,
        PlaneSource::WorkPoint => PlaneTargetSource::WorkPoint,
        PlaneSource::FaceSurface => PlaneTargetSource::FaceSurface,
    }
}

fn source_of(source: PlaneTargetSource) -> PlaneSource {
    match source {
        PlaneTargetSource::WorkPlane => PlaneSource::WorkPlane,
        PlaneTargetSource::WorkPoint => PlaneSource::WorkPoint,
        PlaneTargetSource::FaceSurface => PlaneSource::FaceSurface,
    }
}

fn plane_of(
    plane: FeatureSupportPlaneFrame,
    native: &NonBlankString,
    source: Option<PlaneTargetSource>,
) -> Option<PlaneTarget> {
    Some(PlaneTarget {
        plane,
        native: native.clone(),
        source: source_of(source?),
    })
}

fn termination_of(termination: &LinearTermination) -> Option<Termination> {
    Some(match termination {
        LinearTermination::Blind { length } => Termination::Blind(*length),
        LinearTermination::ThroughAll {} => Termination::ThroughAll,
        LinearTermination::ThroughNext {} => Termination::ThroughNext,
        LinearTermination::ToFirst {} => Termination::ToFirst,
        LinearTermination::Unresolved {} => Termination::Unread,
        LinearTermination::ToPlane {
            plane,
            native,
            source,
        } => Termination::ToPlane(plane_of(*plane, native, *source)?),
        LinearTermination::ToFace { face, offset: None } => {
            let FaceSelection::Native(native) = face else {
                return None;
            };
            Termination::ToFace {
                native: native.clone(),
            }
        }
        _ => return None,
    })
}

fn side_of(side: &ExtrudeSide) -> Option<Side> {
    Some(Side {
        termination: termination_of(&side.termination)?,
        draft: side.draft,
    })
}

fn extent_of(extent: &ExtrudeExtent) -> Option<Extent> {
    Some(match extent {
        ExtrudeExtent::OneSided { side } => Extent::One(side_of(side)?),
        ExtrudeExtent::TwoSided { first, second } => Extent::Two {
            first: side_of(first)?,
            second: side_of(second)?,
        },
        ExtrudeExtent::Symmetric { side } => Extent::Symmetric(side_of(side)?),
    })
}

fn origin_of(start: &ExtrudeStart) -> Option<ExtrudeOrigin> {
    Some(match start {
        ExtrudeStart::ProfilePlane {} => ExtrudeOrigin::ProfilePlane,
        ExtrudeStart::FromPlane {
            plane,
            native,
            source,
        } => ExtrudeOrigin::Plane(plane_of(*plane, native, *source)?),
        _ => return None,
    })
}

fn boolean_of(op: BooleanOp) -> Option<BodyBoolean> {
    Some(match op {
        BooleanOp::NewBody => BodyBoolean::NewBody,
        BooleanOp::Cut => BodyBoolean::Cut,
        BooleanOp::Join => BodyBoolean::Join,
        BooleanOp::Intersect => BodyBoolean::Intersect,
        BooleanOp::Unresolved => return None,
    })
}

fn boolean_op(op: BodyBoolean) -> BooleanOp {
    match op {
        BodyBoolean::NewBody => BooleanOp::NewBody,
        BodyBoolean::Cut => BooleanOp::Cut,
        BodyBoolean::Join => BooleanOp::Join,
        BodyBoolean::Intersect => BooleanOp::Intersect,
    }
}

fn termination_arena(termination: &Termination) -> LinearTermination {
    match termination {
        Termination::Blind(length) => LinearTermination::Blind { length: *length },
        Termination::ThroughAll => LinearTermination::ThroughAll {},
        Termination::ThroughNext => LinearTermination::ThroughNext {},
        Termination::ToFirst => LinearTermination::ToFirst {},
        Termination::Unread => LinearTermination::Unresolved {},
        Termination::ToPlane(target) => LinearTermination::ToPlane {
            plane: target.plane,
            native: target.native.clone(),
            source: Some(plane_source(target.source)),
        },
        Termination::ToFace { native } => LinearTermination::ToFace {
            face: FaceSelection::Native(native.clone()),
            offset: None,
        },
    }
}

fn side_arena(side: &Side) -> ExtrudeSide {
    ExtrudeSide {
        termination: termination_arena(&side.termination),
        draft: side.draft,
    }
}

fn extent_arena(extent: &Extent) -> ExtrudeExtent {
    match extent {
        Extent::One(side) => ExtrudeExtent::OneSided {
            side: side_arena(side),
        },
        Extent::Two { first, second } => ExtrudeExtent::TwoSided {
            first: side_arena(first),
            second: side_arena(second),
        },
        Extent::Symmetric(side) => ExtrudeExtent::Symmetric {
            side: side_arena(side),
        },
    }
}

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
