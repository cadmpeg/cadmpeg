// SPDX-License-Identifier: Apache-2.0
//! The entities that the inputs of datum features name in their input states.

#[cfg(test)]
use super::binding_histories::{visit_histories_with_topology, BindingHistories};
use super::body_closures::stable_ref;
use super::face_operand_history::bind_historical_recipe_reference_candidates;
use super::face_resolution::historical_brep_source;
use super::recipe_index::RecipeTopologyCache;
use super::topology_cache::{endpoint_index, BoundaryEdges, EdgeEndpoints};
use super::vertex_recipes::unique_historical_vertex_position;
use crate::design::decode::operands::datum_inputs::{
    DatumInputName, DatumInputPick, DatumLocus, DatumRecipe,
};
use crate::history_records::states::StateLookup;
use crate::history_records::{AsmHistoricalTopology, AsmHistory};
use crate::ids::{native_stream, DEFAULT_STREAM};
use crate::records::dimensions::reference_lanes;
use crate::records::entity_header::DesignFeatureTimeline;
use crate::records::feature::datum_input::{
    DesignDatumEntity, DesignDatumEntityKind, DesignDatumInput,
};
use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use crate::records::recipes::ConstructionRecipeKind;
use cadmpeg_core::CodecError;
use cadmpeg_ir::geometry::parallel;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::units::UnitVector3;
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// Largest distance, in millimetres, between the stored geometry of a datum
/// and an entity that one of its inputs selects.
const EPS_DATUM_INPUT_MM: f64 = 1.0e-6;

/// Largest deviation of the cosine between the direction of a datum and that
/// of an entity that one of its inputs selects from its exact value.
const EPS_DATUM_INPUT_AXIS: f64 = 1.0e-9;

/// The sine of the angle whose cosine is `1 - EPS_DATUM_INPUT_AXIS`.
const DATUM_INPUT_LINE_SINE: f64 = 4.472_135_953_881_546e-5;

/// The entity that a recipe selects, by history.
pub(super) struct Found {
    pick: usize,
    history: usize,
    entity: DesignDatumEntity,
}

pub(super) struct DatumInputJob<'a> {
    pick: usize,
    recipe: &'a DatumRecipe,
}

pub(super) fn prepare_datum_inputs<'a>(
    scopes: &[DesignParameterScope],
    picks: &'a [DatumInputPick],
    timelines: &[DesignFeatureTimeline],
    histories: &[AsmHistory],
    scope_histories: &HashMap<String, String>,
) -> Vec<(usize, usize, DatumInputJob<'a>)> {
    let states = input_states(scopes, picks, timelines, histories, scope_histories);
    let mut jobs = Vec::new();
    for (position, pick) in picks.iter().enumerate() {
        let DatumInputName::Recipe(recipe) = &pick.name else {
            continue;
        };
        for (&history, &state) in states.get(&pick.scope).into_iter().flatten() {
            jobs.push((
                history,
                state,
                DatumInputJob {
                    pick: position,
                    recipe,
                },
            ));
        }
    }
    jobs
}

pub(super) fn visit_datum_input_group(
    histories: &[AsmHistory],
    history_index: usize,
    state_index: usize,
    topology: &AsmHistoricalTopology,
    jobs: &[&DatumInputJob<'_>],
    out: &mut Vec<Result<Found, CodecError>>,
) {
    let Some((held, state)) = histories
        .get(history_index)
        .and_then(|held| Some((held, held.states().get(state_index)?)))
    else {
        return;
    };
    let surroundings = Surroundings::new(topology);
    let mut recipe_topologies = RecipeTopologyCache::default();
    for job in jobs {
        match surroundings.select(job.recipe, &mut recipe_topologies) {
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
) -> Result<(), CodecError> {
    let mut found = BTreeMap::<usize, BTreeMap<usize, DesignDatumEntity>>::new();
    for result in results {
        let Found {
            pick,
            history,
            entity,
        } = result?;
        found.entry(pick).or_default().insert(history, entity);
    }
    for (position, pick) in picks.into_iter().enumerate() {
        let entity = found
            .remove(&position)
            .filter(|entities| entities.len() == 1)
            .and_then(|entities| entities.into_values().next());
        let point_native_id = match pick.name {
            DatumInputName::SketchPoint(id) => Some(id),
            DatumInputName::Unread | DatumInputName::Recipe(_) => None,
        };
        let Some(scope) = scopes.get_mut(pick.scope) else {
            continue;
        };
        let frame = matches!(
            scope.kind(),
            DesignFeatureKind::JointOrigin | DesignFeatureKind::CoordinateSystem
        );
        if frame || entity.is_some() || point_native_id.is_some() {
            scope.datum_inputs.push(DesignDatumInput {
                record_index: pick.record_index,
                entity,
                point_native_id,
            });
        }
    }
    Ok(())
}

/// State what each of `picks` selects on its scope. A pick selects an entity
/// where the input state of one history alone holds one that agrees. The
/// inputs of a coordinate frame are stated whether or not they select one.
#[cfg(test)]
pub(crate) fn bind(
    scopes: &mut [DesignParameterScope],
    picks: Vec<DatumInputPick>,
    timelines: &[DesignFeatureTimeline],
    histories: &[AsmHistory],
    scope_histories: &HashMap<String, String>,
) -> Result<(), CodecError> {
    let jobs = prepare_datum_inputs(scopes, &picks, timelines, histories, scope_histories);
    let batches = visit_histories_with_topology(
        BindingHistories::Shared(histories),
        jobs,
        true,
        |histories, history, state, topology, group, out: &mut Vec<Result<Found, CodecError>>| {
            let refs: Vec<&DatumInputJob<'_>> = group.iter().collect();
            visit_datum_input_group(histories, history, state, topology, &refs, out);
        },
    );
    finish_datum_inputs(picks, batches.into_iter().flatten(), scopes)
}

/// By scope of `picks` and by history, the last state that a feature before
/// the scope in authored order leaves.
fn input_states(
    scopes: &[DesignParameterScope],
    picks: &[DatumInputPick],
    timelines: &[DesignFeatureTimeline],
    histories: &[AsmHistory],
    scope_histories: &HashMap<String, String>,
) -> HashMap<usize, BTreeMap<usize, usize>> {
    let ordinals = crate::design::features::ordinals(scopes, timelines).positions;
    let lookup = StateLookup::new(histories);
    let result = |scope: &DesignParameterScope| {
        let id = scope.history_state_id()?;
        let history = match scope_histories.get(&scope.id) {
            Some(bound) => lookup.named(bound)?,
            None => {
                let &[history] = lookup.candidates(id, None).as_slice() else {
                    return None;
                };
                history
            }
        };
        Some((history, lookup.state(history, id)?))
    };
    let stream = |scope: &DesignParameterScope| {
        native_stream(&scope.id)
            .unwrap_or(DEFAULT_STREAM)
            .to_owned()
    };
    let ordinal = |scope: &DesignParameterScope| {
        let stream = native_stream(&scope.id).unwrap_or(DEFAULT_STREAM);
        ordinals.get(&(stream, scope.record_index)).copied()
    };
    let mut results = HashMap::<String, BTreeMap<u64, (usize, usize)>>::new();
    for scope in scopes {
        if let (Some(ordinal), Some(index)) = (ordinal(scope), result(scope)) {
            results
                .entry(stream(scope))
                .or_default()
                .insert(ordinal, index);
        }
    }
    let mut states = HashMap::new();
    for pick in picks {
        let Some(scope) = scopes.get(pick.scope) else {
            continue;
        };
        if states.contains_key(&pick.scope) {
            continue;
        }
        let mut before = BTreeMap::new();
        if let (Some(ordinal), Some(results)) = (ordinal(scope), results.get(&stream(scope))) {
            for &(history, state) in results.range(..ordinal).rev().map(|(_, index)| index) {
                before.entry(history).or_insert(state);
            }
        }
        states.insert(pick.scope, before);
    }
    states
}

/// The incidence of the faces, edges and vertices of one state.
struct Surroundings<'a> {
    topology: &'a AsmHistoricalTopology,
    boundaries: BoundaryEdges,
    edge_faces: HashMap<i64, BTreeSet<i64>>,
    vertex_faces: HashMap<i64, BTreeSet<i64>>,
    ends: EdgeEndpoints,
}

impl<'a> Surroundings<'a> {
    fn new(topology: &'a AsmHistoricalTopology) -> Self {
        let boundaries = BoundaryEdges::new(topology);
        let ends = endpoint_index(topology);
        let mut edge_faces = HashMap::<i64, BTreeSet<i64>>::new();
        let mut vertex_faces = HashMap::<i64, BTreeSet<i64>>::new();
        for (face, edges) in boundaries.iter() {
            for edge in edges {
                edge_faces.entry(*edge).or_default().insert(face);
                for vertex in ends.get(edge).copied().flatten().into_iter().flatten() {
                    vertex_faces.entry(vertex).or_default().insert(face);
                }
            }
        }
        Self {
            topology,
            boundaries,
            edge_faces,
            vertex_faces,
            ends,
        }
    }

    /// The one entity that `recipe` names and that agrees with its locus, and
    /// whether others agree or cannot be compared with the locus.
    ///
    /// A face carries a name of the first prefix operand. Every face at an edge
    /// carries a name, and each operand that names a face of the state names a
    /// face at a vertex. Of several that agree, the one with the most operands
    /// that name a face around it is selected. The first operand of a face
    /// recipe names the pieces of the face itself and does not count.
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
        let lanes = reference_lanes(&references)
            .into_iter()
            .map(|lane| {
                lane.iter()
                    .filter(|reference| reference.design_reference >= 0)
                    .flat_map(|reference| &reference.candidate_faces)
                    .filter_map(|face| stable_ref(face.as_str()))
                    .filter(|face| self.boundaries.contains(*face))
                    .collect::<BTreeSet<_>>()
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
        let agreeing = named
            .iter()
            .copied()
            .filter(|&slot| self.agrees(kind, slot, recipe.locus))
            .collect::<Vec<_>>();
        if let [slot] = agreeing.as_slice() {
            let unchecked = kind == DesignDatumEntityKind::Edge
                && named
                    .iter()
                    .any(|&edge| self.edge_is_unchecked(edge, recipe.locus));
            return Ok(Some((kind, *slot, unchecked)));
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

    /// The edges whose every face carries a name of `lanes`.
    fn edges(&self, lanes: &[BTreeSet<i64>]) -> BTreeSet<i64> {
        let named = lanes.iter().flatten().copied().collect::<BTreeSet<_>>();
        named
            .iter()
            .filter_map(|face| self.boundaries.get(*face))
            .flatten()
            .copied()
            .filter(|edge| {
                self.edge_faces
                    .get(edge)
                    .is_some_and(|faces| faces.is_subset(&named))
            })
            .collect()
    }

    /// The vertices at which each of `lanes` that names a face of the state
    /// names one of the faces.
    fn vertices(&self, lanes: &[BTreeSet<i64>]) -> BTreeSet<i64> {
        let lanes = lanes
            .iter()
            .filter(|lane| !lane.is_empty())
            .collect::<Vec<_>>();
        if lanes.is_empty() {
            return BTreeSet::new();
        }
        self.vertex_faces
            .iter()
            .filter(|(_, faces)| lanes.iter().all(|lane| !lane.is_disjoint(faces)))
            .map(|(vertex, _)| *vertex)
            .collect()
    }

    /// The faces next to a face or a vertex, or at an edge and its ends.
    fn around(&self, kind: DesignDatumEntityKind, slot: i64) -> BTreeSet<i64> {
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
                    if unique_historical_vertex_position(slot, self.topology)
                        .is_some_and(|vertex| vertex.distance(point) <= EPS_DATUM_INPUT_MM))
            }
        }
    }

    fn face_agrees(&self, face: i64, locus: DatumLocus) -> bool {
        let Some(surface) = self
            .topology
            .face_surfaces
            .iter()
            .find(|binding| binding.entity == face)
            .map(|binding| binding.carrier)
        else {
            return false;
        };
        let plane = self
            .topology
            .surface_planes
            .iter()
            .find(|plane| plane.surface == surface)
            .and_then(|plane| Some((plane.origin, plane.normal.unit()?)));
        let holds = |point: Point3| {
            plane.is_some_and(|(origin, normal)| {
                point.vector_from(origin).dot(normal).abs() <= EPS_DATUM_INPUT_MM
            })
        };
        let along = |direction: Vector3, cosine: f64| {
            plane
                .zip(direction.unit())
                .is_some_and(|((_, normal), direction)| {
                    (normal.dot(direction).abs() - cosine).abs() <= EPS_DATUM_INPUT_AXIS
                })
        };
        let normal_to = |point, direction| holds(point) && along(direction, 1.0);
        let on_line = |point, direction| {
            holds(point) && along(direction, 0.0)
                || self
                    .topology
                    .surface_axes
                    .iter()
                    .find(|axis| axis.surface == surface)
                    .is_some_and(|axis| {
                        same_line((axis.origin, axis.direction), (point, direction))
                    })
        };
        match locus {
            DatumLocus::Point(point) => holds(point),
            DatumLocus::Line(point, direction) => on_line(point, direction),
            DatumLocus::Normal(point, direction) => normal_to(point, direction),
            DatumLocus::Axis(point, direction) => {
                normal_to(point, direction) || on_line(point, direction)
            }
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
            DatumLocus::Normal(..) => false,
        }
    }

    /// Whether `edge` can hold the point of `locus` on a curve that
    /// [`Self::edge_agrees`] does not evaluate.
    fn edge_is_unchecked(&self, edge: i64, locus: DatumLocus) -> bool {
        matches!(locus, DatumLocus::Point(_))
            && self.straight_edge(edge).is_none()
            && !self.edge_agrees(edge, locus)
    }

    /// The start of a straight edge and its direction.
    fn straight_edge(&self, edge: i64) -> Option<(Point3, Vector3)> {
        let [start, end] = self
            .ends
            .get(&edge)
            .copied()
            .flatten()?
            .map(|vertex| unique_historical_vertex_position(vertex, self.topology));
        let (start, end) = (start?, end?);
        let direction = end.vector_from(start).unit()?;
        let interior = self
            .topology
            .edge_samples
            .iter()
            .find(|sample| sample.edge == edge)?
            .interior;
        line_holds(start, direction, interior).then_some((start, direction))
    }

    /// The centre of the circle or ellipse of an edge, or a point of its line.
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

/// Whether the line through `origin` along the unit `direction` holds `point`.
fn line_holds(origin: Point3, direction: Vector3, point: Point3) -> bool {
    point.vector_from(origin).cross(direction).norm() <= EPS_DATUM_INPUT_MM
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
