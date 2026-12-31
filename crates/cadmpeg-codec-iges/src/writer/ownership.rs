// SPDX-License-Identifier: Apache-2.0
//! Preserve source dependency for carriers without standalone topology.

use super::{source_sequence, EntityStatus};
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::geometry::Surface;
use cadmpeg_ir::ids::SurfaceId;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::queries::carrier_display::{CarrierRef, LooseCarriers, UsedCarriers, WireCarriers};
use cadmpeg_ir::{CadIr, SourceGeometryRole, SourceObjectAssociation};
use std::collections::{BTreeMap, BTreeSet};

pub(super) struct SourceOwnership<'ir> {
    statuses: BTreeMap<u32, EntityStatus>,
    owned_surfaces: BTreeSet<&'ir SurfaceId>,
    loose: LooseCarriers<'ir>,
}

impl<'ir> SourceOwnership<'ir> {
    pub(super) fn build(
        ctx: &DecodeContext<'_>,
        token: NativeToken,
        ir: &'ir CadIr,
    ) -> Result<Self, CodecError> {
        let own_curves = (ir.geometry.coedges.iter())
            .filter_map(|coedge| Some(&coedge.use_curve.as_ref()?.curve))
            .collect::<BTreeSet<_>>();
        let loose = LooseCarriers::beside_left_out(
            ctx,
            &ir.geometry,
            &UsedCarriers::of(&ir.geometry, WireCarriers::OfTheBody),
            |carrier| !matches!(carrier, CarrierRef::Curve(curve) if own_curves.contains(curve)),
        )?;
        let mut owned_surfaces = BTreeSet::new();
        for face in &ir.geometry.faces {
            owned_surfaces.insert(&face.surface);
        }
        let mut statuses = BTreeMap::new();
        for record in ir
            .native
            .own(token)
            .into_iter()
            .filter_map(|namespace| namespace.arenas().get("entities"))
            .flatten()
        {
            let status = match record
                .field("subordinate_status")
                .and_then(|value| value.as_i64())
            {
                Some(1) if record.field("use_flag").and_then(|value| value.as_i64()) == Some(5) => {
                    EntityStatus::ParameterCurve
                }
                Some(1) => EntityStatus::PhysicallyDependent,
                Some(2) => EntityStatus::LogicallyDependent,
                Some(3) => EntityStatus::BothDependent,
                _ => continue,
            };
            statuses.insert(
                match record
                    .field("directory_sequence")
                    .and_then(|value| value.as_u64())
                    .and_then(|sequence| u32::try_from(sequence).ok())
                {
                    Some(sequence) => sequence,
                    None => continue,
                },
                status,
            );
        }
        Ok(Self {
            statuses,
            owned_surfaces,
            loose,
        })
    }

    /// Whether `carrier`, which no written entity states, gets an entity of its
    /// own. The own curve of a coedge and a carrier that only a construction
    /// names get none.
    pub(super) fn stands_alone(&self, carrier: CarrierRef<'_>) -> bool {
        self.loose.contains(carrier)
    }

    pub(super) fn status(&self, source: Option<&SourceObjectAssociation>) -> EntityStatus {
        let status = source_sequence(source)
            .and_then(|sequence| self.statuses.get(&sequence))
            .copied()
            .unwrap_or(EntityStatus::Independent);
        if source.is_some_and(|source| source.geometry_role == Some(SourceGeometryRole::Support)) {
            physically_dependent(status)
        } else {
            status
        }
    }

    pub(super) fn topology_status(&self, source: Option<&SourceObjectAssociation>) -> EntityStatus {
        let status = self.status(source);
        if source.and_then(|source| source.geometry_role).is_none() {
            physically_dependent(status)
        } else {
            status
        }
    }

    pub(super) fn surface_status(&self, surface: &Surface) -> Option<EntityStatus> {
        let status = self.status(surface.source_object.as_ref());
        // A dependent flag without an exported owner is still transferred as
        // standalone geometry by some importers. Withhold that orphan instead.
        let free = !status.is_physically_dependent()
            && self.stands_alone(CarrierRef::Surface(&surface.id));
        (free || self.owned_surfaces.contains(&surface.id)).then_some(status)
    }
}

const fn physically_dependent(status: EntityStatus) -> EntityStatus {
    match status {
        EntityStatus::Independent | EntityStatus::Definition => EntityStatus::PhysicallyDependent,
        EntityStatus::LogicallyDependent => EntityStatus::BothDependent,
        status => status,
    }
}
