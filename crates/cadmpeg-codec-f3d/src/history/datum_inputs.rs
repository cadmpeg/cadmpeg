// SPDX-License-Identifier: Apache-2.0
//! The entities that the inputs of datum features, the point limits of Extrudes
//! and the targets of Decals name in their input states.

#[cfg(test)]
use super::binding_histories::visit_histories_with_topology;
use super::body_closures::stable_ref;
use super::brep_source::historical_brep_source;
use super::face_operand_history::{
    bind_historical_recipe_reference_candidates, historical_recipe_faces,
};
use super::feature_states::{last_states, FeatureStates, StateIndex};
use super::history_stream;
use super::recipe_index::{RecipeTopologyCache, ReferenceJoin};
use super::topology_cache::{endpoint_index, BoundaryEdges, EdgeEndpoints, TopologyQueryCache};
use super::topology_rows::{outward, plane_of_surface, surface_of_face};
use super::vertex_recipes::{common_recipe_vertex, input_state};
use crate::design::decode::operands::datum_inputs::{
    DatumBody, DatumInputName, DatumInputPick, DatumLocus, DatumRecipe,
};
use crate::design::scope_histories::HistoryDraft;
use cadmpeg_core::CodecError;
use cadmpeg_f3d_native::history_records::face_points::VertexPositions;
use cadmpeg_f3d_native::history_records::fast_map::{FastMap, FastSet};
use cadmpeg_f3d_native::history_records::{
    AsmHistoricalFaceSample, AsmHistoricalTopology, AsmHistory, HistoricalFaceSurface,
};
use cadmpeg_f3d_native::records::dimensions::reference_lanes;
use cadmpeg_f3d_native::records::feature::datum_input::{
    DesignDatumEntity, DesignDatumEntityKind, DesignDatumInput,
};
use cadmpeg_f3d_native::records::feature::derived_base::OrderRecords;
use cadmpeg_f3d_native::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use cadmpeg_f3d_native::records::feature::scope_layout::sole;
use cadmpeg_f3d_native::records::recipes::ConstructionRecipeKind;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::{FinitePoint3, UnitVector3};
use cadmpeg_ir::topology::{parallel, Sense};
use std::collections::{BTreeMap, HashMap};

const EPS_DATUM_INPUT_MM: f64 = 1.0e-6;

/// Largest distance, in millimetres, of the centre of a Decal from the plane
/// of its target face, and outside the cylinder of its target face.
const EPS_DECAL_CENTER_MM: f64 = 1.0e-5;

/// Largest depth, as a part of the radius, of the centre of a Decal inside the
/// cylinder of its target face. The centre is assumed to lie on a chord of the
/// display mesh.
const DECAL_CHORD_DEPTH: f64 = 1.0e-2;

pub(crate) const DATUM_INPUT_LINE_SINE: f64 = 4.472_135_953_881_546e-5;

pub(super) struct Found {
    pick: usize,
    history: usize,
    entity: DesignDatumEntity,
    position: Option<FinitePoint3>,
}

#[derive(Clone, Copy)]
enum Sought<'a> {
    Recipe(&'a DatumRecipe),
    Body(&'a DatumBody),
}

pub(super) struct DatumInputJob<'a> {
    pick: usize,
    sought: Sought<'a>,
}

pub(super) fn prepare_datum_inputs<'a>(
    scopes: &[DesignParameterScope],
    picks: &'a [DatumInputPick],
    order_records: OrderRecords<'_>,
    histories: &[AsmHistory],
    scope_histories: &HistoryDraft,
) -> Vec<(usize, usize, DatumInputJob<'a>)> {
    let order = crate::design::features::ordinals(scopes, order_records);
    let features = FeatureStates::new(scopes, &order.positions, histories, scope_histories);
    let mut states = HashMap::new();
    let mut jobs = Vec::new();
    for (position, pick) in picks.iter().enumerate() {
        let sought = match &pick.name {
            DatumInputName::Recipe(recipe) => Sought::Recipe(recipe),
            DatumInputName::Body(body) => Sought::Body(body),
            DatumInputName::Unread
            | DatumInputName::SketchPoint(_)
            | DatumInputName::SketchPlane(_) => continue,
        };
        let states = states.entry(pick.scope).or_insert_with(|| {
            let Some(scope) = scopes.get(pick.scope) else {
                return Vec::new();
            };
            if scope.extrude_prologue().is_some() {
                let input = input_state(scope, histories, scope_histories);
                return input.into_iter().map(|(index, _)| index).collect();
            }
            last_states(features.before(scope))
        });
        for &(history, state) in &*states {
            jobs.push((
                history,
                state,
                DatumInputJob {
                    pick: position,
                    sought,
                },
            ));
        }
    }
    jobs
}

pub(super) fn visit_datum_input_group<'a>(
    histories: &[AsmHistory],
    (history_index, state_index): StateIndex,
    topology: &'a AsmHistoricalTopology,
    jobs: &[&DatumInputJob<'_>],
    recipe_topologies: &mut RecipeTopologyCache<'a>,
    out: &mut Vec<Result<Found, CodecError>>,
) {
    let Some((held, state)) = histories
        .get(history_index)
        .and_then(|held| Some((held, held.states().get(state_index)?)))
    else {
        return;
    };
    let mut queries = TopologyQueryCache::default();
    let positions = VertexPositions::new(topology);
    let mut placed = Vec::new();
    for job in jobs {
        let recipe = match job.sought {
            Sought::Recipe(recipe) if recipe.locus == DatumLocus::Unplaced => recipe,
            Sought::Recipe(_) | Sought::Body(_) => {
                placed.push(job);
                continue;
            }
        };
        let mut names = recipe.references.clone();
        match common_recipe_vertex(&mut names, topology, recipe_topologies, &mut queries) {
            Ok(vertex) => out.extend(vertex.and_then(|slot| {
                let position = positions.position(slot)?;
                Some(Ok(Found {
                    pick: job.pick,
                    history: history_index,
                    entity: DesignDatumEntity {
                        state_id: state.state_id,
                        kind: DesignDatumEntityKind::Vertex,
                        slot,
                        brep_source: historical_brep_source(&held.id).map(str::to_owned),
                        ranked: false,
                    },
                    position: Some(FinitePoint3::new(position)?),
                }))
            })),
            Err(error) => out.push(Err(error)),
        }
    }
    if placed.is_empty() {
        return;
    }
    let surroundings = Surroundings::new(topology);
    for job in placed {
        let selected = match job.sought {
            Sought::Recipe(recipe) => surroundings.select(recipe, recipe_topologies),
            Sought::Body(body) => surroundings.select_of_body(body, recipe_topologies),
        };
        match selected {
            Ok(Some((kind, slot, ranked))) => out.push(Ok(Found {
                pick: job.pick,
                history: history_index,
                entity: DesignDatumEntity {
                    state_id: state.state_id,
                    kind,
                    slot,
                    brep_source: historical_brep_source(&held.id).map(str::to_owned),
                    ranked,
                },
                position: None,
            })),
            Ok(None) => {}
            Err(error) => out.push(Err(error)),
        }
    }
}

pub(super) fn finish_datum_inputs(
    picks: Vec<DatumInputPick>,
    results: impl IntoIterator<Item = Result<Found, CodecError>>,
    scopes: &mut [DesignParameterScope],
    (histories, model_blobs): (&[AsmHistory], &[String]),
) -> Result<(), CodecError> {
    let mut found = BTreeMap::<usize, BTreeMap<usize, _>>::new();
    for result in results {
        let Found {
            pick,
            history,
            entity,
            position,
        } = result?;
        let entities = found.entry(pick).or_default();
        entities.insert(history, (entity, position));
    }
    for (position, pick) in picks.into_iter().enumerate() {
        let entity = found
            .remove(&position)
            .filter(|entities| entities.len() == 1)
            .and_then(|entities| entities.into_iter().next());
        let (point_native_id, sketch_scope_record_index) = match pick.name {
            DatumInputName::SketchPoint(id) => (Some(id), None),
            DatumInputName::SketchPlane(sketch) => (None, Some(sketch)),
            DatumInputName::Unread | DatumInputName::Recipe(_) | DatumInputName::Body(_) => {
                (None, None)
            }
        };
        let Some(scope) = scopes.get_mut(pick.scope) else {
            continue;
        };
        let frame = matches!(
            scope.kind(),
            DesignFeatureKind::JointOrigin | DesignFeatureKind::CoordinateSystem
        );
        let decal = matches!(scope.kind(), DesignFeatureKind::Decal);
        let entity = entity.filter(|(history, _)| {
            !decal
                || histories
                    .get(*history)
                    .is_some_and(|history| in_model(history, model_blobs))
        });
        let (entity, position) = match entity {
            Some((_, (entity, position))) => (Some(entity), position),
            None => (None, None),
        };
        let limit = scope.extrude_prologue().is_some();
        let in_sketch = point_native_id.is_some() || sketch_scope_record_index.is_some();
        if frame || limit || entity.is_some() || in_sketch {
            scope.datum_inputs.push(DesignDatumInput {
                record_index: pick.record_index,
                entity,
                point_native_id,
                sketch_scope_record_index,
                position,
            });
        }
    }
    Ok(())
}

/// Whether a slot of `history` can name an entity of the model. An entity or a
/// history can lack the name of its blob, so a slot of a blob outside the model
/// would select an entity of the model.
fn in_model(history: &AsmHistory, model_blobs: &[String]) -> bool {
    let entry = history_stream(&history.id);
    let blob = entry.as_deref().and_then(|entry| entry.rsplit('/').next());
    blob.is_some_and(|blob| model_blobs.iter().any(|model| model == blob))
}

#[cfg(test)]
pub(crate) fn bind(
    scopes: &mut [DesignParameterScope],
    picks: Vec<DatumInputPick>,
    order_records: OrderRecords<'_>,
    histories: &[AsmHistory],
    scope_histories: &HistoryDraft,
    model_blobs: &[String],
) -> Result<(), CodecError> {
    let jobs = prepare_datum_inputs(scopes, &picks, order_records, histories, scope_histories);
    let batches = visit_histories_with_topology(
        histories,
        jobs,
        true,
        |histories, history, state, topology, group, out: &mut Vec<Result<Found, CodecError>>| {
            let refs: Vec<&DatumInputJob<'_>> = group.iter().collect();
            let mut names = RecipeTopologyCache::default();
            visit_datum_input_group(
                histories,
                (history, state),
                topology,
                &refs,
                &mut names,
                out,
            );
        },
    );
    finish_datum_inputs(
        picks,
        batches.into_iter().flatten(),
        scopes,
        (histories, model_blobs),
    )
}

struct Surroundings<'a> {
    topology: &'a AsmHistoricalTopology,
    boundaries: BoundaryEdges,
    edge_faces: FastMap<i64, Vec<i64>>,
    vertex_faces: FastMap<i64, Vec<i64>>,
    ends: EdgeEndpoints,
    vertices: VertexPositions,
    samples: FastMap<i64, &'a AsmHistoricalFaceSample>,
}

impl<'a> Surroundings<'a> {
    fn new(topology: &'a AsmHistoricalTopology) -> Self {
        let boundaries = BoundaryEdges::new(topology);
        let ends = endpoint_index(topology);
        let mut edge_faces = FastMap::<i64, Vec<i64>>::default();
        let mut vertex_faces = FastMap::<i64, Vec<i64>>::default();
        for (face, edges) in boundaries.iter() {
            for edge in edges {
                edge_faces.entry(*edge).or_default().push(face);
                for vertex in ends.get(edge).copied().flatten().into_iter().flatten() {
                    vertex_faces.entry(vertex).or_default().push(face);
                }
            }
        }
        for faces in edge_faces.values_mut() {
            faces.sort_unstable();
            faces.dedup();
        }
        for faces in vertex_faces.values_mut() {
            faces.sort_unstable();
            faces.dedup();
        }
        let mut samples = FastMap::default();
        for sample in &topology.face_samples {
            samples.entry(sample.face).or_insert(sample);
        }
        Self {
            topology,
            boundaries,
            edge_faces,
            vertex_faces,
            ends,
            vertices: VertexPositions::new(topology),
            samples,
        }
    }

    fn select(
        &self,
        recipe: &DatumRecipe,
        recipe_topologies: &mut RecipeTopologyCache<'a>,
    ) -> Result<Option<(DesignDatumEntityKind, i64, bool)>, CodecError> {
        let mut references = recipe.references.clone();
        for reference in &mut references {
            bind_historical_recipe_reference_candidates(
                reference,
                self.topology,
                recipe_topologies,
            )?;
        }
        let centered = matches!(recipe.locus, DatumLocus::Center(_));
        let lanes = reference_lanes(&references)
            .into_iter()
            .map(|lane| {
                lane.iter()
                    .filter(|reference| centered || reference.design_reference >= 0)
                    .flat_map(|reference| &reference.candidate_faces)
                    .filter_map(|face| stable_ref(face.as_str()))
                    .filter(|face| self.boundaries.contains(*face))
                    .collect::<FastSet<_>>()
            })
            .collect::<Vec<_>>();
        let (kind, named, neighbors) = match recipe.kind {
            ConstructionRecipeKind::Face | ConstructionRecipeKind::BoundedFace => (
                DesignDatumEntityKind::Face,
                lanes.first().cloned().unwrap_or_default(),
                lanes.get(1..).unwrap_or_default(),
            ),
            ConstructionRecipeKind::Edge => (
                DesignDatumEntityKind::Edge,
                self.edges(&lanes),
                lanes.as_slice(),
            ),
            ConstructionRecipeKind::Vertex => (
                DesignDatumEntityKind::Vertex,
                self.vertices(&lanes),
                lanes.as_slice(),
            ),
            ConstructionRecipeKind::Body => return Ok(None),
        };
        let mut agreeing = named
            .iter()
            .copied()
            .filter(|&slot| self.agrees(kind, slot, recipe.locus))
            .collect::<Vec<_>>();
        let mut by_name = false;
        if let DatumLocus::Facing {
            point,
            normal,
            sole,
        } = recipe.locus
        {
            if agreeing.is_empty() && kind == DesignDatumEntityKind::Face {
                by_name = true;
                agreeing = named
                    .iter()
                    .copied()
                    .filter(|&face| !sole || self.faces(face, point, normal).is_none())
                    .collect();
            }
        }
        if let [slot] = agreeing.as_slice() {
            let unchecked = by_name
                || kind == DesignDatumEntityKind::Edge
                    && named
                        .iter()
                        .any(|&edge| self.edge_is_unchecked(edge, recipe.locus));
            return Ok(Some((kind, *slot, unchecked)));
        }
        if centered {
            return Ok(None);
        }
        let ranks = agreeing
            .iter()
            .map(|&slot| {
                let around = self.around(kind, slot);
                neighbors
                    .iter()
                    .filter(|lane| !lane.is_disjoint(&around))
                    .count()
            })
            .collect::<Vec<_>>();
        let Some(best) = ranks.iter().copied().max() else {
            return Ok(None);
        };
        let mut leading = agreeing
            .iter()
            .zip(&ranks)
            .filter(|(_, rank)| **rank == best);
        let leader = leading.next().map(|(slot, _)| *slot);
        Ok(leader
            .filter(|_| leading.next().is_none())
            .map(|slot| (kind, slot, true)))
    }

    fn select_of_body(
        &self,
        body: &DatumBody,
        recipe_topologies: &mut RecipeTopologyCache<'a>,
    ) -> Result<Option<(DesignDatumEntityKind, i64, bool)>, CodecError> {
        let mut named = FastSet::default();
        for reference in &body.design_references {
            let faces = historical_recipe_faces(
                *reference,
                self.topology,
                recipe_topologies,
                ReferenceJoin::Plain,
            )?;
            named.extend(faces.iter().filter_map(|face| stable_ref(face.as_str())));
        }
        let mut agreeing = named
            .into_iter()
            .filter(|face| self.boundaries.contains(*face))
            .filter(|&face| self.face_agrees(face, body.locus));
        let face = agreeing.next().filter(|_| agreeing.next().is_none());
        Ok(face.map(|face| (DesignDatumEntityKind::Face, face, false)))
    }

    /// Whether the plane or the cylinder of `face` passes through the centre
    /// `point` of a Decal with its outward normal there along `normal`. `None`
    /// for a face on another surface.
    fn faces(&self, face: i64, point: Point3, normal: UnitVector3) -> Option<bool> {
        let sample = *self.samples.get(&face)?;
        let depth = match &sample.surface {
            HistoricalFaceSurface::Plane(_) => EPS_DECAL_CENTER_MM,
            HistoricalFaceSurface::Cylinder(cylinder) => {
                cylinder.radius().get() * DECAL_CHORD_DEPTH
            }
            _ => return None,
        };
        let surface = sample.surface.to_solved();
        Some(
            surface
                .signed_distance(point)
                .is_some_and(|distance| (-depth..=EPS_DECAL_CENTER_MM).contains(&distance))
                && surface.normal_at(point).is_some_and(|away| {
                    parallel::directions(outward(sample, away), normal, DATUM_INPUT_LINE_SINE)
                        == Some(Sense::Forward)
                }),
        )
    }

    fn edges(&self, lanes: &[FastSet<i64>]) -> FastSet<i64> {
        let named = lanes.iter().flatten().copied().collect::<FastSet<_>>();
        named
            .iter()
            .filter_map(|face| self.boundaries.get(*face))
            .flatten()
            .copied()
            .filter(|edge| {
                self.edge_faces
                    .get(edge)
                    .is_some_and(|faces| faces.iter().all(|face| named.contains(face)))
            })
            .collect()
    }

    fn vertices(&self, lanes: &[FastSet<i64>]) -> FastSet<i64> {
        let lanes = lanes
            .iter()
            .filter(|lane| !lane.is_empty())
            .collect::<Vec<_>>();
        if lanes.is_empty() {
            return FastSet::default();
        }
        self.vertex_faces
            .iter()
            .filter(|(_, faces)| {
                lanes
                    .iter()
                    .all(|lane| faces.iter().any(|face| lane.contains(face)))
            })
            .map(|(vertex, _)| *vertex)
            .collect()
    }

    fn around(&self, kind: DesignDatumEntityKind, slot: i64) -> FastSet<i64> {
        let at_edge = |edge: &i64| self.edge_faces.get(edge).into_iter().flatten().copied();
        let at_vertex = |vertex: i64| {
            self.vertex_faces
                .get(&vertex)
                .into_iter()
                .flatten()
                .copied()
        };
        match kind {
            DesignDatumEntityKind::Face => self
                .boundaries
                .get(slot)
                .into_iter()
                .flatten()
                .flat_map(at_edge)
                .filter(|face| *face != slot)
                .collect(),
            DesignDatumEntityKind::Edge => {
                let ends = self.ends.get(&slot).copied().flatten();
                at_edge(&slot)
                    .chain(ends.into_iter().flatten().flat_map(at_vertex))
                    .collect()
            }
            DesignDatumEntityKind::Vertex => at_vertex(slot).collect(),
        }
    }

    fn agrees(&self, kind: DesignDatumEntityKind, slot: i64, locus: DatumLocus) -> bool {
        match kind {
            DesignDatumEntityKind::Face => self.face_agrees(slot, locus),
            DesignDatumEntityKind::Edge => self.edge_agrees(slot, locus),
            DesignDatumEntityKind::Vertex => {
                matches!(locus, DatumLocus::Point(point)
                    if self.vertices.position(slot)
                        .is_some_and(|vertex| vertex.distance(point) <= EPS_DATUM_INPUT_MM))
            }
        }
    }

    fn face_agrees(&self, face: i64, locus: DatumLocus) -> bool {
        if let DatumLocus::Facing { point, normal, .. } = locus {
            return self.faces(face, point, normal) == Some(true);
        }
        if let DatumLocus::Center(point) = locus {
            return self
                .round_center(face)
                .is_some_and(|center| center.distance(point) <= EPS_DATUM_INPUT_MM);
        }
        let Some(surface) = surface_of_face(self.topology, face) else {
            return false;
        };
        let plane = plane_of_surface(self.topology, surface)
            .and_then(|plane| Some((plane.origin, plane.normal.unit()?)));
        let holds = |point: Point3| {
            plane.is_some_and(|(origin, normal)| {
                cadmpeg_ir::design::sketch_measure::Straight::new(
                    Vector3::new(origin.x, origin.y, origin.z),
                    normal,
                )
                .along(Vector3::new(point.x, point.y, point.z))
                .abs()
                    <= EPS_DATUM_INPUT_MM
            })
        };
        let normal_to = |point, direction: Vector3| {
            holds(point)
                && plane
                    .and_then(|(_, normal)| {
                        parallel::directions(
                            UnitVector3::normalized(normal)?,
                            UnitVector3::normalized(direction)?,
                            DATUM_INPUT_LINE_SINE,
                        )
                    })
                    .is_some()
        };
        let on_line = |point, direction: Vector3| {
            holds(point)
                && plane
                    .zip(direction.unit())
                    .is_some_and(|((_, normal), direction)| {
                        normal.dot(direction).abs() <= DATUM_INPUT_LINE_SINE
                    })
                || sole(
                    self.topology
                        .surface_axes
                        .iter()
                        .filter(|axis| axis.surface == surface),
                )
                .is_some_and(|axis| same_line((axis.origin, axis.direction), (point, direction)))
        };
        match locus {
            DatumLocus::Point(point) => holds(point),
            DatumLocus::Line(point, direction) => on_line(point, direction),
            DatumLocus::Normal(point, direction) => normal_to(point, direction),
            DatumLocus::Axis(point, direction) => {
                normal_to(point, direction) || on_line(point, direction)
            }
            DatumLocus::Center(_) | DatumLocus::Facing { .. } | DatumLocus::Unplaced => false,
        }
    }

    /// The centre of the torus or the sphere of `face`.
    fn round_center(&self, face: i64) -> Option<Point3> {
        match &self.samples.get(&face)?.surface {
            HistoricalFaceSurface::Sphere(sphere) => Some(sphere.center().get()),
            HistoricalFaceSurface::Torus(torus) => Some(torus.center().get()),
            HistoricalFaceSurface::Plane(_)
            | HistoricalFaceSurface::Cylinder(_)
            | HistoricalFaceSurface::Cone(_)
            | HistoricalFaceSurface::Nurbs(_) => None,
        }
    }

    fn edge_agrees(&self, edge: i64, locus: DatumLocus) -> bool {
        let straight = self.straight_edge(edge);
        match locus {
            DatumLocus::Point(point) => {
                straight.is_some_and(|(origin, direction)| line_holds(origin, direction, point))
                    || self
                        .center(edge)
                        .is_some_and(|center| center.distance(point) <= EPS_DATUM_INPUT_MM)
            }
            DatumLocus::Line(point, direction) | DatumLocus::Axis(point, direction) => {
                straight.is_some_and(|line| same_line(line, (point, direction)))
            }
            DatumLocus::Normal(..)
            | DatumLocus::Center(_)
            | DatumLocus::Facing { .. }
            | DatumLocus::Unplaced => false,
        }
    }

    fn edge_is_unchecked(&self, edge: i64, locus: DatumLocus) -> bool {
        matches!(locus, DatumLocus::Point(_))
            && self.straight_edge(edge).is_none()
            && !self.edge_agrees(edge, locus)
    }

    fn straight_edge(&self, edge: i64) -> Option<(Point3, Vector3)> {
        let [start, end] = self.vertices.edge_ends(edge)?;
        let direction = end.vector_from(start).unit()?;
        let interior = self
            .topology
            .edge_samples
            .iter()
            .find(|sample| sample.edge == edge)?
            .interior;
        line_holds(start, direction, interior).then_some((start, direction))
    }

    fn center(&self, edge: i64) -> Option<Point3> {
        let curve = self
            .topology
            .edge_curves
            .iter()
            .find(|binding| binding.entity == edge)?
            .carrier?;
        self.topology
            .curve_axes
            .iter()
            .find(|axis| axis.curve == curve)
            .map(|axis| axis.origin)
    }
}

fn line_holds(origin: Point3, direction: Vector3, point: Point3) -> bool {
    cadmpeg_ir::design::sketch_measure::Straight::new(
        Vector3::new(origin.x, origin.y, origin.z),
        direction,
    )
    .distance(Vector3::new(point.x, point.y, point.z))
        <= EPS_DATUM_INPUT_MM
}

fn same_line(left: (Point3, Vector3), right: (Point3, Vector3)) -> bool {
    let line = |(origin, direction)| Some((origin, UnitVector3::normalized(direction)?));
    line(left)
        .zip(line(right))
        .and_then(|(left, right)| parallel::lines(left, right, DATUM_INPUT_LINE_SINE))
        .is_some_and(|(_, distance)| distance <= EPS_DATUM_INPUT_MM)
}

#[cfg(test)]
mod tests;
