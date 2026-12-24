// SPDX-License-Identifier: Apache-2.0
//! The radius of a blend along one straight edge between two planes, from the
//! rails of the blend. Each rail lies in one of the planes, and its distance
//! from the edge is the radius times a factor that the angle between the planes
//! gives. The radius is thus linear along the edge exactly where the distance
//! is.

#[cfg(test)]
mod tests;

use std::collections::{BTreeSet, HashMap, HashSet};

use cadmpeg_core::decode::ResourceLimit;

use super::admission::EvaluationAdmission;
use super::decode::curve_point_solved;
use super::finite_or_refusal;
use crate::document::Topology;
use crate::geometry::analytic::PlaneSurface;
use crate::geometry::{SolvedCurveGeometry, SolvedSurfaceGeometry};
use crate::ids::{CurveId, EdgeId, FaceId};
use crate::math::{Point3, Vector3};
use crate::topology::EdgeCarrier;

/// The steps between the samples of a rail.
const STEPS: u8 = 16;

/// The least change of a rail's distance from its edge that tells a linear law
/// from a smooth one, in multiples of the resolution.
const LEAST_CHANGE: f64 = 100.0;

/// How far from one the absolute cosine of the normals of two planes that meet
/// in an edge is at the least.
const ACROSS: f64 = 1.0e-8;

/// A straight edge by its two ends.
#[derive(Debug, Clone, Copy)]
pub struct StraightEdge {
    start: Point3,
    end: Point3,
}

impl StraightEdge {
    /// The straight edge from `start` to `end`, where it has a length.
    #[must_use]
    pub fn new(start: Point3, end: Point3) -> Option<Self> {
        let length = start.distance(end);
        (length.is_finite() && length > 0.0).then_some(Self { start, end })
    }

    fn length(self) -> f64 {
        self.start.distance(self.end)
    }

    /// How far along the edge `point` lies, and how far from its line.
    fn place(self, point: Point3) -> (f64, f64) {
        let along = self.end.vector_from(self.start);
        let along = along.scale(self.length().recip());
        let offset = point.vector_from(self.start);
        let station = offset.dot(along);
        (station, (offset - along.scale(station)).norm())
    }

    fn lies_in(self, plane: &PlaneSurface, resolution: f64) -> bool {
        let normal = *plane.frame().axis().as_raw();
        let origin = plane.origin().get();
        [self.start, self.end]
            .into_iter()
            .all(|point| point.vector_from(origin).dot(normal).abs() <= resolution)
    }
}

/// The boundaries of the faces of a geometry.
#[derive(Debug)]
pub struct BlendRails<'a> {
    edges: HashMap<&'a FaceId, Vec<&'a EdgeId>>,
    beside: HashMap<&'a EdgeId, HashSet<&'a FaceId>>,
    planes: HashMap<&'a FaceId, PlaneSurface>,
    carriers: HashMap<&'a EdgeId, &'a EdgeCarrier>,
    curves: HashMap<&'a CurveId, &'a SolvedCurveGeometry>,
}

impl<'a> BlendRails<'a> {
    /// The boundaries of the faces of `geometry`.
    #[must_use]
    pub fn new(geometry: &'a Topology) -> Self {
        let loops = geometry
            .loops
            .iter()
            .map(|record| (&record.id, &record.face))
            .collect::<HashMap<_, _>>();
        let mut edges = HashMap::<_, Vec<_>>::new();
        let mut beside = HashMap::<_, HashSet<_>>::new();
        for coedge in &geometry.coedges {
            if let Some(&face) = loops.get(&coedge.owner_loop) {
                edges.entry(face).or_default().push(&coedge.edge);
                beside.entry(&coedge.edge).or_default().insert(face);
            }
        }
        let surfaces = geometry
            .surfaces
            .iter()
            .filter_map(|surface| match surface.geometry.solved()? {
                SolvedSurfaceGeometry::Plane(plane) => Some((&surface.id, *plane)),
                _ => None,
            })
            .collect::<HashMap<_, _>>();
        Self {
            edges,
            beside,
            planes: geometry
                .faces
                .iter()
                .filter_map(|face| Some((&face.id, *surfaces.get(&face.surface)?)))
                .collect(),
            carriers: geometry
                .edges
                .iter()
                .map(|edge| (&edge.id, &edge.carrier))
                .collect(),
            curves: geometry
                .curves
                .iter()
                .filter_map(|curve| Some((&curve.id, curve.geometry.solved()?)))
                .collect(),
        }
    }

    /// The faces that share an edge with `face`.
    #[must_use]
    pub fn neighbors(&self, face: &FaceId) -> BTreeSet<&'a FaceId> {
        let edges = self.edges.get(face).into_iter().flatten();
        edges
            .filter_map(|edge| self.beside.get(edge))
            .flatten()
            .copied()
            .filter(|other| *other != face)
            .collect()
    }

    /// The plane of `face`, where it is planar.
    #[must_use]
    pub fn plane(&self, face: &FaceId) -> Option<&PlaneSurface> {
        self.planes.get(face)
    }

    /// Whether the rails of `blends` prove that the radius along the whole of
    /// `edge` is linear and not even. Two lengths within `resolution` of each
    /// other are equal.
    ///
    /// # Errors
    ///
    /// Returns the resource limit that the evaluation of a rail reaches.
    pub fn prove_linear_radius<'f>(
        &self,
        blends: impl Iterator<Item = &'f FaceId>,
        edge: StraightEdge,
        resolution: f64,
    ) -> Result<bool, ResourceLimit> {
        let places = self.distances(blends, edge, resolution)?;
        Ok(is_linear(&places, edge.length(), resolution))
    }

    /// The places of the samples of the rails of those of `blends` that lie
    /// between two planes that meet in `edge`. Empty where a rail has no
    /// bounded curve.
    fn distances<'f>(
        &self,
        blends: impl Iterator<Item = &'f FaceId>,
        edge: StraightEdge,
        resolution: f64,
    ) -> Result<Vec<(f64, f64)>, ResourceLimit> {
        let mut places = Vec::new();
        for blend in blends {
            let rails = self.rails(blend, edge, resolution);
            let across = rails.iter().any(|(_, one)| {
                rails
                    .iter()
                    .any(|(_, other)| one.dot(*other).abs() < 1.0 - ACROSS)
            });
            if !across {
                continue;
            }
            for (rail, _) in rails {
                let Some(points) = self.samples(rail)? else {
                    return Ok(Vec::new());
                };
                places.extend(points.into_iter().map(|point| edge.place(point)));
            }
        }
        Ok(places)
    }

    /// The edges between `blend` and a plane through `edge`, each with the
    /// normal of that plane.
    fn rails(
        &self,
        blend: &FaceId,
        edge: StraightEdge,
        resolution: f64,
    ) -> Vec<(&'a EdgeId, Vector3)> {
        let edges = self.edges.get(blend).into_iter().flatten();
        edges
            .filter_map(|&rail| {
                let mut others = self.beside.get(rail)?.iter().filter(|face| **face != blend);
                let plane = self.planes.get(others.next()?)?;
                (others.next().is_none() && edge.lies_in(plane, resolution))
                    .then(|| (rail, *plane.frame().axis().as_raw()))
            })
            .collect()
    }

    fn samples(&self, rail: &EdgeId) -> Result<Option<Vec<Point3>>, ResourceLimit> {
        let Some(EdgeCarrier::Bounded(curve, interval)) = self.carriers.get(rail) else {
            return Ok(None);
        };
        let Some(curve) = self.curves.get(curve) else {
            return Ok(None);
        };
        let [start, end] = interval.endpoints();
        let mut points = Vec::new();
        for step in 0..=STEPS {
            let fraction = f64::from(step) / f64::from(STEPS);
            let point = finite_or_refusal(curve_point_solved(
                EvaluationAdmission::Standard,
                curve,
                start + (end - start) * fraction,
            ))?;
            let Some(point) = point else {
                return Ok(None);
            };
            points.push(point.get());
        }
        Ok(Some(points))
    }
}

/// Whether the distances of `places` run linearly, and not evenly, along the
/// whole of an edge of `length`.
fn is_linear(places: &[(f64, f64)], length: f64, resolution: f64) -> bool {
    let by_station = |one: &&(f64, f64), other: &&(f64, f64)| one.0.total_cmp(&other.0);
    let (Some(&first), Some(&last)) = (
        places.iter().min_by(by_station),
        places.iter().max_by(by_station),
    ) else {
        return false;
    };
    if first.0 > resolution || last.0 < length - resolution {
        return false;
    }
    let slope = (last.1 - first.1) / (last.0 - first.0);
    (last.1 - first.1).abs() >= LEAST_CHANGE * resolution
        && places.iter().all(|(station, distance)| {
            let linear = first.1 + slope * (station - first.0);
            (distance - linear).abs() <= resolution
        })
}
