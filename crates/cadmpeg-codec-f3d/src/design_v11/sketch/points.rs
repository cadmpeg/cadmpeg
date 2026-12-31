// SPDX-License-Identifier: Apache-2.0
//! The points of a planar sketch (§6.1, Points are entities).

use std::borrow::Cow;
use std::collections::{BTreeSet, HashMap, HashSet};

use cadmpeg_core::decode::{unique_index, DecodeContext, ResourceLimit};
use cadmpeg_ir::design::curve_points::CurvePoints;
use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
use cadmpeg_ir::design::ops::sketch::{
    DefiningRole, EntityDefinition, EntityRole, Operand, Planar, PlanarCurve, SketchEntity,
    SketchRelation,
};
use cadmpeg_ir::design::selection::PrincipalEntity;
use cadmpeg_ir::design::stated_relation::{
    CurvePoint, EntityClass, Place, SketchPlaces, StatedRelation, Statement,
};
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::FinitePoint2;

use super::Incidence;
use crate::design::sketches::{runs_clockwise, SketchEntity as Stored};
use crate::design::solved_relation::points_close;
use crate::loss::F3dLossCode;

pub(super) struct Points<'a> {
    /// The points by the names that the records give them: an arc that runs
    /// clockwise starts at its start angle.
    stored: CurvePoints<'a>,
    records: HashMap<&'a str, Option<&'a Stored>>,
    origins: HashSet<&'a SketchEntityId>,
    /// The point entity that a coincidence holds at the sketch origin.
    held: Option<SketchEntityId>,
    linear: f64,
}

impl<'a> Points<'a> {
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
                    .collect::<crate::loss::named_records::NamedRecords>()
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
            held: None,
            linear,
        })
    }

    pub(super) fn locate(
        &mut self,
        ctx: &DecodeContext<'_>,
        operands: &[Place<'a, SketchEntityId>],
    ) -> Result<(), ResourceLimit> {
        self.stored.locate(ctx, operands.iter().copied())
    }

    pub(super) fn unplaced(&self, operands: &[Place<'a, SketchEntityId>]) -> bool {
        self.stored.unplaced(operands)
    }

    pub(super) fn minted(&self, sketch: &SketchId) -> Vec<SketchEntity<Planar>> {
        self.stored
            .minted(sketch)
            .map(|mut entity| {
                self.neutral_roles(&mut entity.roles);
                entity
            })
            .collect()
    }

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

    /// Finds the one point entity of `entities` that a coincidence of `stated`
    /// holds at the sketch origin, where a midpoint relation needs it.
    pub(super) fn hold_origin(
        &mut self,
        entities: &[SketchEntity<Planar>],
        stated: &[(&str, StatedRelation<'_, Planar>)],
    ) {
        if !stated
            .iter()
            .any(|(_, relation)| self.origin_middle(relation).is_some())
        {
            return;
        }
        let mut held = BTreeSet::new();
        for (_, relation) in stated {
            if !matches!(relation, StatedRelation::Coincident(_)) {
                continue;
            }
            let Some(Statement::Relations(first, further)) = relation.typed(self, None, false)
            else {
                continue;
            };
            let further = further.into_iter().map(|(_, relation)| relation);
            for relation in std::iter::once(first).chain(further) {
                if let SketchRelation::Coincident {
                    a: Operand::Entity(point),
                    b: Operand::Frame(PrincipalEntity::Origin),
                }
                | SketchRelation::Coincident {
                    a: Operand::Frame(PrincipalEntity::Origin),
                    b: Operand::Entity(point),
                } = relation
                {
                    held.insert(point);
                }
            }
        }
        held.retain(|point| {
            entities.iter().any(|entity| {
                &entity.id == point
                    && matches!(
                        entity.definition.solved_curve(),
                        Some(PlanarCurve::Point(position)) if self.at_origin(position.get())
                    )
            })
        });
        if held.len() == 1 {
            self.held = held.pop_first();
        }
    }

    /// The midpoint relation of the sketch origin and a line. The relation
    /// takes a point entity, so the point entity that a coincidence holds at
    /// the origin states it, else one that is minted there with its
    /// coincidence.
    pub(super) fn origin_midpoint(
        &mut self,
        stated: &StatedRelation<'_, Planar>,
        sketch: &SketchId,
        entities: &mut Vec<SketchEntity<Planar>>,
    ) -> Option<Statement<Planar>> {
        let (origin, line) = self.origin_middle(stated)?;
        let of = self.entity(line);
        if let Some(point) = self.held.clone() {
            let midpoint = SketchRelation::Midpoint { point, of };
            return Some(Statement::Relations(midpoint, Vec::new()));
        }
        let point = SketchEntityId::mint(format!("{origin}:point"))
            .ok()
            .filter(|id| !self.contains(id))?;
        entities.push(SketchEntity::new(
            point.clone(),
            sketch.clone(),
            EntityDefinition::Free(PlanarCurve::Point(FinitePoint2::ZERO)),
        ));
        self.held = Some(point.clone());
        let coincident = SketchRelation::Coincident {
            a: Operand::Entity(point.clone()),
            b: Operand::Frame(PrincipalEntity::Origin),
        };
        Some(Statement::Relations(
            SketchRelation::Midpoint { point, of },
            vec![("/origin".to_owned(), coincident)],
        ))
    }

    /// The stored origin point and the line whose middle `stated` puts there,
    /// where the solved line has its middle at the origin.
    fn origin_middle<'s>(
        &self,
        stated: &StatedRelation<'s, Planar>,
    ) -> Option<(&'s SketchEntityId, &'s SketchEntityId)> {
        let StatedRelation::Midpoint {
            point: (origin, None),
            of,
        } = stated
        else {
            return None;
        };
        let Some(PlanarCurve::Line { start, end }) = self.curve(of) else {
            return None;
        };
        let (start, end) = (start.get(), end.get());
        let middle = Point2::new(f64::midpoint(start.u, end.u), f64::midpoint(start.v, end.v));
        (self.is_origin(origin) && self.at_origin(middle)).then_some((*origin, *of))
    }

    fn at_origin(&self, position: Point2) -> bool {
        points_close(position, FinitePoint2::ZERO.get(), self.linear)
    }

    pub(super) fn within_linear(&self, a: FinitePoint2, b: FinitePoint2) -> bool {
        (a.get().u - b.get().u).hypot(a.get().v - b.get().v) <= self.linear
    }

    /// The point entity that stands at the stored `point` of `curve`.
    pub(super) fn standing(
        &self,
        curve: &SketchEntityId,
        point: CurvePoint,
    ) -> Option<&'a SketchEntityId> {
        self.stored.standing(curve, point)
    }

    pub(super) fn is_origin(&self, id: &SketchEntityId) -> bool {
        self.origins.contains(id)
    }

    pub(super) fn curve(&self, id: &SketchEntityId) -> Option<&PlanarCurve> {
        self.stored.curve(id)
    }

    pub(super) fn contains(&self, id: &SketchEntityId) -> bool {
        self.stored.contains(id)
    }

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

    fn bounded(&self, id: &SketchEntityId) -> Option<bool> {
        self.curve(id).map(PlanarCurve::is_bounded)
    }
}
