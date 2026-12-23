// SPDX-License-Identifier: Apache-2.0
//! Names from the geometry ids the file stores.
//!
//! Creo gives each surface and each edge of the model a geometry id and
//! records the feature that generated it (`srf_array.feat_id`, the curve
//! topology row's `feat_id`). A face carries its surface's id. A name states
//! that feature and no role, since the file names no role; the id is an
//! allocation and stays in the native name (§5.7).

use cadmpeg_ir::geometry::InlineCurve;
use cadmpeg_ir::geometry::InlineSurface;
use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::names::{
    NameEntry, NameKind, NameTable, NativeName, NativeNameValue, TopoName,
};
use cadmpeg_ir::design::refs::EntityRef;
use cadmpeg_ir::design::selection::{PickTarget, Picked, Witness};
use cadmpeg_ir::document::CadIr;

use crate::container::ContainerScan;

pub(in crate::decode) const FACE: &str = "creo:visibgeom:face#";
pub(in crate::decode) const SURFACE: &str = "creo:visibgeom:surface#";
pub(in crate::decode) const EDGE: &str = "creo:visibgeom:edge#";
pub(super) const FEATURE: &str = "creo:model:feature#";

pub(super) fn native(id: u32) -> NativeName {
    NativeName {
        codec: cadmpeg_ir::codec_id!("creo"),
        value: NativeNameValue::Integers(vec![i64::from(id)]),
    }
}

/// The producing feature of each geometry id that exactly one source row
/// owns, and the timeline index of each feature the design holds.
pub(in crate::decode) struct Names {
    surfaces: BTreeMap<u32, u32>,
    edges: BTreeMap<u32, u32>,
    order: BTreeMap<FeatureId, usize>,
    witnesses: BTreeMap<(NameKind, u32), Witness>,
}

fn unique(rows: impl Iterator<Item = (u32, u32)>) -> BTreeMap<u32, u32> {
    let mut owners = BTreeMap::new();
    let mut repeated = BTreeSet::new();
    for (id, feature) in rows {
        if owners.insert(id, feature).is_some() {
            repeated.insert(id);
        }
    }
    owners.retain(|id, _| !repeated.contains(id));
    owners
}

impl Names {
    /// `order` lists the design's features in timeline order.
    pub(super) fn new<'a>(
        scan: &ContainerScan,
        order: impl IntoIterator<Item = &'a FeatureId>,
    ) -> Self {
        Self {
            witnesses: BTreeMap::new(),
            surfaces: unique(
                scan.surfaces
                    .rows
                    .iter()
                    .map(|row| (row.id, row.feature_id)),
            ),
            edges: unique(
                scan.curves
                    .topology_rows
                    .iter()
                    .map(|row| (row.id, row.feature_id)),
            ),
            order: order
                .into_iter()
                .enumerate()
                .map(|(index, feature)| (feature.clone(), index))
                .collect(),
        }
    }

    /// Retains carrier geometry for picks without asserting input-state trims.
    pub(super) fn retain_witnesses(&mut self, ir: &CadIr) {
        for curve in &ir.geometry.curves {
            let Some(id) =
                crate::identity::numbered_identity(curve.id.as_str(), "creo:visibgeom:curve#")
            else {
                continue;
            };
            if let Some(carrier) = curve.geometry.solved().and_then(InlineCurve::from_solved) {
                self.witnesses.insert(
                    (NameKind::Edge, id),
                    Witness {
                        curves: vec![carrier],
                        ..Witness::default()
                    },
                );
            }
        }
        for face in &ir.geometry.faces {
            let Some(id) = crate::identity::numbered_identity(face.id.as_str(), FACE) else {
                continue;
            };
            let Some(surface) = ir.geometry.surfaces.iter().find(|s| s.id == face.surface) else {
                continue;
            };
            if let Some(carrier) = surface
                .geometry
                .solved()
                .and_then(InlineSurface::from_solved)
            {
                self.witnesses.insert(
                    (NameKind::Face, id),
                    Witness {
                        surface: Some(carrier),
                        ..Witness::default()
                    },
                );
            }
        }
    }

    /// Whether the timeline lists `feature`.
    pub(super) fn lists(&self, feature: &FeatureId) -> bool {
        self.order.contains_key(feature)
    }

    /// Whether the timeline lists `feature` before `holder`.
    pub(super) fn precedes(&self, feature: &FeatureId, holder: &FeatureId) -> bool {
        self.order
            .get(feature)
            .zip(self.order.get(holder))
            .is_some_and(|(feature, holder)| feature < holder)
    }

    pub(in crate::decode) fn producer(&self, kind: NameKind, id: u32) -> Option<FeatureId> {
        let owner = match kind {
            NameKind::Face | NameKind::Surface => self.surfaces.get(&id),
            NameKind::Edge => self.edges.get(&id),
            _ => None,
        }?;
        FeatureId::mint(format!("{FEATURE}{owner}"))
            .ok()
            .filter(|feature| self.order.contains_key(feature))
    }

    fn name(kind: NameKind, feature: FeatureId) -> TopoName {
        TopoName::Generated {
            kind,
            feature,
            role: None,
            generator: None,
            index: None,
        }
    }

    fn entry(&self, kind: NameKind, id: u32) -> NameEntry {
        NameEntry {
            name: self
                .producer(kind, id)
                .map(|feature| Self::name(kind, feature)),
            native: Some(native(id)),
        }
    }

    /// A pick, by the selecting feature's input state, of the entity with
    /// geometry id `id`: by its name where its producer comes before the
    /// selecting feature, and by its native name otherwise.
    pub(super) fn pick(&self, kind: NameKind, id: u32, holder: &FeatureId) -> Picked {
        let producer = self
            .producer(kind, id)
            .filter(|producer| self.precedes(producer, holder));
        let target = match producer {
            Some(feature) => PickTarget::Entity(Self::name(kind, feature)),
            None => PickTarget::Native { within: None },
        };
        Picked {
            target,
            context: None,
            native: Some(native(id)),
            domain: None,
            witness: self.witnesses.get(&(kind, id)).cloned(),
            resolved: None,
            resolution: None,
        }
    }

    /// The name table of the current geometry: every face, surface, and edge
    /// whose record id carries a geometry id.
    pub(super) fn table(
        &self,
        ctx: &DecodeContext<'_>,
        ir: &CadIr,
    ) -> Result<NameTable, CodecError> {
        let mut entries = BTreeMap::new();
        let numbered = |id: &str, prefix: &str| crate::identity::numbered_identity(id, prefix);
        for face in &ir.geometry.faces {
            if let Some(id) = numbered(face.id.as_str(), FACE) {
                ctx.charge_entities(1, "project Creo v11 name")?;
                entries.insert(
                    EntityRef::Face(face.id.clone()),
                    self.entry(NameKind::Face, id),
                );
            }
        }
        for surface in &ir.geometry.surfaces {
            if let Some(id) = numbered(surface.id.as_str(), SURFACE) {
                ctx.charge_entities(1, "project Creo v11 name")?;
                entries.insert(
                    EntityRef::Surface(surface.id.clone()),
                    self.entry(NameKind::Surface, id),
                );
            }
        }
        for edge in &ir.geometry.edges {
            if let Some(id) = numbered(edge.id.as_str(), EDGE) {
                ctx.charge_entities(1, "project Creo v11 name")?;
                entries.insert(
                    EntityRef::Edge(edge.id.clone()),
                    self.entry(NameKind::Edge, id),
                );
            }
        }
        Ok(NameTable::from(entries))
    }
}

#[cfg(test)]
mod tests;

mod witnesses;
