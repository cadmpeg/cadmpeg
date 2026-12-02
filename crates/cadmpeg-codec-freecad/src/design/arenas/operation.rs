// SPDX-License-Identifier: Apache-2.0
//! The copies of operations in the feature arena.

use cadmpeg_ir::features::binders::{
    BinderConstruction, BinderCopyOnChange, BinderLifecycle, BinderOffset, BinderOffsetJoin,
    BinderPlacement, BinderSource, BinderTarget,
};
use cadmpeg_ir::features::direct_edit::{DraftAnchor, DraftPull, ScaleCenter, ScaleFactors};
use cadmpeg_ir::features::edge_treatments::{ChamferGroup, ChamferSpec, FilletGroup, RadiusSpec};
use cadmpeg_ir::features::extents::{
    AngularTermination, ExtrudeDirection as ArenaDirection, ExtrudeExtent, ExtrudeSide,
    ExtrudeStart, ExtrusionDirectionSource, LinearTermination,
};
use cadmpeg_ir::features::geometry::{
    FeatureCircularArc, FeatureCoordinateFrame, FeatureDatumPlaneFrame, FeatureDirection3,
    FeatureEllipticArc, FeatureLineSegment, FeaturePolyline, FeatureRigidPlacement, FinitePoint3,
};
use cadmpeg_ir::features::holes::{
    CounterdrillDiameters, HoleBottom, HoleConstruction, HoleKind, HoleProfileFilter, HoleShape,
    HoleSpecification, HoleThreadDepth, ThreadHand,
};
use cadmpeg_ir::features::operation_settings::{
    BooleanKind, BooleanOp, CombineDestination, GeometryImportFormat, RuledCurveOrientation,
    ShellJoin, ShellMode,
};
use cadmpeg_ir::features::parameters::PolygonSideCount;
use cadmpeg_ir::features::patterns::{
    CompositePattern, PatternKind, PatternScaleCenter, PatternSeed, PatternStage, PatternTransform,
    StagePatternKind,
};
use cadmpeg_ir::features::primitives::{PrimitiveSolid, PrimitiveSolidKind};
use cadmpeg_ir::features::profiles::{LoftSection, PathRef, PlanarProfileRef, ProfileRef};
use cadmpeg_ir::features::revolve::{
    PartialRevolveConstruction, RevolutionAxis, RevolutionFuseOrder, RevolveConstruction,
    RevolveExtent,
};
use cadmpeg_ir::features::selections::{
    BodySelection, DistinctMembers, EdgeSelection, FaceSelection, NonEmptyMembers,
};
use cadmpeg_ir::features::surface_inputs::SurfaceProjectionMode;
use cadmpeg_ir::features::sweeps::{
    FaceMaker, HelicalSweepConstruction, HelicalSweepLaw, HelicalSweepTravel,
    HelixConstructionStyle, HelixShape, InnerWireTaper, SolidSweepOperation, SweepOrientation,
    SweepSection, SweepShape, SweepTransformation, SweepTransition,
};
use cadmpeg_ir::features::tree::{FeatureTreeNodeRole, TreeChildren};
use cadmpeg_ir::features::{
    CombineOperands, FeatureId, FeatureOperation, SectionOperands, SketchFeatureBinding,
};
use cadmpeg_ir::geometry::procedural_curves::DirectedParameterRange;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::{
    Angle, FiniteReal, Length, NonNegativeLength, NonZeroLength, PositiveAngle, PositiveLength,
    PositiveReal, SlopeAngle,
};
use cadmpeg_ir::transform::Transform;

use crate::design::binder::{
    ReadBindMode, ReadBinder, ReadBinderForm, ReadBinderTarget, ReadCopyOnChange, ReadSubShape,
};
use crate::design::body::{ReadBody, ReadImport, ReadImportFormat};
use crate::design::combine::{ReadCombine, ReadCombineOp, ReadOperands};
use crate::design::curve::{
    ReadCurve, ReadHelix, ReadProjection, ReadProjectionMode, ReadRise, ReadSection,
};
use crate::design::datum::{ReadDatum, ReadElement};
use crate::design::dressup::{
    ReadChamfer, ReadChamferSize, ReadDraft, ReadFillet, ReadOffsetJoin, ReadOffsetMode,
    ReadThickness, ThicknessClass,
};
use crate::design::extrude::{
    ReadDirection, ReadDirectionSource, ReadExtent, ReadExtrude, ReadInnerTaper, ReadSide,
    ReadTermination,
};
use crate::design::helical_sweep::{ReadHelicalSweep, ReadHelixMode};
use crate::design::hole::{ReadBottom, ReadCut, ReadFit, ReadHole, ReadThread, ReadThreadDepth};
use crate::design::loft::ReadLoft;
use crate::design::operand::{
    ReadBoolean, ReadEdges, ReadFaces, ReadMultiFace, ReadPath, ReadProfile, ReadSelection,
};
use crate::design::operation::ReadOperation;
use crate::design::pattern::{
    ReadLayout, ReadLinear, ReadPattern, ReadPolar, ReadSeeds, ReadSpacing, ReadStage,
};
use crate::design::pipe::{
    PipeFamily, ReadOrientation, ReadPipe, ReadTransformation, ReadTransition,
};
use crate::design::primitive::{ReadPlane, ReadPrimitive, ReadSolid};
use crate::design::revolve::{ReadAngular, ReadFuseOrder, ReadRevolve, ReadRevolveExtent};
use crate::design::shape_copy::{ReadFactors, ReadMirror, ReadOffset, ReadOffsetExtent, ReadScale};
use crate::design::surface::{ReadFace, ReadRuled, ReadRuledOrientation};

const DEFAULT_PART_SPIRAL_SEGMENT_TURNS: f64 = 1.0;
const DEFAULT_TOLERANCE: f64 = 0.1;

impl ReadOperation {
    /// The copy of an object of class `kind`, at `frame` where it is a
    /// primitive. `None` where the arena refuses the operation.
    pub(super) fn arena(&self, kind: &str, frame: Option<Transform>) -> Option<FeatureOperation> {
        let selected = |read: &ReadSelection| BodySelection::Native(read.property.clone());
        Some(match self {
            Self::Native(parameters) => FeatureOperation::Native {
                kind: kind.to_owned().into(),
                parameters: parameters.clone(),
            },
            Self::Sketch(sketch) => FeatureOperation::Sketch {
                sketch: SketchFeatureBinding::Planar(Some(sketch.clone())),
            },
            Self::Spreadsheet => FeatureOperation::TreeNode {
                role: FeatureTreeNodeRole::Equations,
                children: TreeChildren::default(),
            },
            Self::Body(read) => return read.arena(),
            Self::Stored => FeatureOperation::StoredGeometry {},
            Self::FeatureBase(source) => FeatureOperation::DerivedGeometry {
                source: source.clone(),
            },
            Self::Import(read) => return read.arena(),
            Self::Refine(read) => FeatureOperation::RefineShape {
                source: selected(read),
            },
            Self::Reverse(read) => FeatureOperation::ReverseShape {
                source: selected(read),
            },
            Self::Datum(read) => return read.arena(),
            Self::Extrude(read) => read.arena(),
            Self::Revolve(read) => read.arena(),
            Self::Loft(read) => read.arena(),
            Self::Pipe(read) => read.arena(),
            Self::HelicalSweep(read) => return read.arena(),
            Self::Primitive(read) => return read.arena(frame),
            Self::Plane(read) => read.arena(),
            Self::Hole(read) => return read.arena(),
            Self::Fillet(read) => read.arena(),
            Self::Chamfer(read) => read.arena(),
            Self::Thickness(read) => read.arena(),
            Self::Draft(read) => read.arena(),
            Self::Combine(read) => return read.arena(),
            Self::Compound(read) => FeatureOperation::Compound {
                members: selected(read),
            },
            Self::Binder(read) => return read.arena(),
            Self::Pattern(read) => return read.arena(),
            Self::Mirror(read) => read.arena(),
            Self::Scale(read) => read.arena(),
            Self::Offset(read) => read.arena(),
            Self::Face(read) => return read.arena(),
            Self::Ruled(read) => read.arena(),
            Self::Curve(read) => return read.arena(),
            Self::Helix(read) => return read.arena(),
            Self::Section(read) => return read.arena(),
            Self::Projection(read) => read.arena(),
        })
    }
}

impl ReadProfile {
    fn planar(&self) -> PlanarProfileRef {
        match self {
            Self::Sketch(id) => PlanarProfileRef::Sketch(id.clone()),
            Self::Feature(id) => PlanarProfileRef::Feature(id.clone()),
            Self::Native(name) => PlanarProfileRef::Native(name.clone()),
            Self::Unresolved(owner) => PlanarProfileRef::Unresolved(owner.clone()),
            Self::Elements { whole, .. } => whole.planar(),
        }
    }
}

impl ReadProfile {
    fn arena(&self) -> ProfileRef {
        ProfileRef::Planar(self.planar())
    }
}

impl ReadBoolean {
    fn arena(self) -> BooleanOp {
        match self {
            Self::NewBody => BooleanOp::NewBody,
            Self::Join => BooleanOp::Join,
            Self::Cut => BooleanOp::Cut,
            Self::Intersect => BooleanOp::Intersect,
        }
    }
}

impl ReadFaces {
    fn arena(&self) -> FaceSelection {
        let native = self.selection.property.clone();
        if self.resolved.is_empty() {
            FaceSelection::Native(native)
        } else {
            FaceSelection::Resolved {
                faces: self.resolved.clone(),
                native,
            }
        }
    }
}

impl ReadPath {
    fn arena(&self) -> PathRef {
        if self.resolved.is_empty() {
            PathRef::Native(self.selection.property.clone())
        } else {
            PathRef::Edges(self.resolved.clone())
        }
    }
}

impl ReadEdges {
    fn arena(&self) -> EdgeSelection {
        match self {
            Self::All(_) => EdgeSelection::All,
            Self::Named { base, resolved, .. } if resolved.is_empty() => {
                EdgeSelection::Native(base.property.clone())
            }
            Self::Named { base, resolved, .. } => EdgeSelection::Resolved {
                edges: resolved.clone(),
                native: base.property.clone(),
            },
        }
    }
}

impl ReadMultiFace {
    fn arena(self) -> Option<bool> {
        match self {
            Self::None => None,
            Self::Absent => Some(false),
            Self::Stored(allow) => Some(allow),
        }
    }
}

impl ReadBody {
    /// `None` where a feature is listed twice.
    fn arena(&self) -> Option<FeatureOperation> {
        Some(FeatureOperation::TreeNode {
            role: FeatureTreeNodeRole::SolidBodies,
            children: TreeChildren::new(self.children.clone(), self.tip.clone()).ok()?,
        })
    }
}

impl ReadImport {
    fn arena(&self) -> Option<FeatureOperation> {
        Some(FeatureOperation::ImportedGeometry {
            path: self.path.clone().try_into().ok()?,
            format: match self.format {
                ReadImportFormat::Step => GeometryImportFormat::Step,
                ReadImportFormat::Iges => GeometryImportFormat::Iges,
                ReadImportFormat::Brep => GeometryImportFormat::Brep,
            },
        })
    }
}

impl ReadDatum {
    /// `None` where the arena refuses the frame.
    fn arena(&self) -> Option<FeatureOperation> {
        Some(match self.element {
            ReadElement::Plane => FeatureOperation::DatumPlane {
                frame: FeatureDatumPlaneFrame::new(self.origin, self.z_axis, self.x_axis)?,
            },
            ReadElement::Line => FeatureOperation::datum_axis(
                FinitePoint3::new(self.origin)?,
                FeatureDirection3::new(self.z_axis)?,
            ),
            ReadElement::Point => FeatureOperation::DatumPoint {
                position: FinitePoint3::new(self.origin)?,
                construction: None,
            },
            ReadElement::Frame => FeatureOperation::DatumCoordinateSystem {
                frame: FeatureCoordinateFrame::new(
                    self.origin,
                    self.x_axis,
                    self.y_axis,
                    self.z_axis,
                )?,
            },
        })
    }
}

impl ReadExtrude {
    fn arena(&self) -> FeatureOperation {
        let face_maker = self
            .face_maker
            .as_ref()
            .and_then(|class| FaceMaker::new(class.clone()));
        let inner_wire_taper = self.inner_wire_taper.map(|taper| match taper {
            ReadInnerTaper::Inverted => InnerWireTaper::Inverted,
            ReadInnerTaper::SameAsOuter => InnerWireTaper::SameAsOuter,
        });
        FeatureOperation::Extrude {
            profile: self.profile.arena(),
            direction: arena_direction(&self.direction),
            start: ExtrudeStart::ProfilePlane {},
            extent: arena_extent(&self.extent),
            op: self.boolean.arena(),
            solid: self.solid,
            face_maker,
            inner_wire_taper,
            length_along_profile_normal: self.along_profile_normal,
            allow_multi_profile_faces: self.allow_multi_profile_faces,
        }
    }
}

fn arena_direction(direction: &ReadDirection) -> ArenaDirection {
    match direction {
        ReadDirection::ProfileNormal => ArenaDirection::ProfileNormal {},
        ReadDirection::ReversedProfileNormal => ArenaDirection::ReversedProfileNormal {},
        ReadDirection::Explicit { vector, source } => ArenaDirection::Explicit {
            vector: FeatureDirection3::from(*vector),
            source: Some(match source {
                ReadDirectionSource::Custom => ExtrusionDirectionSource::Custom {},
                ReadDirectionSource::Edge(property) => ExtrusionDirectionSource::Edge {
                    reference: PathRef::Native(property.clone()),
                },
                ReadDirectionSource::ProfileNormal => ExtrusionDirectionSource::ProfileNormal {},
            }),
        },
    }
}

fn arena_extent(extent: &ReadExtent) -> ExtrudeExtent {
    let side = |side: &ReadSide| ExtrudeSide {
        termination: arena_termination(&side.termination),
        draft: side.draft,
    };
    match extent {
        ReadExtent::OneSided { side: value } => ExtrudeExtent::OneSided { side: side(value) },
        ReadExtent::TwoSided { first, second } => ExtrudeExtent::TwoSided {
            first: side(first),
            second: side(second),
        },
        ReadExtent::Symmetric { side: value } => ExtrudeExtent::Symmetric { side: side(value) },
    }
}

fn arena_termination(termination: &ReadTermination) -> LinearTermination {
    match termination {
        ReadTermination::Blind(length) => LinearTermination::Blind { length: *length },
        ReadTermination::ThroughAll => LinearTermination::ThroughAll {},
        ReadTermination::ToFirst => LinearTermination::ToFirst {},
        ReadTermination::ToLast => LinearTermination::ToLast {},
        ReadTermination::ToFace { property, offset } => LinearTermination::ToFace {
            face: FaceSelection::Native(property.clone()),
            offset: *offset,
        },
        ReadTermination::ToShape { property } => LinearTermination::ToShape {
            target: FaceSelection::Native(property.clone()),
        },
    }
}

impl ReadRevolve {
    fn arena(&self) -> FeatureOperation {
        let axis = RevolutionAxis {
            origin: self.origin,
            direction: FeatureDirection3::from(self.direction),
            reference: self
                .reference
                .as_ref()
                .map(|id| PathRef::Native(id.clone())),
        };
        let extent = arena_revolve_extent(&self.extent);
        let face_maker = self
            .face_maker
            .as_ref()
            .and_then(|class| FaceMaker::new(class.clone()));
        let fuse_order = self.fuse_order.map(|order| match order {
            ReadFuseOrder::BaseFirst => RevolutionFuseOrder::BaseFirst,
            ReadFuseOrder::FeatureFirst => RevolutionFuseOrder::FeatureFirst,
        });
        let solid = Some(self.solid);
        let allow_multi_profile_faces = self.allow_multi.arena();
        let construction = match &self.profile {
            Some(profile) => RevolveConstruction::Resolved {
                profile: profile.planar(),
                axis,
                extent,
                solid,
                face_maker,
                fuse_order,
                allow_multi_profile_faces,
            },
            None => RevolveConstruction::Unresolved(PartialRevolveConstruction::Profile {
                axis: Some(axis),
                extent: Some(extent),
                solid,
                face_maker,
                fuse_order,
                allow_multi_profile_faces,
            }),
        };
        FeatureOperation::Revolve {
            construction,
            op: self.boolean.arena(),
        }
    }
}

fn arena_revolve_extent(extent: &ReadRevolveExtent) -> RevolveExtent {
    let termination = |angular: &ReadAngular| match angular {
        ReadAngular::Angle(angle) => AngularTermination::Angle { angle: *angle },
        ReadAngular::ThroughAll => AngularTermination::ThroughAll {},
        ReadAngular::ToFirst => AngularTermination::ToFirst {},
        ReadAngular::ToLast => AngularTermination::ToLast {},
        ReadAngular::ToFace(property) => AngularTermination::ToFace {
            face: FaceSelection::Native(property.clone()),
            offset: None,
        },
    };
    match extent {
        ReadRevolveExtent::OneSided(angular) => RevolveExtent::OneSided {
            termination: termination(angular),
        },
        ReadRevolveExtent::TwoSided { first, second } => RevolveExtent::TwoSided {
            first: termination(first),
            second: termination(second),
        },
        ReadRevolveExtent::Symmetric(angular) => RevolveExtent::Symmetric {
            termination: termination(angular),
        },
    }
}

impl ReadLoft {
    fn arena(&self) -> FeatureOperation {
        FeatureOperation::Loft {
            sections: self
                .sections
                .iter()
                .map(ReadProfile::arena)
                .map(LoftSection::Profile)
                .collect(),
            guidance: cadmpeg_ir::features::LoftGuidance::Guides(Vec::new()),
            op: self.boolean.arena(),
            closed: self.curve.closed,
            solid: self.solid,
            ruled: self.curve.ruled,
            linearize: self.curve.linearize.unwrap_or(false),
            max_degree: self.max_degree,
            allow_multi_profile_faces: self.allow_multi.arena(),
        }
    }
}

impl ReadPipe {
    fn arena(&self) -> FeatureOperation {
        // The arena takes no sub-elements, so it holds one section for
        // neighbours that are elements of one object.
        let mut sections = self
            .sections
            .iter()
            .map(ReadProfile::planar)
            .collect::<Vec<_>>();
        sections.dedup();
        let shape = if let Some(boolean) = self.boolean {
            SweepShape::Solid {
                op: match boolean {
                    ReadBoolean::NewBody => SolidSweepOperation::NewBody,
                    ReadBoolean::Join => SolidSweepOperation::Join,
                    ReadBoolean::Cut => SolidSweepOperation::Cut,
                    ReadBoolean::Intersect => SolidSweepOperation::Intersect,
                },
                section: SweepSection::Profile(sections.remove(0)),
                sections: sections.into_iter().map(SweepSection::Profile).collect(),
            }
        } else {
            SweepShape::Surface {
                section: SweepSection::Profile(sections.remove(0)),
                sections: sections.into_iter().map(SweepSection::Profile).collect(),
            }
        };
        let orientation = self.orientation.clone().unwrap_or(match self.family {
            PipeFamily::Part => ReadOrientation::Frenet,
            PipeFamily::PartDesign => ReadOrientation::CorrectedFrenet,
        });
        let transition = self.transition.unwrap_or(match self.family {
            PipeFamily::Part => ReadTransition::RightCorner,
            PipeFamily::PartDesign => ReadTransition::Transformed,
        });
        FeatureOperation::Sweep {
            shape,
            path: Some(self.path.arena()),
            orientation: Some(match orientation {
                ReadOrientation::CorrectedFrenet => SweepOrientation::CorrectedFrenet {},
                ReadOrientation::Fixed => SweepOrientation::Fixed {},
                ReadOrientation::Frenet => SweepOrientation::Frenet {},
                ReadOrientation::Auxiliary {
                    path,
                    tangent,
                    curvilinear,
                } => SweepOrientation::Auxiliary {
                    path: path.arena(),
                    tangent,
                    curvilinear,
                },
                ReadOrientation::Binormal(direction) => SweepOrientation::Binormal { direction },
            }),
            transition: Some(match transition {
                ReadTransition::Transformed => SweepTransition::Transformed,
                ReadTransition::RightCorner => SweepTransition::RightCorner,
                ReadTransition::RoundCorner => SweepTransition::RoundCorner,
            }),
            transformation: Some(match self.transformation {
                ReadTransformation::Constant => SweepTransformation::Constant,
                ReadTransformation::MultiSection => SweepTransformation::MultiSection,
                ReadTransformation::Linear => SweepTransformation::Linear,
                ReadTransformation::SShape => SweepTransformation::SShape,
                ReadTransformation::Interpolation => SweepTransformation::Interpolation,
            }),
            path_tangent: self.path_tangent,
            linearize: self.linearize.unwrap_or(false),
            twist: None,
            path_extent: None,
            guide_rail: None,
            taper: None,
            scale: None,
            allow_multi_profile_faces: self.allow_multi.arena(),
        }
    }
}

impl ReadHelicalSweep {
    /// `None` where the arena refuses the travel.
    fn arena(&self) -> Option<FeatureOperation> {
        Some(FeatureOperation::HelicalSweep {
            construction: HelicalSweepConstruction {
                profile: self.profile.planar(),
                axis_origin: self.axis_origin,
                axis_direction: self.axis_direction,
                law: match self.mode {
                    ReadHelixMode::PitchHeightAngle => HelicalSweepLaw::PitchHeightAngle,
                    ReadHelixMode::PitchTurnsAngle => HelicalSweepLaw::PitchTurnsAngle,
                    ReadHelixMode::HeightTurnsAngle => HelicalSweepLaw::HeightTurnsAngle,
                    ReadHelixMode::HeightTurnsGrowth => HelicalSweepLaw::HeightTurnsGrowth,
                },
                pitch: self.pitch,
                travel: HelicalSweepTravel::new(self.height, self.growth)?,
                turns: self.turns,
                cone_angle: self.angle,
                left_handed: self.left_handed,
                reversed: self.reversed,
                tolerance: Some(match self.tolerance {
                    Some(tolerance) => tolerance,
                    None => PositiveReal::new(DEFAULT_TOLERANCE)?,
                }),
                allow_multi_profile_faces: self.allow_multi.arena(),
            },
            op: self.boolean.arena(),
        })
    }
}

impl ReadPrimitive {
    /// `None` where the arena refuses a dimension.
    fn arena(&self, frame: Option<Transform>) -> Option<FeatureOperation> {
        use PrimitiveSolidKind as Kind;
        let solid = match &self.solid {
            ReadSolid::Box {
                length,
                width,
                height,
            } => Kind::Box {
                length: *length,
                width: *width,
                height: *height,
            },
            ReadSolid::Cylinder {
                radius,
                height,
                angle,
            } => Kind::Cylinder {
                radius: *radius,
                height: *height,
                angle: *angle,
            },
            ReadSolid::Cone {
                radius1,
                radius2,
                height,
                angle,
            } => Kind::Cone {
                radius1: *radius1,
                radius2: *radius2,
                height: *height,
                angle: *angle,
            },
            ReadSolid::Sphere {
                radius,
                angles: [latitude1, latitude2, longitude],
            } => Kind::Sphere {
                radius: *radius,
                latitude1: *latitude1,
                latitude2: *latitude2,
                longitude: *longitude,
            },
            ReadSolid::Ellipsoid {
                radius1,
                radius2,
                radius3,
                angles: [latitude1, latitude2, longitude],
            } => Kind::Ellipsoid {
                x_radius: *radius2,
                y_radius: if radius3.get() == 0.0 {
                    *radius2
                } else {
                    *radius3
                },
                z_radius: *radius1,
                latitude1: *latitude1,
                latitude2: *latitude2,
                longitude: *longitude,
            },
            ReadSolid::Torus {
                radius1,
                radius2,
                angles: [latitude1, latitude2, longitude],
            } => Kind::Torus {
                major_radius: *radius1,
                minor_radius: *radius2,
                latitude1: *latitude1,
                latitude2: *latitude2,
                longitude: *longitude,
            },
            ReadSolid::Prism {
                sides,
                circumradius,
                height,
            } => Kind::Prism {
                sides: *sides,
                circumradius: *circumradius,
                height: *height,
            },
            ReadSolid::Wedge {
                y: [ymin, ymax],
                base: [xmin, xmax, zmin, zmax],
                top: [x2min, x2max, z2min, z2max],
            } => Kind::Wedge {
                xmin: *xmin,
                ymin: *ymin,
                zmin: *zmin,
                x2min: *x2min,
                z2min: *z2min,
                xmax: *xmax,
                ymax: *ymax,
                zmax: *zmax,
                x2max: *x2max,
                z2max: *z2max,
            },
        };
        Some(FeatureOperation::Primitive {
            solid: PrimitiveSolid::new(solid).ok()?,
            placement: frame.and_then(FeatureRigidPlacement::new),
            op: self.boolean.arena(),
        })
    }
}

impl ReadPlane {
    fn arena(&self) -> FeatureOperation {
        FeatureOperation::PlanarPatch {
            length: self.length,
            width: self.width,
        }
    }
}

impl ReadHole {
    /// `None` where the arena cannot hold the profile.
    fn arena(&self) -> Option<FeatureOperation> {
        let kind = match self.cut {
            ReadCut::Plain => HoleKind::Simple,
            ReadCut::Counterbore { diameter, depth } => HoleKind::Counterbore { diameter, depth },
            ReadCut::Countersink { diameter, angle } => HoleKind::Countersink { diameter, angle },
            ReadCut::Counterdrill {
                diameter,
                depth,
                angle,
            } => HoleKind::Counterdrill {
                diameters: CounterdrillDiameters::new(diameter, None).ok()?,
                depth,
                angle,
            },
        };
        // The reader refuses a filter that selects nothing.
        let filter = match (self.centers.points, self.centers.circles, self.centers.arcs) {
            (true, false, false) => HoleProfileFilter::Points,
            (false, true, false) => HoleProfileFilter::Circles,
            (true, true, false) => HoleProfileFilter::PointsAndCircles,
            (false, false, true) => HoleProfileFilter::Arcs,
            (true, false, true) => HoleProfileFilter::PointsAndArcs,
            (false, true, true) => HoleProfileFilter::CirclesAndArcs,
            (true, true, true) | (false, false, false) => HoleProfileFilter::All,
        };
        Some(FeatureOperation::Hole {
            profile: Some(self.profile.planar()),
            profile_filter: Some(filter),
            face: None,
            direction: self.direction.map(FeatureDirection3::from),
            placements: None,
            shape: HoleShape::new(
                HoleConstruction::Form {
                    kind,
                    specification: self.thread.as_ref().map(|thread| Box::new(thread.arena())),
                },
                None,
                Some(self.diameter),
            )
            .ok()?,
            extent: Some(match self.depth {
                Some(depth) => LinearTermination::Blind {
                    length: depth.into(),
                },
                None => LinearTermination::ThroughAll {},
            }),
            bottom: Some(match self.bottom {
                ReadBottom::Flat => HoleBottom::Flat,
                ReadBottom::Angled { angle, to_tip } => HoleBottom::Angled {
                    included_angle: angle,
                    depth_to_tip: to_tip,
                },
            }),
            taper_angle: self.taper,
            allow_multi_profile_faces: self.allow_multi.arena(),
        })
    }
}

impl ReadThread {
    fn arena(&self) -> HoleSpecification {
        let hand = if self.left_handed {
            ThreadHand::Left
        } else {
            ThreadHand::Right
        };
        let depth = match self.depth {
            ReadThreadDepth::HoleDepth => HoleThreadDepth::HoleDepth,
            ReadThreadDepth::Blind(depth) => HoleThreadDepth::Blind { depth },
            ReadThreadDepth::Standard => HoleThreadDepth::TappedStandard,
        };
        match &self.fit {
            ReadFit::Threaded {
                class,
                pitch,
                major_diameter,
            } => HoleSpecification::Threaded {
                standard: self.standard.clone(),
                designation: self.designation.clone(),
                class: class.clone(),
                modeled: self.modeled,
                cosmetic: self.cosmetic,
                pitch: *pitch,
                major_diameter: *major_diameter,
                hand,
                depth,
                clearance: self.clearance,
            },
            ReadFit::Clearance { fit } => HoleSpecification::Clearance {
                standard: self.standard.clone(),
                designation: self.designation.clone(),
                fit: fit.clone(),
                modeled: self.modeled,
                cosmetic: self.cosmetic,
                hand,
                depth,
                clearance: self.clearance,
            },
        }
    }
}

impl ReadFillet {
    fn arena(&self) -> FeatureOperation {
        FeatureOperation::Fillet {
            groups: NonEmptyMembers::one(FilletGroup {
                edges: self.edges.arena(),
                radius: RadiusSpec::Constant {
                    radius: self.radius,
                },
                tangency_weight: None,
            }),
        }
    }
}

impl ReadChamfer {
    fn arena(&self) -> FeatureOperation {
        let spec = match self.size {
            ReadChamferSize::Distance(distance) => ChamferSpec::Distance { distance },
            ReadChamferSize::Distances { first, second } => {
                ChamferSpec::TwoDistances { first, second }
            }
            ReadChamferSize::DistanceAngle { distance, angle } => {
                ChamferSpec::DistanceAngle { distance, angle }
            }
        };
        FeatureOperation::Chamfer {
            groups: NonEmptyMembers::one(ChamferGroup {
                edges: self.edges.arena(),
                spec,
            }),
            flip_direction: self.flip,
        }
    }
}

impl ReadOffsetMode {
    fn arena(self) -> ShellMode {
        match self {
            Self::Skin => ShellMode::Skin,
            Self::Pipe => ShellMode::Pipe,
            Self::RectoVerso => ShellMode::BothSides,
        }
    }
}

impl ReadOffsetJoin {
    fn arena(self) -> ShellJoin {
        match self {
            Self::Arc => ShellJoin::Arc,
            Self::Tangent => ShellJoin::Tangent,
            Self::Intersection => ShellJoin::Intersection,
        }
    }
}

impl ReadThickness {
    /// The feature-arena copy. `PartDesign` takes the side from `Reversed`
    /// alone there.
    fn arena(&self) -> FeatureOperation {
        FeatureOperation::Shell {
            bodies: None,
            removed_faces: self.faces.arena(),
            thickness: self.wall(),
            outward: Some(match self.class {
                ThicknessClass::PartDesign { reversed } => !reversed,
                ThicknessClass::Part => self.value.get() > 0.0,
            }),
            mode: Some(self.mode.unwrap_or(ReadOffsetMode::Skin).arena()),
            join: Some(self.join.arena()),
            resolve_intersections: Some(self.intersection.unwrap_or(false)),
            allow_self_intersections: Some(self.self_intersection.unwrap_or(false)),
        }
    }
}

impl ReadDraft {
    fn arena(&self) -> FeatureOperation {
        FeatureOperation::Draft {
            faces: self.faces.arena(),
            anchor: DraftAnchor::NeutralPlane {
                plane: FaceSelection::Native(self.neutral.clone()),
                pull: self
                    .pull
                    .map(|direction| DraftPull::new(FeatureDirection3::from(direction), None)),
            },
            angle: if self.reversed {
                SlopeAngle::new(-self.angle.get())
            } else {
                Some(self.angle)
            },
            outward: Some(self.reversed),
            second_side: None,
        }
    }
}

impl ReadCombine {
    /// `None` where the arena refuses the operands.
    fn arena(&self) -> Option<FeatureOperation> {
        let (target, tools) = match &self.operands {
            ReadOperands::TargetTools { target, tools } => {
                (target.property.clone(), tools.property.clone())
            }
            ReadOperands::Peers(shapes) => (
                format!("{}:link:0", shapes.property),
                format!("{}:links:1..{}", shapes.property, shapes.links.len()),
            ),
        };
        Some(FeatureOperation::Combine {
            operands: CombineOperands::new(
                BodySelection::Native(target),
                BodySelection::Native(tools),
            )
            .ok()?,
            op: match self.op {
                ReadCombineOp::Join => BooleanKind::Join,
                ReadCombineOp::Cut => BooleanKind::Cut,
                ReadCombineOp::Intersect => BooleanKind::Intersect,
            },
            keep_tools: false,
            destination: CombineDestination::default(),
        })
    }
}

impl ReadBinderTarget {
    fn arena(&self) -> BinderTarget {
        match self {
            Self::Feature(feature) => BinderTarget::Feature {
                feature: feature.clone(),
            },
            Self::External { document, object } => BinderTarget::External {
                document: document.clone(),
                object: object.clone(),
            },
            Self::Native(reference) => BinderTarget::Native {
                reference: reference.clone(),
            },
        }
    }
}

impl ReadBinder {
    /// `None` where the arena refuses the context,
    /// which has a path.
    fn arena(&self) -> Option<FeatureOperation> {
        Some(FeatureOperation::Binder {
            sources: self
                .sources
                .iter()
                .map(|source| BinderSource {
                    target: source.target.arena(),
                    subelements: source.subelements.clone(),
                })
                .collect(),
            construction: match &self.form {
                ReadBinderForm::Shape { trace_support } => BinderConstruction::Shape {
                    trace_support: *trace_support,
                },
                ReadBinderForm::SubShape(read) => read.arena()?,
            },
        })
    }
}

impl ReadSubShape {
    fn arena(&self) -> Option<BinderConstruction> {
        let context = self.context.as_ref();
        if context.is_some_and(|context| context.path.is_some()) {
            return None;
        }
        Some(BinderConstruction::SubShape {
            lifecycle: match self.mode {
                ReadBindMode::Synchronized => BinderLifecycle::Synchronized,
                ReadBindMode::Frozen => BinderLifecycle::Frozen,
                ReadBindMode::Detached => BinderLifecycle::Detached,
            },
            placement: if self.relative {
                BinderPlacement::Relative
            } else {
                BinderPlacement::Global
            },
            copy_on_change: match self.copy_on_change {
                ReadCopyOnChange::Disabled => BinderCopyOnChange::Disabled,
                ReadCopyOnChange::Enabled => BinderCopyOnChange::Enabled,
                ReadCopyOnChange::Mutated => BinderCopyOnChange::Mutated,
            },
            claim_children: self.claim_children,
            fuse: self.result.fuse,
            make_face: self.result.make_face,
            partial_load: self.partial_load,
            refine: self.result.refine,
            offset: NonZeroLength::from_assigned_real(self.offset.distance).map(|distance| {
                BinderOffset {
                    distance,
                    join: match self.offset.join {
                        0 => BinderOffsetJoin::Arcs,
                        1 => BinderOffsetJoin::Tangent,
                        _ => BinderOffsetJoin::Intersection,
                    },
                    fill: self.offset.fill,
                    open_result: self.offset.open_result,
                    intersection: self.offset.intersection,
                }
            }),
            context: context.map(|context| context.target.arena()),
        })
    }
}

impl ReadSpacing {
    /// The instance locations. `None` where an interval is not positive.
    pub(super) fn locations(&self, count: u32) -> Option<Locations> {
        if matches!(self, Self::Gaps(gaps) if !gaps.fits) {
            return None;
        }
        let intervals = usize::try_from(count).ok()?.checked_sub(1)?;
        if intervals == 0 {
            return Some(Locations::seed());
        }
        let after = |location: FiniteReal, index: usize| {
            let interval = match self {
                Self::Extent(extent) => {
                    FiniteReal::new(extent.get() / f64::from(count.checked_sub(1)?))?
                }
                Self::Gaps(gaps) => gaps.stored(index).unwrap_or(gaps.offset),
            };
            let interval = PositiveReal::from_finite(interval)?;
            FiniteReal::new(location.get() + interval.get())
        };
        let step = after(FiniteReal::ZERO, 0)?;
        let stated_even = match self {
            Self::Extent(_) => true,
            Self::Gaps(gaps) => gaps.is_even(),
        };
        if stated_even {
            let run = step.get() * f64::from(count.checked_sub(1)?);
            return FiniteReal::new(run).map(|_| Locations::Even(step));
        }
        let mut even = true;
        let mut location = FiniteReal::ZERO;
        for index in 0..intervals {
            let next = after(location, index)?;
            even &=
                (next.get() - location.get() - step.get()).abs() <= f64::EPSILON * step.get().abs();
            location = next;
        }
        if even {
            return Some(Locations::Even(step));
        }
        let mut values = vec![FiniteReal::ZERO];
        let mut location = FiniteReal::ZERO;
        for index in 0..intervals {
            location = after(location, index)?;
            values.push(location);
        }
        Some(Locations::Each(values))
    }
}

/// The instance locations of a run.
pub(super) enum Locations {
    /// The step of evenly spaced locations.
    Even(FiniteReal),
    /// The seed, which is the first, and each other instance.
    Each(Vec<FiniteReal>),
}

impl Locations {
    /// The locations of a run of one instance.
    fn seed() -> Self {
        Self::Each(vec![FiniteReal::ZERO])
    }

    /// The locations of a run. A run with no spacing has one instance.
    fn of(spacing: Option<&ReadSpacing>, count: u32) -> Option<Self> {
        match spacing {
            Some(spacing) => spacing.locations(count),
            None => Some(Self::seed()),
        }
    }
}

impl ReadPattern {
    /// `None` where the arena refuses the layout.
    fn arena(&self) -> Option<FeatureOperation> {
        let pattern = match &self.layout {
            ReadLayout::Single(ReadStage::Grid(grid)) => {
                composite(grid.iter().map(ReadLinear::arena))?
            }
            ReadLayout::Single(single) => single.arena()?.widen(),
            ReadLayout::Stages(stages) => composite(stages.iter().map(ReadStage::arena))?,
        };
        let seeds = self.arena_seeds().iter().cloned();
        (!self.arena_seeds().is_empty()).then(|| FeatureOperation::Pattern {
            seeds: seeds.map(PatternSeed::Feature).collect(),
            pattern,
        })
    }
}

impl ReadPattern {
    pub(super) fn arena_seeds(&self) -> &[FeatureId] {
        match &self.seeds {
            ReadSeeds::Features(seeds)
            | ReadSeeds::WholeShape {
                originals: seeds, ..
            } => seeds,
        }
    }
}

fn composite(stages: impl Iterator<Item = Option<StagePatternKind>>) -> Option<PatternKind> {
    let stages = stages
        .map(|pattern| {
            Some(PatternStage {
                pattern: Box::new(pattern?),
            })
        })
        .collect::<Option<Vec<_>>>()?;
    PatternKind::new(PatternTransform::Composite {
        stages: CompositePattern::new(stages).ok()?,
    })
    .ok()
}

impl ReadStage {
    fn arena(&self) -> Option<StagePatternKind> {
        match self {
            Self::Linear(read) => read.arena(),
            // The arena has no one stage for two directions.
            Self::Grid(_) => None,
            Self::Polar(read) => read.arena(),
            Self::Mirror { reference, plane } => PatternKind::new(match plane {
                Some((origin, normal)) => PatternTransform::Mirror {
                    plane_origin: *origin,
                    plane_normal: FeatureDirection3::from(*normal),
                },
                None => PatternTransform::MirrorReference {
                    plane: FaceSelection::Native(reference.clone()),
                },
            })
            .ok(),
            Self::Scale { factor, count } => PatternKind::new(PatternTransform::Scale {
                center: PatternScaleCenter::FirstSeedCentroid,
                final_factor: *factor,
                count: *count,
            })
            .ok(),
        }
    }
}

impl ReadPolar {
    fn arena(&self) -> Option<StagePatternKind> {
        let transform = match Locations::of(self.spacing.as_ref(), self.count)? {
            Locations::Even(step) => PatternTransform::Circular {
                axis_origin: self.origin,
                axis_dir: FeatureDirection3::from(self.direction),
                angle: PositiveAngle::new(
                    (step.get() * f64::from(self.count.checked_sub(1)?)).to_radians(),
                )?,
                count: self.count,
            },
            Locations::Each(angles) => PatternTransform::CircularAngles {
                axis_origin: self.origin,
                axis_dir: self.direction,
                angles: angles
                    .iter()
                    .map(|angle| Angle::new(angle.get().to_radians()))
                    .collect::<Option<Vec<_>>>()?,
            },
        };
        PatternKind::new(transform).ok()
    }
}

impl ReadLinear {
    fn arena(&self) -> Option<StagePatternKind> {
        let direction = self.direction.map(FeatureDirection3::from);
        let transform = match Locations::of(self.spacing.as_ref(), self.count)? {
            Locations::Even(step) => PatternTransform::Linear {
                direction,
                spacing: PositiveLength::from_assigned_real(step)?,
                count: self.count,
                second: None,
                omitted_instances: Vec::new(),
                symmetric: false,
            },
            Locations::Each(offsets) => PatternTransform::LinearOffsets {
                direction,
                offsets: offsets
                    .into_iter()
                    .map(Length::from_assigned_real)
                    .collect(),
            },
        };
        PatternKind::new(transform).ok()
    }
}

impl ReadMirror {
    fn arena(&self) -> FeatureOperation {
        let native = self.source.property.clone();
        let source = match DistinctMembers::try_from(self.resolved.clone()) {
            Ok(bodies) if !self.resolved.is_empty() => BodySelection::Resolved { bodies, native },
            _ => BodySelection::Native(native),
        };
        FeatureOperation::MirrorShape {
            source,
            plane_origin: self.origin,
            plane_normal: self.normal,
            plane_reference: self.plane.clone().map(FaceSelection::Native),
        }
    }
}

impl ReadScale {
    fn arena(&self) -> FeatureOperation {
        FeatureOperation::Scale {
            bodies: BodySelection::Native(self.base.property.clone()),
            center: Some(ScaleCenter::ModelOrigin),
            factors: match self.factors {
                ReadFactors::Uniform(factor) => ScaleFactors::Uniform { factor },
                ReadFactors::PerAxis(factors) => ScaleFactors::PerAxis { factors },
            },
        }
    }
}

impl ReadOffset {
    fn arena(&self) -> FeatureOperation {
        let absent = match self.extent {
            ReadOffsetExtent::Spatial => ReadOffsetMode::Skin,
            ReadOffsetExtent::Planar => ReadOffsetMode::Pipe,
        };
        FeatureOperation::OffsetShape {
            source: BodySelection::Native(self.source.property.clone()),
            distance: self.distance,
            mode: self.mode.unwrap_or(absent).arena(),
            join: self.join.arena(),
            resolve_intersections: self.intersection.unwrap_or(false),
            allow_self_intersections: self.self_intersection.unwrap_or(false),
            fill: self.fill.unwrap_or(false),
            planar: self.extent == ReadOffsetExtent::Planar,
        }
    }
}

impl ReadFace {
    /// `None` where the arena refuses the class.
    fn arena(&self) -> Option<FeatureOperation> {
        Some(FeatureOperation::FaceFromShapes {
            sources: BodySelection::Native(self.sources.property.clone()),
            face_maker: FaceMaker::new(self.face_maker.clone())?,
        })
    }
}

impl ReadRuled {
    fn arena(&self) -> FeatureOperation {
        let [first, second] = &self.curves;
        FeatureOperation::RuledBetweenCurves {
            first: PathRef::Native(first.property.clone()),
            second: PathRef::Native(second.property.clone()),
            orientation: match self.orientation {
                ReadRuledOrientation::Automatic => RuledCurveOrientation::Automatic,
                ReadRuledOrientation::Forward => RuledCurveOrientation::Forward,
                ReadRuledOrientation::Reversed => RuledCurveOrientation::Reversed,
            },
        }
    }
}

impl ReadCurve {
    /// `None` where the arena refuses the geometry.
    fn arena(&self) -> Option<FeatureOperation> {
        let range = |angles: &[Angle; 2]| DirectedParameterRange::from_angle_endpoints(*angles);
        Some(match self {
            Self::Vertex(position) => FeatureOperation::PointGeometry {
                position: *position,
            },
            Self::Line { start, end } => FeatureOperation::LineSegment {
                segment: FeatureLineSegment::from_parts(*start, *end)?,
            },
            Self::Circle { radius, angles, .. } => FeatureOperation::CircularArc {
                arc: FeatureCircularArc::from_parts(
                    FinitePoint3::ZERO,
                    FeatureDirection3::Z_AXIS,
                    *radius,
                    range(angles).ok()?,
                ),
            },
            Self::Ellipse { radii, angles } => FeatureOperation::EllipticArc {
                arc: FeatureEllipticArc::new(
                    Point3::new(0.0, 0.0, 0.0),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                    *radii,
                    range(angles).ok()?,
                )?,
            },
            Self::Polyline { points, closed } => FeatureOperation::Polyline {
                chain: FeaturePolyline::from_parts(points.clone(), closed.unwrap_or(false))?,
            },
            Self::RegularPolygon {
                sides,
                circumradius,
            } => FeatureOperation::RegularPolygonCurve {
                sides: PolygonSideCount::new(*sides)?,
                circumradius: *circumradius,
            },
        })
    }
}

impl ReadHelix {
    /// `None` where the arena refuses a value.
    fn arena(&self) -> Option<FeatureOperation> {
        let (shape, revolutions, clockwise, construction_style) = match self.rise {
            ReadRise::Helix {
                pitch,
                height,
                angle,
                left_handed,
                corrected,
            } => (
                match angle.filter(|angle| angle.get() != 0.0) {
                    None => HelixShape::Cylindrical {
                        pitch: pitch.into(),
                    },
                    Some(angle) => HelixShape::Conical {
                        pitch: pitch.into(),
                        cone_angle: SlopeAngle::new(angle.get())?,
                    },
                },
                PositiveReal::new(height.get() / pitch.get())?,
                left_handed,
                Some(if corrected.unwrap_or(false) {
                    HelixConstructionStyle::Corrected
                } else {
                    HelixConstructionStyle::Legacy
                }),
            ),
            ReadRise::Spiral { growth, turns } => (
                HelixShape::Spiral {
                    radial_growth: growth.into(),
                },
                turns,
                false,
                None,
            ),
        };
        let segment = match (self.segment, self.rise) {
            (Some(stored), _) => stored.get(),
            (None, ReadRise::Spiral { .. }) => DEFAULT_PART_SPIRAL_SEGMENT_TURNS,
            (None, ReadRise::Helix { .. }) => 0.0,
        };
        Some(FeatureOperation::Helix {
            axis_origin: FinitePoint3::ZERO,
            axis_direction: FeatureDirection3::Z_AXIS,
            radius: self.radius,
            shape,
            revolutions,
            start_angle: Angle::ZERO,
            clockwise,
            segment_turns: PositiveReal::new(segment),
            construction_style,
        })
    }
}

impl ReadSection {
    /// `None` where the arena refuses the operands.
    fn arena(&self) -> Option<FeatureOperation> {
        Some(FeatureOperation::SectionShape {
            operands: SectionOperands::new(
                BodySelection::Native(self.base.property.clone()),
                BodySelection::Native(self.tool.property.clone()),
            )
            .ok()?,
            approximate: Some(self.approximate.unwrap_or(false)),
        })
    }
}

impl ReadProjection {
    fn arena(&self) -> FeatureOperation {
        FeatureOperation::ProjectOnSurface {
            sources: PathRef::Native(self.sources.property.clone()),
            support_face: FaceSelection::Native(self.support.property.clone()),
            direction: self.direction,
            mode: match self.mode.unwrap_or(ReadProjectionMode::All) {
                ReadProjectionMode::All => SurfaceProjectionMode::All,
                ReadProjectionMode::Faces => SurfaceProjectionMode::Faces,
                ReadProjectionMode::Edges => SurfaceProjectionMode::Edges,
            },
            height: self.height.unwrap_or(NonNegativeLength::ZERO),
            offset: self.offset.unwrap_or(Length::ZERO),
        }
    }
}
