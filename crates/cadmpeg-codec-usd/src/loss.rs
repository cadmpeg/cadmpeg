// SPDX-License-Identifier: Apache-2.0
//! Stable loss vocabulary for `OpenUSD` layer decoding and encoding.
//!
//! Every fallback, approximation, and drop carries a stable code from
//! [`UsdLossCode`]. Codes are the gating surface: harness oracles and
//! downstream tooling key on them, never on the message text.
//!
//! [`UsdLossCode::note`] is the single construction path for a [`LossNote`]
//! in this crate: it fixes the category and severity from the code and
//! leaves only the per-instance message to the caller.

use cadmpeg_ir::report::loss::{
    LossKind, LossNamespace, LossNote, LossTaxonomy, NamespacedLossKind,
};
use cadmpeg_ir::report::Severity;

const NAMESPACE: LossNamespace<'static> = cadmpeg_ir::loss_namespace!("usd");

cadmpeg_ir::loss_codes! {
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum UsdLossCode {
    SourceDialectUnverified,
    /// The ZIP central directory did not read, and the members come from
    /// their local headers.
    ContainerDirectoryRecovered,
    HeaderControlsOmitted,
    CompositionSublayersNotComposed,
    CompositionExternalArc,
    CompositionLayerUnavailable,
    CompositionTargetMissing,
    CompositionTargetUnresolved,
    CompositionVariantNotSelected,
    CompositionOverUndefined,
    CompositionCycle,
    CompositionOverrideNotApplied,
    PrimTypeNotTransferred,
    PrimIntrinsicNotTransferred,
    ApiSchemaNotTransferred,
    PropertyNotTransferred,
    AttributeValueMalformed,
    AttributeAnimationNotTransferred,
    MetadataNotTransferred,
    CrateValueNotRead,
    XformMalformed,
    XformNotTransferred,
    MeshSubdivisionNotApplied,
    MeshFaceRejected,
    MeshFaceCutApproximated,
    MeshPrimvarNotTransferred,
    MeshNormalsNotTransferred,
    MeshSubsetNotTransferred,
    CurvesRejected,
    CurvesNotTransferred,
    NurbsTrimNotTransferred,
    NurbsTrimRegionAssumed,
    NurbsBoundaryNotTransferred,
    NurbsRangeNotTransferred,
    DisplayColorNotTransferred,
    MaterialNotTransferred,
    TextureMappingApproximated,
    TextureValueApproximated,
    MaterialValueClamped,
    TextureUnlocated,
    BrepElementNotTransferred,
    BrepCarrierNotTransferred,
    BrepSubsetNotTransferred,
    TopologyFaceBoundaryUnstated,
    JointPropertyNotTransferred,
    SolverPropertyNotTransferred,
    PhysicsPropertyNotTransferred,
    CouplingConflict,
    /// The writer wrote coordinates as binary32 values.
    ExportVertexPrecision,
    ExportFaceNotWritten,
    ExportMeshCoarse,
    ExportMeshFallbackNormals,
    ExportMeshSenseReversed,
    ExportCurveNotWritten,
    ExportCurveRangeNotWritten,
    ExportChannelNotWritten,
    ExportMeshPropertyNotWritten,
    ExportDisplayMeshNotWritten,
    ExportMeshRoleUnresolved,
    ExportAppearanceReduced,
    ExportTextureExternal,
    ExportBodyNotWritten,
    ExportTopologyTessellated,
    ExportBrepNotWritten,
    ExportBrepUntrimmed,
    ExportBrepPoleNotWritten,
    ExportBrepGuideKept,
    ExportCarrierNotWritten,
    ExportJointNotWritten,
    ExportSolverPropertyNotWritten,
    ExportDesignNotWritten,
    ExportBomExclusionNotWritten,
    ExportPhysicsNotWritten,
    ExportGroupFaceNotWritten,
    ExportOccurrenceStateNotWritten,
    ExportReferenceNotWritten,
    ExportEdgeRangeAssumed,
    ExportVertexToleranceWidened,
}
}

impl UsdLossCode {
    const fn spec(self) -> (&'static str, Severity, LossTaxonomy) {
        use LossTaxonomy as T;
        use Severity::{Info, Warning};
        match self {
            Self::SourceDialectUnverified => (
                "source.dialect-unverified",
                Warning,
                T::SourceDialectUnverified,
            ),
            Self::ContainerDirectoryRecovered => (
                "container.directory-recovered",
                Warning,
                T::NoncanonicalSourceSyntax,
            ),
            Self::CompositionSublayersNotComposed => (
                "composition.sublayers-not-composed",
                Warning,
                T::AssemblyComponentsExternal,
            ),
            Self::CompositionExternalArc => (
                "composition.external-arc",
                Info,
                T::AssemblyComponentsExternal,
            ),
            Self::CompositionLayerUnavailable => (
                "composition.layer-unavailable",
                Warning,
                T::AssemblyComponentsExternal,
            ),
            Self::CompositionTargetMissing => (
                "composition.target-missing",
                Warning,
                T::ReferenceGraphNotClosed,
            ),
            Self::CompositionTargetUnresolved => (
                "composition.target-unresolved",
                Warning,
                T::ReferenceGraphNotClosed,
            ),
            Self::CompositionVariantNotSelected => (
                "composition.variant-not-selected",
                Info,
                T::ParametricRecordOmitted,
            ),
            Self::CompositionOverUndefined => (
                "composition.over-undefined",
                Warning,
                T::ReferenceGraphNotClosed,
            ),
            Self::CompositionCycle => ("composition.cycle", Warning, T::ReferenceGraphNotClosed),
            Self::CompositionOverrideNotApplied => (
                "composition.override-not-applied",
                Warning,
                T::AssemblyPlacementsNotTransferred,
            ),
            Self::PrimTypeNotTransferred => (
                "prim.type-not-transferred",
                Info,
                T::UnsupportedObjectFamily,
            ),
            Self::PrimIntrinsicNotTransferred => (
                "prim.intrinsic-not-transferred",
                Warning,
                T::GeometryNotTransferred,
            ),
            Self::ApiSchemaNotTransferred => (
                "prim.api-schema-not-transferred",
                Info,
                T::AttributesNotTransferred,
            ),
            Self::PropertyNotTransferred => (
                "attribute.property-not-transferred",
                Info,
                T::AttributesNotTransferred,
            ),
            Self::AttributeValueMalformed => {
                ("attribute.value-malformed", Warning, T::DecodeDiagnostic)
            }
            Self::AttributeAnimationNotTransferred => (
                "attribute.animation-not-transferred",
                Info,
                T::AttributesNotTransferred,
            ),
            Self::HeaderControlsOmitted => (
                "metadata.header-controls-omitted",
                Warning,
                T::MetadataNotTransferred,
            ),
            Self::MetadataNotTransferred => {
                ("metadata.not-transferred", Info, T::MetadataNotTransferred)
            }
            Self::CrateValueNotRead => {
                ("crate.value-not-read", Warning, T::AttributesNotTransferred)
            }
            Self::XformMalformed => (
                "xform.malformed",
                Warning,
                T::AssemblyPlacementsNotTransferred,
            ),
            Self::XformNotTransferred => (
                "xform.not-transferred",
                Warning,
                T::AssemblyPlacementsNotTransferred,
            ),
            Self::MeshSubdivisionNotApplied => {
                ("mesh.subdivision-not-applied", Info, T::SubdOmitted)
            }
            Self::MeshFaceRejected => ("mesh.face-rejected", Warning, T::GeometryNotTransferred),
            Self::MeshFaceCutApproximated => {
                ("mesh.face-cut-approximated", Warning, T::DecodeDiagnostic)
            }
            Self::MeshPrimvarNotTransferred => (
                "mesh.primvar-not-transferred",
                Info,
                T::AttributesNotTransferred,
            ),
            Self::MeshNormalsNotTransferred => (
                "mesh.normals-not-transferred",
                Info,
                T::AttributesNotTransferred,
            ),
            Self::MeshSubsetNotTransferred => (
                "mesh.subset-not-transferred",
                Info,
                T::AttributesNotTransferred,
            ),
            Self::CurvesRejected => ("curves.rejected", Warning, T::GeometryNotTransferred),
            Self::CurvesNotTransferred => {
                ("curves.not-transferred", Warning, T::GeometryNotTransferred)
            }
            Self::NurbsTrimNotTransferred => {
                ("nurbs.trim-not-transferred", Warning, T::PcurveOmitted)
            }
            Self::NurbsTrimRegionAssumed => (
                "nurbs.trim-region-assumed",
                Info,
                T::TopologyGaugeSubstituted,
            ),
            Self::NurbsBoundaryNotTransferred => (
                "nurbs.boundary-not-transferred",
                Warning,
                T::TopologyNotTransferred,
            ),
            Self::NurbsRangeNotTransferred => (
                "nurbs.range-not-transferred",
                Warning,
                T::GeometryNotTransferred,
            ),
            Self::DisplayColorNotTransferred => (
                "appearance.display-color-not-transferred",
                Info,
                T::AppearanceReduced,
            ),
            Self::MaterialNotTransferred => (
                "appearance.material-not-transferred",
                Info,
                T::MaterialNotTransferred,
            ),
            Self::TextureMappingApproximated => (
                "appearance.texture-mapping-approximated",
                Info,
                T::AppearanceReduced,
            ),
            Self::TextureValueApproximated => (
                "appearance.texture-value-approximated",
                Info,
                T::AppearanceReduced,
            ),
            Self::MaterialValueClamped => {
                ("material.value-clamped", Info, T::MaterialNotTransferred)
            }
            Self::TextureUnlocated => (
                "appearance.texture-unlocated",
                Info,
                T::ReferenceGraphNotClosed,
            ),
            Self::BrepElementNotTransferred => (
                "brep.element-not-transferred",
                Info,
                T::TopologyNotTransferred,
            ),
            Self::BrepCarrierNotTransferred => (
                "brep.exact-carrier-not-transferred",
                Info,
                T::AttributesNotTransferred,
            ),
            Self::BrepSubsetNotTransferred => (
                "brep.subset-not-transferred",
                Info,
                T::MaterialNotTransferred,
            ),
            Self::TopologyFaceBoundaryUnstated => (
                "topology.face-boundary-unstated",
                Warning,
                T::TopologyNotTransferred,
            ),
            Self::JointPropertyNotTransferred => (
                "physics.joint-property-not-transferred",
                Info,
                T::PhysicsNotTransferred,
            ),
            Self::SolverPropertyNotTransferred => (
                "physics.solver-property-not-transferred",
                Info,
                T::PhysicsNotTransferred,
            ),
            Self::PhysicsPropertyNotTransferred => (
                "physics.property-not-transferred",
                Info,
                T::PhysicsNotTransferred,
            ),
            Self::CouplingConflict => ("physics.coupling-conflict", Warning, T::DecodeDiagnostic),
            Self::ExportVertexPrecision => {
                ("export.vertex-precision", Info, T::MeshVertexPrecision)
            }
            Self::ExportFaceNotWritten => (
                "export.face-not-written",
                Warning,
                T::GeometryNotTransferred,
            ),
            Self::ExportMeshCoarse => ("export.mesh-coarse", Warning, T::GeometryNotTransferred),
            Self::ExportMeshFallbackNormals => (
                "export.mesh-fallback-normals",
                Warning,
                T::AttributesNotTransferred,
            ),
            Self::ExportMeshSenseReversed => (
                "export.mesh-sense-reversed",
                Warning,
                T::SourceTopologyInvalid,
            ),
            Self::ExportCurveNotWritten => (
                "export.curve-not-written",
                Warning,
                T::GeometryNotTransferred,
            ),
            Self::ExportCurveRangeNotWritten => (
                "export.curve-range-not-written",
                Warning,
                T::GeometryNotTransferred,
            ),
            Self::ExportChannelNotWritten => (
                "export.channel-not-written",
                Info,
                T::AttributesNotTransferred,
            ),
            Self::ExportMeshPropertyNotWritten => (
                "export.mesh-property-not-written",
                Info,
                T::AttributesNotTransferred,
            ),
            Self::ExportDisplayMeshNotWritten => (
                "export.display-mesh-not-written",
                Warning,
                T::TessellationOmitted,
            ),
            Self::ExportMeshRoleUnresolved => (
                "export.mesh-role-unresolved",
                Warning,
                T::ReferenceGraphNotClosed,
            ),
            Self::ExportTextureExternal => {
                ("export.texture-external", Info, T::ReferenceGraphNotClosed)
            }
            Self::ExportAppearanceReduced => {
                ("export.appearance-reduced", Info, T::AppearanceReduced)
            }
            Self::ExportBodyNotWritten => (
                "export.body-not-written",
                Warning,
                T::GeometryNotTransferred,
            ),
            Self::ExportTopologyTessellated => (
                "export.topology-tessellated",
                Warning,
                T::TopologyNotTransferred,
            ),
            Self::ExportBrepNotWritten => (
                "export.brep-not-written",
                Warning,
                T::TopologyNotTransferred,
            ),
            Self::ExportBrepUntrimmed => ("export.brep-untrimmed", Info, T::GeometryNotTransferred),
            Self::ExportBrepPoleNotWritten => {
                ("export.brep-pole-not-written", Info, T::PcurveOmitted)
            }
            Self::ExportBrepGuideKept => ("export.brep-guide-kept", Info, T::DecodeDiagnostic),
            Self::ExportCarrierNotWritten => (
                "export.carrier-not-written",
                Warning,
                T::GeometryNotTransferred,
            ),
            Self::ExportJointNotWritten => (
                "export.joint-not-written",
                Warning,
                T::AssemblyPlacementsNotTransferred,
            ),
            Self::ExportPhysicsNotWritten => (
                "export.physics-not-written",
                Warning,
                T::PhysicsNotTransferred,
            ),
            Self::ExportSolverPropertyNotWritten => (
                "export.solver-property-not-written",
                Warning,
                T::PhysicsNotTransferred,
            ),
            Self::ExportGroupFaceNotWritten => (
                "export.group-face-not-written",
                Info,
                T::TopologyNotTransferred,
            ),
            Self::ExportOccurrenceStateNotWritten => (
                "export.occurrence-state-not-written",
                Warning,
                T::AssemblyPlacementsNotTransferred,
            ),
            Self::ExportReferenceNotWritten => (
                "export.reference-not-written",
                Warning,
                T::AssemblyComponentsExternal,
            ),
            Self::ExportEdgeRangeAssumed => (
                "export.edge-range-assumed",
                Warning,
                T::TopologyGaugeSubstituted,
            ),
            Self::ExportVertexToleranceWidened => {
                ("export.vertex-tolerance-widened", Info, T::DecodeDiagnostic)
            }
            Self::ExportDesignNotWritten => (
                "export.design-not-written",
                Warning,
                T::ParametricRecordOmitted,
            ),
            Self::ExportBomExclusionNotWritten => (
                "export.bom-exclusion-not-written",
                Warning,
                T::MetadataNotTransferred,
            ),
        }
    }

    #[cfg(test)]
    pub(crate) const fn code(self) -> &'static str {
        self.spec().0
    }

    /// The strict floor `usd.md` §18 states: each code that reports
    /// recovery from input that breaks the format pins Warning.
    const fn strict_floor(self) -> Option<Severity> {
        match self {
            Self::ContainerDirectoryRecovered
            | Self::CompositionTargetMissing
            | Self::AttributeValueMalformed
            | Self::XformMalformed
            | Self::MeshFaceRejected
            | Self::CurvesRejected
            | Self::NurbsRangeNotTransferred => Some(Severity::Warning),
            _ => None,
        }
    }

    pub(crate) fn kind(self) -> LossKind {
        let (code, _, taxonomy) = self.spec();
        NamespacedLossKind::new(NAMESPACE, code, taxonomy)
            .with_strict_floor(self.strict_floor())
            .into()
    }

    pub(crate) fn note(self, message: impl Into<String>) -> LossNote {
        LossNote::new(self.kind(), message).with_severity(self.spec().1)
    }
}

#[cfg(test)]
mod tests;
