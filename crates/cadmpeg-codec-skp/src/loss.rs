// SPDX-License-Identifier: Apache-2.0
//! Stable `SketchUp` transfer-loss vocabulary.

use cadmpeg_ir::report::loss::{LossKind, LossNamespace, LossNote, LossTaxonomy};
use cadmpeg_ir::report::Severity;

const NAMESPACE: LossNamespace<'static> = cadmpeg_ir::loss_namespace!("skp");

cadmpeg_ir::loss_codes! {
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SkpLossCode {
    ContainerNoncanonical,
    VersionMapUnreadable,
    VersionMapCapped,
    MetadataUnreadable,
    MetadataScanCapped,
    ThumbnailUnreadable,
    ModelStreamUnreadable,
    ModelScanCapped,
    RecordMalformed,
    DanglingReference,
    DefinitionCycle,
    EntityIdRenumbered,
    NestingLimit,
    MaterialXmlUnreadable,
    TextureUnreadable,
    RecordUnsupported,
    GeometryRecordSkipped,
    GeometryVertexInvalid,
    GeometryEdgeDropped,
    GeometryZeroLengthEdge,
    GeometryFaceDropped,
    GeometryLoopDropped,
    GeometryPlaneDerived,
    GeometryFaceOffPlane,
    GeometryLoopUnclassified,
    GeometrySolidInverted,
    GeometryArcFrameMismatch,
    StructureRecordDamaged,
    LayerFolderCycle,
    BehaviourUnverified,
    InstanceDefinitionMissing,
    InstanceCycleSkipped,
    InstanceTransformInvalid,
    UnknownLengthUnit,
    AttributeNestedArray,
    AttributeTargetAbsent,
    ColorizedTexture,
    MaterialAlphaIgnored,
    TextureOverBudget,
    TextureMissing,
    TextureBadScale,
    PbrRoughnessInverted,
    PbrDisabledValues,
    BackFaceMaterial,
    FaceUvMapping,
    FaceUvSingular,
    TagColorNative,
    TagLineStyleNative,
    ColorByTagActive,
    StyleFaceColors,
    StyleEdgeSettings,
    StyleBackdrop,
    StyleWatermarks,
    StyleRenderSettings,
    ComponentThumbnailsSkipped,
    LooksRecordDamaged,
    LooksRecordOverBudget,
    ThumbnailOverBudget,
    AppearanceBindingUnresolved,
    NoteScreenPlacement,
    NoteLeaderViewFrame,
    NoteTargetUnresolved,
    NoteFontSizeApproximated,
    NoteMaterialUnresolved,
    DimensionTextOverride,
    DimensionOffsetUnresolved,
    DimensionPlacementUnresolved,
    DimensionUnsupported,
    GuideDesignExcluded,
    GuideUnresolved,
    GuidePropertiesNative,
    CameraInvalid,
    ScenePropertiesNative,
    PolylineSkipped,
    BackgroundImageSkipped,
    WatermarkSkipped,
    LayerTextureSkipped,
    RelationshipSkipped,
    SceneAxesSkipped,
    SceneThumbnailSkipped,
    StyleSketchySkipped,
    SchemaPayloadSkipped,
    ConnectionPathSkipped,
}
}

impl SkpLossCode {
    const fn descriptor(self) -> (&'static str, LossTaxonomy) {
        match self {
            Self::ContainerNoncanonical => (
                "container.noncanonical",
                LossTaxonomy::NoncanonicalSourceSyntax,
            ),
            Self::VersionMapUnreadable => (
                "header.version-map-unreadable",
                LossTaxonomy::DecodeDiagnostic,
            ),
            Self::VersionMapCapped => ("header.version-map-capped", LossTaxonomy::DecodeDiagnostic),
            Self::MetadataUnreadable => {
                ("metadata.unreadable", LossTaxonomy::MetadataNotTransferred)
            }
            Self::MetadataScanCapped => ("metadata.scan-capped", LossTaxonomy::DecodeDiagnostic),
            Self::ThumbnailUnreadable => {
                ("thumbnail.unreadable", LossTaxonomy::MetadataNotTransferred)
            }
            Self::ModelStreamUnreadable => {
                ("model.unreadable", LossTaxonomy::MissingGeometryStream)
            }
            Self::ModelScanCapped => ("model.scan-capped", LossTaxonomy::DecodeDiagnostic),
            Self::RecordMalformed => ("model.record-malformed", LossTaxonomy::DecodeDiagnostic),
            Self::DanglingReference => ("model.dangling-reference", LossTaxonomy::DecodeDiagnostic),
            Self::DefinitionCycle => ("model.definition-cycle", LossTaxonomy::DecodeDiagnostic),
            Self::EntityIdRenumbered => {
                ("model.entity-id-renumbered", LossTaxonomy::DecodeDiagnostic)
            }
            Self::NestingLimit => ("model.nesting-limit", LossTaxonomy::DecodeDiagnostic),
            Self::MaterialXmlUnreadable => (
                "material.xml-unreadable",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::TextureUnreadable => (
                "material.texture-unreadable",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::RecordUnsupported => (
                "model.record-unsupported",
                LossTaxonomy::ObjectRecordsUntransferred,
            ),
            Self::GeometryRecordSkipped => (
                "geometry.record-skipped",
                LossTaxonomy::GeometryNotTransferred,
            ),
            Self::GeometryVertexInvalid => (
                "geometry.vertex-invalid",
                LossTaxonomy::SourceTopologyInvalid,
            ),
            Self::GeometryEdgeDropped => (
                "geometry.edge-dropped",
                LossTaxonomy::GeometryNotTransferred,
            ),
            Self::GeometryZeroLengthEdge => (
                "geometry.zero-length-edge",
                LossTaxonomy::SourceTopologyInvalid,
            ),
            Self::GeometryFaceDropped => (
                "geometry.face-dropped",
                LossTaxonomy::GeometryNotTransferred,
            ),
            Self::GeometryLoopDropped => (
                "geometry.loop-dropped",
                LossTaxonomy::GeometryNotTransferred,
            ),
            Self::GeometryPlaneDerived => {
                ("geometry.plane-derived", LossTaxonomy::CarrierAxisInferred)
            }
            Self::GeometryFaceOffPlane => (
                "geometry.face-off-plane",
                LossTaxonomy::SourceTopologyInvalid,
            ),
            Self::GeometryLoopUnclassified => {
                ("geometry.loop-unclassified", LossTaxonomy::DecodeDiagnostic)
            }
            Self::GeometrySolidInverted => {
                ("geometry.solid-inverted", LossTaxonomy::DecodeDiagnostic)
            }
            Self::GeometryArcFrameMismatch => (
                "geometry.arc-frame-mismatch",
                LossTaxonomy::DecodeDiagnostic,
            ),
            Self::StructureRecordDamaged => {
                ("structure.record-damaged", LossTaxonomy::DecodeDiagnostic)
            }
            Self::LayerFolderCycle => (
                "structure.layer-folder-cycle",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::BehaviourUnverified => (
                "structure.behaviour-unverified",
                LossTaxonomy::DecodeDiagnostic,
            ),
            Self::InstanceDefinitionMissing => (
                "structure.instance-definition-missing",
                LossTaxonomy::AssemblyPlacementsNotTransferred,
            ),
            Self::InstanceCycleSkipped => (
                "structure.instance-cycle-skipped",
                LossTaxonomy::AssemblyPlacementsNotTransferred,
            ),
            Self::InstanceTransformInvalid => (
                "structure.instance-transform-invalid",
                LossTaxonomy::AssemblyPlacementsNotTransferred,
            ),
            Self::UnknownLengthUnit => (
                "structure.unknown-length-unit",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::AttributeNestedArray => (
                "structure.attribute-nested-array",
                LossTaxonomy::AttributesNotTransferred,
            ),
            Self::AttributeTargetAbsent => (
                "structure.attribute-target-absent",
                LossTaxonomy::AttributesNotTransferred,
            ),
            Self::ColorizedTexture => (
                "appearance.colorized-texture",
                LossTaxonomy::AppearanceReduced,
            ),
            Self::MaterialAlphaIgnored => (
                "appearance.material-alpha-ignored",
                LossTaxonomy::DecodeDiagnostic,
            ),
            Self::TextureOverBudget => (
                "appearance.texture-over-budget",
                LossTaxonomy::AssetNotTransferred,
            ),
            Self::TextureMissing => (
                "appearance.texture-missing",
                LossTaxonomy::AssetNotTransferred,
            ),
            Self::TextureBadScale => (
                "appearance.texture-bad-scale",
                LossTaxonomy::AppearanceReduced,
            ),
            Self::PbrRoughnessInverted => (
                "appearance.pbr-roughness-inverted",
                LossTaxonomy::AppearanceReduced,
            ),
            Self::PbrDisabledValues => (
                "appearance.pbr-disabled-values",
                LossTaxonomy::AppearanceReduced,
            ),
            Self::BackFaceMaterial => (
                "appearance.back-face-material",
                LossTaxonomy::AppearanceReduced,
            ),
            Self::FaceUvMapping => (
                "appearance.face-uv-mapping",
                LossTaxonomy::AppearanceReduced,
            ),
            Self::FaceUvSingular => (
                "appearance.face-uv-singular",
                LossTaxonomy::DecodeDiagnostic,
            ),
            Self::TagColorNative => (
                "appearance.tag-color-native",
                LossTaxonomy::AttributesNotTransferred,
            ),
            Self::TagLineStyleNative => (
                "appearance.tag-line-style-native",
                LossTaxonomy::AttributesNotTransferred,
            ),
            Self::ColorByTagActive => {
                ("style.color-by-tag-active", LossTaxonomy::AppearanceReduced)
            }
            Self::StyleFaceColors => (
                "style.face-colors-native",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::StyleEdgeSettings => (
                "style.edge-settings-native",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::StyleBackdrop => (
                "style.backdrop-native",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::StyleWatermarks => (
                "style.watermarks-native",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::StyleRenderSettings => (
                "style.render-settings-native",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::ComponentThumbnailsSkipped => (
                "thumbnail.component-skipped",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::LooksRecordDamaged => {
                ("appearance.record-damaged", LossTaxonomy::DecodeDiagnostic)
            }
            Self::LooksRecordOverBudget => (
                "appearance.record-over-budget",
                LossTaxonomy::AttributesNotTransferred,
            ),
            Self::ThumbnailOverBudget => {
                ("thumbnail.over-budget", LossTaxonomy::AssetNotTransferred)
            }
            Self::AppearanceBindingUnresolved => (
                "appearance.binding-unresolved",
                LossTaxonomy::AppearanceReduced,
            ),
            Self::NoteScreenPlacement => (
                "note.screen-placement",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::NoteLeaderViewFrame => (
                "note.leader-view-frame",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::NoteTargetUnresolved => (
                "note.target-unresolved",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::NoteFontSizeApproximated => (
                "note.font-size-approximated",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::NoteMaterialUnresolved => (
                "note.material-unresolved",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::DimensionTextOverride => (
                "dimension.text-override",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::DimensionOffsetUnresolved => (
                "dimension.offset-unresolved",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::DimensionPlacementUnresolved => (
                "dimension.placement-unresolved",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::DimensionUnsupported => (
                "dimension.unsupported",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::GuideDesignExcluded => (
                "guide.design-excluded",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::GuideUnresolved => ("guide.unresolved", LossTaxonomy::MetadataNotTransferred),
            Self::GuidePropertiesNative => (
                "guide.properties-native",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::CameraInvalid => ("camera.invalid", LossTaxonomy::MetadataNotTransferred),
            Self::ScenePropertiesNative => (
                "scene.properties-native",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::PolylineSkipped => (
                "model.polyline3d-skipped",
                LossTaxonomy::GeometryNotTransferred,
            ),
            Self::BackgroundImageSkipped => (
                "scene.background-image-skipped",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::WatermarkSkipped => (
                "style.watermark-skipped",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::LayerTextureSkipped => {
                ("tag.texture-skipped", LossTaxonomy::MetadataNotTransferred)
            }
            Self::RelationshipSkipped => (
                "model.relationship-skipped",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::SceneAxesSkipped => ("scene.axes-skipped", LossTaxonomy::MetadataNotTransferred),
            Self::SceneThumbnailSkipped => (
                "scene.thumbnail-skipped",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::StyleSketchySkipped => (
                "style.sketchy-skipped",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::SchemaPayloadSkipped => (
                "classification.schema-payload-skipped",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::ConnectionPathSkipped => (
                "note.connection-path-skipped",
                LossTaxonomy::MetadataNotTransferred,
            ),
        }
    }

    const fn severity(self) -> Severity {
        match self {
            Self::ScenePropertiesNative
            | Self::StyleFaceColors
            | Self::StyleEdgeSettings
            | Self::StyleBackdrop
            | Self::StyleWatermarks
            | Self::StyleRenderSettings
            | Self::ComponentThumbnailsSkipped
            | Self::GuidePropertiesNative => Severity::Info,
            _ => self.descriptor().1.default_severity(),
        }
    }

    pub(crate) fn note(self, message: impl Into<String>) -> LossNote {
        let (code, taxonomy) = self.descriptor();
        LossNote::new(LossKind::namespaced(NAMESPACE, code, taxonomy), message)
            .with_severity(self.severity())
    }

    #[cfg(test)]
    pub(crate) fn matches(self, note: &LossNote) -> bool {
        let (code, _) = self.descriptor();
        note.code.namespace() == "skp" && note.code.local_code() == code
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::SkpLossCode;

    #[test]
    fn loss_codes_match_contract() {
        let expected = [
            (SkpLossCode::ContainerNoncanonical, "container.noncanonical"),
            (
                SkpLossCode::VersionMapUnreadable,
                "header.version-map-unreadable",
            ),
            (SkpLossCode::VersionMapCapped, "header.version-map-capped"),
            (SkpLossCode::MetadataUnreadable, "metadata.unreadable"),
            (SkpLossCode::MetadataScanCapped, "metadata.scan-capped"),
            (SkpLossCode::ThumbnailUnreadable, "thumbnail.unreadable"),
            (SkpLossCode::ModelStreamUnreadable, "model.unreadable"),
            (SkpLossCode::ModelScanCapped, "model.scan-capped"),
            (SkpLossCode::RecordMalformed, "model.record-malformed"),
            (SkpLossCode::DanglingReference, "model.dangling-reference"),
            (SkpLossCode::DefinitionCycle, "model.definition-cycle"),
            (
                SkpLossCode::EntityIdRenumbered,
                "model.entity-id-renumbered",
            ),
            (SkpLossCode::NestingLimit, "model.nesting-limit"),
            (
                SkpLossCode::MaterialXmlUnreadable,
                "material.xml-unreadable",
            ),
            (
                SkpLossCode::TextureUnreadable,
                "material.texture-unreadable",
            ),
            (SkpLossCode::RecordUnsupported, "model.record-unsupported"),
            (
                SkpLossCode::GeometryRecordSkipped,
                "geometry.record-skipped",
            ),
            (
                SkpLossCode::GeometryVertexInvalid,
                "geometry.vertex-invalid",
            ),
            (SkpLossCode::GeometryEdgeDropped, "geometry.edge-dropped"),
            (
                SkpLossCode::GeometryZeroLengthEdge,
                "geometry.zero-length-edge",
            ),
            (SkpLossCode::GeometryFaceDropped, "geometry.face-dropped"),
            (SkpLossCode::GeometryLoopDropped, "geometry.loop-dropped"),
            (SkpLossCode::GeometryPlaneDerived, "geometry.plane-derived"),
            (SkpLossCode::GeometryFaceOffPlane, "geometry.face-off-plane"),
            (
                SkpLossCode::GeometryLoopUnclassified,
                "geometry.loop-unclassified",
            ),
            (
                SkpLossCode::GeometrySolidInverted,
                "geometry.solid-inverted",
            ),
            (
                SkpLossCode::GeometryArcFrameMismatch,
                "geometry.arc-frame-mismatch",
            ),
            (
                SkpLossCode::StructureRecordDamaged,
                "structure.record-damaged",
            ),
            (
                SkpLossCode::LayerFolderCycle,
                "structure.layer-folder-cycle",
            ),
            (
                SkpLossCode::BehaviourUnverified,
                "structure.behaviour-unverified",
            ),
            (
                SkpLossCode::InstanceDefinitionMissing,
                "structure.instance-definition-missing",
            ),
            (
                SkpLossCode::InstanceCycleSkipped,
                "structure.instance-cycle-skipped",
            ),
            (
                SkpLossCode::InstanceTransformInvalid,
                "structure.instance-transform-invalid",
            ),
            (
                SkpLossCode::UnknownLengthUnit,
                "structure.unknown-length-unit",
            ),
            (
                SkpLossCode::AttributeNestedArray,
                "structure.attribute-nested-array",
            ),
            (
                SkpLossCode::AttributeTargetAbsent,
                "structure.attribute-target-absent",
            ),
            (
                SkpLossCode::ColorizedTexture,
                "appearance.colorized-texture",
            ),
            (
                SkpLossCode::MaterialAlphaIgnored,
                "appearance.material-alpha-ignored",
            ),
            (
                SkpLossCode::TextureOverBudget,
                "appearance.texture-over-budget",
            ),
            (SkpLossCode::TextureMissing, "appearance.texture-missing"),
            (SkpLossCode::TextureBadScale, "appearance.texture-bad-scale"),
            (
                SkpLossCode::PbrRoughnessInverted,
                "appearance.pbr-roughness-inverted",
            ),
            (
                SkpLossCode::PbrDisabledValues,
                "appearance.pbr-disabled-values",
            ),
            (
                SkpLossCode::BackFaceMaterial,
                "appearance.back-face-material",
            ),
            (SkpLossCode::FaceUvMapping, "appearance.face-uv-mapping"),
            (SkpLossCode::FaceUvSingular, "appearance.face-uv-singular"),
            (SkpLossCode::TagColorNative, "appearance.tag-color-native"),
            (
                SkpLossCode::TagLineStyleNative,
                "appearance.tag-line-style-native",
            ),
            (SkpLossCode::ColorByTagActive, "style.color-by-tag-active"),
            (SkpLossCode::StyleFaceColors, "style.face-colors-native"),
            (SkpLossCode::StyleEdgeSettings, "style.edge-settings-native"),
            (SkpLossCode::StyleBackdrop, "style.backdrop-native"),
            (SkpLossCode::StyleWatermarks, "style.watermarks-native"),
            (
                SkpLossCode::StyleRenderSettings,
                "style.render-settings-native",
            ),
            (
                SkpLossCode::ComponentThumbnailsSkipped,
                "thumbnail.component-skipped",
            ),
            (SkpLossCode::LooksRecordDamaged, "appearance.record-damaged"),
            (
                SkpLossCode::LooksRecordOverBudget,
                "appearance.record-over-budget",
            ),
            (SkpLossCode::ThumbnailOverBudget, "thumbnail.over-budget"),
            (
                SkpLossCode::AppearanceBindingUnresolved,
                "appearance.binding-unresolved",
            ),
            (SkpLossCode::NoteScreenPlacement, "note.screen-placement"),
            (SkpLossCode::NoteLeaderViewFrame, "note.leader-view-frame"),
            (SkpLossCode::NoteTargetUnresolved, "note.target-unresolved"),
            (
                SkpLossCode::NoteFontSizeApproximated,
                "note.font-size-approximated",
            ),
            (
                SkpLossCode::NoteMaterialUnresolved,
                "note.material-unresolved",
            ),
            (
                SkpLossCode::DimensionTextOverride,
                "dimension.text-override",
            ),
            (
                SkpLossCode::DimensionOffsetUnresolved,
                "dimension.offset-unresolved",
            ),
            (
                SkpLossCode::DimensionPlacementUnresolved,
                "dimension.placement-unresolved",
            ),
            (SkpLossCode::DimensionUnsupported, "dimension.unsupported"),
            (SkpLossCode::GuideDesignExcluded, "guide.design-excluded"),
            (SkpLossCode::GuideUnresolved, "guide.unresolved"),
            (
                SkpLossCode::GuidePropertiesNative,
                "guide.properties-native",
            ),
            (SkpLossCode::CameraInvalid, "camera.invalid"),
            (
                SkpLossCode::ScenePropertiesNative,
                "scene.properties-native",
            ),
            (SkpLossCode::PolylineSkipped, "model.polyline3d-skipped"),
            (
                SkpLossCode::BackgroundImageSkipped,
                "scene.background-image-skipped",
            ),
            (SkpLossCode::WatermarkSkipped, "style.watermark-skipped"),
            (SkpLossCode::LayerTextureSkipped, "tag.texture-skipped"),
            (
                SkpLossCode::RelationshipSkipped,
                "model.relationship-skipped",
            ),
            (SkpLossCode::SceneAxesSkipped, "scene.axes-skipped"),
            (
                SkpLossCode::SceneThumbnailSkipped,
                "scene.thumbnail-skipped",
            ),
            (SkpLossCode::StyleSketchySkipped, "style.sketchy-skipped"),
            (
                SkpLossCode::SchemaPayloadSkipped,
                "classification.schema-payload-skipped",
            ),
            (
                SkpLossCode::ConnectionPathSkipped,
                "note.connection-path-skipped",
            ),
        ];
        assert_eq!(SkpLossCode::ALL.len(), expected.len());
        let mut seen = BTreeSet::new();
        for (variant, text) in expected {
            let note = variant.note("detail");
            assert_eq!(note.code.namespace(), "skp");
            assert_eq!(note.code.local_code(), text);
            assert_eq!(note.severity, variant.severity());
            assert!(variant.matches(&note));
            assert!(seen.insert(text), "duplicate loss code {text}");
        }
        assert_eq!(
            SkpLossCode::ModelStreamUnreadable.note("detail").severity,
            cadmpeg_ir::report::Severity::Error
        );
        for info in [
            SkpLossCode::ScenePropertiesNative,
            SkpLossCode::StyleFaceColors,
            SkpLossCode::StyleEdgeSettings,
            SkpLossCode::StyleBackdrop,
            SkpLossCode::StyleWatermarks,
            SkpLossCode::StyleRenderSettings,
            SkpLossCode::ComponentThumbnailsSkipped,
            SkpLossCode::GuidePropertiesNative,
        ] {
            assert_eq!(
                info.note("detail").severity,
                cadmpeg_ir::report::Severity::Info
            );
        }
        assert_eq!(
            SkpLossCode::BackFaceMaterial.note("detail").severity,
            cadmpeg_ir::report::Severity::Warning
        );
        assert_eq!(
            SkpLossCode::GuideUnresolved.note("detail").severity,
            cadmpeg_ir::report::Severity::Warning
        );
    }
}
