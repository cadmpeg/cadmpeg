// SPDX-License-Identifier: Apache-2.0
//! Stable loss vocabulary for Alibre Design part decoding.
//!
//! Every fallback, approximation, and drop the decoder reports carries a
//! stable machine-readable code from [`AlibreLossCode`]. The string form is the
//! contract. [`AlibreLossCode::note`] is the construction path for a decode-time
//! [`LossNote`]: it fixes the loss category and severity from the code.

use cadmpeg_ir::report::{
    loss::{LossKind, LossNamespace, LossNote, LossTaxonomy, NamespacedLossKind},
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
    GeometryProceduralCurveUndecoded,
    GeometryProceduralCurveApproximated,
    GeometryPcurveUndecoded,
    GeometryUseCurveIntervalInvalid,
    GeometryHelixAxisAssumed,
    GeometryIntersectionWayAssumed,
    GeometrySupportChartUnresolved,
    HeaderMetadataUnresolved,
    /// Records of one document property disagree; the first stated value stays.
    MetadataRecordsDisagree,
    HeaderScaleUnverified,
    HeaderToleranceUnresolved,
    VertexToleranceUnresolved,
    EdgeToleranceUnresolved,
    TopologyShellUnprojected,
    TopologyFaceBoundaryUnstated,
    TopologyFacesNotEmitted,
    SourceRecordNameUnresolved,
    SourceRecordExtensionsUnprojected,
    SourceRecordsUnread,
    SourceDialectUnverified,
    SourceStreamsUndecoded,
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
    HistoryIntegerRounded,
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
    /// A component file states no document GUID to compare with its reference.
    AssemblyMemberDocumentUnchecked,
    /// An inclusion lists members that state a GUID (attribute 5 or 6) which the occurrence does not carry.
    AssemblyMemberGuidUnmapped,
    AssemblyUnitUnverified,
    AssemblyDatumsUnread,
    AssemblyMemberToleranceUnmerged,
    AssemblyConstraintUnresolved,
    AssemblyConstraintFieldUnmapped,
    DrawingSheetsNotTransferred,
    DrawingViewsNotTransferred,
    DrawingDimensionsNotTransferred,
    DrawingAnnotationsNotTransferred,
    DrawingModelsExternal,
    DrawingStreamUnread,
}
}

type Spec = (&'static str, Severity, LossTaxonomy);

impl AlibreLossCode {
    /// The code string, the severity and the shared taxonomy.
    const fn spec(self) -> Spec {
        const fn warning(code: &'static str, taxonomy: LossTaxonomy) -> Spec {
            (code, Severity::Warning, taxonomy)
        }
        const fn history(code: &'static str) -> Spec {
            warning(code, LossTaxonomy::FeatureHistoryRetained)
        }
        match self {
            Self::ContainerNoncanonical => warning(
                "container.noncanonical",
                LossTaxonomy::NoncanonicalSourceSyntax,
            ),
            Self::GeometryFramedWithoutCarriers => (
                "geometry.framed-without-carriers",
                Severity::Blocking,
                LossTaxonomy::GeometryNotTransferred,
            ),
            Self::GeometryProceduralSurfaceUntyped => warning(
                "geometry.procedural-surface-untyped",
                LossTaxonomy::GeometryNotTransferred,
            ),
            Self::GeometryProceduralSurfaceFieldsUnprojected => warning(
                "geometry.procedural-surface-fields-unprojected",
                LossTaxonomy::GeometryNotTransferred,
            ),
            Self::GeometryProceduralCurveUndecoded => warning(
                "geometry.procedural-curve-undecoded",
                LossTaxonomy::ProceduralReduced,
            ),
            Self::GeometryProceduralCurveApproximated => warning(
                "geometry.procedural-curve-approximated",
                LossTaxonomy::ProceduralReduced,
            ),
            Self::GeometryPcurveUndecoded => warning(
                "geometry.pcurve-undecoded",
                LossTaxonomy::GeometryNotTransferred,
            ),
            Self::GeometryUseCurveIntervalInvalid => warning(
                "geometry.use-curve-interval-invalid",
                LossTaxonomy::GeometryNotTransferred,
            ),
            Self::GeometryHelixAxisAssumed => warning(
                "geometry.helix-axis-assumed",
                LossTaxonomy::DecodeDiagnostic,
            ),
            Self::GeometryIntersectionWayAssumed => warning(
                "geometry.intersection-way-assumed",
                LossTaxonomy::DecodeDiagnostic,
            ),
            Self::GeometrySupportChartUnresolved => warning(
                "geometry.support-chart-unresolved",
                LossTaxonomy::GeometryNotTransferred,
            ),
            Self::HeaderMetadataUnresolved => warning(
                "header.metadata-unresolved",
                LossTaxonomy::NoncanonicalSourceSyntax,
            ),
            Self::MetadataRecordsDisagree => warning(
                "metadata.records-disagree",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::HeaderScaleUnverified => (
                "header.scale-unverified",
                Severity::Blocking,
                LossTaxonomy::GeometryNotTransferred,
            ),
            Self::HeaderToleranceUnresolved => warning(
                "header.tolerance-unresolved",
                LossTaxonomy::GeometryNotTransferred,
            ),
            Self::VertexToleranceUnresolved => warning(
                "vertex.tolerance-unresolved",
                LossTaxonomy::GeometryNotTransferred,
            ),
            Self::EdgeToleranceUnresolved => warning(
                "edge.tolerance-unresolved",
                LossTaxonomy::GeometryNotTransferred,
            ),
            Self::TopologyShellUnprojected => warning(
                "topology.shell-unprojected",
                LossTaxonomy::GeometryNotTransferred,
            ),
            Self::TopologyFaceBoundaryUnstated => warning(
                "topology.face-boundary-unstated",
                LossTaxonomy::TopologyNotTransferred,
            ),
            Self::TopologyFacesNotEmitted => (
                "topology.faces-not-emitted",
                Severity::Error,
                LossTaxonomy::TopologyNotTransferred,
            ),
            Self::SourceRecordNameUnresolved => warning(
                "source.record-name-unresolved",
                LossTaxonomy::NoncanonicalSourceSyntax,
            ),
            Self::SourceRecordExtensionsUnprojected => warning(
                "source.record-extensions-unprojected",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::SourceRecordsUnread => warning(
                "source.records-unread",
                LossTaxonomy::GeometryNotTransferred,
            ),
            Self::SourceDialectUnverified => warning(
                "source.kernel-dialect-unverified",
                LossTaxonomy::SourceDialectUnverified,
            ),
            Self::SourceStreamsUndecoded => warning(
                "source.streams-undecoded",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::HistoryOperationUnmapped => history("history.operation-unmapped"),
            Self::HistoryConstraintUnmapped => history("history.sketch-constraint-unmapped"),
            Self::HistoryHoleShapeAssumed => history("history.hole-shape-assumed"),
            Self::HistorySketchGeometryUnmapped => history("history.sketch-geometry-unmapped"),
            Self::HistorySpatialGeometryUnmapped => {
                history("history.spatial-sketch-geometry-unmapped")
            }
            Self::HistorySpatialConstraintUnmapped => {
                history("history.spatial-sketch-constraint-unmapped")
            }
            Self::HistoryDimensionAnnotationUnmapped => {
                history("history.dimension-annotation-unmapped")
            }
            Self::HistoryEdgeSelectionUnresolved => history("history.edge-selection-unresolved"),
            Self::HistoryFaceSelectionUnresolved => history("history.face-selection-unresolved"),
            Self::HistoryLoftSettingsUnmapped => history("history.loft-settings-unmapped"),
            Self::HistoryChamferSettingsUnmapped => history("history.chamfer-settings-unmapped"),
            Self::HistorySweepSettingsUnmapped => history("history.sweep-settings-unmapped"),
            Self::HistoryBodyFormUnresolved => history("history.body-form-unresolved"),
            Self::HistorySweepSketchUnresolved => history("history.sweep-sketch-unresolved"),
            Self::HistoryDirectionFlagAssumed => history("history.direction-flag-assumed"),
            Self::HistoryVariableFilletDirectionAssumed => {
                history("history.variable-fillet-direction-assumed")
            }
            Self::HistoryVariableFilletLawUnproven => {
                history("history.variable-fillet-law-unproven")
            }
            Self::HistoryStateUnread => history("history.state-unread"),
            Self::HistoryStateIndexMismatch => history("history.state-index-mismatch"),
            Self::HistoryHolePositionUnresolved => history("history.hole-position-unresolved"),
            Self::HistoryStreamUnread => history("history.stream-unread"),
            Self::HistoryRecordUnread => history("history.record-unread"),
            Self::HistoryIntegerRounded => history("history.integer-rounded"),
            Self::HistoryReferenceMissing => history("history.reference-missing"),
            Self::HistoryPresentationUnmapped => history("history.presentation-unmapped"),
            Self::HistoryParameterEquationUnmapped => {
                history("history.parameter-equation-unmapped")
            }
            Self::HistoryParameterEquationAssumed => history("history.parameter-equation-assumed"),
            Self::HistoryParameterUnitAssumed => history("history.parameter-unit-assumed"),
            Self::HistorySheetMetalSettingsUnmapped => {
                history("history.sheet-metal-settings-unmapped")
            }
            Self::AssemblyMemberUnavailable => warning(
                "assembly.member-unavailable",
                LossTaxonomy::AssemblyComponentsExternal,
            ),
            Self::AssemblyMemberUndecoded => warning(
                "assembly.member-undecoded",
                LossTaxonomy::AssemblyComponentsExternal,
            ),
            Self::AssemblyMemberCycle => warning(
                "assembly.member-cycle",
                LossTaxonomy::AssemblyComponentsExternal,
            ),
            Self::AssemblyExpansionTruncated => warning(
                "assembly.expansion-truncated",
                LossTaxonomy::AssemblyComponentsExternal,
            ),
            Self::AssemblyMemberDesignUnmerged => warning(
                "assembly.member-design-unmerged",
                LossTaxonomy::AssemblyComponentsExternal,
            ),
            Self::AssemblyPlacementUnreadable => warning(
                "assembly.placement-unreadable",
                LossTaxonomy::AssemblyPlacementsNotTransferred,
            ),
            Self::AssemblyInclusionUnmapped => warning(
                "assembly.inclusion-field-unmapped",
                LossTaxonomy::ObjectRecordsUntransferred,
            ),
            Self::AssemblyNestedStateUnread => warning(
                "assembly.nested-member-state-unread",
                LossTaxonomy::ObjectRecordsUntransferred,
            ),
            Self::AssemblyEntitiesUnread => warning(
                "assembly.entities-unread",
                LossTaxonomy::ObjectRecordsUntransferred,
            ),
            Self::AssemblyConfigurationUnmapped => warning(
                "assembly.configuration-unmapped",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::AssemblyMemberDialectUnverified => warning(
                "assembly.member-dialect-unverified",
                LossTaxonomy::SourceDialectUnverified,
            ),
            Self::AssemblyMemberDocumentMismatch => warning(
                "assembly.member-document-mismatch",
                LossTaxonomy::AssemblyComponentsExternal,
            ),
            Self::AssemblyReferenceMismatch => warning(
                "assembly.reference-mismatch",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::AssemblyMemberDocumentUnchecked => warning(
                "assembly.member-document-unchecked",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::AssemblyRecordUnreadable => warning(
                "assembly.record-unreadable",
                LossTaxonomy::ObjectRecordsUntransferred,
            ),
            Self::AssemblyMemberGuidUnmapped => warning(
                "assembly.member-guid-unmapped",
                LossTaxonomy::ObjectRecordsUntransferred,
            ),
            Self::AssemblyUnitUnverified => warning(
                "assembly.unit-unverified",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::AssemblyDatumsUnread => warning(
                "assembly.datums-unread",
                LossTaxonomy::ObjectRecordsUntransferred,
            ),
            Self::AssemblyMemberToleranceUnmerged => warning(
                "assembly.member-tolerance-unmerged",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::AssemblyConstraintUnresolved => warning(
                "assembly.constraint-unresolved",
                LossTaxonomy::ObjectRecordsUntransferred,
            ),
            Self::AssemblyConstraintFieldUnmapped => warning(
                "assembly.constraint-field-unmapped",
                LossTaxonomy::ObjectRecordsUntransferred,
            ),
            Self::DrawingSheetsNotTransferred => warning(
                "drawing.sheets-not-transferred",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::DrawingViewsNotTransferred => warning(
                "drawing.views-not-transferred",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::DrawingDimensionsNotTransferred => warning(
                "drawing.dimensions-not-transferred",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::DrawingAnnotationsNotTransferred => warning(
                "drawing.annotations-not-transferred",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::DrawingModelsExternal => (
                "drawing.models-external",
                Severity::Info,
                LossTaxonomy::AssemblyComponentsExternal,
            ),
            Self::DrawingStreamUnread => warning(
                "drawing.stream-unread",
                LossTaxonomy::MetadataNotTransferred,
            ),
        }
    }

    /// The strict floor `alibre.md` (Strict floor) states: a compound-file
    /// deviation that the reader recovers from pins Warning.
    const fn strict_floor(self) -> Option<Severity> {
        match self {
            Self::ContainerNoncanonical => Some(Severity::Warning),
            _ => None,
        }
    }

    #[must_use]
    pub(crate) fn kind(self) -> LossKind {
        let (code, _, taxonomy) = self.spec();
        NamespacedLossKind::new(NAMESPACE, code, taxonomy)
            .with_strict_floor(self.strict_floor())
            .into()
    }

    #[must_use]
    pub(crate) fn note(self, message: impl Into<String>) -> LossNote {
        let (_, severity, _) = self.spec();
        LossNote::new(self.kind(), message).with_severity(severity)
    }
}

#[cfg(test)]
mod tests {
    use super::AlibreLossCode;

    #[test]
    fn code_strings_are_pinned() {
        let codes: Vec<&str> = AlibreLossCode::ALL.iter().map(|c| c.spec().0).collect();
        assert_eq!(
            codes,
            [
                "container.noncanonical",
                "geometry.framed-without-carriers",
                "geometry.procedural-surface-untyped",
                "geometry.procedural-surface-fields-unprojected",
                "geometry.procedural-curve-undecoded",
                "geometry.procedural-curve-approximated",
                "geometry.pcurve-undecoded",
                "geometry.use-curve-interval-invalid",
                "geometry.helix-axis-assumed",
                "geometry.intersection-way-assumed",
                "geometry.support-chart-unresolved",
                "header.metadata-unresolved",
                "metadata.records-disagree",
                "header.scale-unverified",
                "header.tolerance-unresolved",
                "vertex.tolerance-unresolved",
                "edge.tolerance-unresolved",
                "topology.shell-unprojected",
                "topology.face-boundary-unstated",
                "topology.faces-not-emitted",
                "source.record-name-unresolved",
                "source.record-extensions-unprojected",
                "source.records-unread",
                "source.kernel-dialect-unverified",
                "source.streams-undecoded",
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
                "history.integer-rounded",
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
                "assembly.member-document-unchecked",
                "assembly.member-guid-unmapped",
                "assembly.unit-unverified",
                "assembly.datums-unread",
                "assembly.member-tolerance-unmerged",
                "assembly.constraint-unresolved",
                "assembly.constraint-field-unmapped",
                "drawing.sheets-not-transferred",
                "drawing.views-not-transferred",
                "drawing.dimensions-not-transferred",
                "drawing.annotations-not-transferred",
                "drawing.models-external",
                "drawing.stream-unread",
            ]
        );
    }

    #[test]
    fn codes_are_unique_and_well_formed() {
        cadmpeg_test_support::losses::assert_codes_well_formed(
            AlibreLossCode::ALL.iter().map(|code| code.spec().0),
            u8::is_ascii_lowercase,
        );
    }
}
