// SPDX-License-Identifier: Apache-2.0
//! Stable ZW3D transfer-loss vocabulary.

use cadmpeg_ir::report::loss::{LossKind, LossNamespace, LossNote, LossTaxonomy};

const NAMESPACE: LossNamespace<'static> = cadmpeg_ir::loss_namespace!("zw3d");

cadmpeg_ir::loss_codes! {
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Zw3dLossCode {
    ContainerNoncanonical,
    DirectoryPending,
    MetadataPending,
    PreviewPending,
    BodyScanCapped,
    BodyPending,
}
}

impl Zw3dLossCode {
    const fn descriptor(self) -> (&'static str, LossTaxonomy) {
        match self {
            Self::ContainerNoncanonical => (
                "container.noncanonical",
                LossTaxonomy::NoncanonicalSourceSyntax,
            ),
            Self::DirectoryPending => (
                "directory.decode-pending",
                LossTaxonomy::MissingGeometryStream,
            ),
            Self::MetadataPending => (
                "metadata.decode-pending",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::PreviewPending => ("preview.decode-pending", LossTaxonomy::AssetNotTransferred),
            Self::BodyScanCapped => ("body.scan-capped", LossTaxonomy::DecodeDiagnostic),
            Self::BodyPending => ("body.decode-pending", LossTaxonomy::GeometryNotTransferred),
        }
    }

    pub(crate) fn note(self, message: impl Into<String>) -> LossNote {
        let (code, taxonomy) = self.descriptor();
        LossNote::new(LossKind::namespaced(NAMESPACE, code, taxonomy), message)
    }

    #[cfg(test)]
    pub(crate) fn matches(self, note: &LossNote) -> bool {
        let (code, _) = self.descriptor();
        note.code.namespace() == "zw3d" && note.code.local_code() == code
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::Zw3dLossCode;

    #[test]
    fn loss_codes_match_contract() {
        let expected = [
            (
                Zw3dLossCode::ContainerNoncanonical,
                "container.noncanonical",
            ),
            (Zw3dLossCode::DirectoryPending, "directory.decode-pending"),
            (Zw3dLossCode::MetadataPending, "metadata.decode-pending"),
            (Zw3dLossCode::PreviewPending, "preview.decode-pending"),
            (Zw3dLossCode::BodyScanCapped, "body.scan-capped"),
            (Zw3dLossCode::BodyPending, "body.decode-pending"),
        ];
        assert_eq!(Zw3dLossCode::ALL.len(), expected.len());
        let mut seen = BTreeSet::new();
        for (variant, text) in expected {
            let note = variant.note("detail");
            assert_eq!(note.code.namespace(), "zw3d");
            assert_eq!(note.code.local_code(), text);
            assert!(variant.matches(&note));
            assert!(seen.insert(text), "duplicate loss code {text}");
        }
    }
}
