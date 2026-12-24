// SPDX-License-Identifier: Apache-2.0
//! The radius of a blend along the edge that it replaced, from the rails of the
//! blend: its borders with the two faces beside the edge.
//!
//! The faces beside the edge have the same section everywhere along it: two
//! planes, a plane and a cylinder, or two cylinders along a straight edge, and
//! two faces about one axis along an arc. Each point of a rail then gives the
//! radius there by itself, and the proof compares that radius with the position
//! along the edge.

#[cfg(test)]
mod tests;

mod edge;
mod law;
mod profile;
mod replaced;

use std::collections::{BTreeSet, HashMap, HashSet};

use cadmpeg_core::decode::ResourceLimit;

pub use self::edge::BlendEdge;
use self::edge::Section;
use self::law::Fit;
use self::profile::{Measured, Profile, Rail, Rails};
use super::admission::EvaluationAdmission;
use super::decode::curve_point_solved;
use super::finite_or_refusal;
use crate::design::ops::shared::Interpolation;
use crate::document::Topology;
use crate::geometry::{SolvedCurveGeometry, SolvedSurfaceGeometry};
use crate::ids::{CurveId, EdgeId, FaceId};
use crate::math::{interpolate, Point3};
use crate::topology::EdgeCarrier;

/// The steps between the samples of a rail.
const STEPS: u8 = 16;

/// The radius that a blend proves along its edge or chain.
#[derive(Debug, Clone, PartialEq)]
pub struct ProvenRadius {
    /// How the radius runs over the length from the start to the end.
    pub law: Interpolation,
    /// The radius at the start and at the end, where the rails tell the sides
    /// of the two faces that the blend lies on.
    pub ends: Option<[f64; 2]>,
}

/// Why a blend proves no law.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unproven {
    /// The edge or chain is closed.
    ClosedEdge,
    /// The edge is not a line or an arc between two points.
    EdgeUnread,
    /// An edge of the chain does not begin where the edge before it ends.
    BrokenChain,
    /// The blend does not end at one planar face at each end of the edge.
    EndUnread,
    /// No blend face has a bounded curve on each of two faces that hold the
    /// edge and have one section along it.
    NoRails,
    /// The blend has rails along both arcs that join the ends of the edge on
    /// its circle.
    BothArcs,
    /// The rails do not tell a ball that touches both faces.
    NoBall,
    /// The rails do not reach both ends of the edge.
    RailsStopShort,
    /// The radius does not change along the edge.
    OneRadius,
    /// The radius fits no law that the design layer states.
    OtherLaw,
    /// The radii of two edges of a chain differ where the edges meet, or the
    /// radius does not follow one law over the whole chain.
    ChainLaw,
}

impl Unproven {
    /// The reason in words.
    #[must_use]
    pub const fn reason(self) -> &'static str {
        match self {
            Self::ClosedEdge => "the edge is closed and has no end",
            Self::EdgeUnread => "the edge is not a line or an arc between two points",
            Self::BrokenChain => "the edges do not follow each other",
            Self::EndUnread => "the blend does not end at one planar face at each end of the edge",
            Self::NoRails => "the blend has no border on two faces of one section along the edge",
            Self::BothArcs => "the blend runs along both arcs between the ends of the edge",
            Self::NoBall => "no ball touches both faces at the borders of the blend",
            Self::RailsStopShort => "the borders of the blend do not reach both ends of the edge",
            Self::OneRadius => "the radius of the blend does not change",
            Self::OtherLaw => "the radius of the blend is neither linear nor smooth",
            Self::ChainLaw => "the radius of the blend does not follow one law over the chain",
        }
    }
}

/// What the rails of a blend show: a radius, or why there is none.
pub type Proof = Result<ProvenRadius, Unproven>;

/// The boundaries of the faces of a geometry.
#[derive(Debug)]
pub struct BlendRails<'a> {
    edges: HashMap<&'a FaceId, Vec<&'a EdgeId>>,
    beside: HashMap<&'a EdgeId, HashSet<&'a FaceId>>,
    surfaces: HashMap<&'a FaceId, &'a SolvedSurfaceGeometry>,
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
            .filter_map(|surface| Some((&surface.id, surface.geometry.solved()?)))
            .collect::<HashMap<_, _>>();
        Self {
            edges,
            beside,
            surfaces: geometry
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

    /// The radius that the rails of `blends` prove along the whole of `edge`.
    /// Two lengths within `resolution` of each other are equal.
    ///
    /// # Errors
    ///
    /// Returns the resource limit that the evaluation of a rail reaches.
    pub fn prove<'f>(
        &self,
        blends: impl IntoIterator<Item = &'f FaceId>,
        edge: BlendEdge,
        resolution: f64,
    ) -> Result<Proof, ResourceLimit> {
        let shown = self.show(blends, edge, resolution)?;
        Ok(shown.map(|shown| shown.radius))
    }

    /// The linear radius that the rails of `blends` prove over the whole length
    /// of the chain of `edges`. Each edge proves a linear radius by itself, the
    /// radii agree where two edges meet, and all lie on one line. A smooth
    /// radius over several edges is not smooth over each, so a chain of more
    /// than one edge proves none.
    ///
    /// # Errors
    ///
    /// Returns the resource limit that the evaluation of a rail reaches.
    pub fn prove_chain(
        &self,
        blends: &[&FaceId],
        edges: &[BlendEdge],
        resolution: f64,
    ) -> Result<Proof, ResourceLimit> {
        if let [edge] = edges {
            return self.prove(blends.iter().copied(), *edge, resolution);
        }
        let chain = match run(edges, resolution) {
            Ok(chain) => chain,
            Err(unproven) => return Ok(Err(unproven)),
        };
        let mut places = Vec::new();
        let mut length = 0.0;
        let mut before: Option<f64> = None;
        for edge in chain {
            let shown = match self.show(blends.iter().copied(), edge, resolution)? {
                Ok(shown) => shown,
                Err(unproven) => return Ok(Err(unproven)),
            };
            let (Some([start, end]), Some(to_radius)) =
                (shown.radius.ends, shown.measured.to_radius)
            else {
                return Ok(Err(Unproven::NoBall));
            };
            let joined = before.is_none_or(|before| (before - start).abs() <= resolution);
            if shown.radius.law != Interpolation::Linear || !joined {
                return Ok(Err(Unproven::ChainLaw));
            }
            let measured = shown.measured.places.into_iter();
            places.extend(measured.map(|(at, measure)| (length + at, measure * to_radius)));
            length += shown.length;
            before = Some(end);
        }
        let law = Fit::new(&places, length, resolution).and_then(|fit| fit.law(resolution));
        Ok(match law {
            Ok((Interpolation::Linear, ends)) => Ok(ProvenRadius {
                law: Interpolation::Linear,
                ends: Some(ends),
            }),
            _ => Err(Unproven::ChainLaw),
        })
    }

    fn show<'f>(
        &self,
        blends: impl IntoIterator<Item = &'f FaceId>,
        edge: BlendEdge,
        resolution: f64,
    ) -> Result<Result<Shown, Unproven>, ResourceLimit> {
        let (section, rails) = match self.sampled(blends, edge, resolution)? {
            Ok(sampled) => sampled,
            Err(unproven) => return Ok(Err(unproven)),
        };
        let Some(measured) = rails.measure(resolution) else {
            return Ok(Err(Unproven::NoBall));
        };
        let length = section.length();
        let law =
            Fit::new(&measured.places, length, resolution).and_then(|fit| fit.law(resolution));
        Ok(law.map(|(law, ends)| Shown {
            radius: ProvenRadius {
                law,
                ends: measured
                    .to_radius
                    .map(|factor| ends.map(|measure| measure * factor)),
            },
            measured,
            length,
        }))
    }

    /// The section across `edge`, and the rails of those of `blends` that lie
    /// between two faces that cross in the edge.
    fn sampled<'f>(
        &self,
        blends: impl IntoIterator<Item = &'f FaceId>,
        edge: BlendEdge,
        resolution: f64,
    ) -> Result<Result<(Section, Rails), Unproven>, ResourceLimit> {
        let Some(section) = edge.section(None) else {
            return Ok(Err(Unproven::EdgeUnread));
        };
        let mut found = Vec::new();
        for blend in blends {
            let rails = self.rails(blend, &section, resolution);
            let across = rails.iter().any(|(_, _, one)| {
                rails
                    .iter()
                    .any(|(_, _, other)| one.crosses(*other, section.edge()))
            });
            if !across {
                continue;
            }
            for (rail, surface, _) in rails {
                let Some(points) = self.samples(rail)? else {
                    return Ok(Err(Unproven::NoRails));
                };
                found.push((surface, points));
            }
        }
        if found.is_empty() {
            return Ok(Err(Unproven::NoRails));
        }
        let points = found.iter().map(|(_, points)| points.as_slice());
        let section = match edge.section_beside(&points.collect::<Vec<_>>()) {
            Ok(section) => section,
            Err(unproven) => return Ok(Err(unproven)),
        };
        // The rails of the other edges of a chain can lie on the same faces.
        // Those on the circle of an arc have no single position along it.
        let along = |rail: &Rail| {
            let inside = resolution..section.length() - resolution;
            rail.samples
                .iter()
                .any(|sample| inside.contains(&sample.station))
        };
        let rails = found
            .into_iter()
            .map(|(surface, points)| {
                Some(Rail {
                    profile: section.profile_through_edge(surface, resolution)?,
                    samples: points
                        .into_iter()
                        .map(|point| section.sample(point))
                        .collect(),
                })
            })
            .filter(|rail| rail.as_ref().is_none_or(along))
            .collect::<Option<Vec<_>>>();
        let rails = rails.and_then(|rails| Rails::new(rails, section.edge()));
        Ok(rails.map(|rails| (section, rails)).ok_or(Unproven::NoRails))
    }

    /// The edges between `blend` and a face that holds the edge of `section`,
    /// each with the surface and the profile of that face.
    fn rails(
        &self,
        blend: &FaceId,
        section: &Section,
        resolution: f64,
    ) -> Vec<(&'a EdgeId, &'a SolvedSurfaceGeometry, Profile)> {
        let edges = self.edges.get(blend).into_iter().flatten();
        edges
            .filter_map(|&rail| {
                let mut others = self.beside.get(rail)?.iter().filter(|face| **face != blend);
                let surface = *self.surfaces.get(others.next()?)?;
                if others.next().is_some() {
                    return None;
                }
                let profile = section.profile_through_edge(surface, resolution)?;
                Some((rail, surface, profile))
            })
            .collect()
    }

    /// Points at even steps of the parameter of `rail`, from its start to its
    /// end. `None` where it has no bounded curve that evaluates.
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
            // A sum that rounds past the end leaves the domain of the curve.
            let Some(parameter) = interpolate(start, end, fraction) else {
                return Ok(None);
            };
            let point = finite_or_refusal(curve_point_solved(
                EvaluationAdmission::Standard,
                curve,
                parameter.get(),
            ))?;
            let Some(point) = point else {
                return Ok(None);
            };
            points.push(point.get());
        }
        Ok(Some(points))
    }
}

/// What the rails of one edge show.
struct Shown {
    radius: ProvenRadius,
    measured: Measured,
    length: f64,
}

/// The middle one of the samples of a rail.
fn middle(points: &[Point3]) -> Option<Point3> {
    points.get(points.len() / 2).copied()
}

/// `edges` in one direction, where each begins at the end of the one before it
/// and the last does not end where the first begins.
fn run(edges: &[BlendEdge], resolution: f64) -> Result<Vec<BlendEdge>, Unproven> {
    let touch = |one: Point3, other: Point3| one.distance(other) <= resolution;
    let [first, second, rest @ ..] = edges else {
        return Err(Unproven::EdgeUnread);
    };
    let onward = touch(first.end(), second.start()) || touch(first.end(), second.end());
    let mut last = if onward { *first } else { first.reversed() };
    let start = last.start();
    let mut chain = vec![last];
    for edge in std::iter::once(second).chain(rest) {
        last = if touch(last.end(), edge.start()) {
            *edge
        } else if touch(last.end(), edge.end()) {
            edge.reversed()
        } else {
            return Err(Unproven::BrokenChain);
        };
        chain.push(last);
    }
    if touch(last.end(), start) {
        return Err(Unproven::ClosedEdge);
    }
    Ok(chain)
}
