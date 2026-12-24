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
/// A stable, machine-readable identifier for one eDrawings transfer loss.
///
/// The string form (via [`EdrawingsLossCode::code`]) is the stable contract.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum EdrawingsLossCode {
    /// The model stream declares no known stream version.
    SourceDialectUnverified,
    /// The ZIP central directory was unreadable and members were recovered
    /// from local headers.
    ContainerDirectoryRecovered,
    /// Repeated ZIP central entry names carry differing metadata or payloads;
    /// the first declaration was kept.
    ContainerDuplicateMember,
    /// Bytes follow the end of the compressed model stream and were not
    /// transferred.
    StreamTrailingBytes,
    /// The model stream decoded without any body.
    ModelNoGeometry,
    /// An object reference, slot, or id of the model stream is unusable.
    ModelObjectInvalid,
    /// A shell could not be decoded and was left out of its body.
    ModelShellInvalid,
    /// Body geometry was rebuilt from display meshes: planar faces only.
    GeometryReconstructedFromMesh,
    /// A body is not watertight and became a sheet.
    GeometryOpenBody,
    /// A closed component faced the wrong way for its nesting and its triangles were reversed.
    GeometryBodyReversed,
    /// Degenerate triangles were dropped from a body.
    GeometryDegenerateTriangles,
    /// An instance matrix holds a non-finite value; the identity replaced it.
    StructurePlacementInvalid,
    /// Face group appearances differ from their body appearance and could not
    /// be assigned to faces or a display mesh, or differing colours were kept
    /// on B-rep faces without per-triangle display-mesh colours because the
    /// body also holds uncoloured triangles.
    AppearanceFaceColourReduced,
    /// Colour, transparency, or texture-scale overrides could not be
    /// transferred.
    AppearanceOverrideDropped,
    /// Texture, bump, or image metadata could not be represented completely in
    /// the neutral model.
    AppearanceTextureReduced,
    /// `materials.xml` could not be parsed and was ignored.
    AppearanceMaterialsUnreadable,
    /// An occurrence takes its visibility from `defaultvisibility=off` or from
    /// a listed ancestor, or keeps its own listing against a listed ancestor
    /// with the other value: a reading that the format does not settle.
    StructureVisibilityInferred,
    /// 2D annotation and image side objects were parsed and not transferred.
    AnnotationNotTransferred,
    /// A matrix on a sub-assembly was taken as the transform of its occurrence.
    StructureSubassemblyPlacementAssumed,
    /// Display states other than the current one, untransferred fields, or
    /// unmatched or ambiguous display-state components were not applied.
    StructureDisplayStatesDropped,
    /// An instance left no occurrence because none of its bodies was built.
    StructureOccurrenceDropped,
    /// Sheet size was taken from swapped `fit height`/`fit width` options.
    DrawingsSheetSizeAssumed,
    /// Curve style properties were stored as source attributes because the
    /// neutral curve record has no typed style fields.
    DrawingsStyleDropped,
    /// A non-rectangular clip region was approximated by its bounding box.
    DrawingsClipApproximated,
    /// Drawing bitmaps or per-view texture placeholders carry no supported image bytes.
    DrawingsBitmapMissing,
    /// Drawing markers, degenerate curves, or malformed Unicode text were dropped.
    DrawingsItemDropped,
    /// A derived view kind was inferred from hyperlink label text while the
    /// view link itself is stated by the stream.
    DrawingsDerivationAssumed,
    /// A mirrored, sheared, or non-uniform drawing view matrix was baked into
    /// view geometry instead of splitting into view scale and rotation.
    DrawingsViewTransformBaked,
    /// An exchange-writer stream omitted or wrote an invalid `model_units=`
    /// option; metres were assumed.
    StructureUnitsAssumed,
    /// Inactive saved configurations were not duplicated as separate model
    /// geometry.
    StructureConfigurationsReduced,
    /// Multiple configurations had no unique visibility marker selecting the
    /// active configuration.
    StructureConfigurationAmbiguous,
    /// A narrow user option or application header text carries non-ASCII bytes
    /// whose code page is not stated (Latin-1 decoding was assumed), or
    /// application header text had control characters stripped.
    PropertyEncodingAssumed,
    /// Node metadata options could not be attached because the node has no
    /// emitted occurrence and is not the sole part.
    PropertyNotTransferred,
    /// An attachment declared in the package manifest could not be embedded.
    AttachmentNotTransferred,
    /// A sketch picture carrier had no usable embedded image payload.
    SketchBitmapNotTransferred,
    /// Named views, annotation views, or zoom matrices have no neutral IR type.
    SavedViewsDropped,
    /// Global or segment cameras have no neutral IR type.
    CamerasDropped,
    /// Section plane records have no neutral IR type.
    SectionPlanesDropped,
    /// Review segments, comments, or markup archive members have no neutral IR
    /// type.
    MarkupsDropped,
    /// Exploded view states have no neutral IR type in this decoder.
    ExplodedStatesDropped,
    /// Animation timelines have no neutral IR type.
    AnimationsDropped,
    /// Mass properties for configurations other than the primary one have no
    /// separate target in the neutral model.
    MassPropertiesConfigDropped,
    /// Text side objects were not transferred as names or annotations.
    TextNotTransferred,
    /// A non-identity modelling matrix on an unsupported segment or a repeated
    /// matrix in one segment was not applied, or a placed instance held child
    /// nodes that kept their own placement.
    StructurePlacementIgnored,
}
}

impl EdrawingsLossCode {
    /// The stable `family.detail` string of this code.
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

    /// The severity of this loss.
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

    /// Namespaced [`LossKind`] for this local code, classified by taxonomy.
    #[must_use]
    pub(crate) fn kind(self) -> LossKind {
        NamespacedLossKind::new(NAMESPACE, self.code(), self.shared_taxonomy())
            .with_strict_floor(self.strict_floor())
            .into()
    }

    /// Build a [`LossNote`] for this code with the given per-instance message.
    ///
    /// The structured code is `edrawings/<local>`. Severity comes from the
    /// local code.
    #[must_use]
    pub(crate) fn note(self, message: impl Into<String>) -> LossNote {
        LossNote::new(self.kind(), message).with_severity(self.severity())
    }
}

#[cfg(test)]
mod tests {
    use super::EdrawingsLossCode;

    /// Value-level golden: the stable string form of every code, pinned.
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

    /// Codes are unique and use the stable `family.detail` kebab shape.
    #[test]
    fn codes_are_unique_and_well_formed() {
        cadmpeg_test_support::losses::assert_codes_well_formed(
            EdrawingsLossCode::ALL.iter().map(|code| code.code()),
            u8::is_ascii_lowercase,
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

    /// The note builder fixes severity from the codec-specific code.
    #[test]
    fn note_takes_severity_from_the_code() {
        for code in EdrawingsLossCode::ALL {
            let note = code.note("x");
            assert_eq!(note.severity, code.severity());
            assert_eq!(note.message, "x");
            assert!(note.provenance.is_none());
        }
    }
}
