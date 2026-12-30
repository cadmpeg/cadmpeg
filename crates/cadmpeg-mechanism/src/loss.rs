// SPDX-License-Identifier: Apache-2.0
//! What the derived records assume or leave out.

use cadmpeg_ir::report::loss::{LossNamespace, LossNote, LossTaxonomy, NamespacedLossKind};
use cadmpeg_ir::report::Severity;

const NAMESPACE: LossNamespace<'static> = cadmpeg_ir::loss_namespace!("mechanism");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MechanismLossCode {
    /// A body states no density, and the default density gives its mass.
    DensityAssumed,
    /// The volume of a part is not measured, so it has no mass record.
    MassUnmeasured,
    /// A mesh that is no body has no collider.
    MeshWithoutBody,
    /// A component of a joint or a rigid group has more than one placement.
    ComponentRepeated,
    /// The placement of a component mirrors or shears it.
    PlacementNotRigid,
    /// A relation between two parts states no geometry that is read, so it
    /// holds neither of them.
    JointWithoutMotion,
    /// A mate states a range or a value that is not read, so its parts move
    /// further than the source lets them.
    MateOpen,
    /// The mates between two parts leave a motion that no joint states, so they
    /// move apart.
    MatesWithoutJoint,
    /// A joint names the part that it moves first, and a tree cannot hold it.
    JointOutsideTree,
    /// A stated mass covers parts that move apart from each other.
    MassOfSeveralParts,
}

impl MechanismLossCode {
    const fn code(self) -> &'static str {
        match self {
            Self::DensityAssumed => "density.assumed",
            Self::MassUnmeasured => "mass.unmeasured",
            Self::MeshWithoutBody => "mesh.without-body",
            Self::ComponentRepeated => "component.repeated",
            Self::PlacementNotRigid => "placement.not-rigid",
            Self::JointWithoutMotion => "joint.without-motion",
            Self::MateOpen => "mate.open",
            Self::MatesWithoutJoint => "mates.without-joint",
            Self::JointOutsideTree => "joint.outside-tree",
            Self::MassOfSeveralParts => "mass.of-several-parts",
        }
    }

    pub(crate) fn note(self, message: impl Into<String>) -> LossNote {
        let kind = NamespacedLossKind::new(NAMESPACE, self.code(), LossTaxonomy::DecodeDiagnostic);
        LossNote::new(kind, message).with_severity(Severity::Warning)
    }
}
