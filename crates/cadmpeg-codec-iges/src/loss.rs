// SPDX-License-Identifier: Apache-2.0
//! Stable loss vocabulary for IGES decoding and writing.
//!
//! Every fallback, approximation, and drop the codec reports carries a stable
//! machine-readable code from [`IgesLossCode`]. Codes are the gating surface:
//! harness oracles and downstream tooling key on them, never on the
//! human-readable message text, so a reworded message is not a contract change
//! and a new drop path without a code does not compile.
//!
//! [`IgesLossCode::note`] is the single construction path for a
//! [`LossNote`] in this crate: it fixes the shared loss category and the
//! severity from the code so the two cannot drift apart across sites, and it
//! leaves only the per-instance message to the caller. Local codes appear on
//! [`LossNote::code`] under the `iges` namespace.
//!
//! [`IgesLossCode::shared_taxonomy`] is an exhaustive match with no fall-through
//! arm. A default arm would silently assign a category to a code added later,
//! and the categories this codec spans (decode, entity, graph, presentation,
//! geometry, writer) have no honest common default.

use cadmpeg_ir::report::{
    loss::{LossKind, LossNote, LossTaxonomy},
    Severity,
};
cadmpeg_ir::loss_codes! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
    pub(crate) enum IgesLossCode {
    DirectoryMetadataUnreadable => "directory.metadata-unreadable",
    DirectoryMetadataNoncanonical => "directory.metadata-noncanonical",
    OccurrenceExpansionOutputTruncated => "occurrence.expansion-output-truncated",
    OccurrenceExpansionDepthTruncated => "occurrence.expansion-depth-truncated",
    OccurrenceExpansionCyclic => "occurrence.expansion-cyclic",
    OccurrenceRootInferenceBlocked => "occurrence.root-inference-blocked",
    OccurrencePlacementMalformed => "occurrence.placement-malformed",
    EntityRetainedUnprojected => "entity.retained-unprojected",
    EntityOutsideEnvelope => "entity.outside-envelope",
    EntityNotProjected => "entity.not-projected",
    GeometryNotProjected => "geometry.not-projected",
    ParameterLiteralUnusable => "parameter.literal-unusable",
    ParameterNumericSyntaxRecovered => "parameter.numeric-syntax-recovered",
    SplineClaimRecovered => "geometry.spline-claim-recovered",
    /// A Type 126 or Type 128 active range leaves its knot domain, and the end
    /// spans are extended to it.
    SplineDomainExtended => "geometry.spline-domain-extended",
    BoundaryPcurveOutsideSupportDomain => "topology.boundary-pcurve-outside-support-domain",
    BoundaryPcurveDisagrees => "topology.boundary-pcurve-disagrees",
    /// A Type 502 vertex lies apart from the end of an edge curve that names it.
    EdgeVertexDisagrees => "topology.edge-vertex-disagrees",
    /// The curves of a boundary lie apart by more than the minimum resolution.
    BoundaryCurvesApart => "topology.boundary-curves-apart",
    /// A Type 514 logical contradicts the traversal of the face loop.
    FaceSenseAssumed => "topology.face-sense-assumed",
    /// A closed shell states its Type 508 loops about the normals of its face uses.
    LoopOrientationAssumed => "topology.loop-orientation-assumed",
    /// A Type 108 or Type 144 boundary has no winding about its support normal and keeps its source traversal.
    BoundaryWindingUnresolved => "topology.boundary-winding-unresolved",
    TopologyFaceBoundaryUnstated => "topology.face-boundary-unstated",
    PointerUnresolved => "graph.pointer-unresolved",
    ParameterBoundaryAmbiguous => "parameter.boundary-ambiguous",
    ParameterCountOverdeclared => "parameter.count-overdeclared",
    AttributeTableCountUnstatable => "parameter.attribute-table-count-unstatable",
    ParameterDataQuarantined => "parameter.data-quarantined",
    CardFramingRecovered => "card.framing-recovered",
    DisplayDataNotProjected => "presentation.display-data-not-projected",
    FreeGeometryBlankStatusNotStated => "presentation.free-geometry-blank-status-not-stated",
    DrawingPropertyAmbiguous => "presentation.drawing-property-ambiguous",
    LevelFunctionNotProjected => "presentation.level-function-not-projected",
    DrawingRecordNotProjected => "presentation.drawing-record-not-projected",
    /// Annotations that a drawing lists have no presentation on its sheet.
    DrawingAnnotationsNotProjected => "presentation.drawing-annotations-not-projected",
    DrawingUnitsUnresolved => "presentation.drawing-units-unresolved",
    DrawingSizeUnusable => "presentation.drawing-size-unusable",
    /// A clipping plane of a view does not read, so the view does not state it.
    ViewClippingNotProjected => "presentation.view-clipping-not-projected",
    ViewScaleUnitAssumed => "presentation.view-scale-unit-assumed",
    DrawingValueUnusable => "presentation.drawing-value-unusable",
    /// A body owner has conflicting valid Type 406 Form 15 names.
    BodyNameAmbiguous => "presentation.body-name-ambiguous",
    /// A subfigure instance has conflicting valid Type 406 Form 15 names.
    OccurrenceNameAmbiguous => "occurrence.name-ambiguous",
    LineWeightScaleUnavailable => "presentation.line-weight-scale-unavailable",
    /// A General Note string in a symbol, drafting, or Kanji font states no text.
    NoteTextNotStated => "annotation.note-text-not-stated",
    /// A General Note string does not state the unnamed Type 310 font that its Type 310 font modifies.
    NoteFontNotStated => "annotation.note-font-not-stated",
    /// The transformation of a General Note gives no finite text plane, or does not keep the drawing plane of its sheet, so its strings state no placement.
    NotePlacementNotStated => "annotation.note-placement-not-stated",
    /// A General Note length or start point is not positive or not finite in millimetres.
    NoteValueUnusable => "annotation.note-value-unusable",
    /// A General Note string omits its box width, and its font does not give the character widths.
    NoteWidthNotStated => "annotation.note-width-not-stated",
    /// A General Note property does not read.
    NotePropertyNotStated => "annotation.note-property-not-stated",
    /// A General Note or a leader is part of an entity that is not decoded.
    NoteOwnerNotStated => "annotation.note-owner-not-stated",
    NoteTextAssumed => "annotation.note-text-assumed",
    /// An annotation is not stated: the entity budget cannot hold it.
    NoteNotStated => "annotation.note-not-stated",
    /// The value of a dimension is read from the number of its note, and its lines do not confirm it.
    DimensionValueAssumed => "annotation.dimension-value-assumed",
    /// The note of a dimension states digits that are not one decimal number in one unit.
    DimensionValueNotStated => "annotation.dimension-value-not-stated",
    /// A units, tolerance, or display property of a dimension does not read.
    DimensionPropertyNotStated => "annotation.dimension-property-not-stated",
    /// The leader, lines, or measured geometry of an annotation are not finite or not in the model.
    AnnotationGeometryNotStated => "annotation.annotation-geometry-not-stated",
    /// An unusable Type 118 developability assertion did not change its rails.
    RuledDevelopabilityRecovered => "geometry.ruled-developability-recovered",
    RuledDevelopabilityNotTransferred => "geometry.ruled-developability-not-transferred",
    /// A Type 140 offset indicator is not the unit normal of its support, so the
    /// side of the offset is assumed.
    OffsetSideAssumed => "geometry.offset-side-assumed",
    /// Type 112 or Type 114 header semantics were not transferred to neutral geometry.
    SplineHeaderNotTransferred => "geometry.spline-header-not-transferred",
    CompositeCarrierDegraded => "curve.composite-carrier-degraded",
    /// The children of a Type 102 curve join only when some of them run backward.
    CompositeChildSenseAssumed => "curve.composite-child-sense-assumed",
    GlobalMetadataFieldUnusable => "global.metadata-field-unusable",
    GlobalSemanticContextSubstituted => "global.semantic-context-substituted",
    GlobalSemanticContextInvalid => "global.semantic-context-invalid",
    /// `SolidWorks` states Global field 19 in metres, not in the model unit.
    GlobalResolutionUnitAssumed => "global.resolution-unit-assumed",
    GlobalNumericSyntaxRecovered => "global.numeric-syntax-recovered",
    GlobalLengthUnitUnresolved => "global.length-unit-unresolved",
    GlobalNoncanonicalFraming => "global.noncanonical-framing",
    SourceDialectUnverified => "source.dialect-unverified",
    SourceVersionFlagInvalid => "source.version-flag-invalid",
    ProceduralReduced => "geometry.procedural-reduced",
    EdgePcurveAgreementSampled => "geometry.edge-pcurve-agreement-sampled",
    EdgePcurveSampledToBspline => "geometry.edge-pcurve-sampled-to-bspline",
    WriterMinimumResolutionAdjusted => "writer.minimum-resolution-adjusted",
    WriterGlobalFieldNotRestated => "writer.global-field-not-restated",
    WriterSupportEdgeNotRepresented => "writer.support-edge-not-represented",
    WriterFreeGeometryOmitted => "writer.free-geometry-omitted",
    WriterDuplicateCarrierOmitted => "writer.duplicate-carrier-omitted",
    WriterSupportGeometryNotRepresented => "writer.support-geometry-not-represented",
    WriterAssemblyNameNotRepresented => "writer.assembly-name-not-represented",
    WriterProductMetadataNotRepresented => "writer.product-metadata-not-represented",
    WriterOccurrenceFlattened => "writer.occurrence-flattened",
    WriterOccurrenceOmitted => "writer.occurrence-omitted",
    WriterSuppressedOccurrenceOmitted => "writer.suppressed-occurrence-omitted",
    /// A body name cannot be encoded as a Type 406 Form 15 name.
    WriterBodyNameNotRepresented => "writer.body-name-not-represented",
    WriterBodyColorNotRepresented => "writer.body-color-not-represented",
    WriterBodyOpacityNotRepresented => "writer.body-opacity-not-represented",
    WriterBodyVisibilityNotRepresented => "writer.body-visibility-not-represented",
    WriterFaceOpacityNotRepresented => "writer.face-opacity-not-represented",
    WriterAppearanceNotRepresented => "writer.appearance-not-represented",
    WriterFaceOmitted => "writer.face-omitted",
    WriterBodyOmitted => "writer.body-omitted",
    WriterOpenShellUnjoined => "writer.open-shell-unjoined",
    WriterSolidUnjoined => "writer.solid-unjoined",
    WriterSolidOpen => "writer.solid-open",
    WriterCoedgeCurveOmitted => "writer.coedge-curve-omitted",
    WriterShellSplit => "writer.shell-split",
    WriterWireBodyUnjoined => "writer.wire-body-unjoined",
    WriterFaceLoopsUnchained => "writer.face-loops-unchained",
    WriterEdgeRangeAssumed => "writer.edge-range-assumed",
    WriterTorusBandAssumed => "writer.torus-band-assumed",
    WriterPcurveOmitted => "writer.pcurve-omitted",
    WriterPcurveDirectionAssumed => "writer.pcurve-direction-assumed",
    WriterUnownedTopologyOmitted => "writer.unowned-topology-omitted",
    WriterPcurveMetadataNotRepresented => "writer.pcurve-metadata-not-represented",
    /// A face whose outer and inner loops have no Type 142 form was written
    /// as a Type 143 with its loops unclassified.
    WriterLoopClassificationOmitted => "writer.loop-classification-omitted",
    /// A trimmed surface cannot state the vertex uses of its face.
    WriterVertexLoopOmitted => "writer.vertex-loop-omitted",
    /// A Type 144 uses an assumed outer loop where Type 143 is undefined.
    WriterLoopClassificationAssumed => "writer.loop-classification-assumed",
    WriterSplineClaimSampled => "writer.spline-claim-sampled",
    WriterSplineClaimAssumed => "writer.spline-claim-assumed",
    VertexToleranceWidened => "geometry.vertex-tolerance-widened",
    ProjectionInvalid => "projection.invalid",
    /// A Type 510 face has conflicting valid Type 406 Form 15 names.
    FaceNameAmbiguous => "presentation.face-name-ambiguous",
    /// A face name is not written: its Type 143 or 144 states the sheet body
    /// name, or a Type 406 Form 15 cannot encode it.
    WriterFaceNameNotRepresented => "writer.face-name-not-represented",
    CsgSolidUnsynthesized => "csg.solid-unsynthesized",
    WriterAnnotationOmitted => "writer.annotation-omitted",
    WriterAnnotationFieldNotRepresented => "writer.annotation-field-not-represented",
    WriterDimensionOmitted => "writer.dimension-omitted",
    WriterAnnotationTextNotRepresented => "writer.annotation-text-not-represented",
    WriterPmiMeaningNotRepresented => "writer.pmi-meaning-not-represented",
    }
}

impl IgesLossCode {
    #[must_use]
    const fn severity(self) -> Severity {
        match self {
            Self::GlobalLengthUnitUnresolved => Severity::Blocking,
            Self::ProceduralReduced | Self::VertexToleranceWidened => Severity::Info,
            Self::EdgePcurveAgreementSampled | Self::EdgePcurveSampledToBspline => {
                Severity::Warning
            }
            Self::OccurrenceExpansionOutputTruncated
            | Self::OccurrenceExpansionDepthTruncated
            | Self::OccurrenceExpansionCyclic
            | Self::OccurrenceRootInferenceBlocked
            | Self::OccurrencePlacementMalformed
            | Self::EntityRetainedUnprojected
            | Self::EntityOutsideEnvelope
            | Self::EntityNotProjected
            | Self::GeometryNotProjected
            | Self::CsgSolidUnsynthesized
            | Self::ParameterLiteralUnusable
            | Self::ParameterNumericSyntaxRecovered
            | Self::SplineClaimRecovered
            | Self::SplineDomainExtended
            | Self::BoundaryPcurveOutsideSupportDomain
            | Self::BoundaryPcurveDisagrees
            | Self::EdgeVertexDisagrees
            | Self::BoundaryCurvesApart
            | Self::FaceSenseAssumed
            | Self::CompositeChildSenseAssumed
            | Self::LoopOrientationAssumed
            | Self::BoundaryWindingUnresolved
            | Self::TopologyFaceBoundaryUnstated
            | Self::PointerUnresolved
            | Self::ParameterBoundaryAmbiguous
            | Self::ParameterCountOverdeclared
            | Self::AttributeTableCountUnstatable
            | Self::ParameterDataQuarantined
            | Self::CardFramingRecovered
            | Self::DisplayDataNotProjected
            | Self::FreeGeometryBlankStatusNotStated
            | Self::DrawingPropertyAmbiguous
            | Self::LevelFunctionNotProjected
            | Self::DrawingRecordNotProjected
            | Self::DrawingAnnotationsNotProjected
            | Self::DrawingUnitsUnresolved
            | Self::DrawingSizeUnusable
            | Self::ViewClippingNotProjected
            | Self::ViewScaleUnitAssumed
            | Self::DrawingValueUnusable
            | Self::BodyNameAmbiguous
            | Self::OccurrenceNameAmbiguous
            | Self::LineWeightScaleUnavailable
            | Self::NoteTextNotStated
            | Self::NoteFontNotStated
            | Self::NotePlacementNotStated
            | Self::NoteValueUnusable
            | Self::NoteWidthNotStated
            | Self::NotePropertyNotStated
            | Self::NoteOwnerNotStated
            | Self::NoteTextAssumed
            | Self::NoteNotStated
            | Self::DimensionValueAssumed
            | Self::DimensionValueNotStated
            | Self::DimensionPropertyNotStated
            | Self::AnnotationGeometryNotStated
            | Self::RuledDevelopabilityRecovered
            | Self::RuledDevelopabilityNotTransferred
            | Self::OffsetSideAssumed
            | Self::SplineHeaderNotTransferred
            | Self::CompositeCarrierDegraded
            | Self::GlobalMetadataFieldUnusable
            | Self::GlobalSemanticContextSubstituted
            | Self::GlobalSemanticContextInvalid
            | Self::GlobalResolutionUnitAssumed
            | Self::GlobalNumericSyntaxRecovered
            | Self::DirectoryMetadataUnreadable
            | Self::DirectoryMetadataNoncanonical
            | Self::GlobalNoncanonicalFraming
            | Self::SourceDialectUnverified
            | Self::SourceVersionFlagInvalid
            | Self::WriterMinimumResolutionAdjusted
            | Self::WriterGlobalFieldNotRestated
            | Self::WriterSupportGeometryNotRepresented
            | Self::WriterSupportEdgeNotRepresented
            | Self::WriterFreeGeometryOmitted
            | Self::WriterDuplicateCarrierOmitted
            | Self::WriterAssemblyNameNotRepresented
            | Self::WriterProductMetadataNotRepresented
            | Self::WriterOccurrenceFlattened
            | Self::WriterSuppressedOccurrenceOmitted
            | Self::WriterBodyNameNotRepresented
            | Self::WriterBodyColorNotRepresented
            | Self::WriterBodyOpacityNotRepresented
            | Self::WriterBodyVisibilityNotRepresented
            | Self::WriterFaceOpacityNotRepresented
            | Self::WriterAppearanceNotRepresented
            | Self::WriterEdgeRangeAssumed
            | Self::WriterTorusBandAssumed
            | Self::WriterPcurveOmitted
            | Self::WriterPcurveDirectionAssumed
            | Self::WriterPcurveMetadataNotRepresented
            | Self::WriterUnownedTopologyOmitted
            | Self::WriterVertexLoopOmitted
            | Self::WriterLoopClassificationAssumed
            | Self::WriterLoopClassificationOmitted
            | Self::WriterSplineClaimSampled
            | Self::WriterSplineClaimAssumed
            | Self::WriterOpenShellUnjoined
            | Self::WriterSolidUnjoined
            | Self::WriterSolidOpen
            | Self::WriterCoedgeCurveOmitted
            | Self::WriterShellSplit
            | Self::WriterWireBodyUnjoined
            | Self::WriterFaceLoopsUnchained
            | Self::ProjectionInvalid
            | Self::FaceNameAmbiguous
            | Self::WriterFaceNameNotRepresented => Severity::Warning,
            Self::WriterAnnotationOmitted => Severity::Warning,
            Self::WriterAnnotationFieldNotRepresented => Severity::Warning,
            Self::WriterDimensionOmitted => Severity::Warning,
            Self::WriterAnnotationTextNotRepresented => Severity::Warning,
            Self::WriterPmiMeaningNotRepresented => Severity::Warning,
            Self::WriterFaceOmitted | Self::WriterBodyOmitted | Self::WriterOccurrenceOmitted => {
                Severity::Error
            }
        }
    }

    const fn shared_taxonomy(self) -> LossTaxonomy {
        match self {
            Self::WriterAnnotationOmitted
            | Self::WriterAnnotationFieldNotRepresented
            | Self::WriterDimensionOmitted
            | Self::WriterAnnotationTextNotRepresented
            | Self::WriterPmiMeaningNotRepresented => LossTaxonomy::MetadataNotTransferred,
            Self::WriterSupportEdgeNotRepresented
            | Self::WriterFaceOmitted
            | Self::WriterBodyOmitted
            | Self::WriterOpenShellUnjoined
            | Self::WriterSolidUnjoined
            | Self::WriterSolidOpen
            | Self::WriterCoedgeCurveOmitted
            | Self::WriterShellSplit
            | Self::WriterWireBodyUnjoined
            | Self::WriterFaceLoopsUnchained
            | Self::WriterVertexLoopOmitted
            | Self::WriterLoopClassificationOmitted
            | Self::WriterUnownedTopologyOmitted => LossTaxonomy::TopologyNotTransferred,
            Self::WriterEdgeRangeAssumed
            | Self::WriterTorusBandAssumed
            | Self::WriterLoopClassificationAssumed
            | Self::WriterPcurveDirectionAssumed
            | Self::WriterSplineClaimAssumed => LossTaxonomy::TopologyGaugeSubstituted,
            Self::VertexToleranceWidened
            | Self::OccurrenceExpansionOutputTruncated
            | Self::OccurrenceExpansionDepthTruncated
            | Self::OccurrenceExpansionCyclic
            | Self::OccurrenceRootInferenceBlocked
            | Self::OccurrencePlacementMalformed
            | Self::ProjectionInvalid => LossTaxonomy::DecodeDiagnostic,
            Self::FaceNameAmbiguous | Self::WriterFaceNameNotRepresented => {
                LossTaxonomy::MetadataNotTransferred
            }
            Self::EntityRetainedUnprojected
            | Self::EntityOutsideEnvelope
            | Self::EntityNotProjected => LossTaxonomy::RecordNotTyped,
            Self::BoundaryPcurveOutsideSupportDomain
            | Self::BoundaryPcurveDisagrees
            | Self::BoundaryCurvesApart
            | Self::EdgeVertexDisagrees => LossTaxonomy::SourceTopologyInvalid,
            Self::BoundaryWindingUnresolved => LossTaxonomy::TopologyGaugeSubstituted,
            Self::TopologyFaceBoundaryUnstated => LossTaxonomy::TopologyNotTransferred,
            Self::PointerUnresolved => LossTaxonomy::ReferenceGraphNotClosed,
            Self::ParameterBoundaryAmbiguous => LossTaxonomy::DecodeDiagnostic,
            Self::DisplayDataNotProjected | Self::LineWeightScaleUnavailable => {
                LossTaxonomy::MaterialNotTransferred
            }
            Self::DrawingRecordNotProjected
            | Self::DrawingAnnotationsNotProjected
            | Self::ViewClippingNotProjected => LossTaxonomy::ObjectRecordsUntransferred,
            Self::ViewScaleUnitAssumed => LossTaxonomy::DecodeDiagnostic,
            Self::DrawingValueUnusable => LossTaxonomy::MetadataNotTransferred,
            Self::NoteNotStated => LossTaxonomy::ObjectRecordsUntransferred,
            Self::NoteTextAssumed | Self::DimensionValueAssumed => LossTaxonomy::DecodeDiagnostic,
            Self::DrawingPropertyAmbiguous
            | Self::LevelFunctionNotProjected
            | Self::DrawingUnitsUnresolved
            | Self::DrawingSizeUnusable
            | Self::BodyNameAmbiguous
            | Self::OccurrenceNameAmbiguous
            | Self::FreeGeometryBlankStatusNotStated
            | Self::NoteTextNotStated
            | Self::NoteFontNotStated
            | Self::NotePlacementNotStated
            | Self::NoteValueUnusable
            | Self::NoteWidthNotStated
            | Self::NotePropertyNotStated
            | Self::NoteOwnerNotStated
            | Self::DimensionValueNotStated
            | Self::DimensionPropertyNotStated
            | Self::AnnotationGeometryNotStated
            | Self::RuledDevelopabilityNotTransferred
            | Self::SplineHeaderNotTransferred
            | Self::GlobalMetadataFieldUnusable => LossTaxonomy::MetadataNotTransferred,
            Self::CompositeCarrierDegraded
            | Self::GlobalLengthUnitUnresolved
            | Self::GeometryNotProjected
            | Self::CsgSolidUnsynthesized
            | Self::WriterSupportGeometryNotRepresented
            | Self::WriterFreeGeometryOmitted
            | Self::WriterDuplicateCarrierOmitted
            | Self::WriterPcurveOmitted => LossTaxonomy::GeometryNotTransferred,
            Self::SplineClaimRecovered
            | Self::SplineDomainExtended
            | Self::LoopOrientationAssumed
            | Self::FaceSenseAssumed
            | Self::CompositeChildSenseAssumed
            | Self::RuledDevelopabilityRecovered
            | Self::OffsetSideAssumed
            | Self::GlobalSemanticContextSubstituted
            | Self::GlobalSemanticContextInvalid
            | Self::GlobalResolutionUnitAssumed
            | Self::GlobalNumericSyntaxRecovered
            | Self::DirectoryMetadataUnreadable
            | Self::DirectoryMetadataNoncanonical
            | Self::GlobalNoncanonicalFraming
            | Self::ParameterCountOverdeclared
            | Self::AttributeTableCountUnstatable
            | Self::ParameterDataQuarantined
            | Self::ParameterLiteralUnusable
            | Self::ParameterNumericSyntaxRecovered
            | Self::CardFramingRecovered => LossTaxonomy::NoncanonicalSourceSyntax,
            Self::SourceDialectUnverified | Self::SourceVersionFlagInvalid => {
                LossTaxonomy::SourceDialectUnverified
            }
            Self::ProceduralReduced => LossTaxonomy::ProceduralReduced,
            Self::EdgePcurveAgreementSampled
            | Self::EdgePcurveSampledToBspline
            | Self::WriterSplineClaimSampled => LossTaxonomy::GeometryAgreementSampled,
            Self::WriterOccurrenceOmitted => LossTaxonomy::GeometryNotTransferred,
            Self::WriterMinimumResolutionAdjusted
            | Self::WriterAssemblyNameNotRepresented
            | Self::WriterProductMetadataNotRepresented
            | Self::WriterOccurrenceFlattened
            | Self::WriterSuppressedOccurrenceOmitted
            | Self::WriterGlobalFieldNotRestated
            | Self::WriterBodyNameNotRepresented
            | Self::WriterPcurveMetadataNotRepresented => LossTaxonomy::MetadataNotTransferred,
            Self::WriterBodyColorNotRepresented
            | Self::WriterBodyOpacityNotRepresented
            | Self::WriterFaceOpacityNotRepresented
            | Self::WriterAppearanceNotRepresented => LossTaxonomy::MaterialNotTransferred,
            Self::WriterBodyVisibilityNotRepresented => LossTaxonomy::MetadataNotTransferred,
        }
    }

    /// The strict floor `iges.md` (Decode admission) states: each code that
    /// records a structural defect of the file pins Warning.
    const fn strict_floor(self) -> Option<Severity> {
        match self {
            Self::PointerUnresolved
            | Self::SplineDomainExtended
            | Self::EdgeVertexDisagrees
            | Self::BoundaryCurvesApart
            | Self::FaceSenseAssumed
            | Self::CompositeChildSenseAssumed
            | Self::LoopOrientationAssumed
            | Self::DirectoryMetadataNoncanonical
            | Self::GlobalSemanticContextInvalid
            | Self::SourceVersionFlagInvalid
            | Self::GlobalNumericSyntaxRecovered
            | Self::GlobalLengthUnitUnresolved
            | Self::GlobalNoncanonicalFraming
            | Self::ParameterLiteralUnusable
            | Self::ParameterNumericSyntaxRecovered
            | Self::ParameterCountOverdeclared
            | Self::CardFramingRecovered => Some(Severity::Warning),
            _ => None,
        }
    }

    #[must_use]
    pub(crate) fn kind(self) -> LossKind {
        cadmpeg_ir::report::loss::NamespacedLossKind::new(
            cadmpeg_ir::loss_namespace!("iges"),
            self.code(),
            self.shared_taxonomy(),
        )
        .with_strict_floor(self.strict_floor())
        .into()
    }

    #[must_use]
    pub(crate) fn note(self, message: impl Into<String>) -> LossNote {
        LossNote::new(self.kind(), message).with_severity(self.severity())
    }
}

#[cfg(test)]
mod tests {
    use super::{IgesLossCode, Severity};

    #[test]
    fn code_strings_are_pinned() {
        let codes: Vec<&str> = IgesLossCode::ALL.iter().map(|c| c.code()).collect();
        assert_eq!(
            codes,
            [
                "directory.metadata-unreadable",
                "directory.metadata-noncanonical",
                "occurrence.expansion-output-truncated",
                "occurrence.expansion-depth-truncated",
                "occurrence.expansion-cyclic",
                "occurrence.root-inference-blocked",
                "occurrence.placement-malformed",
                "entity.retained-unprojected",
                "entity.outside-envelope",
                "entity.not-projected",
                "geometry.not-projected",
                "parameter.literal-unusable",
                "parameter.numeric-syntax-recovered",
                "geometry.spline-claim-recovered",
                "geometry.spline-domain-extended",
                "topology.boundary-pcurve-outside-support-domain",
                "topology.boundary-pcurve-disagrees",
                "topology.edge-vertex-disagrees",
                "topology.boundary-curves-apart",
                "topology.face-sense-assumed",
                "topology.loop-orientation-assumed",
                "topology.boundary-winding-unresolved",
                "topology.face-boundary-unstated",
                "graph.pointer-unresolved",
                "parameter.boundary-ambiguous",
                "parameter.count-overdeclared",
                "parameter.attribute-table-count-unstatable",
                "parameter.data-quarantined",
                "card.framing-recovered",
                "presentation.display-data-not-projected",
                "presentation.free-geometry-blank-status-not-stated",
                "presentation.drawing-property-ambiguous",
                "presentation.level-function-not-projected",
                "presentation.drawing-record-not-projected",
                "presentation.drawing-annotations-not-projected",
                "presentation.drawing-units-unresolved",
                "presentation.drawing-size-unusable",
                "presentation.view-clipping-not-projected",
                "presentation.view-scale-unit-assumed",
                "presentation.drawing-value-unusable",
                "presentation.body-name-ambiguous",
                "occurrence.name-ambiguous",
                "presentation.line-weight-scale-unavailable",
                "annotation.note-text-not-stated",
                "annotation.note-font-not-stated",
                "annotation.note-placement-not-stated",
                "annotation.note-value-unusable",
                "annotation.note-width-not-stated",
                "annotation.note-property-not-stated",
                "annotation.note-owner-not-stated",
                "annotation.note-text-assumed",
                "annotation.note-not-stated",
                "annotation.dimension-value-assumed",
                "annotation.dimension-value-not-stated",
                "annotation.dimension-property-not-stated",
                "annotation.annotation-geometry-not-stated",
                "geometry.ruled-developability-recovered",
                "geometry.ruled-developability-not-transferred",
                "geometry.offset-side-assumed",
                "geometry.spline-header-not-transferred",
                "curve.composite-carrier-degraded",
                "curve.composite-child-sense-assumed",
                "global.metadata-field-unusable",
                "global.semantic-context-substituted",
                "global.semantic-context-invalid",
                "global.resolution-unit-assumed",
                "global.numeric-syntax-recovered",
                "global.length-unit-unresolved",
                "global.noncanonical-framing",
                "source.dialect-unverified",
                "source.version-flag-invalid",
                "geometry.procedural-reduced",
                "geometry.edge-pcurve-agreement-sampled",
                "geometry.edge-pcurve-sampled-to-bspline",
                "writer.minimum-resolution-adjusted",
                "writer.global-field-not-restated",
                "writer.support-edge-not-represented",
                "writer.free-geometry-omitted",
                "writer.duplicate-carrier-omitted",
                "writer.support-geometry-not-represented",
                "writer.assembly-name-not-represented",
                "writer.product-metadata-not-represented",
                "writer.occurrence-flattened",
                "writer.occurrence-omitted",
                "writer.suppressed-occurrence-omitted",
                "writer.body-name-not-represented",
                "writer.body-color-not-represented",
                "writer.body-opacity-not-represented",
                "writer.body-visibility-not-represented",
                "writer.face-opacity-not-represented",
                "writer.appearance-not-represented",
                "writer.face-omitted",
                "writer.body-omitted",
                "writer.open-shell-unjoined",
                "writer.solid-unjoined",
                "writer.solid-open",
                "writer.coedge-curve-omitted",
                "writer.shell-split",
                "writer.wire-body-unjoined",
                "writer.face-loops-unchained",
                "writer.edge-range-assumed",
                "writer.torus-band-assumed",
                "writer.pcurve-omitted",
                "writer.pcurve-direction-assumed",
                "writer.unowned-topology-omitted",
                "writer.pcurve-metadata-not-represented",
                "writer.loop-classification-omitted",
                "writer.vertex-loop-omitted",
                "writer.loop-classification-assumed",
                "writer.spline-claim-sampled",
                "writer.spline-claim-assumed",
                "geometry.vertex-tolerance-widened",
                "projection.invalid",
                "presentation.face-name-ambiguous",
                "writer.face-name-not-represented",
                "csg.solid-unsynthesized",
                "writer.annotation-omitted",
                "writer.annotation-field-not-represented",
                "writer.dimension-omitted",
                "writer.annotation-text-not-represented",
                "writer.pmi-meaning-not-represented",
            ]
        );
    }

    #[test]
    fn codes_are_unique_and_well_formed() {
        cadmpeg_test_support::losses::assert_codes_well_formed(
            IgesLossCode::ALL.iter().map(|code| code.code()),
            u8::is_ascii_lowercase,
        );
    }

    /// The codes that record a recovery from input that breaks the format
    /// pin Warning, and no other code pins a floor (`iges.md`, Decode
    /// admission).
    #[test]
    fn only_the_recovery_codes_pin_a_strict_floor() {
        let floored = IgesLossCode::ALL
            .iter()
            .filter(|code| code.note("").code.strict_floor().is_some())
            .map(|code| code.code())
            .collect::<Vec<_>>();
        assert_eq!(
            floored,
            [
                "directory.metadata-noncanonical",
                "parameter.literal-unusable",
                "parameter.numeric-syntax-recovered",
                "geometry.spline-domain-extended",
                "topology.edge-vertex-disagrees",
                "topology.boundary-curves-apart",
                "topology.face-sense-assumed",
                "topology.loop-orientation-assumed",
                "graph.pointer-unresolved",
                "parameter.count-overdeclared",
                "card.framing-recovered",
                "curve.composite-child-sense-assumed",
                "global.semantic-context-invalid",
                "global.numeric-syntax-recovered",
                "global.length-unit-unresolved",
                "global.noncanonical-framing",
                "source.version-flag-invalid",
            ]
        );
        for code in IgesLossCode::ALL {
            if let Some(floor) = code.note("").code.strict_floor() {
                assert_eq!(floor, Severity::Warning, "{}", code.code());
            }
        }
    }
}
