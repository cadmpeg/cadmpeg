// SPDX-License-Identifier: Apache-2.0
//! Neutral B-rep of one exact stream.
//!
//! One neutral face is written per face region (§8.19). Carriers come from
//! [`frames`]; loops, sides, and vertices from [`topology`]. Neutral loops
//! run with the stored coedge order of a face, or against it when the face
//! is turned (see [`topology::resolve`]); coedge senses and pcurve ranges
//! follow that traversal.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_ir::math::array::{cross, distance, dot, norm, scale};
use std::collections::{BTreeMap, BTreeSet, HashMap};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::annotations::{AnnotationBuilder, StreamHandle};
use cadmpeg_ir::geometry::legacy_cache::FitTolerance;
use cadmpeg_ir::geometry::pcurve::{Pcurve, PcurveGeometry, PcurveMetadata};
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry as IrCurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface,
    SurfaceGeometry as IrSurfaceGeometry,
};
use cadmpeg_ir::identity_hash::FastBuildHasher;
use cadmpeg_ir::ids::{
    BodyId, CoedgeId, CurveId, EdgeId, FaceId, IdentityKey, LoopId, PcurveId, PointId, RegionId,
    ShellId, SurfaceId, VertexId,
};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::DirectedParameterRange;
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::scalar::ParameterInterval;
use cadmpeg_ir::topology::owners::loops_from_faces;
use cadmpeg_ir::topology::shell_components::{connected_faces, Join};
use cadmpeg_ir::topology::{
    radial_rings, Body, BodyKind, Coedge, Edge, EdgeCarrier, Face, FaceLoops, Loop, LoopBoundary,
    LoopRing, PcurveUse, Point, Region, Sense, Shell, Vertex,
};
use cadmpeg_ir::Exactness;

use super::eval::{curve_interval, nearest_distance};
use super::frames::{self, CarrierRefusal, CurveChart, SurfaceChart, UvMap, MILLIMETRES_PER_METRE};
use super::model::{CurveGeometry, ExactModel, SurfaceGeometry, Vec2, Vec3};
use super::residue;
use super::resolve::{domain_point, PcurveSlot};
use super::topology::{self, Topology};
use crate::loss::{LossTally, PvzLossCode};
use crate::tolerance::ENDPOINT_TOLERANCE;

const RESIDUAL_MARGIN: f64 = 1.5;
const SPREAD_MARGIN: f64 = 1.5;
const CHORD_SAMPLES: usize = 64;
const SIDE_SAMPLES: usize = 16;
const SIDE_AGREEMENT: f64 = 0.5;
const DOMAIN_EXTENT_TOLERANCE: f64 = 1.0e-9;

pub(crate) struct Sink<'s> {
    pub(crate) geometry: &'s mut cadmpeg_ir::brep::Topology,
    pub(crate) annotations: &'s mut AnnotationBuilder,
    pub(crate) losses: &'s mut Vec<LossNote>,
    pub(crate) stream: &'s StreamHandle,
    pub(crate) member: &'s str,
}

struct Ids<'k> {
    scope: &'k IdentityKey,
}

macro_rules! minter {
    ($name:ident, $ty:ty, $kind:literal) => {
        fn $name(&self, key: impl Into<IdentityKey>) -> $ty {
            <$ty>::compose(
                &cadmpeg_ir::identity_namespace!("pvz", "model", $kind),
                self.scope.clone().colon(key),
            )
        }
    };
}

impl Ids<'_> {
    minter!(surface, SurfaceId, "surface");
    minter!(face, FaceId, "face");
    minter!(loop_, LoopId, "loop");
    minter!(coedge, CoedgeId, "coedge");
    minter!(edge, EdgeId, "edge");
    minter!(curve, CurveId, "curve");
    minter!(pcurve, PcurveId, "pcurve");
    minter!(vertex, VertexId, "vertex");
    minter!(point, PointId, "point");
    minter!(shell, ShellId, "shell");
    minter!(region, RegionId, "region");

    fn body(&self) -> BodyId {
        BodyId::compose(
            &cadmpeg_ir::identity_namespace!("pvz", "model", "body"),
            self.scope.clone(),
        )
    }

    fn sheet_body(&self) -> BodyId {
        BodyId::compose(
            &cadmpeg_ir::identity_namespace!("pvz", "model", "body"),
            self.scope.clone().colon(cadmpeg_ir::identity_key!("sheet")),
        )
    }

    fn pair(first: usize, second: usize) -> IdentityKey {
        IdentityKey::from(first).colon(second)
    }
}

#[derive(Debug, Clone, Copy)]
struct Arenas {
    loops: usize,
    coedges: usize,
    faces: usize,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum PcurveTransfer {
    Mapped(UvMap),
    Omitted,
}

struct FaceCarrier {
    geometry: SolvedSurfaceGeometry,
    transfer: PcurveTransfer,
    side: f64,
}

fn finite_point(value: Vec3) -> Result<FinitePoint3, CodecError> {
    let [x, y, z] = scale(value, MILLIMETRES_PER_METRE);
    FinitePoint3::new(Point3::new(x, y, z))
        .ok_or_else(|| CodecError::malformed("exact-stream vertex is not finite"))
}

fn sample_step(count: usize, limit: usize) -> usize {
    count
        .checked_sub(1)
        .and_then(|last| last.checked_div(limit))
        .and_then(|quot| quot.checked_add(1))
        .unwrap_or(1)
}

fn annotation_error(error: impl std::fmt::Display) -> CodecError {
    CodecError::malformed(format_args!("pvz exact annotation: {error}"))
}

pub(crate) fn emit(
    ctx: &DecodeContext<'_>,
    exact: &ExactModel,
    scope: &IdentityKey,
    sink: &mut Sink<'_>,
) -> Result<Vec<BodyId>, CodecError> {
    emit_with_work(ctx, exact, scope, sink, topology::work_limit(exact))
}

fn emit_with_work(
    ctx: &DecodeContext<'_>,
    exact: &ExactModel,
    scope: &IdentityKey,
    sink: &mut Sink<'_>,
    work: usize,
) -> Result<Vec<BodyId>, CodecError> {
    sink.losses
        .extend(residue::unread_records(ctx, exact, sink.member)?);
    sink.losses
        .extend(residue::unknown_bits(ctx, exact, sink.member)?);
    sink.losses
        .extend(residue::unbounded_faces(ctx, exact, sink.member)?);
    let mut tally = LossTally::default();
    tally.add(PvzLossCode::ExactRecordUninterpreted, exact.opaque.len());
    if exact.faces.iter().all(|face| face.loops.is_empty()) {
        let face_id = |index| Ids { scope }.face(Ids::pair(index, 0));
        sink.losses.extend(residue::left_out_faces(
            ctx,
            exact,
            sink.member,
            None,
            None,
            face_id,
        )?);
        sink.losses
            .extend(tally.notes(&format!("geometry member {:?}: ", sink.member)));
        return Ok(Vec::new());
    }
    let topology = topology::resolve(exact, work)?;
    let ids = Ids { scope };
    let mut writer = Writer {
        ctx,
        exact,
        topology: &topology,
        ids,
        sink,
        tally,
        dropped: BTreeSet::new(),
    };
    let bodies = writer.write()?;
    let Writer {
        tally, sink, ids, ..
    } = writer;
    let open = sink
        .geometry
        .bodies
        .iter()
        .find(|body| body.kind == BodyKind::Sheet && bodies.contains(&body.id));
    sink.losses.extend(residue::left_out_faces(
        ctx,
        exact,
        sink.member,
        Some(&topology),
        open.map(|body| &body.id),
        |index| ids.face(Ids::pair(index, 0)),
    )?);
    sink.losses
        .extend(tally.notes(&format!("geometry member {:?}: ", sink.member)));
    Ok(bodies)
}

struct Writer<'w, 's, 'c, 'k> {
    ctx: &'w DecodeContext<'c>,
    exact: &'w ExactModel,
    topology: &'w Topology,
    ids: Ids<'k>,
    sink: &'w mut Sink<'s>,
    tally: LossTally,
    dropped: BTreeSet<(usize, usize)>,
}

impl Writer<'_, '_, '_, '_> {
    fn derived(&mut self, key: impl Into<cadmpeg_ir::annotations::AnnotationKey>) {
        self.sink.annotations.exactness(key, Exactness::Derived);
    }

    fn located(
        &mut self,
        key: impl Into<cadmpeg_ir::annotations::AnnotationKey> + Copy,
        offset: usize,
        tag: &str,
    ) {
        self.sink.annotations.note(
            key,
            self.sink.stream,
            cadmpeg_core::decode::u64_from_index(offset),
            Some(tag),
        );
        self.derived(key);
    }

    fn write(&mut self) -> Result<Vec<BodyId>, CodecError> {
        let first = Arenas {
            loops: self.sink.geometry.loops.len(),
            coedges: self.sink.geometry.coedges.len(),
            faces: self.sink.geometry.faces.len(),
        };
        let carriers = self.write_surfaces()?;
        self.dropped = self.degenerate_coedges(&carriers);
        self.tally.add(
            PvzLossCode::ExactCoedgeDegenerateOmitted,
            self.dropped.len(),
        );
        let used_edges = self.used_edges();
        let charts = self.write_curves(&used_edges)?;
        let used_vertices = self.write_edges(&used_edges, &charts)?;
        self.write_vertices(&used_vertices)?;
        self.write_faces(&carriers)?;
        self.write_shells(first)
    }

    fn write_surfaces(&mut self) -> Result<Vec<Option<FaceCarrier>>, CodecError> {
        let mut carriers = Vec::new();
        for (index, face) in self.exact.faces.iter().enumerate() {
            if face.loops.is_empty() {
                carriers.push(None);
                continue;
            }
            let carrier = self.face_carrier(index)?;
            let id = self.ids.surface(index);
            let geometry = match &carrier {
                Some(carrier) => carrier.geometry.clone(),
                None => SolvedSurfaceGeometry::Unknown { record: None },
            };
            self.ctx.charge_entities(1, "pvz exact surface")?;
            self.sink.geometry.surfaces.push(Surface::new(
                id.clone(),
                IrSurfaceGeometry::Solved(geometry),
            ));
            self.sink.annotations.note(
                &id,
                self.sink.stream,
                cadmpeg_core::decode::u64_from_index(face.offset),
                Some("0x13"),
            );
            let exactness = if carrier.is_some() {
                Exactness::Derived
            } else {
                Exactness::Unknown
            };
            self.sink.annotations.exactness(&id, exactness);
            carriers.push(Some(carrier.unwrap_or(FaceCarrier {
                geometry: SolvedSurfaceGeometry::Unknown { record: None },
                transfer: PcurveTransfer::Omitted,
                side: 1.0,
            })));
        }
        Ok(carriers)
    }

    fn face_carrier(&mut self, index: usize) -> Result<Option<FaceCarrier>, CodecError> {
        let face = &self.exact.faces[index];
        let slot = self.topology.faces[index].slot;
        let embedded = || face.surface.embedded.as_ref().map(frames::bspline_chart);
        let edgeless = face.loops.iter().any(|loop_index| {
            self.exact.loops[*loop_index]
                .coedges
                .iter()
                .any(|coedge| coedge.edge.is_none())
        });
        let pcurve_count: usize = face
            .loops
            .iter()
            .map(|loop_index| self.exact.loops[*loop_index].coedges.len())
            .sum();
        let identity = |chart: SurfaceChart| FaceCarrier {
            geometry: chart.geometry,
            transfer: PcurveTransfer::Mapped(UvMap::IDENTITY),
            side: 1.0,
        };
        Ok(match (&face.surface.geometry, slot) {
            (SurfaceGeometry::Undefined { .. }, _) => {
                self.tally.add(PvzLossCode::ExactSurfaceUntyped, 1);
                None
            }
            (SurfaceGeometry::Bspline(surface), _) => match frames::bspline_chart(surface) {
                Ok(chart) => {
                    if slot.is_none() {
                        self.tally
                            .add(PvzLossCode::ExactPcurveUntransferred, pcurve_count);
                        Some(FaceCarrier {
                            transfer: PcurveTransfer::Omitted,
                            ..identity(chart)
                        })
                    } else {
                        Some(identity(chart))
                    }
                }
                Err(_) => {
                    self.tally.add(PvzLossCode::ExactSurfaceUntyped, 1);
                    None
                }
            },
            (geometry, Some(PcurveSlot::Native)) => match frames::analytic_chart(geometry) {
                Ok(chart) => {
                    let [[a, b], [c, d]] = chart.map.linear;
                    let side = if a * d - b * c < 0.0 { -1.0 } else { 1.0 };
                    Some(FaceCarrier {
                        geometry: chart.geometry,
                        transfer: PcurveTransfer::Mapped(chart.map),
                        side,
                    })
                }
                Err(refusal) => self.embedded_fallback(index, refusal, embedded()),
            },
            (geometry, Some(PcurveSlot::Secondary)) => {
                if edgeless {
                    return Ok(self.embedded_fallback(
                        index,
                        CarrierRefusal::Frame(
                            "an analytic face with secondary pcurves has an edgeless coedge",
                        ),
                        embedded(),
                    ));
                }
                if let SurfaceGeometry::Torus(torus) = geometry {
                    if norm(torus.major_cos) <= norm(torus.minor_cos) {
                        return Ok(self.embedded_fallback(
                            index,
                            CarrierRefusal::Frame("the torus is a horn or spindle torus"),
                            embedded(),
                        ));
                    }
                }
                match frames::analytic_chart(geometry) {
                    Ok(chart) => {
                        self.tally
                            .add(PvzLossCode::ExactSecondaryPcurveOmitted, pcurve_count);
                        let side = self.secondary_side(index, &chart)?;
                        Some(FaceCarrier {
                            geometry: chart.geometry,
                            transfer: PcurveTransfer::Omitted,
                            side,
                        })
                    }
                    Err(refusal) => self.embedded_fallback(index, refusal, embedded()),
                }
            }
            (geometry, None) => {
                self.tally
                    .add(PvzLossCode::ExactPcurveUntransferred, pcurve_count);
                match frames::analytic_chart(geometry) {
                    Ok(chart) => Some(FaceCarrier {
                        geometry: chart.geometry,
                        transfer: PcurveTransfer::Omitted,
                        side: 1.0,
                    }),
                    Err(_) => {
                        self.tally.add(PvzLossCode::ExactSurfaceUntyped, 1);
                        None
                    }
                }
            }
        })
    }

    fn embedded_fallback(
        &mut self,
        index: usize,
        refusal: CarrierRefusal,
        embedded: Option<Result<SurfaceChart, CarrierRefusal>>,
    ) -> Option<FaceCarrier> {
        let secondary = self.topology.faces[index].slot == Some(PcurveSlot::Secondary);
        match embedded {
            Some(Ok(chart)) if secondary => {
                if refusal != CarrierRefusal::Untyped {
                    self.tally.add(PvzLossCode::ExactSurfaceAsBspline, 1);
                }
                Some(FaceCarrier {
                    geometry: chart.geometry,
                    transfer: PcurveTransfer::Mapped(UvMap::IDENTITY),
                    side: 1.0,
                })
            }
            Some(Ok(chart)) => {
                self.tally.add(PvzLossCode::ExactSurfaceAsBspline, 1);
                let pcurves: usize = self.exact.faces[index]
                    .loops
                    .iter()
                    .map(|loop_index| self.exact.loops[*loop_index].coedges.len())
                    .sum();
                self.tally
                    .add(PvzLossCode::ExactPcurveUntransferred, pcurves);
                Some(FaceCarrier {
                    geometry: chart.geometry,
                    transfer: PcurveTransfer::Omitted,
                    side: 1.0,
                })
            }
            _ => {
                self.tally.add(PvzLossCode::ExactSurfaceUntyped, 1);
                None
            }
        }
    }

    fn secondary_side(&self, index: usize, chart: &SurfaceChart) -> Result<f64, CodecError> {
        let face = &self.exact.faces[index];
        let points: Vec<Vec2> = self.topology.faces[index]
            .loops
            .iter()
            .filter_map(|loop_| loop_.polygon.as_ref())
            .flat_map(|polygon| polygon.points.iter().copied())
            .collect();
        let step = sample_step(points.len(), SIDE_SAMPLES);
        let geometry = IrSurfaceGeometry::Solved(chart.geometry.clone());
        let raw = |vector: cadmpeg_ir::math::Vector3| [vector.x, vector.y, vector.z];
        let mut votes = 0_i64;
        for uv in points.iter().step_by(step) {
            let (Some(point), Some(normal)) = (
                domain_point(face, PcurveSlot::Secondary, *uv),
                topology::domain_normal(self.exact, index, PcurveSlot::Secondary, *uv),
            ) else {
                continue;
            };
            let [x, y, z] = scale(point, MILLIMETRES_PER_METRE);
            let Some(parameters) =
                cadmpeg_ir::eval::analytic_surface_parameters(&geometry, Point3::new(x, y, z))
            else {
                continue;
            };
            let parameters = parameters.get();
            let partials = match cadmpeg_ir::eval::surface_partials(
                self.ctx,
                &geometry,
                parameters.u,
                parameters.v,
            ) {
                Ok(partials) => partials.into_raw(),
                Err(failure) => {
                    failure.non_finite().map_err(CodecError::ResourceLimit)?;
                    continue;
                }
            };
            let neutral = cross(raw(partials.du), raw(partials.dv));
            let length = norm(neutral);
            if !(length > 0.0 && length.is_finite()) {
                continue;
            }
            let agreement = dot(normal, neutral) / length;
            if agreement >= SIDE_AGREEMENT {
                votes = votes
                    .checked_add(1)
                    .ok_or_else(|| CodecError::malformed("PVZ side vote counter overflows"))?;
            } else if agreement <= -SIDE_AGREEMENT {
                votes = votes
                    .checked_sub(1)
                    .ok_or_else(|| CodecError::malformed("PVZ side vote counter underflows"))?;
            }
        }
        Ok(if votes < 0 { -1.0 } else { 1.0 })
    }

    fn degenerate_coedges(&self, carriers: &[Option<FaceCarrier>]) -> BTreeSet<(usize, usize)> {
        let mut dropped = BTreeSet::new();
        for (face, carrier) in self.topology.faces.iter().zip(carriers) {
            let Some(carrier) = carrier else {
                continue;
            };
            for loop_topology in &face.loops {
                let record = &self.exact.loops[loop_topology.index];
                let collapsed: Vec<usize> = record
                    .coedges
                    .iter()
                    .enumerate()
                    .filter(|(position, coedge)| {
                        let Some(edge) = coedge.edge else {
                            return false;
                        };
                        let one_vertex = match edge
                            .checked_mul(2)
                            .and_then(|first| Some((first, first.checked_add(1)?)))
                        {
                            Some((first, second)) => {
                                self.topology.slot_vertex.get(first)
                                    == self.topology.slot_vertex.get(second)
                            }
                            None => false,
                        };
                        let extent = loop_topology.coedges[*position]
                            .uv_ends
                            .map_or(0.0, |[start, end]| distance(start, end));
                        let singular_chart = matches!(carrier.transfer, PcurveTransfer::Mapped(_))
                            && extent > DOMAIN_EXTENT_TOLERANCE;
                        self.topology.singular_edges.contains(&edge)
                            && one_vertex
                            && !singular_chart
                    })
                    .map(|(position, _)| position)
                    .collect();
                if collapsed.len() < record.coedges.len() {
                    dropped.extend(
                        collapsed
                            .into_iter()
                            .map(|position| (loop_topology.index, position)),
                    );
                }
            }
        }
        dropped
    }

    fn used_edges(&self) -> BTreeSet<usize> {
        self.exact
            .loops
            .iter()
            .enumerate()
            .flat_map(|(index, record)| {
                record
                    .coedges
                    .iter()
                    .enumerate()
                    .filter(move |(position, _)| !self.dropped.contains(&(index, *position)))
                    .filter_map(|(_, coedge)| coedge.edge)
            })
            .map(|edge| self.topology.written_edge(edge).0)
            .collect()
    }

    fn write_curves(
        &mut self,
        used: &BTreeSet<usize>,
    ) -> Result<BTreeMap<usize, CurveChart>, CodecError> {
        let mut charts = BTreeMap::new();
        for edge in used {
            let record = &self.exact.edges[*edge];
            let chart = if self.topology.singular_edges.contains(edge) {
                let first = edge
                    .checked_mul(2)
                    .ok_or_else(|| CodecError::malformed("PVZ edge vertex slot overflows"))?;
                let vertex = self.topology.slot_vertex[first];
                let point = finite_point(self.topology.vertices[vertex])?;
                Ok(CurveChart {
                    geometry: SolvedCurveGeometry::Degenerate(
                        cadmpeg_ir::geometry::analytic::DegenerateCurve::new(point),
                    ),
                    parameter: [1.0, 0.0],
                })
            } else {
                frames::edge_curve(&record.geometry)
            };
            let Ok(chart) = chart else {
                self.tally.add(PvzLossCode::ExactCurveUntyped, 1);
                continue;
            };
            let id = self.ids.curve(*edge);
            self.ctx.charge_entities(1, "pvz exact curve")?;
            self.sink.geometry.curves.push(Curve::new(
                id.clone(),
                IrCurveGeometry::Solved(chart.geometry.clone()),
            ));
            self.located(&id, record.offset, "0x14");
            charts.insert(*edge, chart);
        }
        Ok(charts)
    }

    fn write_edges(
        &mut self,
        used: &BTreeSet<usize>,
        charts: &BTreeMap<usize, CurveChart>,
    ) -> Result<BTreeSet<usize>, CodecError> {
        let mut vertices = BTreeSet::new();
        let merged: BTreeSet<usize> = self
            .topology
            .partners
            .values()
            .map(|(class, _)| *class)
            .collect();
        self.tally.add(
            PvzLossCode::ExactEdgeUsesMerged,
            self.topology.partners.len(),
        );
        self.tally.add(
            PvzLossCode::ExactEdgePartnerAssumed,
            self.topology.contested_partners,
        );
        for edge in used {
            let record = &self.exact.edges[*edge];
            let first = edge
                .checked_mul(2)
                .ok_or_else(|| CodecError::malformed("PVZ edge vertex slot overflows"))?;
            let second = first
                .checked_add(1)
                .ok_or_else(|| CodecError::malformed("PVZ edge vertex slot overflows"))?;
            let start = self.topology.slot_vertex[first];
            let end = self.topology.slot_vertex[second];
            let carrier = match charts.get(edge) {
                Some(_) if self.topology.singular_edges.contains(edge) => {
                    EdgeCarrier::Curve(self.ids.curve(*edge))
                }
                Some(chart) => {
                    match curve_interval(&record.geometry)
                        .map(|range| chart.interval(range))
                        .and_then(|range| ParameterInterval::new(range).ok())
                    {
                        Some(interval) => EdgeCarrier::Bounded(self.ids.curve(*edge), interval),
                        None => EdgeCarrier::Curve(self.ids.curve(*edge)),
                    }
                }
                None => EdgeCarrier::Free,
            };
            let id = self.ids.edge(*edge);
            let merged = merged.contains(edge);
            self.ctx.charge_entities(1, "pvz exact edge")?;
            self.sink.geometry.edges.push(Edge {
                ends: Some(cadmpeg_ir::topology::EdgeEnds::new(
                    self.ids.vertex(start),
                    self.ids.vertex(end),
                )),
                tolerance: merged
                    .then(|| {
                        cadmpeg_ir::scalar::PositiveLength::new(
                            ENDPOINT_TOLERANCE * SPREAD_MARGIN * MILLIMETRES_PER_METRE,
                        )
                    })
                    .flatten(),
                ..Edge::new(id.clone(), carrier)
            });
            self.located(&id, record.offset, "0x14");
            if merged {
                self.sink.annotations.exactness(&id, Exactness::Inferred);
            }
            vertices.extend([start, end]);
        }
        for ((loop_index, position), base) in &self.topology.free_slots {
            let second = base
                .checked_add(1)
                .ok_or_else(|| CodecError::malformed("PVZ free vertex slot overflows"))?;
            let start = self.topology.slot_vertex[*base];
            let end = self.topology.slot_vertex[second];
            let id = self
                .ids
                .edge(cadmpeg_ir::identity_key!("free").colon(Ids::pair(*loop_index, *position)));
            self.ctx.charge_entities(1, "pvz exact edge")?;
            self.sink.geometry.edges.push(Edge {
                ends: Some(cadmpeg_ir::topology::EdgeEnds::new(
                    self.ids.vertex(start),
                    self.ids.vertex(end),
                )),
                ..Edge::new(id.clone(), EdgeCarrier::Free)
            });
            self.derived(&id);
            vertices.extend([start, end]);
        }
        Ok(vertices)
    }

    fn write_vertices(&mut self, used: &BTreeSet<usize>) -> Result<(), CodecError> {
        for vertex in used {
            if self.topology.unplaced.contains(vertex) {
                return Err(CodecError::NotImplemented(format!(
                    "exact-stream vertex {vertex} has no position: no edge at it has a curve that \
                     evaluates, and no coedge at it has a pcurve that evaluates"
                )));
            }
            let point_id = self.ids.point(*vertex);
            let position = finite_point(self.topology.vertices[*vertex])?;
            let tolerance = (self.topology.vertex_spread[*vertex] * SPREAD_MARGIN)
                .max(ENDPOINT_TOLERANCE)
                * MILLIMETRES_PER_METRE;
            self.ctx.charge_entities(2, "pvz exact vertex")?;
            self.sink
                .geometry
                .points
                .push(Point::new(point_id.clone(), position, None));
            self.derived(&point_id);
            let id = self.ids.vertex(*vertex);
            self.sink.geometry.vertices.push(Vertex {
                tolerance: cadmpeg_ir::scalar::PositiveLength::new(tolerance),
                ..Vertex::new(id.clone(), point_id)
            });
            self.derived(&id);
            self.sink
                .annotations
                .field_exactness(&id, "tolerance", Exactness::Inferred)
                .map_err(annotation_error)?;
        }
        Ok(())
    }

    fn write_faces(&mut self, carriers: &[Option<FaceCarrier>]) -> Result<(), CodecError> {
        let first_coedge = self.sink.geometry.coedges.len();
        let mut open_loops = 0_usize;
        let mut mismatched = 0_usize;
        let mut gauged = 0_usize;
        for (index, carrier) in carriers.iter().enumerate() {
            let Some(carrier) = carrier else {
                continue;
            };
            let face_topology = &self.topology.faces[index];
            let record = &self.exact.faces[index];
            let reversed = face_topology.reversed;
            let traversal = if reversed { -1.0 } else { 1.0 };
            let sense = if traversal * face_topology.winding * carrier.side > 0.0 {
                Sense::Forward
            } else {
                Sense::Reversed
            };
            if !face_topology.side_derived {
                gauged = gauged
                    .checked_add(1)
                    .ok_or_else(|| CodecError::malformed("PVZ gauged face counter overflows"))?;
            }
            let regions: Vec<Vec<usize>> = if face_topology.regions.is_empty() {
                vec![Vec::new()]
            } else {
                face_topology
                    .regions
                    .iter()
                    .map(|region| region.loops.clone())
                    .collect()
            };
            for (region_index, members) in regions.iter().enumerate() {
                let face_id = self.ids.face(Ids::pair(index, region_index));
                let mut loop_ids = Vec::new();
                let mut residual: f64 = 0.0;
                for position in members {
                    let loop_topology = &face_topology.loops[*position];
                    if loop_topology.gap.is_none_or(|gap| gap > ENDPOINT_TOLERANCE) {
                        open_loops = open_loops.checked_add(1).ok_or_else(|| {
                            CodecError::malformed("PVZ open loop counter overflows")
                        })?;
                    }
                    let loop_id = self.ids.loop_(loop_topology.index);
                    let count = loop_topology.coedges.len();
                    let order: Vec<usize> = if reversed {
                        (0..count).rev().collect()
                    } else {
                        (0..count).collect()
                    };
                    let mut ring = Vec::new();
                    for coedge_position in order {
                        if self
                            .dropped
                            .contains(&(loop_topology.index, coedge_position))
                        {
                            continue;
                        }
                        let geometry = &loop_topology.coedges[coedge_position];
                        let source =
                            &self.exact.loops[loop_topology.index].coedges[coedge_position];
                        let key = Ids::pair(loop_topology.index, coedge_position);
                        let coedge_id = self.ids.coedge(key.clone());
                        let (edge_id, same) = match source.edge {
                            Some(edge) => {
                                let (written, same) = self.topology.written_edge(edge);
                                (self.ids.edge(written), same)
                            }
                            None => (
                                self.ids
                                    .edge(cadmpeg_ir::identity_key!("free").colon(key.clone())),
                                true,
                            ),
                        };
                        let along = (loop_topology.along[coedge_position] != reversed) == same;
                        let mut pcurves = Vec::new();
                        if let (PcurveTransfer::Mapped(map), Some((pcurve, _))) =
                            (carrier.transfer, geometry.pcurve)
                        {
                            let native = &self.exact.pcurves[pcurve];
                            match frames::pcurve(&native.geometry, &map) {
                                Ok(pcurve_geometry) => {
                                    let runs =
                                        loop_topology.directions[coedge_position] != reversed;
                                    let fit = match (&native.geometry, geometry.pcurve, source.edge)
                                    {
                                        (
                                            CurveGeometry::Polyline(points),
                                            Some((_, slot)),
                                            Some(edge),
                                        ) => self.chord_deviation(index, slot, points, edge),
                                        _ => None,
                                    };
                                    pcurves.push(self.write_pcurve(
                                        key.clone(),
                                        pcurve_geometry,
                                        native.offset,
                                        geometry.interval,
                                        runs,
                                        fit,
                                    )?);
                                    if let Some(value) = geometry.residual {
                                        residual = residual.max(value);
                                    }
                                }
                                Err(_) => self.tally.add(PvzLossCode::ExactPcurveUntransferred, 1),
                            }
                        }
                        self.ctx.charge_entities(1, "pvz exact coedge")?;
                        self.sink.geometry.coedges.push(Coedge {
                            pcurves,
                            ..Coedge::new(
                                coedge_id.clone(),
                                loop_id.clone(),
                                edge_id.clone(),
                                coedge_id.clone(),
                                if along {
                                    Sense::Forward
                                } else {
                                    Sense::Reversed
                                },
                            )
                        });
                        self.located(&coedge_id, source.offset, "0x11");
                        ring.push(coedge_id);
                    }
                    let boundary = LoopRing::new(ring, Vec::new()).map_err(|error| {
                        CodecError::malformed(format_args!("pvz exact loop: {error}"))
                    })?;
                    self.ctx.charge_entities(1, "pvz exact loop")?;
                    self.sink.geometry.loops.push(Loop {
                        id: loop_id.clone(),
                        face: face_id.clone(),
                        boundary: LoopBoundary::Ring(boundary),
                    });
                    let offset = self.exact.loops[loop_topology.index].offset;
                    self.located(&loop_id, offset, "0x01000010");
                    loop_ids.push(loop_id);
                }
                let classified = face_topology
                    .regions
                    .get(region_index)
                    .is_some_and(|region| region.classified);
                let loops = match loop_ids.split_first() {
                    Some((outer, inner)) if classified => {
                        FaceLoops::classified(outer.clone(), inner.to_vec())
                    }
                    _ => FaceLoops::unspecified(loop_ids),
                };
                let tolerance = if residual > ENDPOINT_TOLERANCE {
                    mismatched = mismatched.checked_add(1).ok_or_else(|| {
                        CodecError::malformed("PVZ mismatched face counter overflows")
                    })?;
                    cadmpeg_ir::scalar::PositiveLength::new(
                        residual * RESIDUAL_MARGIN * MILLIMETRES_PER_METRE,
                    )
                } else {
                    None
                };
                self.ctx.charge_entities(1, "pvz exact face")?;
                self.sink.geometry.faces.push(Face {
                    tolerance,
                    ..Face::new(
                        face_id.clone(),
                        self.ids.shell(0),
                        self.ids.surface(index),
                        sense,
                        loops,
                    )
                });
                self.located(&face_id, record.offset, "0x13");
                if !face_topology.side_derived {
                    self.sink
                        .annotations
                        .field_exactness(&face_id, "sense", Exactness::Inferred)
                        .map_err(annotation_error)?;
                }
                if tolerance.is_some() {
                    self.sink
                        .annotations
                        .field_exactness(&face_id, "tolerance", Exactness::Derived)
                        .map_err(annotation_error)?;
                }
            }
        }
        radial_rings::link(&mut self.sink.geometry.coedges[first_coedge..]);
        let total_open = open_loops
            .checked_add(self.topology.split_junctions)
            .ok_or_else(|| CodecError::malformed("PVZ open loop counter overflows"))?;
        self.tally.add(PvzLossCode::ExactLoopOpen, total_open);
        self.tally
            .add(PvzLossCode::ExactEndpointMismatch, mismatched);
        self.tally.add(PvzLossCode::ExactFaceSideGauge, gauged);
        self.tally.add(
            PvzLossCode::ExactFaceSideGauge,
            self.topology.side_conflicts,
        );
        self.tally.add(
            PvzLossCode::ExactTopologyWorkExhausted,
            self.topology.work_exhausted,
        );
        Ok(())
    }

    /// Largest distance, in millimetres and with [`RESIDUAL_MARGIN`], from
    /// the image of a polyline pcurve on face `face` to the curve that edge
    /// record `edge` is written on. The polyline points lie on the edge
    /// image and its segments are chords (§8.16), so the distance is taken
    /// at the chord midpoints, at most [`CHORD_SAMPLES`] of them.
    fn chord_deviation(
        &self,
        face: usize,
        slot: PcurveSlot,
        points: &[Vec2],
        edge: usize,
    ) -> Option<f64> {
        let record = self.exact.faces.get(face)?;
        let curve = &self
            .exact
            .edges
            .get(self.topology.written_edge(edge).0)?
            .geometry;
        let interval = curve_interval(curve)?;
        let segments = points.len().checked_sub(1)?;
        let step = sample_step(segments, CHORD_SAMPLES);
        let mut worst: f64 = 0.0;
        for index in (0..segments).step_by(step) {
            let next = index.checked_add(1)?;
            let [a, b] = [*points.get(index)?, *points.get(next)?];
            let image = domain_point(record, slot, [a[0].midpoint(b[0]), a[1].midpoint(b[1])])?;
            worst = worst.max(nearest_distance(curve, interval, image)?);
        }
        Some(worst * RESIDUAL_MARGIN * MILLIMETRES_PER_METRE)
    }

    fn write_pcurve(
        &mut self,
        key: IdentityKey,
        geometry: PcurveGeometry,
        offset: usize,
        interval: Option<Vec2>,
        runs: bool,
        fit: Option<f64>,
    ) -> Result<PcurveUse, CodecError> {
        let id = self.ids.pcurve(key);
        self.ctx.charge_entities(1, "pvz exact pcurve")?;
        let fit = fit.and_then(|fit| FitTolerance::try_new(fit).ok());
        self.sink.geometry.pcurves.push(Pcurve {
            id: id.clone(),
            geometry,
            metadata: PcurveMetadata::general(None, None, fit),
        });
        self.located(&id, offset, "0x15");
        if fit.is_some() {
            self.sink
                .annotations
                .field_exactness(&id, "metadata", Exactness::Derived)
                .map_err(annotation_error)?;
        }
        let parameter_range = interval.and_then(|[start, end]| {
            let ends = if runs { [start, end] } else { [end, start] };
            let ends = [FiniteReal::new(ends[0])?, FiniteReal::new(ends[1])?];
            DirectedParameterRange::from_finite_endpoints(ends).ok()
        });
        Ok(PcurveUse {
            parameter_range,
            ..PcurveUse::new(id)
        })
    }

    fn write_shells(&mut self, first: Arenas) -> Result<Vec<BodyId>, CodecError> {
        let geometry = &self.sink.geometry;
        let faces = &geometry.faces[first.faces..];
        let loops = &geometry.loops[first.loops..];
        let coedges = &geometry.coedges[first.coedges..];
        let shell_of_face = connected_faces(faces, loops, coedges, &[], Join::Edge);
        let face_shells: HashMap<&FaceId, usize, FastBuildHasher> = faces
            .iter()
            .map(|face| &face.id)
            .zip(shell_of_face.iter().copied())
            .collect();
        let loop_shells = loops_from_faces(&face_shells, loops);
        let singular: BTreeSet<EdgeId> = self
            .topology
            .singular_edges
            .iter()
            .map(|edge| self.ids.edge(*edge))
            .collect();
        let shell_count = match shell_of_face.iter().max() {
            Some(last) => last
                .checked_add(1)
                .ok_or_else(|| CodecError::malformed("PVZ shell count overflows"))?,
            None => 0,
        };
        let mut balances: Vec<cadmpeg_ir::topology::edge_balance::EdgeBalance<&EdgeId>> = (0
            ..shell_count)
            .map(|_| cadmpeg_ir::topology::edge_balance::EdgeBalance::default())
            .collect();
        for coedge in coedges {
            if singular.contains(&coedge.edge) {
                continue;
            }
            if let Some(&shell) = loop_shells.get(&coedge.owner_loop) {
                balances[shell].add(&coedge.edge, coedge.sense);
            }
        }
        let closed: Vec<Option<bool>> = balances
            .iter()
            .map(cadmpeg_ir::topology::edge_balance::EdgeBalance::closes)
            .collect();
        let solid = self.ids.body();
        let sheet = if closed.contains(&Some(true)) {
            self.ids.sheet_body()
        } else {
            self.ids.body()
        };
        let shell_of = |face: usize, region: usize| {
            face_shells
                .get(&self.ids.face(Ids::pair(face, region)))
                .copied()
        };
        let mut exteriors: BTreeMap<usize, usize> = BTreeMap::new();
        for (face, exterior) in &self.topology.voids {
            let Some(exterior) = shell_of(*exterior, 0) else {
                continue;
            };
            let regions = self.topology.faces[*face].regions.len().max(1);
            let shells = (0..regions).filter_map(|region| shell_of(*face, region));
            exteriors.extend(shells.map(|shell| (shell, exterior)));
        }
        self.tally
            .add(PvzLossCode::ExactShellVoidAssumed, exteriors.len());
        let mut void_shells: BTreeMap<RegionId, Vec<ShellId>> = BTreeMap::new();
        for (void, exterior) in &exteriors {
            void_shells
                .entry(self.ids.region(*exterior))
                .or_default()
                .push(self.ids.shell(*void));
        }
        let mut regions: [Vec<RegionId>; 2] = [Vec::new(), Vec::new()];
        for (shell, closed) in closed.into_iter().enumerate() {
            let closed = closed == Some(true);
            let body = if closed { &solid } else { &sheet };
            let shell_id = self.ids.shell(shell);
            let region_id = self.ids.region(*exteriors.get(&shell).unwrap_or(&shell));
            self.ctx.charge_entities(1, "pvz exact shell")?;
            self.sink
                .geometry
                .shells
                .push(Shell::new(shell_id.clone(), region_id.clone()));
            self.derived(&shell_id);
            if exteriors.contains_key(&shell) {
                continue;
            }
            self.ctx.charge_entities(1, "pvz exact region")?;
            let mut shells = vec![shell_id];
            shells.extend(void_shells.remove(&region_id).unwrap_or_default());
            self.sink
                .geometry
                .regions
                .push(Region::new(region_id.clone(), body.clone(), shells));
            self.derived(&region_id);
            regions[usize::from(!closed)].push(region_id);
        }
        for (face, shell) in self.sink.geometry.faces[first.faces..]
            .iter_mut()
            .zip(shell_of_face)
        {
            face.shell = self.ids.shell(shell);
        }
        let [solid_regions, sheet_regions] = regions;
        let mut bodies = Vec::new();
        for (id, kind, regions) in [
            (solid, BodyKind::Solid, solid_regions),
            (sheet, BodyKind::Sheet, sheet_regions),
        ] {
            if regions.is_empty() {
                continue;
            }
            self.ctx.charge_entities(1, "pvz exact body")?;
            self.sink.geometry.bodies.push(Body::new(id.clone(), kind));
            self.derived(&id);
            bodies.push(id);
        }
        Ok(bodies)
    }
}

#[cfg(test)]
mod tests;
