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
    /// A stable identifier for one IGES transfer loss.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
    pub(crate) enum IgesLossCode {
    /// A Directory presentation or naming field remains source-only.
    DirectoryMetadataUnreadable => "directory.metadata-unreadable",
    /// A readable display field violates a source rule without changing geometry.
    DirectoryMetadataNoncanonical => "directory.metadata-noncanonical",
    /// Product-occurrence expansion stopped at the configured output limit.
    OccurrenceExpansionOutputTruncated => "occurrence.expansion-output-truncated",
    /// Product-occurrence expansion stopped at the configured nesting-depth limit.
    OccurrenceExpansionDepthTruncated => "occurrence.expansion-depth-truncated",
    /// Product-occurrence root inference was suppressed by a malformed member list.
    OccurrenceRootInferenceBlocked => "occurrence.root-inference-blocked",
    /// Product-occurrence expansion omitted an instance or member with malformed placement data.
    OccurrencePlacementMalformed => "occurrence.placement-malformed",
    /// An envelope-admitted entity was retained without a neutral projection.
    EntityRetainedUnprojected => "entity.retained-unprojected",
    /// An entity type/form is outside the Fixed ASCII mechanical/document envelope.
    EntityOutsideEnvelope => "entity.outside-envelope",
    /// An entity was not projected; the instance message names the reason.
    EntityNotProjected => "entity.not-projected",
    /// A recognized geometric entity could not retain its required geometry.
    GeometryNotProjected => "geometry.not-projected",
    /// A framed Parameter Data literal is retained without an interpreted value.
    ParameterLiteralUnusable => "parameter.literal-unusable",
    /// Redundant spline claims disagreed with the serialized carrier mathematics.
    SplineClaimRecovered => "geometry.spline-claim-recovered",
    /// A boundary pcurve leaves the finite parameter domain of its support surface.
    BoundaryPcurveOutsideSupportDomain => "topology.boundary-pcurve-outside-support-domain",
    /// An alternate boundary pcurve does not compose its model-space curve.
    BoundaryPcurveDisagrees => "topology.boundary-pcurve-disagrees",
    /// A Type 108 or Type 144 boundary has no winding about its support normal and keeps its source traversal.
    BoundaryWindingUnresolved => "topology.boundary-winding-unresolved",
    /// A face its source holds with no boundary on a plane, cylinder, or cone,
    /// whose domain is unbounded, is stated partial with no loop.
    TopologyFaceBoundaryUnstated => "topology.face-boundary-unstated",
    /// A Directory Entry pointer did not resolve to the expected target.
    PointerUnresolved => "graph.pointer-unresolved",
    /// Parameter Data has more than one structural trailing pointer-group boundary.
    ParameterBoundaryAmbiguous => "parameter.boundary-ambiguous",
    /// A counted list declares more items than its Parameter Data record holds.
    ParameterCountOverdeclared => "parameter.count-overdeclared",
    /// A Type 422 attribute table states a count no row grid can be read from.
    AttributeTableCountUnstatable => "parameter.attribute-table-count-unstatable",
    /// One entity's Parameter Data kept its raw cards because its tokens were not recovered.
    ParameterDataQuarantined => "parameter.data-quarantined",
    /// Card framing came from the card census because the file's own declaration did not.
    CardFramingRecovered => "card.framing-recovered",
    /// Directory display, font, or color data was not projected.
    DisplayDataNotProjected => "presentation.display-data-not-projected",
    /// A blanked carrier that no topology uses states no color, so no
    /// appearance binding states its blank status.
    FreeGeometryBlankStatusNotStated => "presentation.free-geometry-blank-status-not-stated",
    /// A drawing has conflicting valid properties of the same form.
    DrawingPropertyAmbiguous => "presentation.drawing-property-ambiguous",
    /// A Level Function property does not describe a layer of a level it names.
    LevelFunctionNotProjected => "presentation.level-function-not-projected",
    /// A view or drawing has no neutral drawing record, or a drawing places
    /// a view that has none.
    DrawingRecordNotProjected => "presentation.drawing-record-not-projected",
    /// The drawing-space annotations a drawing lists stay native records.
    DrawingAnnotationsNotProjected => "presentation.drawing-annotations-not-projected",
    /// A drawing's unit does not resolve, so its placements and size are not
    /// stated.
    DrawingUnitsUnresolved => "presentation.drawing-units-unresolved",
    /// A drawing-size property is not positive, so the sheet states no size.
    DrawingSizeUnusable => "presentation.drawing-size-unusable",
    /// A view's clipping planes stay native records.
    ViewClippingNotProjected => "presentation.view-clipping-not-projected",
    /// No stated drawing places a view, so its scale is read with the model
    /// unit as its drawing unit.
    ViewScaleUnitAssumed => "presentation.view-scale-unit-assumed",
    /// A drawing length or a view scale is not finite or not positive in
    /// millimetres.
    DrawingValueUnusable => "presentation.drawing-value-unusable",
    /// A body owner has conflicting valid Type 406 Form 15 names.
    BodyNameAmbiguous => "presentation.body-name-ambiguous",
    /// The Global line-weight scale is unavailable, so no entity has a width.
    LineWeightScaleUnavailable => "presentation.line-weight-scale-unavailable",
    /// A General Note form relates its strings in a way no note presentation states.
    NoteStringRelationNotStated => "annotation.note-string-relation-not-stated",
    /// A General Note string in a symbol, drafting, or Kanji font states no text.
    NoteTextNotStated => "annotation.note-text-not-stated",
    /// A General Note string does not state the modification that its Type 310 font makes.
    NoteFontNotStated => "annotation.note-font-not-stated",
    /// A General Note string has a slant that no note presentation states.
    NoteSlantNotStated => "annotation.note-slant-not-stated",
    /// A General Note string is mirrored, which no note presentation states.
    NoteMirrorNotStated => "annotation.note-mirror-not-stated",
    /// A General Note string is vertical text, which no note presentation states.
    NoteVerticalTextNotStated => "annotation.note-vertical-text-not-stated",
    /// The transformation of a General Note reflects or gives no finite text plane, so its strings state no placement.
    NotePlacementNotStated => "annotation.note-placement-not-stated",
    /// A General Note height or start point is not positive or not finite in millimetres.
    NoteValueUnusable => "annotation.note-value-unusable",
    /// A General Note string in a font that does not give the character widths states no box width.
    NoteWidthNotStated => "annotation.note-width-not-stated",
    /// A General Note property that no note presentation states.
    NotePropertyNotStated => "annotation.note-property-not-stated",
    /// A General Note is part of an entity that is not decoded.
    NoteOwnerNotStated => "annotation.note-owner-not-stated",
    /// A General Note string is read as ASCII text in place of the characters of its font.
    NoteTextAssumed => "annotation.note-text-assumed",
    /// A General Note string is not stated: the entity budget cannot hold it.
    NoteNotStated => "annotation.note-not-stated",
    /// An unusable Type 118 developability assertion did not change its rails.
    RuledDevelopabilityRecovered => "geometry.ruled-developability-recovered",
    /// A Type 118 developability flag was not transferred to neutral geometry.
    RuledDevelopabilityNotTransferred => "geometry.ruled-developability-not-transferred",
    /// A Type 140 offset indicator is not the unit normal of its support, so the
    /// side of the offset is assumed.
    OffsetSideAssumed => "geometry.offset-side-assumed",
    /// Type 112 or Type 114 header semantics were not transferred to neutral geometry.
    SplineHeaderNotTransferred => "geometry.spline-header-not-transferred",
    /// A Type 102 composite has no admitted concatenated carrier.
    CompositeCarrierDegraded => "curve.composite-carrier-degraded",
    /// A Global metadata field is absent or malformed and was not transferred.
    GlobalMetadataFieldUnusable => "global.metadata-field-unusable",
    /// A Global comparison context came from this codec's specification for
    /// a field that the declared version lets the file omit or supply as zero.
    GlobalSemanticContextSubstituted => "global.semantic-context-substituted",
    /// A Global comparison field is malformed, or absent where the declared
    /// version requires it; the context came from this codec's specification.
    GlobalSemanticContextInvalid => "global.semantic-context-invalid",
    /// A Global real used a recoverable noncanonical numeric spelling.
    GlobalNumericSyntaxRecovered => "global.numeric-syntax-recovered",
    /// The Global fields 13, 14, and 15 produced no millimetre length factor.
    GlobalLengthUnitUnresolved => "global.length-unit-unresolved",
    /// Global framing is recoverable but noncanonical for the declared profile.
    GlobalNoncanonicalFraming => "global.noncanonical-framing",
    /// The declared Global specification version is outside the verified set.
    SourceDialectUnverified => "source.dialect-unverified",
    /// The Global version flag is not an integer, or is below `1`; the
    /// decoder recovered an effective version.
    SourceVersionFlagInvalid => "source.version-flag-invalid",
    /// Procedural definitions were reduced to writable solved carriers.
    ProceduralReduced => "geometry.procedural-reduced",
    /// Different coedge pcurves were compared at discrete parameters.
    EdgePcurveAgreementSampled => "geometry.edge-pcurve-agreement-sampled",
    /// A recovered edge was fitted at sampled parameters.
    EdgePcurveSampledToBspline => "geometry.edge-pcurve-sampled-to-bspline",
    /// The emitted Global minimum resolution exceeds the neutral declaration.
    WriterMinimumResolutionAdjusted => "writer.minimum-resolution-adjusted",
    /// A source Global field the written Global states with another value.
    WriterGlobalFieldNotRestated => "writer.global-field-not-restated",
    /// An unowned dependent edge was withheld.
    WriterSupportEdgeNotRepresented => "writer.support-edge-not-represented",
    /// Free-geometry points or vertices have no topology output, or an
    /// analytic surface on no face has no bounded output.
    WriterFreeGeometryOmitted => "writer.free-geometry-omitted",
    /// Free edges or curves that duplicate a written carrier were not written.
    WriterDuplicateCarrierOmitted => "writer.duplicate-carrier-omitted",
    /// Unowned support geometry was withheld to avoid standalone transfer.
    WriterSupportGeometryNotRepresented => "writer.support-geometry-not-represented",
    /// A body name cannot be encoded as a Type 406 Form 15 name.
    WriterBodyNameNotRepresented => "writer.body-name-not-represented",
    /// A body has no owning Directory Entry for its color, or the Directory
    /// Entry of a trimmed surface states the color of its face.
    WriterBodyColorNotRepresented => "writer.body-color-not-represented",
    /// IGES Directory color cannot carry a body opacity value.
    WriterBodyOpacityNotRepresented => "writer.body-opacity-not-represented",
    /// A free-geometry body has no single Directory Entry for visibility.
    WriterBodyVisibilityNotRepresented => "writer.body-visibility-not-represented",
    /// IGES Directory color cannot carry a face opacity value.
    WriterFaceOpacityNotRepresented => "writer.face-opacity-not-represented",
    /// An appearance or an appearance binding that the written file does not
    /// state.
    WriterAppearanceNotRepresented => "writer.appearance-not-represented",
    /// A face the writer cannot write was dropped with the records only it uses.
    WriterFaceOmitted => "writer.face-omitted",
    /// A body the writer cannot write was dropped with the records only it uses.
    WriterBodyOmitted => "writer.body-omitted",
    /// An open shell was written as unjoined trimmed surfaces for a version
    /// that defines no open shell.
    WriterOpenShellUnjoined => "writer.open-shell-unjoined",
    /// A solid was written as unjoined trimmed surfaces for a version that
    /// defines no manifold solid B-rep.
    WriterSolidUnjoined => "writer.solid-unjoined",
    /// The faces of a sheet body that has several shells, or whose one shell is
    /// not all joined, were written as one shell for each group that shared
    /// edges or vertices join.
    WriterShellSplit => "writer.shell-split",
    /// A loop was written with coedges that do not meet end to end, in the
    /// order the document lists them.
    WriterFaceLoopsUnchained => "writer.face-loops-unchained",
    /// An open edge with no stated range was written over one of several
    /// ranges its vertices bound, or between its vertices' feet on its curve.
    WriterEdgeRangeAssumed => "writer.edge-range-assumed",
    /// A face was written with its model-space boundary, without the parameter
    /// curves that have no exact image on its written support.
    WriterPcurveOmitted => "writer.pcurve-omitted",
    /// A topology record outside the written faces was omitted.
    WriterUnownedTopologyOmitted => "writer.unowned-topology-omitted",
    /// Source pcurve wrapper metadata has no IGES representation.
    WriterPcurveMetadataNotRepresented => "writer.pcurve-metadata-not-represented",
    /// A face whose outer and inner loops have no Type 142 form was written
    /// as a Type 143 with its loops unclassified.
    WriterLoopClassificationOmitted => "writer.loop-classification-omitted",
    /// A Type 128 closure flag that the boundary controls do not decide was
    /// stated from three boundary samples.
    WriterSplineClaimSampled => "writer.spline-claim-sampled",
    /// A Type 128 closure flag that neither the boundary controls nor the
    /// boundary samples decide was stated from the periodic flag.
    WriterSplineClaimAssumed => "writer.spline-claim-assumed",
    /// A vertex tolerance was raised to its distance from an edge's curve.
    VertexToleranceWidened => "geometry.vertex-tolerance-widened",
    /// The decoded document holds an error-severity validation finding.
    ProjectionInvalid => "projection.invalid",
    /// A Type 510 face has conflicting valid Type 406 Form 15 names.
    FaceNameAmbiguous => "presentation.face-name-ambiguous",
    /// A face name is not written: its Type 143 or 144 states the sheet body
    /// name, or a Type 406 Form 15 cannot encode it.
    WriterFaceNameNotRepresented => "writer.face-name-not-represented",
    /// A primitive, swept or Boolean solid stays a native record with no body.
    CsgSolidUnsynthesized => "csg.solid-unsynthesized",
    }
}

impl IgesLossCode {
    /// The severity of this loss.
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
            | Self::OccurrenceRootInferenceBlocked
            | Self::OccurrencePlacementMalformed
            | Self::EntityRetainedUnprojected
            | Self::EntityOutsideEnvelope
            | Self::EntityNotProjected
            | Self::GeometryNotProjected
            | Self::CsgSolidUnsynthesized
            | Self::ParameterLiteralUnusable
            | Self::SplineClaimRecovered
            | Self::BoundaryPcurveOutsideSupportDomain
            | Self::BoundaryPcurveDisagrees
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
            | Self::LineWeightScaleUnavailable
            | Self::NoteStringRelationNotStated
            | Self::NoteTextNotStated
            | Self::NoteFontNotStated
            | Self::NoteSlantNotStated
            | Self::NoteMirrorNotStated
            | Self::NoteVerticalTextNotStated
            | Self::NotePlacementNotStated
            | Self::NoteValueUnusable
            | Self::NoteWidthNotStated
            | Self::NotePropertyNotStated
            | Self::NoteOwnerNotStated
            | Self::NoteTextAssumed
            | Self::NoteNotStated
            | Self::RuledDevelopabilityRecovered
            | Self::RuledDevelopabilityNotTransferred
            | Self::OffsetSideAssumed
            | Self::SplineHeaderNotTransferred
            | Self::CompositeCarrierDegraded
            | Self::GlobalMetadataFieldUnusable
            | Self::GlobalSemanticContextSubstituted
            | Self::GlobalSemanticContextInvalid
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
            | Self::WriterBodyNameNotRepresented
            | Self::WriterBodyColorNotRepresented
            | Self::WriterBodyOpacityNotRepresented
            | Self::WriterBodyVisibilityNotRepresented
            | Self::WriterFaceOpacityNotRepresented
            | Self::WriterAppearanceNotRepresented
            | Self::WriterEdgeRangeAssumed
            | Self::WriterPcurveOmitted
            | Self::WriterPcurveMetadataNotRepresented
            | Self::WriterUnownedTopologyOmitted
            | Self::WriterLoopClassificationOmitted
            | Self::WriterSplineClaimSampled
            | Self::WriterSplineClaimAssumed
            | Self::WriterOpenShellUnjoined
            | Self::WriterSolidUnjoined
            | Self::WriterShellSplit
            | Self::WriterFaceLoopsUnchained
            | Self::ProjectionInvalid
            | Self::FaceNameAmbiguous
            | Self::WriterFaceNameNotRepresented => Severity::Warning,
            Self::WriterFaceOmitted | Self::WriterBodyOmitted => Severity::Error,
        }
    }

    /// The shared cross-codec category this loss reports under.
    const fn shared_taxonomy(self) -> LossTaxonomy {
        match self {
            Self::WriterSupportEdgeNotRepresented
            | Self::WriterFaceOmitted
            | Self::WriterBodyOmitted
            | Self::WriterOpenShellUnjoined
            | Self::WriterSolidUnjoined
            | Self::WriterShellSplit
            | Self::WriterFaceLoopsUnchained
            | Self::WriterLoopClassificationOmitted
            | Self::WriterUnownedTopologyOmitted => LossTaxonomy::TopologyNotTransferred,
            Self::WriterEdgeRangeAssumed | Self::WriterSplineClaimAssumed => {
                LossTaxonomy::TopologyGaugeSubstituted
            }
            Self::VertexToleranceWidened
            | Self::OccurrenceExpansionOutputTruncated
            | Self::OccurrenceExpansionDepthTruncated
            | Self::OccurrenceRootInferenceBlocked
            | Self::OccurrencePlacementMalformed
            | Self::ProjectionInvalid => LossTaxonomy::DecodeDiagnostic,
            Self::FaceNameAmbiguous | Self::WriterFaceNameNotRepresented => {
                LossTaxonomy::MetadataNotTransferred
            }
            Self::EntityRetainedUnprojected
            | Self::EntityOutsideEnvelope
            | Self::EntityNotProjected => LossTaxonomy::RecordNotTyped,
            Self::BoundaryPcurveOutsideSupportDomain | Self::BoundaryPcurveDisagrees => {
                LossTaxonomy::SourceTopologyInvalid
            }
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
            Self::NoteTextAssumed => LossTaxonomy::DecodeDiagnostic,
            Self::DrawingPropertyAmbiguous
            | Self::LevelFunctionNotProjected
            | Self::DrawingUnitsUnresolved
            | Self::DrawingSizeUnusable
            | Self::BodyNameAmbiguous
            | Self::FreeGeometryBlankStatusNotStated
            | Self::NoteStringRelationNotStated
            | Self::NoteTextNotStated
            | Self::NoteFontNotStated
            | Self::NoteSlantNotStated
            | Self::NoteMirrorNotStated
            | Self::NoteVerticalTextNotStated
            | Self::NotePlacementNotStated
            | Self::NoteValueUnusable
            | Self::NoteWidthNotStated
            | Self::NotePropertyNotStated
            | Self::NoteOwnerNotStated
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
            | Self::RuledDevelopabilityRecovered
            | Self::OffsetSideAssumed
            | Self::GlobalSemanticContextSubstituted
            | Self::GlobalSemanticContextInvalid
            | Self::GlobalNumericSyntaxRecovered
            | Self::DirectoryMetadataUnreadable
            | Self::DirectoryMetadataNoncanonical
            | Self::GlobalNoncanonicalFraming
            | Self::ParameterCountOverdeclared
            | Self::AttributeTableCountUnstatable
            | Self::ParameterDataQuarantined
            | Self::ParameterLiteralUnusable
            | Self::CardFramingRecovered => LossTaxonomy::NoncanonicalSourceSyntax,
            Self::SourceDialectUnverified | Self::SourceVersionFlagInvalid => {
                LossTaxonomy::SourceDialectUnverified
            }
            Self::ProceduralReduced => LossTaxonomy::ProceduralReduced,
            Self::EdgePcurveAgreementSampled
            | Self::EdgePcurveSampledToBspline
            | Self::WriterSplineClaimSampled => LossTaxonomy::GeometryAgreementSampled,
            Self::WriterMinimumResolutionAdjusted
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
            | Self::DirectoryMetadataNoncanonical
            | Self::GlobalSemanticContextInvalid
            | Self::SourceVersionFlagInvalid
            | Self::GlobalNumericSyntaxRecovered
            | Self::GlobalLengthUnitUnresolved
            | Self::GlobalNoncanonicalFraming
            | Self::ParameterLiteralUnusable
            | Self::ParameterCountOverdeclared
            | Self::CardFramingRecovered => Some(Severity::Warning),
            _ => None,
        }
    }

    /// Namespaced [`LossKind`] for this local code.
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

    /// Build a [`LossNote`] for this code with the given per-instance message.
    ///
    /// The structured code is `iges/<local>`; the message is the per-instance
    /// text only. Severity and strict floor come from the local code.
    #[must_use]
    pub(crate) fn note(self, message: impl Into<String>) -> LossNote {
        LossNote::new(self.kind(), message).with_severity(self.severity())
    }
}

#[cfg(test)]
mod tests {
    use super::{IgesLossCode, Severity};

    /// Value-level golden: the stable string form of every code, pinned.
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
                "occurrence.root-inference-blocked",
                "occurrence.placement-malformed",
                "entity.retained-unprojected",
                "entity.outside-envelope",
                "entity.not-projected",
                "geometry.not-projected",
                "parameter.literal-unusable",
                "geometry.spline-claim-recovered",
                "topology.boundary-pcurve-outside-support-domain",
                "topology.boundary-pcurve-disagrees",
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
                "presentation.line-weight-scale-unavailable",
                "annotation.note-string-relation-not-stated",
                "annotation.note-text-not-stated",
                "annotation.note-font-not-stated",
                "annotation.note-slant-not-stated",
                "annotation.note-mirror-not-stated",
                "annotation.note-vertical-text-not-stated",
                "annotation.note-placement-not-stated",
                "annotation.note-value-unusable",
                "annotation.note-width-not-stated",
                "annotation.note-property-not-stated",
                "annotation.note-owner-not-stated",
                "annotation.note-text-assumed",
                "annotation.note-not-stated",
                "geometry.ruled-developability-recovered",
                "geometry.ruled-developability-not-transferred",
                "geometry.offset-side-assumed",
                "geometry.spline-header-not-transferred",
                "curve.composite-carrier-degraded",
                "global.metadata-field-unusable",
                "global.semantic-context-substituted",
                "global.semantic-context-invalid",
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
                "writer.shell-split",
                "writer.face-loops-unchained",
                "writer.edge-range-assumed",
                "writer.pcurve-omitted",
                "writer.unowned-topology-omitted",
                "writer.pcurve-metadata-not-represented",
                "writer.loop-classification-omitted",
                "writer.spline-claim-sampled",
                "writer.spline-claim-assumed",
                "geometry.vertex-tolerance-widened",
                "projection.invalid",
                "presentation.face-name-ambiguous",
                "writer.face-name-not-represented",
                "csg.solid-unsynthesized",
            ]
        );
    }

    /// Codes are unique and use the stable `family.detail` kebab shape.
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
                "graph.pointer-unresolved",
                "parameter.count-overdeclared",
                "card.framing-recovered",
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

    /// The note builder fixes severity from the codec-specific code.
    #[test]
    fn note_takes_severity_from_the_code() {
        for code in IgesLossCode::ALL {
            let note = code.note("x");
            assert_eq!(note.severity, code.severity());
            assert_eq!(note.message, "x");
            assert!(note.provenance.is_none());
        }
    }
}
