// SPDX-License-Identifier: Apache-2.0
//! Stable loss vocabulary for `SolidCraft` design decoding.
//!
//! [`SolidcraftLossCode::note`] is the single construction path for a
//! decode-time [`LossNote`] in this crate: it fixes the loss category and
//! severity from the code, and it leaves only the per-instance message to the
//! caller.

use cadmpeg_ir::report::loss::{LossKind, LossNamespace, LossNote, LossTaxonomy};
use cadmpeg_ir::report::Severity;

const NAMESPACE: LossNamespace<'static> = cadmpeg_ir::loss_namespace!("solidcraft");

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum SolidcraftLossCode {
    SourceDialectUnverified,
    HeaderControlsOmitted,
    /// The ZIP central directory was unreadable and members were recovered
    /// from local headers.
    ContainerDirectoryRecovered,
    BlobReferenceMalformed,
    BlobMissing,
    BlobDigestMismatch,
    BlobUnreferenced,
    /// A patched container dropped `provenance/` members because the document
    /// no longer matches the signed save log.
    ProvenanceStale,
    PayloadUndecoded,
    HistoryUndecoded,
    ParametersUndecoded,
    DocumentSectionUndecoded,
    ModelCacheUndecoded,
    ModelCacheAbsent,
    EntryRetained,
    DrawingUndecoded,
    DocumentUnreadable,
    ModelCacheStale,
    ModelCacheMalformed,
    BodyUndecoded,
    CurveUntyped,
    CurveApproximated,
    SurfaceUntyped,
    PcurveOmitted,
    BlendReduced,
    SweepReduced,
    BallPatchReduced,
    RevolutionReduced,
    FaceShared,
    /// A cached edge stated an invalid or incomplete radial ring; the decoder linked its coedges in loop order instead.
    EdgeRingInvalid,
    SketchCurveUntyped,
    SketchPlaneUnresolved,
    SketchConstraintNative,
    NativeValueOmitted,
    AssemblyJointUnresolved,
    AssemblyJointCopyAssumed,
    AssemblyJointLimitsReordered,
    AssemblyJointLimitsUnread,
    AssemblyOccurrenceUnplaced,
    AssemblyPlacementUnread,
    AssemblyLinksUndecoded,
    PendingChangeUnread,
    SplitSideInferred,
    SelectionUnread,
    LookOpacityUnread,
    LookUnplaced,
    LookParameterUnread,
    WeldUndecoded,
    CableRouteUndecoded,
    ConfigurationUndecoded,
    MotionUndecoded,
    ViewUndecoded,
    MaterialDataUndecoded,
    WriterHistoryStepFallback,
    /// A fillet or chamfer is written with only the edges its members name,
    /// since the source selects a set that nothing states and no stored result
    /// can replace the feature.
    WriterSelectionPartial,
    WriterTextParameterOmitted,
    WriterSpreadsheetLayoutOmitted,
    WriterDatumOmitted,
    /// A live datum plane keeps its emitted frame; its resolved `x_axis` or
    /// in-plane origin differed from the emitted frame.
    WriterDatumFrameAdjusted,
    WriterSketchRelationOmitted,
    WriterSketchTextOmitted,
    WriterSketchJointAssumed,
    /// A design has more bodies than the writer counts, and a record or a look names a body.
    WriterBodyNameAssumed,
    WriterPresentationFeatureOmitted,
    WriterAssemblyMarkerOmitted,
    WriterProductMarkerOmitted,
    /// A second top assembly is written as a component of the root component, because the document states one root.
    WriterTopAssemblyNested,
    WriterPositionHistoryBaked,
    WriterMirrorPlaneBaked,
    /// A sketch keeps its stored plane, because the frame of the datum plane that it names is not the frame of the sketch, the writer did not write that datum plane, or the plane or face that it names only turns or moves it.
    WriterSketchPlaneBaked,
    /// A revolve keeps its stored axis as a free line, because an input of the axis has no form in the document.
    WriterRevolveAxisBaked,
    /// A sketch keeps derived curves or points at their solved places as fixed ones, because the document has no record of a derivation.
    WriterSketchCurveBaked,
    WriterPlaneComponentOmitted,
    WriterSuppressedOccurrenceOmitted,
    WriterSuppressedComponentOmitted,
    WriterSuppressedOccurrenceFeatureOmitted,
    /// A step of the path of a hidden occurrence has no record, so the document does not state that it is hidden.
    WriterHiddenOccurrenceOmitted,
    WriterJointOptionOmitted,
    WriterLookOmitted,
    WriterWeldOmitted,
    WriterCableRouteOmitted,
    WriterConfigurationRuleOmitted,
    WriterMotionOmitted,
    WriterViewOmitted,
    WriterMaterialDataOmitted,
    /// The writer counts fewer bodies than a part has, and assumes that the written features make all of them.
    WriterFeatureBodiesAssumed,
    /// A last stored feature's scope states no current state, so the writer assumed the document's current geometry.
    WriterStoredCurrentAssumed,
    /// A pattern count expression was not whole and was rounded to the nearest integer.
    HistoryPatternCountRounded,
    /// A parameter name that matches a unit name was resolved as the parameter in all positions.
    HistoryUnitParamAssumed,
    /// An unparenthesized unary minus before a power operator was grouped as `(-a)^b`.
    HistoryPowerSignAssumed,
    /// A partial revolve's profile spanned the axis, so its side used the curve-endpoint mean.
    HistoryRevolveSideAssumed,
}

impl SolidcraftLossCode {
    #[cfg(test)]
    const ALL: &'static [SolidcraftLossCode] = &[
        Self::SourceDialectUnverified,
        Self::HeaderControlsOmitted,
        Self::ContainerDirectoryRecovered,
        Self::BlobReferenceMalformed,
        Self::BlobMissing,
        Self::BlobDigestMismatch,
        Self::BlobUnreferenced,
        Self::ProvenanceStale,
        Self::PayloadUndecoded,
        Self::HistoryUndecoded,
        Self::ParametersUndecoded,
        Self::DocumentSectionUndecoded,
        Self::ModelCacheUndecoded,
        Self::ModelCacheAbsent,
        Self::EntryRetained,
        Self::DrawingUndecoded,
        Self::DocumentUnreadable,
        Self::ModelCacheStale,
        Self::ModelCacheMalformed,
        Self::BodyUndecoded,
        Self::CurveUntyped,
        Self::CurveApproximated,
        Self::SurfaceUntyped,
        Self::PcurveOmitted,
        Self::BlendReduced,
        Self::SweepReduced,
        Self::BallPatchReduced,
        Self::RevolutionReduced,
        Self::FaceShared,
        Self::EdgeRingInvalid,
        Self::SketchCurveUntyped,
        Self::SketchPlaneUnresolved,
        Self::SketchConstraintNative,
        Self::NativeValueOmitted,
        Self::AssemblyJointUnresolved,
        Self::AssemblyJointCopyAssumed,
        Self::AssemblyJointLimitsReordered,
        Self::AssemblyJointLimitsUnread,
        Self::AssemblyOccurrenceUnplaced,
        Self::AssemblyPlacementUnread,
        Self::AssemblyLinksUndecoded,
        Self::PendingChangeUnread,
        Self::SplitSideInferred,
        Self::SelectionUnread,
        Self::LookOpacityUnread,
        Self::LookUnplaced,
        Self::LookParameterUnread,
        Self::WeldUndecoded,
        Self::CableRouteUndecoded,
        Self::ConfigurationUndecoded,
        Self::MotionUndecoded,
        Self::ViewUndecoded,
        Self::MaterialDataUndecoded,
        Self::WriterHistoryStepFallback,
        Self::WriterSelectionPartial,
        Self::WriterTextParameterOmitted,
        Self::WriterSpreadsheetLayoutOmitted,
        Self::WriterDatumOmitted,
        Self::WriterDatumFrameAdjusted,
        Self::WriterSketchRelationOmitted,
        Self::WriterSketchTextOmitted,
        Self::WriterSketchJointAssumed,
        Self::WriterBodyNameAssumed,
        Self::WriterPresentationFeatureOmitted,
        Self::WriterAssemblyMarkerOmitted,
        Self::WriterProductMarkerOmitted,
        Self::WriterTopAssemblyNested,
        Self::WriterPositionHistoryBaked,
        Self::WriterMirrorPlaneBaked,
        Self::WriterSketchPlaneBaked,
        Self::WriterRevolveAxisBaked,
        Self::WriterSketchCurveBaked,
        Self::WriterPlaneComponentOmitted,
        Self::WriterSuppressedOccurrenceOmitted,
        Self::WriterSuppressedComponentOmitted,
        Self::WriterSuppressedOccurrenceFeatureOmitted,
        Self::WriterHiddenOccurrenceOmitted,
        Self::WriterJointOptionOmitted,
        Self::WriterLookOmitted,
        Self::WriterWeldOmitted,
        Self::WriterCableRouteOmitted,
        Self::WriterConfigurationRuleOmitted,
        Self::WriterMotionOmitted,
        Self::WriterViewOmitted,
        Self::WriterMaterialDataOmitted,
        Self::WriterFeatureBodiesAssumed,
        Self::WriterStoredCurrentAssumed,
        Self::HistoryPatternCountRounded,
        Self::HistoryUnitParamAssumed,
        Self::HistoryPowerSignAssumed,
        Self::HistoryRevolveSideAssumed,
    ];

    #[must_use]
    const fn code(self) -> &'static str {
        match self {
            Self::SourceDialectUnverified => "source.dialect-unverified",
            Self::HeaderControlsOmitted => "metadata.header-controls-omitted",
            Self::ContainerDirectoryRecovered => "container.directory-recovered",
            Self::BlobReferenceMalformed => "container.blob-reference-malformed",
            Self::BlobMissing => "container.blob-missing",
            Self::BlobDigestMismatch => "container.blob-digest-mismatch",
            Self::BlobUnreferenced => "container.blob-unreferenced",
            Self::ProvenanceStale => "container.provenance-stale",
            Self::PayloadUndecoded => "blob.payload-undecoded",
            Self::HistoryUndecoded => "history.features-undecoded",
            Self::ParametersUndecoded => "history.parameters-undecoded",
            Self::DocumentSectionUndecoded => "document.section-undecoded",
            Self::ModelCacheUndecoded => "cache.model-undecoded",
            Self::ModelCacheAbsent => "cache.model-absent",
            Self::EntryRetained => "container.entry-retained",
            Self::DrawingUndecoded => "document.drawing-undecoded",
            Self::DocumentUnreadable => "document.unreadable",
            Self::ModelCacheStale => "cache.model-stale",
            Self::ModelCacheMalformed => "cache.model-malformed",
            Self::BodyUndecoded => "cache.body-undecoded",
            Self::CurveUntyped => "geometry.curve-untyped",
            Self::CurveApproximated => "geometry.curve-approximated",
            Self::SurfaceUntyped => "geometry.surface-untyped",
            Self::PcurveOmitted => "geometry.pcurve-omitted",
            Self::BlendReduced => "geometry.blend-reduced",
            Self::SweepReduced => "geometry.sweep-reduced",
            Self::BallPatchReduced => "geometry.ball-patch-reduced",
            Self::RevolutionReduced => "geometry.revolution-reduced",
            Self::FaceShared => "topology.face-shared",
            Self::EdgeRingInvalid => "topology.edge-ring-invalid",
            Self::SketchCurveUntyped => "history.sketch-curve-untyped",
            Self::SketchPlaneUnresolved => "history.sketch-plane-unresolved",
            Self::SketchConstraintNative => "history.sketch-constraint-native",
            Self::NativeValueOmitted => "history.native-value-omitted",
            Self::AssemblyJointUnresolved => "assembly.joint-unresolved",
            Self::AssemblyJointCopyAssumed => "assembly.joint-copy-assumed",
            Self::AssemblyJointLimitsReordered => "assembly.joint-limits-reordered",
            Self::AssemblyJointLimitsUnread => "assembly.joint-limits-unread",
            Self::AssemblyOccurrenceUnplaced => "assembly.occurrence-unplaced",
            Self::AssemblyPlacementUnread => "assembly.placement-unread",
            Self::AssemblyLinksUndecoded => "assembly.links-undecoded",
            Self::PendingChangeUnread => "document.pending-change-unread",
            Self::SplitSideInferred => "history.split-side-inferred",
            Self::SelectionUnread => "history.selection-unread",
            Self::LookOpacityUnread => "appearance.opacity-unread",
            Self::LookUnplaced => "appearance.look-unplaced",
            Self::LookParameterUnread => "appearance.parameter-unread",
            Self::WeldUndecoded => "history.weld-undecoded",
            Self::CableRouteUndecoded => "history.cable-route-undecoded",
            Self::ConfigurationUndecoded => "history.configuration-undecoded",
            Self::MotionUndecoded => "assembly.motion-undecoded",
            Self::ViewUndecoded => "document.view-undecoded",
            Self::MaterialDataUndecoded => "appearance.material-data-undecoded",
            Self::WriterHistoryStepFallback => "writer.history-step-fallback",
            Self::WriterSelectionPartial => "writer.selection-partial",
            Self::WriterTextParameterOmitted => "writer.text-parameter-omitted",
            Self::WriterSpreadsheetLayoutOmitted => "writer.spreadsheet-layout-omitted",
            Self::WriterDatumOmitted => "writer.datum-omitted",
            Self::WriterDatumFrameAdjusted => "writer.datum-frame-adjusted",
            Self::WriterSketchRelationOmitted => "writer.sketch-relation-omitted",
            Self::WriterSketchTextOmitted => "writer.sketch-text-omitted",
            Self::WriterSketchJointAssumed => "writer.sketch-joint-assumed",
            Self::WriterBodyNameAssumed => "writer.body-name-assumed",
            Self::WriterPresentationFeatureOmitted => "writer.presentation-feature-omitted",
            Self::WriterAssemblyMarkerOmitted => "writer.assembly-marker-omitted",
            Self::WriterProductMarkerOmitted => "writer.product-marker-omitted",
            Self::WriterTopAssemblyNested => "writer.top-assembly-nested",
            Self::WriterPositionHistoryBaked => "writer.position-history-baked",
            Self::WriterMirrorPlaneBaked => "writer.mirror-plane-baked",
            Self::WriterSketchPlaneBaked => "writer.sketch-plane-baked",
            Self::WriterRevolveAxisBaked => "writer.revolve-axis-baked",
            Self::WriterSketchCurveBaked => "writer.sketch-curve-baked",
            Self::WriterPlaneComponentOmitted => "writer.plane-component-omitted",
            Self::WriterSuppressedOccurrenceOmitted => "writer.suppressed-occurrence-omitted",
            Self::WriterSuppressedComponentOmitted => "writer.suppressed-component-omitted",
            Self::WriterSuppressedOccurrenceFeatureOmitted => {
                "writer.suppressed-occurrence-feature-omitted"
            }
            Self::WriterHiddenOccurrenceOmitted => "writer.hidden-occurrence-omitted",
            Self::WriterJointOptionOmitted => "writer.joint-option-omitted",
            Self::WriterLookOmitted => "writer.look-omitted",
            Self::WriterWeldOmitted => "writer.weld-omitted",
            Self::WriterCableRouteOmitted => "writer.cable-route-omitted",
            Self::WriterConfigurationRuleOmitted => "writer.configuration-rule-omitted",
            Self::WriterMotionOmitted => "writer.motion-omitted",
            Self::WriterViewOmitted => "writer.view-omitted",
            Self::WriterMaterialDataOmitted => "writer.material-data-omitted",
            Self::WriterFeatureBodiesAssumed => "writer.feature-bodies-assumed",
            Self::WriterStoredCurrentAssumed => "writer.stored-current-assumed",
            Self::HistoryPatternCountRounded => "history.pattern-count-rounded",
            Self::HistoryUnitParamAssumed => "history.unit-param-assumed",
            Self::HistoryPowerSignAssumed => "history.power-sign-assumed",
            Self::HistoryRevolveSideAssumed => "history.revolve-side-assumed",
        }
    }

    #[must_use]
    const fn severity(self) -> Severity {
        match self {
            Self::BlobUnreferenced
            | Self::DocumentSectionUndecoded
            | Self::EntryRetained
            | Self::PcurveOmitted
            | Self::BlendReduced
            | Self::SweepReduced
            | Self::BallPatchReduced
            | Self::RevolutionReduced
            | Self::SplitSideInferred
            | Self::WriterSpreadsheetLayoutOmitted
            | Self::WriterPresentationFeatureOmitted
            | Self::WriterAssemblyMarkerOmitted
            | Self::WriterProductMarkerOmitted => Severity::Info,
            Self::SourceDialectUnverified
            | Self::HeaderControlsOmitted
            | Self::ContainerDirectoryRecovered
            | Self::BlobReferenceMalformed
            | Self::BlobMissing
            | Self::BlobDigestMismatch
            | Self::ProvenanceStale
            | Self::PayloadUndecoded
            | Self::HistoryUndecoded
            | Self::ParametersUndecoded
            | Self::ModelCacheUndecoded
            | Self::ModelCacheAbsent
            | Self::DrawingUndecoded
            | Self::ModelCacheStale
            | Self::ModelCacheMalformed
            | Self::BodyUndecoded
            | Self::CurveUntyped
            | Self::CurveApproximated
            | Self::SurfaceUntyped
            | Self::FaceShared
            | Self::EdgeRingInvalid
            | Self::SketchCurveUntyped
            | Self::SketchPlaneUnresolved
            | Self::SketchConstraintNative
            | Self::NativeValueOmitted
            | Self::AssemblyJointUnresolved
            | Self::AssemblyJointCopyAssumed
            | Self::AssemblyJointLimitsReordered
            | Self::AssemblyJointLimitsUnread
            | Self::AssemblyOccurrenceUnplaced
            | Self::AssemblyPlacementUnread
            | Self::AssemblyLinksUndecoded
            | Self::PendingChangeUnread
            | Self::LookOpacityUnread
            | Self::WriterHistoryStepFallback
            | Self::WriterDatumOmitted
            | Self::WriterDatumFrameAdjusted
            | Self::WriterSketchRelationOmitted
            | Self::WriterSketchTextOmitted
            | Self::WriterSketchJointAssumed
            | Self::WriterBodyNameAssumed
            | Self::WriterPositionHistoryBaked
            | Self::WriterSelectionPartial
            | Self::WriterMirrorPlaneBaked
            | Self::WriterSketchPlaneBaked
            | Self::WriterRevolveAxisBaked
            | Self::WriterSketchCurveBaked
            | Self::WriterPlaneComponentOmitted
            | Self::WriterSuppressedOccurrenceOmitted
            | Self::WriterSuppressedComponentOmitted
            | Self::WriterSuppressedOccurrenceFeatureOmitted
            | Self::WriterHiddenOccurrenceOmitted
            | Self::SelectionUnread
            | Self::LookUnplaced
            | Self::LookParameterUnread
            | Self::WriterJointOptionOmitted
            | Self::WriterLookOmitted
            | Self::WeldUndecoded
            | Self::CableRouteUndecoded
            | Self::ConfigurationUndecoded
            | Self::MotionUndecoded
            | Self::ViewUndecoded
            | Self::MaterialDataUndecoded
            | Self::WriterWeldOmitted
            | Self::WriterCableRouteOmitted
            | Self::WriterConfigurationRuleOmitted
            | Self::WriterMotionOmitted
            | Self::WriterViewOmitted
            | Self::WriterMaterialDataOmitted
            | Self::WriterFeatureBodiesAssumed
            | Self::WriterStoredCurrentAssumed
            | Self::WriterTextParameterOmitted
            | Self::HistoryPatternCountRounded
            | Self::HistoryUnitParamAssumed
            | Self::HistoryPowerSignAssumed
            | Self::HistoryRevolveSideAssumed
            | Self::WriterTopAssemblyNested => Severity::Warning,
            Self::DocumentUnreadable => Severity::Error,
        }
    }

    const fn shared_taxonomy(self) -> LossTaxonomy {
        match self {
            Self::SourceDialectUnverified => LossTaxonomy::SourceDialectUnverified,
            Self::ContainerDirectoryRecovered => LossTaxonomy::NoncanonicalSourceSyntax,
            Self::BlobReferenceMalformed | Self::BlobDigestMismatch | Self::ProvenanceStale => {
                LossTaxonomy::IntegrityFailure
            }
            Self::BlobMissing | Self::BlobUnreferenced | Self::PayloadUndecoded => {
                LossTaxonomy::AssetNotTransferred
            }
            Self::HistoryUndecoded
            | Self::ModelCacheUndecoded
            | Self::SketchCurveUntyped
            | Self::SketchPlaneUnresolved
            | Self::SketchConstraintNative
            | Self::NativeValueOmitted
            | Self::SplitSideInferred
            | Self::WriterHistoryStepFallback
            | Self::WriterSelectionPartial
            | Self::WriterPresentationFeatureOmitted
            | Self::WriterAssemblyMarkerOmitted
            | Self::WriterProductMarkerOmitted
            | Self::WriterPositionHistoryBaked
            | Self::WriterMirrorPlaneBaked
            | Self::WriterSketchPlaneBaked
            | Self::WriterRevolveAxisBaked
            | Self::WriterSketchCurveBaked
            | Self::WriterDatumOmitted
            | Self::WriterDatumFrameAdjusted
            | Self::WriterSketchRelationOmitted
            | Self::SelectionUnread
            | Self::HistoryPatternCountRounded
            | Self::HistoryUnitParamAssumed
            | Self::HistoryPowerSignAssumed
            | Self::HistoryRevolveSideAssumed
            | Self::WriterPlaneComponentOmitted
            | Self::WriterStoredCurrentAssumed => LossTaxonomy::FeatureHistoryRetained,
            Self::AssemblyJointUnresolved
            | Self::AssemblyJointCopyAssumed
            | Self::AssemblyJointLimitsReordered
            | Self::AssemblyJointLimitsUnread
            | Self::AssemblyOccurrenceUnplaced
            | Self::AssemblyPlacementUnread
            | Self::WriterSuppressedOccurrenceOmitted
            | Self::WriterSuppressedComponentOmitted
            | Self::WriterSuppressedOccurrenceFeatureOmitted
            | Self::WriterTopAssemblyNested
            | Self::WriterHiddenOccurrenceOmitted => LossTaxonomy::AssemblyPlacementsNotTransferred,
            Self::AssemblyLinksUndecoded
            | Self::PendingChangeUnread
            | Self::ParametersUndecoded
            | Self::WriterBodyNameAssumed
            | Self::WriterTextParameterOmitted
            | Self::WriterSketchJointAssumed
            | Self::WriterFeatureBodiesAssumed
            | Self::DocumentSectionUndecoded
            | Self::EntryRetained
            | Self::DrawingUndecoded
            | Self::WeldUndecoded
            | Self::CableRouteUndecoded
            | Self::ConfigurationUndecoded
            | Self::MotionUndecoded
            | Self::ViewUndecoded
            | Self::WriterWeldOmitted
            | Self::WriterCableRouteOmitted
            | Self::WriterConfigurationRuleOmitted
            | Self::WriterMotionOmitted
            | Self::WriterViewOmitted
            | Self::DocumentUnreadable => LossTaxonomy::RecordNotTyped,
            Self::ModelCacheStale
            | Self::ModelCacheMalformed
            | Self::BodyUndecoded
            | Self::CurveUntyped
            | Self::SurfaceUntyped => LossTaxonomy::GeometryNotTransferred,
            Self::CurveApproximated
            | Self::BlendReduced
            | Self::SweepReduced
            | Self::BallPatchReduced
            | Self::RevolutionReduced => LossTaxonomy::ProceduralReduced,
            Self::LookOpacityUnread
            | Self::WriterSketchTextOmitted
            | Self::HeaderControlsOmitted
            | Self::LookUnplaced
            | Self::LookParameterUnread
            | Self::WriterJointOptionOmitted
            | Self::WriterLookOmitted
            | Self::MaterialDataUndecoded
            | Self::WriterMaterialDataOmitted
            | Self::WriterSpreadsheetLayoutOmitted => LossTaxonomy::MetadataNotTransferred,
            Self::PcurveOmitted => LossTaxonomy::PcurveOmitted,
            Self::FaceShared | Self::EdgeRingInvalid => LossTaxonomy::TopologyNotTransferred,
            Self::ModelCacheAbsent => LossTaxonomy::MissingGeometryStream,
        }
    }

    #[must_use]
    pub(crate) fn kind(self) -> LossKind {
        LossKind::namespaced(NAMESPACE, self.code(), self.shared_taxonomy())
    }

    #[must_use]
    pub(crate) fn note(self, message: impl Into<String>) -> LossNote {
        LossNote::new(self.kind(), message).with_severity(self.severity())
    }
}

#[cfg(test)]
mod tests {
    use super::SolidcraftLossCode;

    #[test]
    fn code_strings_are_pinned() {
        assert_eq!(
            SolidcraftLossCode::ALL
                .iter()
                .map(|code| code.code())
                .collect::<Vec<_>>(),
            [
                "source.dialect-unverified",
                "metadata.header-controls-omitted",
                "container.directory-recovered",
                "container.blob-reference-malformed",
                "container.blob-missing",
                "container.blob-digest-mismatch",
                "container.blob-unreferenced",
                "container.provenance-stale",
                "blob.payload-undecoded",
                "history.features-undecoded",
                "history.parameters-undecoded",
                "document.section-undecoded",
                "cache.model-undecoded",
                "cache.model-absent",
                "container.entry-retained",
                "document.drawing-undecoded",
                "document.unreadable",
                "cache.model-stale",
                "cache.model-malformed",
                "cache.body-undecoded",
                "geometry.curve-untyped",
                "geometry.curve-approximated",
                "geometry.surface-untyped",
                "geometry.pcurve-omitted",
                "geometry.blend-reduced",
                "geometry.sweep-reduced",
                "geometry.ball-patch-reduced",
                "geometry.revolution-reduced",
                "topology.face-shared",
                "topology.edge-ring-invalid",
                "history.sketch-curve-untyped",
                "history.sketch-plane-unresolved",
                "history.sketch-constraint-native",
                "history.native-value-omitted",
                "assembly.joint-unresolved",
                "assembly.joint-copy-assumed",
                "assembly.joint-limits-reordered",
                "assembly.joint-limits-unread",
                "assembly.occurrence-unplaced",
                "assembly.placement-unread",
                "assembly.links-undecoded",
                "document.pending-change-unread",
                "history.split-side-inferred",
                "history.selection-unread",
                "appearance.opacity-unread",
                "appearance.look-unplaced",
                "appearance.parameter-unread",
                "history.weld-undecoded",
                "history.cable-route-undecoded",
                "history.configuration-undecoded",
                "assembly.motion-undecoded",
                "document.view-undecoded",
                "appearance.material-data-undecoded",
                "writer.history-step-fallback",
                "writer.selection-partial",
                "writer.text-parameter-omitted",
                "writer.spreadsheet-layout-omitted",
                "writer.datum-omitted",
                "writer.datum-frame-adjusted",
                "writer.sketch-relation-omitted",
                "writer.sketch-text-omitted",
                "writer.sketch-joint-assumed",
                "writer.body-name-assumed",
                "writer.presentation-feature-omitted",
                "writer.assembly-marker-omitted",
                "writer.product-marker-omitted",
                "writer.position-history-baked",
                "writer.mirror-plane-baked",
                "writer.sketch-plane-baked",
                "writer.revolve-axis-baked",
                "writer.sketch-curve-baked",
                "writer.plane-component-omitted",
                "writer.suppressed-occurrence-omitted",
                "writer.suppressed-component-omitted",
                "writer.suppressed-occurrence-feature-omitted",
                "writer.hidden-occurrence-omitted",
                "writer.joint-option-omitted",
                "writer.look-omitted",
                "writer.weld-omitted",
                "writer.cable-route-omitted",
                "writer.configuration-rule-omitted",
                "writer.motion-omitted",
                "writer.view-omitted",
                "writer.material-data-omitted",
                "writer.feature-bodies-assumed",
                "writer.stored-current-assumed",
                "history.pattern-count-rounded",
                "history.unit-param-assumed",
                "history.power-sign-assumed",
                "history.revolve-side-assumed",
            ]
        );
    }
}
