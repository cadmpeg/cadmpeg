// SPDX-License-Identifier: Apache-2.0
//! Shared face, loop, edge, surface, and curve emission over [`StepEmit`].
//!
//! Both the serial [`super::Builder`] and the parallel chunk workers execute
//! these functions so serial and parallel emission share one code path.

use std::collections::{BTreeSet, HashSet};
use std::sync::OnceLock;

use cadmpeg_core::decode::{DecodeContext, ResourceLimit};
use cadmpeg_core::parallelism::Schedule;
use cadmpeg_ir::codec::write::approximation;
use cadmpeg_ir::eval::end_order::{sense_from_inside, EndMisses};
use cadmpeg_ir::geometry::analytic::{unsigned::UnsignedChart, SphereSurface};
use cadmpeg_ir::geometry::helix::{HelixCurveConstruction, HelixSurfaceConstruction};
use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsSurface};
use cadmpeg_ir::geometry::pcurve::{Pcurve, PcurveGeometry};
use cadmpeg_ir::geometry::periods::LoopWalk;
use cadmpeg_ir::geometry::procedural_curves::{DirectedParameterRange, ProceduralCurveDefinition};
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::{
    CompositeCurveSegment, CompositeCurveTransition, Curve, CurveGeometry, ProceduralCurve,
    ProceduralSurface, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface,
};
use cadmpeg_ir::ids::{BodyId, EdgeId, LoopId, ShellId};
use cadmpeg_ir::index::{FastBuildHasher, ModelIndex};
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::topology::edge_balance::EdgeBalance;
use cadmpeg_ir::topology::{
    Body, ChildLists, Coedge, Edge, Face, Loop, LoopBoundary, LoopBoundaryRole, Point, Sense,
    Shell, Vertex,
};
use cadmpeg_ir::units::DirectionAboveEpsilon;
use cadmpeg_ir::CadIr;

use super::closed_surfaces;
use super::closed_surfaces::spindle::Spindle;
use super::edge_split;
use super::implicit_outer::OuterBound;
use super::natural_bound;
use super::pcurves;
use super::{
    is_neutral_extrusion, single_vertex, will_emit_procedural_curve, will_emit_procedural_surface,
    FastMap, FastSet, PcurveEnds, PcurveUse, SeamRing, WrittenAnalyticSurface, WrittenSurface,
};
use crate::geometry;
use crate::loss::StepLossCode;
use crate::options::StepSchema;
use crate::writer::{push_ref, push_refs, Emitter, Ref, StepEmit};

/// The least clearance gain that moves an elliptical cone net's section start.
const START_CLEARANCE_GAIN: f64 = 1.0e-12;
/// Fraction of a closed edge at which a point of a pcurve use is compared with
/// the edge curve to tell the direction of the use.
const CLOSED_EDGE_PROBE: f64 = 1.0 / 64.0;

/// The height within which a face's end states the apex of an elliptical cone.
const APEX_HEIGHT_ROUNDING: f64 = 1.0e-9;

/// Arena lookup map pairing each record reference with its dense arena index.
pub(super) struct ArenaMap<'a, T>(FastMap<&'a str, (usize, &'a T)>);

impl<'a, T> ArenaMap<'a, T> {
    pub(super) fn from_slice(items: &'a [T], id: impl Fn(&'a T) -> &'a str) -> Self {
        Self::from_slice_with_extras(items, &[], id)
    }

    pub(super) fn from_slice_with_overrides(
        items: &'a [T],
        overrides: &'a [T],
        id: impl Fn(&'a T) -> &'a str,
    ) -> Self {
        let mut map = Self::from_slice(items, &id);
        map.replace(overrides, id);
        map
    }

    /// Replaces the record of each id in `overrides` that the map holds.
    pub(super) fn replace(&mut self, overrides: &'a [T], id: impl Fn(&'a T) -> &'a str) {
        for item in overrides {
            if let Some(entry) = self.0.get_mut(id(item)) {
                entry.1 = item;
            }
        }
    }

    pub(super) fn from_slice_with_extras(
        items: &'a [T],
        extras: &'a [T],
        id: impl Fn(&'a T) -> &'a str,
    ) -> Self {
        let mut map = FastMap::with_capacity_and_hasher(
            items.len() + extras.len(),
            FastBuildHasher::default(),
        );
        for (index, item) in items.iter().enumerate() {
            map.insert(id(item), (index, item));
        }
        for (offset, item) in extras.iter().enumerate() {
            map.insert(id(item), (items.len() + offset, item));
        }
        Self(map)
    }

    pub(super) fn key_of(&self, key: &str) -> Option<&'a str> {
        self.0.get_key_value(key).map(|(&k, _)| k)
    }

    pub(super) fn get(&self, key: &str) -> Option<&&'a T> {
        self.0.get(key).map(|(_, item)| item)
    }

    pub(super) fn get_indexed(&self, key: &str) -> Option<(usize, &'a T)> {
        self.0.get(key).copied()
    }

    pub(super) fn index_of(&self, key: &str) -> Option<usize> {
        self.0.get(key).map(|&(index, _)| index)
    }

    pub(super) fn len(&self) -> usize {
        self.0.len()
    }

    pub(super) fn contains_key(&self, key: &str) -> bool {
        self.0.contains_key(key)
    }

    pub(super) fn values(&self) -> impl Iterator<Item = &'a T> + '_ {
        self.0.values().map(|&(_, item)| item)
    }
}

/// Immutable topology, geometry, and pre-pass tables shared across workers.
pub(crate) struct ModelTables<'a> {
    pub(super) ir: &'a CadIr,
    pub(super) schema: StepSchema,
    pub(super) recovered_edges: HashSet<EdgeId>,
    pub(super) points: ArenaMap<'a, Point>,
    pub(super) bodies: ArenaMap<'a, Body>,
    pub(super) shells: ArenaMap<'a, Shell>,
    pub(super) children: ChildLists<'a>,
    pub(super) faces: ArenaMap<'a, Face>,
    pub(super) loops: ArenaMap<'a, Loop>,
    pub(super) vertices: ArenaMap<'a, Vertex>,
    pub(super) edges: ArenaMap<'a, Edge>,
    pub(super) coedges: ArenaMap<'a, Coedge>,
    pub(super) surfaces: ArenaMap<'a, Surface>,
    pub(super) curves: ArenaMap<'a, Curve>,
    pub(super) pcurves: ArenaMap<'a, Pcurve>,
    pub(super) procedural_surfaces: FastMap<&'a str, &'a ProceduralSurface>,
    pub(super) procedural_curves: FastMap<&'a str, &'a ProceduralCurve>,
    pub(super) edge_coedges: FastMap<&'a str, Vec<PcurveUse<'a>>>,
    pub(super) coedge_faces: FastMap<&'a str, (&'a str, &'a str)>,
    pub(super) model_index: ModelIndex<'a>,
    pub(super) extra_model_index: Option<ModelIndex<'a>>,
    pub(super) coedge_edge_occurrences: FastMap<&'a str, usize>,
    pub(super) edge_occurrence_pcurves: FastMap<(&'a str, usize), Vec<PcurveUse<'a>>>,
    pub(super) split_edges: BTreeSet<&'a str>,
    pub(super) pcurve_period_shifts: FastMap<&'a str, [f64; 2]>,
    pub(super) implicit_outer_bounds: FastMap<&'a str, OuterBound>,
    pub(super) seam_rings: FastMap<&'a str, SeamRing<'a>>,
    /// The spheres written in the frame of the circle that bounds their face.
    pub(super) turned_spheres: FastMap<&'a str, SphereSurface>,
    pub(super) collapsed_curveless_coedges: BTreeSet<&'a str>,
    pub(super) zero_area_faces: BTreeSet<&'a str>,
    pub(super) omitted_prototype_bodies: FastSet<BodyId>,
    pub(super) precomputed_directed_ranges: FastMap<(&'a str, usize), Option<[f64; 2]>>,
    /// The faces on each surface in arena order, built at the first
    /// elliptical cone.
    pub(super) surface_faces: OnceLock<FastMap<&'a str, Vec<&'a Face>>>,
}

impl<'a> ModelTables<'a> {
    /// The chart of the record that states `surface`, and whether the surface
    /// declares its normal against the cross product of its partials. A surface
    /// over another one declares the normal of that one.
    pub(super) fn declared_side(&self, surface: &str) -> (Option<UnsignedChart>, bool) {
        let (mut surface, mut of_part) = (surface, false);
        for _ in 0..=self.procedural_surfaces.len() {
            let solved = self
                .surfaces
                .get(surface)
                .and_then(|surface| surface.geometry.solved())
                .map(SolvedSurfaceGeometry::unplaced);
            let source = self.procedural_surfaces.get(surface).copied();
            let definition = source.map(ProceduralSurface::definition);
            let over = match definition {
                Some(ProceduralSurfaceDefinition::Subset(subset)) => {
                    of_part = true;
                    Some(subset.support())
                }
                Some(
                    ProceduralSurfaceDefinition::CurveBounded { support, .. }
                    | ProceduralSurfaceDefinition::Replica {
                        source: support, ..
                    },
                ) => Some(support),
                Some(definition) => definition.uniform_offset().map(|(support, _)| support),
                None => None,
            };
            if let Some(support) = over {
                surface = support.as_str();
                continue;
            }
            let stated = definition.is_some_and(|definition| {
                will_emit_procedural_surface(
                    &self.model_index,
                    solved,
                    definition,
                    source,
                    &self.procedural_surfaces,
                ) && !matches!(
                    definition,
                    ProceduralSurfaceDefinition::DegenerateTorus { .. }
                )
            });
            let Some(solved) = solved.filter(|_| !stated) else {
                break;
            };
            let chart = solved.unsigned().1.filter(|_| !of_part);
            let reversed =
                matches!(solved, SolvedSurfaceGeometry::Nurbs(nurbs) if nurbs.normal_reversed());
            return (chart, reversed);
        }
        (None, false)
    }

    /// Whether the record of the surface of `face`, as a member of a
    /// `GEOMETRIC_SET`, has the normal of the face. The member states no sense.
    pub(super) fn set_member_has_normal_of(&self, face: &Face) -> bool {
        let (chart, reversed) = self.declared_side(face.surface.as_str());
        let mirrored = chart.is_some_and(UnsignedChart::reverses_normal);
        (face.sense == Sense::Forward) == (reversed == mirrored)
    }

    /// The heights and section start of the net that writes the elliptical
    /// cone `cone` exactly, over the faces that use it.
    ///
    /// The band covers the height of every vertex and of three interior
    /// points of each edge that evaluates, each end widened by a quarter of
    /// the band and by a thousandth of the section radius, and stopped
    /// halfway to the apex, or at the apex itself when the face reaches it,
    /// so that an edge that leaves its sampled points stays inside the net
    /// without crossing the apex its normal has no sense at. The section
    /// start is the one of 32 evenly spaced angles, none on an
    /// ellipse axis, that lies furthest from every vertex angle modulo a
    /// quarter turn. An evaluation that a resource limit refuses propagates
    /// the limit.
    pub(super) fn elliptical_cone_extent(
        &self,
        admission: cadmpeg_ir::eval::admission::EvaluationAdmission<'_, '_>,
        surface_id: &str,
        cone: &cadmpeg_ir::geometry::analytic::ConeSurface,
    ) -> Result<Option<geometry::ConeNetExtent>, ResourceLimit> {
        const CANDIDATES: u32 = 64;
        let origin = cone.origin().get();
        let axis = *cone.frame().axis().as_raw();
        let reference = *cone.frame().reference().as_raw();
        let transverse = axis.cross(reference);
        let ratio = cone.ratio().get();
        let slope = cone.half_angle().get().portable_tan();
        let mut low = f64::INFINITY;
        let mut high = f64::NEG_INFINITY;
        let mut section = Vec::new();
        let surface_faces = self.surface_faces.get_or_init(|| {
            let mut surface_faces = FastMap::<&'a str, Vec<&'a Face>>::default();
            for face in &self.ir.geometry.faces {
                surface_faces
                    .entry(face.surface.as_str())
                    .or_default()
                    .push(face);
            }
            surface_faces
        });
        for face in surface_faces.get(surface_id).into_iter().flatten() {
            let Some(loops) = face.loops.boundary() else {
                continue;
            };
            for loop_id in loops {
                let Some(lp) = self.loops.get(loop_id.as_str()).copied() else {
                    continue;
                };
                for coedge_id in lp.coedges() {
                    let Some(coedge) = self.coedges.get(coedge_id.as_str()).copied() else {
                        continue;
                    };
                    let Some(edge) = self.edges.get(coedge.edge.as_str()).copied() else {
                        continue;
                    };
                    for vertex in [edge.start(), edge.end()].into_iter().flatten() {
                        let Some(vertex) = self.vertices.get(vertex.as_str()).copied() else {
                            continue;
                        };
                        let Some(point) = self.points.get(vertex.point.as_str()).copied() else {
                            continue;
                        };
                        let local = point.position().get().vector_from(origin);
                        low = low.min(local.dot(axis));
                        high = high.max(local.dot(axis));
                        section.push(
                            (local.dot(transverse) / ratio).portable_atan2(local.dot(reference)),
                        );
                    }
                    let (Some(curve), Some(range)) = (edge.curve(), edge.param_range()) else {
                        continue;
                    };
                    let [t0, t1] = range.get();
                    for fraction in [0.25, 0.5, 0.75] {
                        let at = t0 + (t1 - t0) * fraction;
                        if let Some(point) = cadmpeg_ir::eval::finite_or_refusal(
                            cadmpeg_ir::eval::model_curve_point_by_id(
                                admission,
                                &self.model_index,
                                curve,
                                at,
                            ),
                        )? {
                            let height = point.get().vector_from(origin).dot(axis);
                            low = low.min(height);
                            high = high.max(height);
                        }
                    }
                }
            }
        }
        if !low.is_finite() || !high.is_finite() {
            return Ok(None);
        }
        let turn = std::f64::consts::PI / 2.0;
        let clearance = |candidate: f64| {
            section.iter().fold(turn / 2.0, |best, angle| {
                let offset = (angle - candidate).rem_euclid(turn);
                best.min(offset.min(turn - offset))
            })
        };
        let mut start = std::f64::consts::PI / 32.0;
        let mut widest = clearance(start);
        for step in (3..CANDIDATES).step_by(2) {
            let candidate = f64::from(step) * std::f64::consts::PI / 32.0;
            let found = clearance(candidate);
            if found > widest + START_CLEARANCE_GAIN {
                widest = found;
                start = candidate;
            }
        }
        let radius = cone.radius().get();
        let pad = 0.25 * (high - low) + 1.0e-3 * radius;
        let mut heights = [low - pad, high + pad];
        if slope != 0.0 {
            // The apex is where the section radius vanishes. A band end
            // stops halfway from its face to it; a face that reaches the
            // apex ends its band at the apex, and a face with vertices on
            // both sides of it crosses it, which the net refuses.
            let apex = -radius / slope;
            if apex > high + APEX_HEIGHT_ROUNDING {
                heights[1] = (high + pad).min(high + 0.5 * (apex - high));
            } else if apex < low - APEX_HEIGHT_ROUNDING {
                heights[0] = (low - pad).max(low - 0.5 * (low - apex));
            } else {
                if low >= apex - APEX_HEIGHT_ROUNDING {
                    heights[0] = heights[0].max(apex);
                }
                if high <= apex + APEX_HEIGHT_ROUNDING {
                    heights[1] = heights[1].min(apex);
                }
            }
        }
        if heights[0] >= heights[1] {
            return Ok(None);
        }
        Ok(Some(geometry::ConeNetExtent { heights, start }))
    }

    /// Faces with no implicit outer bound whose loops enclose no area.
    pub(super) fn find_zero_area_faces(&self) -> BTreeSet<&'a str> {
        self.ir
            .geometry
            .faces
            .iter()
            .filter(|face| {
                !self.implicit_outer_bounds.contains_key(face.id.as_str())
                    && encloses_no_area(self, face)
            })
            .map(|face| face.id.as_str())
            .collect()
    }

    /// Whether the writer omits `face` because it encloses no area.
    pub(super) fn is_zero_area_face(&self, face: &str) -> bool {
        self.zero_area_faces.contains(face)
    }

    /// Whether every stated face of `shell` is a zero-area face, so the
    /// shell has nothing to write and is left out with them.
    /// How many of `void_ids` the writer writes: a void shell of only
    /// zero-area faces is left out with them.
    pub(super) fn written_void_count(&self, void_ids: &[ShellId]) -> usize {
        void_ids
            .iter()
            .filter(|shell| !self.is_zero_area_shell(shell.as_str()))
            .count()
    }

    pub(super) fn is_zero_area_shell(&self, shell: &str) -> bool {
        let Some(shell) = self.shells.get(shell) else {
            return false;
        };
        let faces = self.children.stated_shell_faces(&shell.id);
        !faces.is_empty()
            && faces
                .iter()
                .all(|face| self.is_zero_area_face(face.id.as_str()))
    }

    pub(super) fn unsolved_helix(
        &self,
        curve_id: &str,
    ) -> Option<(&'a str, &'a HelixCurveConstruction)> {
        let curve = self.curves.get(curve_id).copied()?;
        if curve.geometry.solved().is_some() {
            return None;
        }
        let procedural = self.procedural_curves.get(curve_id)?;
        match procedural.definition() {
            ProceduralCurveDefinition::Helix(helix) => Some((procedural.id.as_str(), helix)),
            _ => None,
        }
    }

    pub(super) fn unsolved_helix_surface(
        &self,
        surface_id: &str,
    ) -> Option<(&'a str, &'a HelixSurfaceConstruction)> {
        let surface = self.surfaces.get(surface_id).copied()?;
        if surface.geometry.solved().is_some() {
            return None;
        }
        let procedural = self.procedural_surfaces.get(surface_id)?;
        match procedural.definition() {
            ProceduralSurfaceDefinition::Helix { construction } => {
                Some((procedural.id.as_str(), construction))
            }
            _ => None,
        }
    }

    pub(super) fn directed_use_range(
        &self,
        context: &DecodeContext<'_>,
        pcurve: &PcurveGeometry,
        range: Option<DirectedParameterRange>,
        surface: &str,
        edge: &Edge,
    ) -> Result<Option<[f64; 2]>, ResourceLimit> {
        use cadmpeg_ir::eval::admission::EvaluationAdmission;
        use cadmpeg_ir::eval::finite_or_refusal;
        let Some([first, second]) = range.map(DirectedParameterRange::endpoints) else {
            return Ok(None);
        };
        let position = |vertex: &cadmpeg_ir::ids::VertexId| {
            let vertex = self.vertices.get(vertex.as_str()).copied()?;
            Some(
                self.points
                    .get(vertex.point.as_str())
                    .copied()?
                    .position()
                    .get(),
            )
        };
        let (Some(surface), Some(start), Some(end)) = (
            self.surfaces.get(surface).copied(),
            edge.start().and_then(position),
            edge.end().and_then(position),
        ) else {
            return Ok(None);
        };
        let lift = |parameter: f64| {
            let Some(uv) = finite_or_refusal(cadmpeg_ir::eval::decode::pcurve_uv(
                EvaluationAdmission::Write(context),
                pcurve,
                parameter,
            ))?
            else {
                return Ok(None);
            };
            let uv = uv.get();
            finite_or_refusal(cadmpeg_ir::eval::model_surface_point(
                EvaluationAdmission::Write(context),
                &self.model_index,
                &surface.geometry,
                uv.u,
                uv.v,
            ))
            .map(|point| point.map(cadmpeg_ir::units::FinitePoint3::get))
        };
        let (Some(at_first), Some(at_second)) = (lift(first)?, lift(second)?) else {
            return Ok(None);
        };
        let along_edge = match EndMisses::new([at_first, at_second], [start, end]).nearer() {
            Some(sense) => Some(sense),
            None => {
                let inside = lift(first + (second - first) * CLOSED_EDGE_PROBE)?;
                match (inside, self.edge_probes(context, edge)?) {
                    (Some(inside), Some(probes)) => sense_from_inside(inside, probes),
                    _ => None,
                }
            }
        };
        Ok(match along_edge {
            Some(Sense::Forward) => Some([first, second]),
            Some(Sense::Reversed) => Some([second, first]),
            None => (first <= second).then_some([first, second]),
        })
    }

    /// The points of the edge curve [`CLOSED_EDGE_PROBE`] of the edge interval
    /// from its start and from its end.
    fn edge_probes(
        &self,
        context: &DecodeContext<'_>,
        edge: &Edge,
    ) -> Result<Option<[Point3; 2]>, ResourceLimit> {
        let (Some(curve), Some(range)) = (
            edge.curve()
                .and_then(|curve| self.curves.get(curve.as_str())),
            edge.param_range(),
        ) else {
            return Ok(None);
        };
        let [start, end] = range.get();
        let at = |parameter: f64| {
            cadmpeg_ir::eval::finite_or_refusal(cadmpeg_ir::eval::decode::curve_point(
                cadmpeg_ir::eval::admission::EvaluationAdmission::Write(context),
                &curve.geometry,
                parameter,
            ))
            .map(|point| point.map(cadmpeg_ir::units::FinitePoint3::get))
        };
        let step = (end - start) * CLOSED_EDGE_PROBE;
        Ok(at(start + step)?
            .zip(at(end - step)?)
            .map(<[Point3; 2]>::from))
    }

    pub(super) fn precompute_directed_ranges_with(
        &mut self,
        context: &DecodeContext<'_>,
        workers: usize,
        support_feet: &std::sync::Arc<cadmpeg_ir::eval::nurbs_projection::SupportFeet>,
    ) {
        struct DirectedRangeJob<'a> {
            coedge: &'a str,
            use_index: usize,
            pcurve: &'a PcurveGeometry,
            parameter_range: Option<DirectedParameterRange>,
            surface: &'a str,
            edge: &'a Edge,
        }
        if workers < 2 || context.resource_refusal().is_some() {
            return;
        }
        let regions = &self.ir.geometry.regions;
        let collect_region_edges =
            |region: &cadmpeg_ir::topology::Region| -> Vec<(usize, &'a Edge)> {
                if self.omitted_prototype_bodies.contains(&region.body) {
                    return Vec::new();
                }
                let complete = self.children.complete_shells(region);
                let stated: Vec<cadmpeg_ir::ids::ShellId>;
                let region_shells = match complete {
                    Some(shells) => shells,
                    None => {
                        stated = region.stated_shells().cloned().collect();
                        stated.as_slice()
                    }
                };
                let mut edges_out = Vec::new();
                for shell_id in region_shells {
                    let Some(shell) = self.shells.get(shell_id.as_str()).copied() else {
                        continue;
                    };
                    for face in self.children.stated_shell_faces(&shell.id) {
                        if face.loops.is_partial() {
                            continue;
                        }
                        let Some(face_loops) = face.loops.boundary() else {
                            continue;
                        };
                        for loop_id in face_loops {
                            let Some(lp) = self.loops.get(loop_id.as_str()).copied() else {
                                continue;
                            };
                            for coedge_id in lp.coedges() {
                                let Some(coedge) = self.coedges.get(coedge_id.as_str()).copied()
                                else {
                                    continue;
                                };
                                let Some((edge_idx, edge)) =
                                    self.edges.get_indexed(coedge.edge.as_str())
                                else {
                                    continue;
                                };
                                if edge.ends.is_some() && edge.curve().is_some() {
                                    edges_out.push((edge_idx, edge));
                                }
                            }
                        }
                    }
                }
                edges_out
            };
        let per_region = Schedule::at_once(workers)
            .when(regions.len() >= 16)
            .map_chunks(
                regions,
                regions.len().div_ceil(workers).max(4),
                collect_region_edges,
            );
        let mut seen_edges = vec![false; self.edges.len()];
        let mut seen_uses = FastSet::default();
        let mut jobs = Vec::new();
        for region_edges in per_region {
            for (edge_idx, edge) in region_edges {
                if let Some(slot) = seen_edges.get_mut(edge_idx) {
                    if *slot {
                        continue;
                    }
                    *slot = true;
                }
                let Some(associated) = self.edge_coedges.get(edge.id.as_str()) else {
                    continue;
                };
                for &use_ in associated {
                    if use_.use_.parameter_range.is_none()
                        || !self.procedural_surfaces.contains_key(use_.surface)
                        || self.unsolved_helix_surface(use_.surface).is_some()
                    {
                        continue;
                    }
                    let Some(pcurve) = self.pcurves.get(use_.use_.pcurve.as_str()).copied() else {
                        continue;
                    };
                    if seen_uses.insert((use_.coedge, use_.use_index)) {
                        jobs.push(DirectedRangeJob {
                            coedge: use_.coedge,
                            use_index: use_.use_index,
                            pcurve: &pcurve.geometry,
                            parameter_range: use_.use_.parameter_range,
                            surface: use_.surface,
                            edge,
                        });
                    }
                }
            }
        }
        if jobs.len() < 2 {
            return;
        }
        let forks = context.fork_each(workers, &jobs, |fork_ctx, job| {
            let value = support_feet
                .scope(|| {
                    cadmpeg_ir::eval::with_section_memo(|| {
                        self.directed_use_range(
                            fork_ctx,
                            job.pcurve,
                            job.parameter_range,
                            job.surface,
                            job.edge,
                        )
                    })
                })
                .ok()?;
            Some(value)
        });
        self.precomputed_directed_ranges
            .reserve(jobs.len().min(forks.len()));
        for (job, forked) in jobs.into_iter().zip(forks) {
            if !context.commit_fork(&forked) {
                break;
            }
            self.precomputed_directed_ranges
                .insert((job.coedge, job.use_index), forked.value);
        }
    }

    pub(super) fn loop_pcurve_period_shifts_parallel(
        &self,
        context: &DecodeContext<'_>,
        workers: usize,
        support_feet: &std::sync::Arc<cadmpeg_ir::eval::nurbs_projection::SupportFeet>,
    ) -> Result<FastMap<&'a str, [f64; 2]>, ResourceLimit> {
        let mut candidates = Vec::new();
        for face in &self.ir.geometry.faces {
            if !self
                .faces
                .get(face.id.as_str())
                .is_some_and(|&cur| std::ptr::eq(cur, face))
            {
                continue;
            }
            let Some(surface) = self
                .surfaces
                .get(face.surface.as_str())
                .copied()
                .and_then(|surface| surface.geometry.solved())
            else {
                continue;
            };
            let walk = LoopWalk::on(surface);
            if walk.periods() != [None, None] {
                candidates.push((face, walk));
            }
        }
        let shifts = map_sharing_feet(
            context,
            workers,
            support_feet,
            &candidates,
            |ctx, (face, walk)| {
                let mut local = Vec::new();
                for loop_id in face.loops.stated() {
                    let Some(lp) = self.loops.get(loop_id.as_str()).copied() else {
                        continue;
                    };
                    let Some(ends) = lp
                        .coedges()
                        .iter()
                        .map(|coedge_id| self.coedge_pcurve_ends(ctx, coedge_id.as_str()))
                        .collect::<Result<Option<Vec<_>>, _>>()?
                    else {
                        continue;
                    };
                    for (coedge_id, shift) in lp
                        .coedges()
                        .iter()
                        .zip(pcurves::loop_period_shifts(&ends, walk.clone()))
                    {
                        if shift != [0.0, 0.0] {
                            local.push((coedge_id.as_str(), shift));
                        }
                    }
                }
                Ok(local)
            },
        )?;
        Ok(shifts.into_iter().flatten().collect())
    }

    pub(super) fn coedge_pcurve_ends(
        &self,
        context: &DecodeContext<'_>,
        coedge: &str,
    ) -> Result<Option<PcurveEnds>, ResourceLimit> {
        let Some(coedge) = self.coedges.get(coedge).copied() else {
            return Ok(None);
        };
        let (Some(use_), Some(edge)) = (
            coedge.pcurves.first(),
            self.edges.get(coedge.edge.as_str()).copied(),
        ) else {
            return Ok(None);
        };
        let Some(pcurve) = self.pcurves.get(use_.pcurve.as_str()).copied() else {
            return Ok(None);
        };
        let Some(range) = edge.param_range() else {
            return Ok(None);
        };
        let lowered =
            pcurves::lower_conic_without_record(&pcurve.geometry, use_.parameter_range, edge);
        if !matches!(lowered.as_ref(), PcurveGeometry::Nurbs { .. }) {
            return Ok(None);
        }
        let Some((surface, _)) = self.coedge_faces.get(coedge.id.as_str()).copied() else {
            return Ok(None);
        };
        let directed = if let Some(&precomputed) = self
            .precomputed_directed_ranges
            .get(&(coedge.id.as_str(), 0))
        {
            precomputed
        } else {
            self.directed_use_range(
                context,
                &pcurve.geometry,
                use_.parameter_range,
                surface,
                edge,
            )?
        };
        let aligned = pcurves::align_spline_to_edge(&lowered, directed, edge);
        let at = |parameter: f64| {
            Ok::<_, ResourceLimit>(
                cadmpeg_ir::eval::finite_or_refusal(cadmpeg_ir::eval::decode::pcurve_uv(
                    cadmpeg_ir::eval::admission::EvaluationAdmission::Write(context),
                    aligned.as_ref(),
                    parameter,
                ))?
                .map(|point| {
                    let point = point.get();
                    [point.u, point.v]
                }),
            )
        };
        let [start, end] = range.get();
        let (Some(start), Some(end)) = (at(start)?, at(end)?) else {
            return Ok(None);
        };
        Ok(Some(match coedge.sense {
            Sense::Forward => (start, end),
            Sense::Reversed => (end, start),
        }))
    }

    fn has_single_vertex_edge(&self, lp: &Loop) -> bool {
        lp.coedges().iter().any(|coedge_id| {
            self.coedges
                .get(coedge_id.as_str())
                .copied()
                .and_then(|coedge| self.edges.get(coedge.edge.as_str()).copied())
                .is_some_and(|edge| single_vertex(edge).is_some())
        })
    }

    pub(super) fn point_loop(
        &self,
        lp: &Loop,
    ) -> Option<(&'a cadmpeg_ir::ids::VertexId, Vec<&'a str>)> {
        let mut vertex = None;
        let mut curves = Vec::new();
        for coedge_id in lp.coedges() {
            let coedge = self.coedges.get(coedge_id.as_str()).copied()?;
            if !coedge.pcurves.is_empty() || coedge.use_curve.is_some() {
                return None;
            }
            let edge = self.edges.get(coedge.edge.as_str()).copied()?;
            let curve = self.curves.get(edge.curve()?.as_str()).copied()?;
            let start = single_vertex(edge)?;
            if !is_point(curve) || vertex.is_some_and(|vertex| vertex != start) {
                return None;
            }
            vertex = Some(start);
            curves.push(curve.id.as_str());
        }
        Some((vertex?, curves))
    }

    pub(super) fn seam_rings_parallel(
        &self,
        context: &DecodeContext<'_>,
        workers: usize,
        support_feet: &std::sync::Arc<cadmpeg_ir::eval::nurbs_projection::SupportFeet>,
    ) -> Result<FastMap<&'a str, SeamRing<'a>>, ResourceLimit> {
        let mut candidates = Vec::new();
        for lp in &self.ir.geometry.loops {
            if !self
                .loops
                .get(lp.id.as_str())
                .is_some_and(|&cur| std::ptr::eq(cur, lp))
            {
                continue;
            }
            if matches!(lp.boundary, LoopBoundary::Ring(_))
                && self.has_single_vertex_edge(lp)
                && self.point_loop(lp).is_none()
            {
                candidates.push((lp.id.as_str(), lp));
            }
        }
        let rings = map_sharing_feet(
            context,
            workers,
            support_feet,
            &candidates,
            |ctx, &(_, lp)| self.seam_loop(ctx, lp),
        )?;
        Ok(candidates
            .iter()
            .zip(rings)
            .filter_map(|(&(loop_id, _), ring)| Some((loop_id, ring?)))
            .collect())
    }

    pub(super) fn collapsed_curveless_coedges_parallel(
        &self,
        context: &DecodeContext<'_>,
        workers: usize,
        support_feet: &std::sync::Arc<cadmpeg_ir::eval::nurbs_projection::SupportFeet>,
    ) -> Result<BTreeSet<&'a str>, ResourceLimit> {
        let mut candidates = Vec::new();
        let mut seen_coedges = vec![false; self.coedges.len()];
        for coedge in &self.ir.geometry.coedges {
            let Some((cidx, cur)) = self.coedges.get_indexed(coedge.id.as_str()) else {
                continue;
            };
            if seen_coedges.get(cidx).copied().unwrap_or(false) {
                continue;
            }
            if let Some(slot) = seen_coedges.get_mut(cidx) {
                *slot = true;
            }
            let Some(edge) = self.edges.get(cur.edge.as_str()).copied() else {
                continue;
            };
            if edge.curve().is_none() && single_vertex(edge).is_some() {
                candidates.push((cur.id.as_str(), cur, edge));
            }
        }
        let collapse = map_sharing_feet(
            context,
            workers,
            support_feet,
            &candidates,
            |ctx, &(_, coedge, edge)| self.pcurves_collapse_to(ctx, coedge, edge),
        )?;
        Ok(candidates
            .iter()
            .zip(collapse)
            .filter_map(|(&(coedge_id, _, _), collapses)| collapses.then_some(coedge_id))
            .collect())
    }

    fn seam_loop(
        &self,
        context: &DecodeContext<'_>,
        lp: &Loop,
    ) -> Result<Option<SeamRing<'a>>, ResourceLimit> {
        if lp.coedges().len() < 3 || !self.has_single_vertex_edge(lp) {
            return Ok(None);
        }
        let mut poles: Vec<&'a cadmpeg_ir::ids::VertexId> = Vec::new();
        let mut uses: FastMap<&str, [usize; 2]> = FastMap::default();
        let mut curves = Vec::new();
        for coedge_id in lp.coedges() {
            let Some(coedge) = self.coedges.get(coedge_id.as_str()).copied() else {
                return Ok(None);
            };
            let Some(edge) = self.edges.get(coedge.edge.as_str()).copied() else {
                return Ok(None);
            };
            let curve = edge
                .curve()
                .and_then(|curve_id| self.curves.get(curve_id.as_str()).copied());
            let degenerate = curve.is_some_and(is_point);
            let pole = single_vertex(edge);
            let collapsed = pole.is_some()
                && (degenerate
                    || (edge.curve().is_none()
                        && self.pcurves_collapse_to(context, coedge, edge)?));
            if let (true, Some(pole)) = (collapsed, pole) {
                if !poles.contains(&pole) {
                    poles.push(pole);
                }
            } else {
                let count = uses.entry(edge.id.as_str()).or_default();
                count[usize::from(matches!(coedge.sense, Sense::Reversed))] += 1;
            }
            curves.extend(curve.map(|curve| curve.id.as_str()));
        }
        if uses.is_empty() || uses.values().any(|count| *count != [1, 1]) {
            return Ok(None);
        }
        let Some((pole, others)) = poles.split_first() else {
            return Ok(None);
        };
        let other_points = others
            .iter()
            .filter_map(|vertex| self.vertices.get(vertex.as_str()).copied())
            .map(|vertex| vertex.point.as_str())
            .collect();
        Ok(Some(SeamRing {
            pole,
            curves,
            other_points,
        }))
    }

    fn pcurves_collapse_to(
        &self,
        context: &DecodeContext<'_>,
        coedge: &Coedge,
        edge: &Edge,
    ) -> Result<bool, ResourceLimit> {
        use cadmpeg_ir::eval::admission::EvaluationAdmission;
        use cadmpeg_ir::eval::finite_or_refusal;
        let Some(surface) = self
            .coedge_faces
            .get(coedge.id.as_str())
            .and_then(|(surface, _)| self.surfaces.get(surface).copied())
        else {
            return Ok(false);
        };
        let Some(vertex) = edge
            .start()
            .and_then(|start| self.vertices.get(start.as_str()).copied())
            .and_then(|vertex| self.points.get(vertex.point.as_str()).copied())
            .map(|point| point.position().get())
        else {
            return Ok(false);
        };
        let tolerance = edge
            .tolerance
            .map_or(0.0, cadmpeg_ir::scalar::PositiveLength::get)
            .max(self.ir.tolerances.linear.get());
        if coedge.pcurves.is_empty() {
            return Ok(false);
        }
        for use_ in &coedge.pcurves {
            let Some(pcurve) = self.pcurves.get(use_.pcurve.as_str()).copied() else {
                return Ok(false);
            };
            let Some([first, second]) = use_
                .parameter_range
                .map(DirectedParameterRange::endpoints)
                .or_else(|| {
                    pcurve
                        .parameter_range()
                        .map(cadmpeg_ir::units::FiniteVector::get)
                })
            else {
                return Ok(false);
            };
            let Some(uv) = finite_or_refusal(cadmpeg_ir::eval::decode::pcurve_uv(
                EvaluationAdmission::Write(context),
                &pcurve.geometry,
                0.5 * (first + second),
            ))?
            else {
                return Ok(false);
            };
            let uv = uv.get();
            let Some(point) = finite_or_refusal(cadmpeg_ir::eval::model_surface_point(
                EvaluationAdmission::Write(context),
                &self.model_index,
                &surface.geometry,
                uv.u,
                uv.v,
            ))?
            else {
                return Ok(false);
            };
            if point.get().distance(vertex) > tolerance {
                return Ok(false);
            }
        }
        Ok(true)
    }

    pub(super) fn shell_is_closed(&self, shell: &Shell) -> bool {
        let mut uses = EdgeBalance::default();
        let Some(shell_faces) = self.children.complete_shell_faces(&shell.id) else {
            return false;
        };
        for face in shell_faces {
            let Some(face_loops) = face.loops.boundary() else {
                return false;
            };
            for loop_id in face_loops {
                let Some(lp) = self.loops.get(loop_id.as_str()).copied() else {
                    return false;
                };
                for coedge_id in lp.coedges() {
                    let Some(coedge) = self.coedges.get(coedge_id.as_str()).copied() else {
                        return false;
                    };
                    let Some(edge) = self.edges.get(coedge.edge.as_str()).copied() else {
                        return false;
                    };
                    let degenerate = single_vertex(edge).is_some()
                        && (self
                            .collapsed_curveless_coedges
                            .contains(coedge_id.as_str())
                            || edge
                                .curve()
                                .and_then(|id| self.curves.get(id.as_str()).copied())
                                .is_some_and(is_point));
                    if !degenerate {
                        uses.add(&edge.id, coedge.sense);
                    }
                }
            }
        }
        uses.closes().unwrap_or_else(|| {
            shell_faces.len() == 1
                && self
                    .implicit_outer_bounds
                    .get(shell_faces[0].id.as_str())
                    .is_some_and(|bound| matches!(bound, OuterBound::Closed(_)))
        })
    }
}

/// Mutable target state abstracted over global serial emission and thread-local
/// parallel emission.
pub(super) trait EmitStore<'a> {
    type Emitter: StepEmit;

    fn emitter(&mut self) -> &mut Self::Emitter;
    fn tables(&self) -> &ModelTables<'a>;
    fn context(&self) -> &DecodeContext<'_>;

    fn get_surface(&mut self, id: &'a str) -> Option<WrittenSurface>;
    fn insert_surface(&mut self, id: &'a str, written: WrittenSurface);
    fn surface_chart(&self, surface_id: &str) -> Option<UnsignedChart>;
    fn surface_normal_reversed(&self, surface_id: &str) -> bool;
    fn surface_is_fitted_helix(&self, surface_id: &str) -> bool;
    fn surface_is_elliptical_cone_net(&self, surface_id: &str) -> bool;

    fn get_curve(&mut self, id: &'a str) -> Option<Ref>;
    fn insert_curve(&mut self, id: &'a str, r: Ref);
    fn note_consumed_curve(&mut self, id: &'a str);

    fn get_edge(&mut self, id: &'a str) -> Option<Vec<Ref>>;
    fn insert_edge(&mut self, id: &'a str, refs: Vec<Ref>);

    fn get_edge_occ(&mut self, id: &'a str, occ: usize) -> Option<Vec<Ref>>;
    fn insert_edge_occ(&mut self, id: &'a str, occ: usize, refs: Vec<Ref>);

    fn get_edge_midpoint(&mut self, id: &'a str) -> Option<Ref>;
    fn insert_edge_midpoint(&mut self, id: &'a str, r: Ref);

    fn get_vertex(&mut self, id: &'a str) -> Option<Ref>;
    fn insert_vertex(&mut self, id: &'a str, r: Ref);
    fn insert_point(&mut self, id: &'a str, r: Ref);
    fn insert_face(&mut self, id: &'a str, r: Ref);

    fn depth(&self) -> usize;
    fn set_depth(&mut self, depth: usize);
    fn insert_active_surface(&mut self, id: &'a str) -> bool;
    fn remove_active_surface(&mut self, id: &str);
    fn insert_active_curve(&mut self, id: &'a str) -> bool;
    fn remove_active_curve(&mut self, id: &str);

    fn resolve_unsolved_helix_surface(
        &mut self,
        id: &'a str,
        helix: &'a HelixSurfaceConstruction,
    ) -> Option<NurbsSurface>;
    fn resolve_approx_surface(
        &mut self,
        surface_id: &'a str,
    ) -> Option<(&'a str, SolvedSurfaceGeometry)>;
    fn resolve_unsolved_helix_curve(
        &mut self,
        id: &'a str,
        helix: &'a HelixCurveConstruction,
    ) -> Option<NurbsCurve>;
    fn resolve_curve_fallback(
        &mut self,
        curve_id: &'a str,
        geometry: &'a CurveGeometry,
    ) -> Option<(SolvedCurveGeometry, Option<&'a str>)>;

    fn push_analytic_surface(&mut self, surface: WrittenAnalyticSurface<'a>);
    fn record_written_procedural_surface(&mut self, id: &'a str);
    fn record_written_procedural_curve(&mut self, id: &'a str);
    fn record_fitted_helix_surface(&mut self, id: &'a str);
    fn record_fitted_helix_curve(&mut self, id: &'a str);
    fn record_sampled_surface(&mut self, id: &'a str);
    fn record_sampled_curve(&mut self, id: &'a str);
    fn record_non_finite_carrier(&mut self, id: &'a str);
    fn record_non_finite_construction(&mut self, id: &'a str);
    fn record_curveless_edge(&mut self, id: &'a str);
    fn record_point_loop_curve(&mut self, id: &'a str);
    fn record_point_loop_point(&mut self, id: &'a str);
    fn record_unknown_surface_face(&mut self, id: &'a str);
    fn record_unsplit_open_edge(&mut self, id: &'a str);
    fn record_fitted_surface_pcurve(&mut self, id: &'a str);
    fn record_elliptical_cone_net_surface(&mut self, id: &'a str);
    fn record_elliptical_cone_net_pcurve(&mut self, id: &'a str);
    fn record_unwritten_pcurve_carrier(&mut self, id: &'a str);
    fn record_edge_split_error(&mut self, error: cadmpeg_core::CodecError);
    fn record_surface_error(&mut self, error: cadmpeg_core::CodecError);
    fn topology_relation_loss(&mut self, identity: String, code: StepLossCode, message: String);
    fn region_relation_loss(
        &mut self,
        region: &str,
        identity: String,
        code: StepLossCode,
        message: String,
    );
    fn topology_relation_loss_count(&self) -> usize;
    /// Whether this store cannot finish and the serial writer must redo the work.
    fn needs_serial(&self) -> bool {
        false
    }
    fn loss(&mut self, code: StepLossCode, message: String);
}

struct LoopSegment<'b> {
    coedge_id: &'b str,
    start_vertex: &'b str,
    end_vertex: &'b str,
}

/// The results of `run` for `items` in item order, on up to `workers` threads
/// that share the support projections of `support_feet`.
pub(super) fn map_sharing_feet<I: Sync, R: Send>(
    context: &DecodeContext<'_>,
    workers: usize,
    support_feet: &std::sync::Arc<cadmpeg_ir::eval::nurbs_projection::SupportFeet>,
    items: &[I],
    run: impl Fn(&DecodeContext<'_>, &I) -> Result<R, ResourceLimit> + Sync,
) -> Result<Vec<R>, ResourceLimit> {
    context.try_map_ordered_with(Schedule::at_once(workers), items, |context, item| {
        support_feet.scope(|| cadmpeg_ir::eval::with_section_memo(|| run(context, item)))
    })
}

/// The shell records of a region, each with whether it is a `CLOSED_SHELL`.
#[derive(Default)]
pub(super) struct WrittenShells {
    pub(super) outer: Option<(Ref, bool)>,
    pub(super) voids: Vec<(Ref, bool)>,
}

/// Emit the outer shell and the voids of a region. The result is incomplete
/// when the store needs the serial writer.
pub(super) fn emit_region_shells<'a, S: EmitStore<'a>>(
    s: &mut S,
    region: &str,
    (outer_id, void_ids): (&ShellId, &[ShellId]),
    closed: bool,
) -> WrittenShells {
    let mut written = WrittenShells {
        outer: emit_shell_with(s, outer_id.as_str(), closed, false),
        voids: Vec::with_capacity(void_ids.len()),
    };
    if s.needs_serial() {
        return written;
    }
    if written.outer.is_none() && !s.tables().is_zero_area_shell(outer_id.as_str()) {
        s.region_relation_loss(
            region,
            format!("region:{region}:outer-shell:{outer_id}"),
            StepLossCode::RegionNoWritableOuterShell,
            format!("region {region} has no writable outer shell"),
        );
    }
    // A solid void is the base shell of an `ORIENTED_CLOSED_SHELL` with
    // orientation false, so its base faces carry the reverse of the CADIR face
    // use.
    let void_reversed = closed;
    for void_id in void_ids {
        let void = emit_shell_with(s, void_id.as_str(), closed, void_reversed);
        if s.needs_serial() {
            return written;
        }
        if void.is_none() && !s.tables().is_zero_area_shell(void_id.as_str()) {
            s.region_relation_loss(
                region,
                format!("region:{region}:void-shell:{void_id}"),
                StepLossCode::RegionOmittedVoidShell,
                format!(
                    "region {region} omitted void shell {void_id} because it has no writable faces"
                ),
            );
        }
        written.voids.extend(void);
    }
    written
}

/// Whether `curve` is one point.
fn is_point(curve: &Curve) -> bool {
    curve
        .geometry
        .solved()
        .is_some_and(|solved| solved.single_point().is_some())
}

/// Emit one shell over its face uses. Returns the record and whether it is a
/// `CLOSED_SHELL`.
fn emit_shell_with<'a, S: EmitStore<'a>>(
    s: &mut S,
    shell_id: &str,
    closed: bool,
    reversed: bool,
) -> Option<(Ref, bool)> {
    let shell = s.tables().shells.get(shell_id).copied()?;
    let face_ids: Vec<&'a str> = s
        .tables()
        .children
        .stated_shell_faces(&shell.id)
        .iter()
        .map(|f| f.id.as_str())
        .filter(|face| !s.tables().is_zero_area_face(face))
        .collect();
    let mut face_refs = Vec::with_capacity(face_ids.len());
    let prior_losses = s.topology_relation_loss_count();
    for &fid in &face_ids {
        let emitted = emit_face_with(s, fid, reversed);
        if s.needs_serial() {
            return None;
        }
        if let Some(r) = emitted {
            face_refs.push(r);
        } else if !s
            .tables()
            .faces
            .get(fid)
            .is_some_and(|face| face.loops.is_partial())
        {
            let code = match s.tables().faces.get(fid).map(|face| &face.loops) {
                Some(cadmpeg_ir::topology::FaceLoops::Classified { .. }) => {
                    StepLossCode::ShellOmittedOuterFace
                }
                _ => StepLossCode::ShellOmittedUnclassifiedFace,
            };
            s.topology_relation_loss(
                format!("shell:{shell_id}:face:{fid}"),
                code,
                format!(
                    "shell {shell_id} omitted face {fid} because the face has no writable topology"
                ),
            );
        }
    }
    if face_refs.is_empty() {
        return None;
    }
    let closed = closed
        && face_refs.len() == face_ids.len()
        && s.topology_relation_loss_count() == prior_losses
        && s.tables().shell_is_closed(shell);
    Some((
        s.emitter()
            .emit_entity(if closed { "CLOSED_SHELL" } else { "OPEN_SHELL" }, |out| {
                out.push_str("'',");
                push_refs(out, &face_refs);
            }),
        closed,
    ))
}

/// Emit one face use, or its reverse when `reversed` is set.
pub(super) fn emit_face_with<'a, S: EmitStore<'a>>(
    s: &mut S,
    face_id: &'a str,
    reversed: bool,
) -> Option<Ref> {
    let face = s.tables().faces.get(face_id).copied()?;
    if face.loops.is_partial() {
        return None;
    }
    let surface_id = face.surface.as_str();
    let same_sense = matches!(face.sense, Sense::Forward) != reversed;
    let bound_flag = if reversed { ".F." } else { ".T." };

    let outer_bound = s.tables().implicit_outer_bounds.get(face_id).cloned();
    if let Some(OuterBound::Unwritable(reason)) = &outer_bound {
        let reason = *reason;
        s.topology_relation_loss(
            format!("face:{face_id}:implicit-outer"),
            StepLossCode::FaceImplicitOuterBoundUnwritable,
            format!(
                "face {face_id} was omitted because STEP has no bound for its implicit outer boundary: {reason}"
            ),
        );
        return None;
    }

    if s.tables().is_zero_area_face(face_id) {
        return None;
    }

    let spindle_bound = match &outer_bound {
        Some(OuterBound::Closed(bound)) => match bound.as_ref() {
            closed_surfaces::ClosedBound::Spindle(spindle) => Some(spindle.clone()),
            _ => None,
        },
        _ => None,
    };
    let surface = if let Some(spindle) = &spindle_bound {
        emit_spindle_surface_with(s, surface_id, spindle)
    } else {
        emit_surface_with(s, surface_id)
    };
    let Some(surf_ref) = surface else {
        s.record_unknown_surface_face(face_id);
        return None;
    };

    let mut bound_refs = match &outer_bound {
        Some(OuterBound::Closed(bound)) => match bound.as_ref() {
            closed_surfaces::ClosedBound::Spindle(spindle) => {
                let start_id = s
                    .tables()
                    .vertices
                    .get(spindle.vertices()[0].as_str())
                    .copied()?
                    .id
                    .as_str();
                let end_id = s
                    .tables()
                    .vertices
                    .get(spindle.vertices()[1].as_str())
                    .copied()?
                    .id
                    .as_str();
                let start = emit_vertex_with(s, start_id)?;
                let end = emit_vertex_with(s, end_id)?;
                closed_surfaces::spindle::emit_spindle_bound_with(
                    s.emitter(),
                    start,
                    end,
                    spindle,
                    surf_ref,
                    bound_flag,
                )?
            }
            other => closed_surfaces::emit_closed_bound(s.emitter(), other, surf_ref, bound_flag)?,
        },
        _ => Vec::new(),
    };
    if let Some(OuterBound::Rectangle(rectangle)) = s.tables().implicit_outer_bounds.get(face_id) {
        let rectangle = rectangle.clone();
        let Some(bound) =
            natural_bound::emit_natural_bound(s.emitter(), &rectangle, surf_ref, bound_flag)
        else {
            s.topology_relation_loss(
                format!("face:{face_id}:implicit-outer"),
                StepLossCode::FaceImplicitOuterBoundUnwritable,
                format!(
                    "face {face_id} was omitted because STEP has no bound for its implicit outer boundary: a side of the parameter rectangle is not writable"
                ),
            );
            return None;
        };
        bound_refs.push(bound);
    }

    let face_loops = face.loops.boundary()?;
    let loop_ids: Vec<&'a LoopId> = face_loops.iter().collect();
    let seam_ring: Vec<bool> = loop_ids
        .iter()
        .map(|loop_id| s.tables().seam_rings.contains_key(loop_id.as_str()))
        .collect();
    let mut face_bounds = vec![None; loop_ids.len()];
    let mut incomplete = false;
    for index in (0..loop_ids.len())
        .filter(|index| !seam_ring[*index])
        .chain((0..loop_ids.len()).filter(|index| seam_ring[*index]))
    {
        let loop_id = loop_ids[index];
        let lid = loop_id.as_str();
        let beside_a_bound = !bound_refs.is_empty() || face_bounds.iter().any(Option::is_some);
        if let Some(loop_ref) = emit_loop_with(s, lid, beside_a_bound) {
            let kind = if face.loop_role(loop_id) == LoopBoundaryRole::Outer {
                "FACE_OUTER_BOUND"
            } else {
                "FACE_BOUND"
            };
            face_bounds[index] = Some(s.emitter().face_bound(kind, loop_ref, bound_flag));
        } else {
            incomplete = true;
            let code = match face.loop_role(loop_id) {
                LoopBoundaryRole::Outer => StepLossCode::FaceOmittedOuterLoop,
                LoopBoundaryRole::Inner => StepLossCode::FaceOmittedInnerLoop,
                LoopBoundaryRole::Unspecified => StepLossCode::FaceOmittedUnclassifiedLoop,
            };
            s.topology_relation_loss(
                format!("face:{face_id}:loop:{lid}"),
                code,
                format!(
                    "face {face_id} omitted loop {lid} because the loop has no writable topology"
                ),
            );
        }
    }
    bound_refs.extend(face_bounds.into_iter().flatten());
    if bound_refs.is_empty() {
        s.topology_relation_loss(
            format!("face:{face_id}:bound-list"),
            StepLossCode::FaceNoWritableBounds,
            format!("face {face_id} has no writable bounds"),
        );
        return None;
    }
    if incomplete {
        s.topology_relation_loss(
            format!("face:{face_id}:incomplete-bounds"),
            StepLossCode::FaceIncompleteBounds,
            format!("face {face_id} was omitted because a boundary could not be written"),
        );
        return None;
    }
    let flag = if same_sense == s.surface_normal_reversed(surface_id) {
        ".F."
    } else {
        ".T."
    };
    let encoded_name = face
        .name
        .as_deref()
        .map(cadmpeg_ir::part21::strings::encode);
    let advanced_face = s.emitter().emit_entity("ADVANCED_FACE", |out| {
        out.push('\'');
        if let Some(encoded) = &encoded_name {
            out.push_str(encoded);
        }
        out.push_str("',");
        push_refs(out, &bound_refs);
        out.push(',');
        push_ref(out, surf_ref);
        out.push(',');
        out.push_str(flag);
    });
    s.insert_face(face_id, advanced_face);
    Some(advanced_face)
}

/// Whether every loop of `face` is one edge used forward and reversed whose
/// two coedges carry equal parameter-space curves.
fn encloses_no_area(tables: &ModelTables<'_>, face: &Face) -> bool {
    let Some(loops) = face.loops.boundary() else {
        return false;
    };
    let mut any = false;
    for loop_id in loops.iter() {
        let Some(loop_) = tables.loops.get(loop_id.as_str()) else {
            return false;
        };
        let [first, second] = loop_.coedges() else {
            return false;
        };
        let (Some(first), Some(second)) = (
            tables.coedges.get(first.as_str()),
            tables.coedges.get(second.as_str()),
        ) else {
            return false;
        };
        if first.edge != second.edge || first.sense == second.sense {
            return false;
        }
        let ([first_use], [second_use]) = (first.pcurves.as_slice(), second.pcurves.as_slice())
        else {
            return false;
        };
        // Each use states the interval in its own direction.
        if first_use.parameter_range
            != second_use
                .parameter_range
                .map(DirectedParameterRange::reversed)
        {
            return false;
        }
        let (Some(first_curve), Some(second_curve)) = (
            tables.pcurves.get(first_use.pcurve.as_str()),
            tables.pcurves.get(second_use.pcurve.as_str()),
        ) else {
            return false;
        };
        if first_curve.geometry != second_curve.geometry {
            return false;
        }
        any = true;
    }
    any
}

fn emit_loop_with<'a, S: EmitStore<'a>>(
    s: &mut S,
    loop_id: &'a str,
    beside_a_bound: bool,
) -> Option<Ref> {
    let Some(lp) = s.tables().loops.get(loop_id).copied() else {
        s.topology_relation_loss(
            format!("loop:{loop_id}:record"),
            StepLossCode::LoopRecordMissing,
            format!("loop {loop_id} was omitted because its record is missing"),
        );
        return None;
    };
    let singular = match &lp.boundary {
        LoopBoundary::Vertex { vertex, .. } => Some((vertex, Vec::new(), Vec::new())),
        LoopBoundary::Ring(_) => s
            .tables()
            .point_loop(lp)
            .map(|(vertex, curves)| (vertex, curves, Vec::new()))
            .or_else(|| {
                beside_a_bound
                    .then(|| s.tables().seam_rings.get(loop_id).cloned())
                    .flatten()
                    .map(|ring| (ring.pole, ring.curves, ring.other_points))
            }),
    };
    if let Some((vertex, point_curves, other_poles)) = singular {
        let vertex_id = vertex.as_str();
        let Some(vertex_ref) = emit_vertex_with(s, vertex_id) else {
            s.topology_relation_loss(
                format!("loop:{loop_id}:vertex:{vertex_id}"),
                StepLossCode::LoopVertexMissing,
                format!("loop {loop_id} was omitted because vertex {vertex_id} is missing"),
            );
            return None;
        };
        for c in point_curves {
            s.record_point_loop_curve(c);
        }
        for p in other_poles {
            s.record_point_loop_point(p);
        }
        return Some(s.emitter().emit_entity("VERTEX_LOOP", |out| {
            out.push_str("'',");
            push_ref(out, vertex_ref);
        }));
    }
    let coedge_ids = ordered_loop_coedges_with(s, loop_id, lp)?;
    let mut oe_refs = Vec::with_capacity(coedge_ids.len());
    for cid in coedge_ids {
        let Some(coedge) = s.tables().coedges.get(cid).copied() else {
            s.topology_relation_loss(
                format!("loop:{loop_id}:coedge:{cid}"),
                StepLossCode::LoopCoedgeRecordMissing,
                format!("loop {loop_id} omitted coedge {cid} because its record is missing"),
            );
            return None;
        };
        let orientation = matches!(coedge.sense, Sense::Forward);
        let Some(mut edge_refs) = emit_coedge_edge_with(s, coedge) else {
            s.topology_relation_loss(
                format!("loop:{loop_id}:edge:{}", coedge.edge),
                StepLossCode::LoopEdgeNotWritable,
                format!(
                    "loop {loop_id} omitted edge {} because the edge is not writable",
                    coedge.edge
                ),
            );
            return None;
        };
        let flag = if orientation { ".T." } else { ".F." };
        if !orientation {
            edge_refs.reverse();
        }
        for edge_ref in edge_refs {
            let oe = s.emitter().emit_entity("ORIENTED_EDGE", |out| {
                out.push_str("'',*,*,");
                push_ref(out, edge_ref);
                out.push(',');
                out.push_str(flag);
            });
            oe_refs.push(oe);
        }
    }
    if oe_refs.is_empty() {
        s.topology_relation_loss(
            format!("loop:{loop_id}:edge-list"),
            StepLossCode::LoopNoWritableEdges,
            format!("loop {loop_id} has no writable edges"),
        );
        return None;
    }
    Some(s.emitter().edge_loop(&oe_refs))
}

fn ordered_loop_coedges_with<'a, S: EmitStore<'a>>(
    s: &mut S,
    loop_id: &str,
    lp: &'a Loop,
) -> Option<Vec<&'a str>> {
    let mut segments = Vec::with_capacity(lp.coedges().len());
    let mut seen = BTreeSet::new();
    let has_extent = lp.coedges().iter().any(|coedge_id| {
        let tables = s.tables();
        tables
            .coedges
            .get(coedge_id.as_str())
            .copied()
            .and_then(|coedge| tables.edges.get(coedge.edge.as_str()).copied())
            .is_some_and(|edge| {
                single_vertex(edge).is_none()
                    || edge
                        .curve()
                        .and_then(|curve_id| tables.curves.get(curve_id.as_str()).copied())
                        .is_some_and(|curve| !is_point(curve))
            })
    });

    for coedge_id in lp.coedges() {
        let coedge_key = coedge_id.as_str();
        if !seen.insert(coedge_key) {
            s.topology_relation_loss(
                format!("loop:{loop_id}:duplicate-coedge:{coedge_id}"),
                StepLossCode::LoopDuplicateCoedge,
                format!(
                    "loop {loop_id} cannot be ordered because coedge {coedge_id} occurs more than once"
                ),
            );
            return None;
        }
        let Some(coedge) = s.tables().coedges.get(coedge_key).copied() else {
            s.topology_relation_loss(
                format!("loop:{loop_id}:coedge:{coedge_id}"),
                StepLossCode::LoopCoedgeMissingForOrder,
                format!("loop {loop_id} cannot be ordered because coedge {coedge_id} is missing"),
            );
            return None;
        };
        let edge_key = coedge.edge.as_str();
        let Some(edge) = s.tables().edges.get(edge_key).copied() else {
            s.topology_relation_loss(
                format!("loop:{loop_id}:edge:{edge_key}"),
                StepLossCode::LoopEdgeMissingForOrder,
                format!("loop {loop_id} cannot be ordered because edge {edge_key} is missing"),
            );
            return None;
        };
        let Some(curve_id) = edge.curve() else {
            if has_extent && s.tables().collapsed_curveless_coedges.contains(coedge_key) {
                continue;
            }
            s.record_curveless_edge(edge_key);
            s.topology_relation_loss(
                format!("edge:{edge_key}:curve"),
                StepLossCode::EdgeNo3dCurve,
                format!("edge {edge_key} was omitted because it has no 3D curve"),
            );
            continue;
        };
        let Some(curve) = s.tables().curves.get(curve_id.as_str()).copied() else {
            s.topology_relation_loss(
                format!("edge:{edge_key}:curve:{curve_id}"),
                StepLossCode::EdgeCurveNotWritable,
                format!("edge {edge_key} was omitted because curve {curve_id} is not writable"),
            );
            continue;
        };
        if !curve_is_writable_with(s, curve) {
            s.record_curveless_edge(edge_key);
            s.topology_relation_loss(
                format!("edge:{edge_key}:unsupported-curve:{curve_id}"),
                StepLossCode::EdgeCurveUnsupported,
                format!("edge {edge_key} was omitted because curve {curve_id} is unsupported"),
            );
            continue;
        }
        if is_point(curve) && single_vertex(edge).is_some() && has_extent {
            s.record_point_loop_curve(curve.id.as_str());
            continue;
        }
        let (start_vertex, end_vertex) = match (&edge.ends, coedge.sense) {
            (None, _) => (edge.id.as_str(), edge.id.as_str()),
            (Some(ends), Sense::Forward) => (ends.start.as_str(), ends.end.as_str()),
            (Some(ends), Sense::Reversed) => (ends.end.as_str(), ends.start.as_str()),
        };
        segments.push(LoopSegment {
            coedge_id: coedge_key,
            start_vertex,
            end_vertex,
        });
    }

    let mut outgoing: FastMap<&'a str, Vec<usize>> =
        FastMap::with_capacity_and_hasher(segments.len(), FastBuildHasher::default());
    let mut incoming: FastMap<&'a str, usize> =
        FastMap::with_capacity_and_hasher(segments.len(), FastBuildHasher::default());
    for (index, segment) in segments.iter().enumerate() {
        outgoing
            .entry(segment.start_vertex)
            .or_default()
            .push(index);
        *incoming.entry(segment.end_vertex).or_default() += 1;
    }
    if segments.iter().any(|segment| {
        outgoing.get(segment.start_vertex).map_or(0, Vec::len)
            != incoming.get(segment.start_vertex).copied().unwrap_or(0)
    }) {
        s.topology_relation_loss(
            format!("loop:{loop_id}:continuity"),
            StepLossCode::LoopNoContinuousOrdering,
            format!("loop {loop_id} has no continuous vertex-to-vertex coedge ordering"),
        );
        return None;
    }

    for candidates in outgoing.values_mut() {
        candidates.reverse();
    }
    let first_start = segments.first()?.start_vertex;
    let mut vertex_stack = vec![first_start];
    let mut edge_stack = Vec::new();
    let mut circuit = Vec::with_capacity(segments.len());
    while let Some(&vertex) = vertex_stack.last() {
        let next_edge = outgoing.get_mut(vertex).and_then(Vec::pop);
        if let Some(edge_index) = next_edge {
            vertex_stack.push(segments[edge_index].end_vertex);
            edge_stack.push(edge_index);
        } else {
            vertex_stack.pop();
            if let Some(edge_index) = edge_stack.pop() {
                circuit.push(edge_index);
            }
        }
    }
    circuit.reverse();

    if circuit.len() != segments.len() {
        s.topology_relation_loss(
            format!("loop:{loop_id}:continuity"),
            StepLossCode::LoopNoContinuousOrdering,
            format!("loop {loop_id} has no continuous vertex-to-vertex coedge ordering"),
        );
        return None;
    }

    if let Some(first_index) = circuit.iter().position(|index| *index == 0) {
        circuit.rotate_left(first_index);
    }
    let mut current_vertex = segments.first()?.start_vertex;
    for edge_index in &circuit {
        let segment = &segments[*edge_index];
        if segment.start_vertex != current_vertex {
            s.topology_relation_loss(
                format!("loop:{loop_id}:continuity"),
                StepLossCode::LoopNoContinuousOrdering,
                format!("loop {loop_id} has no continuous vertex-to-vertex coedge ordering"),
            );
            return None;
        }
        current_vertex = segment.end_vertex;
    }
    if current_vertex != first_start {
        s.topology_relation_loss(
            format!("loop:{loop_id}:continuity"),
            StepLossCode::LoopNoContinuousOrdering,
            format!("loop {loop_id} has no continuous vertex-to-vertex coedge ordering"),
        );
        return None;
    }

    Some(
        circuit
            .into_iter()
            .map(|index| segments[index].coedge_id)
            .collect(),
    )
}

fn curve_is_writable_with<'a, S: EmitStore<'a>>(s: &mut S, curve: &'a Curve) -> bool {
    geometry::curve_is_supported(&curve.geometry) || emit_curve_with(s, curve.id.as_str()).is_some()
}

pub(super) fn emit_coedge_edge_with<'a, S: EmitStore<'a>>(
    s: &mut S,
    coedge: &'a Coedge,
) -> Option<Vec<Ref>> {
    let edge_id = coedge.edge.as_str();
    let Some(occurrence) = s
        .tables()
        .coedge_edge_occurrences
        .get(coedge.id.as_str())
        .copied()
    else {
        return emit_edge_with(s, edge_id);
    };
    if let Some(r) = s.get_edge_occ(edge_id, occurrence) {
        return Some(r);
    }
    let associated = s
        .tables()
        .edge_occurrence_pcurves
        .get(&(edge_id, occurrence))
        .map_or_else(Vec::new, Vec::clone);
    let r = emit_edge_curve_with(s, edge_id, &associated)?;
    s.insert_edge_occ(edge_id, occurrence, r.clone());
    if s.get_edge(edge_id).is_none() {
        s.insert_edge(edge_id, r.clone());
    }
    Some(r)
}

pub(super) fn emit_edge_with<'a, S: EmitStore<'a>>(
    s: &mut S,
    edge_id: &'a str,
) -> Option<Vec<Ref>> {
    if let Some(r) = s.get_edge(edge_id) {
        return Some(r);
    }
    let associated = s
        .tables()
        .edge_coedges
        .get(edge_id)
        .map_or_else(Vec::new, Vec::clone);
    let r = emit_edge_curve_with(s, edge_id, &associated)?;
    s.insert_edge(edge_id, r.clone());
    Some(r)
}

fn emit_edge_curve_with<'a, S: EmitStore<'a>>(
    s: &mut S,
    edge_id: &'a str,
    associated: &[PcurveUse<'a>],
) -> Option<Vec<Ref>> {
    let Some(edge) = s.tables().edges.get(edge_id).copied() else {
        s.topology_relation_loss(
            format!("edge:{edge_id}:record"),
            StepLossCode::EdgeRecordMissing,
            format!("edge {edge_id} was omitted because its record is missing"),
        );
        return None;
    };
    let Some(ends) = &edge.ends else {
        s.topology_relation_loss(
            format!("edge:{edge_id}:vertices"),
            StepLossCode::EdgeNoVertex,
            format!("edge {edge_id} was omitted because it has no vertex"),
        );
        return None;
    };
    let Some(v1) = emit_vertex_with(s, ends.start.as_str()) else {
        s.topology_relation_loss(
            format!("edge:{edge_id}:start-vertex:{}", ends.start),
            StepLossCode::EdgeStartVertexMissing,
            format!(
                "edge {edge_id} was omitted because start vertex {} is missing",
                ends.start
            ),
        );
        return None;
    };
    let Some(v2) = emit_vertex_with(s, ends.end.as_str()) else {
        s.topology_relation_loss(
            format!("edge:{edge_id}:end-vertex:{}", ends.end),
            StepLossCode::EdgeEndVertexMissing,
            format!(
                "edge {edge_id} was omitted because end vertex {} is missing",
                ends.end
            ),
        );
        return None;
    };
    let Some(curve_id) = edge.curve() else {
        s.record_curveless_edge(edge_id);
        s.topology_relation_loss(
            format!("edge:{edge_id}:curve"),
            StepLossCode::EdgeNo3dCurve,
            format!("edge {edge_id} was omitted because it has no 3D curve"),
        );
        return None;
    };
    let unwritable = s
        .tables()
        .curves
        .get(curve_id.as_str())
        .copied()
        .is_some_and(|curve| !curve_is_writable_with(s, curve));
    if unwritable {
        s.record_curveless_edge(edge_id);
        s.topology_relation_loss(
            format!("edge:{edge_id}:unsupported-curve:{curve_id}"),
            StepLossCode::EdgeCurveUnsupported,
            format!("edge {edge_id} was omitted because curve {curve_id} is unsupported"),
        );
        return None;
    }
    let Some(basis_curve) = emit_curve_with(s, curve_id.as_str()) else {
        s.topology_relation_loss(
            format!("edge:{edge_id}:curve:{curve_id}"),
            StepLossCode::EdgeCurveNotWritable,
            format!("edge {edge_id} was omitted because curve {curve_id} is not writable"),
        );
        return None;
    };
    let mut pcurve_refs = Vec::new();
    for &use_ in associated {
        let pcurve_id = use_.use_.pcurve.as_str();
        let surface_id = use_.surface;
        let face_id = use_.face;
        let mark = s.emitter().non_finite_mark();
        let pcurve = emit_pcurve_with(s, use_, edge);
        if s.emitter().take_non_finite_since(mark) {
            s.record_non_finite_carrier(pcurve_id);
        } else if let Some(pcurve) = pcurve {
            pcurve_refs.push(pcurve);
        } else if s.surface_is_fitted_helix(surface_id) {
            s.record_fitted_surface_pcurve(pcurve_id);
        } else if s.surface_is_elliptical_cone_net(surface_id) {
            s.record_elliptical_cone_net_pcurve(pcurve_id);
        } else if s.surface_chart(surface_id).is_some() {
            s.loss(
                StepLossCode::PcurveCarrierUnwritable,
                format!(
                    "face {face_id} pcurve {pcurve_id} was omitted because its geometry or surface reference could not be mapped to the written chart of its normalized surface"
                ),
            );
        } else if s.tables().pcurves.get(pcurve_id).is_some() {
            s.record_unwritten_pcurve_carrier(pcurve_id);
        }
    }
    let curve_ref = if pcurve_refs.is_empty() {
        basis_curve
    } else {
        s.emitter().emit_entity("SURFACE_CURVE", |out| {
            out.push_str("'',");
            push_ref(out, basis_curve);
            out.push(',');
            push_refs(out, &pcurve_refs);
            out.push_str(",.CURVE_3D.");
        })
    };
    let midpoint = if let Some(vertex) = s.get_edge_midpoint(edge_id) {
        Some(vertex)
    } else {
        let curve_index = edge
            .curve()
            .and_then(|curve| {
                s.tables().extra_model_index.as_ref().filter(|idx| {
                    idx.curves(curve.as_str(), cadmpeg_ir::index::StandardIndex)
                        .is_some()
                })
            })
            .unwrap_or(&s.tables().model_index);
        match edge_split::midpoint(curve_index, edge, s.context()) {
            Ok(edge_split::Split::At(point)) => {
                let point = geometry::point(s.emitter(), point);
                let vertex = s.emitter().vertex_point(point);
                s.insert_edge_midpoint(edge_id, vertex);
                Some(vertex)
            }
            Ok(edge_split::Split::Whole) => None,
            Ok(edge_split::Split::Unsplittable) => {
                s.record_unsplit_open_edge(edge_id);
                None
            }
            Err(error) => {
                s.record_edge_split_error(error);
                return None;
            }
        }
    };
    Some(emit_edge_segments_with(s, [v1, v2], curve_ref, midpoint))
}

fn emit_edge_segments_with<'a, S: EmitStore<'a>>(
    s: &mut S,
    [start, end]: [Ref; 2],
    curve: Ref,
    midpoint: Option<Ref>,
) -> Vec<Ref> {
    let e = s.emitter();
    match midpoint {
        Some(middle) => vec![
            e.edge_curve(start, middle, curve),
            e.edge_curve(middle, end, curve),
        ],
        None => vec![e.edge_curve(start, end, curve)],
    }
}

fn emit_pcurve_with<'a, S: EmitStore<'a>>(
    s: &mut S,
    use_: PcurveUse<'a>,
    edge: &Edge,
) -> Option<Ref> {
    let pcurve_id = use_.use_.pcurve.as_str();
    let surface_id = use_.surface;
    let pcurve = s.tables().pcurves.get(pcurve_id).copied()?;
    s.tables().curves.get(edge.curve()?.as_str())?;
    let surface = emit_surface_with(s, surface_id)?;
    if s.surface_is_fitted_helix(surface_id) {
        return None;
    }
    // The net that writes an elliptical cone exactly states its own u
    // parameter, not the stored section angle, so its pcurves are left out.
    if s.surface_is_elliptical_cone_net(surface_id) {
        return None;
    }
    let range = if let Some(&precomputed) = s
        .tables()
        .precomputed_directed_ranges
        .get(&(use_.coedge, use_.use_index))
    {
        precomputed
    } else {
        s.tables()
            .directed_use_range(
                s.context(),
                &pcurve.geometry,
                use_.use_.parameter_range,
                surface_id,
                edge,
            )
            .ok()
            .flatten()
    };
    let lowered =
        pcurves::lower_conic_without_record(&pcurve.geometry, use_.use_.parameter_range, edge);
    let recovered = s.tables().recovered_edges.contains(&edge.id);
    let aligned = match lowered.as_ref() {
        PcurveGeometry::Line(line) if recovered => {
            std::borrow::Cow::Owned(pcurves::align_line_to_edge(line, range, edge)?)
        }
        PcurveGeometry::Nurbs { .. } => pcurves::align_spline_to_edge(&lowered, range, edge),
        _ if !recovered || pcurves::ranges_match(range, edge) => {
            std::borrow::Cow::Borrowed(lowered.as_ref())
        }
        _ => std::borrow::Cow::Owned(pcurves::align_placed_line_to_edge(
            lowered.as_ref(),
            range,
            edge,
        )?),
    };
    let active_trim = if range.is_some()
        && (matches!(aligned, std::borrow::Cow::Owned(_)) || pcurves::ranges_match(range, edge))
        && edge.tolerance.is_some_and(|edge_tolerance| {
            edge.vertices().into_iter().any(|id| {
                s.tables()
                    .vertices
                    .get(id.as_str())
                    .copied()
                    .and_then(|vertex| vertex.tolerance)
                    .is_some_and(|tolerance| tolerance > edge_tolerance)
            })
        }) {
        pcurves::bounded_spline_use(aligned.as_ref(), edge)
    } else {
        None
    };
    let shift = s
        .tables()
        .pcurve_period_shifts
        .get(use_.coedge)
        .copied()
        .unwrap_or([0.0; 2]);
    let aligned = match pcurves::shifted(aligned.as_ref(), shift) {
        Some(moved) if shift != [0.0, 0.0] => std::borrow::Cow::Owned(moved),
        _ => aligned,
    };
    let curve = match s.surface_chart(surface_id) {
        Some(chart) => geometry::pcurve_in_chart(s.emitter(), chart, &aligned)?,
        None => geometry::pcurve(s.emitter(), &aligned)?,
    };
    let curve = if let Some([start, end]) = active_trim {
        s.emitter().emit_entity("TRIMMED_CURVE", |out| {
            out.push_str("'',");
            push_ref(out, curve);
            out.push_str(",(PARAMETER_VALUE(");
            Emitter::push_real(out, start);
            out.push_str(")),(PARAMETER_VALUE(");
            Emitter::push_real(out, end);
            out.push_str(")),.T.,.PARAMETER.");
        })
    } else {
        curve
    };
    let context = s.emitter().pcurve_context();
    Some(s.emitter().pcurve(surface, curve, context))
}

pub(super) fn emit_vertex_with<'a, S: EmitStore<'a>>(s: &mut S, vertex_id: &'a str) -> Option<Ref> {
    if let Some(r) = s.get_vertex(vertex_id) {
        return Some(r);
    }
    let vertex = s.tables().vertices.get(vertex_id).copied()?;
    let pt = s.tables().points.get(vertex.point.as_str()).copied()?;
    let cp = geometry::point(s.emitter(), pt.position().get());
    s.insert_point(vertex.point.as_str(), cp);
    let r = s.emitter().vertex_point(cp);
    s.insert_vertex(vertex_id, r);
    Some(r)
}

pub(super) fn emit_surface_with<'a, S: EmitStore<'a>>(
    s: &mut S,
    surface_id: &'a str,
) -> Option<Ref> {
    if let Some(written) = s.get_surface(surface_id) {
        return Some(written.reference);
    }
    let depth = s.depth();
    if depth >= 256 || !s.insert_active_surface(surface_id) {
        return None;
    }
    s.set_depth(depth + 1);
    let mark = s.emitter().non_finite_mark();
    let result = (|| {
        let surf = s.tables().surfaces.get(surface_id).copied()?;
        let procedural = s
            .tables()
            .procedural_surfaces
            .get(surface_id)
            .copied()
            .map(|procedural| (procedural.id.as_str(), procedural.definition()));
        let solved = surf.geometry.solved();
        let emitted = procedural.and_then(|(id, definition)| {
            let mark = s.emitter().non_finite_mark();
            let source = s.tables().procedural_surfaces.get(surface_id).copied();
            let reference = emit_procedural_surface_with(s, solved, definition, source);
            if s.emitter().take_non_finite_since(mark) {
                s.record_non_finite_construction(id);
                return None;
            }
            let reference = reference?;
            // An offset and a replica take the chart and the normal of the
            // surface they are written over. The parameters of a subset run as
            // those of its record do.
            let written_over = match definition {
                ProceduralSurfaceDefinition::Replica { source, .. } => Some(source),
                _ => definition.uniform_offset().map(|(support, _)| support),
            };
            let (chart, reversed_normal) = match (written_over, definition) {
                (Some(source), _) => (
                    s.surface_chart(source.as_str()),
                    s.surface_normal_reversed(source.as_str()),
                ),
                (None, ProceduralSurfaceDefinition::Subset(subset)) => {
                    let support = subset.support().as_str();
                    let mirrored = s
                        .surface_chart(support)
                        .is_some_and(UnsignedChart::reverses_normal);
                    (None, s.surface_normal_reversed(support) != mirrored)
                }
                (None, ProceduralSurfaceDefinition::DegenerateTorus { .. }) => {
                    let chart = solved.and_then(|solved| solved.unsigned().1);
                    (chart, chart.is_some_and(UnsignedChart::reverses_normal))
                }
                (None, _) => (None, false),
            };
            Some((id, reference, chart, reversed_normal))
        });
        let (r, chart, reversed_normal) = if let Some((id, reference, chart, reversed_normal)) =
            emitted
        {
            s.record_written_procedural_surface(id);
            (reference, chart, reversed_normal)
        } else if let Some((id, helix)) = s.tables().unsolved_helix_surface(surface_id) {
            let fitted = s.resolve_unsolved_helix_surface(id, helix)?;
            let reference = geometry::surface(s.emitter(), &SolvedSurfaceGeometry::Nurbs(fitted))?;
            s.record_fitted_helix_surface(id);
            (reference, None, false)
        } else if let Some(solved) = solved.filter(|solved| geometry::surface_is_supported(solved))
        {
            let basis = solved.unplaced();
            // A rational net states an elliptical cone exactly; STEP has no
            // analytic surface for one.
            let mut net = None;
            if let Some(cone) = geometry::unplaced_elliptical_cone(solved) {
                match s.tables().elliptical_cone_extent(
                    cadmpeg_ir::eval::admission::EvaluationAdmission::Write(s.context()),
                    surface_id,
                    cone,
                ) {
                    Ok(extent) => {
                        net =
                            extent.and_then(|extent| geometry::elliptical_cone_net(cone, &extent));
                    }
                    Err(limit) => {
                        // A refused evaluation propagates the limit; the cone
                        // is not reduced to a circular carrier for it.
                        s.record_surface_error(limit.into());
                        return None;
                    }
                }
            }
            if let Some(net) = net {
                let reference = geometry::nurbs_surface(s.emitter(), &net)?;
                s.record_elliptical_cone_net_surface(surface_id);
                (reference, None, net.normal_reversed())
            } else {
                let turned = s
                    .tables()
                    .turned_spheres
                    .get(surface_id)
                    .map(|sphere| SolvedSurfaceGeometry::Sphere(*sphere));
                let reference = geometry::surface(s.emitter(), turned.as_ref().unwrap_or(solved))?;
                s.push_analytic_surface(WrittenAnalyticSurface::Carrier(basis));
                let chart = basis.unsigned().1;
                let reversed_normal = chart.is_some_and(UnsignedChart::reverses_normal)
                    || matches!(basis, SolvedSurfaceGeometry::Nurbs(nurbs) if nurbs.normal_reversed());
                (reference, chart, reversed_normal)
            }
        } else {
            let (procedural, surface) = s.resolve_approx_surface(surface_id)?;
            let reference = geometry::surface(s.emitter(), &surface)?;
            s.record_sampled_surface(procedural);
            let (_, reversed_normal) = s.tables().declared_side(surface_id);
            (reference, None, reversed_normal)
        };
        Some((r, chart, reversed_normal))
    })();
    s.remove_active_surface(surface_id);
    s.set_depth(depth);
    if s.emitter().take_non_finite_since(mark) {
        s.record_non_finite_carrier(surface_id);
        return None;
    }
    if let Some((r, chart, reversed_normal)) = result {
        s.insert_surface(
            surface_id,
            WrittenSurface {
                reference: r,
                chart,
                reversed_normal,
            },
        );
        return Some(r);
    }
    None
}

pub(super) fn emit_spindle_surface_with<'a, S: EmitStore<'a>>(
    s: &mut S,
    surface_id: &'a str,
    spindle: &Spindle,
) -> Option<Ref> {
    if let Some(surface) = s.get_surface(surface_id) {
        return Some(surface.reference);
    }
    let solved = s
        .tables()
        .surfaces
        .get(surface_id)
        .copied()?
        .geometry
        .solved()?;
    let def = ProceduralSurfaceDefinition::DegenerateTorus {
        select_outer: spindle.outer(),
    };
    let reference = emit_procedural_surface_with(s, Some(solved), &def, None)?;
    s.insert_surface(
        surface_id,
        WrittenSurface {
            reference,
            chart: None,
            reversed_normal: false,
        },
    );
    if let Some(procedural) = s.tables().procedural_surfaces.get(surface_id) {
        s.record_written_procedural_surface(procedural.id.as_str());
    }
    Some(reference)
}

/// The record of the stored directrix curve `curve_id`.
fn emit_directrix<'a, S: EmitStore<'a>>(s: &mut S, curve_id: &str) -> Option<Ref> {
    let curve_id = s.tables().curves.get(curve_id).copied()?.id.as_str();
    emit_curve_with(s, curve_id)
}

/// `SURFACE_OF_LINEAR_EXTRUSION` of `directrix` along `direction`, whose
/// magnitude scales the second parameter.
fn emit_linear_sweep<'a, S: EmitStore<'a>>(
    s: &mut S,
    directrix: Ref,
    direction: DirectionAboveEpsilon,
) -> Ref {
    let direction_ref = geometry::direction(s.emitter(), direction);
    let norm = direction.norm();
    let vector = s.emitter().emit_entity("VECTOR", |out| {
        out.push_str("'',");
        push_ref(out, direction_ref);
        out.push(',');
        Emitter::push_real(out, norm);
    });
    s.emitter()
        .emit_entity("SURFACE_OF_LINEAR_EXTRUSION", |out| {
            out.push_str("'',");
            push_ref(out, directrix);
            out.push(',');
            push_ref(out, vector);
        })
}

pub(super) fn emit_procedural_surface_with<'a, S: EmitStore<'a>>(
    s: &mut S,
    solved: Option<&'a SolvedSurfaceGeometry>,
    definition: &ProceduralSurfaceDefinition,
    source: Option<&'a ProceduralSurface>,
) -> Option<Ref> {
    let tables = s.tables();
    if !will_emit_procedural_surface(
        &tables.model_index,
        solved,
        definition,
        source,
        &tables.procedural_surfaces,
    ) {
        return None;
    }
    match definition {
        ProceduralSurfaceDefinition::LinearSweep(definition_payload) => {
            let directrix = emit_directrix(s, definition_payload.directrix().as_str())?;
            Some(emit_linear_sweep(
                s,
                directrix,
                *definition_payload.direction(),
            ))
        }
        ProceduralSurfaceDefinition::Extrusion(payload) => {
            let directrix_id = payload.directrix().as_str();
            let directrix = if is_neutral_extrusion(payload) {
                emit_directrix(s, directrix_id)?
            } else {
                let moved =
                    approximation::linear_sweep_directrix(&s.tables().model_index, source?)?;
                let stored = s.tables().curves.get(directrix_id).copied()?;
                // An unmoved directrix keeps the record of the stored curve.
                if matches!(
                    stored.geometry.solved(),
                    Some(SolvedCurveGeometry::Nurbs(stored)) if *stored == moved
                ) {
                    emit_directrix(s, directrix_id)?
                } else {
                    // The moved copy stands for the stored curve, but is
                    // not the record other users of that curve reference.
                    let reference =
                        geometry::curve(s.emitter(), &SolvedCurveGeometry::Nurbs(moved))?;
                    let consumed = s.tables().curves.get(directrix_id).copied()?;
                    s.note_consumed_curve(consumed.id.as_str());
                    reference
                }
            };
            let sweep =
                cadmpeg_ir::geometry::surface_payloads::LinearSweepSurfaceConstruction::try_new(
                    payload.directrix().clone(),
                    payload.direction().get(),
                )
                .ok()?;
            Some(emit_linear_sweep(s, directrix, *sweep.direction()))
        }
        ProceduralSurfaceDefinition::AxisRevolution(definition_payload) => {
            let directrix_id = s
                .tables()
                .curves
                .get(definition_payload.directrix().as_str())
                .copied()?
                .id
                .as_str();
            let directrix = emit_curve_with(s, directrix_id)?;
            let origin = geometry::point(s.emitter(), definition_payload.axis_origin().get());
            let direction =
                geometry::direction(s.emitter(), definition_payload.axis_direction().into());
            let axis = s.emitter().emit_entity("AXIS1_PLACEMENT", |out| {
                out.push_str("'',");
                push_ref(out, origin);
                out.push(',');
                push_ref(out, direction);
            });
            Some(s.emitter().emit_entity("SURFACE_OF_REVOLUTION", |out| {
                out.push_str("'',");
                push_ref(out, directrix);
                out.push(',');
                push_ref(out, axis);
            }))
        }
        ProceduralSurfaceDefinition::ParallelOffset(payload) => {
            let support = s
                .tables()
                .surfaces
                .get(payload.support().as_str())
                .copied()?
                .id
                .as_str();
            emit_offset_surface_with(
                s,
                support,
                payload.distance().get(),
                *payload.self_intersect(),
            )
        }
        ProceduralSurfaceDefinition::Offset(payload) => {
            let support = s
                .tables()
                .surfaces
                .get(payload.support().as_str())
                .copied()?
                .id
                .as_str();
            emit_offset_surface_with(s, support, payload.distance().get(), None)
        }
        ProceduralSurfaceDefinition::Subset(payload) => {
            let support = s
                .tables()
                .surfaces
                .get(payload.support().as_str())
                .copied()?
                .id
                .as_str();
            let parameter_ranges = payload
                .parameter_ranges()
                .map(DirectedParameterRange::endpoints);
            let u_sense = payload
                .u_sense()
                .unwrap_or(parameter_ranges[0][1] >= parameter_ranges[0][0]);
            let v_sense = payload
                .v_sense()
                .unwrap_or(parameter_ranges[1][1] >= parameter_ranges[1][0]);
            let support_ref = emit_surface_with(s, support)?;
            let chart = s.surface_chart(support);
            Some(emit_rectangular_trim_with(
                s,
                support_ref,
                parameter_ranges,
                [u_sense, v_sense],
                chart,
            ))
        }
        ProceduralSurfaceDefinition::Replica { source, transform } => {
            let source_id = s
                .tables()
                .surfaces
                .get(source.as_str())
                .copied()?
                .id
                .as_str();
            let source = emit_surface_with(s, source_id)?;
            let operator = geometry::transformation_operator(s.emitter(), *transform)?;
            Some(s.emitter().emit_entity("SURFACE_REPLICA", |out| {
                out.push_str("'',");
                push_ref(out, source);
                out.push(',');
                push_ref(out, operator);
            }))
        }
        ProceduralSurfaceDefinition::DegenerateTorus { select_outer } => {
            let Some(SolvedSurfaceGeometry::Torus(torus_surface)) = solved else {
                return None;
            };
            let center = torus_surface.center().get();
            let axis = *torus_surface.frame().axis();
            let ref_direction = *torus_surface.frame().reference();
            let major_radius = torus_surface.major_radius().get();
            let minor_radius = torus_surface.minor_radius().get();
            let placement = geometry::placement(s.emitter(), center, axis, ref_direction);
            let reference = s
                .emitter()
                .emit_entity("DEGENERATE_TOROIDAL_SURFACE", |out| {
                    out.push_str("'',");
                    push_ref(out, placement);
                    out.push(',');
                    Emitter::push_real(out, major_radius.abs());
                    out.push(',');
                    Emitter::push_real(out, minor_radius.abs());
                    out.push(',');
                    out.push_str(if *select_outer { ".T." } else { ".F." });
                });
            s.push_analytic_surface(WrittenAnalyticSurface::DegenerateTorus(torus_surface));
            Some(reference)
        }
        _ => None,
    }
}

fn emit_offset_surface_with<'a, S: EmitStore<'a>>(
    s: &mut S,
    support_id: &'a str,
    distance: f64,
    self_intersect: Option<bool>,
) -> Option<Ref> {
    let support = emit_surface_with(s, support_id)?;
    let distance = if s.surface_normal_reversed(support_id) {
        -distance
    } else {
        distance
    };
    let logical = match self_intersect {
        Some(true) => ".T.",
        Some(false) => ".F.",
        None => ".U.",
    };
    Some(s.emitter().emit_entity("OFFSET_SURFACE", |out| {
        out.push_str("'',");
        push_ref(out, support);
        out.push(',');
        Emitter::push_real(out, distance);
        out.push(',');
        out.push_str(logical);
    }))
}

pub(super) fn emit_rectangular_trim_with<'a, S: EmitStore<'a>>(
    s: &mut S,
    support: Ref,
    mut ranges: [[f64; 2]; 2],
    senses: [bool; 2],
    chart: Option<UnsignedChart>,
) -> Ref {
    let mut reversed = [false; 2];
    if let Some(chart) = chart {
        for axis in 0..2 {
            (ranges[axis], reversed[axis]) = chart.range(axis, ranges[axis]);
        }
    }
    s.emitter()
        .emit_entity("RECTANGULAR_TRIMMED_SURFACE", |out| {
            out.push_str("'',");
            push_ref(out, support);
            out.push(',');
            Emitter::push_real(out, ranges[0][0]);
            out.push(',');
            Emitter::push_real(out, ranges[0][1]);
            out.push(',');
            Emitter::push_real(out, ranges[1][0]);
            out.push(',');
            Emitter::push_real(out, ranges[1][1]);
            out.push(',');
            out.push_str(if senses[0] == reversed[0] {
                ".F."
            } else {
                ".T."
            });
            out.push(',');
            out.push_str(if senses[1] == reversed[1] {
                ".F."
            } else {
                ".T."
            });
        })
}

pub(super) fn emit_composite_with<'a, S: EmitStore<'a>>(
    s: &mut S,
    entity: &'static str,
    segments: &[CompositeCurveSegment],
    self_intersect: Option<bool>,
) -> Option<Ref> {
    let mut segment_refs = Vec::with_capacity(segments.len());
    for segment in segments {
        let curve_id = s
            .tables()
            .curves
            .get(segment.curve.as_str())
            .copied()?
            .id
            .as_str();
        let curve = emit_curve_with(s, curve_id)?;
        let transition = match segment.transition {
            CompositeCurveTransition::Discontinuous => ".DISCONTINUOUS.",
            CompositeCurveTransition::Continuous => ".CONTINUOUS.",
            CompositeCurveTransition::ContSameGradient => ".CONTSAMEGRADIENT.",
            CompositeCurveTransition::ContSameGradientSameCurvature => {
                ".CONTSAMEGRADIENTSAMECURVATURE."
            }
        };
        let same_sense = if segment.same_sense { ".T." } else { ".F." };
        segment_refs.push(s.emitter().emit_entity("COMPOSITE_CURVE_SEGMENT", |out| {
            out.push_str(transition);
            out.push(',');
            out.push_str(same_sense);
            out.push(',');
            push_ref(out, curve);
        }));
    }
    let si = match self_intersect {
        Some(true) => ".T.",
        Some(false) => ".F.",
        None => ".U.",
    };
    Some(s.emitter().emit_entity(entity, |out| {
        out.push_str("'',");
        push_refs(out, &segment_refs);
        out.push(',');
        out.push_str(si);
    }))
}

pub(super) fn emit_curve_with<'a, S: EmitStore<'a>>(s: &mut S, curve_id: &'a str) -> Option<Ref> {
    if let Some(r) = s.get_curve(curve_id) {
        return Some(r);
    }
    let depth = s.depth();
    if depth >= 256 || !s.insert_active_curve(curve_id) {
        return None;
    }
    s.set_depth(depth + 1);
    let mark = s.emitter().non_finite_mark();
    let result = (|| {
        let geometry = &s.tables().curves.get(curve_id).copied()?.geometry;
        let procedural = s
            .tables()
            .procedural_curves
            .get(curve_id)
            .copied()
            .map(|procedural| (procedural.id.as_str(), procedural.definition()));
        let emitted = procedural.and_then(|(id, definition)| {
            let mark = s.emitter().non_finite_mark();
            let reference = emit_procedural_curve_with(s, definition);
            if s.emitter().take_non_finite_since(mark) {
                s.record_non_finite_construction(id);
                return None;
            }
            reference.map(|reference| (id, reference))
        });
        let r = if let Some((id, reference)) = emitted {
            s.record_written_procedural_curve(id);
            reference
        } else if let CurveGeometry::Solved(SolvedCurveGeometry::Composite {
            segments,
            self_intersect,
        }) = geometry
        {
            emit_composite_with(s, "COMPOSITE_CURVE", segments, *self_intersect)?
        } else if let Some((id, helix)) = s.tables().unsolved_helix(curve_id) {
            let fitted = s.resolve_unsolved_helix_curve(id, helix)?;
            let reference = geometry::curve(s.emitter(), &SolvedCurveGeometry::Nurbs(fitted))?;
            s.record_fitted_helix_curve(id);
            reference
        } else {
            let (resolved, sampled_id) = s.resolve_curve_fallback(curve_id, geometry)?;
            let reference = geometry::curve(s.emitter(), &resolved)?;
            if let Some(id) = sampled_id {
                s.record_sampled_curve(id);
            }
            reference
        };
        Some(r)
    })();
    s.remove_active_curve(curve_id);
    s.set_depth(depth);
    if s.emitter().take_non_finite_since(mark) {
        s.record_non_finite_carrier(curve_id);
        return None;
    }
    if let Some(r) = result {
        s.insert_curve(curve_id, r);
    }
    result
}

fn emit_procedural_curve_with<'a, S: EmitStore<'a>>(
    s: &mut S,
    definition: &'a ProceduralCurveDefinition,
) -> Option<Ref> {
    if !will_emit_procedural_curve(definition) {
        return None;
    }
    match definition {
        ProceduralCurveDefinition::Subset(definition_payload) => {
            let source = definition_payload.source();
            let [start, end] = definition_payload.parameter_range().endpoints();
            let sense = *definition_payload.sense();
            let source = emit_curve_with(s, source.as_str())?;
            let (start, end) = if sense { (start, end) } else { (end, start) };
            let sense_str = if sense { ".T." } else { ".F." };
            Some(s.emitter().emit_entity("TRIMMED_CURVE", |out| {
                out.push_str("'',");
                push_ref(out, source);
                out.push_str(",(PARAMETER_VALUE(");
                Emitter::push_real(out, start);
                out.push_str(")),(PARAMETER_VALUE(");
                Emitter::push_real(out, end);
                out.push_str(")),");
                out.push_str(sense_str);
                out.push_str(",.PARAMETER.");
            }))
        }
        ProceduralCurveDefinition::Replica { source, transform } => {
            let source = emit_curve_with(s, source.as_str())?;
            let operator = geometry::transformation_operator(s.emitter(), *transform)?;
            Some(s.emitter().emit_entity("CURVE_REPLICA", |out| {
                out.push_str("'',");
                push_ref(out, source);
                out.push(',');
                push_ref(out, operator);
            }))
        }
        ProceduralCurveDefinition::SpatialOffset(definition_payload) => {
            let source = definition_payload.source();
            let distance = definition_payload.distance();
            let reference_direction = definition_payload.reference_direction();
            let self_intersect = definition_payload.self_intersect();
            let source = emit_curve_with(s, source.as_str())?;
            let direction = geometry::direction(s.emitter(), (*reference_direction).into());
            let self_intersect = match self_intersect {
                Some(true) => ".T.",
                Some(false) => ".F.",
                None => ".U.",
            };
            Some(s.emitter().emit_entity("OFFSET_CURVE_3D", |out| {
                out.push_str("'',");
                push_ref(out, source);
                out.push(',');
                Emitter::push_real(out, distance.get());
                out.push(',');
                out.push_str(self_intersect);
                out.push(',');
                push_ref(out, direction);
            }))
        }
        _ => None,
    }
}
