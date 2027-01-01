// SPDX-License-Identifier: Apache-2.0
//! Stable Autodesk Revit transfer-loss vocabulary.

use cadmpeg_ir::report::loss::{
    LossKind, LossNamespace, LossNote, LossTaxonomy, NamespacedLossKind,
};
use cadmpeg_ir::report::Severity;

const NAMESPACE: LossNamespace<'static> = cadmpeg_ir::loss_namespace!("rvt");

cadmpeg_ir::loss_codes! {
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RvtLossCode {
    ContainerNoncanonical,
    BasicFileInfoUnreadable,
    PartAtomUnreadable,
    TransmissionDataUnreadable,
    PreviewUnreadable,
    GlobalTablesPending,
    PartitionsPending,
    ExternalReferencesPending,
    PageLayoutInvalid,
    MemberChecksumMismatch,
    MemberInflateFailed,
    SchemaUnreadable,
    HistoryUnreadable,
    ElemTableUnreadable,
    IncrementTableUnreadable,
    EsCatalogUnreadable,
    PartitionUnreadable,
    RecordMalformed,
    RecordUnconsumedBytes,
    RecordBudgetExceeded,
    ClassUnread,
    DanglingElementRef,
    EmbeddedFamilyUnreadable,
    ContentsUnreadable,
    PartitionTableUnreadable,
    ContentDocumentsUnreadable,
    ExtensionMismatch,
    GeometryMissing,
    SurfaceUnsupported,
    CurveUnsupported,
    MeshUnsupported,
    SolidMalformed,
    FaceBoundaryUnstated,
    FaceRegionsDropped,
    FormUnreadable,
    FormFormulaUnsupported,
    FormRebuildSkipped,
    FormRebuildMismatch,
    PlacementTransformInvalid,
    PlacementUnresolvedRef,
    PlacementCycleDetected,
    DesignOptionUnresolved,
    WorksetTableUnreadable,
    SiteLocationInvalid,
    PlacementClassPartial,
    BuildingBodyDerived,
    BuildingGeometryMissing,
    MaterialUnreadable,
    AppearanceAssetUnreadable,
    MaterialValueClamped,
    TextReplaced,
    ExternalTextureMissing,
    ParameterUnresolved,
    UnitsLegacyLayout,
    SettingsRecordsOmitted,
    GridGeometryUnreadable,
    ScheduleContentPartial,
    ImportDrawingGeometryPending,
    MediaAssetUnresolved,
    AnnotationGeometryPending,
}
}

impl RvtLossCode {
    const fn descriptor(self) -> (&'static str, LossTaxonomy) {
        match self {
            Self::ContainerNoncanonical => (
                "container.noncanonical",
                LossTaxonomy::NoncanonicalSourceSyntax,
            ),
            Self::BasicFileInfoUnreadable => (
                "basic-file-info.unreadable",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::PartAtomUnreadable => {
                ("part-atom.unreadable", LossTaxonomy::MetadataNotTransferred)
            }
            Self::TransmissionDataUnreadable => (
                "transmission-data.unreadable",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::PreviewUnreadable => ("preview.unreadable", LossTaxonomy::MetadataNotTransferred),
            Self::GlobalTablesPending => (
                "global.decode-pending",
                LossTaxonomy::ObjectRecordsUntransferred,
            ),
            Self::PartitionsPending => (
                "partitions.decode-pending",
                LossTaxonomy::GeometryNotTransferred,
            ),
            Self::ExternalReferencesPending => (
                "references.decode-pending",
                LossTaxonomy::AssemblyComponentsExternal,
            ),
            Self::PageLayoutInvalid => (
                "pages.layout-invalid",
                LossTaxonomy::NoncanonicalSourceSyntax,
            ),
            Self::MemberChecksumMismatch => (
                "member.checksum-mismatch",
                LossTaxonomy::NoncanonicalSourceSyntax,
            ),
            Self::MemberInflateFailed => (
                "member.inflate-failed",
                LossTaxonomy::ObjectRecordsUntransferred,
            ),
            Self::SchemaUnreadable => (
                "schema.unreadable",
                LossTaxonomy::ObjectRecordsUntransferred,
            ),
            Self::HistoryUnreadable => (
                "history.unreadable",
                LossTaxonomy::ObjectRecordsUntransferred,
            ),
            Self::ElemTableUnreadable => (
                "elem-table.unreadable",
                LossTaxonomy::ObjectRecordsUntransferred,
            ),
            Self::IncrementTableUnreadable => (
                "increment-table.unreadable",
                LossTaxonomy::ObjectRecordsUntransferred,
            ),
            Self::EsCatalogUnreadable => (
                "es-catalog.unreadable",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::PartitionUnreadable => (
                "partition.unreadable",
                LossTaxonomy::ObjectRecordsUntransferred,
            ),
            Self::RecordMalformed => ("record.malformed", LossTaxonomy::ObjectRecordsUntransferred),
            Self::RecordUnconsumedBytes => (
                "record.unconsumed-bytes",
                LossTaxonomy::NoncanonicalSourceSyntax,
            ),
            Self::RecordBudgetExceeded => (
                "record.budget-exceeded",
                LossTaxonomy::ObjectRecordsUntransferred,
            ),
            Self::ClassUnread => ("class.unread", LossTaxonomy::ObjectRecordsUntransferred),
            Self::DanglingElementRef => (
                "element.dangling-ref",
                LossTaxonomy::NoncanonicalSourceSyntax,
            ),
            Self::EmbeddedFamilyUnreadable => (
                "family.embedded-unreadable",
                LossTaxonomy::ObjectRecordsUntransferred,
            ),
            Self::ContentsUnreadable => {
                ("contents.unreadable", LossTaxonomy::MetadataNotTransferred)
            }
            Self::PartitionTableUnreadable => (
                "partition-table.unreadable",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::ContentDocumentsUnreadable => (
                "content-documents.unreadable",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::ExtensionMismatch => (
                "container.extension-mismatch",
                LossTaxonomy::NoncanonicalSourceSyntax,
            ),
            Self::GeometryMissing => ("geometry.missing", LossTaxonomy::GeometryNotTransferred),
            Self::SurfaceUnsupported => (
                "geometry.surface-unsupported",
                LossTaxonomy::GeometryNotTransferred,
            ),
            Self::CurveUnsupported => (
                "geometry.curve-unsupported",
                LossTaxonomy::GeometryNotTransferred,
            ),
            Self::MeshUnsupported => (
                "geometry.mesh-unsupported",
                LossTaxonomy::GeometryNotTransferred,
            ),
            Self::SolidMalformed => (
                "geometry.solid-malformed",
                LossTaxonomy::GeometryNotTransferred,
            ),
            Self::FaceBoundaryUnstated => (
                "topology.face-boundary-unstated",
                LossTaxonomy::SourceTopologyInvalid,
            ),
            Self::FaceRegionsDropped => (
                "geometry.face-regions-dropped",
                LossTaxonomy::AppearanceReduced,
            ),
            Self::FormUnreadable => (
                "family.form-unreadable",
                LossTaxonomy::ObjectRecordsUntransferred,
            ),
            Self::FormFormulaUnsupported => (
                "family.formula-unsupported",
                LossTaxonomy::FeatureHistoryRetained,
            ),
            Self::FormRebuildSkipped => (
                "family.form-rebuild-skipped",
                LossTaxonomy::GeometryNotTransferred,
            ),
            Self::FormRebuildMismatch => (
                "family.form-rebuild-mismatch",
                LossTaxonomy::GeometryNotTransferred,
            ),
            Self::PlacementTransformInvalid => (
                "placement.transform-invalid",
                LossTaxonomy::NoncanonicalSourceSyntax,
            ),
            Self::PlacementUnresolvedRef => (
                "placement.unresolved-ref",
                LossTaxonomy::NoncanonicalSourceSyntax,
            ),
            Self::PlacementCycleDetected => (
                "placement.cycle-detected",
                LossTaxonomy::NoncanonicalSourceSyntax,
            ),
            Self::DesignOptionUnresolved => (
                "design-option.unresolved",
                LossTaxonomy::ObjectRecordsUntransferred,
            ),
            Self::WorksetTableUnreadable => {
                ("worksets.unreadable", LossTaxonomy::MetadataNotTransferred)
            }
            Self::SiteLocationInvalid => ("site.invalid", LossTaxonomy::MetadataNotTransferred),
            Self::PlacementClassPartial => (
                "placement.class-partial",
                LossTaxonomy::ObjectRecordsUntransferred,
            ),
            Self::BuildingBodyDerived => ("building.body-derived", LossTaxonomy::CarrierSummary),
            Self::BuildingGeometryMissing => (
                "building.geometry-missing",
                LossTaxonomy::GeometryNotTransferred,
            ),
            Self::MaterialUnreadable => {
                ("material.unreadable", LossTaxonomy::MetadataNotTransferred)
            }
            Self::AppearanceAssetUnreadable => (
                "appearance-asset.unreadable",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::TextReplaced => ("text.replaced", LossTaxonomy::MetadataNotTransferred),
            Self::MaterialValueClamped => (
                "material.value-clamped",
                LossTaxonomy::MaterialNotTransferred,
            ),
            Self::ExternalTextureMissing => {
                ("texture.external-missing", LossTaxonomy::AppearanceReduced)
            }
            Self::ParameterUnresolved => {
                ("parameter.unresolved", LossTaxonomy::MetadataNotTransferred)
            }
            Self::UnitsLegacyLayout => {
                ("units.legacy-layout", LossTaxonomy::MetadataNotTransferred)
            }
            Self::SettingsRecordsOmitted => {
                ("settings.omitted", LossTaxonomy::ObjectRecordsUntransferred)
            }
            Self::GridGeometryUnreadable => (
                "grid.geometry-unreadable",
                LossTaxonomy::GeometryNotTransferred,
            ),
            Self::ScheduleContentPartial => (
                "schedule.content-partial",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::ImportDrawingGeometryPending => (
                "import.geometry-pending",
                LossTaxonomy::GeometryNotTransferred,
            ),
            Self::MediaAssetUnresolved => (
                "media.asset-unresolved",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::AnnotationGeometryPending => (
                "annotation.geometry-pending",
                LossTaxonomy::GeometryNotTransferred,
            ),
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
        note.code.namespace() == "rvt" && note.code.local_code() == code
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::RvtLossCode;

    #[test]
    fn loss_codes_match_contract() {
        let expected = [
            (RvtLossCode::ContainerNoncanonical, "container.noncanonical"),
            (
                RvtLossCode::BasicFileInfoUnreadable,
                "basic-file-info.unreadable",
            ),
            (RvtLossCode::PartAtomUnreadable, "part-atom.unreadable"),
            (
                RvtLossCode::TransmissionDataUnreadable,
                "transmission-data.unreadable",
            ),
            (RvtLossCode::PreviewUnreadable, "preview.unreadable"),
            (RvtLossCode::GlobalTablesPending, "global.decode-pending"),
            (RvtLossCode::PartitionsPending, "partitions.decode-pending"),
            (
                RvtLossCode::ExternalReferencesPending,
                "references.decode-pending",
            ),
            (RvtLossCode::PageLayoutInvalid, "pages.layout-invalid"),
            (
                RvtLossCode::MemberChecksumMismatch,
                "member.checksum-mismatch",
            ),
            (RvtLossCode::MemberInflateFailed, "member.inflate-failed"),
            (RvtLossCode::SchemaUnreadable, "schema.unreadable"),
            (RvtLossCode::HistoryUnreadable, "history.unreadable"),
            (RvtLossCode::ElemTableUnreadable, "elem-table.unreadable"),
            (
                RvtLossCode::IncrementTableUnreadable,
                "increment-table.unreadable",
            ),
            (RvtLossCode::EsCatalogUnreadable, "es-catalog.unreadable"),
            (RvtLossCode::PartitionUnreadable, "partition.unreadable"),
            (RvtLossCode::RecordMalformed, "record.malformed"),
            (
                RvtLossCode::RecordUnconsumedBytes,
                "record.unconsumed-bytes",
            ),
            (RvtLossCode::RecordBudgetExceeded, "record.budget-exceeded"),
            (RvtLossCode::ClassUnread, "class.unread"),
            (RvtLossCode::DanglingElementRef, "element.dangling-ref"),
            (
                RvtLossCode::EmbeddedFamilyUnreadable,
                "family.embedded-unreadable",
            ),
            (RvtLossCode::ContentsUnreadable, "contents.unreadable"),
            (
                RvtLossCode::PartitionTableUnreadable,
                "partition-table.unreadable",
            ),
            (
                RvtLossCode::ContentDocumentsUnreadable,
                "content-documents.unreadable",
            ),
            (
                RvtLossCode::ExtensionMismatch,
                "container.extension-mismatch",
            ),
            (RvtLossCode::GeometryMissing, "geometry.missing"),
            (
                RvtLossCode::SurfaceUnsupported,
                "geometry.surface-unsupported",
            ),
            (RvtLossCode::CurveUnsupported, "geometry.curve-unsupported"),
            (RvtLossCode::MeshUnsupported, "geometry.mesh-unsupported"),
            (RvtLossCode::SolidMalformed, "geometry.solid-malformed"),
            (
                RvtLossCode::FaceBoundaryUnstated,
                "topology.face-boundary-unstated",
            ),
            (
                RvtLossCode::FaceRegionsDropped,
                "geometry.face-regions-dropped",
            ),
            (RvtLossCode::FormUnreadable, "family.form-unreadable"),
            (
                RvtLossCode::FormFormulaUnsupported,
                "family.formula-unsupported",
            ),
            (
                RvtLossCode::FormRebuildSkipped,
                "family.form-rebuild-skipped",
            ),
            (
                RvtLossCode::FormRebuildMismatch,
                "family.form-rebuild-mismatch",
            ),
            (
                RvtLossCode::PlacementTransformInvalid,
                "placement.transform-invalid",
            ),
            (
                RvtLossCode::PlacementUnresolvedRef,
                "placement.unresolved-ref",
            ),
            (
                RvtLossCode::PlacementCycleDetected,
                "placement.cycle-detected",
            ),
            (
                RvtLossCode::DesignOptionUnresolved,
                "design-option.unresolved",
            ),
            (RvtLossCode::WorksetTableUnreadable, "worksets.unreadable"),
            (RvtLossCode::SiteLocationInvalid, "site.invalid"),
            (
                RvtLossCode::PlacementClassPartial,
                "placement.class-partial",
            ),
            (RvtLossCode::BuildingBodyDerived, "building.body-derived"),
            (
                RvtLossCode::BuildingGeometryMissing,
                "building.geometry-missing",
            ),
            (RvtLossCode::MaterialUnreadable, "material.unreadable"),
            (
                RvtLossCode::AppearanceAssetUnreadable,
                "appearance-asset.unreadable",
            ),
            (RvtLossCode::TextReplaced, "text.replaced"),
            (RvtLossCode::MaterialValueClamped, "material.value-clamped"),
            (
                RvtLossCode::ExternalTextureMissing,
                "texture.external-missing",
            ),
            (RvtLossCode::ParameterUnresolved, "parameter.unresolved"),
            (RvtLossCode::UnitsLegacyLayout, "units.legacy-layout"),
            (RvtLossCode::SettingsRecordsOmitted, "settings.omitted"),
            (
                RvtLossCode::GridGeometryUnreadable,
                "grid.geometry-unreadable",
            ),
            (
                RvtLossCode::ScheduleContentPartial,
                "schedule.content-partial",
            ),
            (
                RvtLossCode::ImportDrawingGeometryPending,
                "import.geometry-pending",
            ),
            (RvtLossCode::MediaAssetUnresolved, "media.asset-unresolved"),
            (
                RvtLossCode::AnnotationGeometryPending,
                "annotation.geometry-pending",
            ),
        ];
        assert_eq!(RvtLossCode::ALL.len(), expected.len());
        let mut seen = BTreeSet::new();
        for (variant, text) in expected {
            let note = variant.note("detail");
            assert_eq!(note.code.namespace(), "rvt");
            assert_eq!(note.code.local_code(), text);
            assert!(variant.matches(&note));
            assert!(seen.insert(text), "duplicate loss code {text}");
        }
    }

    #[test]
    fn a_container_deviation_pins_a_strict_floor() {
        let note = RvtLossCode::ContainerNoncanonical.note("detail");
        assert_eq!(
            note.code.strict_floor(),
            Some(cadmpeg_ir::report::Severity::Warning)
        );
    }
}
