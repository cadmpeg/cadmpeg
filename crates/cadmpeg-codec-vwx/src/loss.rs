// SPDX-License-Identifier: Apache-2.0
//! Stable `Vectorworks` transfer-loss vocabulary.

use cadmpeg_ir::report::loss::{
    LossKind, LossNamespace, LossNote, LossTaxonomy, NamespacedLossKind,
};
use cadmpeg_ir::report::Severity;

const NAMESPACE: LossNamespace<'static> = cadmpeg_ir::loss_namespace!("vwx");

cadmpeg_ir::loss_codes! {
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum VwxLossCode {
    ContainerNoncanonical,
    TextReplaced,
    LayoutUnsupported,
    BodyUnreadable,
    BodyScanCapped,
    RecordTruncated,
    RecordTreeAnomaly,
    RecordFieldsIncomplete,
    TextureFilterColorScaled,
    VisibilityGreyedReduced,
    PaletteColorUnresolved,
    AppearanceOpacityUnread,
    SymbolDefinitionMissing,
    ProductCycle,
    SolidBodyUnreadable,
    SolidBodyPartial,
    SolidCacheMissing,
    BodiesPending,
    ScenePending,
    ShapeHiddenSides,
    ShapeDamaged,
    ShapeUnverified,
    StepDamaged,
    StepUnverified,
    StepMissingBody,
    StepPartial,
    StepNative,
    ConstraintUnread,
    PreviewUnavailable,
    ViewportCurvesPending,
    TextUnavailable,
    TextStylePartial,
    DimensionPartial,
    CalloutPartial,
    SavedViewsNative,
    StylesNative,
    WorksheetsNative,
    ThumbnailsSkipped,
    ImageBudgetExceeded,
    RecordDamaged,
}
}

impl VwxLossCode {
    const fn descriptor(self) -> (&'static str, LossTaxonomy) {
        match self {
            Self::ContainerNoncanonical => (
                "container.noncanonical",
                LossTaxonomy::NoncanonicalSourceSyntax,
            ),
            Self::TextReplaced => ("text.replaced", LossTaxonomy::MetadataNotTransferred),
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
            Self::PaletteColorUnresolved => (
                "appearance.palette-color-unresolved",
                LossTaxonomy::AppearanceReduced,
            ),
            Self::AppearanceOpacityUnread => {
                ("appearance.opacity-unread", LossTaxonomy::AppearanceReduced)
            }
            Self::SymbolDefinitionMissing => (
                "symbol.definition-missing",
                LossTaxonomy::ObjectRecordsUntransferred,
            ),
            Self::ProductCycle => ("product.cycle", LossTaxonomy::NoncanonicalSourceSyntax),
            Self::SolidBodyUnreadable => {
                ("solid.body-unreadable", LossTaxonomy::MissingGeometryStream)
            }
            Self::SolidBodyPartial => ("solid.body-partial", LossTaxonomy::DecodeDiagnostic),
            Self::SolidCacheMissing => {
                ("solid.cache-missing", LossTaxonomy::GeometryNotTransferred)
            }
            Self::BodiesPending => ("body.decode-pending", LossTaxonomy::GeometryNotTransferred),
            Self::ScenePending => (
                "scene.decode-pending",
                LossTaxonomy::ObjectRecordsUntransferred,
            ),
            Self::ShapeHiddenSides => {
                ("shape.hidden-sides", LossTaxonomy::AttributesNotTransferred)
            }
            Self::ShapeDamaged => ("shape.damaged", LossTaxonomy::MissingGeometryStream),
            Self::ShapeUnverified => ("shape.unverified", LossTaxonomy::SourceDialectUnverified),
            Self::StepDamaged => ("step.damaged", LossTaxonomy::ObjectRecordsUntransferred),
            Self::StepUnverified => ("step.unverified", LossTaxonomy::SourceDialectUnverified),
            Self::StepMissingBody => ("step.missing-body", LossTaxonomy::MissingGeometryStream),
            Self::StepPartial => ("step.partial", LossTaxonomy::GeometryNotTransferred),
            Self::StepNative => ("step.native", LossTaxonomy::FeatureHistoryRetained),
            Self::ConstraintUnread => ("constraint.unread", LossTaxonomy::FeatureHistoryRetained),
            Self::PreviewUnavailable => (
                "preview.unavailable",
                LossTaxonomy::ObjectRecordsUntransferred,
            ),
            Self::ViewportCurvesPending => (
                "viewport.curves-pending",
                LossTaxonomy::GeometryNotTransferred,
            ),
            Self::TextUnavailable => ("text.unavailable", LossTaxonomy::ObjectRecordsUntransferred),
            Self::TextStylePartial => (
                "text.style-partial",
                LossTaxonomy::ObjectRecordsUntransferred,
            ),
            Self::DimensionPartial => (
                "dimension.partial",
                LossTaxonomy::ObjectRecordsUntransferred,
            ),
            Self::CalloutPartial => ("callout.partial", LossTaxonomy::ObjectRecordsUntransferred),
            Self::SavedViewsNative => (
                "saved-views.native",
                LossTaxonomy::ObjectRecordsUntransferred,
            ),
            Self::StylesNative => ("styles.native", LossTaxonomy::ObjectRecordsUntransferred),
            Self::WorksheetsNative => (
                "worksheets.native",
                LossTaxonomy::ObjectRecordsUntransferred,
            ),
            Self::ThumbnailsSkipped => (
                "thumbnails.skipped",
                LossTaxonomy::ObjectRecordsUntransferred,
            ),
            Self::ImageBudgetExceeded => (
                "image.budget-exceeded",
                LossTaxonomy::ObjectRecordsUntransferred,
            ),
            Self::RecordDamaged => ("record.damaged", LossTaxonomy::DecodeDiagnostic),
        }
    }

    pub(crate) fn note(self, message: impl Into<String>) -> LossNote {
        let (code, taxonomy) = self.descriptor();
        // A recovered container deviation is malformed input (CADIR §3.2).
        let floor = matches!(self, Self::ContainerNoncanonical).then_some(Severity::Warning);
        let kind = NamespacedLossKind::new(NAMESPACE, code, taxonomy).with_strict_floor(floor);
        LossNote::new(LossKind::from(kind), message)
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
            (VwxLossCode::TextReplaced, "text.replaced"),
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
                VwxLossCode::PaletteColorUnresolved,
                "appearance.palette-color-unresolved",
            ),
            (
                VwxLossCode::AppearanceOpacityUnread,
                "appearance.opacity-unread",
            ),
            (
                VwxLossCode::SymbolDefinitionMissing,
                "symbol.definition-missing",
            ),
            (VwxLossCode::ProductCycle, "product.cycle"),
            (VwxLossCode::SolidBodyUnreadable, "solid.body-unreadable"),
            (VwxLossCode::SolidBodyPartial, "solid.body-partial"),
            (VwxLossCode::SolidCacheMissing, "solid.cache-missing"),
            (VwxLossCode::BodiesPending, "body.decode-pending"),
            (VwxLossCode::ScenePending, "scene.decode-pending"),
            (VwxLossCode::ShapeHiddenSides, "shape.hidden-sides"),
            (VwxLossCode::ShapeDamaged, "shape.damaged"),
            (VwxLossCode::ShapeUnverified, "shape.unverified"),
            (VwxLossCode::StepDamaged, "step.damaged"),
            (VwxLossCode::StepUnverified, "step.unverified"),
            (VwxLossCode::StepMissingBody, "step.missing-body"),
            (VwxLossCode::StepPartial, "step.partial"),
            (VwxLossCode::StepNative, "step.native"),
            (VwxLossCode::ConstraintUnread, "constraint.unread"),
            (VwxLossCode::PreviewUnavailable, "preview.unavailable"),
            (
                VwxLossCode::ViewportCurvesPending,
                "viewport.curves-pending",
            ),
            (VwxLossCode::TextUnavailable, "text.unavailable"),
            (VwxLossCode::TextStylePartial, "text.style-partial"),
            (VwxLossCode::DimensionPartial, "dimension.partial"),
            (VwxLossCode::CalloutPartial, "callout.partial"),
            (VwxLossCode::SavedViewsNative, "saved-views.native"),
            (VwxLossCode::StylesNative, "styles.native"),
            (VwxLossCode::WorksheetsNative, "worksheets.native"),
            (VwxLossCode::ThumbnailsSkipped, "thumbnails.skipped"),
            (VwxLossCode::ImageBudgetExceeded, "image.budget-exceeded"),
            (VwxLossCode::RecordDamaged, "record.damaged"),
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
