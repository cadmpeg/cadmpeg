// SPDX-License-Identifier: Apache-2.0
//! Stable IDF (`.emn`, `.emp`) transfer-loss vocabulary.

use cadmpeg_ir::report::loss::{LossKind, LossNamespace, LossNote, LossTaxonomy};

const NAMESPACE: LossNamespace<'static> = cadmpeg_ir::loss_namespace!("idf");

cadmpeg_ir::loss_codes! {
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum IdfLossCode {
    ContainerNoncanonical,
    HeaderUnknownVersion,
    SectionUnknown,
    BodyScanCapped,
    ExtrusionPending,
    EcadConstraintsUnmodeled,
    HolesMetadataUnmodeled,
    ExternalLibraryUnresolved,
    NotesPending,
}
}

impl IdfLossCode {
    const fn descriptor(self) -> (&'static str, LossTaxonomy) {
        match self {
            Self::ContainerNoncanonical => (
                "container.noncanonical",
                LossTaxonomy::NoncanonicalSourceSyntax,
            ),
            Self::HeaderUnknownVersion => (
                "header.unknown-version",
                LossTaxonomy::SourceDialectUnverified,
            ),
            Self::SectionUnknown => ("section.unknown", LossTaxonomy::RecordNotTyped),
            Self::BodyScanCapped => ("body.scan-capped", LossTaxonomy::DecodeDiagnostic),
            Self::ExtrusionPending => (
                "body.extrusion-pending",
                LossTaxonomy::GeometryNotTransferred,
            ),
            Self::EcadConstraintsUnmodeled => (
                "ecad.constraints-unmodeled",
                LossTaxonomy::AttributesNotTransferred,
            ),
            Self::HolesMetadataUnmodeled => (
                "holes.ecad-attributes-unmodeled",
                LossTaxonomy::AttributesNotTransferred,
            ),
            Self::ExternalLibraryUnresolved => (
                "library.external-unresolved",
                LossTaxonomy::AssemblyComponentsExternal,
            ),
            Self::NotesPending => ("notes.decode-pending", LossTaxonomy::MetadataNotTransferred),
        }
    }

    pub(crate) fn note(self, message: impl Into<String>) -> LossNote {
        let (code, taxonomy) = self.descriptor();
        LossNote::new(LossKind::namespaced(NAMESPACE, code, taxonomy), message)
    }

    #[cfg(test)]
    pub(crate) fn matches(self, note: &LossNote) -> bool {
        let (code, _) = self.descriptor();
        note.code.namespace() == "idf" && note.code.local_code() == code
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::IdfLossCode;

    #[test]
    fn loss_codes_match_contract() {
        let expected = [
            (IdfLossCode::ContainerNoncanonical, "container.noncanonical"),
            (IdfLossCode::HeaderUnknownVersion, "header.unknown-version"),
            (IdfLossCode::SectionUnknown, "section.unknown"),
            (IdfLossCode::BodyScanCapped, "body.scan-capped"),
            (IdfLossCode::ExtrusionPending, "body.extrusion-pending"),
            (
                IdfLossCode::EcadConstraintsUnmodeled,
                "ecad.constraints-unmodeled",
            ),
            (
                IdfLossCode::HolesMetadataUnmodeled,
                "holes.ecad-attributes-unmodeled",
            ),
            (
                IdfLossCode::ExternalLibraryUnresolved,
                "library.external-unresolved",
            ),
            (IdfLossCode::NotesPending, "notes.decode-pending"),
        ];
        assert_eq!(IdfLossCode::ALL.len(), expected.len());
        let mut seen = BTreeSet::new();
        for (variant, text) in expected {
            let note = variant.note("detail");
            assert_eq!(note.code.namespace(), "idf");
            assert_eq!(note.code.local_code(), text);
            assert!(variant.matches(&note));
            assert!(seen.insert(text), "duplicate loss code {text}");
        }
    }
}
