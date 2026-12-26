// SPDX-License-Identifier: Apache-2.0
//! Stable `Vectorworks` transfer-loss vocabulary.

use cadmpeg_ir::report::loss::{LossKind, LossNamespace, LossNote, LossTaxonomy};

const NAMESPACE: LossNamespace<'static> = cadmpeg_ir::loss_namespace!("vwx");

cadmpeg_ir::loss_codes! {
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum VwxLossCode {
    ContainerNoncanonical,
    LayoutUnsupported,
    BodyUnreadable,
    BodyScanCapped,
    RecordTruncated,
    RecordTreeAnomaly,
    RecordFieldsIncomplete,
    TextureFilterColorScaled,
    VisibilityGreyedReduced,
    SymbolDefinitionMissing,
    ProductCycle,
    BodiesPending,
    ScenePending,
    ShapeHiddenSides,
    ShapeDamaged,
    StepDamaged,
    StepUnverified,
    StepMissingBody,
    StepPartial,
    StepNative,
    ConstraintUnread,
}
}

impl VwxLossCode {
    const fn descriptor(self) -> (&'static str, LossTaxonomy) {
        match self {
            Self::ContainerNoncanonical => (
                "container.noncanonical",
                LossTaxonomy::NoncanonicalSourceSyntax,
            ),
            Self::LayoutUnsupported => {
                ("layout.unsupported", LossTaxonomy::SourceDialectUnverified)
            }
            Self::BodyUnreadable => ("body.unreadable", LossTaxonomy::MissingGeometryStream),
            Self::BodyScanCapped => ("body.scan-capped", LossTaxonomy::DecodeDiagnostic),
            Self::RecordTruncated => ("record.truncated", LossTaxonomy::MissingGeometryStream),
            Self::RecordTreeAnomaly => (
                "record.tree-anomaly",
                LossTaxonomy::NoncanonicalSourceSyntax,
            ),
            Self::RecordFieldsIncomplete => (
                "record.fields-incomplete",
                LossTaxonomy::ObjectRecordsUntransferred,
            ),
            Self::TextureFilterColorScaled => (
                "texture.filter-color-scaled",
                LossTaxonomy::NoncanonicalSourceSyntax,
            ),
            Self::VisibilityGreyedReduced => (
                "visibility.greyed-reduced",
                LossTaxonomy::AttributesNotTransferred,
            ),
            Self::SymbolDefinitionMissing => (
                "symbol.definition-missing",
                LossTaxonomy::ObjectRecordsUntransferred,
            ),
            Self::ProductCycle => ("product.cycle", LossTaxonomy::NoncanonicalSourceSyntax),
            Self::BodiesPending => ("body.decode-pending", LossTaxonomy::GeometryNotTransferred),
            Self::ScenePending => (
                "scene.decode-pending",
                LossTaxonomy::ObjectRecordsUntransferred,
            ),
            Self::ShapeHiddenSides => {
                ("shape.hidden-sides", LossTaxonomy::AttributesNotTransferred)
            }
            Self::ShapeDamaged => ("shape.damaged", LossTaxonomy::MissingGeometryStream),
            Self::StepDamaged => ("step.damaged", LossTaxonomy::ObjectRecordsUntransferred),
            Self::StepUnverified => ("step.unverified", LossTaxonomy::SourceDialectUnverified),
            Self::StepMissingBody => ("step.missing-body", LossTaxonomy::MissingGeometryStream),
            Self::StepPartial => ("step.partial", LossTaxonomy::GeometryNotTransferred),
            Self::StepNative => ("step.native", LossTaxonomy::FeatureHistoryRetained),
            Self::ConstraintUnread => ("constraint.unread", LossTaxonomy::FeatureHistoryRetained),
        }
    }

    pub(crate) fn note(self, message: impl Into<String>) -> LossNote {
        let (code, taxonomy) = self.descriptor();
        LossNote::new(LossKind::namespaced(NAMESPACE, code, taxonomy), message)
    }

    #[cfg(test)]
    pub(crate) fn matches(self, note: &LossNote) -> bool {
        let (code, _) = self.descriptor();
        note.code.namespace() == "vwx" && note.code.local_code() == code
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::VwxLossCode;

    #[test]
    fn loss_codes_match_contract() {
        let expected = [
            (VwxLossCode::ContainerNoncanonical, "container.noncanonical"),
            (VwxLossCode::LayoutUnsupported, "layout.unsupported"),
            (VwxLossCode::BodyUnreadable, "body.unreadable"),
            (VwxLossCode::BodyScanCapped, "body.scan-capped"),
            (VwxLossCode::RecordTruncated, "record.truncated"),
            (VwxLossCode::RecordTreeAnomaly, "record.tree-anomaly"),
            (
                VwxLossCode::RecordFieldsIncomplete,
                "record.fields-incomplete",
            ),
            (
                VwxLossCode::TextureFilterColorScaled,
                "texture.filter-color-scaled",
            ),
            (
                VwxLossCode::VisibilityGreyedReduced,
                "visibility.greyed-reduced",
            ),
            (
                VwxLossCode::SymbolDefinitionMissing,
                "symbol.definition-missing",
            ),
            (VwxLossCode::ProductCycle, "product.cycle"),
            (VwxLossCode::BodiesPending, "body.decode-pending"),
            (VwxLossCode::ScenePending, "scene.decode-pending"),
            (VwxLossCode::ShapeHiddenSides, "shape.hidden-sides"),
            (VwxLossCode::ShapeDamaged, "shape.damaged"),
            (VwxLossCode::StepDamaged, "step.damaged"),
            (VwxLossCode::StepUnverified, "step.unverified"),
            (VwxLossCode::StepMissingBody, "step.missing-body"),
            (VwxLossCode::StepPartial, "step.partial"),
            (VwxLossCode::StepNative, "step.native"),
            (VwxLossCode::ConstraintUnread, "constraint.unread"),
        ];
        assert_eq!(VwxLossCode::ALL.len(), expected.len());
        let mut seen = BTreeSet::new();
        for (variant, text) in expected {
            let note = variant.note("detail");
            assert_eq!(note.code.namespace(), "vwx");
            assert_eq!(note.code.local_code(), text);
            assert!(variant.matches(&note));
            assert!(seen.insert(text), "duplicate loss code {text}");
        }
    }
}
