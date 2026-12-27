// SPDX-License-Identifier: Apache-2.0
//! Bind the Extrude terminations that select a vertex in another occurrence.

use std::collections::HashMap;

use cadmpeg_core::CodecError;
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::units::FinitePoint3;

use super::{profile_frame, sole, Inputs};
use crate::design::decode::operands::limit_places::LimitPlaces;
use crate::design::extrude_travel::{TravelEnd, TravelSides};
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
use cadmpeg_f3d_native::records::feature::scope::{DesignParameterScope, DesignScopePayloadMut};
use cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup;

/// The names of the vertex recipe of each termination group.
pub(crate) type VertexNames = HashMap<String, Vec<DesignRecipeReference>>;

pub(crate) type LimitVertices = Vec<(String, DesignExtrudeLimitVertex)>;

/// The vertex in another occurrence that each termination group of
/// `extrusions` selects, where a new face of the Extrude lies in the plane
/// through it, moved by the stored offset to one side.
pub(crate) fn bind(
    extrusions: &[Extrusion<'_>],
    names: &VertexNames,
    inputs: &Inputs<'_>,
) -> Result<LimitVertices, CodecError> {
    let mut found = Vec::new();
    if names.is_empty() {
        return Ok(found);
    }
    let ordinals = crate::design::features::ordinals(inputs.scopes, inputs.timelines);
    for extrusion in extrusions {
        let ends = match &extrusion.travel.sides {
            TravelSides::One(end) => [Some(end), None],
            TravelSides::Two(first, second) => [Some(first), Some(second)],
            TravelSides::Symmetric(_) | TravelSides::Unread => [None, None],
        };
        for end in ends.into_iter().flatten() {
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
            let vertex = inputs.vertex(extrusion, (group, places, *offset), names, &ordinals)?;
            if let Some(vertex) = vertex {
                found.push((extrusion.scope.id.clone(), vertex));
            }
        }
    }
    Ok(found)
}

pub(crate) fn state(scopes: &mut [DesignParameterScope], vertices: LimitVertices) {
    for (id, vertex) in vertices {
        let Some(scope) = scopes.iter_mut().find(|scope| scope.id == id) else {
            continue;
        };
        if let DesignScopePayloadMut::Extrude(Some(extrude)) = scope.payload_mut() {
            extrude.extrude_limit_vertices.push(vertex);
        }
    }
}

impl Inputs<'_> {
    fn vertex(
        &self,
        extrusion: &Extrusion<'_>,
        (group, places, offset): (&DesignConstructionOperandGroup, &LimitPlaces, f64),
        names: &[DesignRecipeReference],
        ordinals: &ScopeOrder<'_>,
    ) -> Result<Option<DesignExtrudeLimitVertex>, CodecError> {
        let [member] = group.members() else {
            return Ok(None);
        };
        let entered = if places.same_component() {
            extrude_selection_state(extrusion.scope, self.scope_histories, self.histories).map(
                |state| {
                    let history = &self.histories[state.history];
                    (history, &history.states()[state.previous])
                },
            )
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
        let mut names = names.to_vec();
        let mut recipes = RecipeTopologyCache::default();
        let mut queries = TopologyQueryCache::default();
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
                height: self.new_plane_beside(extrusion, places, (position, offset))?,
            })
        };
        Ok(read())
    }

    /// The height along the profile normal of the new plane across the travel
    /// of `extrusion` that lies at the distance `offset` from a point of the
    /// target of `places`. There is none where new planes lie on both sides.
    fn new_plane_beside(
        &self,
        extrusion: &Extrusion<'_>,
        places: &LimitPlaces,
        (point, offset): (cadmpeg_ir::math::Point3, f64),
    ) -> Option<FiniteReal> {
        let placement = places.target.place.placement_in(&places.own.place)?;
        let point = placement.apply_point(point)?.get();
        let frame = profile_frame(&extrusion.profile, self.sketches)?;
        let normal = frame.normal.get().unit()?;
        let planes = self.new_planes(extrusion);
        let lies = |height: f64| {
            planes.iter().any(|plane| {
                let at = plane.origin.vector_from(point).dot(normal);
                (at - height).abs() <= self.linear_tolerance
            })
        };
        let height = match (lies(offset), lies(-offset)) {
            (true, false) => offset,
            (false, true) => -offset,
            (true, true) if offset == 0.0 => offset,
            _ => return None,
        };
        FiniteReal::new(height)
    }
}

#[cfg(test)]
mod tests;
