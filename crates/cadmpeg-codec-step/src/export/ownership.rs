// SPDX-License-Identifier: Apache-2.0
//! Referenced construction carriers cannot become independent export roots.

use cadmpeg_core::{decode::DecodeContext, CodecError};
use cadmpeg_ir::{geometry::SolvedCurveGeometry, schema::EntitySchema, CadIr};
use std::collections::{BTreeMap, BTreeSet};

pub(super) fn construction_supports(
    ir: &CadIr,
    ctx: &DecodeContext<'_>,
) -> Result<BTreeSet<String>, CodecError> {
    let mut supports = BTreeSet::new();
    let mut visit = |id: &str| {
        if !supports.contains(id) {
            let id = id.to_owned();
            supports.insert(id);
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
    construction_supports: &BTreeSet<String>,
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
pub(super) struct ConstructionOnly {
    /// Owning curve of each procedural curve that names the key.
    procedural_owners: BTreeMap<String, BTreeSet<String>>,
    /// Edge of each coedge that holds the key as its local curve.
    coedge_edges: BTreeMap<String, BTreeSet<String>>,
}

impl ConstructionOnly {
    pub(super) fn new(ir: &CadIr, ctx: &DecodeContext<'_>) -> Result<Self, CodecError> {
        let mut named_elsewhere = BTreeSet::new();
        let mut procedural_owners: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        let owners = ir.geometry.procedural_curve_owners();
        for curve in &ir.geometry.procedural_curves {
            let owner = owners.get(curve.id.as_str());
            curve.visit_references(ctx, &mut |id| {
                match owner {
                    Some(owner) => {
                        procedural_owners
                            .entry(id.to_owned())
                            .or_default()
                            .insert(owner.as_str().to_owned());
                    }
                    None => {
                        named_elsewhere.insert(id.to_owned());
                    }
                }
                Ok(())
            })?;
        }
        let mut name = |id: &str| {
            named_elsewhere.insert(id.to_owned());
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
                named_elsewhere.insert(curve.as_str().to_owned());
            }
        }
        for face in &ir.geometry.faces {
            named_elsewhere.insert(face.surface.as_str().to_owned());
        }
        for vertex in &ir.geometry.vertices {
            named_elsewhere.insert(vertex.point.as_str().to_owned());
        }
        let mut coedge_edges: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        for coedge in &ir.geometry.coedges {
            if let Some(use_) = &coedge.use_curve {
                coedge_edges
                    .entry(use_.curve.as_str().to_owned())
                    .or_default()
                    .insert(coedge.edge.as_str().to_owned());
            }
        }
        for id in &named_elsewhere {
            procedural_owners.remove(id);
            coedge_edges.remove(id);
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
        edge_curve: impl Fn(&str) -> Option<String>,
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
                .all(|edge| edge_curve(edge).is_some_and(|curve| curve_written(&curve)))
    }
}
