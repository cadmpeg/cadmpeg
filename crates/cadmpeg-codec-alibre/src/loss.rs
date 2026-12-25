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
/// A stable, machine-readable identifier for one Alibre transfer loss.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum AlibreLossCode {
    /// The compound container uses an admitted noncanonical encoding.
    ContainerNoncanonical,
    /// The ACIS stream framed but decoded no surfaces, points, or faces.
    GeometryFramedWithoutCarriers,
    /// A face rests on a procedural surface construction without a decoded carrier.
    GeometryProceduralSurfaceUntyped,
    /// A blend construction has native fields with no neutral projection.
    GeometryProceduralSurfaceFieldsUnprojected,
    /// An edge rests on a procedural curve record without a decoded carrier.
    GeometryProceduralCurveUndecoded,
    /// An edge carries a curve fitted to the intersection of its surfaces.
    GeometryProceduralCurveApproximated,
    /// A coedge names a pcurve record with no decodable 2D carrier.
    GeometryPcurveUndecoded,
    /// A tolerant-coedge use curve has decreasing carrier endpoints.
    GeometryUseCurveIntervalInvalid,
    /// A helix curve record stores the zero vector as its axis; the axis is
    /// stated as the unit normal of the radial plane.
    GeometryHelixAxisAssumed,
    /// A native support pcurve has no surface in its construction chart.
    GeometrySupportChartUnresolved,
    /// The header scale is not the centimetre the decoder reads lengths in.
    HeaderScaleUnverified,
    /// A header tolerance cannot supply a positive finite document tolerance.
    HeaderToleranceUnresolved,
    /// A tolerant vertex has no positive finite evaluated tolerance.
    VertexToleranceUnresolved,
    /// Tolerant-edge tolerance cannot enter the positive neutral scalar.
    EdgeToleranceUnresolved,
    /// A shell has no admissible member or owner.
    TopologyShellUnprojected,
    /// A face states no loop on an unbounded surface, which no face covers whole.
    TopologyFaceBoundaryUnstated,
    /// Faces state no surface record. They are not in the document.
    TopologyFacesNotEmitted,
    /// A framed record has no leading source-name component.
    SourceRecordNameUnresolved,
    /// Integers of the extended entity base have no neutral projection.
    SourceRecordExtensionsUnprojected,
    /// The ACIS save format lies outside the verified Spatial ACIS bands.
    SourceDialectUnverified,
    /// Streams of the container carry no decoded content in the IR.
    SourceStreamsUndecoded,
    /// A history state holds an operation record that no feature of the history maps.
    HistoryOperationUnmapped,
    /// A sketch constraint record has a kind or operands that the history does not map.
    HistoryConstraintUnmapped,
    HistoryHoleShapeAssumed,
    /// A sketch primitive holds a geometry record that the history does not map.
    HistorySketchGeometryUnmapped,
    HistorySpatialGeometryUnmapped,
    HistorySpatialConstraintUnmapped,
    /// A driving dimension holds annotation geometry that the history does not map.
    HistoryDimensionAnnotationUnmapped,
    /// A feature selects edges by a topology signature that names no edge of the body.
    HistoryEdgeSelectionUnresolved,
    /// A sketch lies on a face that a topology signature names, and the signature names no single face of the body: no face carries it in the plane of the sketch, or a later feature split it.
    HistoryFaceSelectionUnresolved,
    /// A loft holds settings after its section list that the history does not map.
    HistoryLoftSettingsUnmapped,
    /// Chamfer side and control fields remain native.
    HistoryChamferSettingsUnmapped,
    /// A sweep holds attributes, or a path condition, that the history does not map.
    HistorySweepSettingsUnmapped,
    HistoryBodyFormUnresolved,
    /// A sweep profile or path names a record without a decoded sketch state.
    HistorySweepSketchUnresolved,
    /// An end condition holds a logical that the history reads as the reversal of the sketch normal.
    HistoryDirectionFlagAssumed,
    /// A variable fillet takes its first radius at the start of its edge chain in the stored direction of the edge.
    HistoryVariableFilletDirectionAssumed,
    /// The blend of a variable fillet does not prove how the radius runs between its two ends.
    HistoryVariableFilletLawUnproven,
    /// A state of the list is unreadable and gives no feature.
    HistoryStateUnread,
    /// A state stores an index that disagrees with its position in the state list.
    HistoryStateIndexMismatch,
    /// A hole has a sketch with no point, so its positions are not read.
    HistoryHolePositionUnresolved,
    /// The `STEP_DATA` stream holds no Alibre feature history.
    HistoryStreamUnread,
    /// Statements of the `STEP_DATA` stream of a part do not read, and the history goes on without them.
    HistoryRecordUnread,
    /// Records of the `STEP_DATA` stream refer to instance numbers that no statement that reads states.
    HistoryReferenceMissing,
    /// The document profile pairs other than `subType`, and the presentation records of the stream, carry no decoded content in the IR.
    HistoryPresentationUnmapped,
    /// A parameter states an equation that the history does not translate, and keeps its value.
    HistoryParameterEquationUnmapped,
    /// A parameter states an equation beyond a name, or a name divided by a number, that the history reads as ordinary arithmetic, or states two texts of which the first is read.
    HistoryParameterEquationAssumed,
    /// A `DOUBLEPARAMETER` holds a unit code other than the ones of a length and a unitless real, and is read as a length.
    HistoryParameterUnitAssumed,
    /// Sheet-metal settings of the part that the rule does not state or maps only as a native option.
    HistorySheetMetalSettingsUnmapped,
    /// A component file of an assembly is not available beside the assembly.
    AssemblyMemberUnavailable,
    /// A component file of an assembly is available but does not decode.
    AssemblyMemberUndecoded,
    /// A component file of an assembly contains the assembly that places it.
    AssemblyMemberCycle,
    /// Nested assemblies or occurrences lie past an expansion limit.
    AssemblyExpansionTruncated,
    /// The design records of a component file are not merged into the assembly.
    AssemblyMemberDesignUnmerged,
    /// An inclusion has no readable placement.
    AssemblyPlacementUnreadable,
    /// An inclusion states an attribute that the occurrence does not carry.
    AssemblyInclusionUnmapped,
    /// An inclusion states the hidden state of a component below a subassembly.
    AssemblyNestedStateUnread,
    /// The assembly feature model holds entity families that are not read.
    AssemblyEntitiesUnread,
    /// An occurrence names a component configuration, or the assembly holds configurations and the active one is unknown, and the IR carries neither.
    AssemblyConfigurationUnmapped,
    /// A component file declares an ACIS save format outside the verified bands.
    AssemblyMemberDialectUnverified,
    /// The file beside the assembly is a different document than the one the inclusion references.
    AssemblyMemberDocumentMismatch,
    /// The reference to a component file differs between the inclusion, the `CONSTITUENTS` stream, and the file, or states an attribute that the decode does not map.
    AssemblyReferenceMismatch,
    /// An assembly record that the reader needs is missing or does not read, and the decode goes on without it,
    /// or the flexible flag of an inclusion disagrees with the flexible list of the active configuration.
    AssemblyRecordUnreadable,
    /// An inclusion lists members that state a GUID (attribute 5 or 6) which the occurrence does not carry.
    AssemblyMemberGuidUnmapped,
    /// The default units of the assembly are not the centimetre that the decoder reads lengths in, or are not stated.
    AssemblyUnitUnverified,
    /// The origin datums of the assembly are missing or are not the standard frame at the origin.
    AssemblyDatumsUnread,
    /// A component states a tighter document tolerance than the assembly, which states the largest of its components.
    AssemblyMemberToleranceUnmerged,
    /// An assembly constraint states a joint that the decode cannot place: an operand names no frame that the decode establishes, or the solved placements do not hold the value of the mate.
    AssemblyConstraintUnresolved,
    /// An assembly constraint states a field that differs from the value of its mate class, which its joint does not carry.
    AssemblyConstraintFieldUnmapped,
}
}

impl AlibreLossCode {
    /// The stable string identifier. This is the gating contract.
    const fn code(self) -> &'static str {
        match self {
            Self::ContainerNoncanonical => "container.noncanonical",
            Self::GeometryFramedWithoutCarriers => "geometry.framed-without-carriers",
            Self::GeometryProceduralSurfaceUntyped => "geometry.procedural-surface-untyped",
            Self::GeometryProceduralSurfaceFieldsUnprojected => {
                "geometry.procedural-surface-fields-unprojected"
            }
            Self::GeometryProceduralCurveUndecoded => "geometry.procedural-curve-undecoded",
            Self::GeometryProceduralCurveApproximated => "geometry.procedural-curve-approximated",
            Self::GeometryPcurveUndecoded => "geometry.pcurve-undecoded",
            Self::GeometryUseCurveIntervalInvalid => "geometry.use-curve-interval-invalid",
            Self::GeometryHelixAxisAssumed => "geometry.helix-axis-assumed",
            Self::GeometrySupportChartUnresolved => "geometry.support-chart-unresolved",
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

    /// The severity of this loss.
    const fn severity(self) -> Severity {
        match self {
            Self::GeometryFramedWithoutCarriers | Self::HeaderScaleUnverified => Severity::Blocking,
            Self::TopologyFacesNotEmitted => Severity::Error,
            Self::ContainerNoncanonical
            | Self::GeometryProceduralSurfaceUntyped
            | Self::GeometryProceduralSurfaceFieldsUnprojected
            | Self::GeometryProceduralCurveUndecoded
            | Self::GeometryProceduralCurveApproximated
            | Self::GeometryPcurveUndecoded
            | Self::GeometryUseCurveIntervalInvalid
            | Self::GeometryHelixAxisAssumed
            | Self::GeometrySupportChartUnresolved
            | Self::HeaderToleranceUnresolved
            | Self::VertexToleranceUnresolved
            | Self::EdgeToleranceUnresolved
            | Self::TopologyShellUnprojected
            | Self::TopologyFaceBoundaryUnstated
            | Self::SourceRecordNameUnresolved
            | Self::SourceRecordExtensionsUnprojected
            | Self::SourceDialectUnverified
            | Self::SourceStreamsUndecoded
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
            Self::GeometryProceduralCurveUndecoded | Self::GeometryProceduralCurveApproximated => {
                LossTaxonomy::ProceduralReduced
            }
            Self::GeometryHelixAxisAssumed => LossTaxonomy::DecodeDiagnostic,
            Self::TopologyFaceBoundaryUnstated | Self::TopologyFacesNotEmitted => {
                LossTaxonomy::TopologyNotTransferred
            }
            Self::ContainerNoncanonical | Self::SourceRecordNameUnresolved => {
                LossTaxonomy::NoncanonicalSourceSyntax
            }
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
    use super::AlibreLossCode;

    /// Value-level golden: the stable string form of every code, pinned.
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
                "geometry.procedural-curve-undecoded",
                "geometry.procedural-curve-approximated",
                "geometry.pcurve-undecoded",
                "geometry.use-curve-interval-invalid",
                "geometry.helix-axis-assumed",
                "geometry.support-chart-unresolved",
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

    /// Codes are unique and use the stable `family.detail` kebab shape.
    #[test]
    fn codes_are_unique_and_well_formed() {
        cadmpeg_test_support::losses::assert_codes_well_formed(
            AlibreLossCode::ALL.iter().map(|code| code.code()),
            u8::is_ascii_lowercase,
        );
    }

    /// The note builder fixes severity from the codec-specific code.
    #[test]
    fn note_takes_severity_from_the_code() {
        for code in AlibreLossCode::ALL {
            let note = code.note("x");
            assert_eq!(note.severity, code.severity());
            assert_eq!(note.message, "x");
        }
    }
}
