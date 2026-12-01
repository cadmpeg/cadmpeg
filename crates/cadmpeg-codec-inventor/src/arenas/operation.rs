// SPDX-License-Identifier: Apache-2.0
//! The v10 operation copied from an operation record.

use cadmpeg_ir::features::direct_edit::{AxisAngle, FaceMotion, SplitBodyTool, SplitFaceTool};
use cadmpeg_ir::features::edge_treatments::{
    ChamferForm, ChamferGroup, ChamferSpec, FilletGroup, RadiusSpec,
};
use cadmpeg_ir::features::extents::{
    AngularTermination, ExtrudeDirection, ExtrudeExtent, ExtrudeSide, ExtrudeStart,
    ExtrusionDirectionSource, LinearTermination, PlaneTargetSource,
};
use cadmpeg_ir::features::geometry::{FeatureDirection3, FeatureSupportPlaneFrame};
use cadmpeg_ir::features::holes::{HoleConstruction, HoleKind, HolePlacement, HoleShape};
use cadmpeg_ir::features::operation_settings::{
    BodyTrimSide, BooleanKind, BooleanOp, CombineDestination,
};
use cadmpeg_ir::features::patterns::{
    LinearPatternDirection, PatternKind, PatternSeed, PatternTransform,
};
use cadmpeg_ir::features::profiles::{
    LoftSection, PathRef, PlanarProfileRef, ProfileRef, SketchProfileBoundaryUse,
    SketchProfileRegion,
};
use cadmpeg_ir::features::revolve::{RevolutionAxis, RevolveConstruction, RevolveExtent};
use cadmpeg_ir::features::selections::{
    BodySelection, EdgeSelection, FaceSelection, GeneratedEdgeRef, NativeSelections,
};
use cadmpeg_ir::features::sheet_metal::{
    SheetMetalContourFlangeConstruction, SheetMetalRefoldConstruction, SheetMetalUnfoldConstruction,
};
use cadmpeg_ir::features::sheet_metal_forms::{
    SheetMetalCornerEffect, SheetMetalRelief, SheetMetalReliefForm, SheetMetalThicknessSide,
    SheetMetalTransition, SheetMetalTransitionForm,
};
use cadmpeg_ir::features::sweeps::{SolidSweepOperation, SweepSection, SweepShape};
use cadmpeg_ir::features::{
    CombineOperands, FeatureDefinition, FeatureOperation, SewBodySelection, TrimBodyOperands,
};
use cadmpeg_ir::scalar::{NonNegativeLength, NonZeroLength};

use crate::feature::maps::{BodyDecision, BodyOperand, BoundaryPiece, ProfileRead, RegionRead};
use crate::feature::operation::operands::{
    Bend, BendRelief, ChamferSize, EdgeRead, FaceRead, FilletSet, Hole, HoleEnd, HoleHead,
    PlateSide, UnreadChamfer,
};
use crate::feature::operation::{
    BodyBoolean, CombineOp, Extent, ExtrudeOrigin, Operation, PathRead, PatternLaw, PlaneFrame,
    PlaneSource, Seed, Side, SplitTool, Termination, TrimSide,
};

impl Operation {
    /// The v10 operation copied from this record. `None` when a checked
    /// constructor refuses the operands.
    pub(crate) fn arena(&self) -> Option<FeatureOperation> {
        Some(match self {
            Self::Combine {
                target,
                tools,
                op,
                keep_tools,
            } => FeatureOperation::Combine {
                operands: CombineOperands::new(target.arena()?, tools.arena()?).ok()?,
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
                        plane: target.plane.arena()?,
                        native: target.native.clone(),
                        source: Some(plane_source(target.source)),
                    },
                },
                extent: extent_arena(extent)?,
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
            Self::Sweep { profile, path, op } => FeatureOperation::Sweep {
                shape: SweepShape::Solid {
                    op: match op {
                        BodyBoolean::NewBody => SolidSweepOperation::NewBody,
                        BodyBoolean::Cut => SolidSweepOperation::Cut,
                        BodyBoolean::Join => SolidSweepOperation::Join,
                        BodyBoolean::Intersect => SolidSweepOperation::Intersect,
                    },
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
                    side: Some(
                        cadmpeg_ir::features::sheet_metal::SheetMetalContourThicknessSide::Right,
                    ),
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
            Self::Chamfer { edges, size, flip } => chamfer_arena(edges, size, *flip)?,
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
    pub(crate) fn definition(&self) -> Option<FeatureDefinition> {
        self.arena().map(FeatureDefinition::Operation)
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

fn boolean_op(op: BodyBoolean) -> BooleanOp {
    match op {
        BodyBoolean::NewBody => BooleanOp::NewBody,
        BodyBoolean::Cut => BooleanOp::Cut,
        BodyBoolean::Join => BooleanOp::Join,
        BodyBoolean::Intersect => BooleanOp::Intersect,
    }
}

impl PlaneFrame {
    fn arena(self) -> Option<FeatureSupportPlaneFrame> {
        FeatureSupportPlaneFrame::from_parts(self.origin, self.normal, self.u_axis)
    }
}

fn termination_arena(termination: &Termination) -> Option<LinearTermination> {
    Some(match termination {
        Termination::Blind(length) => LinearTermination::Blind { length: *length },
        Termination::ThroughAll => LinearTermination::ThroughAll {},
        Termination::ThroughNext => LinearTermination::ThroughNext {},
        Termination::ToPlane(target) => LinearTermination::ToPlane {
            plane: target.plane.arena()?,
            native: target.native.clone(),
            source: Some(plane_source(target.source)),
        },
        Termination::ToFace { native } => LinearTermination::ToFace {
            face: FaceSelection::Native(native.clone()),
            offset: None,
        },
    })
}

fn side_arena(side: &Side) -> Option<ExtrudeSide> {
    Some(ExtrudeSide {
        termination: termination_arena(&side.termination)?,
        draft: side.draft,
    })
}

fn extent_arena(extent: &Extent) -> Option<ExtrudeExtent> {
    Some(match extent {
        Extent::One(side) => ExtrudeExtent::OneSided {
            side: side_arena(side)?,
        },
        Extent::Two { first, second } => ExtrudeExtent::TwoSided {
            first: side_arena(first)?,
            second: side_arena(second)?,
        },
        Extent::Symmetric(side) => ExtrudeExtent::Symmetric {
            side: side_arena(side)?,
        },
    })
}

impl EdgeRead {
    /// The v10 selection copied from this operand.
    pub(crate) fn arena(&self) -> Option<EdgeSelection> {
        match self {
            Self::Native(native) => Some(EdgeSelection::Native(native.clone())),
            Self::Generated { edges, native } => EdgeSelection::generated(
                edges
                    .iter()
                    .map(|edge| {
                        GeneratedEdgeRef::new(
                            edge.feature.clone(),
                            edge.local_id.as_str().to_owned(),
                        )
                        .ok()
                    })
                    .collect::<Option<_>>()?,
                native.clone(),
            )
            .ok(),
            Self::Historical {
                state,
                edges,
                native,
            } => EdgeSelection::historical(
                state.clone(),
                edges.iter().map(|edge| edge.id.clone()).collect(),
                native.clone(),
            )
            .ok(),
        }
    }
}

impl FaceRead {
    /// The v10 selection copied from this operand.
    pub(crate) fn arena(&self) -> Option<FaceSelection> {
        match self {
            Self::Empty => Some(FaceSelection::Faces(Vec::new())),
            Self::Native(native) => Some(FaceSelection::Native(native.clone())),
            Self::Historical {
                state,
                faces,
                unresolved,
                native,
            } => {
                let faces = faces.iter().map(|face| face.id.clone()).collect();
                if unresolved.is_empty() {
                    FaceSelection::historical(state.clone(), faces, native.clone())
                } else {
                    FaceSelection::historical_partial(
                        state.clone(),
                        faces,
                        unresolved.clone(),
                        native.clone(),
                    )
                }
                .ok()
            }
        }
    }
}

impl FilletSet {
    fn arena(&self) -> Option<FilletGroup> {
        Some(FilletGroup {
            edges: self.edges.arena()?,
            radius: RadiusSpec::Constant {
                radius: self.radius,
            },
            tangency_weight: None,
        })
    }
}

impl ChamferSize {
    pub(crate) fn arena(&self) -> ChamferSpec {
        match self {
            Self::Distance(distance) => ChamferSpec::Distance {
                distance: *distance,
            },
            Self::Equal(distance) => ChamferSpec::TwoDistances {
                first: *distance,
                second: *distance,
            },
            Self::TwoDistances { first, second, .. } => ChamferSpec::TwoDistances {
                first: *first,
                second: *second,
            },
            Self::Unread { values, .. } => ChamferSpec::Unresolved {
                form: Some(match values {
                    UnreadChamfer::DistanceAngle { .. } => ChamferForm::DistanceAngle,
                    UnreadChamfer::TwoDistances { .. } => ChamferForm::TwoDistances,
                }),
            },
        }
    }
}

fn chamfer_arena(edges: &EdgeRead, size: &ChamferSize, flip: bool) -> Option<FeatureOperation> {
    Some(FeatureOperation::Chamfer {
        groups: vec![ChamferGroup {
            edges: edges.arena()?,
            spec: size.arena(),
        }]
        .try_into()
        .ok()?,
        flip_direction: flip,
    })
}

impl PlateSide {
    pub(crate) fn arena(self) -> SheetMetalThicknessSide {
        match self {
            Self::Forward => SheetMetalThicknessSide::Forward,
            Self::Reverse => SheetMetalThicknessSide::Reverse,
        }
    }
}

impl BendRelief {
    pub(crate) fn arena(&self) -> SheetMetalRelief {
        SheetMetalRelief {
            form: SheetMetalReliefForm::StyleDefault,
            width: self.width,
            depth: self.depth,
            minimum_remnant: self.minimum_remnant,
            seam_gap: self.seam_gap,
        }
    }
}

pub(crate) fn transition_arena(radius: NonNegativeLength) -> SheetMetalTransition {
    SheetMetalTransition {
        form: SheetMetalTransitionForm::StyleDefault,
        radius,
    }
}

impl Bend {
    fn arena(&self) -> Option<FeatureOperation> {
        Some(FeatureOperation::SheetMetalBend {
            plate: self.plate.clone(),
            attachment: self.attachment.arena()?,
            inside_radius: self.inside_radius,
            relief: self.relief.arena(),
            transition: transition_arena(self.transition),
        })
    }
}

impl Hole {
    fn arena(&self) -> Option<FeatureOperation> {
        let kind = match self.head {
            HoleHead::Simple => HoleKind::Simple,
            HoleHead::SimpleDrilled { tip } => HoleKind::SimpleDrilled {
                drill_point_angle: tip,
            },
            HoleHead::Countersink { diameter, angle } => HoleKind::Countersink { diameter, angle },
            HoleHead::Counterbore { diameter, depth } => HoleKind::Counterbore { diameter, depth },
            HoleHead::CounterboreDrilled {
                diameter,
                depth,
                tip,
            } => HoleKind::CounterboreDrilled {
                diameter,
                depth,
                drill_point_angle: tip,
            },
        };
        Some(FeatureOperation::Hole {
            profile: None,
            profile_filter: None,
            face: None,
            direction: None,
            placements: Some(
                self.points
                    .iter()
                    .map(|point| HolePlacement::Directed {
                        position: *point,
                        direction: FeatureDirection3::from(self.direction),
                    })
                    .collect(),
            ),
            shape: HoleShape::new(
                HoleConstruction::Form {
                    kind,
                    specification: None,
                },
                None,
                Some(self.diameter),
            )
            .ok()?,
            extent: Some(match &self.end {
                HoleEnd::Blind(length) => LinearTermination::Blind {
                    length: (*length).into(),
                },
                HoleEnd::ThroughNext => LinearTermination::ThroughNext {},
                HoleEnd::ThroughAll => LinearTermination::ThroughAll {},
                HoleEnd::ToPlane { plane, native } => LinearTermination::ToPlane {
                    plane: plane.arena()?,
                    native: native.clone(),
                    source: None,
                },
                HoleEnd::ToFace { native } => LinearTermination::ToFace {
                    face: FaceSelection::Native(native.clone()),
                    offset: None,
                },
            }),
            bottom: None,
            taper_angle: None,
            allow_multi_profile_faces: None,
        })
    }
}

impl BodyOperand {
    /// The arena selection copied from the current decision.
    pub(crate) fn arena(&self) -> Option<BodySelection> {
        match &self.decision {
            BodyDecision::Unread { native } => Some(BodySelection::Native(native.clone())),
            BodyDecision::Named { native, bodies } => Some(BodySelection::Resolved {
                bodies: bodies.clone().try_into().ok()?,
                native: native.clone(),
            }),
            BodyDecision::Set { names } => Some(BodySelection::NativeSet(
                NativeSelections::try_from(names.clone()).ok()?,
            )),
            BodyDecision::Local { native, names } => {
                BodySelection::local(names.clone(), native.clone()).ok()
            }
        }
    }
}

impl RegionRead {
    fn arena(&self) -> Option<SketchProfileRegion> {
        match self {
            Self::Loops {
                table_outer,
                table_holes,
                ..
            } => SketchProfileRegion::loops(*table_outer, table_holes.clone()).ok(),
            Self::Trimmed { outer, holes } => SketchProfileRegion::trimmed(
                outer.iter().map(BoundaryPiece::arena).collect(),
                holes
                    .iter()
                    .map(|ring| ring.iter().map(BoundaryPiece::arena).collect())
                    .collect(),
            )
            .ok(),
        }
    }
}

impl BoundaryPiece {
    fn arena(&self) -> SketchProfileBoundaryUse {
        SketchProfileBoundaryUse {
            entity: self.entity.clone(),
            parameter_range: self.parameter_range,
            reversed: self.reversed,
        }
    }
}

impl ProfileRead {
    /// The v10 planar profile copied from this read.
    pub(crate) fn arena_planar(&self) -> Option<PlanarProfileRef> {
        match self {
            Self::Native(reference) => Some(PlanarProfileRef::native(reference.clone())),
            Self::Selection { sketch, names } => {
                PlanarProfileRef::sketch_selection(sketch.clone(), names.clone()).ok()
            }
            Self::Entities { sketch, entities } => {
                PlanarProfileRef::sketch_entities(sketch.clone(), entities.clone()).ok()
            }
            Self::Regions { sketch, regions } => {
                let regions = regions
                    .iter()
                    .map(RegionRead::arena)
                    .collect::<Option<Vec<_>>>()?;
                PlanarProfileRef::sketch_regions(sketch.clone(), regions).ok()
            }
        }
    }
}
