// SPDX-License-Identifier: Apache-2.0
//! The points of a planar sketch (§6.1, Points are entities).

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

use cadmpeg_core::decode::{unique_index, DecodeContext, ResourceLimit};
use cadmpeg_ir::design::curve_points::CurvePoints;
use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
use cadmpeg_ir::design::ops::sketch::{
    DefiningRole, EntityRole, Operand, Planar, PlanarCurve, SketchEntity,
};
use cadmpeg_ir::design::selection::PrincipalEntity;
use cadmpeg_ir::design::stated_relation::{CurvePoint, EntityClass, Place, SketchPlaces};
use cadmpeg_ir::report::loss::LossNote;

use super::Incidence;
use crate::design::sketches::{runs_clockwise, SketchEntity as Stored};
use crate::loss::F3dLossCode;

/// The entities of one planar sketch, the point entity that stands at each
/// point of its curves, and the points that its relations name.
pub(super) struct Points<'a> {
    /// The points by the names that the records give them: an arc that runs
    /// clockwise starts at its start angle.
    stored: CurvePoints<'a>,
    /// The one entity that each record states.
    records: HashMap<&'a str, Option<&'a Stored>>,
    /// The stored sketch origin points.
    origins: HashSet<&'a SketchEntityId>,
}

impl<'a> Points<'a> {
    /// The points of the sketch of `entities`. A point entity that `incidence`
    /// and the tolerance `linear` place at a point of a curve stands there
    /// where no other does so with the same standing; a loss names each point
    /// where two do.
    pub(super) fn new(
        ctx: &DecodeContext<'_>,
        entities: &[&'a Stored],
        incidence: &Incidence,
        linear: f64,
        losses: &mut Vec<LossNote>,
    ) -> Result<Self, ResourceLimit> {
        let origins: HashSet<_> = entities
            .iter()
            .filter(|entity| incidence.origin(entity))
            .map(|entity| entity.id())
            .collect();
        let mut stored = CurvePoints::new(
            entities
                .iter()
                .map(|entity| (entity.id(), entity.geometry.curve().map(Cow::Borrowed))),
        );
        let ambiguous = stored.stand(ctx, linear, |curve, _, point| {
            let point = entities[point];
            (!origins.contains(point.id()))
                .then(|| incidence.standing(entities[curve], point))
                .flatten()
        })?;
        losses.extend(ambiguous.into_iter().map(|at| {
            F3dLossCode::DesignSketchLocusAmbiguous.note(format!(
                "the {} of sketch curve {} holds the point entities {}, which the source names alike; no point entity holds the role, and a relation on the point names a point minted there",
                at.point.name(),
                at.curve,
                at.entities
                    .iter()
                    .map(|entity| entity.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ))
        }));
        Ok(Self {
            stored,
            records: unique_index(
                entities
                    .iter()
                    .filter_map(|entity| Some((entity.native_ref.as_deref()?, *entity))),
            ),
            origins,
        })
    }

    /// Locate the points that a relation names by `operands`.
    pub(super) fn locate(
        &mut self,
        ctx: &DecodeContext<'_>,
        operands: &[Place<'a, SketchEntityId>],
    ) -> Result<(), ResourceLimit> {
        self.stored.locate(ctx, operands.iter().copied())
    }

    /// Whether one of `operands` names a point that is not located. It is
    /// stated as its curve.
    pub(super) fn unplaced(&self, operands: &[Place<'a, SketchEntityId>]) -> bool {
        self.stored.unplaced(operands)
    }

    /// The minted point entities of the sketch `sketch`.
    pub(super) fn minted(&self, sketch: &SketchId) -> Vec<SketchEntity<Planar>> {
        self.stored
            .minted(sketch)
            .map(|mut entity| {
                self.neutral_roles(&mut entity.roles);
                entity
            })
            .collect()
    }

    /// The roles of the point entity `point` on the curves where it stands.
    pub(super) fn roles(&self, point: &SketchEntityId) -> Vec<EntityRole<Planar>> {
        let mut roles = self.stored.roles(point);
        self.neutral_roles(&mut roles);
        roles
    }

    /// Restates `roles` in the neutral model, which ends an arc that runs
    /// clockwise where its record starts it.
    fn neutral_roles(&self, roles: &mut [EntityRole<Planar>]) {
        for role in roles {
            if self.curve(&role.of).is_some_and(runs_clockwise) {
                role.role = match role.role {
                    DefiningRole::Start => DefiningRole::End,
                    DefiningRole::End => DefiningRole::Start,
                    _ => continue,
                };
            }
        }
    }

    /// The one line whose ends stand at the point entities `a` and `b`.
    pub(super) fn joining(&self, a: &SketchEntityId, b: &SketchEntityId) -> Option<SketchEntityId> {
        let mut lines = self
            .stored
            .roles(a)
            .into_iter()
            .filter_map(|role| {
                let other = match role.role {
                    DefiningRole::Start => CurvePoint::End,
                    DefiningRole::End => CurvePoint::Start,
                    _ => return None,
                };
                matches!(self.curve(&role.of), Some(PlanarCurve::Line { .. })).then_some(())?;
                (self.stored.standing(&role.of, other) == Some(b)).then_some(role.of)
            })
            .collect::<Vec<_>>();
        lines.dedup();
        match lines.as_slice() {
            [_] => lines.pop(),
            _ => None,
        }
    }

    /// Whether the sketch states no entity record of `id`, its origin.
    pub(super) fn is_origin(&self, id: &SketchEntityId) -> bool {
        self.origins.contains(id)
    }

    pub(super) fn curve(&self, id: &SketchEntityId) -> Option<&PlanarCurve> {
        self.stored.curve(id)
    }

    pub(super) fn contains(&self, id: &SketchEntityId) -> bool {
        self.stored.contains(id)
    }

    /// The entity that the record `native` states, where one does.
    pub(super) fn record(&self, native: &str) -> Option<Operand<Planar>> {
        let entity = self.records.get(native).copied().flatten()?;
        Some(self.entity(entity.id()))
    }
}

impl SketchPlaces<Planar> for Points<'_> {
    fn entity(&self, id: &SketchEntityId) -> Operand<Planar> {
        if self.is_origin(id) {
            Operand::Frame(PrincipalEntity::Origin)
        } else {
            Operand::Entity(id.clone())
        }
    }

    fn point(&mut self, curve: &SketchEntityId, point: CurvePoint) -> Option<Operand<Planar>> {
        let (entity, _) = self.stored.at(curve, point)?;
        Some(self.entity(entity))
    }

    fn position(&mut self, (entity, point): Place<'_, SketchEntityId>) -> Option<[f64; 2]> {
        let at = match (point, self.curve(entity)) {
            (Some(point), _) => self.stored.at(entity, point)?.1,
            (None, Some(PlanarCurve::Point(position))) => *position,
            (None, _) => return None,
        };
        Some([at.u, at.v])
    }

    fn class(&self, id: &SketchEntityId) -> Option<EntityClass> {
        self.curve(id).map(EntityClass::from)
    }
}
