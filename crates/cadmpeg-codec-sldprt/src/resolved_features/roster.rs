// SPDX-License-Identifier: Apache-2.0
//! The points and the lines of one sketch, and the search for the only two of
//! them that a dimension measures.

use std::collections::HashSet;

use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
use cadmpeg_ir::design::sketch_measure::Straight;
use cadmpeg_ir::design::stated_relation::Place;
use cadmpeg_ir::math::Point2;

use super::grid::quantize;
use super::measure;
use super::relation_loci::find_profile_entity;
use super::transforms::sketch_entity_locus_points;
use super::typed_relations::sketch_entity_contains_point;
use crate::design_read::sketches::SketchEntity;
use crate::sole::{only_match, only_pair};

const POINT_QUANTUM: f64 = 1.0e-8;

pub(super) type PointAt<'a> = (Place<'a, SketchEntityId>, Point2);

pub(super) type LineAt<'a> = (Place<'a, SketchEntityId>, Straight);

#[derive(Clone, Copy)]
pub(super) struct SketchRelationEntities<'a> {
    pub(super) sketch: &'a SketchId,
    pub(super) sketch_entities: &'a [SketchEntity],
}

impl<'a> SketchRelationEntities<'a> {
    pub(super) fn entities(self) -> impl Iterator<Item = &'a SketchEntity> {
        self.sketch_entities
            .iter()
            .filter(move |entity| entity.sketch == *self.sketch)
    }

    pub(super) fn point(self, place: Place<'_, SketchEntityId>) -> Option<PointAt<'_>> {
        let entity = find_profile_entity(self.sketch_entities, place.0)?;
        Some((place, measure::position(entity, place.1)?))
    }

    pub(super) fn line(self, id: &SketchEntityId) -> Option<LineAt<'_>> {
        let entity = find_profile_entity(self.sketch_entities, id)?;
        Some(((id, None), measure::line(entity)?))
    }

    pub(super) fn points(self) -> Vec<PointAt<'a>> {
        let mut points = self
            .entities()
            .flat_map(|entity| {
                let points = sketch_entity_locus_points(entity).into_iter().flatten();
                points.map(|(point, role)| ((entity.id(), role), point))
            })
            .collect::<Vec<_>>();
        points.sort_unstable_by_key(|(place, _)| *place);
        merge_coincident(&mut points);
        points.sort_by_key(|(_, point)| quantize(*point, POINT_QUANTUM));
        points
    }

    pub(super) fn lines(self, on: Option<Point2>) -> Vec<LineAt<'a>> {
        self.entities()
            .filter_map(|entity| Some((entity, measure::line(entity)?)))
            .filter(|(entity, _)| {
                on.is_none_or(|point| sketch_entity_contains_point(entity, point))
            })
            .map(|(entity, line)| ((entity.id(), None), line))
            .collect()
    }
}

/// Keeps the first of the points at one place. Points in touching cells are at
/// one place, so a place does not end at a cell border.
pub(super) fn merge_coincident(points: &mut Vec<PointAt<'_>>) {
    let cells = points
        .iter()
        .map(|(_, point)| quantize(*point, POINT_QUANTUM));
    let mut free = cells.collect::<HashSet<_>>();
    points.retain(|(_, point)| {
        let cell = quantize(*point, POINT_QUANTUM);
        let first = free.remove(&cell);
        let mut place = if first { vec![cell] } else { Vec::new() };
        while let Some(cell) = place.pop() {
            place.extend(cell.near().filter(|near| free.remove(near)));
        }
        first
    });
}

pub(super) fn known_operands<'k, T, F: Copy>(
    known: &'k [Option<T>; 2],
    find: impl Fn(&'k T) -> Option<F>,
) -> Option<[Option<F>; 2]> {
    let mut found = [None; 2];
    for (found, known) in found.iter_mut().zip(known) {
        if let Some(known) = known {
            *found = Some(find(known)?);
        }
    }
    Some(found)
}

pub(super) fn only_operands<K: Copy + PartialEq, V: Copy>(
    known: [Option<(K, V)>; 2],
    roster: impl FnOnce() -> Vec<(K, V)>,
    fits: impl Fn(V, V) -> bool,
) -> Option<[K; 2]> {
    match known {
        [Some(first), Some(second)] => only_match(&[first], &[second], fits),
        [Some(first), None] => only_match(&[first], &roster(), fits),
        [None, Some(second)] => only_match(&roster(), &[second], fits),
        [None, None] => only_pair(&roster(), fits),
    }
}
