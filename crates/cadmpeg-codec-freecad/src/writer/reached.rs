// SPDX-License-Identifier: Apache-2.0
//! Tolerances that reach from each vertex and edge to the curves and surfaces
//! that meet there.
//!
//! Open CASCADE takes a wire for open, or for one that crosses itself, where a
//! vertex or an edge lies farther from its face than its tolerance. A source
//! can hold such a gap without a tolerance for it.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::f64::consts::FRAC_PI_2;

use cadmpeg_core::decode::{DecodeContext, ResourceLimit};
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::eval::decode::curve_point;
use cadmpeg_ir::eval::finite_or_refusal;
use cadmpeg_ir::geometry::revolved::{RevolvedForm, RevolvedProfile};
use cadmpeg_ir::geometry::SolvedCurveGeometry;
use cadmpeg_ir::index::{ModelIndex, StandardIndex};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::PositiveLength;
use cadmpeg_ir::topology::{Coedge, Edge};
use cadmpeg_ir::CadIr;

use crate::loss::FreecadLossCode;

/// The widest gap in millimeters that is a tolerance and no other place.
// resource-cap: MAX_GAP_MM = N
pub(super) const MAX_GAP_MM: f64 = 1e-2;
/// The tolerance as a multiple of the gap that it covers.
const COVER: f64 = 1.5;
/// The parts of an edge between the points that are measured.
const PARTS: u32 = 32;

/// The widest gap in millimeters between a pole and an edge that ends there.
const POLE_GAP_MM: f64 = 1e-3;
/// The times that the parts beside each peak of the gap of an edge are halved.
const HALVINGS: u32 = 5;

/// The poles of `form`: the height parameter and the place of each.
pub(super) fn poles(form: &RevolvedForm) -> impl Iterator<Item = (f64, Point3)> + '_ {
    let heights = match form.profile {
        RevolvedProfile::Ruled { slope: 0.0, .. } => [None, None],
        RevolvedProfile::Ruled { radius, slope, .. } => [Some(-radius / slope), None],
        RevolvedProfile::Circular { offset: 0.0, .. } => [Some(-FRAC_PI_2), Some(FRAC_PI_2)],
        RevolvedProfile::Circular { .. } => [None, None],
    };
    (heights.into_iter().flatten()).map(move |v| (v, form.origin + form.z.scale(form.height_at(v))))
}

/// The points that are measured along an edge.
struct Along<'a> {
    curve: &'a SolvedCurveGeometry,
    part: f64,
    points: Vec<(f64, Point3)>,
}

impl Along<'_> {
    /// The widest gap that `gap` gives along the edge.
    fn widest(
        &self,
        admission: EvaluationAdmission<'_, '_>,
        gap: impl Fn(&Point3) -> Option<f64>,
    ) -> Result<Option<f64>, ResourceLimit> {
        let measured: Vec<_> = (self.points.iter())
            .filter_map(|(at, point)| Some((*at, gap(point)?)))
            .collect();
        let (Some((start, _)), Some((end, _))) = (measured.first(), measured.last()) else {
            return Ok(None);
        };
        let mut widest: f64 = 0.0;
        for (place, &(mut at, mut peak)) in measured.iter().enumerate() {
            let before = place.checked_sub(1).and_then(|before| measured.get(before));
            let beside = [before, measured.get(place + 1)];
            if (beside.into_iter().flatten()).any(|(_, gap)| *gap > peak) {
                continue;
            }
            let mut step = self.part;
            for _ in 0..HALVINGS {
                step /= 2.0;
                for beside in [at - step, at + step] {
                    if beside < *start || beside > *end {
                        continue;
                    }
                    let point = finite_or_refusal(curve_point(admission, self.curve, beside))?;
                    if let Some(wider) =
                        (point.and_then(|point| gap(&point.get()))).filter(|wider| *wider > peak)
                    {
                        (at, peak) = (beside, wider);
                    }
                }
            }
            widest = widest.max(peak);
        }
        Ok(Some(widest))
    }
}

/// The widest gap at each record of an arena, by the place of the record.
#[derive(Default)]
struct Gaps<'a>(BTreeMap<&'a str, f64>);

impl<'a> Gaps<'a> {
    fn add(&mut self, id: &'a str, gap: f64) {
        if gap <= MAX_GAP_MM {
            self.cover(id, gap);
        }
    }

    fn cover(&mut self, id: &'a str, gap: f64) {
        let widest = self.0.entry(id).or_insert(0.0);
        *widest = widest.max(gap);
    }

    /// The tolerance wider than `stated`, with `linear` as the room for the
    /// image of an edge on its surface.
    fn wider(
        &self,
        id: &str,
        stated: PositiveLength,
        linear: PositiveLength,
    ) -> Option<PositiveLength> {
        let gap = self.0.get(id).filter(|gap| **gap > linear.get() / 2.0)?;
        let wider = COVER.mul_add(*gap, linear.get());
        PositiveLength::new(wider).filter(|wider| wider.get() > stated.get())
    }
}

/// The edges or coedges that one worker measures at a time.
const CHUNK: usize = 16;

/// A gap at a record.
enum Found<'a> {
    Vertex(&'a str, f64),
    Edge(&'a str, f64),
}

/// The gaps `found` into the widest of each record.
fn apply<'a>(found: Vec<Found<'a>>, vertices: &mut Gaps<'a>, edges: &mut Gaps<'a>) {
    for found in found {
        match found {
            Found::Vertex(id, gap) => vertices.add(id, gap),
            Found::Edge(id, gap) => edges.add(id, gap),
        }
    }
}

/// The points along `edge`, and the gaps from its ends to them.
fn along<'a>(
    admission: EvaluationAdmission<'_, '_>,
    index: &ModelIndex<'a>,
    edge: &'a Edge,
) -> Result<Option<(Vec<Found<'a>>, Along<'a>)>, ResourceLimit> {
    let curve = edge
        .curve()
        .and_then(|id| index.curves(id.as_str(), StandardIndex));
    let (Some(geometry), Some(range)) = (
        curve.and_then(|curve| curve.geometry.solved()),
        edge.param_range(),
    ) else {
        return Ok(None);
    };
    let [start, end] = range.get();
    let mut points = Vec::new();
    for part in 0..=PARTS {
        let at = (end - start).mul_add(f64::from(part) / f64::from(PARTS), start);
        let point = curve_point(admission, geometry, at);
        points.extend(finite_or_refusal(point)?.map(|point| (at, point.get())));
    }
    let mut found = Vec::new();
    if let (Some(ends), Some(&first), Some(&last)) = (&edge.ends, points.first(), points.last()) {
        for (vertex, reached) in [(&ends.start, first.1), (&ends.end, last.1)] {
            if let Some((position, _)) = index.vertex_position(vertex.as_str()) {
                found.push(Found::Vertex(vertex.as_str(), position.distance(reached)));
            }
        }
    }
    let along = Along {
        curve: geometry,
        part: (end - start) / f64::from(PARTS),
        points,
    };
    Ok(Some((found, along)))
}

/// The gaps from the edge of `coedge` and its vertices to the surface of its
/// face.
fn on_surface<'a>(
    admission: EvaluationAdmission<'_, '_>,
    index: &ModelIndex<'a>,
    points: &BTreeMap<&str, Along<'_>>,
    coedge: &Coedge,
) -> Result<Vec<Found<'a>>, ResourceLimit> {
    let surface = index
        .loops(coedge.owner_loop.as_str(), StandardIndex)
        .and_then(|ring| index.faces(ring.face.as_str(), StandardIndex))
        .and_then(|face| index.surfaces(face.surface.as_str(), StandardIndex))
        .and_then(|surface| surface.geometry.solved());
    let (Some(surface), Some(edge)) = (surface, index.edges(coedge.edge.as_str(), StandardIndex))
    else {
        return Ok(Vec::new());
    };
    let gap = |point: &Point3| surface.signed_distance(*point).map(f64::abs);
    let mut found = Vec::new();
    if let Some(along) = points.get(edge.id.as_str()) {
        if let Some(widest) = along.widest(admission, gap)? {
            found.push(Found::Edge(edge.id.as_str(), widest));
        }
    }
    let form = RevolvedForm::of(surface);
    for vertex in edge.ends.iter().flat_map(|ends| [&ends.start, &ends.end]) {
        let Some((position, _)) = index.vertex_position(vertex.as_str()) else {
            continue;
        };
        if let Some(gap) = gap(position) {
            found.push(Found::Vertex(vertex.as_str(), gap));
        }
        for (_, pole) in form.iter().flat_map(poles) {
            let gap = pole.distance(*position);
            if gap <= POLE_GAP_MM {
                found.push(Found::Edge(edge.id.as_str(), gap));
            }
        }
    }
    Ok(found)
}

/// The new tolerances of the vertices and of the edges of `ir`, by their place
/// in the arena.
pub(super) struct Reached {
    vertices: Vec<(usize, PositiveLength)>,
    edges: Vec<(usize, PositiveLength)>,
}

impl Reached {
    pub(super) fn of(ctx: &DecodeContext<'_>, ir: &CadIr) -> Result<Self, ResourceLimit> {
        let index = ModelIndex::new_model_only(ir);
        let mut points = BTreeMap::new();
        let (mut vertices, mut edges) = (Gaps::default(), Gaps::default());
        let measured = ctx.try_map_chunks(&ir.geometry.edges, CHUNK, |ctx, edge| {
            let along = along(EvaluationAdmission::Write(ctx), &index, edge)?;
            Ok::<_, ResourceLimit>(along.map(|along| (edge.id.as_str(), along)))
        })?;
        for (id, (found, along)) in measured.flatten() {
            apply(found, &mut vertices, &mut edges);
            points.insert(id, along);
        }
        let measured = ctx.try_map_chunks(&ir.geometry.coedges, CHUNK, |ctx, coedge| {
            on_surface(EvaluationAdmission::Write(ctx), &index, &points, coedge)
        })?;
        for found in measured {
            apply(found, &mut vertices, &mut edges);
        }
        let linear = ir.tolerances.linear;
        let mut wider_edges = Vec::new();
        for (at, edge) in ir.geometry.edges.iter().enumerate() {
            let stated = edge.tolerance.unwrap_or(linear);
            let wider = edges.wider(edge.id.as_str(), stated, linear);
            wider_edges.extend(wider.map(|wider| (at, wider)));
            // The tolerance of a vertex is no less than that of its edges.
            for vertex in edge.ends.iter().flat_map(|ends| [&ends.start, &ends.end]) {
                if let Some(wider) = wider {
                    vertices.cover(vertex.as_str(), wider.get());
                }
            }
        }
        let wider_vertices = (ir.geometry.vertices.iter().enumerate())
            .filter_map(|(at, vertex)| {
                let stated = vertex.tolerance.unwrap_or(linear);
                Some((at, vertices.wider(vertex.id.as_str(), stated, linear)?))
            })
            .collect();
        Ok(Self {
            vertices: wider_vertices,
            edges: wider_edges,
        })
    }

    /// State the wider tolerances in `ir`, with one note for each tolerance of
    /// the source that they replace and one for all records without their own.
    pub(super) fn state(self, ir: &mut Cow<'_, CadIr>) -> Vec<LossNote> {
        if self.vertices.is_empty() && self.edges.is_empty() {
            return Vec::new();
        }
        let ir = ir.to_mut();
        let mut widened = Widened::default();
        for (at, tolerance) in self.vertices {
            let vertex = &mut ir.geometry.vertices[at];
            let stated = vertex.tolerance.replace(tolerance);
            widened.add("vertex", vertex.id.as_str(), stated, tolerance);
        }
        for (at, tolerance) in self.edges {
            let edge = &mut ir.geometry.edges[at];
            let stated = edge.tolerance.replace(tolerance);
            widened.add("edge", edge.id.as_str(), stated, tolerance);
        }
        widened.losses(ir.tolerances.linear)
    }
}

/// The records whose tolerance became wider.
#[derive(Default)]
struct Widened {
    losses: Vec<LossNote>,
    /// The number of records without a tolerance of their own, and the widest
    /// tolerance that one of them got.
    unstated: (usize, f64),
}

impl Widened {
    fn add(&mut self, kind: &str, id: &str, stated: Option<PositiveLength>, wider: PositiveLength) {
        if let Some(stated) = stated {
            self.losses
                .push(FreecadLossCode::WriterToleranceWidened.note(format!(
                    "the tolerance of {kind} {id} is widened from {:e} mm to {:e} mm, to reach \
                     the curves and surfaces that meet there",
                    stated.get(),
                    wider.get()
                )));
        } else {
            let (count, widest) = self.unstated;
            self.unstated = (count + 1, widest.max(wider.get()));
        }
    }

    fn losses(mut self, linear: PositiveLength) -> Vec<LossNote> {
        let (count, widest) = self.unstated;
        if count > 0 {
            self.losses
                .push(FreecadLossCode::WriterToleranceWidened.note(format!(
                    "{count} vertices and edges without their own tolerance get one wider than \
                     the {:e} mm of the document, up to {widest:e} mm, to reach the curves and \
                     surfaces that meet there",
                    linear.get()
                )));
        }
        self.losses
    }
}
