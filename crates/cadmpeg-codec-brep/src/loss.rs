// SPDX-License-Identifier: Apache-2.0
//! Stable loss vocabulary for standalone Open CASCADE `BRep` decoding.

use cadmpeg_brep::BrepLoss;
use cadmpeg_ir::report::loss::{
    LossKind, LossNamespace, LossNote, LossTaxonomy, NamespacedLossKind,
};
use cadmpeg_ir::report::Severity;

const NAMESPACE: LossNamespace<'static> = cadmpeg_ir::loss_namespace!("brep");

cadmpeg_ir::loss_codes! {
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum BrepLossCode {
    /// Location identity expansion hit its local work bound.
    TopologyLocationIdentityBounded,
    /// A shape was listed twice at the same location; the first record stands.
    TopologyRecordRepeated,
    /// A face stated no surface and no triangulation.
    TopologyFaceSurfaceUnstated,
    /// Non-boundary edge uses on a wire were kept as edge geometry.
    TopologyNonBoundaryIncidenceRetained,
    /// A face on a non-closed surface stated no boundary wire.
    TopologyFaceBoundaryUnstated,
    /// A face boundary wire ran along one seam edge with zero `(u, v)` area.
    TopologyZeroAreaSeamFace,
    /// Equal-matrix pcurves had no matching location chain.
    PcurveLocationAmbiguous,
    /// A 2D parameter-space curve could not enter neutral geometry.
    PcurveNotTransferred,
    /// A free vertex use duplicated an edge endpoint.
    TopologyFreeVertexIncidenceRetained,
    /// A wire edge already had boundary ownership or an earlier wire owner.
    TopologyWireOwnershipRetained,
    /// The file carries no unit metadata; millimeters were assumed.
    DocumentUnitsAssumed,
    /// The file contained no root shape records.
    DocumentEmpty,
}
}

impl BrepLossCode {
    #[must_use]
    const fn code(self) -> &'static str {
        match self {
            Self::TopologyLocationIdentityBounded => "topology.location-identity-bounded",
            Self::TopologyRecordRepeated => "topology.record-repeated",
            Self::TopologyFaceSurfaceUnstated => "topology.face-surface-unstated",
            Self::TopologyNonBoundaryIncidenceRetained => {
                "topology.non-boundary-incidence-retained"
            }
            Self::TopologyFaceBoundaryUnstated => "topology.face-boundary-unstated",
            Self::TopologyZeroAreaSeamFace => "topology.zero-area-seam-face",
            Self::PcurveLocationAmbiguous => "pcurve.location-ambiguous",
            Self::PcurveNotTransferred => "pcurve.not-transferred",
            Self::TopologyFreeVertexIncidenceRetained => "topology.free-vertex-incidence-retained",
            Self::TopologyWireOwnershipRetained => "topology.wire-ownership-retained",
            Self::DocumentUnitsAssumed => "document.units-assumed",
            Self::DocumentEmpty => "document.empty",
        }
    }

    #[must_use]
    const fn severity(self) -> Severity {
        match self {
            Self::DocumentUnitsAssumed
            | Self::DocumentEmpty
            | Self::TopologyRecordRepeated
            | Self::TopologyFreeVertexIncidenceRetained
            | Self::TopologyWireOwnershipRetained => Severity::Info,
            Self::TopologyLocationIdentityBounded
            | Self::TopologyFaceSurfaceUnstated
            | Self::TopologyNonBoundaryIncidenceRetained
            | Self::TopologyFaceBoundaryUnstated
            | Self::TopologyZeroAreaSeamFace
            | Self::PcurveLocationAmbiguous
            | Self::PcurveNotTransferred => Severity::Warning,
        }
    }

    #[must_use]
    const fn taxonomy(self) -> LossTaxonomy {
        match self {
            Self::DocumentUnitsAssumed | Self::DocumentEmpty => LossTaxonomy::DecodeDiagnostic,
            Self::TopologyLocationIdentityBounded
            | Self::TopologyRecordRepeated
            | Self::TopologyFaceSurfaceUnstated
            | Self::TopologyNonBoundaryIncidenceRetained
            | Self::TopologyFaceBoundaryUnstated
            | Self::TopologyZeroAreaSeamFace
            | Self::TopologyFreeVertexIncidenceRetained
            | Self::TopologyWireOwnershipRetained => LossTaxonomy::ObjectRecordsUntransferred,
            Self::PcurveLocationAmbiguous | Self::PcurveNotTransferred => {
                LossTaxonomy::GeometryNotTransferred
            }
        }
    }

    /// Constructs a [`LossNote`] with the stable code, severity, and taxonomy of `self`.
    #[must_use]
    pub(crate) fn note(self, message: impl Into<String>) -> LossNote {
        let kind = LossKind::Namespaced(NamespacedLossKind::new(
            NAMESPACE,
            self.code(),
            self.taxonomy(),
        ));
        LossNote::new(kind, message).with_severity(self.severity())
    }
}

pub(crate) fn from_brep_loss(loss: BrepLoss) -> LossNote {
    match loss {
        BrepLoss::LocationIdentityBounded { message } => {
            BrepLossCode::TopologyLocationIdentityBounded.note(message)
        }
        BrepLoss::RecordRepeated { message } => BrepLossCode::TopologyRecordRepeated.note(message),
        BrepLoss::FaceSurfaceUnstated { message } => {
            BrepLossCode::TopologyFaceSurfaceUnstated.note(message)
        }
        BrepLoss::NonBoundaryIncidenceRetained { message } => {
            BrepLossCode::TopologyNonBoundaryIncidenceRetained.note(message)
        }
        BrepLoss::FaceBoundaryUnstated { message } => {
            BrepLossCode::TopologyFaceBoundaryUnstated.note(message)
        }
        BrepLoss::ZeroAreaSeamFace { message } => {
            BrepLossCode::TopologyZeroAreaSeamFace.note(message)
        }
        BrepLoss::PcurveLocationAmbiguous { message } => {
            BrepLossCode::PcurveLocationAmbiguous.note(message)
        }
        BrepLoss::PcurveNotTransferred { message } => {
            BrepLossCode::PcurveNotTransferred.note(message)
        }
        BrepLoss::FreeVertexIncidenceRetained { message } => {
            BrepLossCode::TopologyFreeVertexIncidenceRetained.note(message)
        }
        BrepLoss::WireOwnershipRetained { message } => {
            BrepLossCode::TopologyWireOwnershipRetained.note(message)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::BrepLossCode;
    use std::collections::BTreeSet;

    #[test]
    fn loss_codes_are_unique_and_well_formed() {
        let mut seen = BTreeSet::new();
        for &code in BrepLossCode::ALL {
            let note = code.note("test");
            let full = note.code.to_string();
            assert!(full.starts_with("brep/"), "unexpected prefix: {full}");
            assert!(
                full.contains('.'),
                "loss code must have family.detail shape: {full}"
            );
            assert!(seen.insert(full), "duplicate loss code");
        }
    }
}
