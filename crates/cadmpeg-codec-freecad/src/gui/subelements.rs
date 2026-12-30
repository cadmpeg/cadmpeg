// SPDX-License-Identifier: Apache-2.0
//! The lists of a view provider that hold one entry for each face, edge, or
//! vertex of the displayed shape.

use std::collections::HashSet;

use cadmpeg_core::CodecError;
use cadmpeg_ir::appearance::AppearanceTarget;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::identity_hash::FastBuildHasher;
use cadmpeg_ir::ids::{AppearanceBindingId, AppearanceId};

use super::plan::AppearancePlan;
use super::shape_index::{displayed_shape_topology, GuiLookups, IdIndex, TopologyIndex};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Subelement {
    Face,
    Edge,
    Vertex,
}

impl Subelement {
    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Face => "Face",
            Self::Edge => "Edge",
            Self::Vertex => "Vertex",
        }
    }

    pub(super) fn index<'t, 'i>(self, topology: &'t TopologyIndex<'i>) -> &'t IdIndex<'i> {
        match self {
            Self::Face => &topology.faces,
            Self::Edge => &topology.edges,
            Self::Vertex => &topology.vertices,
        }
    }

    pub(super) fn target(self, ir: &CadIr, position: usize) -> AppearanceTarget {
        let geometry = &ir.geometry;
        match self {
            Self::Face => AppearanceTarget::Face(geometry.faces[position].id.clone()),
            Self::Edge => AppearanceTarget::Edge(geometry.edges[position].id.clone()),
            Self::Vertex => AppearanceTarget::Vertex(geometry.vertices[position].id.clone()),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Spread {
    Whole,
    Each,
    NoShape,
    Mismatch { mapped: usize },
}

pub(super) struct Subelements<'l, 's, 'i> {
    kind: Subelement,
    index: &'l IdIndex<'i>,
    groups: Vec<Vec<&'s str>>,
    pub(super) unbound: usize,
    holds_payload: bool,
}

impl<'l, 's, 'i> Subelements<'l, 's, 'i> {
    pub(super) fn of(
        object_id: &str,
        kind: Subelement,
        lookups: &'l GuiLookups<'s, 'i>,
    ) -> Result<Self, CodecError> {
        Ok(Self {
            kind,
            index: kind.index(&lookups.topology),
            groups: displayed_shape_topology(object_id, &lookups.shapes, kind.name())?,
            unbound: lookups.unbound_count(object_id, kind.name()),
            holds_payload: lookups.shapes.holds_payload(object_id)?,
        })
    }

    pub(super) fn spread(&self, count: usize) -> Spread {
        let mapped = self.groups.len().max(self.unbound);
        if count == 1 {
            Spread::Whole
        } else if mapped == 0 && (count == 0 || !self.holds_payload) {
            Spread::NoShape
        } else if mapped == count {
            Spread::Each
        } else {
            Spread::Mismatch { mapped }
        }
    }

    pub(super) fn at(&self, spread: Spread, index: usize) -> impl Iterator<Item = &'s str> + '_ {
        let groups = match spread {
            Spread::Whole => &self.groups[..],
            Spread::Each => self.groups.get(index..=index).unwrap_or_default(),
            Spread::NoShape | Spread::Mismatch { .. } => &[],
        };
        groups.iter().flatten().copied()
    }

    pub(super) fn len(&self) -> usize {
        self.groups.len()
    }

    pub(super) fn bind(
        &self,
        ir: &CadIr,
        plan: &mut AppearancePlan,
        topology_ids: impl Iterator<Item = &'s str>,
        appearance: &AppearanceId,
        object_id: &str,
        mut id: impl FnMut(&AppearancePlan, &str) -> Result<AppearanceBindingId, CodecError>,
    ) -> Result<usize, CodecError> {
        let mut seen = HashSet::<_, FastBuildHasher>::default();
        let start = plan.bindings.len();
        for topology_id in topology_ids {
            if !seen.insert(topology_id) {
                continue;
            }
            let Some(position) = self.index.position(topology_id) else {
                continue;
            };
            let id = id(plan, topology_id)?;
            plan.bind(id, self.kind.target(ir, position), appearance, object_id);
        }
        Ok(plan.bindings.len() - start)
    }
}
