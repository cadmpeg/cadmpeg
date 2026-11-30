// SPDX-License-Identifier: Apache-2.0
//! The copy of an operation that the model arenas hold.

use std::collections::BTreeMap;

use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::features::direct_edit::ThickenSide as ArenaThickenSide;
use cadmpeg_ir::features::edge_treatments::{ChamferGroup, ChamferSpec, FilletGroup, RadiusSpec};
use cadmpeg_ir::features::evaluation::{
    FeatureResultMemberError, FeatureResultMembers, FeatureResultTopology,
};
use cadmpeg_ir::features::extents::{
    ExtrudeDirection, ExtrudeExtent, ExtrudeSide, ExtrudeStart, LinearTermination,
};
use cadmpeg_ir::features::geometry::FeatureRigidPlacement;
use cadmpeg_ir::features::holes::{HoleConstruction, HoleForm, HoleKind, HolePlacement, HoleShape};
use cadmpeg_ir::features::operation_settings::{
    BodyRetentionMode, BodyTrimSide, BooleanKind, BooleanOp, CombineDestination,
};
use cadmpeg_ir::features::parameters::DesignConfiguration;
use cadmpeg_ir::features::patterns::PatternKind;
use cadmpeg_ir::features::profiles::{PathRef, PlanarProfileRef, ProfileRef};
use cadmpeg_ir::features::revolve::{RibConstruction, RibDraft};
use cadmpeg_ir::features::selections::{
    BodySelection, DistinctMembers, EdgeSelection, FaceSelection, NonEmptyMembers,
};
use cadmpeg_ir::features::surface_inputs::{
    CurveProjectionDirection, CurveProjectionDirectionState, SurfaceExtension, TrimRegion,
};
use cadmpeg_ir::features::tree::{FeatureTreeNodeRole, TreeChildren};
use cadmpeg_ir::features::{
    CombineOperands, ConfigurationId, FaceBlendOperands, FeatureDefinition, FeatureOperation,
    SectionOperands, SketchFeatureBinding, TrimBodyOperands, UnresolvedFamily,
};
use cadmpeg_ir::sketches::{Sketch, SketchEntity, SketchGeometry, SketchPlacement, SketchProfiles};

use super::{
    ArrangementRecord, Block, BodyOperand, DatumKind, Definition, Extrude, ExtrudeForm,
    FaceOperand, Hole, HoleChamfer, HoleExtent, HoleHead, HolePosition, Operation, ResultState,
    SketchRecord, ThickenSide,
};
use crate::native::features::FeatureBooleanKind;

impl Operation {
    /// The definition of the model feature that copies the operation.
    pub(in crate::native) fn arena(&self) -> Result<FeatureDefinition, CodecError> {
        Ok(FeatureDefinition::Operation(
            self.definition.arena(&self.label)?,
        ))
    }
}

impl Definition {
    fn arena(&self, label: &str) -> Result<FeatureOperation, CodecError> {
        Ok(match self {
            Self::Block(block) => block.arena(),
            Self::Sphere(sphere) => FeatureOperation::Sphere {
                center: sphere.center,
                radius: sphere.radius,
                op: BooleanOp::NewBody,
            },
            Self::UnreadSphere { .. } => unresolved(UnresolvedFamily::Sphere),
            Self::Cylinder { .. } => unresolved(UnresolvedFamily::Cylinder),
            Self::Cone { .. } => unresolved(UnresolvedFamily::Cone),
            Self::Combine {
                kind,
                target,
                tools,
            } => FeatureOperation::Combine {
                operands: CombineOperands::new(target.arena()?, tools.arena()?)
                    .map_err(CodecError::malformed)?,
                op: match kind {
                    FeatureBooleanKind::Unite => BooleanKind::Join,
                    FeatureBooleanKind::Subtract => BooleanKind::Cut,
                    FeatureBooleanKind::Intersect => BooleanKind::Intersect,
                },
                keep_tools: false,
                destination: CombineDestination::default(),
            },
            Self::TrimBody { target, tools } => FeatureOperation::TrimBodies {
                operands: TrimBodyOperands::new(target.arena()?, tools.arena()?)
                    .map_err(CodecError::malformed)?,
                keep: BodyTrimSide::Unresolved,
            },
            Self::TrimSheet => FeatureOperation::TrimSurface {
                faces: FaceSelection::Unresolved,
                tool: PathRef::Unresolved("nx:unresolved".into()),
                keep: TrimRegion::Unresolved,
            },
            Self::DeleteBody { bodies } => FeatureOperation::DeleteBody {
                bodies: bodies.arena()?,
                mode: BodyRetentionMode::DeleteSelected,
            },
            Self::ExtractBody { source } => FeatureOperation::ExtractBody {
                source: source.arena()?,
            },
            Self::ExtractFace => unresolved(UnresolvedFamily::ExtractFace),
            Self::CopyFace => unresolved(UnresolvedFamily::CopyFace),
            Self::LinkedFace(_) => unresolved(UnresolvedFamily::LinkedFace),
            Self::Sew { bodies } => FeatureOperation::SewBodies {
                bodies: bodies.arena()?.try_into().map_err(CodecError::malformed)?,
                gap_tolerance: None,
            },
            Self::Extrude(extrude) => extrude.arena(),
            Self::Thicken {
                faces,
                thickness,
                side,
            } => FeatureOperation::thicken(
                faces.arena(),
                *thickness,
                side.map(|side| match side {
                    ThickenSide::Outside => ArenaThickenSide::Forward,
                    ThickenSide::Inside => ArenaThickenSide::Reverse,
                    ThickenSide::Both => ArenaThickenSide::Both,
                }),
            ),
            Self::Offset { faces, distance } => FeatureOperation::OffsetSurface {
                faces: faces.arena(),
                distance: *distance,
            },
            Self::SymbolicThread(thread) => FeatureOperation::CosmeticThread {
                face: thread.face.arena(),
                diameter: thread.diameter,
                extent: None,
                standard: None,
                designation: None,
                pitch: None,
                modeled: None,
            },
            Self::Thread => unresolved(UnresolvedFamily::Thread),
            Self::DetailedThread => unresolved(UnresolvedFamily::DetailedThread),
            Self::Brep => unresolved(UnresolvedFamily::Brep),
            Self::StoredBrep => FeatureOperation::StoredGeometry {},
            Self::Snapshot => FeatureOperation::BaseFeature {
                bodies: BodySelection::Unresolved,
            },
            Self::Sketch(sketch) => FeatureOperation::Sketch {
                sketch: if sketch.entities.is_empty() {
                    SketchFeatureBinding::Unresolved
                } else {
                    SketchFeatureBinding::Planar(Some(sketch.id.clone()))
                },
            },
            Self::HistoryNode => FeatureOperation::TreeNode {
                role: FeatureTreeNodeRole::History,
                children: TreeChildren::default(),
            },
            Self::EdgeBlend => FeatureOperation::Fillet {
                groups: NonEmptyMembers::one(FilletGroup {
                    edges: EdgeSelection::Unresolved,
                    radius: RadiusSpec::Unresolved { form: None },
                    tangency_weight: None,
                }),
            },
            Self::FaceBlend => FeatureOperation::FaceBlend {
                operands: FaceBlendOperands::new(
                    FaceSelection::Unresolved,
                    FaceSelection::Unresolved,
                )
                .map_err(CodecError::malformed)?,
                radius: RadiusSpec::Unresolved { form: None },
            },
            Self::Datum(kind) => unresolved(match kind {
                DatumKind::Plane => UnresolvedFamily::DatumPlane,
                DatumKind::Axis => UnresolvedFamily::DatumAxis,
                DatumKind::Point => UnresolvedFamily::DatumPoint,
                DatumKind::CoordinateSystem => UnresolvedFamily::DatumCoordinateSystem,
            }),
            Self::BridgeCurve => unresolved(UnresolvedFamily::BridgeCurve),
            Self::ProjectedCurve => FeatureOperation::ProjectedCurve {
                source: PathRef::Unresolved("nx:unresolved".into()),
                target_faces: FaceSelection::Unresolved,
                direction: CurveProjectionDirection::State(
                    CurveProjectionDirectionState::Unresolved,
                ),
                bidirectional: None,
            },
            Self::IntersectionCurve => FeatureOperation::SectionShape {
                operands: SectionOperands::new(
                    BodySelection::Unresolved,
                    BodySelection::Unresolved,
                )
                .map_err(CodecError::malformed)?,
                approximate: None,
            },
            Self::Loft => unresolved(UnresolvedFamily::Loft),
            Self::CurveMesh => unresolved(UnresolvedFamily::ThroughCurveMesh),
            Self::FreeformSurface => unresolved(UnresolvedFamily::FreeformSurface),
            Self::Draft => unresolved(UnresolvedFamily::Draft),
            Self::FillHole => unresolved(UnresolvedFamily::FillHole),
            Self::MoveFace => unresolved(UnresolvedFamily::MoveFace),
            Self::MoveObject => unresolved(UnresolvedFamily::MoveObject),
            Self::DeleteFace => unresolved(UnresolvedFamily::DeleteFace),
            Self::MirrorFace => unresolved(UnresolvedFamily::MirrorFace),
            Self::Subdivision => unresolved(UnresolvedFamily::SubdivisionBody),
            Self::TopologyOptimization => unresolved(UnresolvedFamily::TopologyOptimization),
            Self::Rib => FeatureOperation::Rib {
                construction: RibConstruction {
                    profile: None,
                    direction: None,
                    thickness: None,
                    side: None,
                    draft: RibDraft::Unresolved,
                },
                op: BooleanOp::Unresolved,
            },
            Self::Shell => FeatureOperation::Shell {
                bodies: None,
                removed_faces: FaceSelection::Unresolved,
                thickness: None,
                outward: None,
                mode: None,
                join: None,
                resolve_intersections: None,
                allow_self_intersections: None,
            },
            Self::ExtendSheet => FeatureOperation::ExtendSurface {
                faces: FaceSelection::Unresolved,
                distance: None,
                method: SurfaceExtension::Unresolved,
            },
            Self::Chamfer => FeatureOperation::Chamfer {
                groups: NonEmptyMembers::one(ChamferGroup {
                    edges: EdgeSelection::Unresolved,
                    spec: ChamferSpec::Unresolved { form: None },
                }),
                flip_direction: false,
            },
            Self::Pattern => FeatureOperation::Pattern {
                seeds: Vec::new(),
                pattern: PatternKind::UNRESOLVED,
            },
            Self::Hole(hole) => hole.arena()?,
            Self::TextCurve { .. } => FeatureOperation::Native {
                kind: label.into(),
                parameters: BTreeMap::new(),
            },
            Self::Native { parameters } | Self::CombinedProjection { parameters } => {
                FeatureOperation::Native {
                    kind: label.into(),
                    parameters: parameters.clone(),
                }
            }
        })
    }
}

fn unresolved(family: UnresolvedFamily) -> FeatureOperation {
    FeatureOperation::Unresolved { family }
}

impl BodyOperand {
    fn arena(&self) -> Result<BodySelection, CodecError> {
        Ok(match self {
            Self::Unread => BodySelection::Unresolved,
            Self::Native(native) => BodySelection::Native(native.clone()),
            Self::Local { bodies, native } => BodySelection::local(bodies.clone(), native.clone())?,
            Self::Resolved { bodies, native } => BodySelection::Resolved {
                bodies: DistinctMembers::try_from(
                    bodies
                        .iter()
                        .map(|(_, body)| body.clone())
                        .collect::<Vec<_>>(),
                )?,
                native: native.clone(),
            },
        })
    }
}

impl FaceOperand {
    fn arena(&self) -> FaceSelection {
        match self {
            Self::Unread => FaceSelection::Unresolved,
            Self::Native(native) => FaceSelection::Native(native.clone()),
            Self::Resolved { faces, native } => FaceSelection::Resolved {
                faces: faces.clone(),
                native: native.clone(),
            },
        }
    }
}

const fn boolean(new_body: bool) -> BooleanOp {
    if new_body {
        BooleanOp::NewBody
    } else {
        BooleanOp::Unresolved
    }
}

impl Block {
    fn arena(&self) -> FeatureOperation {
        FeatureOperation::Block {
            dimensions: self.size.as_ref().map(|size| size.values),
            placement: self.placement.and_then(FeatureRigidPlacement::new),
            op: boolean(self.new_body),
        }
    }
}

impl Extrude {
    fn arena(&self) -> FeatureOperation {
        FeatureOperation::Extrude {
            profile: ProfileRef::Planar(match &self.profile {
                Some(profile) => PlanarProfileRef::Native(profile.clone()),
                None => PlanarProfileRef::Unresolved("EXTRUDE".to_owned()),
            }),
            direction: ExtrudeDirection::Unresolved {},
            start: ExtrudeStart::Unresolved {},
            extent: ExtrudeExtent::OneSided {
                side: ExtrudeSide {
                    termination: LinearTermination::Unresolved {},
                    draft: None,
                },
            },
            op: boolean(self.new_body),
            solid: self.form.map(|form| form == ExtrudeForm::Solid),
            face_maker: None,
            inner_wire_taper: None,
            length_along_profile_normal: None,
            allow_multi_profile_faces: None,
        }
    }
}

fn chamfer_kind(chamfer: HoleChamfer) -> HoleKind {
    match chamfer {
        HoleChamfer::Unread => HoleKind::Unresolved(Some(HoleForm::Chamfer)),
        HoleChamfer::Measured(size) => HoleKind::Chamfer {
            diameter: size.diameter,
            angle: size.angle,
        },
    }
}

impl Hole {
    fn arena(&self) -> Result<FeatureOperation, CodecError> {
        let head = match self.head {
            HoleHead::Unread => HoleKind::Unresolved(None),
            HoleHead::Plain => HoleKind::Simple,
            HoleHead::Counterbore(None) => HoleKind::Unresolved(Some(HoleForm::Counterbore)),
            HoleHead::Counterbore(Some(size)) => HoleKind::Counterbore {
                diameter: size.diameter,
                depth: size.depth,
            },
            HoleHead::Countersink => HoleKind::Unresolved(Some(HoleForm::Countersink)),
        };
        let placements = self
            .positions
            .iter()
            .map(|position| match *position {
                HolePosition::Axis { origin, axis } => HolePlacement::Axis { origin, axis },
                HolePosition::Directed {
                    position,
                    direction,
                } => HolePlacement::Directed {
                    position,
                    direction,
                },
            })
            .collect::<Vec<_>>();
        Ok(FeatureOperation::Hole {
            profile: None,
            profile_filter: None,
            face: None,
            direction: None,
            placements: Some(placements).filter(|placements| !placements.is_empty()),
            shape: HoleShape::new(
                HoleConstruction::Form {
                    kind: self.near_chamfer.map_or(head, chamfer_kind),
                    specification: None,
                },
                self.far_chamfer.map(chamfer_kind),
                self.diameter,
            )
            .map_err(CodecError::malformed)?,
            extent: self.extent.map(|extent| match extent {
                HoleExtent::Through => LinearTermination::ThroughAll {},
                HoleExtent::Blind(length) => LinearTermination::Blind { length },
            }),
            bottom: None,
            taper_angle: None,
            allow_multi_profile_faces: None,
        })
    }
}

impl SketchRecord {
    pub(in crate::native) fn arena(
        &self,
        label: &str,
    ) -> Result<(Sketch, Vec<SketchEntity>), CodecError> {
        let sketch = Sketch {
            id: self.id.clone(),
            name: Some(label.to_owned()),
            configuration: None,
            visible: None,
            placement: SketchPlacement::Unresolved {},
            profiles: SketchProfiles::default(),
            native_ref: Some(self.native_ref.clone()),
        };
        let entities = self
            .entities
            .iter()
            .map(|entity| {
                let kind = NonBlankString::new(entity.kind.name())
                    .ok_or_else(|| CodecError::malformed("NX sketch entity kind is blank"))?;
                Ok(SketchEntity::new(
                    entity.id.clone(),
                    self.id.clone(),
                    SketchGeometry::native(kind),
                )
                .with_native_ref(Some(entity.native_ref.clone())))
            })
            .collect::<Result<Vec<_>, CodecError>>()?;
        Ok((sketch, entities))
    }
}

impl ArrangementRecord {
    pub(in crate::native) fn arena(&self, ordinal: u32) -> Result<DesignConfiguration, CodecError> {
        Ok(DesignConfiguration {
            id: ConfigurationId::mint(self.id.as_str()).map_err(CodecError::malformed)?,
            ordinal,
            active: self.active_use.is_some(),
            source_index: Some(ordinal),
            name: Some(self.name.clone()),
            material: None,
            properties: self
                .active_use
                .iter()
                .map(|relation| {
                    (
                        cadmpeg_core::nonblank_literal!("active_attribute_use"),
                        relation.clone(),
                    )
                })
                .collect(),
            parameter_overrides: BTreeMap::new(),
            bodies: None,
            parameter_values: BTreeMap::new(),
            feature_states: BTreeMap::new(),
            native_ref: Some(self.native_ref.clone()),
        })
    }
}

impl ResultState {
    pub(crate) fn arena(&self) -> Result<FeatureResultTopology, FeatureResultMemberError> {
        let members = FeatureResultMembers::new(
            self.bodies.clone(),
            self.members.faces.clone(),
            self.members.edges.clone(),
            self.members.vertices.clone(),
        )?;
        Ok(FeatureResultTopology::new(
            self.id.clone(),
            self.feature.clone(),
            members,
            Some(self.native_ref.clone()),
        ))
    }
}
