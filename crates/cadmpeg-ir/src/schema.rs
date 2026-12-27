// SPDX-License-Identifier: Apache-2.0
//! Compile-time schema contract shared by every neutral model arena.

use serde::Serialize;

#[doc(hidden)]
pub mod rewrite;
/// Caller-accounted structural JSON projection.
pub mod structural;

/// Canonical neutral arena kind.
#[repr(usize)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EntityKind {
    /// Body.
    Body,
    /// Region.
    Region,
    /// Shell.
    Shell,
    /// Face.
    Face,
    /// Loop.
    Loop,
    /// Coedge.
    Coedge,
    /// Edge.
    Edge,
    /// Vertex.
    Vertex,
    /// Point.
    Point,
    /// Surface.
    Surface,
    /// Curve.
    Curve,
    /// Subdivision surface.
    SubdSurface,
    /// Parameter-space curve.
    Pcurve,
    /// Procedural surface.
    ProceduralSurface,
    /// Procedural curve.
    ProceduralCurve,
    /// Embedded or externally referenced document resource.
    Asset,
    /// Product definition.
    ProductDefinition,
    /// Product occurrence.
    Occurrence,
    /// Drawing.
    Drawing,
    /// Tessellation.
    Tessellation,
    /// Appearance asset.
    Appearance,
    /// Appearance binding.
    AppearanceBinding,
    /// Source attribute.
    SourceAttribute,
    /// Product-manufacturing annotation.
    PmiAnnotation,
    /// Presentation layer.
    PresentationLayer,
    /// Physical material.
    PhysicalMaterial,
    /// Mass properties.
    MassProperties,
    /// Rigid body.
    RigidBody,
    /// Collider.
    Collider,
    /// Articulation.
    Articulation,
    /// Physics scene.
    PhysicsScene,
    /// Solver settings.
    SolverSettings,
    /// Declared measure.
    DeclaredMeasure,
    /// Point cloud.
    PointCloud,
    /// Saved view.
    SavedView,
    /// Design scope.
    DesignScope,
    /// Design container.
    DesignContainer,
    /// Feature of the `design` home.
    DesignFeature,
    /// Planar sketch of the `design` home.
    DesignSketch,
    /// Planar sketch entity of the `design` home.
    DesignSketchEntity,
    /// Planar sketch constraint of the `design` home.
    DesignSketchConstraint,
    /// Spatial sketch of the `design` home.
    DesignSpatialSketch,
    /// Spatial sketch entity of the `design` home.
    DesignSpatialSketchEntity,
    /// Spatial sketch constraint of the `design` home.
    DesignSpatialSketchConstraint,
    /// Parameter of the `design` home.
    DesignParameter,
    /// Spreadsheet of the `design` home.
    DesignSpreadsheet,
    /// Sheet-metal rule.
    DesignSheetMetalRule,
    /// Parameter program.
    DesignProgram,
    /// Configuration of the `design` home.
    DesignConfiguration,
    /// Arrangement.
    DesignArrangement,
    /// Publication.
    DesignPublication,
    /// Evaluation.
    DesignEvaluation,
    /// Weld.
    DesignWeld,
    /// Cable route.
    DesignCableRoute,
    /// Motion study.
    DesignMotionStudy,
    /// Motion trace.
    DesignMotionTrace,
    /// Contact set.
    DesignContactSet,
    /// Configuration rules.
    DesignConfigurationRules,
    /// Setup.
    ProcessSetup,
    /// Operation.
    ProcessOperation,
    /// Machining feature.
    ProcessFeature,
    /// Process group.
    ProcessGroup,
    /// Tool.
    ProcessTool,
    /// Tool preset.
    ProcessPreset,
    /// Machine.
    ProcessMachine,
    /// NC program.
    ProcessProgram,
    /// Process parameter.
    ProcessParameter,
    /// Toolpath.
    ProcessToolpath,
    /// Process state.
    ProcessState,
}

impl EntityKind {
    #[doc(hidden)]
    pub const fn index(self) -> usize {
        match self {
            Self::Body => 0,
            Self::Region => 1,
            Self::Shell => 2,
            Self::Face => 3,
            Self::Loop => 4,
            Self::Coedge => 5,
            Self::Edge => 6,
            Self::Vertex => 7,
            Self::Point => 8,
            Self::Surface => 9,
            Self::Curve => 10,
            Self::SubdSurface => 11,
            Self::Pcurve => 12,
            Self::ProceduralSurface => 13,
            Self::ProceduralCurve => 14,
            Self::Asset => 15,
            Self::ProductDefinition => 16,
            Self::Occurrence => 17,
            Self::Drawing => 18,
            Self::Tessellation => 19,
            Self::Appearance => 20,
            Self::AppearanceBinding => 21,
            Self::SourceAttribute => 22,
            Self::PmiAnnotation => 23,
            Self::PresentationLayer => 24,
            Self::PhysicalMaterial => 25,
            Self::MassProperties => 26,
            Self::RigidBody => 27,
            Self::Collider => 28,
            Self::Articulation => 29,
            Self::PhysicsScene => 30,
            Self::SolverSettings => 31,
            Self::DeclaredMeasure => 32,
            Self::PointCloud => 33,
            Self::SavedView => 34,
            Self::DesignScope => 35,
            Self::DesignContainer => 36,
            Self::DesignFeature => 37,
            Self::DesignSketch => 38,
            Self::DesignSketchEntity => 39,
            Self::DesignSketchConstraint => 40,
            Self::DesignSpatialSketch => 41,
            Self::DesignSpatialSketchEntity => 42,
            Self::DesignSpatialSketchConstraint => 43,
            Self::DesignParameter => 44,
            Self::DesignSpreadsheet => 45,
            Self::DesignSheetMetalRule => 46,
            Self::DesignProgram => 47,
            Self::DesignConfiguration => 48,
            Self::DesignArrangement => 49,
            Self::DesignPublication => 50,
            Self::DesignEvaluation => 51,
            Self::DesignWeld => 52,
            Self::DesignCableRoute => 53,
            Self::DesignMotionStudy => 54,
            Self::DesignMotionTrace => 55,
            Self::DesignContactSet => 56,
            Self::DesignConfigurationRules => 57,
            Self::ProcessSetup => 58,
            Self::ProcessOperation => 59,
            Self::ProcessFeature => 60,
            Self::ProcessGroup => 61,
            Self::ProcessTool => 62,
            Self::ProcessPreset => 63,
            Self::ProcessMachine => 64,
            Self::ProcessProgram => 65,
            Self::ProcessParameter => 66,
            Self::ProcessToolpath => 67,
            Self::ProcessState => 68,
        }
    }

    /// Every registered entity kind in canonical arena order.
    pub const ALL: &'static [Self] = &[
        Self::Body,
        Self::Region,
        Self::Shell,
        Self::Face,
        Self::Loop,
        Self::Coedge,
        Self::Edge,
        Self::Vertex,
        Self::Point,
        Self::Surface,
        Self::Curve,
        Self::SubdSurface,
        Self::Pcurve,
        Self::ProceduralSurface,
        Self::ProceduralCurve,
        Self::Asset,
        Self::ProductDefinition,
        Self::Occurrence,
        Self::Drawing,
        Self::Tessellation,
        Self::Appearance,
        Self::AppearanceBinding,
        Self::SourceAttribute,
        Self::PmiAnnotation,
        Self::PresentationLayer,
        Self::PhysicalMaterial,
        Self::MassProperties,
        Self::RigidBody,
        Self::Collider,
        Self::Articulation,
        Self::PhysicsScene,
        Self::SolverSettings,
        Self::DeclaredMeasure,
        Self::PointCloud,
        Self::SavedView,
        Self::DesignScope,
        Self::DesignContainer,
        Self::DesignFeature,
        Self::DesignSketch,
        Self::DesignSketchEntity,
        Self::DesignSketchConstraint,
        Self::DesignSpatialSketch,
        Self::DesignSpatialSketchEntity,
        Self::DesignSpatialSketchConstraint,
        Self::DesignParameter,
        Self::DesignSpreadsheet,
        Self::DesignSheetMetalRule,
        Self::DesignProgram,
        Self::DesignConfiguration,
        Self::DesignArrangement,
        Self::DesignPublication,
        Self::DesignEvaluation,
        Self::DesignWeld,
        Self::DesignCableRoute,
        Self::DesignMotionStudy,
        Self::DesignMotionTrace,
        Self::DesignContactSet,
        Self::DesignConfigurationRules,
        Self::ProcessSetup,
        Self::ProcessOperation,
        Self::ProcessFeature,
        Self::ProcessGroup,
        Self::ProcessTool,
        Self::ProcessPreset,
        Self::ProcessMachine,
        Self::ProcessProgram,
        Self::ProcessParameter,
        Self::ProcessToolpath,
        Self::ProcessState,
    ];
}

pub(crate) mod sealed {
    pub trait Arena {}
    pub trait Entity {}
}

impl<T: EntitySchema> sealed::Arena for T {}

/// The kind and identity of a record of any registered arena.
///
/// Every [`EntitySchema`] record has them. A record of the `design` or
/// `process` home has them without the identity rewrite of [`EntitySchema`];
/// a design scope shares the id of its product definition.
pub trait ArenaRecord: sealed::Arena {
    /// The record's canonical arena kind.
    const KIND: EntityKind;

    /// The record's identity within its home.
    fn record_identity(&self) -> &str;
}

impl<T: EntitySchema> ArenaRecord for T {
    const KIND: EntityKind = <T as EntitySchema>::KIND;

    fn record_identity(&self) -> &str {
        self.identity()
    }
}

/// Schema behavior required for every entity admitted to a model arena.
pub trait EntitySchema: sealed::Entity + Serialize + rewrite::typed::RewriteIdentities {
    /// Entity's canonical arena kind.
    const KIND: EntityKind;

    /// Globally unique entity identity.
    fn identity(&self) -> &str;

    /// Visit borrowed typed references through fields under the caller's context.
    fn visit_references(
        &self,
        ctx: &cadmpeg_core::decode::DecodeContext<'_>,
        visitor: &mut dyn FnMut(&str) -> Result<(), cadmpeg_core::CodecError>,
    ) -> Result<(), cadmpeg_core::CodecError> {
        rewrite::typed::RewriteIdentities::visit_identity_references(self, ctx, &mut |target| {
            let identity = self.identity();

            if identity.len() == target.len() && identity == target {
                return Ok(());
            }
            visitor(target)
        })
    }
}

#[cfg(test)]
mod tests;
