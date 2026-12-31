// SPDX-License-Identifier: Apache-2.0
//! Stable loss vocabulary for eDrawings package decoding.
//!
//! Every fallback and drop the decoder reports carries a stable
//! machine-readable code from [`EdrawingsLossCode`]. Codes are the gating
//! surface: downstream tooling keys on them, never on the message text.
//!
//! [`EdrawingsLossCode::note`] is the single construction path for a
//! decode-time [`LossNote`] in this crate: it fixes the loss category and
//! severity from the code, and it leaves only the per-instance message to the
//! caller.

use cadmpeg_ir::report::loss::{
    LossKind, LossNamespace, LossNote, LossTaxonomy, NamespacedLossKind,
};
use cadmpeg_ir::report::Severity;

const NAMESPACE: LossNamespace<'static> = cadmpeg_ir::loss_namespace!("edrawings");

cadmpeg_ir::loss_codes! {
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum EdrawingsLossCode {
    SourceDialectUnverified,
    /// The ZIP central directory was unreadable and members were recovered
    /// from local headers.
    ContainerDirectoryRecovered,
    /// Repeated ZIP central entry names carry differing metadata or payloads;
    /// the first declaration was kept.
    ContainerDuplicateMember,
    StreamTrailingBytes,
    ModelNoGeometry,
    ModelObjectInvalid,
    ModelShellInvalid,
    GeometryReconstructedFromMesh,
    GeometryOpenBody,
    GeometryBodyReversed,
    GeometryDegenerateTriangles,
    StructurePlacementInvalid,
    AppearanceFaceColourReduced,
    AnnotationColourUnresolved,
    DrawingsColourUnresolved,
    AppearanceOverrideDropped,
    AppearanceTextureReduced,
    AppearanceMaterialsUnreadable,
    StructureVisibilityInferred,
    AnnotationNotTransferred,
    StructureSubassemblyPlacementAssumed,
    StructureDisplayStatesDropped,
    StructureOccurrenceDropped,
    DrawingsSheetSizeAssumed,
    DrawingsStyleDropped,
    DrawingsClipApproximated,
    DrawingsBitmapMissing,
    DrawingsItemDropped,
    DrawingsDerivationAssumed,
    DrawingsViewTransformBaked,
    StructureUnitsAssumed,
    StructureConfigurationsReduced,
    StructureConfigurationAmbiguous,
    /// A narrow user option or application header text carries non-ASCII bytes
    /// whose code page is not stated (Latin-1 decoding was assumed), or
    /// application header text had control characters stripped.
    PropertyEncodingAssumed,
    PropertyNotTransferred,
    AttachmentNotTransferred,
    SketchBitmapNotTransferred,
    SavedViewsDropped,
    CamerasDropped,
    SectionPlanesDropped,
    MarkupsDropped,
    ExplodedStatesDropped,
    AnimationsDropped,
    MassPropertiesConfigDropped,
    TextNotTransferred,
    StructurePlacementIgnored,
}
}

impl EdrawingsLossCode {
    #[must_use]
    pub(crate) const fn code(self) -> &'static str {
        match self {
            Self::SourceDialectUnverified => "source.dialect-unverified",
            Self::ContainerDirectoryRecovered => "container.directory-recovered",
            Self::ContainerDuplicateMember => "container.duplicate-member",
            Self::StreamTrailingBytes => "stream.trailing-bytes",
            Self::ModelNoGeometry => "model.no-geometry",
            Self::ModelObjectInvalid => "model.object-invalid",
            Self::ModelShellInvalid => "model.shell-invalid",
            Self::GeometryReconstructedFromMesh => "geometry.reconstructed-from-mesh",
            Self::GeometryOpenBody => "geometry.open-body",
            Self::GeometryBodyReversed => "geometry.body-reversed",
            Self::GeometryDegenerateTriangles => "geometry.degenerate-triangles",
            Self::StructurePlacementInvalid => "structure.placement-invalid",
            Self::AppearanceFaceColourReduced => "appearance.face-colour-reduced",
            Self::AnnotationColourUnresolved => "annotation.colour-unresolved",
            Self::DrawingsColourUnresolved => "drawings.colour-unresolved",
            Self::AppearanceOverrideDropped => "appearance.override-dropped",
            Self::AppearanceTextureReduced => "appearance.texture-reduced",
            Self::AppearanceMaterialsUnreadable => "appearance.materials-unreadable",
            Self::StructureVisibilityInferred => "structure.visibility-inferred",
            Self::AnnotationNotTransferred => "annotation.not-transferred",
            Self::StructureSubassemblyPlacementAssumed => "structure.subassembly-placement-assumed",
            Self::StructureDisplayStatesDropped => "structure.display-states-dropped",
            Self::StructureOccurrenceDropped => "structure.occurrence-dropped",
            Self::DrawingsSheetSizeAssumed => "drawings.sheet-size-assumed",
            Self::DrawingsStyleDropped => "drawings.style-dropped",
            Self::DrawingsClipApproximated => "drawings.clip-approximated",
            Self::DrawingsBitmapMissing => "drawings.bitmap-missing",
            Self::DrawingsItemDropped => "drawings.item-dropped",
            Self::DrawingsDerivationAssumed => "drawings.derivation-assumed",
            Self::DrawingsViewTransformBaked => "drawings.view-transform-baked",
            Self::StructureUnitsAssumed => "structure.units-assumed",
            Self::StructureConfigurationsReduced => "structure.configurations-reduced",
            Self::StructureConfigurationAmbiguous => "structure.configuration-ambiguous",
            Self::PropertyEncodingAssumed => "property.encoding-assumed",
            Self::PropertyNotTransferred => "property.not-transferred",
            Self::AttachmentNotTransferred => "attachment.not-transferred",
            Self::SketchBitmapNotTransferred => "annotation.sketch-bitmap-dropped",
            Self::SavedViewsDropped => "annotation.saved-views-dropped",
            Self::CamerasDropped => "annotation.cameras-dropped",
            Self::SectionPlanesDropped => "annotation.section-planes-dropped",
            Self::MarkupsDropped => "annotation.markups-dropped",
            Self::ExplodedStatesDropped => "annotation.exploded-states-dropped",
            Self::AnimationsDropped => "annotation.animations-dropped",
            Self::MassPropertiesConfigDropped => "property.mass-properties-config-dropped",
            Self::TextNotTransferred => "annotation.text-dropped",
            Self::StructurePlacementIgnored => "structure.placement-ignored",
        }
    }

    #[must_use]
    const fn severity(self) -> Severity {
        match self {
            Self::StreamTrailingBytes => Severity::Info,
            Self::SourceDialectUnverified
            | Self::ContainerDirectoryRecovered
            | Self::ContainerDuplicateMember
            | Self::ModelNoGeometry
            | Self::ModelObjectInvalid
            | Self::ModelShellInvalid
            | Self::GeometryReconstructedFromMesh
            | Self::GeometryOpenBody
            | Self::GeometryBodyReversed
            | Self::GeometryDegenerateTriangles
            | Self::StructurePlacementInvalid
            | Self::AppearanceFaceColourReduced
            | Self::AnnotationColourUnresolved
            | Self::DrawingsColourUnresolved
            | Self::AppearanceOverrideDropped
            | Self::AppearanceTextureReduced
            | Self::AppearanceMaterialsUnreadable
            | Self::StructureVisibilityInferred
            | Self::AnnotationNotTransferred
            | Self::StructureSubassemblyPlacementAssumed
            | Self::StructureDisplayStatesDropped
            | Self::StructureOccurrenceDropped
            | Self::DrawingsSheetSizeAssumed
            | Self::DrawingsStyleDropped
            | Self::DrawingsClipApproximated
            | Self::DrawingsBitmapMissing
            | Self::DrawingsItemDropped
            | Self::DrawingsDerivationAssumed
            | Self::DrawingsViewTransformBaked
            | Self::StructureUnitsAssumed
            | Self::StructureConfigurationsReduced
            | Self::StructureConfigurationAmbiguous
            | Self::PropertyEncodingAssumed
            | Self::PropertyNotTransferred
            | Self::AttachmentNotTransferred
            | Self::SketchBitmapNotTransferred
            | Self::SavedViewsDropped
            | Self::CamerasDropped
            | Self::SectionPlanesDropped
            | Self::MarkupsDropped
            | Self::ExplodedStatesDropped
            | Self::AnimationsDropped
            | Self::MassPropertiesConfigDropped
            | Self::TextNotTransferred
            | Self::StructurePlacementIgnored => Severity::Warning,
        }
    }

    const fn shared_taxonomy(self) -> LossTaxonomy {
        match self {
            Self::SourceDialectUnverified => LossTaxonomy::SourceDialectUnverified,
            Self::ContainerDirectoryRecovered | Self::ContainerDuplicateMember => {
                LossTaxonomy::NoncanonicalSourceSyntax
            }
            Self::ModelNoGeometry
            | Self::ModelShellInvalid
            | Self::GeometryDegenerateTriangles
            | Self::DrawingsClipApproximated
            | Self::DrawingsItemDropped => LossTaxonomy::GeometryNotTransferred,
            Self::ModelObjectInvalid
            | Self::StructureVisibilityInferred
            | Self::DrawingsSheetSizeAssumed
            | Self::DrawingsDerivationAssumed
            | Self::DrawingsViewTransformBaked
            | Self::StructureUnitsAssumed
            | Self::StructureConfigurationAmbiguous
            | Self::PropertyEncodingAssumed => LossTaxonomy::DecodeDiagnostic,
            Self::GeometryReconstructedFromMesh
            | Self::GeometryOpenBody
            | Self::GeometryBodyReversed => LossTaxonomy::TopologyGaugeSubstituted,
            Self::StructurePlacementInvalid
            | Self::StructureSubassemblyPlacementAssumed
            | Self::StructureOccurrenceDropped
            | Self::StructurePlacementIgnored => LossTaxonomy::AssemblyPlacementsNotTransferred,
            Self::AnnotationNotTransferred
            | Self::DrawingsBitmapMissing
            | Self::SavedViewsDropped
            | Self::CamerasDropped
            | Self::SectionPlanesDropped
            | Self::MarkupsDropped
            | Self::ExplodedStatesDropped
            | Self::AnimationsDropped => LossTaxonomy::ObjectRecordsUntransferred,
            Self::StructureDisplayStatesDropped
            | Self::StructureConfigurationsReduced
            | Self::PropertyNotTransferred
            | Self::TextNotTransferred => LossTaxonomy::AttributesNotTransferred,
            Self::AttachmentNotTransferred | Self::SketchBitmapNotTransferred => {
                LossTaxonomy::AssetNotTransferred
            }
            Self::MassPropertiesConfigDropped => LossTaxonomy::PhysicsNotTransferred,
            Self::AppearanceFaceColourReduced
            | Self::AnnotationColourUnresolved
            | Self::DrawingsColourUnresolved
            | Self::AppearanceTextureReduced
            | Self::DrawingsStyleDropped => LossTaxonomy::AppearanceReduced,
            Self::AppearanceOverrideDropped | Self::AppearanceMaterialsUnreadable => {
                LossTaxonomy::MaterialNotTransferred
            }
            Self::StreamTrailingBytes => LossTaxonomy::RecordNotTyped,
        }
    }

    /// The strict floor `edrawings.md` states: a ZIP central directory that
    /// the reader recovers from local headers pins Warning.
    const fn strict_floor(self) -> Option<Severity> {
        match self {
            Self::ContainerDirectoryRecovered => Some(Severity::Warning),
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

#[cfg(test)]
mod tests {
    use super::EdrawingsLossCode;

    #[test]
    fn code_strings_are_pinned() {
        let codes: Vec<&str> = EdrawingsLossCode::ALL.iter().map(|c| c.code()).collect();
        assert_eq!(
            codes,
            [
                "source.dialect-unverified",
                "container.directory-recovered",
                "container.duplicate-member",
                "stream.trailing-bytes",
                "model.no-geometry",
                "model.object-invalid",
                "model.shell-invalid",
                "geometry.reconstructed-from-mesh",
                "geometry.open-body",
                "geometry.body-reversed",
                "geometry.degenerate-triangles",
                "structure.placement-invalid",
                "appearance.face-colour-reduced",
                "annotation.colour-unresolved",
                "drawings.colour-unresolved",
                "appearance.override-dropped",
                "appearance.texture-reduced",
                "appearance.materials-unreadable",
                "structure.visibility-inferred",
                "annotation.not-transferred",
                "structure.subassembly-placement-assumed",
                "structure.display-states-dropped",
                "structure.occurrence-dropped",
                "drawings.sheet-size-assumed",
                "drawings.style-dropped",
                "drawings.clip-approximated",
                "drawings.bitmap-missing",
                "drawings.item-dropped",
                "drawings.derivation-assumed",
                "drawings.view-transform-baked",
                "structure.units-assumed",
                "structure.configurations-reduced",
                "structure.configuration-ambiguous",
                "property.encoding-assumed",
                "property.not-transferred",
                "attachment.not-transferred",
                "annotation.sketch-bitmap-dropped",
                "annotation.saved-views-dropped",
                "annotation.cameras-dropped",
                "annotation.section-planes-dropped",
                "annotation.markups-dropped",
                "annotation.exploded-states-dropped",
                "annotation.animations-dropped",
                "property.mass-properties-config-dropped",
                "annotation.text-dropped",
                "structure.placement-ignored",
            ]
        );
    }

    /// `edrawings.md` lists the recovered central directory as the one code
    /// with a strict floor, at Warning.
    #[test]
    fn strict_floors_are_the_listed_codes() {
        use cadmpeg_ir::report::Severity;
        let floored: Vec<_> = EdrawingsLossCode::ALL
            .iter()
            .filter_map(|code| code.kind().strict_floor().map(|floor| (code.code(), floor)))
            .collect();
        assert_eq!(
            floored,
            [("container.directory-recovered", Severity::Warning)]
        );
    }
}
