// SPDX-License-Identifier: Apache-2.0
//! Unique geometry-id to producer-feature index for Creo surface and edge rows.

use std::collections::HashMap;

use cadmpeg_core::decode::unique_entries;
use cadmpeg_ir::design::names::NameKind;

use crate::container::ContainerScan;

pub(in crate::decode) struct ProducerIndex {
    surfaces: HashMap<u32, u32>,
    edges: HashMap<u32, u32>,
}

impl ProducerIndex {
    pub(in crate::decode) fn new(scan: &ContainerScan) -> Self {
        Self::among(scan, |_| true)
    }

    /// The producers of the ids that `wanted` selects.
    pub(in crate::decode) fn among(scan: &ContainerScan, wanted: impl Fn(u32) -> bool) -> Self {
        let surfaces = scan
            .surfaces
            .rows
            .iter()
            .map(|row| (row.id, row.feature_id));
        let edges = scan
            .curves
            .topology_rows
            .iter()
            .map(|row| (row.id, row.feature_id));
        Self {
            surfaces: unique_entries(surfaces.filter(|&(id, _)| wanted(id))),
            edges: unique_entries(edges.filter(|&(id, _)| wanted(id))),
        }
    }

    pub(in crate::decode) fn producer(&self, kind: NameKind, id: u32) -> Option<u32> {
        match kind {
            NameKind::Face | NameKind::Surface => self.surfaces.get(&id).copied(),
            NameKind::Edge => self.edges.get(&id).copied(),
            _ => None,
        }
    }
}
