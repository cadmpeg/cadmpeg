// SPDX-License-Identifier: Apache-2.0
//! Stable loss vocabulary for `.pvz` package decoding.
//!
//! Every fallback, approximation, and drop the decoder reports carries a
//! stable machine-readable code from [`PvzLossCode`]. Codes are the gating
//! surface: harness oracles and downstream tooling key on them, never on the
//! human-readable message text.
//!
//! [`PvzLossCode::note`] is the single construction path for a decode-time
//! [`LossNote`] in this crate: it fixes the loss category and severity from
//! the code, and it leaves only the per-instance message to the caller.

use std::collections::BTreeMap;

use cadmpeg_ir::report::loss::{
    LossKind, LossNamespace, LossNote, LossTaxonomy, NamespacedLossKind,
};
use cadmpeg_ir::report::Severity;

use crate::brep::resolve::ENDPOINT_TOLERANCE;

const NAMESPACE: LossNamespace<'static> = cadmpeg_ir::loss_namespace!("pvz");

cadmpeg_ir::loss_codes! {
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum PvzLossCode {
    SourceDialectUnverified,
    /// The ZIP central directory was unreadable and members were recovered
    /// from local headers.
    ContainerDirectoryRecovered,
    StructureStreamUndecoded,
    StructureElementUndecoded,
    /// Bytes after a typed definition's name (PVZ-04) were not transferred.
    StructureDefinitionAttributes,
    /// Placement flags and occurrence extension bytes (PVZ-05) were not
    /// transferred.
    StructureOccurrenceAttributes,
    StructureOccurrenceUndecoded,
    StructureBoundsNotTransferred,
    /// Bytes after a typed property's value (PVZ-09) were not transferred.
    StructurePropertyAttributes,
    StructureRootAmbiguous,
    StructurePlacementNotSimilarity,
    StructurePlacementInvalid,
    GeometryMemberMissing,
    GeometryMemberUnreferenced,
    GeometryStreamUndecoded,
    /// The OL preamble block (PVZ-11) was not transferred.
    GeometryPreambleUndecoded,
    /// Attribute-stream records outside the appearance records (PVZ-13) were
    /// not transferred.
    AttributeRecordsUndecoded,
    AttributeAppearanceUnresolved,
    /// Appearance-reference tails (PVZ-12) were not transferred.
    AttributeAppearanceTail,
    AttributeAppearanceColorRejected,
    /// Patch-header face references, flags, and references (PVZ-14) were not
    /// transferred.
    TessellationPatchFields,
    /// Surface-tessellation records outside the patch, vertex, and triangle
    /// records (PVZ-15) were not transferred.
    TessellationRecordsUndecoded,
    /// Vertex texture coordinates (PVZ-17) were not transferred.
    TessellationTextureCoordinates,
    TessellationEdgesNotTransferred,
    ExactRecordUninterpreted,
    ExactSurfaceUntyped,
    ExactSurfaceAsBspline,
    ExactCurveUntyped,
    ExactPcurveUntransferred,
    ExactSecondaryPcurveOmitted,
    ExactEndpointMismatch,
    ExactLoopOpen,
    ExactFaceSideGauge,
    ExactTopologyWorkExhausted,
    ExactEdgeUsesMerged,
    ExactFaceUnboundedOmitted,
    ExactCoedgeDegenerateOmitted,
    ExactHeadBitsUnknown,
    /// An edge record coincides with more than one other record (§8.20).
    ExactEdgePartnerAssumed,
    /// A closed shell inside another one was read as a void (§8.20).
    ExactShellVoidAssumed,
}
}

impl PvzLossCode {
    #[must_use]
    const fn code(self) -> &'static str {
        match self {
            Self::SourceDialectUnverified => "source.dialect-unverified",
            Self::ContainerDirectoryRecovered => "container.directory-recovered",
            Self::StructureStreamUndecoded => "structure.stream-undecoded",
            Self::StructureElementUndecoded => "structure.element-undecoded",
            Self::StructureDefinitionAttributes => "structure.definition-attributes-undecoded",
            Self::StructureOccurrenceAttributes => "structure.occurrence-attributes-undecoded",
            Self::StructureOccurrenceUndecoded => "structure.occurrence-undecoded",
            Self::StructureBoundsNotTransferred => "structure.bounds-not-transferred",
            Self::StructurePropertyAttributes => "structure.property-attributes-undecoded",
            Self::StructureRootAmbiguous => "structure.root-ambiguous",
            Self::StructurePlacementNotSimilarity => "structure.placement-not-similarity",
            Self::StructurePlacementInvalid => "structure.placement-invalid",
            Self::GeometryMemberMissing => "geometry.member-missing",
            Self::GeometryMemberUnreferenced => "geometry.member-unreferenced",
            Self::GeometryStreamUndecoded => "geometry.stream-undecoded",
            Self::GeometryPreambleUndecoded => "geometry.preamble-undecoded",
            Self::AttributeRecordsUndecoded => "attributes.records-undecoded",
            Self::AttributeAppearanceUnresolved => "attributes.appearance-unresolved",
            Self::AttributeAppearanceTail => "attributes.appearance-tail-undecoded",
            Self::AttributeAppearanceColorRejected => "attributes.appearance-color-rejected",
            Self::TessellationPatchFields => "tessellation.patch-fields-undecoded",
            Self::TessellationRecordsUndecoded => "tessellation.records-undecoded",
            Self::TessellationTextureCoordinates => "tessellation.texture-coordinates-dropped",
            Self::TessellationEdgesNotTransferred => "tessellation.edges-not-transferred",
            Self::ExactRecordUninterpreted => "exact.record-uninterpreted",
            Self::ExactSurfaceUntyped => "exact.surface-untyped",
            Self::ExactSurfaceAsBspline => "exact.surface-as-bspline",
            Self::ExactCurveUntyped => "exact.curve-untyped",
            Self::ExactPcurveUntransferred => "exact.pcurve-untransferred",
            Self::ExactSecondaryPcurveOmitted => "exact.secondary-pcurve-omitted",
            Self::ExactEndpointMismatch => "exact.endpoint-mismatch",
            Self::ExactLoopOpen => "exact.loop-open",
            Self::ExactFaceSideGauge => "exact.face-side-gauge",
            Self::ExactTopologyWorkExhausted => "exact.topology-work-exhausted",
            Self::ExactEdgeUsesMerged => "exact.edge-uses-merged",
            Self::ExactFaceUnboundedOmitted => "exact.face-unbounded-omitted",
            Self::ExactCoedgeDegenerateOmitted => "exact.coedge-degenerate-omitted",
            Self::ExactHeadBitsUnknown => "exact.head-bits-unknown",
            Self::ExactEdgePartnerAssumed => "exact.edge-partner-assumed",
            Self::ExactShellVoidAssumed => "exact.shell-void-assumed",
        }
    }

    #[must_use]
    const fn severity(self) -> Severity {
        match self {
            Self::StructureElementUndecoded
            | Self::StructureDefinitionAttributes
            | Self::StructureOccurrenceAttributes
            | Self::StructureBoundsNotTransferred
            | Self::StructurePropertyAttributes
            | Self::GeometryPreambleUndecoded
            | Self::AttributeRecordsUndecoded
            | Self::AttributeAppearanceTail
            | Self::TessellationPatchFields
            | Self::TessellationRecordsUndecoded => Severity::Info,
            Self::SourceDialectUnverified
            | Self::ContainerDirectoryRecovered
            | Self::StructureStreamUndecoded
            | Self::StructureOccurrenceUndecoded
            | Self::StructureRootAmbiguous
            | Self::StructurePlacementNotSimilarity
            | Self::StructurePlacementInvalid
            | Self::GeometryMemberMissing
            | Self::GeometryMemberUnreferenced
            | Self::GeometryStreamUndecoded
            | Self::AttributeAppearanceUnresolved
            | Self::AttributeAppearanceColorRejected
            | Self::TessellationTextureCoordinates
            | Self::TessellationEdgesNotTransferred
            | Self::ExactRecordUninterpreted
            | Self::ExactSurfaceAsBspline
            | Self::ExactCurveUntyped
            | Self::ExactPcurveUntransferred
            | Self::ExactSecondaryPcurveOmitted
            | Self::ExactEndpointMismatch
            | Self::ExactLoopOpen
            | Self::ExactFaceSideGauge
            | Self::ExactTopologyWorkExhausted
            | Self::ExactEdgeUsesMerged
            | Self::ExactFaceUnboundedOmitted
            | Self::ExactCoedgeDegenerateOmitted
            | Self::ExactHeadBitsUnknown
            | Self::ExactEdgePartnerAssumed
            | Self::ExactShellVoidAssumed => Severity::Warning,
            Self::ExactSurfaceUntyped => Severity::Error,
        }
    }

    const fn shared_taxonomy(self) -> LossTaxonomy {
        match self {
            Self::SourceDialectUnverified => LossTaxonomy::SourceDialectUnverified,
            Self::ContainerDirectoryRecovered => LossTaxonomy::NoncanonicalSourceSyntax,
            Self::GeometryStreamUndecoded | Self::TessellationEdgesNotTransferred => {
                LossTaxonomy::GeometryNotTransferred
            }
            Self::StructureStreamUndecoded
            | Self::StructureElementUndecoded
            | Self::StructureDefinitionAttributes
            | Self::StructureOccurrenceAttributes
            | Self::StructurePropertyAttributes
            | Self::GeometryPreambleUndecoded
            | Self::TessellationPatchFields
            | Self::TessellationRecordsUndecoded => LossTaxonomy::RecordNotTyped,
            Self::StructureBoundsNotTransferred => LossTaxonomy::MetadataNotTransferred,
            Self::StructureOccurrenceUndecoded
            | Self::StructureRootAmbiguous
            | Self::StructurePlacementInvalid => LossTaxonomy::AssemblyPlacementsNotTransferred,
            Self::StructurePlacementNotSimilarity => LossTaxonomy::DecodeDiagnostic,
            Self::GeometryMemberMissing | Self::GeometryMemberUnreferenced => {
                LossTaxonomy::AssetNotTransferred
            }
            Self::AttributeRecordsUndecoded | Self::TessellationTextureCoordinates => {
                LossTaxonomy::AttributesNotTransferred
            }
            Self::AttributeAppearanceUnresolved | Self::AttributeAppearanceTail => {
                LossTaxonomy::MaterialNotTransferred
            }
            Self::AttributeAppearanceColorRejected => LossTaxonomy::AppearanceReduced,
            Self::ExactRecordUninterpreted => LossTaxonomy::RecordNotTyped,
            Self::ExactSurfaceUntyped | Self::ExactCurveUntyped => {
                LossTaxonomy::GeometryNotTransferred
            }
            Self::ExactSurfaceAsBspline | Self::ExactEndpointMismatch => {
                LossTaxonomy::DecodeDiagnostic
            }
            Self::ExactPcurveUntransferred | Self::ExactSecondaryPcurveOmitted => {
                LossTaxonomy::PcurveOmitted
            }
            Self::ExactLoopOpen => LossTaxonomy::SourceTopologyInvalid,
            Self::ExactFaceSideGauge => LossTaxonomy::TopologyGaugeSubstituted,
            Self::ExactTopologyWorkExhausted => LossTaxonomy::TopologyNotTransferred,
            Self::ExactEdgeUsesMerged => LossTaxonomy::DecodeDiagnostic,
            Self::ExactFaceUnboundedOmitted => LossTaxonomy::GeometryNotTransferred,
            Self::ExactCoedgeDegenerateOmitted => LossTaxonomy::TopologyNotTransferred,
            Self::ExactHeadBitsUnknown
            | Self::ExactEdgePartnerAssumed
            | Self::ExactShellVoidAssumed => LossTaxonomy::DecodeDiagnostic,
        }
    }

    /// What a [`LossTally`] counts under this code.
    fn counted(self) -> String {
        match self {
            Self::StructureDefinitionAttributes => {
                "typed definitions carry bytes after their name whose meaning is an open item \
                 (PVZ-04); the bytes were not transferred"
                    .to_owned()
            }
            Self::StructureOccurrenceAttributes => {
                "occurrences carry placement flags or extension bytes whose meaning is an open \
                 item (PVZ-05); the placements were transferred without them"
                    .to_owned()
            }
            Self::StructureOccurrenceUndecoded => {
                "occurrences use an undefined placement encoding and were not placed".to_owned()
            }
            Self::StructureBoundsNotTransferred => {
                "geometry elements carry bounds; the model has no definition bounds field, so the \
                 bounds were not transferred (PVZ-27)"
                    .to_owned()
            }
            Self::StructurePropertyAttributes => {
                "typed properties carry three bytes after their value whose meaning is an open \
                 item (PVZ-09); the bytes were not transferred"
                    .to_owned()
            }
            Self::GeometryPreambleUndecoded => {
                "geometry members carry the 19-byte preamble block whose fields are an open item \
                 (PVZ-11); the block was not transferred"
                    .to_owned()
            }
            Self::AttributeAppearanceTail => {
                "appearance references carry a 17-byte tail whose meaning is an open item \
                 (PVZ-12); the tails were not transferred"
                    .to_owned()
            }
            Self::TessellationPatchFields => {
                "tessellation patch headers carry face_ref, flag, and refs fields whose meaning is \
                 an open item (PVZ-14); the fields were not transferred"
                    .to_owned()
            }
            Self::TessellationTextureCoordinates => {
                "tessellation vertices carry texture coordinates; the texture binding is an open \
                 item (PVZ-17), so the coordinates were not transferred"
                    .to_owned()
            }
            Self::ExactRecordUninterpreted => {
                "exact-stream records with no settled meaning not transferred (tag 0x0a and \
                 undefined tags)"
                    .to_owned()
            }
            Self::ExactSurfaceUntyped => {
                "faces whose carrier has no neutral surface form".to_owned()
            }
            Self::ExactSurfaceAsBspline => {
                "analytic faces written as their embedded B-spline carrier".to_owned()
            }
            Self::ExactCurveUntyped => {
                "edges without a neutral curve (composite or undefined curve types)".to_owned()
            }
            Self::ExactPcurveUntransferred => "coedge pcurves not transferred".to_owned(),
            Self::ExactSecondaryPcurveOmitted => {
                "secondary pcurves in the embedded B-spline domain not written onto analytic \
                 faces"
                    .to_owned()
            }
            Self::ExactEndpointMismatch => format!(
                "faces whose pcurve images miss the edge ends by more than {ENDPOINT_TOLERANCE:e} m \
                 (PVZ-24, PVZ-42)"
            ),
            Self::ExactLoopOpen => "open loops or loop junctions that join no vertex".to_owned(),
            Self::ExactFaceSideGauge => {
                "faces whose side is a propagation gauge, or side conflicts between faces"
                    .to_owned()
            }
            Self::ExactTopologyWorkExhausted => {
                "derived topology searches stopped by the work limit".to_owned()
            }
            Self::ExactEdgeUsesMerged => {
                "edge records written as the edge of a coincident record".to_owned()
            }
            Self::ExactCoedgeDegenerateOmitted => {
                "coedges on collapsed singular edges left out of their loops".to_owned()
            }
            Self::ExactEdgePartnerAssumed => {
                "edge records coincide with more than one other record; each was joined to the \
                 nearest one"
                    .to_owned()
            }
            Self::ExactShellVoidAssumed => {
                "closed shells lie inside another closed shell; each was written as a void of it, \
                 because the stream stores no face side"
                    .to_owned()
            }
            other => format!("instances of {}", other.code()),
        }
    }

    #[must_use]
    pub(crate) fn kind(self) -> LossKind {
        NamespacedLossKind::new(NAMESPACE, self.code(), self.shared_taxonomy())
            .with_strict_floor(self.strict_floor())
            .into()
    }

    /// The strict floor `creo_view_pvz.md` states: a ZIP central directory
    /// that the reader recovers from local headers pins Warning.
    const fn strict_floor(self) -> Option<Severity> {
        match self {
            Self::ContainerDirectoryRecovered => Some(Severity::Warning),
            _ => None,
        }
    }

    #[must_use]
    pub(crate) fn note(self, message: impl Into<String>) -> LossNote {
        LossNote::new(self.kind(), message).with_severity(self.severity())
    }
}

/// Counts of the losses that repeat, one note for each code.
#[derive(Debug, Default)]
pub(crate) struct LossTally {
    counts: BTreeMap<PvzLossCode, usize>,
}

impl LossTally {
    pub(crate) fn add(&mut self, code: PvzLossCode, count: usize) {
        if count > 0 {
            *self.counts.entry(code).or_default() += count;
        }
    }

    pub(crate) fn merge(&mut self, other: &Self) {
        for (code, count) in &other.counts {
            self.add(*code, *count);
        }
    }

    /// The notes, each with `scope` before its count.
    pub(crate) fn notes<'a>(&'a self, scope: &'a str) -> impl Iterator<Item = LossNote> + 'a {
        self.counts
            .iter()
            .map(move |(code, count)| code.note(format!("{scope}{count} {}", code.counted())))
    }
}

#[cfg(test)]
mod tests {
    use super::PvzLossCode;

    #[test]
    fn code_strings_are_pinned() {
        let codes: Vec<&str> = PvzLossCode::ALL.iter().map(|c| c.code()).collect();
        assert_eq!(
            codes,
            [
                "source.dialect-unverified",
                "container.directory-recovered",
                "structure.stream-undecoded",
                "structure.element-undecoded",
                "structure.definition-attributes-undecoded",
                "structure.occurrence-attributes-undecoded",
                "structure.occurrence-undecoded",
                "structure.bounds-not-transferred",
                "structure.property-attributes-undecoded",
                "structure.root-ambiguous",
                "structure.placement-not-similarity",
                "structure.placement-invalid",
                "geometry.member-missing",
                "geometry.member-unreferenced",
                "geometry.stream-undecoded",
                "geometry.preamble-undecoded",
                "attributes.records-undecoded",
                "attributes.appearance-unresolved",
                "attributes.appearance-tail-undecoded",
                "attributes.appearance-color-rejected",
                "tessellation.patch-fields-undecoded",
                "tessellation.records-undecoded",
                "tessellation.texture-coordinates-dropped",
                "tessellation.edges-not-transferred",
                "exact.record-uninterpreted",
                "exact.surface-untyped",
                "exact.surface-as-bspline",
                "exact.curve-untyped",
                "exact.pcurve-untransferred",
                "exact.secondary-pcurve-omitted",
                "exact.endpoint-mismatch",
                "exact.loop-open",
                "exact.face-side-gauge",
                "exact.topology-work-exhausted",
                "exact.edge-uses-merged",
                "exact.face-unbounded-omitted",
                "exact.coedge-degenerate-omitted",
                "exact.head-bits-unknown",
                "exact.edge-partner-assumed",
                "exact.shell-void-assumed",
            ]
        );
    }

    /// `creo_view_pvz.md` lists the recovered central directory as the one
    /// code with a strict floor, at Warning.
    #[test]
    fn strict_floors_are_the_listed_codes() {
        use cadmpeg_ir::report::Severity;
        let floored: Vec<_> = PvzLossCode::ALL
            .iter()
            .filter_map(|code| code.kind().strict_floor().map(|floor| (code.code(), floor)))
            .collect();
        assert_eq!(
            floored,
            [("container.directory-recovered", Severity::Warning)]
        );
    }
}
