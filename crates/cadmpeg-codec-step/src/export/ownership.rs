// SPDX-License-Identifier: Apache-2.0
//! Referenced construction carriers cannot become independent export roots.

use cadmpeg_core::{decode::DecodeContext, CodecError};
use cadmpeg_ir::{
    geometry::SolvedCurveGeometry, index::FastBuildHasher, schema::EntitySchema, CadIr,
};

use super::{FastMap, FastSet};

pub(super) fn construction_supports<'a>(
    ir: &'a CadIr,
    ctx: &DecodeContext<'_>,
    resolve: impl Fn(&str) -> Option<&'a str>,
) -> Result<FastSet<&'a str>, CodecError> {
    let mut supports = FastSet::default();
    let mut visit = |id: &str| {
        if let Some(borrowed) = resolve(id) {
            supports.insert(borrowed);
        }
        Ok(())
    };
    for curve in &ir.geometry.curves {
        let Some(mut geometry) = curve.geometry.solved() else {
            continue;
        };
        while let SolvedCurveGeometry::Transformed(placed) = geometry {
            geometry = placed.basis();
        }
        if let SolvedCurveGeometry::Composite { segments, .. } = geometry {
            for segment in segments {
                visit(segment.curve.as_str())?;
            }
        }
    }
    for surface in &ir.geometry.procedural_surfaces {
        surface.visit_references(ctx, &mut visit)?;
    }
    for curve in &ir.geometry.procedural_curves {
        curve.visit_references(ctx, &mut visit)?;
    }
    for pcurve in &ir.geometry.pcurves {
        pcurve.visit_references(ctx, &mut visit)?;
    }
    Ok(supports)
}

fn is_independent(source: Option<&cadmpeg_ir::SourceObjectAssociation>) -> bool {
    source.and_then(|source| source.geometry_role)
        == Some(cadmpeg_ir::SourceGeometryRole::Independent)
}

pub(super) fn is_support(
    id: &str,
    source: Option<&cadmpeg_ir::SourceObjectAssociation>,
    construction_supports: &FastSet<&str>,
) -> bool {
    let role = source.and_then(|source| source.geometry_role);
    role == Some(cadmpeg_ir::SourceGeometryRole::Support)
        || (role != Some(cadmpeg_ir::SourceGeometryRole::Independent)
            && construction_supports.contains(id))
}

/// Carriers that only a construction names, with the carriers that construction
/// serves.
///
/// A carrier is construction-only when each construction naming it is a
/// procedural curve or surface with one owning carrier, or a coedge that holds
/// it as its local curve. A carrier that a pcurve, a composite curve, a face,
/// an edge or a vertex names is not construction-only, and neither is one the
/// source states as independent geometry.
#[derive(Default)]
pub(super) struct ConstructionOnly<'a> {
    /// Owning carrier of each procedural curve or surface that names the key.
    procedural_owners: FastMap<&'a str, Vec<&'a str>>,
    /// Edge of each coedge that holds the key as its local curve.
    coedge_edges: FastMap<&'a str, Vec<&'a str>>,
}

impl<'a> ConstructionOnly<'a> {
    pub(super) fn new(
        ir: &'a CadIr,
        ctx: &DecodeContext<'_>,
        resolve: impl Fn(&str) -> Option<&'a str>,
        curve_owners: &cadmpeg_ir::document::ProceduralOwners<'a, cadmpeg_ir::ids::CurveId>,
        surface_owners: &cadmpeg_ir::document::ProceduralOwners<'a, cadmpeg_ir::ids::SurfaceId>,
    ) -> Result<Self, CodecError> {
        let mut named_elsewhere = FastSet::default();
        let mut name = |id: &str| {
            if let Some(borrowed) = resolve(id) {
                named_elsewhere.insert(borrowed);
            }
            Ok(())
        };
        for pcurve in &ir.geometry.pcurves {
            pcurve.visit_references(ctx, &mut name)?;
        }
        for curve in &ir.geometry.curves {
            let Some(mut geometry) = curve.geometry.solved() else {
                continue;
            };
            while let SolvedCurveGeometry::Transformed(placed) = geometry {
                geometry = placed.basis();
            }
            if let SolvedCurveGeometry::Composite { segments, .. } = geometry {
                for segment in segments {
                    name(segment.curve.as_str())?;
                }
            }
        }
        for edge in &ir.geometry.edges {
            if let Some(curve) = edge.carrier.curve() {
                name(curve.as_str())?;
            }
        }
        for face in &ir.geometry.faces {
            name(face.surface.as_str())?;
        }
        for vertex in &ir.geometry.vertices {
            name(vertex.point.as_str())?;
        }
        for surface in &ir.geometry.surfaces {
            if is_independent(surface.source_object.as_ref()) {
                name(surface.id.as_str())?;
            }
        }
        for curve in &ir.geometry.curves {
            if is_independent(curve.source_object.as_ref()) {
                name(curve.id.as_str())?;
            }
        }
        for point in &ir.geometry.points {
            if is_independent(point.source_object.as_ref()) {
                name(point.id.as_str())?;
            }
        }

        let mut procedural_owners: FastMap<&'a str, Vec<&'a str>> = FastMap::default();
        let mut record = |id: &str, owner: Option<&'a str>| {
            let Some(borrowed) = resolve(id) else {
                return;
            };
            if named_elsewhere.contains(borrowed) {
                return;
            }
            match owner {
                Some(owner) => procedural_owners.entry(borrowed).or_default().push(owner),
                None => {
                    named_elsewhere.insert(borrowed);
                    procedural_owners.remove(borrowed);
                }
            }
        };
        for curve in &ir.geometry.procedural_curves {
            let owner = curve_owners
                .get(curve.id.as_str())
                .map(cadmpeg_ir::ids::CurveId::as_str);
            curve.visit_references(ctx, &mut |id| {
                record(id, owner);
                Ok(())
            })?;
        }
        for surface in &ir.geometry.procedural_surfaces {
            let owner = surface_owners
                .get(surface.id.as_str())
                .map(cadmpeg_ir::ids::SurfaceId::as_str);
            surface.visit_references(ctx, &mut |id| {
                record(id, owner);
                Ok(())
            })?;
        }

        let mut coedge_edges: FastMap<&'a str, Vec<&'a str>> =
            FastMap::with_capacity_and_hasher(0, FastBuildHasher::default());
        for coedge in &ir.geometry.coedges {
            if let Some(use_) = &coedge.use_curve {
                let curve_id = use_.curve.as_str();
                if !named_elsewhere.contains(curve_id) {
                    coedge_edges
                        .entry(curve_id)
                        .or_default()
                        .push(coedge.edge.as_str());
                }
            }
        }
        for list in procedural_owners.values_mut() {
            list.sort_unstable();
            list.dedup();
        }
        for list in coedge_edges.values_mut() {
            list.sort_unstable();
            list.dedup();
        }
        Ok(Self {
            procedural_owners,
            coedge_edges,
        })
    }

    /// The carriers that are named by constructions only, and that the written
    /// geometry stands without.
    ///
    /// Every coedge that holds such a carrier has its edge written on a
    /// written curve. Every procedural owner that names it `stands` in the
    /// file, or is not `emitted` and is itself such a carrier.
    pub(super) fn written_around(
        &self,
        stands: impl Fn(&str) -> bool,
        emitted: impl Fn(&str) -> bool,
        curve_written: impl Fn(&str) -> bool,
        edge_curve: impl Fn(&str) -> Option<&'a str>,
    ) -> FastSet<&'a str> {
        let carriers = self.procedural_owners.keys().chain(
            self.coedge_edges
                .keys()
                .filter(|id| !self.procedural_owners.contains_key(*id)),
        );
        // A carrier waits on each owner that does not stand. An owner that was
        // not emitted can still be a construction-only carrier of its own; an
        // emitted one cannot, so its inputs never become ready. Neither does a
        // cycle of owners that do not stand.
        let mut ready: Vec<&'a str> = Vec::new();
        let mut waiting: FastMap<&'a str, usize> = FastMap::default();
        let mut dependents: FastMap<&'a str, Vec<&'a str>> = FastMap::default();
        for &id in carriers {
            let edges_written = self
                .coedge_edges
                .get(id)
                .into_iter()
                .flatten()
                .all(|edge| edge_curve(edge).is_some_and(&curve_written));
            if !edges_written {
                continue;
            }
            let mut pending = 0;
            for &owner in self.procedural_owners.get(id).into_iter().flatten() {
                if !stands(owner) {
                    if !emitted(owner) {
                        dependents.entry(owner).or_default().push(id);
                    }
                    pending += 1;
                }
            }
            if pending == 0 {
                ready.push(id);
            } else {
                waiting.insert(id, pending);
            }
        }
        let mut construction_only = FastSet::default();
        while let Some(id) = ready.pop() {
            construction_only.insert(id);
            for &dependent in dependents.get(id).into_iter().flatten() {
                if let Some(pending) = waiting.get_mut(dependent) {
                    *pending -= 1;
                    if *pending == 0 {
                        ready.push(dependent);
                    }
                }
            }
        }
        construction_only
    }
}
