// SPDX-License-Identifier: Apache-2.0
//! The serialized contact inputs of a rail-order solve. Source generations
//! alone do not distinguish two different refinements of a stored chart.

use super::{
    blend_surface_definition_with_index, curve_fit_tolerance_with_index,
    support_pair_edge_with_index, RailCandidate, RAIL_ORDER_STATIONS,
};
use crate::xt::emitted::replay_solves::{CompactInputKey, KeySink, StateVersion};
use cadmpeg_ir::geometry::{
    procedural_curves::ProceduralCurveDefinition, procedural_surfaces::ProceduralSurfaceDefinition,
    CurveGeometry,
};
use cadmpeg_ir::identity_hash::FastBuildHasher;
use cadmpeg_ir::ids::{CurveId, SurfaceId};
use cadmpeg_ir::index::{ModelIndex, StandardIndex};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::topology::owners::loops_from_faces;
use std::collections::HashMap;

pub(crate) type Samples<'a> = HashMap<&'a SurfaceId, Vec<Point3>, FastBuildHasher>;

pub(crate) fn settled_blend_points_for_surfaces<'a>(
    ir: &'a cadmpeg_ir::CadIr,
    index: &ModelIndex<'a>,
    surfaces: &std::collections::HashSet<&'a SurfaceId, FastBuildHasher>,
) -> Samples<'a> {
    let mut face_surface: HashMap<&'a cadmpeg_ir::ids::FaceId, &'a SurfaceId, FastBuildHasher> =
        HashMap::with_hasher(FastBuildHasher::default());
    for face in &ir.geometry.faces {
        if surfaces.contains(&face.surface) {
            face_surface.insert(&face.id, &face.surface);
        }
    }
    let loop_surface = loops_from_faces(&face_surface, &ir.geometry.loops);
    let mut out: Samples<'a> = HashMap::with_hasher(FastBuildHasher::default());
    for coedge in &ir.geometry.coedges {
        let Some(&surface) = loop_surface.get(&coedge.owner_loop) else {
            continue;
        };
        let Some(edge) = index.edges(coedge.edge.as_str(), StandardIndex) else {
            continue;
        };
        let points = out.entry(surface).or_default();
        for vertex in [edge.start(), edge.end()].into_iter().flatten() {
            let Some(point) = index
                .vertices(vertex.as_str(), StandardIndex)
                .and_then(|vertex| index.points(vertex.point.as_str(), StandardIndex))
                .map(|point| point.position().get())
            else {
                continue;
            };
            if !points.contains(&point) {
                points.push(point);
            }
        }
    }
    out
}

pub(crate) fn support_compact_key<'model>(
    index: &ModelIndex<'model>,
    settled: &Samples<'model>,
    surface: &SurfaceId,
) -> Option<CompactInputKey> {
    let mut inputs = Inputs {
        index,
        settled,
        key: CompactInputKey::default(),
        surface_aliases: HashMap::with_hasher(FastBuildHasher::default()),
        curve_aliases: HashMap::with_hasher(FastBuildHasher::default()),
    };
    inputs.key.numbers(&[index.ir().tolerances.linear.get()])?;
    inputs.support(surface, 0)?;
    Some(inputs.key)
}

struct Inputs<'a, 'model> {
    index: &'a ModelIndex<'model>,
    settled: &'a Samples<'model>,
    key: CompactInputKey,
    surface_aliases: HashMap<&'model str, usize, FastBuildHasher>,
    curve_aliases: HashMap<&'model str, usize, FastBuildHasher>,
}

impl RailCandidate<'_> {
    pub(super) fn key<'model>(
        &self,
        index: &ModelIndex<'model>,
        _state: &StateVersion,
        settled: &Samples<'model>,
    ) -> Option<CompactInputKey> {
        let mut inputs = Inputs {
            index,
            settled,
            key: CompactInputKey::default(),
            surface_aliases: HashMap::with_hasher(FastBuildHasher::default()),
            curve_aliases: HashMap::with_hasher(FastBuildHasher::default()),
        };
        let tolerance = &index.ir().tolerances;
        inputs
            .key
            .numbers(&[tolerance.linear.get(), tolerance.angular.get()])?;
        inputs.blend(self.surface, self.points, 0)?;
        Some(inputs.key)
    }
}

impl Inputs<'_, '_> {
    fn blend(&mut self, id: &SurfaceId, points: &[Point3], depth: usize) -> Option<()> {
        let blend = blend_surface_definition_with_index(self.index, id)?;
        self.key.numbers(&[blend.radius])?;
        self.key.add(blend.reversed.map(u64::from).into_iter())?;
        let stride = points.len().div_ceil(RAIL_ORDER_STATIONS).max(1);
        self.key
            .points(&points.iter().step_by(stride).copied().collect::<Vec<_>>())?;
        for support in blend.supports {
            self.support(support, depth + 1)?;
        }
        self.curve(blend.spine)?;
        let chart = self
            .index
            .procedural_curves_for_curve(blend.spine.as_str(), StandardIndex)
            .unwrap_or_default()
            .iter()
            .find_map(|candidate| {
                let ProceduralCurveDefinition::Intersection { context, .. } =
                    candidate.definition()
                else {
                    return None;
                };
                Some((candidate, context))
            });
        self.key.add([u64::from(chart.is_some())].into_iter())?;
        if let Some((owner, chart)) = chart {
            self.key.numbers(&chart.parameter_range().endpoints())?;
            self.key.numbers(&[owner
                .cache_fit_tolerance()
                .map_or(0.0, cadmpeg_ir::geometry::legacy_cache::FitTolerance::get)])?;
            for side in chart.sides() {
                self.key.add(
                    [
                        u64::from(side.surface.is_some()),
                        u64::from(side.pcurve.is_some()),
                    ]
                    .into_iter(),
                )?;
                if let Some(surface) = &side.surface {
                    self.support(surface, depth + 1)?;
                }
                if let Some(pcurve) = &side.pcurve {
                    self.key.pcurve(&pcurve.geometry)?;
                }
            }
        }
        Some(())
    }

    fn curve(&mut self, id: &CurveId) -> Option<()> {
        let curve = self.index.curves(id.as_str(), StandardIndex)?;
        let next = self.curve_aliases.len();
        match self.curve_aliases.entry(curve.id.as_str()) {
            std::collections::hash_map::Entry::Occupied(entry) => {
                return self
                    .key
                    .add([0, cadmpeg_core::decode::u64_from_index(*entry.get())].into_iter());
            }
            std::collections::hash_map::Entry::Vacant(entry) => {
                entry.insert(next);
                self.key
                    .add([1, cadmpeg_core::decode::u64_from_index(next)].into_iter())?;
            }
        }
        self.key.add(
            [u64::from(matches!(
                curve.geometry,
                CurveGeometry::Procedural { .. }
            ))]
            .into_iter(),
        )?;
        self.key
            .numbers(&[curve_fit_tolerance_with_index(self.index, id)])?;
        self.key.solved_curve(curve.geometry.solved()?)
    }

    fn support(&mut self, id: &SurfaceId, depth: usize) -> Option<()> {
        if depth > 8 {
            return None;
        }
        let carrier = self.index.surfaces(id.as_str(), StandardIndex)?;
        let next = self.surface_aliases.len();
        match self.surface_aliases.entry(carrier.id.as_str()) {
            std::collections::hash_map::Entry::Occupied(entry) => {
                return self
                    .key
                    .add([0, cadmpeg_core::decode::u64_from_index(*entry.get())].into_iter());
            }
            std::collections::hash_map::Entry::Vacant(entry) => {
                entry.insert(next);
                self.key
                    .add([1, cadmpeg_core::decode::u64_from_index(next)].into_iter())?;
            }
        }
        let Some(owner) = self
            .index
            .procedural_surface_for_surface(id.as_str(), StandardIndex)
        else {
            self.key.add([0].into_iter())?;
            return self.key.surface_geometry(&carrier.geometry);
        };
        let cache = carrier.geometry.solved();
        self.key.add([1, u64::from(cache.is_some())].into_iter())?;
        if let Some(cache) = cache {
            self.key.surface(cache)?;
        }
        match owner.definition() {
            ProceduralSurfaceDefinition::Offset(offset) => {
                self.key.add([0].into_iter())?;
                self.key.numbers(&[offset.distance().get()])?;
                self.support(offset.support(), depth + 1)
            }
            ProceduralSurfaceDefinition::Blend(_) => {
                if let Some(edge) = support_pair_edge_with_index(self.index, id) {
                    self.key.add([1].into_iter())?;
                    self.curve(edge)
                } else {
                    self.key.add([2].into_iter())?;
                    let points = self.settled.get(id).map_or(&[][..], Vec::as_slice);
                    self.blend(id, points, depth)
                }
            }
            ProceduralSurfaceDefinition::LinearSweep(sweep) if cache.is_none() => {
                self.key.add([4].into_iter())?;
                let d = sweep.direction().get();
                self.key.numbers(&[d.x, d.y, d.z])?;
                self.curve(sweep.directrix())
            }
            _ if cache.is_some() => self.key.add([3].into_iter()),
            _ => None,
        }
    }
}
