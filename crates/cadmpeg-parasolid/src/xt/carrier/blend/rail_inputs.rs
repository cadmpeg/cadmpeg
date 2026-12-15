// SPDX-License-Identifier: Apache-2.0
//! The serialized contact inputs of a rail-order solve. Source generations
//! alone do not distinguish two different refinements of a stored chart.

use super::{
    blend_surface_definition_with_index, curve_fit_tolerance_with_index,
    support_pair_edge_with_index, RailCandidate, RAIL_ORDER_STATIONS,
};
use crate::xt::emitted::replay_solves::{InputKey, StateVersion};
use cadmpeg_ir::geometry::{
    procedural_curves::ProceduralCurveDefinition, procedural_surfaces::ProceduralSurfaceDefinition,
    CurveGeometry,
};
use cadmpeg_ir::ids::{CurveId, SurfaceId};
use cadmpeg_ir::index::{FastBuildHasher, ModelIndex, StandardIndex};
use cadmpeg_ir::math::Point3;
use std::collections::HashMap;

pub(super) type Samples<'a> = HashMap<&'a SurfaceId, Vec<Point3>, FastBuildHasher>;

struct Inputs<'a, 'model> {
    index: &'a ModelIndex<'model>,
    state: &'a StateVersion,
    settled: &'a Samples<'model>,
    key: InputKey,
}

impl RailCandidate<'_> {
    pub(super) fn key<'model>(
        &self,
        index: &ModelIndex<'model>,
        state: &StateVersion,
        settled: &Samples<'model>,
    ) -> Option<InputKey> {
        let mut inputs = Inputs {
            index,
            state,
            settled,
            key: InputKey::default(),
        };
        let tolerance = &index.ir().tolerances;
        inputs
            .key
            .numbers(&[tolerance.linear.get(), tolerance.angular.get()])?;
        state.stamp(&mut inputs.key, self.surface.as_str())?;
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
        self.state.stamp(&mut self.key, id.as_str())?;
        let curve = self.index.curves(id.as_str(), StandardIndex)?;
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
        // Deep or cyclic constructions use the evaluator directly.
        if depth > 4 {
            return None;
        }
        self.state.stamp(&mut self.key, id.as_str())?;
        let carrier = self.index.surfaces(id.as_str(), StandardIndex)?;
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
            _ => None,
        }
    }
}
