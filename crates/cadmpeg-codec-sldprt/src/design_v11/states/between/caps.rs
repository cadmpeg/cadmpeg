// SPDX-License-Identifier: Apache-2.0
//! The profile regions of an extrusion that its caps in its own stored state
//! bound (§6.1 "Profiles and regions").
//!
//! An extrusion of selected contours extrudes some regions of its sketch. Its
//! start and end caps carry the end-face identity of the extrusion. A cap in a
//! plane parallel to the sketch's whose edges each lie, along the sketch
//! normal, over one sketch curve bounds the extruded regions; the end cap of a
//! drafted extrusion or a cap on a face the extrusion ends at is rejected. In the state the file
//! stores after the extrusion no later feature has changed the caps.

use std::collections::HashMap;

use cadmpeg_core::decode::ResourceLimit;
use cadmpeg_ir::design::evaluation::HeldState;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::design::ids::{FeatureId, SketchEntityId, SketchId};
use cadmpeg_ir::design::names::NativeNameValue;
use cadmpeg_ir::design::ops::sketch::{Planar, PlanarCurve, Sketch, SketchEntity, SketchPlane};
use cadmpeg_ir::design::options::BodyForm;
use cadmpeg_ir::design::refs::EntityRef;
use cadmpeg_ir::design::selection::{OrderedSelection, PickTarget, Picks};
use cadmpeg_ir::document::Topology;
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::eval::decode::curve_point_solved;
use cadmpeg_ir::eval::finite_or_refusal;
use cadmpeg_ir::ids::{CurveId, EdgeId, FaceId, PointId, VertexId};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::topology::{EdgeCarrier, LoopBoundary};

use super::super::super::profile_check;
use super::super::super::sketch::{pick, selection};
use crate::resolved_features::hops::face_lists;

/// `FACE_ID_2001` codes of the end-face classes (§5.7).
const END_FACE_CODES: [i64; 2] = [40, 81];

/// The farthest, in millimetres, a point of a cap edge lies from the sketch
/// curve it lies on.
const EPS_ON_CURVE_MM: f64 = 1.0e-3;

/// The points sampled on each cap edge, besides its ends.
const EDGE_SAMPLES: u32 = 3;

/// The sketch geometry that the caps of an extrusion are read against.
pub(in crate::design_v11) struct Caps<'a> {
    pub(in crate::design_v11) sketches: &'a [Sketch],
    pub(in crate::design_v11) entities: &'a [SketchEntity<Planar>],
    /// The source identifier of each feature's history record.
    pub(in crate::design_v11) producers: HashMap<FeatureId, u32>,
    /// The sketch entity that generates each side face, by the producer's
    /// source identifier and the entity's local identifier.
    pub(in crate::design_v11) generators: &'a HashMap<(u32, u32), SketchEntityId>,
}

impl Caps<'_> {
    /// The regions of the profile sketch of the solid extrusion `feature` that
    /// its caps in `state`, the state after it, bound, where they differ from
    /// the regions of the whole sketch.
    pub(in crate::design_v11) fn regions(
        &self,
        feature: &Feature,
        state: &HeldState,
    ) -> Result<Option<OrderedSelection>, ResourceLimit> {
        let FeatureOperation::Extrude(extrude) = &feature.definition.operation else {
            return Ok(None);
        };
        if !matches!(extrude.output.body, Some(BodyForm::Solid)) {
            return Ok(None);
        }
        let Picks::Named(picks) = &extrude.profile.picks else {
            return Ok(None);
        };
        let [only] = picks.as_slice() else {
            return Ok(None);
        };
        let PickTarget::Sketch(sketch) = &only.target else {
            return Ok(None);
        };
        let (Some(frame), Ok(curves), Some(&producer)) = (
            self.frame(sketch),
            profile_check::curves(sketch, self.entities),
            self.producers.get(&feature.id),
        ) else {
            return Ok(None);
        };
        if let Some(loops) = cap_loops(state, i64::from(producer), frame, &curves)? {
            return Ok(Self::picks(sketch, &loops, &curves));
        }
        Ok(
            side_loops(sketch, state, producer, self.generators, &curves)
                .and_then(|loops| Self::picks(sketch, &loops, &curves)),
        )
    }

    /// The region picks of `sketch` that the cap `loops` bound, where they
    /// differ from the regions of the whole sketch.
    fn picks(
        sketch: &SketchId,
        loops: &[Vec<SketchEntityId>],
        curves: &HashMap<&SketchEntityId, &PlanarCurve>,
    ) -> Option<OrderedSelection> {
        if profile_check::check(sketch, loops, curves).ok()?.is_empty() {
            return None;
        }
        let regions = profile_check::stored_regions(sketch, loops, curves)
            .or_else(|| profile_check::bounded_regions(sketch, loops, curves))?;
        let picks = regions
            .into_iter()
            .map(|region| {
                pick(PickTarget::SketchRegion {
                    sketch: sketch.clone(),
                    region,
                })
            })
            .collect();
        selection(picks).ok()
    }

    /// The origin, normal and u-axis of `sketch`.
    fn frame(&self, sketch: &SketchId) -> Option<(Point3, Vector3, Vector3)> {
        let record = self.sketches.iter().find(|record| &record.id == sketch)?;
        let SketchPlane::Placed(plane) = &record.plane else {
            return None;
        };
        let frame = plane.resolved.as_ref()?;
        Some((
            frame.origin.get(),
            *frame.z_axis.as_raw(),
            *frame.x_axis.as_raw(),
        ))
    }
}

/// The loops of sketch curves whose side faces the extrusion `producer`
/// made in `state`: the curves that generate its side faces, where they
/// form closed chains of whole curves that meet no other, and where a region
/// of the sketch that shares a curve with them is not bounded by them alone.
/// A curve whose side face a later feature took, or that the extrusion
/// merged into another face, leaves its chain open, and no loops are stated.
/// A side face whose curve the identity records do not join leaves the side
/// curves incomplete, and no loops are stated.
fn side_loops(
    sketch: &SketchId,
    state: &HeldState,
    producer: u32,
    generators: &HashMap<(u32, u32), SketchEntityId>,
    curves: &HashMap<&SketchEntityId, &PlanarCurve>,
) -> Option<Vec<Vec<SketchEntityId>>> {
    use super::super::super::names::class::{FROM_SKETCH_ENTITY, FROM_SKETCH_ENTITY_3INT};
    let mut sides = std::collections::HashSet::new();
    for (entity, entry) in &state.names {
        let (EntityRef::Face(_), Some(native)) = (entity, &entry.native) else {
            continue;
        };
        let NativeNameValue::Integers(values) = &native.value else {
            continue;
        };
        let lists = face_lists(values).unwrap_or_else(|| vec![values.as_slice()]);
        for list in lists {
            let &[code, source, _, 0, local, ..] = list else {
                continue;
            };
            let (Ok(code), Ok(source), Ok(local)) = (
                u32::try_from(code),
                u32::try_from(source),
                u32::try_from(local),
            ) else {
                continue;
            };
            if (code == FROM_SKETCH_ENTITY || code == FROM_SKETCH_ENTITY_3INT) && source == producer
            {
                sides.insert(generators.get(&(source, local))?);
            }
        }
    }
    let side_curves = curves
        .iter()
        .filter(|(entity, _)| sides.contains(**entity))
        .map(|(&entity, &curve)| (entity, curve))
        .collect::<HashMap<_, _>>();
    if side_curves.is_empty() || side_curves.len() != sides.len() {
        return None;
    }
    // A region that cut or added no material makes no side face, as a
    // region that the extrusion does not take does. Only a region left out
    // that shares a curve with a side curve shows that the extrusion did not
    // take it.
    let shown = profile_check::region_curves(sketch, curves)?
        .iter()
        .any(|region| {
            region.iter().any(|entity| sides.contains(entity))
                && !region.iter().all(|entity| sides.contains(entity))
        });
    if !shown {
        return None;
    }
    let arrangement = profile_check::arrange(sketch, &side_curves, |_| true).ok()?;
    let chains = profile_check::whole_chains(&arrangement, &side_curves)?;
    Some(
        chains
            .into_iter()
            .map(|chain| chain.into_iter().cloned().collect())
            .collect(),
    )
}

/// The loops of sketch curves that the caps of the extrusion `producer` bound
/// in `state`: the caps at its start, else at its end. Each loop is the curves
/// its edges lie on, in ring order. `None` where no cap is found, or an edge
/// lies on no sketch curve or on several.
fn cap_loops(
    state: &HeldState,
    producer: i64,
    (origin, normal, u_axis): (Point3, Vector3, Vector3),
    curves: &HashMap<&SketchEntityId, &PlanarCurve>,
) -> Result<Option<Vec<Vec<SketchEntityId>>>, ResourceLimit> {
    let geometry = &state.records;
    let mut caps: [Vec<&FaceId>; 2] = [Vec::new(), Vec::new()];
    for (entity, entry) in &state.names {
        let (EntityRef::Face(face), Some(native)) = (entity, &entry.native) else {
            continue;
        };
        let NativeNameValue::Integers(values) = &native.value else {
            continue;
        };
        // A face that later features merged keeps each of its lists.
        let lists = face_lists(values).unwrap_or_else(|| vec![values.as_slice()]);
        for list in lists {
            if let &[code, source, _, 0, end, ..] = list {
                if END_FACE_CODES.contains(&code) && source == producer && (0..=1).contains(&end) {
                    caps[usize::from(end == 1)].push(face);
                }
            }
        }
    }
    let Some(caps) = caps.into_iter().find(|caps| !caps.is_empty()) else {
        return Ok(None);
    };
    let rings = geometry
        .loops
        .iter()
        .filter(|record| caps.contains(&&record.face))
        .map(|record| match &record.boundary {
            LoopBoundary::Ring(ring) => Some(ring.coedges().to_vec()),
            LoopBoundary::Vertex { .. } => None,
        })
        .collect::<Option<Vec<_>>>();
    let Some(rings) = rings else {
        return Ok(None);
    };
    let edge_of = geometry
        .coedges
        .iter()
        .map(|coedge| (&coedge.id, &coedge.edge))
        .collect::<HashMap<_, _>>();
    let samples = Samples::new(geometry);
    let mut edges = Vec::new();
    for ring in &rings {
        let mut points = Vec::new();
        for coedge in ring {
            let Some(edge) = edge_of.get(coedge) else {
                return Ok(None);
            };
            let Some(sampled) = samples.points(edge)? else {
                return Ok(None);
            };
            points.push(sampled);
        }
        edges.push(points);
    }
    let v_axis = normal.cross(u_axis);
    // A stored frame can be left-handed: try both senses of its v-axis.
    Ok([1.0, -1.0].into_iter().find_map(|sign: f64| {
        let local = |point: &Point3| {
            let d = Vector3::new(point.x - origin.x, point.y - origin.y, point.z - origin.z);
            (d.dot(u_axis), sign * d.dot(v_axis), d.dot(normal))
        };
        let mut loops = Vec::new();
        for ring in &edges {
            // A cap lies in a plane parallel to the sketch's, where the
            // extrusion starts or ends.
            let mut offsets = ring.iter().flatten().map(|point| local(point).2);
            let offset = offsets.next()?;
            if offsets.any(|w| (w - offset).abs() > EPS_ON_CURVE_MM) {
                return None;
            }
            let on = ring
                .iter()
                .map(|points| curve_through(points.iter().map(local), curves))
                .collect::<Vec<_>>();
            // A loop that no edge of lies on a sketch curve is a later
            // feature's, such as a hole through the cap.
            if on.iter().all(Option::is_none) {
                continue;
            }
            let mut entities: Vec<SketchEntityId> = Vec::new();
            for entity in on {
                let entity = entity?;
                if entities.last() != Some(entity) {
                    entities.push(entity.clone());
                }
            }
            if entities.len() > 1 && entities.first() == entities.last() {
                entities.pop();
            }
            loops.push(entities);
        }
        (!loops.is_empty()).then_some(loops)
    }))
}

/// The one curve of `curves` that every point lies on, in the sketch's
/// coordinates.
fn curve_through<'c>(
    points: impl Iterator<Item = (f64, f64, f64)>,
    curves: &HashMap<&'c SketchEntityId, &PlanarCurve>,
) -> Option<&'c SketchEntityId> {
    let points = points.collect::<Vec<_>>();
    let on = curves
        .iter()
        .filter(|(_, curve)| {
            points
                .iter()
                .all(|&(x, y, _)| distance(curve, x, y).is_some_and(|d| d <= EPS_ON_CURVE_MM))
        })
        .collect::<Vec<_>>();
    if let [(entity, _)] = on.as_slice() {
        return Some(**entity);
    }
    // Overlapping curves: the one whose ends are the edge's ends.
    let ends = points.get(..2)?;
    let mut ending = on.into_iter().filter(|(_, curve)| {
        curve_ends(curve).is_some_and(|curve_ends| {
            ends.iter().all(|&(x, y, _)| {
                curve_ends
                    .iter()
                    .any(|&(u, v)| (x - u).hypot(y - v) <= EPS_ON_CURVE_MM)
            })
        })
    });
    let (entity, _) = ending.next()?;
    ending.next().is_none().then_some(*entity)
}

/// The two ends of a line or an arc of `curve`.
fn curve_ends(curve: &PlanarCurve) -> Option<[(f64, f64); 2]> {
    match curve {
        PlanarCurve::Line { start, end } => {
            let (a, b) = (start.get(), end.get());
            Some([(a.u, a.v), (b.u, b.v)])
        }
        PlanarCurve::Arc {
            center,
            radius,
            start,
            end,
        } => {
            let (c, r) = (center.get(), radius.get());
            let at = |angle: f64| (c.u + r * angle.cos(), c.v + r * angle.sin());
            Some([at(start.get()), at(end.get())])
        }
        _ => None,
    }
}

/// The distance of the point `(u, v)` from `curve`; `None` for a curve the
/// check does not measure.
fn distance(curve: &PlanarCurve, u: f64, v: f64) -> Option<f64> {
    Some(match curve {
        PlanarCurve::Line { start, end } => {
            let (from, to) = (start.get(), end.get());
            let (du, dv) = (to.u - from.u, to.v - from.v);
            let length = du.hypot(dv);
            if length == 0.0 {
                return None;
            }
            let along =
                (((u - from.u) * du + (v - from.v) * dv) / (length * length)).clamp(0.0, 1.0);
            (u - from.u - along * du).hypot(v - from.v - along * dv)
        }
        PlanarCurve::Circle { center, radius } | PlanarCurve::Arc { center, radius, .. } => {
            let center = center.get();
            ((u - center.u).hypot(v - center.v) - radius.get()).abs()
        }
        _ => return None,
    })
}

/// Points on the edges of a topology: the ends and interior samples.
struct Samples<'t> {
    edges: HashMap<&'t EdgeId, &'t cadmpeg_ir::topology::Edge>,
    curves: HashMap<&'t CurveId, &'t cadmpeg_ir::geometry::Curve>,
    vertices: HashMap<&'t VertexId, &'t PointId>,
    points: HashMap<&'t PointId, Point3>,
}

impl<'t> Samples<'t> {
    fn new(geometry: &'t Topology) -> Self {
        Self {
            edges: geometry.edges.iter().map(|edge| (&edge.id, edge)).collect(),
            curves: geometry
                .curves
                .iter()
                .map(|curve| (&curve.id, curve))
                .collect(),
            vertices: geometry
                .vertices
                .iter()
                .map(|vertex| (&vertex.id, &vertex.point))
                .collect(),
            points: geometry
                .points
                .iter()
                .map(|point| (&point.id, point.position().get()))
                .collect(),
        }
    }

    /// The ends of `edge` and points inside it; `None` where its curve
    /// cannot be evaluated.
    fn points(&self, edge: &EdgeId) -> Result<Option<Vec<Point3>>, ResourceLimit> {
        let Some(edge) = self.edges.get(edge) else {
            return Ok(None);
        };
        let mut points = Vec::new();
        if let Some(ends) = &edge.ends {
            for vertex in [&ends.start, &ends.end] {
                let point = self
                    .vertices
                    .get(vertex)
                    .and_then(|point| self.points.get(point));
                let Some(point) = point else {
                    return Ok(None);
                };
                points.push(*point);
            }
        }
        let (curve, interval) = match &edge.carrier {
            EdgeCarrier::Bounded(curve, interval) => (curve, Some(interval.endpoints())),
            EdgeCarrier::Curve(curve) => (curve, None),
            EdgeCarrier::Free | EdgeCarrier::Endpoints(_) => return Ok(Some(points)),
        };
        let Some(solved) = self
            .curves
            .get(curve)
            .and_then(|curve| curve.geometry.solved())
        else {
            return Ok(None);
        };
        let Some([start, end]) = interval.or_else(|| {
            solved
                .closed_traversal_range()
                .map(cadmpeg_ir::topology::IncreasingParameterInterval::endpoints)
        }) else {
            // An open curve that the edge bounds by its ends alone.
            return Ok((!points.is_empty()).then_some(points));
        };
        for sample in 1..=EDGE_SAMPLES {
            let at = start + (end - start) * f64::from(sample) / f64::from(EDGE_SAMPLES + 1);
            let Some(point) = finite_or_refusal(curve_point_solved(
                EvaluationAdmission::Standard,
                solved,
                at,
            ))?
            else {
                return Ok(None);
            };
            points.push(point.get());
        }
        Ok(Some(points))
    }
}

#[cfg(test)]
mod tests;
