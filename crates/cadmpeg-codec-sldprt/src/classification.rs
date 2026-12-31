// SPDX-License-Identifier: Apache-2.0
//! Structural classification of native feature-history objects.
#![deny(clippy::disallowed_methods)]

use cadmpeg_ir::design::selection::PrincipalEntity;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PrincipalPlane {
    Front,
    Top,
    Right,
}

impl PrincipalPlane {
    pub(crate) const ALL: [Self; 3] = [Self::Front, Self::Top, Self::Right];

    /// The principal entity a built-in reference plane lists (§6.2): Front is
    /// the XY plane, Top the XZ plane, and Right the YZ plane
    /// (`docs/formats/sldprt.md`).
    pub(crate) const fn entity(self) -> PrincipalEntity {
        match self {
            Self::Front => PrincipalEntity::XyPlane,
            Self::Top => PrincipalEntity::XzPlane,
            Self::Right => PrincipalEntity::YzPlane,
        }
    }

    /// The default plane that is the principal plane `entity` of the model.
    pub(crate) fn of(entity: PrincipalEntity) -> Option<Self> {
        Self::ALL.into_iter().find(|plane| plane.entity() == entity)
    }

    /// The source ordinals of the built-in planes, in the order of [`Self::ALL`].
    pub(crate) const ORDINALS: [u32; 3] = [2, 3, 4];

    pub(crate) fn from_ordinal(ordinal: u32) -> Option<Self> {
        Self::ALL
            .into_iter()
            .zip(Self::ORDINALS)
            .find_map(|(plane, stated)| (stated == ordinal).then_some(plane))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FeatureClass {
    Sketch,
    SketchBlockDefinition,
    SketchBlockInstance,
    ReferencePlane,
    ReferenceAxis,
    ReferencePoint,
    CoordinateSystem,
    EquationCurve,
    ProjectedCurve,
    CompositeCurve,
    Helix,
    Wrap,
    Extrude,
    Fillet,
    Chamfer,
    Shell,
    Thicken,
    OffsetSurface,
    KnitSurface,
    FilledSurface,
    TrimSurface,
    ExtendSurface,
    RuledSurface,
    Draft,
    SplitFace,
    Combine,
    CutWithSurface,
    Intersect,
    DeleteBody,
    DeleteFace,
    ReplaceFace,
    MoveFace,
    MoveBody,
    Dome,
    Flex,
    Scale,
    Hole,
    Revolve,
    Pattern,
    Sweep,
    Loft,
    Rib,
    CosmeticThread,
    Thread,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NativeClassKind {
    Operation(FeatureClass),
    PlanarSurface,
    Extrusion,
    SurfaceExtrusion,
    Fillet,
    Chamfer,
    OriginProfileFeature,
    ProfileFeature,
    SketchBlockDefinition,
    SketchBlockInstance,
    ReferencePlane,
    ReferenceAxis,
    Thicken,
    Sweep,
    SweepCut,
    SweepReferenceSurface,
    Loft,
    LoftCut,
    SurfaceLoft,
    Helix,
    HoleWizard,
    Revolution,
    SurfaceRevolution,
    LinearPattern,
    CircularPattern,
    CurvePattern,
    MirrorPattern,
    Combine,
    DeleteBody,
    CosmeticThread,
    TreeNode(TreeNodeRole),
    Sketch,
    SketchEntity,
    SketchRelation(FeatureInputRelationFamily),
    Dimension,
    LengthParameter,
    Reference,
    Auxiliary,
    Unknown,
}

impl NativeClassKind {
    pub(crate) fn role(self) -> FeatureInputClassRole {
        match self {
            Self::Operation(_)
            | Self::PlanarSurface
            | Self::Extrusion
            | Self::SurfaceExtrusion
            | Self::Fillet
            | Self::Chamfer
            | Self::OriginProfileFeature
            | Self::ProfileFeature
            | Self::SketchBlockDefinition
            | Self::SketchBlockInstance
            | Self::Thicken
            | Self::Sweep
            | Self::SweepCut
            | Self::SweepReferenceSurface
            | Self::Loft
            | Self::LoftCut
            | Self::SurfaceLoft
            | Self::Helix
            | Self::HoleWizard
            | Self::Revolution
            | Self::SurfaceRevolution
            | Self::LinearPattern
            | Self::CircularPattern
            | Self::CurvePattern
            | Self::MirrorPattern
            | Self::Combine
            | Self::DeleteBody
            | Self::CosmeticThread => FeatureInputClassRole::Feature,
            Self::ReferencePlane | Self::ReferenceAxis | Self::Reference => {
                FeatureInputClassRole::Reference
            }
            Self::TreeNode(_) | Self::Auxiliary => FeatureInputClassRole::Auxiliary,
            Self::Sketch => FeatureInputClassRole::Sketch,
            Self::SketchEntity => FeatureInputClassRole::SketchEntity,
            Self::Dimension => FeatureInputClassRole::Dimension,
            Self::LengthParameter => FeatureInputClassRole::Parameter,
            Self::Unknown => FeatureInputClassRole::Native,
            Self::SketchRelation(_) => FeatureInputClassRole::SketchConstraint,
        }
    }

    pub(crate) fn feature(self) -> Option<FeatureClass> {
        use NativeClassKind::{
            Auxiliary, Chamfer, CircularPattern, Combine, CosmeticThread, CurvePattern, DeleteBody,
            Dimension, Extrusion, Fillet, Helix, HoleWizard, LengthParameter, LinearPattern, Loft,
            LoftCut, MirrorPattern, Operation, OriginProfileFeature, PlanarSurface, ProfileFeature,
            Reference, ReferenceAxis, ReferencePlane, Revolution, Sketch, SketchBlockDefinition,
            SketchBlockInstance, SketchEntity, SketchRelation, SurfaceExtrusion, SurfaceLoft,
            SurfaceRevolution, Sweep, SweepCut, SweepReferenceSurface, Thicken, TreeNode, Unknown,
        };
        Some(match self {
            Operation(feature) => feature,
            Extrusion | SurfaceExtrusion => FeatureClass::Extrude,
            Fillet => FeatureClass::Fillet,
            Chamfer => FeatureClass::Chamfer,
            ProfileFeature => FeatureClass::Sketch,
            SketchBlockDefinition => FeatureClass::SketchBlockDefinition,
            SketchBlockInstance => FeatureClass::SketchBlockInstance,
            ReferencePlane => FeatureClass::ReferencePlane,
            ReferenceAxis => FeatureClass::ReferenceAxis,
            Thicken => FeatureClass::Thicken,
            Sweep | SweepCut | SweepReferenceSurface => FeatureClass::Sweep,
            Loft | LoftCut | SurfaceLoft => FeatureClass::Loft,
            Helix => FeatureClass::Helix,
            HoleWizard => FeatureClass::Hole,
            Revolution | SurfaceRevolution => FeatureClass::Revolve,
            LinearPattern | CircularPattern | CurvePattern | MirrorPattern => FeatureClass::Pattern,
            Combine => FeatureClass::Combine,
            DeleteBody => FeatureClass::DeleteBody,
            CosmeticThread => FeatureClass::CosmeticThread,
            PlanarSurface | OriginProfileFeature | TreeNode(_) | Sketch | SketchEntity
            | SketchRelation(_) | Dimension | LengthParameter | Reference | Auxiliary | Unknown => {
                return None
            }
        })
    }

    pub(crate) fn tree_node(self) -> Option<TreeNodeRole> {
        match self {
            NativeClassKind::TreeNode(role) => Some(role),
            NativeClassKind::OriginProfileFeature => Some(TreeNodeRole::ModelOrigin),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TreeNodeRole {
    Annotations,
    AmbientLight,
    Comments,
    CutListItem,
    CutListQuantity,
    DesignBinder,
    Details,
    DirectionalLight,
    Equations,
    ExplodedViews,
    Favorites,
    FeatureFolder,
    History,
    LightsAndCameras,
    LiveSections,
    Markups,
    MateReferences,
    Materials,
    Measurements,
    ModelOrigin,
    Notes,
    PointLight,
    SelectionSets,
    Sensors,
    SheetMetal,
    SolidBodies,
    SpotLight,
    SurfaceBodies,
    Tables,
}

pub(crate) fn are_variants(left: &str, right: &str) -> bool {
    let left = native_object_class(left);
    matches!(
        left,
        NativeClassKind::Extrusion | NativeClassKind::ProfileFeature
    ) && left == native_object_class(right)
}

pub(crate) fn native_object_class(name: &str) -> NativeClassKind {
    match name {
        "moExtrusion_c" | "moICE_c" | "moCut_c" | "moBossThin_c" | "moCutThin_c" => {
            NativeClassKind::Extrusion
        }
        "moExtruRefSurface_c" => NativeClassKind::SurfaceExtrusion,
        "Fillet_c" => NativeClassKind::Fillet,
        "Chamfer_c" => NativeClassKind::Chamfer,
        "moOriginProfileFeature_c" => NativeClassKind::OriginProfileFeature,
        "moProfileFeature_c" | "mo3DProfileFeature_c" => NativeClassKind::ProfileFeature,
        "moSketchBlockDef_c" => NativeClassKind::SketchBlockDefinition,
        "moSketchBlockInst_c" => NativeClassKind::SketchBlockInstance,
        "moRefPlane_c" => NativeClassKind::ReferencePlane,
        "moRefAxis_c" => NativeClassKind::ReferenceAxis,
        "moThicken_c" => NativeClassKind::Thicken,
        "moPLine_c" => NativeClassKind::Operation(FeatureClass::SplitFace),
        "moPLineProject_c"
        | "moPLineProjIdRep_c"
        | "moPLineSurfIdRep_c"
        | "moPerBodyChooserDataWithFileName_c" => NativeClassKind::Auxiliary,
        "moSweep_c" | "moWeldMemberFeat_c" => NativeClassKind::Sweep,
        "moSweepCut_c" => NativeClassKind::SweepCut,
        "moSweepRefSurface_c" => NativeClassKind::SweepReferenceSurface,
        "moBlend_c" | "moNetBlend_c" => NativeClassKind::Loft,
        "moBlendCut_c" => NativeClassKind::LoftCut,
        "moBlendRefSurface_c" => NativeClassKind::SurfaceLoft,
        "moHelix_c" => NativeClassKind::Helix,
        "moSweepThread_c" => NativeClassKind::Operation(FeatureClass::Thread),
        "moHoleWzd_c" => NativeClassKind::HoleWizard,
        "moRevolution_c" | "moRevCut_c" | "moRevolutionThin_c" | "moRevCutThin_c" => {
            NativeClassKind::Revolution
        }
        "moRevolvRefSurf_c" => NativeClassKind::SurfaceRevolution,
        "moLPattern_c" => NativeClassKind::LinearPattern,
        "moCirPattern_c" => NativeClassKind::CircularPattern,
        "moCurvePattern_c" => NativeClassKind::CurvePattern,
        "moMirrorPattern_c" | "moMirrorSolid_c" => NativeClassKind::MirrorPattern,
        "moAPattern_c" => NativeClassKind::Operation(FeatureClass::Pattern),
        "moSketchPattern_c" => NativeClassKind::Operation(FeatureClass::Pattern),
        "moTablePattern_c" => NativeClassKind::Operation(FeatureClass::Pattern),
        "moMoldShutOffSrf_c" => NativeClassKind::Operation(FeatureClass::FilledSurface),
        "moCompositeCurve_c" => NativeClassKind::Operation(FeatureClass::CompositeCurve),
        "moCombineBodies_c" => NativeClassKind::Combine,
        "moDeleteBody_c" => NativeClassKind::DeleteBody,
        "moDome_c" => NativeClassKind::Operation(FeatureClass::Dome),
        "moRib_c" => NativeClassKind::Operation(FeatureClass::Rib),
        "moShell_c" => NativeClassKind::Operation(FeatureClass::Shell),
        "moDraft_c" => NativeClassKind::Operation(FeatureClass::Draft),
        "moEmboss_c" => NativeClassKind::Operation(FeatureClass::Wrap),
        "moOffsetRefSurface_c" => NativeClassKind::Operation(FeatureClass::OffsetSurface),
        "moSewRefSurface_c" => NativeClassKind::Operation(FeatureClass::KnitSurface),
        "moFillRefSurface_c" => NativeClassKind::Operation(FeatureClass::FilledSurface),
        "moTrimRefSurface_c" => NativeClassKind::Operation(FeatureClass::TrimSurface),
        "moExtendRefSurface_c" | "moUnTrimRefSurf_c" => {
            NativeClassKind::Operation(FeatureClass::ExtendSurface)
        }
        "moBending_c" => NativeClassKind::Operation(FeatureClass::Flex),
        "moRuledSrfFromEdge_c" => NativeClassKind::Operation(FeatureClass::RuledSurface),
        "moSurfCut_c" => NativeClassKind::Operation(FeatureClass::CutWithSurface),
        "moSculpt_c" => NativeClassKind::Operation(FeatureClass::Intersect),
        "moPlanarSurface_c" => NativeClassKind::PlanarSurface,
        "moDelFace_c" => NativeClassKind::Operation(FeatureClass::DeleteFace),
        "moReplaceFace_c" => NativeClassKind::Operation(FeatureClass::ReplaceFace),
        "moMoveFace_c" => NativeClassKind::Operation(FeatureClass::MoveFace),
        "moMoveCopyBody_c" => NativeClassKind::Operation(FeatureClass::MoveBody),
        "moScale_c" => NativeClassKind::Operation(FeatureClass::Scale),
        "VarFillet_c" => NativeClassKind::Fillet,
        "moRefPoint_c" => NativeClassKind::Operation(FeatureClass::ReferencePoint),
        "moCoordSys_c" => NativeClassKind::Operation(FeatureClass::CoordinateSystem),

        "moDetailCabinet_c" => NativeClassKind::TreeNode(TreeNodeRole::Annotations),
        "moDetailFolder_c" => NativeClassKind::TreeNode(TreeNodeRole::Details),
        "moCommentsFolder_c" => NativeClassKind::TreeNode(TreeNodeRole::Comments),
        "moCosmeticThread_c" | "moDerivedCosmeticThread_c" => NativeClassKind::CosmeticThread,
        "moCutListFolder_c" => NativeClassKind::TreeNode(TreeNodeRole::CutListItem),
        "moDocsFolder_c" => NativeClassKind::TreeNode(TreeNodeRole::DesignBinder),
        "moEnvFolder_c" => NativeClassKind::TreeNode(TreeNodeRole::LightsAndCameras),
        "moEqnFolder_c" => NativeClassKind::TreeNode(TreeNodeRole::Equations),
        "moFavoriteFolder_c" => NativeClassKind::TreeNode(TreeNodeRole::Favorites),
        "moFtrFolder_c"
        | "moFoldUpDownSketchFolder_c"
        | "moRefPlaneFtrFolder_c"
        | "moRefAxisFtrFolder_c"
        | "moRefPointFtrFolder_c"
        | "moProfileFtrFolder_c"
        | "moCurveFtrFolder_c" => NativeClassKind::TreeNode(TreeNodeRole::FeatureFolder),
        "moHistoryFolder_c" => NativeClassKind::TreeNode(TreeNodeRole::History),
        "moLiveSectionFolder_c" => NativeClassKind::TreeNode(TreeNodeRole::LiveSections),
        "moInkMarkupFolder_c" | "moInkMarkupView_c" => {
            NativeClassKind::TreeNode(TreeNodeRole::Markups)
        }
        "moMateReferenceGroupFolder_c"
        | "moPosGroupFolder_c"
        | "moMateCoincident"
        | "moMateConcentric"
        | "moMateParallel"
        | "moMatePerpendicular"
        | "moMateTangent"
        | "moMateDistanceDim_c"
        | "moMatePlanarAngleDim_c" => NativeClassKind::TreeNode(TreeNodeRole::MateReferences),
        "moMaterialFolder_c" => NativeClassKind::TreeNode(TreeNodeRole::Materials),
        "moNotesAreaFtrFolder_c" => NativeClassKind::TreeNode(TreeNodeRole::Notes),
        "moSelectionSetFolder_c" => NativeClassKind::TreeNode(TreeNodeRole::SelectionSets),
        "moMeasurementFolder_c" => NativeClassKind::TreeNode(TreeNodeRole::Measurements),
        "moSensorFolder_c" | "moSensor_c" => NativeClassKind::TreeNode(TreeNodeRole::Sensors),
        "moSolidBodyFolder_c"
        | "moFeatSolidBodyFolder_c"
        | "moFeatGraphicsBodyFolder_c"
        | "moMeshBodyFeatureFolder_c" => NativeClassKind::TreeNode(TreeNodeRole::SolidBodies),
        "moSurfaceBodyFolder_c" | "moFeatSurfaceBodyFolder_c" | "moMoldSrfBodyFolder_c" => {
            NativeClassKind::TreeNode(TreeNodeRole::SurfaceBodies)
        }
        "moTableFolder_c"
        | "moConfigTableFolder_c"
        | "moConfigTableFeature_c"
        | "moDesignTableFeature_c"
        | "moNativeConfigurationTableFeature_c" => NativeClassKind::TreeNode(TreeNodeRole::Tables),
        "moAmbientLight_c" => NativeClassKind::TreeNode(TreeNodeRole::AmbientLight),
        "moDirectionLight_c" => NativeClassKind::TreeNode(TreeNodeRole::DirectionalLight),
        "moPointLight_c" => NativeClassKind::TreeNode(TreeNodeRole::PointLight),
        "moSpotLight_c" => NativeClassKind::TreeNode(TreeNodeRole::SpotLight),

        "sgSketch" => NativeClassKind::Sketch,
        "sgArcHandle" | "sgEntHandle" | "sgLineHandle" | "sgPointHandle" | "sgSplineHandle" => {
            NativeClassKind::SketchEntity
        }
        "sgLLDist" => NativeClassKind::SketchRelation(FeatureInputRelationFamily::LineLineDistance),
        "sgPntPntDist" => {
            NativeClassKind::SketchRelation(FeatureInputRelationFamily::PointPointDistance)
        }
        "sgPntLineDist" => {
            NativeClassKind::SketchRelation(FeatureInputRelationFamily::PointLineDistance)
        }
        "sgPntPntHorDist" => NativeClassKind::SketchRelation(
            FeatureInputRelationFamily::PointPointHorizontalDistance,
        ),
        "sgPntPntVertDist" => {
            NativeClassKind::SketchRelation(FeatureInputRelationFamily::PointPointVerticalDistance)
        }
        "sgAnglDim" => NativeClassKind::SketchRelation(FeatureInputRelationFamily::Angle),
        "sgCircleDim" => {
            NativeClassKind::SketchRelation(FeatureInputRelationFamily::CircleDiameter)
        }
        "ParallelPlaneDistanceDim_c"
        | "ThreeDRadiusDim_c"
        | "faceRadiusObject_c"
        | "moDisplayDistanceDim_c"
        | "moDisplayRadialDim_c"
        | "moFeatureDimHandle_c"
        | "moSkDimHandleRadial_c"
        | "moSkDimHandleValG2_c"
        | "moSkDimHandleOffset_c"
        | "moSkDimHandleLinearPattCnt_c"
        | "moDisplayAngularDim_c"
        | "moDisplayDim_c"
        | "moDisplayLinearPattCntDim_c"
        | "moNumberDim_c"
        | "moScalerDim_c"
        | "AngleDim_c" => NativeClassKind::Dimension,
        "sgDimEntityHelpData_c" | "sgLinearPattCntDim" | "sgOffsetDim" | "sgSkOffsetDim" => {
            NativeClassKind::Dimension
        }
        "moLengthParameter_c" => NativeClassKind::LengthParameter,
        "moCompEdge_c"
        | "moCompFace_c"
        | "moCompFeature_c"
        | "moCompRefPlane_c"
        | "moCompReferenceCurve_c"
        | "moCompSketchEntHandle_c"
        | "moCompSolidBody_c"
        | "moCompSurfaceBody_c"
        | "moCompVertex_c"
        | "moConstSurfRef_w"
        | "moEdgeRef_c"
        | "moEndPointRef_w"
        | "moFaceRef_c"
        | "moGeneralCurveRef_w"
        | "moLineRef_w"
        | "moSingleFaceRef_w"
        | "moSolidRef_w"
        | "moVertexRef_c" => NativeClassKind::Reference,
        "moBBoxCenterData_c"
        | "moDefaultRefPlnData_c"
        | "moEndFace3IntSurfIdRep_c"
        | "moEndFaceSurfIdRep_c"
        | "moEndSpec_c"
        | "moExtObject_c"
        | "moFavoriteHandle_c"
        | "moFilletSurfIdRep_c"
        | "moFR_c"
        | "moFromEndSpec_c"
        | "moFromSktEnt3IntSurfIdRep_c"
        | "moFromSktEntSurfIdRep_c"
        | "moLineBackedUpData_c"
        | "moPerBodyChooserData_c"
        | "moPointBackedUpData_c"
        | "moSketchChain_c"
        | "moSketchExtRef_w"
        | "moSketchRegion_c"
        | "moSurfaceIdRep_c"
        | "moMirPatternSurfIdRep_c"
        | "moMirPatternSurfIdRep2_c"
        | "moWzdHoleSurfIdRep_c"
        | "sgExtEnt_c" => NativeClassKind::Auxiliary,
        _ => NativeClassKind::Unknown,
    }
}

pub(crate) fn classify_xml_element(tag: &str) -> Option<FeatureClass> {
    Some(match tag {
        "Sketch" => FeatureClass::Sketch,
        "Plane" | "ReferencePlane" => FeatureClass::ReferencePlane,
        "ReferenceAxis" => FeatureClass::ReferenceAxis,
        "ReferencePoint" => FeatureClass::ReferencePoint,
        "CoordinateSystem" | "ReferenceCoordinateSystem" => FeatureClass::CoordinateSystem,
        "EquationDrivenCurve" | "EquationCurve" => FeatureClass::EquationCurve,
        "ProjectedCurve" | "ProjectionCurve" => FeatureClass::ProjectedCurve,
        "CompositeCurve" => FeatureClass::CompositeCurve,
        "Helix" | "HelixSpiral" | "Helix/Spiral" => FeatureClass::Helix,
        "Wrap" => FeatureClass::Wrap,
        "Extrusion" | "Cut" => FeatureClass::Extrude,
        "Fillet" => FeatureClass::Fillet,
        "Chamfer" => FeatureClass::Chamfer,
        "Shell" => FeatureClass::Shell,
        "Thicken" | "Thickness" => FeatureClass::Thicken,
        "OffsetSurface" => FeatureClass::OffsetSurface,
        "KnitSurface" | "Knit" => FeatureClass::KnitSurface,
        "FilledSurface" | "FillSurface" => FeatureClass::FilledSurface,
        "TrimSurface" | "SurfaceTrim" => FeatureClass::TrimSurface,
        "ExtendSurface" | "SurfaceExtend" => FeatureClass::ExtendSurface,
        "RuledSurface" | "SurfaceRuled" => FeatureClass::RuledSurface,
        "Draft" => FeatureClass::Draft,
        "Combine" => FeatureClass::Combine,
        "CutWithSurface" | "SurfaceCut" => FeatureClass::CutWithSurface,
        "Intersect" => FeatureClass::Intersect,
        "DeleteBody" | "KeepBody" => FeatureClass::DeleteBody,
        "DeleteFace" => FeatureClass::DeleteFace,
        "ReplaceFace" => FeatureClass::ReplaceFace,
        "MoveFace" => FeatureClass::MoveFace,
        "MoveBody" | "MoveCopyBody" => FeatureClass::MoveBody,
        "Dome" => FeatureClass::Dome,
        "Flex" => FeatureClass::Flex,
        "Scale" => FeatureClass::Scale,
        "Hole" | "HoleWizard" => FeatureClass::Hole,
        "Revolve" | "Revolution" => FeatureClass::Revolve,
        "Pattern" | "Mirror" => FeatureClass::Pattern,
        "Sweep" | "Surface-Sweep" => FeatureClass::Sweep,
        "Loft" | "Boundary" => FeatureClass::Loft,
        "Rib" => FeatureClass::Rib,
        _ => return None,
    })
}

pub(crate) fn classify_type_token(kind: &str) -> Option<FeatureClass> {
    Some(match kind {
        "Plane" => FeatureClass::ReferencePlane,
        "BossExtrude" | "CutExtrude" | "Extrude" | "Surface-Extrude" => FeatureClass::Extrude,
        "Helix" | "HelixSpiral" | "Helix/Spiral" => FeatureClass::Helix,
        "Surface-Sweep" | "Sweep" | "Cut-Sweep" => FeatureClass::Sweep,
        "Thicken" | "Thickness" => FeatureClass::Thicken,
        "LinearPattern" | "CircularPattern" | "CrvPattern" | "CurvePattern"
        | "CurveDrivenPattern" | "CirPattern" | "Mirror" => FeatureClass::Pattern,
        "BossLoft" | "CutLoft" | "BoundaryBoss" | "BoundaryCut" | "Loft" | "Cut-Loft"
        | "Surface-Loft" => FeatureClass::Loft,
        "Body-Delete" | "Body-Delete/Keep " | "Body-Delete/Keep" => FeatureClass::DeleteBody,
        "Body-Move/Copy" => FeatureClass::MoveBody,
        "Scale" => FeatureClass::Scale,
        "Dome" => FeatureClass::Dome,
        "Rib" => FeatureClass::Rib,
        "Shell" => FeatureClass::Shell,
        "Draft" => FeatureClass::Draft,
        "Split Line" => FeatureClass::SplitFace,
        "Surface-Offset" => FeatureClass::OffsetSurface,
        "Surface-Knit" => FeatureClass::KnitSurface,
        "Surface-Fill" => FeatureClass::FilledSurface,
        "Surface-Trim" => FeatureClass::TrimSurface,
        "Surface-Extend" => FeatureClass::ExtendSurface,
        "Ruled Surface" => FeatureClass::RuledSurface,
        "SurfaceCut" => FeatureClass::CutWithSurface,
        "Intersect" => FeatureClass::Intersect,
        "DeleteFace" => FeatureClass::DeleteFace,
        "Move Face" => FeatureClass::MoveFace,
        "VarFillet" => FeatureClass::Fillet,
        "3DPoint" => FeatureClass::ReferencePoint,
        "Coordinate System" => FeatureClass::CoordinateSystem,
        _ => return None,
    })
}

/// Design-intent role declared by a feature-input class.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum FeatureInputClassRole {
    /// Modeling operation or construction feature.
    Feature,
    /// Sketch container.
    Sketch,
    /// Sketch geometry handle.
    SketchEntity,
    /// Geometric sketch relation.
    SketchConstraint,
    /// Driving or driven dimension.
    Dimension,
    /// Scalar feature parameter.
    Parameter,
    /// Reference to another model object.
    Reference,
    /// Supporting serialization object.
    Auxiliary,
    /// Class with no typed role.
    #[default]
    Native,
}

/// Native sketch-relation family.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum FeatureInputRelationFamily {
    /// Diameter of one circular sketch entity.
    CircleDiameter,
    /// Distance between two line loci.
    LineLineDistance,
    /// Distance between two point loci.
    PointPointDistance,
    /// Distance between a point locus and a line locus.
    PointLineDistance,
    /// Horizontal distance between two point loci.
    PointPointHorizontalDistance,
    /// Vertical distance between two point loci.
    PointPointVerticalDistance,
    /// Angle between two entity loci.
    Angle,
}

#[cfg(test)]
mod tests {
    use super::FeatureClass;
    use crate::classification::PrincipalPlane;
    use crate::records::Feature;
    use crate::records::FeatureSource;
    use crate::records::{classify, principal_plane_with_siblings};
    use crate::test_support::history::bare_feature;

    fn feature(xml_tag: &str, name: &str, kind: &str, input_class: Option<&str>) -> Feature {
        Feature {
            xml_tag: xml_tag.into(),
            name: name.into(),
            kind: kind.into(),
            input_class: input_class.map(str::to_owned),
            ..bare_feature("feature")
        }
    }

    #[test]
    fn display_name_does_not_classify_an_object() {
        assert_eq!(classify(&feature("Feature", "Plane", "Custom", None)), None);
        assert_eq!(classify(&feature("Feature", "Plano", "Custom", None)), None);
    }

    #[test]
    fn native_identity_is_independent_of_display_name() {
        assert_eq!(
            classify(&feature(
                "Feature",
                "arbitrary",
                "Custom",
                Some("moRefPlane_c")
            )),
            Some(FeatureClass::ReferencePlane)
        );
        assert_eq!(
            classify(&feature("Extrusion", "arbitrary", "Custom", None)),
            Some(FeatureClass::Extrude)
        );
        assert_eq!(
            classify(&feature("Feature", "arbitrary", "Plane", None)),
            Some(FeatureClass::ReferencePlane)
        );
    }

    #[test]
    fn classless_plane_triplet_has_principal_plane_identity() {
        let mut planes = [
            feature("Feature", "localized front", "Plane", None),
            feature("Feature", "localized top", "Plane", None),
            feature("Feature", "localized right", "Plane", None),
        ];
        for (plane, source) in planes.iter_mut().zip([2, 3, 4]) {
            plane.source_id = FeatureSource::from_value(source);
        }

        assert_eq!(
            principal_plane_with_siblings(&planes[0], &planes),
            Some(PrincipalPlane::Front)
        );
        assert_eq!(
            principal_plane_with_siblings(&planes[1], &planes),
            Some(PrincipalPlane::Top)
        );
        assert_eq!(
            principal_plane_with_siblings(&planes[2], &planes),
            Some(PrincipalPlane::Right)
        );
    }

    #[test]
    fn a_plane_triplet_at_the_first_source_ids_has_principal_plane_identity() {
        let triplet = |first: u32| {
            [0, 1, 2].map(|offset| Feature {
                source_id: FeatureSource::from_value(first + offset),
                ..feature("Feature", "Plane", "Plane", Some("moRefPlane_c"))
            })
        };
        let roles = |planes: &[Feature]| {
            planes
                .iter()
                .map(|plane| principal_plane_with_siblings(plane, planes))
                .collect::<Vec<_>>()
        };
        let named = [
            Some(PrincipalPlane::Front),
            Some(PrincipalPlane::Top),
            Some(PrincipalPlane::Right),
        ];
        assert_eq!(roles(&triplet(1)), named);
        assert_eq!(roles(&triplet(2)), named);
        assert_eq!(roles(&triplet(3)), [None; 3]);
    }

    #[test]
    fn conflicting_native_identities_are_not_classified() {
        assert_eq!(
            classify(&feature(
                "Extrusion",
                "arbitrary",
                "BossExtrude",
                Some("moSweep_c")
            )),
            None
        );
    }

    #[test]
    fn thin_extrusion_classes_are_extrusions() {
        for class in ["moBossThin_c", "moCutThin_c"] {
            assert_eq!(
                super::native_object_class(class),
                super::NativeClassKind::Extrusion
            );
            assert_eq!(
                classify(&feature("Feature", "arbitrary", "Custom", Some(class))),
                Some(FeatureClass::Extrude)
            );
        }
    }
}
