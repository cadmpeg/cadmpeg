// SPDX-License-Identifier: Apache-2.0
//! Carrier owners of procedural constructions, indexed once per pass.
//!
//! A construction has an owner only when exactly one carrier refers to it.

use std::collections::HashMap;
use std::hash::Hash;

use cadmpeg_ir::geometry::Surface;
use cadmpeg_ir::ids::{ProceduralSurfaceId, SurfaceId};

pub(crate) struct ProceduralOwners<'a, Construction, Carrier> {
    owners: HashMap<&'a Construction, Option<&'a Carrier>>,
}

impl<'a, Construction: Eq + Hash, Carrier> ProceduralOwners<'a, Construction, Carrier> {
    fn new(carriers: impl Iterator<Item = (&'a Construction, &'a Carrier)>) -> Self {
        let mut owners = HashMap::new();
        for (construction, carrier) in carriers {
            owners
                .entry(construction)
                .and_modify(|owner| *owner = None)
                .or_insert(Some(carrier));
        }
        Self { owners }
    }

    /// The sole carrier of `construction`.
    pub(crate) fn owner(&self, construction: &Construction) -> Option<&'a Carrier> {
        self.owners.get(construction).copied().flatten()
    }
}

pub(crate) type SurfaceOwners<'a> = ProceduralOwners<'a, ProceduralSurfaceId, SurfaceId>;

pub(crate) fn index_surface_owners(surfaces: &[Surface]) -> SurfaceOwners<'_> {
    ProceduralOwners::new(surfaces.iter().filter_map(|surface| {
        surface
            .geometry
            .procedural_construction()
            .map(|construction| (construction, &surface.id))
    }))
}
