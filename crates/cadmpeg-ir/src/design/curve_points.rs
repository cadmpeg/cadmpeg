// SPDX-License-Identifier: Apache-2.0
//! The points of the curves of a planar sketch: the point entity that stands
//! at the start, the end or the center of a curve, and the one that is minted
//! there for a relation that names the point where none stands.

use std::borrow::Cow;
use std::collections::HashMap;

use cadmpeg_core::decode::{DecodeContext, ResourceLimit};

use super::ids::{SketchEntityId, SketchId};
use super::ops::sketch::{
    DefiningRole, EntityDefinition, EntityRole, Planar, PlanarCurve, SketchEntity,
};
use super::options::NativeOptions;
use super::stated_relation::{CurvePoint, Place};
use crate::math::point_grid::PointGrid;
use crate::math::Point2;
use crate::units::FinitePoint2;

/// A point of a curve.
type At<'a> = (&'a SketchEntityId, CurvePoint);

/// The entities of one planar sketch and the points of its curves.
///
/// [`Self::stand`] finds the point entities that the source gives a curve, and
/// [`Self::locate`] the point that a relation names. Both keep the first
/// answer for a point of a curve.
#[derive(Debug, Clone)]
pub struct CurvePoints<'a> {
    entities: Vec<(&'a SketchEntityId, Option<Cow<'a, PlanarCurve>>)>,
    /// The first entity that has each id.
    by_id: HashMap<&'a SketchEntityId, usize>,
    standing: HashMap<At<'a>, &'a SketchEntityId>,
    /// The points that the source names where the curve has no such point,
    /// with their role on the curve.
    named: HashMap<At<'a>, (FinitePoint2, DefiningRole)>,
    /// The points of curves where each point entity stands.
    stands: HashMap<&'a SketchEntityId, Vec<At<'a>>>,
    /// The points that relations name. `None` where the curve has no such
    /// point, or another entity holds the id of the minted one.
    located: HashMap<At<'a>, Option<Located<'a>>>,
    /// The minted points, in the order in which relations name them.
    minted: Vec<At<'a>>,
    /// What stands between the id of a curve and the name of its point in the
    /// id of a minted point.
    separator: char,
}

/// The entity that states a point of a curve.
#[derive(Debug, Clone)]
struct Located<'a> {
    entity: Cow<'a, SketchEntityId>,
    position: FinitePoint2,
}

/// A point of a curve at which several point entities stand alike, so that
/// none of them is the point of the curve.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AmbiguousPoint<'a> {
    /// The curve.
    pub curve: &'a SketchEntityId,
    /// The point of it.
    pub point: CurvePoint,
    /// The point entities, in the order of the sketch.
    pub entities: Vec<&'a SketchEntityId>,
}

impl<'a> CurvePoints<'a> {
    /// The points of the curves of a sketch whose entities have the curves of
    /// `entities`. An entity without a curve only holds its id.
    #[must_use]
    pub fn new(
        entities: impl IntoIterator<Item = (&'a SketchEntityId, Option<Cow<'a, PlanarCurve>>)>,
    ) -> Self {
        let entities = entities.into_iter().collect::<Vec<_>>();
        let mut by_id = HashMap::new();
        for (index, (id, _)) in entities.iter().enumerate() {
            by_id.entry(*id).or_insert(index);
        }
        Self {
            entities,
            by_id,
            standing: HashMap::new(),
            named: HashMap::new(),
            stands: HashMap::new(),
            located: HashMap::new(),
            minted: Vec::new(),
            separator: ':',
        }
    }

    /// Mints ids that have `separator` between the id of the curve and the
    /// name of its point, not a colon.
    #[must_use]
    pub fn separated_by(mut self, separator: char) -> Self {
        self.separator = separator;
        self
    }

    /// Finds the point entity that stands at each point of each curve: of
    /// those within `tolerance`, the one of the lowest `rank`. `rank` takes a
    /// curve, a point of it and a point entity, the entities by their number
    /// in the order of [`Self::new`], and is `None` where the source does not
    /// place that entity there. The result holds the points at which two
    /// entities have the lowest rank.
    ///
    /// # Errors
    ///
    /// Returns the refusal of the session to evaluate a spline.
    pub fn stand<R: Ord>(
        &mut self,
        ctx: &DecodeContext<'_>,
        tolerance: f64,
        rank: impl Fn(usize, CurvePoint, usize) -> Option<R>,
    ) -> Result<Vec<AmbiguousPoint<'a>>, ResourceLimit> {
        let mut grid = PointGrid::<Point2, 2>::new(tolerance);
        let mut points = Vec::new();
        for (index, (_, curve)) in self.entities.iter().enumerate() {
            if let Some(PlanarCurve::Point(position)) = curve.as_deref() {
                grid.push(position.get());
                points.push(index);
            }
        }
        let mut ambiguous = Vec::new();
        for (index, &(curve, ref geometry)) in self.entities.iter().enumerate() {
            let Some(geometry) = geometry
                .as_deref()
                .filter(|geometry| !matches!(geometry, PlanarCurve::Point(_)))
            else {
                continue;
            };
            for point in CurvePoint::ALL {
                let Some(position) = geometry.evaluated_point(ctx, point)? else {
                    continue;
                };
                let mut lowest = None;
                let mut entities = Vec::new();
                for near in grid.near(position.get()) {
                    let Some(rank) = rank(index, point, points[near]) else {
                        continue;
                    };
                    if lowest.as_ref().is_some_and(|lowest| rank > *lowest) {
                        continue;
                    }
                    if lowest.as_ref() != Some(&rank) {
                        entities.clear();
                        lowest = Some(rank);
                    }
                    entities.push(self.entities[points[near]].0);
                }
                match *entities.as_slice() {
                    [] => {}
                    [entity] => {
                        self.standing.entry((curve, point)).or_insert(entity);
                        self.stands.entry(entity).or_default().push((curve, point));
                    }
                    _ => ambiguous.push(AmbiguousPoint {
                        curve,
                        point,
                        entities,
                    }),
                }
            }
        }
        Ok(ambiguous)
    }

    /// States where the source has the point `point` of `curve`, a curve that
    /// has no such point itself, and the role of that point on the curve. The
    /// vertex that a parabola stores as its center is one.
    pub fn name(
        &mut self,
        curve: &'a SketchEntityId,
        point: CurvePoint,
        position: FinitePoint2,
        role: DefiningRole,
    ) {
        self.named.insert((curve, point), (position, role));
    }

    /// Finds the entity that states each point that `places` name: the point
    /// entity that stands there, the entity itself where it is a point, or an
    /// entity to be minted at the position of the point.
    ///
    /// # Errors
    ///
    /// Returns the refusal of the session to evaluate a spline.
    pub fn locate(
        &mut self,
        ctx: &DecodeContext<'_>,
        places: impl IntoIterator<Item = Place<'a, SketchEntityId>>,
    ) -> Result<(), ResourceLimit> {
        for (curve, point) in places {
            let Some(point) = point else {
                continue;
            };
            if self.located.contains_key(&(curve, point)) {
                continue;
            }
            let located = self.find(ctx, curve, point)?;
            if matches!(&located, Some(located) if matches!(located.entity, Cow::Owned(_))) {
                self.minted.push((curve, point));
            }
            self.located.insert((curve, point), located);
        }
        Ok(())
    }

    fn find(
        &self,
        ctx: &DecodeContext<'_>,
        curve: &'a SketchEntityId,
        point: CurvePoint,
    ) -> Result<Option<Located<'a>>, ResourceLimit> {
        let id = self.standing.get(&(curve, point)).copied().unwrap_or(curve);
        let Some(geometry) = self.curve(id) else {
            return Ok(None);
        };
        if let PlanarCurve::Point(position) = geometry {
            return Ok(Some(Located {
                entity: Cow::Borrowed(id),
                position: *position,
            }));
        }
        let named = self.named.get(&(curve, point));
        let position = geometry
            .evaluated_point(ctx, point)?
            .or_else(|| named.map(|(position, _)| *position));
        let entity = SketchEntityId::mint(format!("{curve}{}{}", self.separator, point.name()))
            .ok()
            .filter(|id| !self.contains(id));
        Ok(position.zip(entity).map(|(position, entity)| Located {
            entity: Cow::Owned(entity),
            position,
        }))
    }

    /// The point entity that stands at `point` of `curve`.
    #[must_use]
    pub fn standing(
        &self,
        curve: &SketchEntityId,
        point: CurvePoint,
    ) -> Option<&'a SketchEntityId> {
        self.standing.get(&(curve, point)).copied()
    }

    /// The entity that states a located point of a curve, and its position.
    #[must_use]
    pub fn at<'s>(
        &'s self,
        curve: &'s SketchEntityId,
        point: CurvePoint,
    ) -> Option<(&'s SketchEntityId, FinitePoint2)> {
        let located = self.located.get(&(curve, point))?.as_ref()?;
        Some((&*located.entity, located.position))
    }

    /// Whether one of `places` names a point of a curve that no entity states.
    #[must_use]
    pub fn unplaced(&self, places: &[Place<'_, SketchEntityId>]) -> bool {
        places.iter().any(|(curve, point)| {
            point.is_some_and(|point| matches!(self.located.get(&(*curve, point)), Some(None)))
        })
    }

    /// The curves that the point entity `point` is a point of, in the order of
    /// their ids.
    #[must_use]
    pub fn roles(&self, point: &SketchEntityId) -> Vec<EntityRole<Planar>> {
        let mut stands = self.stands.get(point).cloned().unwrap_or_default();
        stands.sort_unstable();
        stands.into_iter().map(role).collect()
    }

    /// The minted point entities, as entities of `sketch`.
    pub fn minted<'s>(
        &'s self,
        sketch: &'s SketchId,
    ) -> impl Iterator<Item = SketchEntity<Planar>> + 's {
        self.minted.iter().filter_map(move |at| {
            let located = self.located.get(at)?.as_ref()?;
            Some(SketchEntity {
                id: SketchEntityId::clone(&located.entity),
                sketch: sketch.clone(),
                definition: EntityDefinition::Free(PlanarCurve::Point(located.position)),
                roles: vec![match self.named.get(at) {
                    Some((_, role)) => EntityRole {
                        of: at.0.clone(),
                        role: role.clone(),
                    },
                    None => role(*at),
                }],
                construction: None,
                centerline: None,
                native: None,
                native_options: NativeOptions::new(),
                source_settings: NativeOptions::new(),
                native_ref: None,
            })
        })
    }

    /// The curve or the point that the entity `id` has.
    #[must_use]
    pub fn curve(&self, id: &SketchEntityId) -> Option<&PlanarCurve> {
        self.entities[*self.by_id.get(id)?].1.as_deref()
    }

    /// Whether an entity of the sketch has the id `id`.
    #[must_use]
    pub fn contains(&self, id: &SketchEntityId) -> bool {
        self.by_id.contains_key(id)
    }
}

fn role((curve, point): At<'_>) -> EntityRole<Planar> {
    EntityRole {
        of: curve.clone(),
        role: point.role(),
    }
}

#[cfg(test)]
mod tests;
