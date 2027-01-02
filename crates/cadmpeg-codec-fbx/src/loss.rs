// SPDX-License-Identifier: Apache-2.0
//! Stable Autodesk FBX transfer-loss vocabulary.

use cadmpeg_ir::report::loss::{LossKind, LossNamespace, LossNote, LossTaxonomy};

const NAMESPACE: LossNamespace<'static> = cadmpeg_ir::loss_namespace!("fbx");

cadmpeg_ir::loss_codes! {
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FbxLossCode {
    SyntaxNoncanonical,
    UnknownPropertyType,
    UnknownPropertyEncoding,
    ArrayDecompressionFailed,
    UnitsInvalid,
    GeometryInvalid,
    NurbsSubdNotTransferred,
    MaterialTextureNotTransferred,
    MaterialPropertyInvalid,
    DeformerNotTransferred,
    AnimationNotTransferred,
    LightCameraNotTransferred,
    RotationOrderUnsupported,
    TransformInvalid,
    ScanCapped,
}
}

impl FbxLossCode {
    const fn descriptor(self) -> (&'static str, LossTaxonomy) {
        match self {
            Self::SyntaxNoncanonical => (
                "syntax.noncanonical",
                LossTaxonomy::NoncanonicalSourceSyntax,
            ),
            Self::UnknownPropertyType => (
                "property.unknown-type",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::UnknownPropertyEncoding => (
                "property.unknown-encoding",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::ArrayDecompressionFailed => (
                "array.decompression-failed",
                LossTaxonomy::GeometryNotTransferred,
            ),
            Self::UnitsInvalid => ("units.invalid", LossTaxonomy::MetadataNotTransferred),
            Self::GeometryInvalid => ("geometry.invalid", LossTaxonomy::GeometryNotTransferred),
            Self::NurbsSubdNotTransferred => (
                "geometry.nurbs-subd-not-transferred",
                LossTaxonomy::GeometryNotTransferred,
            ),
            Self::MaterialTextureNotTransferred => (
                "material.texture-not-transferred",
                LossTaxonomy::MaterialNotTransferred,
            ),
            Self::MaterialPropertyInvalid => (
                "material.property-invalid",
                LossTaxonomy::MaterialNotTransferred,
            ),
            Self::DeformerNotTransferred => (
                "rigging.deformer-not-transferred",
                LossTaxonomy::GeometryNotTransferred,
            ),
            Self::AnimationNotTransferred => (
                "animation.not-transferred",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::LightCameraNotTransferred => (
                "scene.light-camera-not-transferred",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::RotationOrderUnsupported => (
                "transform.rotation-order-unsupported",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::TransformInvalid => ("transform.invalid", LossTaxonomy::MetadataNotTransferred),
            Self::ScanCapped => ("scan.capped", LossTaxonomy::GeometryNotTransferred),
        }
    }

    pub(crate) fn note(self, message: impl Into<String>) -> LossNote {
        let (code, taxonomy) = self.descriptor();
        LossNote::new(LossKind::namespaced(NAMESPACE, code, taxonomy), message)
    }

    #[cfg(test)]
    pub(crate) fn matches(self, note: &LossNote) -> bool {
        let (code, _) = self.descriptor();
        note.code.namespace() == NAMESPACE.as_str() && note.code.local_code() == code
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::FbxLossCode;

    #[test]
    fn every_loss_code_spells_its_pinned_string() {
        let expected = [
            (FbxLossCode::SyntaxNoncanonical, "syntax.noncanonical"),
            (FbxLossCode::UnknownPropertyType, "property.unknown-type"),
            (
                FbxLossCode::UnknownPropertyEncoding,
                "property.unknown-encoding",
            ),
            (
                FbxLossCode::ArrayDecompressionFailed,
                "array.decompression-failed",
            ),
            (FbxLossCode::UnitsInvalid, "units.invalid"),
            (FbxLossCode::GeometryInvalid, "geometry.invalid"),
            (
                FbxLossCode::NurbsSubdNotTransferred,
                "geometry.nurbs-subd-not-transferred",
            ),
            (
                FbxLossCode::MaterialTextureNotTransferred,
                "material.texture-not-transferred",
            ),
            (
                FbxLossCode::MaterialPropertyInvalid,
                "material.property-invalid",
            ),
            (
                FbxLossCode::DeformerNotTransferred,
                "rigging.deformer-not-transferred",
            ),
            (
                FbxLossCode::AnimationNotTransferred,
                "animation.not-transferred",
            ),
            (
                FbxLossCode::LightCameraNotTransferred,
                "scene.light-camera-not-transferred",
            ),
            (
                FbxLossCode::RotationOrderUnsupported,
                "transform.rotation-order-unsupported",
            ),
            (FbxLossCode::TransformInvalid, "transform.invalid"),
            (FbxLossCode::ScanCapped, "scan.capped"),
        ];
        assert_eq!(FbxLossCode::ALL.len(), expected.len());
        let mut seen = BTreeSet::new();
        for (variant, text) in expected {
            let note = variant.note("detail");
            assert_eq!(note.code.namespace(), "fbx");
            assert_eq!(note.code.local_code(), text);
            assert!(variant.matches(&note));
            assert!(seen.insert(text), "duplicate loss code {text}");
        }
    }
}
