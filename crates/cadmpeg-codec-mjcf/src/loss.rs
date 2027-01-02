// SPDX-License-Identifier: Apache-2.0
//! What reading and writing an MJCF model leaves out.

use cadmpeg_ir::report::loss::{LossKind, LossNamespace, LossNote, LossTaxonomy};

const NAMESPACE: LossNamespace<'static> = cadmpeg_ir::loss_namespace!("mjcf");

cadmpeg_ir::loss_codes! {
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MjcfLossCode {
    /// The bodies, joints, and geometry of a model are not read.
    ModelDecodePending,
    /// A written model exceeded `MuJoCo`'s nested-body limit and was cut with stiff welds.
    ModelTooDeep,
    /// An external `<include file="..."/>` reference was not followed.
    IncludeNotFollowed,
    /// An external `<mesh file="..."/>` asset was not read.
    ExternalMeshNotRead,
    /// A `<geom>` uses a shape or configuration that is not lowered.
    UnsupportedGeom,
    /// An `<equality>` element is not a supported linear joint coupling.
    UnsupportedEquality,
    /// A model element such as `<tendon>`, `<sensor>`, or non-exclude `<contact>` is not lowered.
    UnsupportedElement,
    /// A numeric, orientation, or reference attribute could not be parsed cleanly.
    InvalidAttribute,
    /// Body mass and inertia could not be derived from its `<geom>` elements.
    InertiaNotDerived,
}
}

impl MjcfLossCode {
    const fn descriptor(self) -> (&'static str, LossTaxonomy) {
        match self {
            Self::ModelDecodePending => {
                ("model.decode-pending", LossTaxonomy::GeometryNotTransferred)
            }
            Self::ModelTooDeep => ("model.too-deep", LossTaxonomy::DecodeDiagnostic),
            Self::IncludeNotFollowed => (
                "include.not-followed",
                LossTaxonomy::AssemblyComponentsExternal,
            ),
            Self::ExternalMeshNotRead => (
                "mesh.external-not-read",
                LossTaxonomy::GeometryNotTransferred,
            ),
            Self::UnsupportedGeom => ("geom.unsupported", LossTaxonomy::GeometryNotTransferred),
            Self::UnsupportedEquality => ("equality.unsupported", LossTaxonomy::DecodeDiagnostic),
            Self::UnsupportedElement => ("element.unsupported", LossTaxonomy::DecodeDiagnostic),
            Self::InvalidAttribute => ("attribute.invalid", LossTaxonomy::DecodeDiagnostic),
            Self::InertiaNotDerived => ("inertia.not-derived", LossTaxonomy::DecodeDiagnostic),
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
            (MjcfLossCode::IncludeNotFollowed, "include.not-followed"),
            (MjcfLossCode::ExternalMeshNotRead, "mesh.external-not-read"),
            (MjcfLossCode::UnsupportedGeom, "geom.unsupported"),
            (MjcfLossCode::UnsupportedEquality, "equality.unsupported"),
            (MjcfLossCode::UnsupportedElement, "element.unsupported"),
            (MjcfLossCode::InvalidAttribute, "attribute.invalid"),
            (MjcfLossCode::InertiaNotDerived, "inertia.not-derived"),
        ];
        assert_eq!(MjcfLossCode::ALL.len(), expected.len());
        for (variant, text) in expected {
            let note = variant.note("detail");
            assert_eq!(note.code.namespace(), "mjcf");
            assert_eq!(note.code.local_code(), text);
        }
    }
}
