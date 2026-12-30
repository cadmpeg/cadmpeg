// SPDX-License-Identifier: Apache-2.0
//! What reading and writing an MJCF model leaves out.

use cadmpeg_ir::report::loss::{LossKind, LossNamespace, LossNote, LossTaxonomy};

const NAMESPACE: LossNamespace<'static> = cadmpeg_ir::loss_namespace!("mjcf");

cadmpeg_ir::loss_codes! {
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MjcfLossCode {
    /// The bodies, joints, and geometry of a model are not read.
    ModelDecodePending,
    /// A written model has more bodies in one another than `MuJoCo` reads.
    ModelTooDeep,
}
}

impl MjcfLossCode {
    const fn descriptor(self) -> (&'static str, LossTaxonomy) {
        match self {
            Self::ModelDecodePending => {
                ("model.decode-pending", LossTaxonomy::GeometryNotTransferred)
            }
            Self::ModelTooDeep => ("model.too-deep", LossTaxonomy::DecodeDiagnostic),
        }
    }

    pub(crate) fn note(self, message: impl Into<String>) -> LossNote {
        let (code, taxonomy) = self.descriptor();
        LossNote::new(LossKind::namespaced(NAMESPACE, code, taxonomy), message)
    }
}

#[cfg(test)]
mod tests {
    use super::MjcfLossCode;

    #[test]
    fn every_loss_code_spells_its_pinned_string() {
        let expected = [
            (MjcfLossCode::ModelDecodePending, "model.decode-pending"),
            (MjcfLossCode::ModelTooDeep, "model.too-deep"),
        ];
        assert_eq!(MjcfLossCode::ALL.len(), expected.len());
        for (variant, text) in expected {
            let note = variant.note("detail");
            assert_eq!(note.code.namespace(), "mjcf");
            assert_eq!(note.code.local_code(), text);
        }
    }
}
