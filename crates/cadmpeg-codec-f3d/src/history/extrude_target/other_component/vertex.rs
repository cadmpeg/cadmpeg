// SPDX-License-Identifier: Apache-2.0
//! Bind the Extrude terminations that select a vertex in another occurrence.

use std::collections::HashMap;

use cadmpeg_core::CodecError;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::scalar::FiniteReal;

use super::{exact_plane, profile_frame, selects_for, sole, Inputs};
use crate::design::decode::operands::limit_places::LimitPlaces;
use crate::design::extrude_travel::{TravelEnd, TravelSides, TravelStart};
use crate::design::extrusions::Extrusion;
use crate::design::feature_project::scope_order::ScopeOrder;
use crate::history::brep_source::historical_brep_source;
use crate::history::face_selections::extrude_selection_state;
use crate::history::recipe_index::RecipeTopologyCache;
use crate::history::topology_cache::TopologyQueryCache;
use crate::history::vertex_recipes::common_recipe_vertex;
use cadmpeg_f3d_native::history_records::face_points::VertexPositions;
use cadmpeg_f3d_native::records::dimensions::DesignRecipeReference;
use cadmpeg_f3d_native::records::feature::extrude::limit_face::DesignExtrudeLimitVertex;
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
use cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup;
use cadmpeg_f3d_native::records::topology::face::DesignFaceOperand;

/// The names of the vertex recipe of each termination group.
pub(crate) type VertexNames = HashMap<String, Vec<DesignRecipeReference>>;

pub(crate) type LimitVertices = Vec<(String, DesignExtrudeLimitVertex)>;

/// An Extrude, and the end of its other side where it has two.
type Travelled<'a> = (&'a Extrusion<'a>, Option<&'a TravelEnd>);

/// The vertex in another occurrence that each termination group of
/// `extrusions` selects, where a new face of the Extrude lies in the plane
/// through it, moved by the stored offset to one side.
pub(crate) fn bind(
    extrusions: &[Extrusion<'_>],
    operands: &[DesignFaceOperand],
    names: &VertexNames,
    inputs: &Inputs<'_>,
) -> Result<LimitVertices, CodecError> {
    let mut found = Vec::new();
    if names.is_empty() {
        return Ok(found);
    }
    let ordinals = crate::design::features::ordinals(inputs.scopes, inputs.order);
    for extrusion in extrusions {
        let ends = match &extrusion.travel.sides {
            TravelSides::One(end) => [Some((end, None)), None],
            TravelSides::Two(first, second) => {
                [Some((first, Some(second))), Some((second, Some(first)))]
            }
            TravelSides::Symmetric(_) | TravelSides::Unread => [None, None],
        };
        for (end, other) in ends.into_iter().flatten() {
            let TravelEnd::Faces {
                group,
                offset: Some(offset),
            } = end
            else {
                continue;
            };
            let (Some(names), Some(places), Some(group)) = (
                names.get(group),
                inputs.places.get(group),
                sole(inputs.groups.iter().filter(|held| held.id == *group)),
            ) else {
                continue;
            };
            let limit = (group, places, *offset);
            let vertex = inputs.vertex((extrusion, other), operands, limit, names, &ordinals)?;
            if let Some(vertex) = vertex {
                found.push((extrusion.scope.id.clone(), vertex));
            }
        }
    }
    Ok(found)
}

pub(crate) fn state(scopes: &mut [DesignParameterScope], vertices: LimitVertices) {
    crate::history::extrude_target::apply_extrude_state(scopes, vertices, |extrude, vertex| {
        extrude.extrude_limit_vertices.push(vertex);
    });
}

impl Inputs<'_> {
    fn vertex(
        &self,
        (extrusion, other): Travelled<'_>,
        operands: &[DesignFaceOperand],
        (group, places, offset): (&DesignConstructionOperandGroup, &LimitPlaces, f64),
        names: &[DesignRecipeReference],
        ordinals: &ScopeOrder<'_>,
    ) -> Result<Option<DesignExtrudeLimitVertex>, CodecError> {
        let [member] = group.members() else {
            return Ok(None);
        };
        let entered = if places.same_component() {
            extrude_selection_state(
                extrusion.scope,
                self.scope_histories.of(&extrusion.scope.id),
                self.histories,
            )
            .map(|state| {
                let history = &self.histories[state.history];
                (history, &history.states()[state.previous])
            })
        } else {
            self.entered(extrusion.scope, places, ordinals)
        };
        let Some((history, state)) = entered else {
            return Ok(None);
        };
        let Some((brep_source, topology)) =
            historical_brep_source(&history.id).zip(history.topology(state))
        else {
            return Ok(None);
        };
        let shared_state = self.state_indexes.map(|store| store.get(history, state));
        let mut names = names.to_vec();
        let mut recipes = match &shared_state {
            Some(shared) => RecipeTopologyCache::with_state(std::sync::Arc::clone(shared)),
            None => RecipeTopologyCache::default(),
        };
        let mut queries = match shared_state {
            Some(shared) => TopologyQueryCache::with_state(shared),
            None => TopologyQueryCache::default(),
        };
        let slot = common_recipe_vertex(&mut names, &topology, &mut recipes, &mut queries)?;
        let read = || {
            let slot = slot?;
            let position = VertexPositions::new(&topology).position(slot)?;
            Some(DesignExtrudeLimitVertex {
                group_record_index: group.record_index,
                record_index: member.value,
                own: places.own.place.clone(),
                target: places.target.place.clone(),
                brep_source: brep_source.to_owned(),
                state_id: state.state_id,
                slot,
                position: FinitePoint3::new(position)?,
                height: self.new_plane_beside(
                    (extrusion, other),
                    operands,
                    places,
                    (position, offset),
                )?,
            })
        };
        Ok(read())
    }

    /// The height along the profile normal of the new plane across the travel
    /// of `extrusion` that lies at the distance `offset` from a point of the
    /// target of `places`. There is none where such planes lie on both sides. A
    /// plane at the start or at the distance of the other side is none. A
    /// nonzero offset has two sides, so it needs the places of both.
    fn new_plane_beside(
        &self,
        (extrusion, other): Travelled<'_>,
        operands: &[DesignFaceOperand],
        places: &LimitPlaces,
        (point, offset): (Point3, f64),
    ) -> Option<FiniteReal> {
        let placement = places.target.place.placement_in(&places.own.place)?;
        let point = placement.apply_point(point)?.get();
        let frame = profile_frame(&extrusion.profile, self.sketches)?;
        let normal = frame.normal.get().unit()?;
        let height_of = |at: Point3| at.vector_from(point).dot(normal);
        let start = self
            .start_point(extrusion, operands, (frame.origin.get(), normal))
            .map(height_of);
        let mut taken = start.into_iter().collect::<Vec<_>>();
        if offset != 0.0 {
            let start = start?;
            match other {
                None | Some(TravelEnd::ThroughAll) => {}
                Some(TravelEnd::Distance { length, .. }) => {
                    taken.extend([start + *length, start - *length]);
                }
                Some(TravelEnd::Faces { .. } | TravelEnd::Material | TravelEnd::Unread) => {
                    return None;
                }
            }
        }
        let agree = |left: f64, right: f64| (left - right).abs() <= self.linear_tolerance;
        let mut heights = self
            .new_planes(extrusion)
            .iter()
            .map(|plane| height_of(plane.origin))
            .collect::<Vec<_>>();
        heights.retain(|height| !taken.iter().any(|taken| agree(*height, *taken)));
        let lies = |at: f64| heights.iter().any(|height| agree(*height, at));
        let height = match (lies(offset), lies(-offset)) {
            (true, false) => offset,
            (false, true) => -offset,
            (true, true) if offset == 0.0 => offset,
            _ => return None,
        };
        FiniteReal::new(height)
    }

    /// A point of the plane in which `extrusion` starts, from the origin and the
    /// normal of its profile plane or from the one face that its start selects in
    /// its own occurrence.
    fn start_point(
        &self,
        extrusion: &Extrusion<'_>,
        operands: &[DesignFaceOperand],
        (origin, normal): (Point3, Vector3),
    ) -> Option<Point3> {
        let TravelStart::Faces { group, offset } = &extrusion.travel.start else {
            let height = extrusion.travel.start_height()?;
            return Some(origin.translated(normal, height));
        };
        if self.places.contains_key(group) {
            return None;
        }
        let group = sole(self.groups.iter().filter(|held| held.id == *group))?;
        let operand = sole(
            operands
                .iter()
                .filter(|operand| selects_for(operand, group)),
        )?;
        let [face] = operand.resolved_face_slots[..] else {
            return None;
        };
        let state = extrude_selection_state(
            extrusion.scope,
            self.scope_histories.of(&extrusion.scope.id),
            self.histories,
        )?;
        let history = &self.histories[state.history];
        let before = history.topology(&history.states()[state.previous])?;
        let plane = exact_plane(&before, face)?;
        let outward = before.outward_normal(face)?.unit()?;
        Some(plane.origin.translated(outward, *offset))
    }
}

#[cfg(test)]
mod tests;
