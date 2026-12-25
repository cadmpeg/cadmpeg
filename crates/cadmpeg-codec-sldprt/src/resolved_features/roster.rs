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
                points.map(|(point, role)| {
                    (quantize(point, POINT_QUANTUM), (entity.id(), role), point)
                })
            })
            .collect::<Vec<_>>();
        points.sort_by(|(cell, place, _), (other, other_place, _)| {
            cell.cmp(other).then_with(|| place.cmp(other_place))
        });
        points.dedup_by_key(|(cell, ..)| *cell);
        points
            .into_iter()
            .map(|(_, place, point)| (place, point))
            .collect()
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

pub(super) fn merge_coincident(points: &mut Vec<PointAt<'_>>) {
    let mut seen = HashSet::new();
    points.retain(|(_, point)| seen.insert(quantize(*point, POINT_QUANTUM)));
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
