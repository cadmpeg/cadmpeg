// SPDX-License-Identifier: Apache-2.0
//! The copy of an operation that the feature arena holds. Conversion reads
//! it; `design` does not.

use std::collections::BTreeMap;

use cadmpeg_core::CodecError;
use cadmpeg_ir::features::direct_edit::DraftAnchor;
use cadmpeg_ir::features::edge_treatments::{ChamferGroup, ChamferSpec, FilletGroup, RadiusSpec};
use cadmpeg_ir::features::extents::{
    AngularTermination, ExtrudeDirection, ExtrudeSide, ExtrudeStart, LinearTermination,
};
use cadmpeg_ir::features::geometry::{FeatureCoordinateFrame, FeatureDatumPlaneFrame};
use cadmpeg_ir::features::holes::{HoleBottom, HoleConstruction, HoleKind, HoleShape, PartialPair};
use cadmpeg_ir::features::operation_settings::BooleanOp;
use cadmpeg_ir::features::patterns::PatternKind;
use cadmpeg_ir::features::profiles::{PathRef, PlanarProfileRef, ProfileRef};
use cadmpeg_ir::features::revolve::{
    PartialRevolveConstruction, RevolveConstruction, RevolveExtent,
};
use cadmpeg_ir::features::selections::{
    BodySelection, EdgeSelection, FaceSelection, GeneratedEdgeRef, GeneratedFaceRef,
    NonEmptyMembers,
};
use cadmpeg_ir::features::surface_inputs::{
    FilledSurfaceContinuity, SurfaceBoundary, SurfaceContinuity,
};
use cadmpeg_ir::features::sweeps::HelixShape;
use cadmpeg_ir::features::tree::{FeatureTreeNodeRole, TreeChildren};
use cadmpeg_ir::features::{
    extents, holes, revolve, FeatureDefinition, FeatureId, FeatureOperation, SectionOperands,
    SketchFeatureBinding, UnresolvedFamily,
};

use super::{
    Edges, Effect, ExtrudeExtent, Faces, FillBoundary, HelixAxis, Hole, HoleForm, HolePlacement,
    Operand, Operation, PlaneFrame, Profile, Revolve, ThickenSide, Travel, TreeNode,
};

fn profile(value: &Profile, feature: &FeatureId) -> PlanarProfileRef {
    match value {
        Profile::Sketch(sketch) => PlanarProfileRef::Sketch(sketch.clone()),
        Profile::Native(native) => PlanarProfileRef::Native(native.clone()),
        Profile::Unread => PlanarProfileRef::Unresolved(feature.as_str().to_owned()),
    }
}

fn faces(value: &Faces) -> Result<FaceSelection, CodecError> {
    Ok(match value {
        Operand::Current { entities, native } => FaceSelection::Resolved {
            faces: entities.clone(),
            native: native.clone(),
        },
        Operand::Generated { entities, native } => {
            let members = entities
                .iter()
                .map(|(feature, id)| {
                    GeneratedFaceRef::new(feature.clone(), format!("surface#{id}"))
                })
                .collect::<Result<Vec<_>, _>>()
                .map_err(CodecError::malformed)?;
            FaceSelection::generated(members, native.as_str().to_owned())
                .map_err(CodecError::malformed)?
        }
        Operand::Native(native) => FaceSelection::Native(native.clone()),
        Operand::Unread => FaceSelection::Unresolved,
    })
}

fn edges(value: &Edges) -> Result<EdgeSelection, CodecError> {
    Ok(match value {
        Operand::Current { entities, native } => EdgeSelection::Resolved {
            edges: entities.clone(),
            native: native.clone(),
        },
        Operand::Generated { entities, native } => {
            let members = entities
                .iter()
                .map(|(feature, id)| GeneratedEdgeRef::new(feature.clone(), format!("curve#{id}")))
                .collect::<Result<Vec<_>, _>>()
                .map_err(CodecError::malformed)?;
            EdgeSelection::generated(members, native.as_str().to_owned())
                .map_err(CodecError::malformed)?
        }
        Operand::Native(native) => EdgeSelection::Native(native.clone()),
        Operand::Unread => EdgeSelection::Unresolved,
    })
}

fn effect(value: Effect) -> BooleanOp {
    match value {
        Effect::NewBody => BooleanOp::NewBody,
        Effect::Join => BooleanOp::Join,
        Effect::Cut => BooleanOp::Cut,
        Effect::Unread => BooleanOp::Unresolved,
    }
}

fn extrude_extent(value: Option<ExtrudeExtent>) -> extents::ExtrudeExtent {
    let side = |termination| ExtrudeSide {
        termination,
        draft: None,
    };
    let blind = |length| side(LinearTermination::Blind { length });
    match value {
        Some(ExtrudeExtent::OneSided(length)) => extents::ExtrudeExtent::OneSided {
            side: blind(length),
        },
        Some(ExtrudeExtent::Symmetric(length)) => extents::ExtrudeExtent::Symmetric {
            side: blind(length),
        },
        Some(ExtrudeExtent::TwoSided { first, second }) => extents::ExtrudeExtent::TwoSided {
            first: blind(first),
            second: blind(second),
        },
        None => extents::ExtrudeExtent::OneSided {
            side: side(LinearTermination::Unresolved {}),
        },
    }
}

fn revolve(value: &Revolve, feature: &FeatureId) -> RevolveConstruction {
    let solid = value.solid;
    let profile = match &value.profile {
        Profile::Unread => None,
        read => Some(profile(read, feature)),
    };
    let axis = value.axis.map(|axis| revolve::RevolutionAxis {
        origin: axis.origin,
        direction: axis.direction,
        reference: None,
    });
    let extent = value.angle.map(|angle| RevolveExtent::OneSided {
        termination: AngularTermination::Angle { angle },
    });
    match (profile, axis, extent) {
        (None, axis, extent) => {
            RevolveConstruction::Unresolved(PartialRevolveConstruction::Profile {
                axis,
                extent,
                solid,
                face_maker: None,
                fuse_order: None,
                allow_multi_profile_faces: None,
            })
        }
        (Some(profile), None, extent) => {
            RevolveConstruction::Unresolved(PartialRevolveConstruction::Axis {
                profile,
                extent,
                solid,
                face_maker: None,
                fuse_order: None,
                allow_multi_profile_faces: None,
            })
        }
        (Some(profile), Some(axis), None) => {
            RevolveConstruction::Unresolved(PartialRevolveConstruction::Extent {
                profile,
                axis,
                solid,
                face_maker: None,
                fuse_order: None,
                allow_multi_profile_faces: None,
            })
        }
        (Some(profile), Some(axis), Some(extent)) => RevolveConstruction::Resolved {
            profile,
            axis,
            extent,
            solid,
            face_maker: None,
            fuse_order: None,
            allow_multi_profile_faces: None,
        },
    }
}

fn hole(value: &Hole) -> Result<FeatureOperation, CodecError> {
    let kind = match value.form {
        HoleForm::Simple => HoleKind::Simple,
        HoleForm::Drilled { point_angle } => HoleKind::SimpleDrilled {
            drill_point_angle: point_angle,
        },
        HoleForm::Counterbore {
            diameter: Some(diameter),
            depth: Some(depth),
        } => HoleKind::Counterbore { diameter, depth },
        HoleForm::Counterbore {
            diameter: Some(diameter),
            depth: None,
        } => HoleKind::PartialCounterbore(PartialPair::First(diameter)),
        HoleForm::Counterbore {
            diameter: None,
            depth: Some(depth),
        } => HoleKind::PartialCounterbore(PartialPair::Second(depth)),
        HoleForm::Counterbore {
            diameter: None,
            depth: None,
        } => HoleKind::Unresolved(Some(holes::HoleForm::Counterbore)),
        HoleForm::Unread => HoleKind::Unresolved(None),
    };
    let placements = value
        .placements
        .iter()
        .map(|placement| match *placement {
            HolePlacement::Directed {
                position,
                direction,
            } => holes::HolePlacement::Directed {
                position,
                direction,
            },
            HolePlacement::Axis { origin, axis } => holes::HolePlacement::Axis { origin, axis },
        })
        .collect::<Vec<_>>();
    Ok(FeatureOperation::Hole {
        profile: None,
        profile_filter: None,
        face: value.entry.as_ref().map(faces).transpose()?,
        direction: None,
        placements: (!placements.is_empty()).then_some(placements),
        shape: HoleShape::new(
            HoleConstruction::Form {
                kind,
                specification: None,
            },
            None,
            value.diameter,
        )
        .map_err(CodecError::malformed)?,
        extent: value
            .depth
            .map(|length| LinearTermination::Blind { length }),
        bottom: value.flat_bottom.then_some(HoleBottom::Flat),
        taper_angle: None,
        allow_multi_profile_faces: None,
    })
}

impl PlaneFrame {
    fn arena(self) -> Option<FeatureDatumPlaneFrame> {
        FeatureDatumPlaneFrame::from_parts(self.origin, self.normal, self.u_axis)
    }
}

impl Operation {
    /// The copy of the operation of `feature` that its arena record holds.
    pub(in crate::decode) fn arena(
        &self,
        feature: &FeatureId,
        parameters: BTreeMap<String, String>,
    ) -> Result<FeatureDefinition, CodecError> {
        Ok(FeatureDefinition::Operation(match self {
            Self::Sketch(sketch) => FeatureOperation::Sketch {
                sketch: SketchFeatureBinding::Planar(sketch.clone()),
            },
            Self::Section(sketch) => FeatureOperation::Sketch {
                sketch: SketchFeatureBinding::Planar(Some(sketch.clone())),
            },
            Self::DatumPlane(frame) => match frame.and_then(PlaneFrame::arena) {
                Some(frame) => FeatureOperation::DatumPlane { frame },
                None => FeatureOperation::Unresolved {
                    family: UnresolvedFamily::DatumPlane,
                },
            },
            Self::CoordinateSystem(frame) => match frame.and_then(|frame| {
                FeatureCoordinateFrame::new(
                    frame.origin.get(),
                    frame.x_axis.into(),
                    frame.y_axis.into(),
                    frame.z_axis.into(),
                )
            }) {
                Some(frame) => FeatureOperation::DatumCoordinateSystem { frame },
                None => FeatureOperation::Unresolved {
                    family: UnresolvedFamily::DatumCoordinateSystem,
                },
            },
            Self::StoredGeometry => FeatureOperation::StoredGeometry {},
            Self::Extrude(extrude) => FeatureOperation::Extrude {
                profile: ProfileRef::Planar(profile(&extrude.profile, feature)),
                direction: match extrude.travel {
                    Travel::Vector(vector) => ExtrudeDirection::Explicit {
                        vector,
                        source: None,
                    },
                    Travel::Indefinite => ExtrudeDirection::Unresolved {},
                    Travel::Unread => ExtrudeDirection::ProfileNormal {},
                },
                start: ExtrudeStart::default(),
                extent: extrude_extent(extrude.extent),
                op: effect(extrude.effect),
                solid: extrude.solid,
                face_maker: None,
                inner_wire_taper: None,
                length_along_profile_normal: None,
                allow_multi_profile_faces: None,
            },
            Self::Revolve(value) => FeatureOperation::Revolve {
                construction: revolve(value, feature),
                op: effect(value.effect),
            },
            Self::Hole(value) => hole(value)?,
            Self::Round(round) => FeatureOperation::Fillet {
                groups: NonEmptyMembers::one(FilletGroup {
                    edges: edges(&round.edges)?,
                    radius: round
                        .radius
                        .map_or(RadiusSpec::Unresolved { form: None }, |radius| {
                            RadiusSpec::Constant { radius }
                        }),
                    tangency_weight: None,
                }),
            },
            Self::Chamfer(chamfer) => FeatureOperation::Chamfer {
                groups: NonEmptyMembers::one(ChamferGroup {
                    edges: edges(&chamfer.edges)?,
                    spec: chamfer
                        .distance
                        .map_or(ChamferSpec::Unresolved { form: None }, |distance| {
                            ChamferSpec::Distance { distance }
                        }),
                }),
                flip_direction: false,
            },
            Self::Draft { neutral } => FeatureOperation::Draft {
                faces: FaceSelection::Unresolved,
                anchor: DraftAnchor::NeutralPlane {
                    plane: faces(neutral)?,
                    pull: None,
                },
                angle: None,
                outward: None,
                second_side: None,
            },
            Self::Thicken(thicken) => FeatureOperation::thicken(
                faces(&thicken.faces)?,
                thicken.offset.map(|(thickness, _)| thickness),
                thicken.offset.map(|(_, side)| match side {
                    ThickenSide::Forward => cadmpeg_ir::features::direct_edit::ThickenSide::Forward,
                    ThickenSide::Reverse => cadmpeg_ir::features::direct_edit::ThickenSide::Reverse,
                }),
            ),
            Self::Merge { faces: merged } => FeatureOperation::KnitSurface {
                faces: faces(merged)?,
                merge_entities: Some(true),
                create_solid: Some(false),
                gap_tolerance: None,
            },
            Self::Fill(boundary) => FeatureOperation::FilledSurface {
                boundary: match boundary {
                    FillBoundary::Sketch(sketch) => {
                        SurfaceBoundary::Path(PathRef::Sketch(sketch.clone()))
                    }
                    FillBoundary::Unread => SurfaceBoundary::Edges(EdgeSelection::Unresolved),
                },
                support_faces: FaceSelection::Faces(Vec::new()),
                continuity: Some(FilledSurfaceContinuity::one(SurfaceContinuity::Contact)),
                merge_result: Some(false),
                interior_constraints: Vec::new(),
                reverse_normal: None,
            },
            Self::BoundaryBlend => FeatureOperation::Unresolved {
                family: UnresolvedFamily::BoundarySurface,
            },
            Self::Intersect => FeatureOperation::SectionShape {
                operands: SectionOperands::new(
                    BodySelection::Unresolved,
                    BodySelection::Unresolved,
                )
                .map_err(CodecError::malformed)?,
                approximate: None,
            },
            Self::Mirror => FeatureOperation::Pattern {
                seeds: Vec::new(),
                pattern: PatternKind::UNRESOLVED_MIRROR,
            },
            Self::TreeNode(node) => FeatureOperation::TreeNode {
                role: match node {
                    TreeNode::Annotations => FeatureTreeNodeRole::Annotations,
                    TreeNode::CrossSections => FeatureTreeNodeRole::CrossSections,
                    TreeNode::SolidBodies => FeatureTreeNodeRole::SolidBodies,
                    TreeNode::SurfaceBodies => FeatureTreeNodeRole::SurfaceBodies,
                },
                children: TreeChildren::default(),
            },
            Self::Helix(helix) => match &helix.axis {
                HelixAxis::Placed {
                    origin,
                    direction,
                    radius,
                    pitch,
                    ..
                } => FeatureOperation::Helix {
                    axis_origin: *origin,
                    axis_direction: *direction,
                    radius: *radius,
                    shape: HelixShape::Cylindrical { pitch: *pitch },
                    revolutions: helix.revolutions,
                    start_angle: helix.start_angle,
                    clockwise: helix.clockwise,
                    segment_turns: None,
                    construction_style: None,
                },
                HelixAxis::Native {
                    record,
                    rise,
                    pitch,
                    ..
                } => FeatureOperation::HelixNativeAxis {
                    axis_native_ref: record.clone(),
                    axial_rise: *rise,
                    pitch: *pitch,
                    revolutions: helix.revolutions,
                    start_angle: helix.start_angle,
                    clockwise: helix.clockwise,
                },
            },
            Self::CurveEquation {
                entity_id,
                assignments,
                ..
            } => FeatureOperation::Native {
                kind: "CurveFromEquation".to_owned().into(),
                parameters: cadmpeg_core::text::named_entries(
                    feature.as_str(),
                    [
                        ("entity_id".to_owned(), entity_id.to_string()),
                        ("assignment_count".to_owned(), assignments.to_string()),
                    ],
                )?,
            },
            Self::Native { kind } => FeatureOperation::Native {
                kind: kind.clone().into(),
                parameters: cadmpeg_core::text::named_entries(feature.as_str(), parameters)?,
            },
        }))
    }
}
