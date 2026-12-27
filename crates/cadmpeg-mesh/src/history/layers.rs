// SPDX-License-Identifier: Apache-2.0
//! The layers of a solid along one direction, and the sweeps that build them.

use std::collections::{BTreeMap, HashMap};

use cadmpeg_ir::document::Topology;
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::ids::{BodyId, EdgeId, FaceId, VertexId};
use cadmpeg_ir::math::array::{cross, dot, scale};
use cadmpeg_ir::topology::{BodyKind, LoopBoundary, Sense};

use super::outline::{area, holds, same, samples, tidied, Segment, P2, SAME};
use super::{Frame, Outline, Part, Sweep};

type V3 = [f64; 3];

const ALONG: f64 = 0.999_999;
const ACROSS: f64 = 1.0e-4;

/// Most features of one body. A part with more is not of this form.
// resource-cap: MAX_SWEEPS = 4
const MAX_SWEEPS: usize = 200;

#[derive(Debug, Clone, Copy)]
enum Carrier {
    Plane { normal: V3 },
    Cylinder { origin: V3, axis: V3 },
}

struct Side {
    carrier: Carrier,
    /// Whether the face looks against the natural normal of its carrier.
    against: bool,
    /// Each edge with its ends in the direction of the face boundary.
    edges: Vec<(EdgeId, V3, V3)>,
}

fn array(v: cadmpeg_ir::math::Vector3) -> V3 {
    [v.x, v.y, v.z]
}

/// The faces of each body, or `None` where a body is no solid of planes and
/// cylinders.
fn sides(geometry: &Topology) -> Option<Vec<(BodyId, Vec<Side>)>> {
    let points: HashMap<_, V3> = geometry
        .points
        .iter()
        .map(|p| {
            let at = p.position().get();
            (&p.id, [at.x, at.y, at.z])
        })
        .collect();
    let vertices: HashMap<&VertexId, V3> = geometry
        .vertices
        .iter()
        .filter_map(|v| Some((&v.id, *points.get(&v.point)?)))
        .collect();
    let edges: HashMap<&EdgeId, _> = geometry.edges.iter().map(|e| (&e.id, e)).collect();
    let coedges: HashMap<_, _> = geometry.coedges.iter().map(|c| (&c.id, c)).collect();
    let surfaces: HashMap<_, _> = geometry.surfaces.iter().map(|s| (&s.id, s)).collect();
    let regions: HashMap<_, _> = geometry.regions.iter().map(|r| (&r.id, &r.body)).collect();
    let shells: HashMap<_, _> = geometry
        .shells
        .iter()
        .filter_map(|s| Some((&s.id, *regions.get(&s.region)?)))
        .collect();
    let mut boundaries: HashMap<&FaceId, Vec<(EdgeId, V3, V3)>> = HashMap::new();
    for ring in &geometry.loops {
        let LoopBoundary::Ring(uses) = &ring.boundary else {
            return None;
        };
        for id in uses.coedges() {
            let coedge = coedges.get(id)?;
            let edge = edges.get(&coedge.edge)?;
            let ends = edge.ends.as_ref()?;
            let (from, to) = (*vertices.get(&ends.start)?, *vertices.get(&ends.end)?);
            let (from, to) = if coedge.sense == Sense::Forward {
                (from, to)
            } else {
                (to, from)
            };
            boundaries
                .entry(&ring.face)
                .or_default()
                .push((edge.id.clone(), from, to));
        }
    }
    let mut bodies: BTreeMap<&BodyId, Vec<Side>> = BTreeMap::new();
    for face in &geometry.faces {
        let SurfaceGeometry::Solved(surface) = &surfaces.get(&face.surface)?.geometry else {
            return None;
        };
        let carrier = match surface {
            SolvedSurfaceGeometry::Plane(plane) => Carrier::Plane {
                normal: array(*plane.frame().axis().as_raw()),
            },
            SolvedSurfaceGeometry::Cylinder(cylinder) => {
                let origin = cylinder.origin().get();
                Carrier::Cylinder {
                    origin: [origin.x, origin.y, origin.z],
                    axis: array(*cylinder.frame().axis().as_raw()),
                }
            }
            _ => return None,
        };
        bodies
            .entry(shells.get(&face.shell)?)
            .or_default()
            .push(Side {
                carrier,
                against: face.sense == Sense::Reversed,
                edges: boundaries.remove(&face.id)?,
            });
    }
    geometry
        .bodies
        .iter()
        .map(|body| {
            (body.kind == BodyKind::Solid)
                .then(|| Some((body.id.clone(), bodies.remove(&body.id)?)))
                .flatten()
        })
        .collect()
}

/// The parts of a document, or `None` where a body has another form.
pub(super) fn parts(geometry: &Topology) -> Option<Vec<(BodyId, Part)>> {
    sides(geometry)?
        .into_iter()
        .map(|(id, sides)| {
            directions(&sides)
                .into_iter()
                .filter_map(|z| part(&sides, Frame::along(z)))
                .min_by_key(|part| {
                    let segments: usize = part
                        .sweeps
                        .iter()
                        .flat_map(|sweep| &sweep.outlines)
                        .map(Vec::len)
                        .sum();
                    (part.sweeps.len(), segments)
                })
                .map(|part| (id, part))
        })
        .collect()
}

/// The directions that every face runs along or across, upward ones first.
fn directions(sides: &[Side]) -> Vec<V3> {
    let mut found: Vec<V3> = Vec::new();
    for side in sides {
        let along = match side.carrier {
            Carrier::Plane { normal } => normal,
            Carrier::Cylinder { axis, .. } => axis,
        };
        let largest = along
            .into_iter()
            .max_by(|a, b| a.abs().total_cmp(&b.abs()))
            .unwrap_or(1.0);
        let along = if largest < 0.0 {
            scale(along, -1.0)
        } else {
            along
        };
        if !found.iter().any(|z| dot(*z, along) > ALONG) {
            found.push(along);
        }
    }
    found.retain(|z| {
        sides.iter().all(|side| match side.carrier {
            Carrier::Plane { normal } => {
                let share = dot(normal, *z).abs();
                !(ACROSS..=ALONG).contains(&share)
            }
            Carrier::Cylinder { axis, .. } => dot(axis, *z).abs() > ALONG,
        })
    });
    found.sort_by(|a, b| b[2].abs().total_cmp(&a[2].abs()));
    found
}

fn flat(frame: &Frame, p: V3) -> P2 {
    [dot(p, frame.x), dot(p, frame.y)]
}

/// The outlines at the height `level`, which is no height of a flat face.
fn section(sides: &[Side], frame: &Frame, level: f64) -> Option<Vec<Outline>> {
    let mut next: BTreeMap<&EdgeId, (&EdgeId, Segment)> = BTreeMap::new();
    for side in sides {
        let across = |p: V3| dot(p, frame.z) - level;
        if let Carrier::Plane { normal } = side.carrier {
            if dot(normal, frame.z).abs() > ALONG {
                continue;
            }
        }
        // Seen from outside, a boundary runs down on the left of the material
        // of the face and up on its right.
        let (mut left, mut right) = (Vec::new(), Vec::new());
        for (id, from, to) in &side.edges {
            let (a, b) = (across(*from), across(*to));
            if (a > 0.0) == (b > 0.0) {
                continue;
            }
            let (a2, b2) = (flat(frame, *from), flat(frame, *to));
            if super::outline::far(a2, b2) > SAME {
                return None;
            }
            let place = [0, 1].map(|k| f64::midpoint(a2[k], b2[k]));
            if a > 0.0 {
                left.push((id, place));
            } else {
                right.push((id, place));
            }
        }
        if left.len() != right.len() {
            return None;
        }
        for (start, from) in left {
            let ahead = |to: P2| -> f64 {
                match side.carrier {
                    Carrier::Plane { normal } => {
                        let outward = if side.against {
                            scale(normal, -1.0)
                        } else {
                            normal
                        };
                        let along = flat(frame, cross(frame.z, outward));
                        (to[0] - from[0]) * along[0] + (to[1] - from[1]) * along[1]
                    }
                    Carrier::Cylinder { origin, .. } => {
                        let center = flat(frame, origin);
                        let angle = |p: P2| (p[1] - center[1]).atan2(p[0] - center[0]);
                        let turn = angle(to) - angle(from);
                        if side.against { -turn } else { turn }.rem_euclid(std::f64::consts::TAU)
                    }
                }
            };
            let (end, to, length) = right
                .iter()
                .map(|(id, place)| (*id, *place, ahead(*place)))
                .filter(|(_, _, length)| *length > 0.0)
                .min_by(|a, b| a.2.total_cmp(&b.2))?;
            let arc = match side.carrier {
                Carrier::Plane { .. } => None,
                Carrier::Cylinder { origin, .. } => Some((
                    flat(frame, origin),
                    if side.against { -length } else { length },
                )),
            };
            if next
                .insert(start, (end, Segment { from, to, arc }))
                .is_some()
            {
                return None;
            }
        }
    }
    let mut outlines = Vec::new();
    while let Some((&first, _)) = next.first_key_value() {
        let mut outline = Vec::new();
        let mut at = first;
        while let Some((end, segment)) = next.remove(at) {
            outline.push(segment);
            at = end;
        }
        if at != first {
            return None;
        }
        outlines.push(tidied(&outline)?);
    }
    Some(outlines)
}

struct Layer {
    outer: Vec<Outline>,
    inner: Vec<Outline>,
}

fn same_set(a: &[Outline], b: &[Outline]) -> bool {
    a.len() == b.len() && a.iter().all(|one| b.iter().any(|other| same(one, other)))
}

/// The heights of the flat faces.
fn levels(sides: &[Side], frame: &Frame) -> Vec<f64> {
    let mut heights: Vec<f64> = sides
        .iter()
        .filter(|side| {
            matches!(side.carrier, Carrier::Plane { normal }
                if dot(normal, frame.z).abs() > ALONG)
        })
        .flat_map(|side| side.edges.iter().map(|(_, from, _)| dot(*from, frame.z)))
        .collect();
    heights.sort_by(f64::total_cmp);
    let mut levels: Vec<f64> = Vec::new();
    for height in heights {
        if levels.last().is_none_or(|last| height - last > SAME) {
            levels.push(height);
        }
    }
    levels.into_iter().map(super::outline::rounded).collect()
}

fn part(sides: &[Side], frame: Frame) -> Option<Part> {
    let levels = levels(sides, &frame);
    let layers: Vec<Layer> = levels
        .windows(2)
        .map(|pair| {
            let (outer, inner) = section(sides, &frame, f64::midpoint(pair[0], pair[1]))?
                .into_iter()
                .partition(|outline| area(outline) > 0.0);
            Some(Layer { outer, inner })
        })
        .collect::<Option<_>>()?;
    let (&bottom, &top) = levels.first().zip(levels.last())?;
    if layers.iter().any(|layer| layer.outer.is_empty()) {
        return None;
    }
    let widest = layers
        .iter()
        .flat_map(|layer| &layer.outer)
        .max_by(|a, b| area(a).total_cmp(&area(b)))?;
    let covers = layers
        .iter()
        .flat_map(|layer| &layer.outer)
        .flat_map(|outline| samples(outline))
        .all(|p| holds(widest, p));
    let stock = if covers {
        widest.clone()
    } else {
        frame_around(&layers, 0.0)
    };
    let mut sweeps = vec![Sweep {
        outlines: vec![stock.clone()],
        level: bottom,
        length: top - bottom,
        cut: false,
    }];
    let mut cut = |outlines: Vec<Outline>, first: usize, last: usize| {
        // A cut starts where its outline is open to the outside.
        let (low, high) = (levels[first], levels[last + 1]);
        let from_below = first == 0 && last + 1 < layers.len();
        sweeps.push(Sweep {
            outlines,
            level: if from_below { low } else { high },
            length: if from_below { high - low } else { low - high },
            cut: true,
        });
    };
    let whole = [stock];
    let mut first = 0;
    while first < layers.len() {
        let outer = &layers[first].outer;
        let mut last = first;
        while last + 1 < layers.len() && same_set(outer, &layers[last + 1].outer) {
            last += 1;
        }
        if !same_set(outer, &whole) {
            let mut outlines = vec![frame_around(&layers, 1.0)];
            outlines.extend(outer.iter().cloned());
            cut(outlines, first, last);
        }
        first = last + 1;
    }
    let mut open: Vec<(Outline, usize)> = Vec::new();
    let mut openings: Vec<(Vec<Outline>, usize, usize)> = Vec::new();
    for at in 0..=layers.len() {
        let inner = layers.get(at).map_or(&[][..], |layer| &layer.inner);
        let (kept, ended): (Vec<_>, Vec<_>) = open
            .into_iter()
            .partition(|(outline, _)| inner.iter().any(|other| same(outline, other)));
        for (outline, first) in ended {
            let group = openings
                .iter_mut()
                .find(|(_, from, to)| *from == first && *to + 1 == at);
            match group {
                Some((outlines, _, _)) => outlines.push(outline),
                None => openings.push((vec![outline], first, at - 1)),
            }
        }
        open = kept;
        for outline in inner {
            if !open.iter().any(|(other, _)| same(outline, other)) {
                open.push((outline.clone(), at));
            }
        }
    }
    for (outlines, first, last) in openings {
        cut(outlines, first, last);
    }
    (sweeps.len() <= MAX_SWEEPS).then_some(Part { frame, sweeps })
}

/// A rectangle around all layers with a margin.
fn frame_around(layers: &[Layer], margin: f64) -> Outline {
    let mut low = [f64::INFINITY; 2];
    let mut high = [f64::NEG_INFINITY; 2];
    for p in layers
        .iter()
        .flat_map(|layer| &layer.outer)
        .flat_map(|outline| samples(outline))
    {
        for k in 0..2 {
            low[k] = low[k].min(p[k]);
            high[k] = high[k].max(p[k]);
        }
    }
    let [low, high] = [
        low.map(|v| ((v - margin) * 1.0e3).floor() / 1.0e3),
        high.map(|v| ((v + margin) * 1.0e3).ceil() / 1.0e3),
    ];
    let corners = [low, [high[0], low[1]], high, [low[0], high[1]]];
    (0..4)
        .map(|k| Segment {
            from: corners[k],
            to: corners[(k + 1) % 4],
            arc: None,
        })
        .collect()
}
