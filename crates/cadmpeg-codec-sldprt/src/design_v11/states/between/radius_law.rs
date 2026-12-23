// SPDX-License-Identifier: Apache-2.0
//! The radius law of a variable fillet along one straight edge between two
//! planes. Each rail of the blend lies in one of the planes, and its distance
//! from the edge is the radius times a factor that the angle between the planes
//! gives. The radius is thus linear along the edge exactly where the distance
//! is.

#[cfg(test)]
mod tests;

use std::collections::{HashMap, HashSet};

use cadmpeg_core::decode::ResourceLimit;
use cadmpeg_ir::annotations::FieldName;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ops::dressup::{Along, FilletSet, FilletSize, StationAt, Stations};
use cadmpeg_ir::design::ops::shared::Interpolation;
use cadmpeg_ir::design::selection::{OrderedSelection, Picks};
use cadmpeg_ir::document::Topology;
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::eval::decode::curve_point_solved;
use cadmpeg_ir::eval::finite_or_refusal;
use cadmpeg_ir::geometry::analytic::PlaneSurface;
use cadmpeg_ir::geometry::{InlineCurve, SolvedCurveGeometry, SolvedSurfaceGeometry};
use cadmpeg_ir::ids::{CurveId, EdgeId, FaceId};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::topology::EdgeCarrier;
use cadmpeg_parasolid::xt::emitted::carrier::LINEAR_RESOLUTION_MM;

/// The steps between the samples of a rail.
const STEPS: u8 = 16;

/// The least change of a rail's distance from its edge that tells a linear law
/// from a smooth one at [`LINEAR_RESOLUTION_MM`].
const LEAST_CHANGE_MM: f64 = 100.0 * LINEAR_RESOLUTION_MM;

/// How far from one the absolute cosine of the normals of two planes that meet
/// in an edge is at the least.
const ACROSS: f64 = 1.0e-8;

/// State that the radius of each set of `features` is linear where the blend
/// that the feature made in `geometry` proves it. `makers` holds the position
/// of the feature that made each face. The result names each stated field.
pub(super) fn apply(
    features: &mut [Feature],
    makers: &HashMap<&FaceId, usize>,
    geometry: &Topology,
) -> Result<Vec<(FeatureId, FieldName)>, ResourceLimit> {
    let mut stated = Vec::new();
    let mut rails = None;
    for (at, feature) in features.iter_mut().enumerate() {
        let FeatureOperation::Fillet(fillet) = &mut feature.definition.operation else {
            continue;
        };
        for (index, set) in fillet.sets.iter_mut().enumerate() {
            let FilletSet::Edges { edges, section, .. } = set else {
                continue;
            };
            let Some(FilletSize::Variable(stations)) = &mut section.size else {
                continue;
            };
            let Some(edge) = straight_edge(edges).filter(|_| unstated(stations)) else {
                continue;
            };
            let rails = rails.get_or_insert_with(|| Rails::new(geometry));
            let blends = geometry
                .faces
                .iter()
                .map(|face| &face.id)
                .filter(|face| makers.get(face) == Some(&at));
            if !is_linear(&rails.distances(blends, edge)?, edge.length()) {
                continue;
            }
            let path = format!("definition.operation.value.sets.{index}.section.size.value.law");
            if let Ok(field) = FieldName::try_from(path) {
                stations.law = Some(Interpolation::Linear);
                stated.push((feature.id.clone(), field));
            }
        }
    }
    Ok(stated)
}

/// Whether `stations` state no law and one radius at each end of the chain.
fn unstated<Q>(stations: &Stations<Q>) -> bool {
    let ends = |at: &StationAt| {
        let StationAt::Parameter {
            along: Along::Chain {},
            fraction: Some(Dimension::Literal(fraction)),
        } = at
        else {
            return None;
        };
        Some(fraction.get())
    };
    let [first, last] = stations.points.as_slice() else {
        return false;
    };
    stations.law.is_none() && ends(&first.at) == Some(0.0) && ends(&last.at) == Some(1.0)
}

/// A straight edge by its two ends.
#[derive(Clone, Copy)]
struct Straight {
    start: Point3,
    end: Point3,
}

impl Straight {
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

    fn lies_in(self, plane: &PlaneSurface) -> bool {
        let normal = *plane.frame().axis().as_raw();
        let origin = plane.origin().get();
        [self.start, self.end]
            .into_iter()
            .all(|point| point.vector_from(origin).dot(normal).abs() <= LINEAR_RESOLUTION_MM)
    }
}

/// The one edge of `edges`, where it is straight.
fn straight_edge(edges: &OrderedSelection) -> Option<Straight> {
    let Picks::Named(members) = &edges.picks else {
        return None;
    };
    let [pick] = members.as_slice() else {
        return None;
    };
    let witness = pick.witness.as_ref()?;
    let ([InlineCurve::Line(_)], Some([start, end])) =
        (witness.curves.as_slice(), witness.endpoints)
    else {
        return None;
    };
    (start != end).then(|| Straight {
        start: start.get(),
        end: end.get(),
    })
}

/// The boundaries of the faces of a geometry.
struct Rails<'a> {
    edges: HashMap<&'a FaceId, Vec<&'a EdgeId>>,
    beside: HashMap<&'a EdgeId, HashSet<&'a FaceId>>,
    planes: HashMap<&'a FaceId, PlaneSurface>,
    carriers: HashMap<&'a EdgeId, &'a EdgeCarrier>,
    curves: HashMap<&'a CurveId, &'a SolvedCurveGeometry>,
}

impl<'a> Rails<'a> {
    fn new(geometry: &'a Topology) -> Self {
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

    /// The places of the samples of the rails of those of `blends` that lie
    /// between two planes that meet in `edge`. Empty where a rail has no
    /// bounded curve.
    fn distances<'f>(
        &self,
        blends: impl Iterator<Item = &'f FaceId>,
        edge: Straight,
    ) -> Result<Vec<(f64, f64)>, ResourceLimit> {
        let mut places = Vec::new();
        for blend in blends {
            let rails = self.rails(blend, edge);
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
    fn rails(&self, blend: &FaceId, edge: Straight) -> Vec<(&'a EdgeId, Vector3)> {
        let edges = self.edges.get(blend).into_iter().flatten();
        edges
            .filter_map(|&rail| {
                let mut others = self.beside.get(rail)?.iter().filter(|face| **face != blend);
                let plane = self.planes.get(others.next()?)?;
                (others.next().is_none() && edge.lies_in(plane))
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
fn is_linear(places: &[(f64, f64)], length: f64) -> bool {
    let by_station = |one: &&(f64, f64), other: &&(f64, f64)| one.0.total_cmp(&other.0);
    let (Some(&first), Some(&last)) = (
        places.iter().min_by(by_station),
        places.iter().max_by(by_station),
    ) else {
        return false;
    };
    if first.0 > LINEAR_RESOLUTION_MM || last.0 < length - LINEAR_RESOLUTION_MM {
        return false;
    }
    let slope = (last.1 - first.1) / (last.0 - first.0);
    (last.1 - first.1).abs() >= LEAST_CHANGE_MM
        && places.iter().all(|(station, distance)| {
            let linear = first.1 + slope * (station - first.0);
            (distance - linear).abs() <= LINEAR_RESOLUTION_MM
        })
}
