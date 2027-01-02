// SPDX-License-Identifier: Apache-2.0
//! Stable W3C SVG transfer-loss vocabulary.

use cadmpeg_ir::report::loss::{LossKind, LossNamespace, LossNote, LossTaxonomy};

const NAMESPACE: LossNamespace<'static> = cadmpeg_ir::loss_namespace!("svg");

cadmpeg_ir::loss_codes! {
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SvgLossCode {
    VersionUnknown,
    UnitsAssumed,
    UnitUnresolved,
    TransformMalformed,
    PathMalformed,
    AttributeMalformed,
    GeometryDegenerate,
    OutlineCrossesItself,
    UseCycleDetected,
    UseUnresolved,
    UseExternalRef,
    UseExpansionCapped,
    WorkCapped,
    StyleNotTransferred,
    PaintServerNotTransferred,
    FilterNotTransferred,
    TextNotTransferred,
    ImageNotTransferred,
    ScriptNotTransferred,
    SyntaxNoncanonical,
}
}

impl SvgLossCode {
    const fn descriptor(self) -> (&'static str, LossTaxonomy) {
        match self {
            Self::VersionUnknown => ("version.unknown", LossTaxonomy::DecodeDiagnostic),
            Self::UnitsAssumed => ("units.assumed", LossTaxonomy::MetadataNotTransferred),
            Self::UnitUnresolved => ("units.unresolved", LossTaxonomy::DecodeDiagnostic),
            Self::TransformMalformed => (
                "transform.malformed",
                LossTaxonomy::NoncanonicalSourceSyntax,
            ),
            Self::PathMalformed => ("path.malformed", LossTaxonomy::NoncanonicalSourceSyntax),
            Self::AttributeMalformed => (
                "attribute.malformed",
                LossTaxonomy::NoncanonicalSourceSyntax,
            ),
            Self::GeometryDegenerate => ("geometry.degenerate", LossTaxonomy::DecodeDiagnostic),
            Self::OutlineCrossesItself => {
                ("outline.crosses-itself", LossTaxonomy::DecodeDiagnostic)
            }
            Self::UseCycleDetected => ("use.cycle-detected", LossTaxonomy::DecodeDiagnostic),
            Self::UseUnresolved => ("use.unresolved", LossTaxonomy::DecodeDiagnostic),
            Self::UseExternalRef => ("use.external-ref", LossTaxonomy::MetadataNotTransferred),
            Self::UseExpansionCapped => ("use.expansion-capped", LossTaxonomy::DecodeDiagnostic),
            Self::WorkCapped => ("document.scan-capped", LossTaxonomy::DecodeDiagnostic),
            Self::StyleNotTransferred => (
                "style.not-transferred",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::PaintServerNotTransferred => (
                "paint-server.not-transferred",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::FilterNotTransferred => (
                "filter.not-transferred",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::TextNotTransferred => {
                ("text.not-transferred", LossTaxonomy::GeometryNotTransferred)
            }
            Self::ImageNotTransferred => (
                "image.not-transferred",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::ScriptNotTransferred => (
                "script.not-transferred",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::SyntaxNoncanonical => (
                "syntax.noncanonical",
                LossTaxonomy::NoncanonicalSourceSyntax,
            ),
        }
    }

    pub(crate) fn note(self, message: impl Into<String>) -> LossNote {
        let (code, taxonomy) = self.descriptor();
        LossNote::new(LossKind::namespaced(NAMESPACE, code, taxonomy), message)
    }

    #[cfg(test)]
    pub(crate) fn matches(self, note: &LossNote) -> bool {
        let (code, _) = self.descriptor();
        note.code.namespace() == "svg" && note.code.local_code() == code
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::SvgLossCode;

    #[test]
    fn loss_codes_match_contract() {
        let expected = [
            (SvgLossCode::VersionUnknown, "version.unknown"),
            (SvgLossCode::UnitsAssumed, "units.assumed"),
            (SvgLossCode::UnitUnresolved, "units.unresolved"),
            (SvgLossCode::TransformMalformed, "transform.malformed"),
            (SvgLossCode::PathMalformed, "path.malformed"),
            (SvgLossCode::AttributeMalformed, "attribute.malformed"),
            (SvgLossCode::GeometryDegenerate, "geometry.degenerate"),
            (SvgLossCode::OutlineCrossesItself, "outline.crosses-itself"),
            (SvgLossCode::UseCycleDetected, "use.cycle-detected"),
            (SvgLossCode::UseUnresolved, "use.unresolved"),
            (SvgLossCode::UseExternalRef, "use.external-ref"),
            (SvgLossCode::UseExpansionCapped, "use.expansion-capped"),
            (SvgLossCode::WorkCapped, "document.scan-capped"),
            (SvgLossCode::StyleNotTransferred, "style.not-transferred"),
            (
                SvgLossCode::PaintServerNotTransferred,
                "paint-server.not-transferred",
            ),
            (SvgLossCode::FilterNotTransferred, "filter.not-transferred"),
            (SvgLossCode::TextNotTransferred, "text.not-transferred"),
            (SvgLossCode::ImageNotTransferred, "image.not-transferred"),
            (SvgLossCode::ScriptNotTransferred, "script.not-transferred"),
            (SvgLossCode::SyntaxNoncanonical, "syntax.noncanonical"),
        ];
        assert_eq!(SvgLossCode::ALL.len(), expected.len());
        let mut seen = BTreeSet::new();
        for (variant, text) in expected {
            let note = variant.note("detail");
            assert_eq!(note.code.namespace(), "svg");
            assert_eq!(note.code.local_code(), text);
            assert!(variant.matches(&note));
            assert!(seen.insert(text), "duplicate loss code {text}");
        }
    }
}
