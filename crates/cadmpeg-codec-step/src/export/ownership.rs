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
/// procedural curve with one owning carrier, or a coedge that holds it as its
/// local curve. A carrier that a procedural surface, a pcurve, a composite
/// curve, a face, an edge or a vertex names is not construction-only.
#[derive(Default)]
pub(super) struct ConstructionOnly<'a> {
    /// Owning curve of each procedural curve that names the key.
    procedural_owners: FastMap<&'a str, Vec<&'a str>>,
    /// Edge of each coedge that holds the key as its local curve.
    coedge_edges: FastMap<&'a str, Vec<&'a str>>,
}

impl<'a> ConstructionOnly<'a> {
    pub(super) fn new(
        ir: &'a CadIr,
        ctx: &DecodeContext<'_>,
        resolve: impl Fn(&str) -> Option<&'a str>,
    ) -> Result<Self, CodecError> {
        let mut named_elsewhere = FastSet::default();
        let mut name = |id: &str| {
            if let Some(borrowed) = resolve(id) {
                named_elsewhere.insert(borrowed);
            }
            Ok(())
        };
        for surface in &ir.geometry.procedural_surfaces {
            surface.visit_references(ctx, &mut name)?;
        }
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

        let mut procedural_owners: FastMap<&'a str, Vec<&'a str>> = FastMap::default();
        let owners = ir.geometry.procedural_curve_owners();
        for curve in &ir.geometry.procedural_curves {
            let owner = owners.get(curve.id.as_str());
            curve.visit_references(ctx, &mut |id| {
                let Some(borrowed) = resolve(id) else {
                    return Ok(());
                };
                if named_elsewhere.contains(borrowed) {
                    return Ok(());
                }
                match owner {
                    Some(owner) => {
                        procedural_owners
                            .entry(borrowed)
                            .or_default()
                            .push(owner.as_str());
                    }
                    None => {
                        named_elsewhere.insert(borrowed);
                        procedural_owners.remove(borrowed);
                    }
                }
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

    /// Whether the carrier is named by a construction only, and the written
    /// geometry stands without it: every procedural curve naming it has its
    /// own solved carrier written, and every coedge that holds it has its edge
    /// written on a written curve.
    pub(super) fn is_written_around(
        &self,
        id: &str,
        curve_written: impl Fn(&str) -> bool,
        edge_curve: impl Fn(&str) -> Option<&'a str>,
    ) -> bool {
        let owners = self.procedural_owners.get(id);
        let edges = self.coedge_edges.get(id);
        if owners.is_none() && edges.is_none() {
            return false;
        }
        owners
            .into_iter()
            .flatten()
            .all(|owner| curve_written(owner))
            && edges
                .into_iter()
                .flatten()
                .all(|edge| edge_curve(edge).is_some_and(&curve_written))
    }
}
