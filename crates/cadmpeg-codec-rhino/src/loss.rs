// SPDX-License-Identifier: Apache-2.0
//! Stable loss vocabulary for `.3dm` decoding and writing.
//!
//! Every fallback, approximation, and drop the codec reports carries a stable
//! machine-readable code from [`RhinoLossCode`]. Codes are the gating surface:
//! harness oracles and downstream tooling key on them, never on the
//! human-readable message text, so a reworded message is not a contract change
//! and a new drop path without a code does not compile.
//!
//! [`RhinoLossCode::note`] is the single construction path for a
//! [`LossNote`] in this crate: it fixes the shared loss category and the
//! severity from the code so the two cannot drift apart across sites, and it
//! leaves only the per-instance message to the caller. Local codes appear on
//! [`LossNote::code`] under the `rhino` namespace.
//!
//! [`RhinoLossCode::shared_taxonomy`] is an exhaustive match with no fall-through
//! arm. A default arm would silently assign a category to a code added later,
//! and the categories this codec spans (geometry, annotation, attribute,
//! diagnostic) have no honest common default.

use cadmpeg_ir::report::{
    loss::{LossKind, LossNote, LossTaxonomy},
    Severity,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RhinoDiagnostic {
    pub(crate) code: Option<RhinoLossCode>,
    pub(crate) message: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Diagnostics(Vec<RhinoDiagnostic>);

impl Diagnostics {
    pub(crate) fn new() -> Self {
        Self(Vec::new())
    }

    pub(crate) fn push_coded(
        &mut self,
        code: impl Into<Option<RhinoLossCode>>,
        message: impl std::fmt::Display,
    ) {
        self.0.push(RhinoDiagnostic {
            code: code.into(),
            message: message.to_string(),
        });
    }

    pub(crate) fn push(&mut self, message: impl std::fmt::Display) {
        self.push_coded(None, message);
    }

    pub(crate) fn messages(&self) -> impl Iterator<Item = &str> {
        self.0.iter().map(|entry| entry.message.as_str())
    }

    pub(crate) fn prepend(&mut self, earlier: Self) {
        self.0.splice(0..0, earlier.0);
    }

    pub(crate) fn truncate(&mut self, len: usize) {
        self.0.truncate(len);
    }

    pub(crate) fn append(&mut self, other: &mut Self) {
        self.0.append(&mut other.0);
    }

    pub(crate) fn append_prefixed(&mut self, other: Self, prefix: std::fmt::Arguments<'_>) {
        for diagnostic in other {
            self.push_coded(
                diagnostic.code,
                format_args!("{prefix}: {}", diagnostic.message),
            );
        }
    }
}

/// An error of a part that the rest of the record does not need.
pub(crate) trait PartError: std::fmt::Display {
    /// Whether a decode limit refused the part. No later part is read then.
    fn is_limit(&self) -> bool;
}

impl PartError for cadmpeg_core::CodecError {
    fn is_limit(&self) -> bool {
        matches!(self, Self::ResourceLimit(_))
    }
}

/// A limit is `Err`. Any other outcome, including a non-limit failure, is `Ok`.
pub(crate) fn admit_non_resource<T, E: PartError>(parsed: Result<T, E>) -> Result<Result<T, E>, E> {
    match parsed {
        Err(error) if error.is_limit() => Err(error),
        other => Ok(other),
    }
}

impl Diagnostics {
    /// The part that `parsed` holds, or nothing and the warning
    /// `label: error`. A decode limit ends the read.
    pub(crate) fn optional<T, E: PartError>(
        &mut self,
        parsed: Result<T, E>,
        code: impl Into<Option<RhinoLossCode>>,
        label: impl std::fmt::Display,
    ) -> Result<Option<T>, E> {
        match admit_non_resource(parsed)? {
            Ok(value) => Ok(Some(value)),
            Err(error) => {
                self.push_coded(code, format_args!("{label}: {error}"));
                Ok(None)
            }
        }
    }
}

impl std::ops::Deref for Diagnostics {
    type Target = [RhinoDiagnostic];

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl std::ops::Deref for RhinoDiagnostic {
    type Target = str;

    fn deref(&self) -> &Self::Target {
        &self.message
    }
}

impl Extend<RhinoDiagnostic> for Diagnostics {
    fn extend<T: IntoIterator<Item = RhinoDiagnostic>>(&mut self, iter: T) {
        self.0.extend(iter);
    }
}

impl FromIterator<RhinoDiagnostic> for Diagnostics {
    fn from_iter<T: IntoIterator<Item = RhinoDiagnostic>>(iter: T) -> Self {
        Self(iter.into_iter().collect())
    }
}

impl IntoIterator for Diagnostics {
    type Item = RhinoDiagnostic;
    type IntoIter = std::vec::IntoIter<RhinoDiagnostic>;

    fn into_iter(self) -> Self::IntoIter {
        self.0.into_iter()
    }
}

impl<'a> IntoIterator for &'a Diagnostics {
    type Item = &'a RhinoDiagnostic;
    type IntoIter = std::slice::Iter<'a, RhinoDiagnostic>;

    fn into_iter(self) -> Self::IntoIter {
        self.0.iter()
    }
}

cadmpeg_ir::loss_codes! {
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum RhinoLossCode {
    ContainerScanDiagnostic,
    IntegrityFailure,
    PresentationRecordDropped,
    FreeGeometryVisibilityNotStated,
    HeaderControlsOmitted,
    AnnotationUserdataDropped,
    ViewportUserdataDropped,
    MeshNgonGroupingDropped,
    EnumerationValueDegraded,
    RedundantFieldRepaired,
    BrepMeshCacheDegraded,
    DuplicateRecordResolved,
    MeshQuadTopologyTriangulated,
    HistoryValueNotTransferred,
    HistoryEmbeddedGeometryDropped,
    DimensionOverrideDropped,
    HistoryDependencyDropped,
    ContainerInstanceDefinitionDegraded,
    ObjectRecordCensus,
    ObjectFamilyNotTransferred,
    SettingsRecordNotTyped,
    ObjectAttributesDegraded,
    ObjectDecodeDiagnostic,
    PolycurveJoinGap,
    TrimPcurveDropped,
    TopologyBrepFallback,
    HatchFillNotTransferred,
    PolyedgeReferencesNotResolved,
    DrawingFactUnstated,
    MorphDeformationNotApplied,
    ReferenceNativeValuesNotStated,
    CurveOnSurfaceBindingNotTransferred,
    DimensionStyleUnresolved,
    DimensionDetailReferenceUnresolved,
    ReferenceMemberUnresolved,
    ReferenceMemberAmbiguous,
    ReferenceAnnotationNotPlaced,
    HistoryGeometryNotTransferred,
    MeshVertexPrecisionReduced,
    MeshNormalPrecisionReduced,
    WriterSupportGeometryWithheld,
    WriterBodyMeshWithheld,
    WriterDisplayMeshWithheld,
    WriterUnresolvedMesh,
    WriterSourceAssociationOmitted,
    WriterRecordOmitted,
    WriterMeshDataOmitted,
    WriterBodySplit,
    WriterEdgeUnjoined,
    WriterCurveSplit,
    WriterEdgeGapJoined,
    WriterEdgeSplit,
    WriterSeamEdgeAdded,
    WriterApexTrimAdded,
    WriterEdgeRangeAssumed,
    WriterTorusBandAssumed,
    VertexToleranceWidened,
    WriterSubdControlMesh,
    WriterTsplineReduced,
    WriterSubdContentOmitted,
    WriterValueOmitted,
    WriterAttributesOmitted,
    EdgePcurveAgreementSampled,
    EdgePcurveSampledToBspline,
    /// A field was read under the legacy reading because the archive carries no
    /// openNURBS writer-version stamp to verify that record against.
    ///
    /// Per record, inside a dialect the archive word already identified and
    /// whose grammar this codec verified. It is deliberately *not*
    /// `source.dialect-unverified`: the other codecs pin that string for the
    /// document-level statement "the dialect itself was not verified", which
    /// holds exactly when `Admission::Residual` is reported. Rhino
    /// charges this one inside `Admission::Admitted` documents, so a consumer
    /// joining loss code to admission state must be able to tell them apart.
    /// The taxonomy family below is still the right one.
    SourceWriterStampUnverified,
    /// The document stores the unit system `none`, so its lengths are read as
    /// millimetres.
    GeometryLengthUnitAssumed,
    SourceDialectUnverified,
    TopologyBodyKindGaugeSubstituted,
}
}

impl RhinoLossCode {
    #[must_use]
    pub(crate) const fn code(self) -> &'static str {
        match self {
            Self::ContainerScanDiagnostic => "container.scan-diagnostic",
            Self::IntegrityFailure => "container.integrity-failure",
            Self::PresentationRecordDropped => "presentation.record-dropped",
            Self::FreeGeometryVisibilityNotStated => {
                "presentation.free-geometry-visibility-not-stated"
            }
            Self::HeaderControlsOmitted => "metadata.header-controls-omitted",
            Self::AnnotationUserdataDropped => "annotation.userdata-dropped",
            Self::ViewportUserdataDropped => "viewport.userdata-dropped",
            Self::MeshNgonGroupingDropped => "mesh.ngon-grouping-dropped",
            Self::EnumerationValueDegraded => "container.enumeration-value-degraded",
            Self::RedundantFieldRepaired => "container.redundant-field-repaired",
            Self::BrepMeshCacheDegraded => "brep.mesh-cache-degraded",
            Self::DuplicateRecordResolved => "container.duplicate-record-resolved",
            Self::MeshQuadTopologyTriangulated => "mesh.quad-topology-triangulated",
            Self::HistoryValueNotTransferred => "history.value-not-transferred",
            Self::HistoryEmbeddedGeometryDropped => "history.embedded-geometry-dropped",
            Self::DimensionOverrideDropped => "dimension.override-dropped",
            Self::HistoryDependencyDropped => "history.dependency-dropped",
            Self::ContainerInstanceDefinitionDegraded => "container.instance-definition-degraded",
            Self::ObjectRecordCensus => "object.record-census",
            Self::ObjectFamilyNotTransferred => "object.family-not-transferred",
            Self::SettingsRecordNotTyped => "settings.record-not-typed",
            Self::ObjectAttributesDegraded => "object.attributes-degraded",
            Self::ObjectDecodeDiagnostic => "object.decode-diagnostic",
            Self::PolycurveJoinGap => "curve.polycurve-join-gap",
            Self::TrimPcurveDropped => "brep.trim-pcurve-dropped",
            Self::TopologyBrepFallback => "topology.brep-fallback",
            Self::HatchFillNotTransferred => "hatch.fill-not-transferred",
            Self::PolyedgeReferencesNotResolved => "polyedge.references-not-resolved",
            Self::DrawingFactUnstated => "drawing.fact-unstated",
            Self::MorphDeformationNotApplied => "morph.deformation-not-applied",
            Self::CurveOnSurfaceBindingNotTransferred => "curve-on-surface.binding-not-transferred",
            Self::DimensionStyleUnresolved => "dimension.style-unresolved",
            Self::DimensionDetailReferenceUnresolved => "dimension.detail-reference-unresolved",
            Self::ReferenceNativeValuesNotStated => "reference.native-values-not-stated",
            Self::ReferenceMemberUnresolved => "reference.member-unresolved",
            Self::ReferenceMemberAmbiguous => "reference.member-ambiguous",
            Self::ReferenceAnnotationNotPlaced => "reference.annotation-not-placed",
            Self::HistoryGeometryNotTransferred => "history.geometry-not-transferred",
            Self::MeshVertexPrecisionReduced => "mesh.vertex-precision-reduced",
            Self::WriterSupportGeometryWithheld => "writer.support-geometry-withheld",
            Self::WriterBodyMeshWithheld => "writer.body-mesh-withheld",
            Self::WriterDisplayMeshWithheld => "writer.display-mesh-withheld",
            Self::WriterUnresolvedMesh => "writer.unresolved-mesh",
            Self::WriterSourceAssociationOmitted => "writer.source-association-omitted",
            Self::WriterRecordOmitted => "writer.record-omitted",
            Self::WriterMeshDataOmitted => "writer.mesh-data-omitted",
            Self::WriterBodySplit => "writer.body-split",
            Self::WriterEdgeUnjoined => "writer.edge-unjoined",
            Self::WriterCurveSplit => "writer.curve-split",
            Self::WriterEdgeGapJoined => "writer.edge-gap-joined",
            Self::WriterEdgeSplit => "writer.edge-split",
            Self::WriterSeamEdgeAdded => "writer.seam-edge-added",
            Self::WriterApexTrimAdded => "writer.apex-trim-added",
            Self::WriterEdgeRangeAssumed => "writer.edge-range-assumed",
            Self::WriterTorusBandAssumed => "writer.torus-band-assumed",
            Self::VertexToleranceWidened => "geometry.vertex-tolerance-widened",
            Self::WriterSubdControlMesh => "writer.subd-control-mesh",
            Self::WriterTsplineReduced => "writer.tspline-reduced",
            Self::WriterSubdContentOmitted => "writer.subd-content-omitted",
            Self::WriterValueOmitted => "writer.value-omitted",
            Self::WriterAttributesOmitted => "writer.attributes-omitted",
            Self::EdgePcurveAgreementSampled => "geometry.edge-pcurve-agreement-sampled",
            Self::EdgePcurveSampledToBspline => "geometry.edge-pcurve-sampled-to-bspline",
            Self::MeshNormalPrecisionReduced => "mesh.normal-precision-reduced",
            Self::SourceWriterStampUnverified => "source.writer-stamp-unverified",
            Self::GeometryLengthUnitAssumed => "geometry.length-unit-assumed",
            Self::SourceDialectUnverified => "source.dialect-unverified",
            Self::TopologyBodyKindGaugeSubstituted => "topology.body-kind-gauge-substituted",
        }
    }

    #[must_use]
    const fn severity(self) -> Severity {
        match self {
            Self::ObjectRecordCensus | Self::VertexToleranceWidened => Severity::Info,
            Self::IntegrityFailure | Self::WriterRecordOmitted => Severity::Error,
            _ => Severity::Warning,
        }
    }

    const fn shared_taxonomy(self) -> LossTaxonomy {
        match self {
            Self::ContainerScanDiagnostic
            | Self::ContainerInstanceDefinitionDegraded
            | Self::ObjectDecodeDiagnostic
            | Self::AnnotationUserdataDropped
            | Self::PolycurveJoinGap
            | Self::ReferenceMemberUnresolved
            | Self::ReferenceMemberAmbiguous
            | Self::GeometryLengthUnitAssumed => LossTaxonomy::DecodeDiagnostic,
            Self::TrimPcurveDropped => LossTaxonomy::PcurveOmitted,
            Self::IntegrityFailure => LossTaxonomy::IntegrityFailure,
            Self::PresentationRecordDropped => LossTaxonomy::AssetNotTransferred,
            Self::FreeGeometryVisibilityNotStated | Self::HeaderControlsOmitted => {
                LossTaxonomy::MetadataNotTransferred
            }
            Self::ViewportUserdataDropped => LossTaxonomy::RecordNotTyped,
            Self::MeshNgonGroupingDropped | Self::MeshQuadTopologyTriangulated => {
                LossTaxonomy::RecordNotTyped
            }
            Self::EnumerationValueDegraded | Self::RedundantFieldRepaired => {
                LossTaxonomy::DecodeDiagnostic
            }
            Self::BrepMeshCacheDegraded => LossTaxonomy::RecordNotTyped,
            Self::DuplicateRecordResolved => LossTaxonomy::DecodeDiagnostic,
            Self::HistoryEmbeddedGeometryDropped => LossTaxonomy::GeometryNotTransferred,
            Self::DimensionOverrideDropped | Self::ReferenceAnnotationNotPlaced => {
                LossTaxonomy::PmiOmitted
            }
            Self::HistoryDependencyDropped => LossTaxonomy::ReferenceGraphNotClosed,
            Self::ObjectRecordCensus => LossTaxonomy::ObjectRecordsUntransferred,
            Self::ObjectFamilyNotTransferred => LossTaxonomy::UnsupportedObjectFamily,
            Self::ObjectAttributesDegraded => LossTaxonomy::AttributesNotTransferred,
            Self::TopologyBrepFallback => LossTaxonomy::TopologyNotTransferred,
            Self::HatchFillNotTransferred
            | Self::SettingsRecordNotTyped
            | Self::PolyedgeReferencesNotResolved
            | Self::DrawingFactUnstated
            | Self::MorphDeformationNotApplied
            | Self::ReferenceNativeValuesNotStated
            | Self::CurveOnSurfaceBindingNotTransferred
            | Self::HistoryValueNotTransferred
            | Self::HistoryGeometryNotTransferred => LossTaxonomy::RecordNotTyped,
            Self::DimensionStyleUnresolved | Self::DimensionDetailReferenceUnresolved => {
                LossTaxonomy::PmiOmitted
            }
            Self::MeshVertexPrecisionReduced | Self::MeshNormalPrecisionReduced => {
                LossTaxonomy::MeshVertexPrecision
            }
            Self::SourceWriterStampUnverified | Self::SourceDialectUnverified => {
                LossTaxonomy::SourceDialectUnverified
            }
            Self::WriterSupportGeometryWithheld => LossTaxonomy::GeometryNotTransferred,
            Self::WriterBodyMeshWithheld | Self::WriterDisplayMeshWithheld => {
                LossTaxonomy::TessellationOmitted
            }
            Self::WriterUnresolvedMesh => LossTaxonomy::ReferenceGraphNotClosed,
            Self::WriterSourceAssociationOmitted => LossTaxonomy::SourceAssociationOmitted,
            Self::WriterRecordOmitted | Self::WriterEdgeGapJoined => {
                LossTaxonomy::GeometryNotTransferred
            }
            Self::WriterMeshDataOmitted => LossTaxonomy::TessellationOmitted,
            Self::WriterSubdControlMesh
            | Self::WriterTsplineReduced
            | Self::WriterSubdContentOmitted => LossTaxonomy::SubdOmitted,
            Self::WriterValueOmitted => LossTaxonomy::MetadataNotTransferred,
            Self::WriterAttributesOmitted => LossTaxonomy::AttributesNotTransferred,
            Self::WriterBodySplit
            | Self::WriterEdgeUnjoined
            | Self::WriterCurveSplit
            | Self::WriterEdgeSplit
            | Self::WriterSeamEdgeAdded
            | Self::WriterApexTrimAdded => LossTaxonomy::TopologyNotTransferred,
            Self::EdgePcurveAgreementSampled | Self::EdgePcurveSampledToBspline => {
                LossTaxonomy::GeometryAgreementSampled
            }
            Self::TopologyBodyKindGaugeSubstituted
            | Self::WriterEdgeRangeAssumed
            | Self::WriterTorusBandAssumed => LossTaxonomy::TopologyGaugeSubstituted,
            Self::VertexToleranceWidened => LossTaxonomy::DecodeDiagnostic,
        }
    }

    /// The strict floor `rhino_3dm.md` §21 states: the repair of a redundant
    /// count or index that disagrees with the data it describes, with the
    /// data kept, pins Warning.
    const fn strict_floor(self) -> Option<Severity> {
        match self {
            Self::RedundantFieldRepaired => Some(Severity::Warning),
            _ => None,
        }
    }

    #[must_use]
    pub(crate) fn kind(self) -> LossKind {
        cadmpeg_ir::report::loss::NamespacedLossKind::new(
            cadmpeg_ir::loss_namespace!("rhino"),
            self.code(),
            self.shared_taxonomy(),
        )
        .with_strict_floor(self.strict_floor())
        .into()
    }

    #[must_use]
    pub(crate) fn note(self, message: impl std::fmt::Display) -> LossNote {
        LossNote::new(self.kind(), message.to_string()).with_severity(self.severity())
    }

    pub(crate) fn listed<I, S>(self, reason: &str, ids: I) -> Option<LossNote>
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        cadmpeg_ir::codec::write::listed_message("Rhino", reason, ids)
            .map(|message| self.note(message))
    }
}

#[cfg(test)]
mod tests {
    use super::{Diagnostics, RhinoLossCode};
    use crate::geometry_error::GeometryError;
    use cadmpeg_core::decode::{ResourceDimension, ResourceFailure, ResourceLimit};
    use cadmpeg_core::CodecError;

    #[test]
    fn only_a_limit_in_an_optional_part_ends_the_record() {
        let limit = ResourceLimit::new(
            ResourceDimension::Entities,
            ResourceFailure::BudgetExceeded,
            1,
            1,
            1,
            "test",
        );
        for (error, ends) in [
            (CodecError::ResourceLimit(limit), true),
            (CodecError::NotImplemented("form".into()), false),
            (CodecError::Malformed("form".into()), false),
        ] {
            let case = error.to_string();
            let mut warnings = Diagnostics::new();
            let part = warnings.optional(
                Err::<(), _>(GeometryError::Codec(error)),
                RhinoLossCode::TrimPcurveDropped,
                "part",
            );
            assert_eq!(
                matches!(
                    part,
                    Err(GeometryError::Codec(CodecError::ResourceLimit(_)))
                ),
                ends,
                "{case}"
            );
            assert_eq!(matches!(part, Ok(None)), !ends, "{case}");
            let codes = warnings.iter().map(|warning| warning.code);
            let expected = (!ends).then_some(Some(RhinoLossCode::TrimPcurveDropped));
            assert!(codes.eq(expected), "{case}");
        }
    }

    #[test]
    fn code_strings_are_pinned() {
        let codes: Vec<&str> = RhinoLossCode::ALL.iter().map(|c| c.code()).collect();
        assert_eq!(
            codes,
            [
                "container.scan-diagnostic",
                "container.integrity-failure",
                "presentation.record-dropped",
                "presentation.free-geometry-visibility-not-stated",
                "metadata.header-controls-omitted",
                "annotation.userdata-dropped",
                "viewport.userdata-dropped",
                "mesh.ngon-grouping-dropped",
                "container.enumeration-value-degraded",
                "container.redundant-field-repaired",
                "brep.mesh-cache-degraded",
                "container.duplicate-record-resolved",
                "mesh.quad-topology-triangulated",
                "history.value-not-transferred",
                "history.embedded-geometry-dropped",
                "dimension.override-dropped",
                "history.dependency-dropped",
                "container.instance-definition-degraded",
                "object.record-census",
                "object.family-not-transferred",
                "settings.record-not-typed",
                "object.attributes-degraded",
                "object.decode-diagnostic",
                "curve.polycurve-join-gap",
                "brep.trim-pcurve-dropped",
                "topology.brep-fallback",
                "hatch.fill-not-transferred",
                "polyedge.references-not-resolved",
                "drawing.fact-unstated",
                "morph.deformation-not-applied",
                "reference.native-values-not-stated",
                "curve-on-surface.binding-not-transferred",
                "dimension.style-unresolved",
                "dimension.detail-reference-unresolved",
                "reference.member-unresolved",
                "reference.member-ambiguous",
                "reference.annotation-not-placed",
                "history.geometry-not-transferred",
                "mesh.vertex-precision-reduced",
                "mesh.normal-precision-reduced",
                "writer.support-geometry-withheld",
                "writer.body-mesh-withheld",
                "writer.display-mesh-withheld",
                "writer.unresolved-mesh",
                "writer.source-association-omitted",
                "writer.record-omitted",
                "writer.mesh-data-omitted",
                "writer.body-split",
                "writer.edge-unjoined",
                "writer.curve-split",
                "writer.edge-gap-joined",
                "writer.edge-split",
                "writer.seam-edge-added",
                "writer.apex-trim-added",
                "writer.edge-range-assumed",
                "writer.torus-band-assumed",
                "geometry.vertex-tolerance-widened",
                "writer.subd-control-mesh",
                "writer.tspline-reduced",
                "writer.subd-content-omitted",
                "writer.value-omitted",
                "writer.attributes-omitted",
                "geometry.edge-pcurve-agreement-sampled",
                "geometry.edge-pcurve-sampled-to-bspline",
                "source.writer-stamp-unverified",
                "geometry.length-unit-assumed",
                "source.dialect-unverified",
                "topology.body-kind-gauge-substituted",
            ]
        );
    }

    #[test]
    fn codes_are_unique_and_well_formed() {
        cadmpeg_test_support::losses::assert_codes_well_formed(
            RhinoLossCode::ALL.iter().map(|code| code.code()),
            u8::is_ascii_lowercase,
        );
    }

    /// `rhino_3dm.md` §21 states strict floor Warning for the repair of a
    /// redundant field and for no other Rhino code: a given-up record
    /// refuses a pinned decode only through `record.unreadable`.
    #[test]
    fn only_the_redundant_field_repair_pins_a_strict_floor() {
        for code in RhinoLossCode::ALL {
            let expected = (*code == RhinoLossCode::RedundantFieldRepaired)
                .then_some(cadmpeg_ir::report::Severity::Warning);
            assert_eq!(code.kind().strict_floor(), expected, "{}", code.code());
        }
        assert!(cadmpeg_ir::report::strictness::Strictness {
            pinned: true,
            ..Default::default()
        }
        .refuses(&RhinoLossCode::RedundantFieldRepaired.note("x"), false));
    }
}
