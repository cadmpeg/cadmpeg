// SPDX-License-Identifier: Apache-2.0
//! What the derived records assume or leave out.

use cadmpeg_ir::report::loss::{LossNamespace, LossNote, LossTaxonomy, NamespacedLossKind};
use cadmpeg_ir::report::Severity;

const NAMESPACE: LossNamespace<'static> = cadmpeg_ir::loss_namespace!("mechanism");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MechanismLossCode {
    /// A body states no density, and the default density gives its mass.
    DensityAssumed,
    /// The volume of a body is not measured, so its part has no mass record.
    MassUnmeasured,
    /// A joint or a rigid group names a component inside another component
    /// that a joint or a rigid group names.
    ComponentNested,
    /// A component of a joint or a rigid group has more than one placement.
    ComponentRepeated,
    /// The placement of a component mirrors or shears it.
    PlacementNotRigid,
}

impl MechanismLossCode {
    const fn code(self) -> &'static str {
        match self {
            Self::DensityAssumed => "density.assumed",
            Self::MassUnmeasured => "mass.unmeasured",
            Self::ComponentNested => "component.nested",
            Self::ComponentRepeated => "component.repeated",
            Self::PlacementNotRigid => "placement.not-rigid",
        }
    }

    pub(crate) fn note(self, message: impl Into<String>) -> LossNote {
        let kind = NamespacedLossKind::new(NAMESPACE, self.code(), LossTaxonomy::DecodeDiagnostic);
        LossNote::new(kind, message).with_severity(Severity::Warning)
    }
}
