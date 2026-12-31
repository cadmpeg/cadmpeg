// SPDX-License-Identifier: Apache-2.0
//! Compile-time schema contract shared by every neutral model arena.

use serde::Serialize;

#[doc(hidden)]
pub mod rewrite;
/// Caller-accounted structural JSON projection.
pub mod structural;

/// Canonical neutral arena kind.
#[repr(usize)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, cadmpeg_derive::WireCode)]
#[wire(repr = usize, start = 0, method = index)]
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
    /// Singular noun for this entity kind in missing-reference diagnostics.
    #[must_use]
    pub const fn noun(self) -> &'static str {
        match self {
            Self::Body => "body",
            Self::Region => "region",
            Self::Shell => "shell",
            Self::Face => "face",
            Self::Loop => "loop",
            Self::Coedge => "coedge",
            Self::Edge => "edge",
            Self::Vertex => "vertex",
            Self::Point => "point",
            Self::Surface => "surface",
            Self::Curve => "curve",
            Self::SubdSurface => "subdivision cage",
            Self::Pcurve => "pcurve",
            Self::ProceduralSurface => "procedural surface construction",
            Self::ProceduralCurve => "procedural curve construction",
            Self::Asset => "asset",
            Self::ProductDefinition => "product definition",
            Self::Occurrence => "occurrence",
            Self::Drawing => "drawing",
            Self::Tessellation => "tessellation",
            Self::Appearance => "appearance",
            Self::AppearanceBinding => "appearance binding",
            Self::SourceAttribute => "source attribute",
            Self::PmiAnnotation => "PMI annotation",
            Self::PresentationLayer => "presentation layer",
            Self::PhysicalMaterial => "physical material",
            Self::MassProperties => "mass properties",
            Self::RigidBody => "rigid body",
            Self::Collider => "collider",
            Self::Articulation => "articulation",
            Self::PhysicsScene => "physics scene",
            Self::SolverSettings => "solver settings",
            Self::DeclaredMeasure => "declared measure",
            Self::PointCloud => "point cloud",
            Self::SavedView => "saved view",
            Self::DesignScope => "design scope",
            Self::DesignContainer => "design container",
            Self::DesignFeature => "feature",
            Self::DesignSketch => "sketch",
            Self::DesignSketchEntity => "sketch entity",
            Self::DesignSketchConstraint => "sketch constraint",
            Self::DesignSpatialSketch => "spatial sketch",
            Self::DesignSpatialSketchEntity => "spatial sketch entity",
            Self::DesignSpatialSketchConstraint => "spatial sketch constraint",
            Self::DesignParameter => "parameter",
            Self::DesignSpreadsheet => "spreadsheet",
            Self::DesignSheetMetalRule => "sheet-metal rule",
            Self::DesignProgram => "parameter program",
            Self::DesignConfiguration => "configuration",
            Self::DesignArrangement => "arrangement",
            Self::DesignPublication => "publication",
            Self::DesignEvaluation => "evaluation",
            Self::DesignWeld => "weld",
            Self::DesignCableRoute => "cable route",
            Self::DesignMotionStudy => "motion study",
            Self::DesignMotionTrace => "motion trace",
            Self::DesignContactSet => "contact set",
            Self::DesignConfigurationRules => "configuration rules",
            Self::ProcessSetup => "setup",
            Self::ProcessOperation => "operation",
            Self::ProcessFeature => "machining feature",
            Self::ProcessGroup => "process group",
            Self::ProcessTool => "tool",
            Self::ProcessPreset => "preset",
            Self::ProcessMachine => "machine",
            Self::ProcessProgram => "program",
            Self::ProcessParameter => "process parameter",
            Self::ProcessToolpath => "toolpath",
            Self::ProcessState => "process state",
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
        EntitySchema::visit_typed_references(self, ctx, &mut |target, _| visitor(target))
    }

    /// Visit borrowed typed references together with the expected target kind.
    ///
    /// A reference equal to this record's own identity is skipped only when
    /// its expected kind matches [`Self::KIND`], so a wrong-kind self reference
    /// is still visited and reported.
    fn visit_typed_references(
        &self,
        ctx: &cadmpeg_core::decode::DecodeContext<'_>,
        visitor: &mut dyn FnMut(
            &str,
            rewrite::typed::ReferenceKind,
        ) -> Result<(), cadmpeg_core::CodecError>,
    ) -> Result<(), cadmpeg_core::CodecError> {
        rewrite::typed::RewriteIdentities::visit_typed_references(self, ctx, &mut |target, kind| {
            let identity = self.identity();

            if identity.len() == target.len()
                && identity == target
                && kind.matches_arena(Self::KIND)
            {
                return Ok(());
            }
            visitor(target, kind)
        })
    }
}

#[cfg(test)]
mod tests;
