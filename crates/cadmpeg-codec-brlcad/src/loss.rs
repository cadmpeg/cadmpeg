// SPDX-License-Identifier: Apache-2.0
//! Stable BRL-CAD transfer-loss vocabulary.

use cadmpeg_ir::report::loss::{LossKind, LossNamespace, LossNote, LossTaxonomy};

const NAMESPACE: LossNamespace<'static> = cadmpeg_ir::loss_namespace!("brlcad");

cadmpeg_ir::loss_codes! {
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BrlcadLossCode {
    ContainerTruncated,
    ContainerMalformed,
    ScanCapped,
    CompressionUnsupported,
    AttributesUnreadable,
    AttributesOpaque,
    CsgPrimitivePending,
    CsgBooleanUnlowered,
    BrepPending,
    BotUnreadable,
    BotPlateThicknessUnlowered,
    CombinationUnreadable,
    CombinationReferenceUnresolved,
    CombinationCycleBroken,
    BinaryObjectPending,
    V4BodyPending,
    UnitsUnrecognized,
}
}

impl BrlcadLossCode {
    const fn descriptor(self) -> (&'static str, LossTaxonomy) {
        match self {
            Self::ContainerTruncated => ("container.truncated", LossTaxonomy::DecodeDiagnostic),
            Self::ContainerMalformed => ("container.malformed", LossTaxonomy::DecodeDiagnostic),
            Self::ScanCapped => ("container.scan-capped", LossTaxonomy::DecodeDiagnostic),
            Self::CompressionUnsupported => (
                "compression.unsupported",
                LossTaxonomy::MissingGeometryStream,
            ),
            Self::AttributesUnreadable => (
                "attributes.unreadable",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::AttributesOpaque => (
                "attributes.opaque-unlowered",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::CsgPrimitivePending => (
                "csg.primitive-decode-pending",
                LossTaxonomy::GeometryNotTransferred,
            ),
            Self::CsgBooleanUnlowered => (
                "csg.boolean-unlowered",
                LossTaxonomy::GeometryNotTransferred,
            ),
            Self::BrepPending => ("brep.decode-pending", LossTaxonomy::GeometryNotTransferred),
            Self::BotUnreadable => ("bot.unreadable", LossTaxonomy::GeometryNotTransferred),
            Self::BotPlateThicknessUnlowered => (
                "bot.plate-thickness-unlowered",
                LossTaxonomy::GeometryNotTransferred,
            ),
            Self::CombinationUnreadable => {
                ("combination.unreadable", LossTaxonomy::DecodeDiagnostic)
            }
            Self::CombinationReferenceUnresolved => (
                "combination.reference-unresolved",
                LossTaxonomy::DecodeDiagnostic,
            ),
            Self::CombinationCycleBroken => {
                ("combination.cycle-broken", LossTaxonomy::DecodeDiagnostic)
            }
            Self::BinaryObjectPending => (
                "binary-object.decode-pending",
                LossTaxonomy::ObjectRecordsUntransferred,
            ),
            Self::V4BodyPending => (
                "v4.body-decode-pending",
                LossTaxonomy::GeometryNotTransferred,
            ),
            Self::UnitsUnrecognized => ("units.unrecognized", LossTaxonomy::DecodeDiagnostic),
        }
    }

    pub(crate) fn note(self, message: impl Into<String>) -> LossNote {
        let (code, taxonomy) = self.descriptor();
        LossNote::new(LossKind::namespaced(NAMESPACE, code, taxonomy), message)
    }

    #[cfg(test)]
    pub(crate) fn matches(self, note: &LossNote) -> bool {
        let (code, _) = self.descriptor();
        note.code.namespace() == "brlcad" && note.code.local_code() == code
    }
}
