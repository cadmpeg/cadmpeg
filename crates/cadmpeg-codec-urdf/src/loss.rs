// SPDX-License-Identifier: Apache-2.0
//! What reading and writing a URDF model leaves out.

use cadmpeg_ir::report::loss::{LossKind, LossNamespace, LossNote, LossTaxonomy};

const NAMESPACE: LossNamespace<'static> = cadmpeg_ir::loss_namespace!("urdf");

cadmpeg_ir::loss_codes! {
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum UrdfLossCode {
    /// The links, joints, and geometry of a model are not read.
    ModelDecodePending,
    /// The root link moves freely, which a model does not state.
    LinkFreeOmitted,
    /// Joints that close a loop are left out.
    JointLoopOmitted,
    /// Motors and springs are left out.
    JointDriveOmitted,
    /// Joints start at zero and not where the document has them.
    JointStartOmitted,
    /// Couplings with a joint that closes a loop are left out.
    CouplingOmitted,
    /// Frictions between surfaces are left out.
    ContactFrictionOmitted,
    /// A gravity that a simulator does not assume is left out.
    SceneGravityOmitted,
    /// Characters without an XML 1.0 form were replaced in the mesh folder name.
    TextCharactersOmitted,
    /// An external `<mesh filename="..."/>` asset was not read.
    ExternalMeshNotRead,
    /// An external `<texture filename="..."/>` asset was not read.
    ExternalTextureNotRead,
    /// A URDF element or geometry primitive is not lowered to CADIR.
    UnsupportedElement,
    /// A numeric, orientation, or material attribute could not be parsed cleanly.
    InvalidAttribute,
    /// The kinematic graph contains a cycle, duplicate link/child, or missing link reference.
    InvalidGraph,
}
}

impl UrdfLossCode {
    const fn descriptor(self) -> (&'static str, LossTaxonomy) {
        use LossTaxonomy::{DecodeDiagnostic, GeometryNotTransferred, MetadataNotTransferred};
        match self {
            Self::ModelDecodePending => ("model.decode-pending", GeometryNotTransferred),
            Self::LinkFreeOmitted => ("link.free-omitted", MetadataNotTransferred),
            Self::JointLoopOmitted => ("joint.loop-omitted", MetadataNotTransferred),
            Self::JointDriveOmitted => ("joint.drive-omitted", MetadataNotTransferred),
            Self::JointStartOmitted => ("joint.start-omitted", MetadataNotTransferred),
            Self::CouplingOmitted => ("coupling.omitted", MetadataNotTransferred),
            Self::ContactFrictionOmitted => ("contact.friction-omitted", MetadataNotTransferred),
            Self::SceneGravityOmitted => ("scene.gravity-omitted", MetadataNotTransferred),
            Self::TextCharactersOmitted => ("text.characters-omitted", MetadataNotTransferred),
            Self::ExternalMeshNotRead => ("mesh.external-not-read", GeometryNotTransferred),
            Self::ExternalTextureNotRead => ("texture.external-not-read", MetadataNotTransferred),
            Self::UnsupportedElement => ("element.unsupported", DecodeDiagnostic),
            Self::InvalidAttribute => ("attribute.invalid", DecodeDiagnostic),
            Self::InvalidGraph => ("graph.invalid", DecodeDiagnostic),
        }
    }

    pub(crate) fn note(self, message: impl Into<String>) -> LossNote {
        let (code, taxonomy) = self.descriptor();
        LossNote::new(LossKind::namespaced(NAMESPACE, code, taxonomy), message)
    }
}

#[cfg(test)]
mod tests {
    use super::UrdfLossCode;

    #[test]
    fn every_loss_code_spells_its_pinned_string() {
        let expected = [
            (UrdfLossCode::ModelDecodePending, "model.decode-pending"),
            (UrdfLossCode::LinkFreeOmitted, "link.free-omitted"),
            (UrdfLossCode::JointLoopOmitted, "joint.loop-omitted"),
            (UrdfLossCode::JointDriveOmitted, "joint.drive-omitted"),
            (UrdfLossCode::JointStartOmitted, "joint.start-omitted"),
            (UrdfLossCode::CouplingOmitted, "coupling.omitted"),
            (
                UrdfLossCode::ContactFrictionOmitted,
                "contact.friction-omitted",
            ),
            (UrdfLossCode::SceneGravityOmitted, "scene.gravity-omitted"),
            (
                UrdfLossCode::TextCharactersOmitted,
                "text.characters-omitted",
            ),
            (UrdfLossCode::ExternalMeshNotRead, "mesh.external-not-read"),
            (
                UrdfLossCode::ExternalTextureNotRead,
                "texture.external-not-read",
            ),
            (UrdfLossCode::UnsupportedElement, "element.unsupported"),
            (UrdfLossCode::InvalidAttribute, "attribute.invalid"),
            (UrdfLossCode::InvalidGraph, "graph.invalid"),
        ];
        assert_eq!(UrdfLossCode::ALL.len(), expected.len());
        for (variant, text) in expected {
            let note = variant.note("detail");
            assert_eq!(note.code.namespace(), "urdf");
            assert_eq!(note.code.local_code(), text);
        }
    }
}
