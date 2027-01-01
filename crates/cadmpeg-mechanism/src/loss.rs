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
    /// A component states no placement, and stands at the origin of its owner.
    PlacementAssumed,
    /// The current state holds a component out of the product.
    ComponentAbsent,
    /// The document does not state its current state in full.
    StateUnresolved,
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
    /// A link model does not state a joint.
    JointNotInModel,
    /// A link model does not state a limit of a joint.
    JointLimitOmitted,
    /// A link model does not state a drive of a joint.
    JointDriveOmitted,
    /// A link model starts at rest and the source states a speed.
    BodyVelocityOmitted,
    /// A face has no mesh.
    FaceUnmeshed,
    /// A link has no mass and takes a light one.
    MassAssumed,
    /// A link states moments of inertia that no body has.
    InertiaRaised,
    /// A body collides as its convex hull and states another collider.
    ColliderHull,
    /// A body without a volume does not collide.
    ColliderFlat,
    /// A placement stretches a primitive collider to a shape that is none.
    ColliderStretched,
    /// A link model does not state a coupling.
    CouplingNotInModel,
    /// A link model has no design history.
    FeatureNotInModel,
    /// A body has one color in a link model, and its faces have others.
    FaceColorOmitted,
    /// A body has no surface to show.
    BodyWithoutSurface,
    /// A link model has one friction and no restitution.
    MaterialResponseOmitted,
}

impl MechanismLossCode {
    const fn code(self) -> &'static str {
        match self {
            Self::DensityAssumed => "density.assumed",
            Self::MassUnmeasured => "mass.unmeasured",
            Self::MeshWithoutBody => "mesh.without-body",
            Self::ComponentRepeated => "component.repeated",
            Self::PlacementAssumed => "placement.assumed",
            Self::ComponentAbsent => "component.absent",
            Self::StateUnresolved => "state.unresolved",
            Self::PlacementNotRigid => "placement.not-rigid",
            Self::JointWithoutMotion => "joint.without-motion",
            Self::MateOpen => "mate.open",
            Self::MatesWithoutJoint => "mates.without-joint",
            Self::JointOutsideTree => "joint.outside-tree",
            Self::MassOfSeveralParts => "mass.of-several-parts",
            Self::JointNotInModel => "joint.not-in-model",
            Self::JointLimitOmitted => "joint.limit-omitted",
            Self::JointDriveOmitted => "joint.drive-omitted",
            Self::BodyVelocityOmitted => "body.velocity-omitted",
            Self::FaceUnmeshed => "face.unmeshed",
            Self::MassAssumed => "mass.assumed",
            Self::InertiaRaised => "inertia.raised",
            Self::ColliderHull => "collider.hull",
            Self::ColliderFlat => "collider.flat",
            Self::ColliderStretched => "collider.stretched",
            Self::CouplingNotInModel => "coupling.not-in-model",
            Self::FeatureNotInModel => "feature.not-in-model",
            Self::FaceColorOmitted => "face.color-omitted",
            Self::BodyWithoutSurface => "body.without-surface",
            Self::MaterialResponseOmitted => "material.response-omitted",
        }
    }

    /// Whether `loss` has this code.
    pub(crate) fn names(self, loss: &LossNote) -> bool {
        loss.code.namespace() == "mechanism" && loss.code.local_code() == self.code()
    }

    pub(crate) fn note(self, message: impl Into<String>) -> LossNote {
        let kind = NamespacedLossKind::new(NAMESPACE, self.code(), LossTaxonomy::DecodeDiagnostic);
        LossNote::new(kind, message).with_severity(Severity::Warning)
    }
}
