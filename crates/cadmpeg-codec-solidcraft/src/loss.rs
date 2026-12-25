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

/// A stable, machine-readable identifier for one `SolidCraft` transfer loss.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum SolidcraftLossCode {
    /// The container marker or the document format tag selects no declared
    /// dialect row.
    SourceDialectUnverified,
    /// A source attribute leaves out the control characters that its text holds.
    HeaderControlsOmitted,
    /// The ZIP central directory was unreadable and members were recovered
    /// from local headers.
    ContainerDirectoryRecovered,
    /// A blob reference is not `blobs/<sha256>.<extension>` with a known
    /// extension.
    BlobReferenceMalformed,
    /// A blob reference names a member that the container does not hold.
    BlobMissing,
    /// A blob's SHA-256 differs from the digest in its name.
    BlobDigestMismatch,
    /// A blob member that no document field references.
    BlobUnreferenced,
    /// A blob payload was retained without decoding.
    PayloadUndecoded,
    /// Feature records were retained without decoding.
    HistoryUndecoded,
    /// Parameter records were retained without decoding.
    ParametersUndecoded,
    /// A top-level document section was retained without decoding.
    DocumentSectionUndecoded,
    /// The model cache was retained without decoding.
    ModelCacheUndecoded,
    /// The design carries no model cache, so it carries no evaluated geometry.
    ModelCacheAbsent,
    /// A container member outside the design document was retained without
    /// decoding.
    EntryRetained,
    /// A drawing container was retained without decoding.
    DrawingUndecoded,
    /// The document part does not parse as a JSON object.
    DocumentUnreadable,
    /// The model cache was computed for another document.
    ModelCacheStale,
    /// The model cache manifest or payload does not follow the cache format.
    ModelCacheMalformed,
    /// A cached body slice did not decode into neutral topology.
    BodyUndecoded,
    /// An edge curve has no neutral carrier.
    CurveUntyped,
    /// A surface-intersection edge takes its leader curve as its carrier.
    CurveApproximated,
    /// A face surface has no neutral carrier.
    SurfaceUntyped,
    /// A face's pcurves are in the parameters of a NURBS form that the
    /// neutral carrier does not use.
    PcurveOmitted,
    /// A blend face keeps its net as its carrier; its definition stays in
    /// the retained cache.
    BlendReduced,
    /// A sweep face keeps its net as its carrier; its definition stays in the cache.
    SweepReduced,
    /// A ball patch face keeps its net as its carrier; its sphere stays in the cache.
    BallPatchReduced,
    /// A placed revolution face keeps its net as its carrier; its definition
    /// stays in the cache.
    RevolutionReduced,
    /// A face that two shells use is written in the first shell only.
    FaceShared,
    /// A sketch curve has no neutral sketch entity.
    SketchCurveUntyped,
    /// A sketch plane depends on the model and is unresolved.
    SketchPlaneUnresolved,
    /// A sketch constraint has no neutral family.
    SketchConstraintNative,
    /// A field of a native feature or relation is too long, or has no value
    /// form, for a native option.
    NativeValueOmitted,
    /// A joint has no neutral form.
    AssemblyJointUnresolved,
    /// A joint names an occurrence inside a component that is placed several
    /// times, and is stated on the first placement.
    AssemblyJointCopyAssumed,
    /// A limit of a joint is no range of two numbers.
    AssemblyJointLimitsUnread,
    /// A placement of or in a component the document does not hold, or one
    /// that makes a component contain itself, is not placed.
    AssemblyOccurrenceUnplaced,
    /// The transform of an occurrence is absent or does not read, so the
    /// occurrence states no placement.
    AssemblyPlacementUnread,
    /// Joint links and motion studies were retained without decoding.
    AssemblyLinksUndecoded,
    /// A change the design lists as pending and the decoder does not read.
    PendingChangeUnread,
    /// A split piece named a side that was read from its saved witness point.
    SplitSideInferred,
    /// A look's opacity is outside the closed unit interval, so the look is
    /// read as opaque.
    LookOpacityUnread,
    /// The writer replaced an unsupported result or history prefix with STEP.
    WriterHistoryStepFallback,
    /// A text parameter has no numeric value, so the writer omits it.
    WriterTextParameterOmitted,
    /// The sheet's parameters remain editable without the sheet layout.
    WriterSpreadsheetLayoutOmitted,
    /// No constraint, role or feature uses the omitted sketch text.
    WriterSketchTextOmitted,
    /// Curve ends at one place get a joint that the source does not state.
    WriterSketchJointAssumed,
    /// A presentation feature has no geometric effect, so the writer omits it.
    WriterPresentationFeatureOmitted,
    /// Component and occurrence records replace an assembly timeline marker.
    WriterAssemblyMarkerOmitted,
    /// A weldment or body-export marker changes no body, and the target has no such item.
    WriterProductMarkerOmitted,
    /// Occurrence transforms retain only the final captured position.
    WriterPositionHistoryBaked,
    /// A mirror keeps the stored plane, because its source names the plane by a record that the writer cannot follow.
    WriterMirrorPlaneBaked,
    /// A sketch keeps its stored plane, because the frame of the datum plane that it names is not the frame of the sketch, the writer did not write that datum plane, or the plane or face that it names only turns or moves it.
    WriterSketchPlaneBaked,
    /// An offset plane keeps its place, and the component of its parent plane is not written.
    WriterPlaneComponentOmitted,
    /// A suppressed occurrence, or an occurrence inside an omitted component, is left out.
    WriterSuppressedOccurrenceOmitted,
    /// A component that only suppressed occurrences reach is left out with its bodies and features.
    WriterSuppressedComponentOmitted,
    /// A `Joint` or `Place` feature that uses an omitted occurrence is left out.
    WriterSuppressedOccurrenceFeatureOmitted,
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
        Self::SketchCurveUntyped,
        Self::SketchPlaneUnresolved,
        Self::SketchConstraintNative,
        Self::NativeValueOmitted,
        Self::AssemblyJointUnresolved,
        Self::AssemblyJointCopyAssumed,
        Self::AssemblyJointLimitsUnread,
        Self::AssemblyOccurrenceUnplaced,
        Self::AssemblyPlacementUnread,
        Self::AssemblyLinksUndecoded,
        Self::PendingChangeUnread,
        Self::SplitSideInferred,
        Self::LookOpacityUnread,
        Self::WriterHistoryStepFallback,
        Self::WriterTextParameterOmitted,
        Self::WriterSpreadsheetLayoutOmitted,
        Self::WriterSketchTextOmitted,
        Self::WriterSketchJointAssumed,
        Self::WriterPresentationFeatureOmitted,
        Self::WriterAssemblyMarkerOmitted,
        Self::WriterProductMarkerOmitted,
        Self::WriterPositionHistoryBaked,
        Self::WriterMirrorPlaneBaked,
        Self::WriterSketchPlaneBaked,
        Self::WriterPlaneComponentOmitted,
        Self::WriterSuppressedOccurrenceOmitted,
        Self::WriterSuppressedComponentOmitted,
        Self::WriterSuppressedOccurrenceFeatureOmitted,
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
            Self::SketchCurveUntyped => "history.sketch-curve-untyped",
            Self::SketchPlaneUnresolved => "history.sketch-plane-unresolved",
            Self::SketchConstraintNative => "history.sketch-constraint-native",
            Self::NativeValueOmitted => "history.native-value-omitted",
            Self::AssemblyJointUnresolved => "assembly.joint-unresolved",
            Self::AssemblyJointCopyAssumed => "assembly.joint-copy-assumed",
            Self::AssemblyJointLimitsUnread => "assembly.joint-limits-unread",
            Self::AssemblyOccurrenceUnplaced => "assembly.occurrence-unplaced",
            Self::AssemblyPlacementUnread => "assembly.placement-unread",
            Self::AssemblyLinksUndecoded => "assembly.links-undecoded",
            Self::PendingChangeUnread => "document.pending-change-unread",
            Self::SplitSideInferred => "history.split-side-inferred",
            Self::LookOpacityUnread => "appearance.opacity-unread",
            Self::WriterHistoryStepFallback => "writer.history-step-fallback",
            Self::WriterTextParameterOmitted => "writer.text-parameter-omitted",
            Self::WriterSpreadsheetLayoutOmitted => "writer.spreadsheet-layout-omitted",
            Self::WriterSketchTextOmitted => "writer.sketch-text-omitted",
            Self::WriterSketchJointAssumed => "writer.sketch-joint-assumed",
            Self::WriterPresentationFeatureOmitted => "writer.presentation-feature-omitted",
            Self::WriterAssemblyMarkerOmitted => "writer.assembly-marker-omitted",
            Self::WriterProductMarkerOmitted => "writer.product-marker-omitted",
            Self::WriterPositionHistoryBaked => "writer.position-history-baked",
            Self::WriterMirrorPlaneBaked => "writer.mirror-plane-baked",
            Self::WriterSketchPlaneBaked => "writer.sketch-plane-baked",
            Self::WriterPlaneComponentOmitted => "writer.plane-component-omitted",
            Self::WriterSuppressedOccurrenceOmitted => "writer.suppressed-occurrence-omitted",
            Self::WriterSuppressedComponentOmitted => "writer.suppressed-component-omitted",
            Self::WriterSuppressedOccurrenceFeatureOmitted => {
                "writer.suppressed-occurrence-feature-omitted"
            }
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
            | Self::SketchCurveUntyped
            | Self::SketchPlaneUnresolved
            | Self::SketchConstraintNative
            | Self::NativeValueOmitted
            | Self::AssemblyJointUnresolved
            | Self::AssemblyJointCopyAssumed
            | Self::AssemblyJointLimitsUnread
            | Self::AssemblyOccurrenceUnplaced
            | Self::AssemblyPlacementUnread
            | Self::AssemblyLinksUndecoded
            | Self::PendingChangeUnread
            | Self::LookOpacityUnread
            | Self::WriterHistoryStepFallback
            | Self::WriterSketchTextOmitted
            | Self::WriterSketchJointAssumed
            | Self::WriterPositionHistoryBaked
            | Self::WriterMirrorPlaneBaked
            | Self::WriterSketchPlaneBaked
            | Self::WriterPlaneComponentOmitted
            | Self::WriterSuppressedOccurrenceOmitted
            | Self::WriterSuppressedComponentOmitted
            | Self::WriterSuppressedOccurrenceFeatureOmitted
            | Self::WriterTextParameterOmitted => Severity::Warning,
            Self::DocumentUnreadable => Severity::Error,
        }
    }

    const fn shared_taxonomy(self) -> LossTaxonomy {
        match self {
            Self::SourceDialectUnverified => LossTaxonomy::SourceDialectUnverified,
            Self::ContainerDirectoryRecovered => LossTaxonomy::NoncanonicalSourceSyntax,
            Self::BlobReferenceMalformed | Self::BlobDigestMismatch => {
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
            | Self::WriterPresentationFeatureOmitted
            | Self::WriterAssemblyMarkerOmitted
            | Self::WriterProductMarkerOmitted
            | Self::WriterPositionHistoryBaked
            | Self::WriterMirrorPlaneBaked
            | Self::WriterSketchPlaneBaked
            | Self::WriterPlaneComponentOmitted => LossTaxonomy::FeatureHistoryRetained,
            Self::AssemblyJointUnresolved
            | Self::AssemblyJointCopyAssumed
            | Self::AssemblyJointLimitsUnread
            | Self::AssemblyOccurrenceUnplaced
            | Self::AssemblyPlacementUnread
            | Self::WriterSuppressedOccurrenceOmitted
            | Self::WriterSuppressedComponentOmitted
            | Self::WriterSuppressedOccurrenceFeatureOmitted => {
                LossTaxonomy::AssemblyPlacementsNotTransferred
            }
            Self::AssemblyLinksUndecoded
            | Self::PendingChangeUnread
            | Self::ParametersUndecoded
            | Self::WriterTextParameterOmitted
            | Self::WriterSketchJointAssumed
            | Self::DocumentSectionUndecoded
            | Self::EntryRetained
            | Self::DrawingUndecoded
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
            | Self::WriterSpreadsheetLayoutOmitted => LossTaxonomy::MetadataNotTransferred,
            Self::PcurveOmitted => LossTaxonomy::PcurveOmitted,
            Self::FaceShared => LossTaxonomy::TopologyNotTransferred,
            Self::ModelCacheAbsent => LossTaxonomy::MissingGeometryStream,
        }
    }

    /// Namespaced [`LossKind`] for this local code, classified by taxonomy.
    #[must_use]
    pub(crate) fn kind(self) -> LossKind {
        LossKind::namespaced(NAMESPACE, self.code(), self.shared_taxonomy())
    }

    /// Build a [`LossNote`] for this code with the given per-instance message.
    #[must_use]
    pub(crate) fn note(self, message: impl Into<String>) -> LossNote {
        LossNote::new(self.kind(), message).with_severity(self.severity())
    }
}

#[cfg(test)]
mod tests {
    use super::SolidcraftLossCode;

    #[test]
    fn intermediate_model_cache_is_feature_history_loss() {
        use cadmpeg_ir::report::loss::LossTaxonomy;
        assert_eq!(
            SolidcraftLossCode::ModelCacheUndecoded.shared_taxonomy(),
            LossTaxonomy::FeatureHistoryRetained
        );
        assert_eq!(
            SolidcraftLossCode::ModelCacheStale.shared_taxonomy(),
            LossTaxonomy::GeometryNotTransferred
        );
        assert_eq!(
            SolidcraftLossCode::ModelCacheMalformed.shared_taxonomy(),
            LossTaxonomy::GeometryNotTransferred
        );
        assert_eq!(
            SolidcraftLossCode::BodyUndecoded.shared_taxonomy(),
            LossTaxonomy::GeometryNotTransferred
        );
    }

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
                "history.sketch-curve-untyped",
                "history.sketch-plane-unresolved",
                "history.sketch-constraint-native",
                "history.native-value-omitted",
                "assembly.joint-unresolved",
                "assembly.joint-copy-assumed",
                "assembly.joint-limits-unread",
                "assembly.occurrence-unplaced",
                "assembly.placement-unread",
                "assembly.links-undecoded",
                "document.pending-change-unread",
                "history.split-side-inferred",
                "appearance.opacity-unread",
                "writer.history-step-fallback",
                "writer.text-parameter-omitted",
                "writer.spreadsheet-layout-omitted",
                "writer.sketch-text-omitted",
                "writer.sketch-joint-assumed",
                "writer.presentation-feature-omitted",
                "writer.assembly-marker-omitted",
                "writer.product-marker-omitted",
                "writer.position-history-baked",
                "writer.mirror-plane-baked",
                "writer.sketch-plane-baked",
                "writer.plane-component-omitted",
                "writer.suppressed-occurrence-omitted",
                "writer.suppressed-component-omitted",
                "writer.suppressed-occurrence-feature-omitted",
            ]
        );
    }

    #[test]
    fn codes_are_unique_and_well_formed() {
        cadmpeg_test_support::losses::assert_codes_well_formed(
            SolidcraftLossCode::ALL.iter().map(|code| code.code()),
            u8::is_ascii_lowercase,
        );
    }

    #[test]
    fn note_takes_severity_from_the_code() {
        for code in SolidcraftLossCode::ALL {
            let note = code.note("x");
            assert_eq!(note.severity, code.severity());
            assert_eq!(note.message, "x");
        }
    }
}
