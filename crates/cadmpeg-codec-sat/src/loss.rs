// SPDX-License-Identifier: Apache-2.0
//! Stable loss vocabulary for SAT/ASM stream decoding.
//!
//! Every fallback, approximation, and drop the decoder reports carries a
//! stable machine-readable code from [`SatLossCode`]. Codes are the gating
//! surface: harness oracles and downstream tooling key on them, never on the
//! human-readable message text, so a reworded message is not a contract change
//! and a new drop path without a code does not compile.
//!
//! [`SatLossCode::note`] is the single practical construction path for a
//! decode-time [`LossNote`] in this crate: it fixes the loss category and
//! severity from the code so the two cannot drift apart across sites, and it
//! leaves only the per-instance message to the caller.
//!
use cadmpeg_ir::report::{
    loss::{LossKind, LossNamespace, LossNote, LossTaxonomy, NamespacedLossKind},
    Severity,
};

const NAMESPACE: LossNamespace<'static> = cadmpeg_ir::loss_namespace!("sat");

cadmpeg_ir::loss_codes! {
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum SatLossCode {
    GeometryFramedWithoutCarriers,
    GeometryProceduralSurfaceUntyped,
    GeometryProceduralSurfaceFieldsUnprojected,
    GeometryBlendSupportPartial,
    GeometryUseCurveIntervalInvalid,
    GeometryProceduralCurveUndecoded,
    GeometryProceduralCurveApproximated,
    GeometryPcurveUndecoded,
    GeometryHelixAxisAssumed,
    GeometryTolerantCoedgeExtensionUnsettled,
    GeometryTolerantCoedgeExtensionTailUnread,
    GeometrySupportChartUnresolved,
    VertexToleranceUnresolved,
    EdgeToleranceUnresolved,
    TopologyShellUnprojected,
    TopologyFaceBoundaryUnstated,
    TopologyFacesNotEmitted,
    TopologyWireOwnerUnprojected,
    SourceRecordNameUnresolved,
    SourceRecordExtensionsUnprojected,
    HeaderToleranceUnresolved,
    HeaderMetadataNoncanonical,
    HeaderLengthUnitUnresolved,
    FramingTerminatorMissing,
    FramingRecordsUnread,
    SourceDialectUnverified,
    SourceConcatenatedStreamsRecovered,
    SourceStreamLayoutUnprojected,
}
}

impl SatLossCode {
    #[must_use]
    const fn code(self) -> &'static str {
        match self {
            Self::GeometryFramedWithoutCarriers => "geometry.framed-without-carriers",
            Self::GeometryProceduralSurfaceUntyped => "geometry.procedural-surface-untyped",
            Self::GeometryProceduralSurfaceFieldsUnprojected => {
                "geometry.procedural-surface-fields-unprojected"
            }
            Self::GeometryBlendSupportPartial => "geometry.blend-support-partial",
            Self::GeometryUseCurveIntervalInvalid => "geometry.use-curve-interval-invalid",
            Self::GeometryProceduralCurveUndecoded => "geometry.procedural-curve-undecoded",
            Self::GeometryProceduralCurveApproximated => "geometry.procedural-curve-approximated",
            Self::GeometryPcurveUndecoded => "geometry.pcurve-undecoded",
            Self::GeometryHelixAxisAssumed => "geometry.helix-axis-assumed",
            Self::GeometryTolerantCoedgeExtensionUnsettled => {
                "geometry.tolerant-coedge-extension-unsettled"
            }
            Self::GeometryTolerantCoedgeExtensionTailUnread => {
                "geometry.tolerant-coedge-extension-tail-unread"
            }
            Self::GeometrySupportChartUnresolved => "geometry.support-chart-unresolved",
            Self::VertexToleranceUnresolved => "vertex.tolerance-unresolved",
            Self::EdgeToleranceUnresolved => "edge.tolerance-unresolved",
            Self::TopologyShellUnprojected => "topology.shell-unprojected",
            Self::TopologyFaceBoundaryUnstated => "topology.face-boundary-unstated",
            Self::TopologyFacesNotEmitted => "topology.faces-not-emitted",
            Self::TopologyWireOwnerUnprojected => "topology.wire-owner-unprojected",
            Self::SourceRecordNameUnresolved => "source.record-name-unresolved",
            Self::SourceRecordExtensionsUnprojected => "source.record-extensions-unprojected",
            Self::HeaderToleranceUnresolved => "header.tolerance-unresolved",
            Self::HeaderMetadataNoncanonical => "header.metadata-noncanonical",
            Self::HeaderLengthUnitUnresolved => "header.length-unit-unresolved",
            Self::FramingTerminatorMissing => "framing.terminator-missing",
            Self::FramingRecordsUnread => "framing.records-unread",
            Self::SourceDialectUnverified => "source.kernel-dialect-unverified",
            Self::SourceConcatenatedStreamsRecovered => "source.concatenated-streams-recovered",
            Self::SourceStreamLayoutUnprojected => "source.stream-layout-unprojected",
        }
    }

    #[must_use]
    const fn severity(self) -> Severity {
        match self {
            Self::GeometryFramedWithoutCarriers => Severity::Blocking,
            Self::TopologyFacesNotEmitted => Severity::Error,
            Self::GeometryProceduralSurfaceUntyped
            | Self::GeometryProceduralSurfaceFieldsUnprojected
            | Self::GeometryBlendSupportPartial
            | Self::GeometryUseCurveIntervalInvalid
            | Self::GeometryProceduralCurveUndecoded
            | Self::GeometryProceduralCurveApproximated
            | Self::GeometryPcurveUndecoded
            | Self::GeometryHelixAxisAssumed
            | Self::GeometryTolerantCoedgeExtensionUnsettled
            | Self::GeometryTolerantCoedgeExtensionTailUnread
            | Self::GeometrySupportChartUnresolved
            | Self::EdgeToleranceUnresolved
            | Self::VertexToleranceUnresolved
            | Self::TopologyShellUnprojected
            | Self::TopologyFaceBoundaryUnstated
            | Self::TopologyWireOwnerUnprojected
            | Self::SourceRecordNameUnresolved
            | Self::SourceRecordExtensionsUnprojected
            | Self::HeaderToleranceUnresolved
            | Self::HeaderMetadataNoncanonical
            | Self::HeaderLengthUnitUnresolved
            | Self::FramingTerminatorMissing
            | Self::FramingRecordsUnread
            | Self::SourceDialectUnverified
            | Self::SourceConcatenatedStreamsRecovered
            | Self::SourceStreamLayoutUnprojected => Severity::Warning,
        }
    }

    const fn shared_taxonomy(self) -> LossTaxonomy {
        match self {
            Self::GeometryFramedWithoutCarriers
            | Self::GeometryProceduralSurfaceUntyped
            | Self::GeometryProceduralSurfaceFieldsUnprojected
            | Self::HeaderToleranceUnresolved
            | Self::GeometryUseCurveIntervalInvalid
            | Self::GeometryPcurveUndecoded
            | Self::GeometrySupportChartUnresolved
            | Self::EdgeToleranceUnresolved
            | Self::VertexToleranceUnresolved
            | Self::TopologyWireOwnerUnprojected
            | Self::HeaderLengthUnitUnresolved
            | Self::FramingRecordsUnread
            | Self::SourceStreamLayoutUnprojected => LossTaxonomy::GeometryNotTransferred,
            Self::GeometryBlendSupportPartial
            | Self::GeometryProceduralCurveUndecoded
            | Self::GeometryProceduralCurveApproximated => LossTaxonomy::ProceduralReduced,
            Self::GeometryHelixAxisAssumed
            | Self::GeometryTolerantCoedgeExtensionUnsettled
            | Self::GeometryTolerantCoedgeExtensionTailUnread => LossTaxonomy::DecodeDiagnostic,
            Self::SourceDialectUnverified => LossTaxonomy::SourceDialectUnverified,
            Self::TopologyShellUnprojected
            | Self::TopologyFaceBoundaryUnstated
            | Self::TopologyFacesNotEmitted => LossTaxonomy::TopologyNotTransferred,
            Self::SourceRecordExtensionsUnprojected => LossTaxonomy::GeometryNotTransferred,
            Self::SourceConcatenatedStreamsRecovered
            | Self::HeaderMetadataNoncanonical
            | Self::FramingTerminatorMissing
            | Self::SourceRecordNameUnresolved => LossTaxonomy::NoncanonicalSourceSyntax,
        }
    }

    /// The strict floor `asm.md` §7.3 states: a stream read past its absent
    /// terminator line breaks the text format and keeps its records, so its
    /// code pins Warning.
    const fn strict_floor(self) -> Option<Severity> {
        match self {
            Self::FramingTerminatorMissing => Some(Severity::Warning),
            _ => None,
        }
    }

    #[must_use]
    pub(crate) fn kind(self) -> LossKind {
        NamespacedLossKind::new(NAMESPACE, self.code(), self.shared_taxonomy())
            .with_strict_floor(self.strict_floor())
            .into()
    }

    #[must_use]
    pub(crate) fn note(self, message: impl Into<String>) -> LossNote {
        LossNote::new(self.kind(), message).with_severity(self.severity())
    }
}

pub(crate) fn text_stream_losses<'a>(
    diagnostics: impl IntoIterator<Item = &'a cadmpeg_asm::sat::StreamDiagnostic>,
    unread_layout_offset: Option<usize>,
    losses: &mut Vec<LossNote>,
) {
    use cadmpeg_asm::sat::StreamDiagnosticKind;
    for diagnostic in diagnostics {
        let code = match diagnostic.kind {
            StreamDiagnosticKind::Metadata => SatLossCode::HeaderMetadataNoncanonical,
            StreamDiagnosticKind::Tolerance => SatLossCode::HeaderToleranceUnresolved,
            StreamDiagnosticKind::Units => SatLossCode::HeaderLengthUnitUnresolved,
            StreamDiagnosticKind::Terminator => SatLossCode::FramingTerminatorMissing,
            StreamDiagnosticKind::Unread
                if unread_layout_offset == Some(diagnostic.error.offset) =>
            {
                SatLossCode::SourceStreamLayoutUnprojected
            }
            StreamDiagnosticKind::Unread => SatLossCode::FramingRecordsUnread,
        };
        let message = format!(
            "byte {}: {}; independent records retained",
            diagnostic.error.offset, diagnostic.error.reason
        );
        losses.push(
            code.note(message)
                .with_provenance(cadmpeg_ir::SourceProvenance::root(
                    "sat",
                    cadmpeg_core::decode::u64_from_index(diagnostic.error.offset),
                )),
        );
    }
}

pub(crate) fn binary_header_losses(
    header: &cadmpeg_asm::kernel_header::KernelHeader,
    losses: &mut Vec<LossNote>,
) {
    binary_header_field_losses(&header.diagnostics().unreadable_fields, losses);
}

pub(crate) fn binary_header_field_losses(fields: &[&'static str], losses: &mut Vec<LossNote>) {
    for &field in fields {
        losses.push(SatLossCode::HeaderMetadataNoncanonical.note(format!(
            "binary header {field} is unreadable; independent records retained"
        )));
    }
}

#[cfg(test)]
mod tests {
    use super::SatLossCode;
    use cadmpeg_ir::report::Severity;

    #[test]
    fn code_strings_are_pinned() {
        let codes: Vec<&str> = SatLossCode::ALL.iter().map(|c| c.code()).collect();
        assert_eq!(
            codes,
            [
                "geometry.framed-without-carriers",
                "geometry.procedural-surface-untyped",
                "geometry.procedural-surface-fields-unprojected",
                "geometry.blend-support-partial",
                "geometry.use-curve-interval-invalid",
                "geometry.procedural-curve-undecoded",
                "geometry.procedural-curve-approximated",
                "geometry.pcurve-undecoded",
                "geometry.helix-axis-assumed",
                "geometry.tolerant-coedge-extension-unsettled",
                "geometry.tolerant-coedge-extension-tail-unread",
                "geometry.support-chart-unresolved",
                "vertex.tolerance-unresolved",
                "edge.tolerance-unresolved",
                "topology.shell-unprojected",
                "topology.face-boundary-unstated",
                "topology.faces-not-emitted",
                "topology.wire-owner-unprojected",
                "source.record-name-unresolved",
                "source.record-extensions-unprojected",
                "header.tolerance-unresolved",
                "header.metadata-noncanonical",
                "header.length-unit-unresolved",
                "framing.terminator-missing",
                "framing.records-unread",
                "source.kernel-dialect-unverified",
                "source.concatenated-streams-recovered",
                "source.stream-layout-unprojected",
            ]
        );
    }

    /// `asm.md` §7.3 states strict floor Warning for a stream read past its
    /// absent terminator line, and no other SAT code has one, so a pinned
    /// decode refuses that code alone.
    #[test]
    fn only_the_missing_terminator_pins_a_strict_floor() {
        use cadmpeg_ir::report::strictness::Strictness;
        let pinned = Strictness {
            pinned: true,
            ..Strictness::default()
        };
        for code in SatLossCode::ALL {
            let floored = *code == SatLossCode::FramingTerminatorMissing;
            let expected = floored.then_some(Severity::Warning);
            assert_eq!(code.kind().strict_floor(), expected, "{}", code.code());
            assert_eq!(
                pinned.refuses(&code.note("x"), false),
                floored,
                "{}",
                code.code()
            );
        }
    }
}
