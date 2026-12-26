// SPDX-License-Identifier: Apache-2.0
//! Stable loss vocabulary for Alibre Design part decoding.
//!
//! Every fallback, approximation, and drop the decoder reports carries a
//! stable machine-readable code from [`AlibreLossCode`]. The string form is the
//! contract. [`AlibreLossCode::note`] is the construction path for a decode-time
//! [`LossNote`]: it fixes the loss category and severity from the code.

use cadmpeg_ir::report::{
    loss::{LossKind, LossNamespace, LossNote, LossTaxonomy},
    Severity,
};

const NAMESPACE: LossNamespace<'static> = cadmpeg_ir::loss_namespace!("alibre");

cadmpeg_ir::loss_codes! {
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum AlibreLossCode {
    ContainerNoncanonical,
    GeometryFramedWithoutCarriers,
    GeometryProceduralSurfaceUntyped,
    GeometryProceduralSurfaceFieldsUnprojected,
    GeometryBlendSupportPartial,
    GeometryProceduralCurveUndecoded,
    GeometryProceduralCurveApproximated,
    GeometryPcurveUndecoded,
    GeometryUseCurveIntervalInvalid,
    GeometryHelixAxisAssumed,
    GeometryTolerantCoedgeExtensionUnsettled,
    GeometryTolerantCoedgeExtensionTailUnread,
    GeometrySupportChartUnresolved,
    HeaderMetadataUnresolved,
    HeaderScaleUnverified,
    HeaderToleranceUnresolved,
    VertexToleranceUnresolved,
    EdgeToleranceUnresolved,
    TopologyShellUnprojected,
    TopologyFaceBoundaryUnstated,
    TopologyFacesNotEmitted,
    SourceRecordNameUnresolved,
    SourceRecordExtensionsUnprojected,
    SourceDialectUnverified,
    SourceStreamsUndecoded,
    KernelRecordsUnread,
    HistoryOperationUnmapped,
    HistoryConstraintUnmapped,
    HistoryHoleShapeAssumed,
    HistorySketchGeometryUnmapped,
    HistorySpatialGeometryUnmapped,
    HistorySpatialConstraintUnmapped,
    HistoryDimensionAnnotationUnmapped,
    HistoryEdgeSelectionUnresolved,
    HistoryFaceSelectionUnresolved,
    HistoryLoftSettingsUnmapped,
    HistoryChamferSettingsUnmapped,
    HistorySweepSettingsUnmapped,
    HistoryBodyFormUnresolved,
    HistorySweepSketchUnresolved,
    HistoryDirectionFlagAssumed,
    HistoryVariableFilletDirectionAssumed,
    HistoryVariableFilletLawUnproven,
    HistoryStateUnread,
    HistoryStateIndexMismatch,
    HistoryHolePositionUnresolved,
    HistoryStreamUnread,
    HistoryRecordUnread,
    HistoryReferenceMissing,
    HistoryPresentationUnmapped,
    HistoryParameterEquationUnmapped,
    HistoryParameterEquationAssumed,
    HistoryParameterUnitAssumed,
    HistorySheetMetalSettingsUnmapped,
    AssemblyMemberUnavailable,
    AssemblyMemberUndecoded,
    AssemblyMemberCycle,
    AssemblyExpansionTruncated,
    AssemblyMemberDesignUnmerged,
    AssemblyPlacementUnreadable,
    AssemblyInclusionUnmapped,
    AssemblyNestedStateUnread,
    AssemblyEntitiesUnread,
    AssemblyConfigurationUnmapped,
    AssemblyMemberDialectUnverified,
    AssemblyMemberDocumentMismatch,
    AssemblyReferenceMismatch,
    AssemblyRecordUnreadable,
    /// An inclusion lists members that state a GUID (attribute 5 or 6) which the occurrence does not carry.
    AssemblyMemberGuidUnmapped,
    AssemblyUnitUnverified,
    AssemblyDatumsUnread,
    AssemblyMemberToleranceUnmerged,
    AssemblyConstraintUnresolved,
    AssemblyConstraintFieldUnmapped,
}
}

impl AlibreLossCode {
    const fn code(self) -> &'static str {
        match self {
            Self::ContainerNoncanonical => "container.noncanonical",
            Self::GeometryFramedWithoutCarriers => "geometry.framed-without-carriers",
            Self::GeometryProceduralSurfaceUntyped => "geometry.procedural-surface-untyped",
            Self::GeometryProceduralSurfaceFieldsUnprojected => {
                "geometry.procedural-surface-fields-unprojected"
            }
            Self::GeometryBlendSupportPartial => "geometry.blend-support-partial",
            Self::GeometryProceduralCurveUndecoded => "geometry.procedural-curve-undecoded",
            Self::GeometryProceduralCurveApproximated => "geometry.procedural-curve-approximated",
            Self::GeometryPcurveUndecoded => "geometry.pcurve-undecoded",
            Self::GeometryUseCurveIntervalInvalid => "geometry.use-curve-interval-invalid",
            Self::GeometryHelixAxisAssumed => "geometry.helix-axis-assumed",
            Self::GeometryTolerantCoedgeExtensionUnsettled => {
                "geometry.tolerant-coedge-extension-unsettled"
            }
            Self::GeometryTolerantCoedgeExtensionTailUnread => {
                "geometry.tolerant-coedge-extension-tail-unread"
            }
            Self::GeometrySupportChartUnresolved => "geometry.support-chart-unresolved",
            Self::HeaderMetadataUnresolved => "header.metadata-unresolved",
            Self::HeaderScaleUnverified => "header.scale-unverified",
            Self::HeaderToleranceUnresolved => "header.tolerance-unresolved",
            Self::VertexToleranceUnresolved => "vertex.tolerance-unresolved",
            Self::EdgeToleranceUnresolved => "edge.tolerance-unresolved",
            Self::TopologyShellUnprojected => "topology.shell-unprojected",
            Self::TopologyFaceBoundaryUnstated => "topology.face-boundary-unstated",
            Self::TopologyFacesNotEmitted => "topology.faces-not-emitted",
            Self::SourceRecordNameUnresolved => "source.record-name-unresolved",
            Self::SourceRecordExtensionsUnprojected => "source.record-extensions-unprojected",
            Self::SourceDialectUnverified => "source.kernel-dialect-unverified",
            Self::SourceStreamsUndecoded => "source.streams-undecoded",
            Self::KernelRecordsUnread => "source.kernel-records-unread",
            Self::HistorySpatialGeometryUnmapped => "history.spatial-sketch-geometry-unmapped",
            Self::HistorySpatialConstraintUnmapped => "history.spatial-sketch-constraint-unmapped",
            Self::HistoryOperationUnmapped => "history.operation-unmapped",
            Self::HistoryHoleShapeAssumed => "history.hole-shape-assumed",
            Self::HistoryConstraintUnmapped => "history.sketch-constraint-unmapped",
            Self::HistorySketchGeometryUnmapped => "history.sketch-geometry-unmapped",
            Self::HistoryDimensionAnnotationUnmapped => "history.dimension-annotation-unmapped",
            Self::HistoryEdgeSelectionUnresolved => "history.edge-selection-unresolved",
            Self::HistoryFaceSelectionUnresolved => "history.face-selection-unresolved",
            Self::HistoryLoftSettingsUnmapped => "history.loft-settings-unmapped",
            Self::HistoryChamferSettingsUnmapped => "history.chamfer-settings-unmapped",
            Self::HistorySweepSketchUnresolved => "history.sweep-sketch-unresolved",
            Self::HistoryBodyFormUnresolved => "history.body-form-unresolved",
            Self::HistorySweepSettingsUnmapped => "history.sweep-settings-unmapped",
            Self::HistoryDirectionFlagAssumed => "history.direction-flag-assumed",
            Self::HistoryVariableFilletDirectionAssumed => {
                "history.variable-fillet-direction-assumed"
            }
            Self::HistoryVariableFilletLawUnproven => "history.variable-fillet-law-unproven",
            Self::HistoryStateUnread => "history.state-unread",
            Self::HistoryStateIndexMismatch => "history.state-index-mismatch",
            Self::HistoryHolePositionUnresolved => "history.hole-position-unresolved",
            Self::HistoryStreamUnread => "history.stream-unread",
            Self::HistoryRecordUnread => "history.record-unread",
            Self::HistoryReferenceMissing => "history.reference-missing",
            Self::HistoryPresentationUnmapped => "history.presentation-unmapped",
            Self::HistoryParameterEquationUnmapped => "history.parameter-equation-unmapped",
            Self::HistoryParameterEquationAssumed => "history.parameter-equation-assumed",
            Self::HistoryParameterUnitAssumed => "history.parameter-unit-assumed",
            Self::HistorySheetMetalSettingsUnmapped => "history.sheet-metal-settings-unmapped",
            Self::AssemblyMemberUnavailable => "assembly.member-unavailable",
            Self::AssemblyMemberUndecoded => "assembly.member-undecoded",
            Self::AssemblyMemberCycle => "assembly.member-cycle",
            Self::AssemblyExpansionTruncated => "assembly.expansion-truncated",
            Self::AssemblyMemberDesignUnmerged => "assembly.member-design-unmerged",
            Self::AssemblyPlacementUnreadable => "assembly.placement-unreadable",
            Self::AssemblyInclusionUnmapped => "assembly.inclusion-field-unmapped",
            Self::AssemblyNestedStateUnread => "assembly.nested-member-state-unread",
            Self::AssemblyEntitiesUnread => "assembly.entities-unread",
            Self::AssemblyConfigurationUnmapped => "assembly.configuration-unmapped",
            Self::AssemblyMemberDialectUnverified => "assembly.member-dialect-unverified",
            Self::AssemblyMemberDocumentMismatch => "assembly.member-document-mismatch",
            Self::AssemblyReferenceMismatch => "assembly.reference-mismatch",
            Self::AssemblyRecordUnreadable => "assembly.record-unreadable",
            Self::AssemblyMemberGuidUnmapped => "assembly.member-guid-unmapped",
            Self::AssemblyUnitUnverified => "assembly.unit-unverified",
            Self::AssemblyDatumsUnread => "assembly.datums-unread",
            Self::AssemblyMemberToleranceUnmerged => "assembly.member-tolerance-unmerged",
            Self::AssemblyConstraintUnresolved => "assembly.constraint-unresolved",
            Self::AssemblyConstraintFieldUnmapped => "assembly.constraint-field-unmapped",
        }
    }

    const fn severity(self) -> Severity {
        match self {
            Self::GeometryFramedWithoutCarriers | Self::HeaderScaleUnverified => Severity::Blocking,
            Self::TopologyFacesNotEmitted => Severity::Error,
            Self::ContainerNoncanonical
            | Self::GeometryProceduralSurfaceUntyped
            | Self::GeometryProceduralSurfaceFieldsUnprojected
            | Self::GeometryBlendSupportPartial
            | Self::GeometryProceduralCurveUndecoded
            | Self::GeometryProceduralCurveApproximated
            | Self::GeometryPcurveUndecoded
            | Self::GeometryUseCurveIntervalInvalid
            | Self::GeometryHelixAxisAssumed
            | Self::GeometryTolerantCoedgeExtensionUnsettled
            | Self::GeometryTolerantCoedgeExtensionTailUnread
            | Self::GeometrySupportChartUnresolved
            | Self::HeaderMetadataUnresolved
            | Self::HeaderToleranceUnresolved
            | Self::VertexToleranceUnresolved
            | Self::EdgeToleranceUnresolved
            | Self::TopologyShellUnprojected
            | Self::TopologyFaceBoundaryUnstated
            | Self::SourceRecordNameUnresolved
            | Self::SourceRecordExtensionsUnprojected
            | Self::SourceDialectUnverified
            | Self::SourceStreamsUndecoded
            | Self::KernelRecordsUnread
            | Self::HistoryOperationUnmapped
            | Self::HistoryHoleShapeAssumed
            | Self::HistoryConstraintUnmapped
            | Self::HistorySpatialGeometryUnmapped
            | Self::HistorySpatialConstraintUnmapped
            | Self::HistorySketchGeometryUnmapped
            | Self::HistoryDimensionAnnotationUnmapped
            | Self::HistoryEdgeSelectionUnresolved
            | Self::HistoryFaceSelectionUnresolved
            | Self::HistoryChamferSettingsUnmapped
            | Self::HistoryLoftSettingsUnmapped
            | Self::HistorySweepSketchUnresolved
            | Self::HistoryBodyFormUnresolved
            | Self::HistorySweepSettingsUnmapped
            | Self::HistoryDirectionFlagAssumed
            | Self::HistoryVariableFilletDirectionAssumed
            | Self::HistoryVariableFilletLawUnproven
            | Self::HistoryStateUnread
            | Self::HistoryStateIndexMismatch
            | Self::HistoryHolePositionUnresolved
            | Self::HistoryStreamUnread
            | Self::HistoryRecordUnread
            | Self::HistoryReferenceMissing
            | Self::HistoryPresentationUnmapped
            | Self::HistoryParameterEquationUnmapped
            | Self::HistoryParameterEquationAssumed
            | Self::HistoryParameterUnitAssumed
            | Self::HistorySheetMetalSettingsUnmapped
            | Self::AssemblyMemberUnavailable
            | Self::AssemblyMemberUndecoded
            | Self::AssemblyMemberCycle
            | Self::AssemblyExpansionTruncated
            | Self::AssemblyMemberDesignUnmerged
            | Self::AssemblyPlacementUnreadable
            | Self::AssemblyInclusionUnmapped
            | Self::AssemblyNestedStateUnread
            | Self::AssemblyEntitiesUnread
            | Self::AssemblyConfigurationUnmapped
            | Self::AssemblyMemberDialectUnverified
            | Self::AssemblyMemberDocumentMismatch
            | Self::AssemblyReferenceMismatch
            | Self::AssemblyRecordUnreadable
            | Self::AssemblyMemberGuidUnmapped
            | Self::AssemblyUnitUnverified
            | Self::AssemblyDatumsUnread
            | Self::AssemblyMemberToleranceUnmerged
            | Self::AssemblyConstraintUnresolved
            | Self::AssemblyConstraintFieldUnmapped => Severity::Warning,
        }
    }

    const fn shared_taxonomy(self) -> LossTaxonomy {
        match self {
            Self::GeometryFramedWithoutCarriers
            | Self::GeometryProceduralSurfaceUntyped
            | Self::GeometryProceduralSurfaceFieldsUnprojected
            | Self::GeometryPcurveUndecoded
            | Self::GeometrySupportChartUnresolved
            | Self::GeometryUseCurveIntervalInvalid
            | Self::HeaderToleranceUnresolved
            | Self::VertexToleranceUnresolved
            | Self::EdgeToleranceUnresolved
            | Self::TopologyShellUnprojected
            | Self::HeaderScaleUnverified => LossTaxonomy::GeometryNotTransferred,
            Self::SourceDialectUnverified | Self::AssemblyMemberDialectUnverified => {
                LossTaxonomy::SourceDialectUnverified
            }
            Self::GeometryBlendSupportPartial
            | Self::GeometryProceduralCurveUndecoded
            | Self::GeometryProceduralCurveApproximated => LossTaxonomy::ProceduralReduced,
            Self::GeometryHelixAxisAssumed
            | Self::GeometryTolerantCoedgeExtensionUnsettled
            | Self::GeometryTolerantCoedgeExtensionTailUnread => LossTaxonomy::DecodeDiagnostic,
            Self::TopologyFaceBoundaryUnstated | Self::TopologyFacesNotEmitted => {
                LossTaxonomy::TopologyNotTransferred
            }
            Self::ContainerNoncanonical
            | Self::HeaderMetadataUnresolved
            | Self::SourceRecordNameUnresolved => LossTaxonomy::NoncanonicalSourceSyntax,
            Self::KernelRecordsUnread => LossTaxonomy::RecordNotTyped,
            Self::SourceRecordExtensionsUnprojected | Self::SourceStreamsUndecoded => {
                LossTaxonomy::MetadataNotTransferred
            }
            Self::HistoryOperationUnmapped
            | Self::HistoryHoleShapeAssumed
            | Self::HistoryConstraintUnmapped
            | Self::HistorySpatialGeometryUnmapped
            | Self::HistorySpatialConstraintUnmapped
            | Self::HistorySketchGeometryUnmapped
            | Self::HistoryDimensionAnnotationUnmapped
            | Self::HistoryEdgeSelectionUnresolved
            | Self::HistoryFaceSelectionUnresolved
            | Self::HistoryChamferSettingsUnmapped
            | Self::HistoryLoftSettingsUnmapped
            | Self::HistorySweepSketchUnresolved
            | Self::HistoryBodyFormUnresolved
            | Self::HistorySweepSettingsUnmapped
            | Self::HistoryDirectionFlagAssumed
            | Self::HistoryVariableFilletDirectionAssumed
            | Self::HistoryVariableFilletLawUnproven
            | Self::HistoryStateUnread
            | Self::HistoryStateIndexMismatch
            | Self::HistoryHolePositionUnresolved
            | Self::HistoryStreamUnread
            | Self::HistoryRecordUnread
            | Self::HistoryReferenceMissing
            | Self::HistoryPresentationUnmapped
            | Self::HistoryParameterEquationUnmapped
            | Self::HistoryParameterEquationAssumed
            | Self::HistoryParameterUnitAssumed
            | Self::HistorySheetMetalSettingsUnmapped => LossTaxonomy::FeatureHistoryRetained,
            Self::AssemblyMemberUnavailable
            | Self::AssemblyMemberUndecoded
            | Self::AssemblyMemberCycle
            | Self::AssemblyExpansionTruncated
            | Self::AssemblyMemberDesignUnmerged
            | Self::AssemblyMemberDocumentMismatch => LossTaxonomy::AssemblyComponentsExternal,
            Self::AssemblyPlacementUnreadable => LossTaxonomy::AssemblyPlacementsNotTransferred,
            Self::AssemblyInclusionUnmapped
            | Self::AssemblyNestedStateUnread
            | Self::AssemblyEntitiesUnread
            | Self::AssemblyRecordUnreadable
            | Self::AssemblyMemberGuidUnmapped
            | Self::AssemblyDatumsUnread
            | Self::AssemblyConstraintUnresolved
            | Self::AssemblyConstraintFieldUnmapped => LossTaxonomy::ObjectRecordsUntransferred,
            Self::AssemblyConfigurationUnmapped
            | Self::AssemblyReferenceMismatch
            | Self::AssemblyUnitUnverified
            | Self::AssemblyMemberToleranceUnmerged => LossTaxonomy::MetadataNotTransferred,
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
    use super::AlibreLossCode;

    #[test]
    fn code_strings_are_pinned() {
        let codes: Vec<&str> = AlibreLossCode::ALL.iter().map(|c| c.code()).collect();
        assert_eq!(
            codes,
            [
                "container.noncanonical",
                "geometry.framed-without-carriers",
                "geometry.procedural-surface-untyped",
                "geometry.procedural-surface-fields-unprojected",
                "geometry.blend-support-partial",
                "geometry.procedural-curve-undecoded",
                "geometry.procedural-curve-approximated",
                "geometry.pcurve-undecoded",
                "geometry.use-curve-interval-invalid",
                "geometry.helix-axis-assumed",
                "geometry.tolerant-coedge-extension-unsettled",
                "geometry.tolerant-coedge-extension-tail-unread",
                "geometry.support-chart-unresolved",
                "header.metadata-unresolved",
                "header.scale-unverified",
                "header.tolerance-unresolved",
                "vertex.tolerance-unresolved",
                "edge.tolerance-unresolved",
                "topology.shell-unprojected",
                "topology.face-boundary-unstated",
                "topology.faces-not-emitted",
                "source.record-name-unresolved",
                "source.record-extensions-unprojected",
                "source.kernel-dialect-unverified",
                "source.streams-undecoded",
                "source.kernel-records-unread",
                "history.operation-unmapped",
                "history.sketch-constraint-unmapped",
                "history.hole-shape-assumed",
                "history.sketch-geometry-unmapped",
                "history.spatial-sketch-geometry-unmapped",
                "history.spatial-sketch-constraint-unmapped",
                "history.dimension-annotation-unmapped",
                "history.edge-selection-unresolved",
                "history.face-selection-unresolved",
                "history.loft-settings-unmapped",
                "history.chamfer-settings-unmapped",
                "history.sweep-settings-unmapped",
                "history.body-form-unresolved",
                "history.sweep-sketch-unresolved",
                "history.direction-flag-assumed",
                "history.variable-fillet-direction-assumed",
                "history.variable-fillet-law-unproven",
                "history.state-unread",
                "history.state-index-mismatch",
                "history.hole-position-unresolved",
                "history.stream-unread",
                "history.record-unread",
                "history.reference-missing",
                "history.presentation-unmapped",
                "history.parameter-equation-unmapped",
                "history.parameter-equation-assumed",
                "history.parameter-unit-assumed",
                "history.sheet-metal-settings-unmapped",
                "assembly.member-unavailable",
                "assembly.member-undecoded",
                "assembly.member-cycle",
                "assembly.expansion-truncated",
                "assembly.member-design-unmerged",
                "assembly.placement-unreadable",
                "assembly.inclusion-field-unmapped",
                "assembly.nested-member-state-unread",
                "assembly.entities-unread",
                "assembly.configuration-unmapped",
                "assembly.member-dialect-unverified",
                "assembly.member-document-mismatch",
                "assembly.reference-mismatch",
                "assembly.record-unreadable",
                "assembly.member-guid-unmapped",
                "assembly.unit-unverified",
                "assembly.datums-unread",
                "assembly.member-tolerance-unmerged",
                "assembly.constraint-unresolved",
                "assembly.constraint-field-unmapped",
            ]
        );
    }

    #[test]
    fn codes_are_unique_and_well_formed() {
        cadmpeg_test_support::losses::assert_codes_well_formed(
            AlibreLossCode::ALL.iter().map(|code| code.code()),
            u8::is_ascii_lowercase,
        );
    }
}
