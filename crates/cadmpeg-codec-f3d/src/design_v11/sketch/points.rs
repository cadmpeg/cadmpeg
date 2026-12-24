// SPDX-License-Identifier: Apache-2.0
//! The points of a planar sketch (§6.1, Points are entities).

use std::collections::{HashMap, HashSet};

use cadmpeg_core::decode::{DecodeContext, ResourceLimit};
use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
use cadmpeg_ir::design::ops::sketch::{
    DefiningRole, EntityDefinition, EntityRole, Operand, Planar, PlanarCurve, SketchEntity,
};
use cadmpeg_ir::design::options::NativeOptions;
use cadmpeg_ir::design::selection::PrincipalEntity;
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::units::FinitePoint2;

use super::Incidence;
use crate::design::sketches::{runs_clockwise, SketchEntity as Stored, SketchLocus};
use crate::loss::F3dLossCode;
use cadmpeg_core::collections::unique_values;

/// A point of a curve, in the order of its roles on the curve.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(super) enum CurvePoint {
    Start,
    End,
    Center,
}

impl CurvePoint {
    const ALL: [Self; 3] = [Self::Start, Self::End, Self::Center];

    /// The role of this point on `curve` in the neutral model, which ends an
    /// arc that runs clockwise where its record starts it.
    fn role(self, curve: Option<&PlanarCurve>) -> DefiningRole {
        match (self, curve.is_some_and(runs_clockwise)) {
            (Self::Start, false) | (Self::End, true) => DefiningRole::Start,
            (Self::End, false) | (Self::Start, true) => DefiningRole::End,
            (Self::Center, _) => DefiningRole::Center,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Start => "start",
            Self::End => "end",
            Self::Center => "center",
        }
    }

    /// The position of this point on `curve`, where the curve has it.
    fn on(
        self,
        ctx: &DecodeContext<'_>,
        curve: &PlanarCurve,
    ) -> Result<Option<FinitePoint2>, ResourceLimit> {
        let end = |[start, end]: [f64; 2]| match self {
            Self::Start => Some(start),
            Self::End => Some(end),
            Self::Center => None,
        };
        Ok(match (curve, self) {
            (PlanarCurve::Line { start, .. }, Self::Start) => Some(*start),
            (PlanarCurve::Line { end, .. }, Self::End) => Some(*end),
            (
                PlanarCurve::Circle { center, .. }
                | PlanarCurve::Arc { center, .. }
                | PlanarCurve::Ellipse { center, .. },
                Self::Center,
            ) => Some(*center),
            (
                PlanarCurve::Arc {
                    center,
                    radius,
                    start,
                    end: stop,
                },
                _,
            ) => end([start.get(), stop.get()]).and_then(|angle| {
                let (sin, cos) = angle.portable_sin_cos();
                FinitePoint2::new(Point2 {
                    u: center.u + radius.get() * cos,
                    v: center.v + radius.get() * sin,
                })
            }),
            (PlanarCurve::Nurbs(curve), _) => {
                let poles = curve.pole_rows();
                let knots = curve.knots().as_slice();
                let domain = cadmpeg_ir::eval::nurbs_pcurve_parameter_domain(
                    curve.degree(),
                    knots,
                    poles.count(),
                );
                match domain.and_then(|domain| end(domain.endpoints())) {
                    Some(parameter) => {
                        cadmpeg_ir::eval::finite_or_refusal(cadmpeg_ir::eval::nurbs_pcurve_uv(
                            ctx,
                            curve.degree(),
                            knots,
                            &poles.raw_points(),
                            poles.weights().as_deref(),
                            parameter,
                        ))?
                    }
                    None => None,
                }
            }
            _ => None,
        })
    }
}

/// An operand that a relation names: an entity, or a point of it.
pub(super) type Named<'a> = (&'a SketchEntityId, Option<CurvePoint>);

pub(super) fn named(locus: &SketchLocus) -> Named<'_> {
    let point = match locus {
        SketchLocus::Entity(_) => None,
        SketchLocus::Start(_) => Some(CurvePoint::Start),
        SketchLocus::End(_) => Some(CurvePoint::End),
        SketchLocus::Center(_) => Some(CurvePoint::Center),
    };
    (locus.entity(), point)
}

/// The point that a relation names on a curve: the point entity there, and
/// whether the design mints it.
struct Located {
    entity: SketchEntityId,
    position: FinitePoint2,
    minted: bool,
}

/// The entities of one planar sketch, the point entity that stands at each
/// point of its curves, and the points that its relations name.
pub(super) struct Points<'a> {
    entities: HashMap<&'a SketchEntityId, &'a Stored>,
    /// The one entity that each record states.
    records: HashMap<&'a str, Option<&'a Stored>>,
    /// The stored sketch origin points.
    origins: HashSet<&'a SketchEntityId>,
    /// The point entity that stands at each point of a curve.
    standing: HashMap<(&'a SketchEntityId, CurvePoint), &'a SketchEntityId>,
    roles: HashMap<&'a SketchEntityId, Vec<EntityRole<Planar>>>,
    /// The points that relations name, none where the curve has no such point
    /// or another entity holds the id of the minted point.
    located: HashMap<(&'a SketchEntityId, CurvePoint), Option<Located>>,
    /// The minted points, in the order in which the relations name them.
    minted: Vec<(&'a SketchEntityId, CurvePoint)>,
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
        let mut out = Self {
            entities: entities
                .iter()
                .map(|entity| (entity.id(), *entity))
                .collect(),
            records: unique_values(
                entities
                    .iter()
                    .filter_map(|entity| Some((entity.native_ref.as_deref()?, *entity))),
            ),
            origins: entities
                .iter()
                .filter(|entity| incidence.origin(entity))
                .map(|entity| entity.id())
                .collect(),
            standing: HashMap::new(),
            roles: HashMap::new(),
            located: HashMap::new(),
            minted: Vec::new(),
        };
        let mut points = entities
            .iter()
            .filter(|entity| !out.origins.contains(entity.id()))
            .enumerate()
            .filter_map(|(index, entity)| Some((index, *entity, position(entity)?)))
            .collect::<Vec<_>>();
        points.sort_unstable_by(|a, b| a.2.u.total_cmp(&b.2.u));
        for curve in entities {
            let Some(geometry) = curve
                .geometry
                .curve()
                .filter(|geometry| !matches!(geometry, PlanarCurve::Point(_)))
            else {
                continue;
            };
            for point in CurvePoint::ALL {
                let Some(at) = point.on(ctx, geometry)? else {
                    continue;
                };
                let start = points.partition_point(|(_, _, stored)| stored.u - at.u < -linear);
                let mut best = None;
                let mut hits = Vec::new();
                for &(index, candidate, stored) in &points[start..] {
                    if stored.u - at.u > linear {
                        break;
                    }
                    if (stored.u - at.u).hypot(stored.v - at.v) <= linear {
                        let Some(rank) = incidence.standing(curve, candidate) else {
                            continue;
                        };
                        if best.is_none_or(|old| rank < old) {
                            best = Some(rank);
                            hits.clear();
                        }
                        if best == Some(rank) {
                            hits.push((index, candidate.id()));
                        }
                    }
                }
                hits.sort_unstable_by_key(|hit| hit.0);
                let hits: Vec<_> = hits.into_iter().map(|(_, id)| id).collect();
                match hits.as_slice() {
                    [] => {}
                    [hit] => {
                        out.standing.insert((curve.id(), point), *hit);
                        out.roles.entry(*hit).or_default().push(EntityRole {
                            of: curve.id().clone(),
                            role: point.role(Some(geometry)),
                        });
                    }
                    hits => losses.push(F3dLossCode::DesignSketchLocusAmbiguous.note(format!(
                        "the {} of sketch curve {} holds the point entities {}, which the source names alike; no point entity holds the role, and a relation on the point names a point minted there",
                        point.name(),
                        curve.id(),
                        hits.iter()
                            .map(|hit| hit.as_str())
                            .collect::<Vec<_>>()
                            .join(", ")
                    ))),
                }
            }
        }
        for roles in out.roles.values_mut() {
            roles.sort_by(|a, b| a.of.as_str().cmp(b.of.as_str()));
        }
        Ok(out)
    }

    /// Locate the points that a relation names by `operands`.
    pub(super) fn locate(
        &mut self,
        ctx: &DecodeContext<'_>,
        operands: &[Named<'a>],
    ) -> Result<(), ResourceLimit> {
        for &(curve, point) in operands {
            let Some(point) = point else {
                continue;
            };
            if self.located.contains_key(&(curve, point)) {
                continue;
            }
            let located = self.at(ctx, curve, point)?;
            if located.as_ref().is_some_and(|located| located.minted) {
                self.minted.push((curve, point));
            }
            self.located.insert((curve, point), located);
        }
        Ok(())
    }

    /// The point entity at `point` of `curve`: the one that stands there, else
    /// the curve itself where it is a point, else one to be minted.
    fn at(
        &self,
        ctx: &DecodeContext<'_>,
        curve: &SketchEntityId,
        point: CurvePoint,
    ) -> Result<Option<Located>, ResourceLimit> {
        let stored = |id: &SketchEntityId| {
            Some(Located {
                entity: id.clone(),
                position: position(self.entities.get(id)?)?,
                minted: false,
            })
        };
        if let Some(entity) = self.standing.get(&(curve, point)) {
            return Ok(stored(entity));
        }
        let geometry = self
            .entities
            .get(curve)
            .and_then(|entity| entity.geometry.curve());
        let position = match geometry {
            Some(PlanarCurve::Point(_)) => return Ok(stored(curve)),
            Some(geometry) => point.on(ctx, geometry)?,
            None => None,
        };
        let entity = SketchEntityId::mint(format!("{curve}:{}", point.name()))
            .ok()
            .filter(|id| !self.entities.contains_key(id));
        Ok(position.zip(entity).map(|(position, entity)| Located {
            entity,
            position,
            minted: true,
        }))
    }

    /// Whether one of `operands` names a point that is not located. It is
    /// stated as its curve.
    pub(super) fn unplaced(&self, operands: &[Named<'a>]) -> bool {
        operands.iter().any(|(curve, point)| {
            point.is_some_and(|point| matches!(self.located.get(&(*curve, point)), Some(None)))
        })
    }

    /// The minted point entities of the sketch `sketch`.
    pub(super) fn minted(&self, sketch: &SketchId) -> Vec<SketchEntity<Planar>> {
        self.minted
            .iter()
            .filter_map(|key| {
                let located = self.located.get(key)?.as_ref()?;
                let (curve, point) = key;
                Some(SketchEntity {
                    id: located.entity.clone(),
                    sketch: sketch.clone(),
                    definition: EntityDefinition::Free(PlanarCurve::Point(located.position)),
                    roles: vec![EntityRole {
                        of: SketchEntityId::clone(curve),
                        role: point.role(self.curve(curve)),
                    }],
                    construction: None,
                    centerline: None,
                    native: None,
                    native_options: NativeOptions::new(),
                    source_settings: NativeOptions::new(),
                    native_ref: None,
                })
            })
            .collect()
    }

    /// The roles of the point entity `point` on the curves where it stands.
    pub(super) fn roles(&self, point: &SketchEntityId) -> Vec<EntityRole<Planar>> {
        self.roles.get(point).cloned().unwrap_or_default()
    }

    /// The one line whose ends stand at the point entities `a` and `b`.
    pub(super) fn joining(&self, a: &SketchEntityId, b: &SketchEntityId) -> Option<SketchEntityId> {
        let mut lines = self
            .roles(a)
            .into_iter()
            .filter_map(|role| {
                let other = match role.role {
                    DefiningRole::Start => CurvePoint::End,
                    DefiningRole::End => CurvePoint::Start,
                    _ => return None,
                };
                let line = self.entities.get(&role.of)?;
                matches!(line.geometry.curve(), Some(PlanarCurve::Line { .. })).then_some(())?;
                (self.standing.get(&(line.id(), other)) == Some(&b)).then_some(role.of)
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
        self.entities.get(id)?.geometry.curve()
    }

    pub(super) fn contains(&self, id: &SketchEntityId) -> bool {
        self.entities.contains_key(id)
    }

    pub(super) fn entity(&self, id: &SketchEntityId) -> Operand<Planar> {
        if self.is_origin(id) {
            Operand::Frame(PrincipalEntity::Origin)
        } else {
            Operand::Entity(id.clone())
        }
    }

    /// The entity that the record `native` states, where one does.
    pub(super) fn record(&self, native: &str) -> Option<Operand<Planar>> {
        let entity = self.records.get(native).copied().flatten()?;
        Some(self.entity(entity.id()))
    }

    fn located<'s>(&'s self, curve: &'s SketchEntityId, point: CurvePoint) -> Option<&'s Located> {
        self.located.get(&(curve, point))?.as_ref()
    }

    /// The operand that names `operand`, where its curve has the point.
    pub(super) fn operand(&self, (entity, point): Named<'_>) -> Option<Operand<Planar>> {
        Some(match point {
            None => self.entity(entity),
            Some(point) => self.entity(&self.located(entity, point)?.entity),
        })
    }

    pub(super) fn position(&self, (entity, point): Named<'_>) -> Option<FinitePoint2> {
        match point {
            None => position(self.entities.get(entity)?),
            Some(point) => Some(self.located(entity, point)?.position),
        }
    }
}

/// The position of a point entity.
fn position(entity: &Stored) -> Option<FinitePoint2> {
    match entity.geometry.curve()? {
        PlanarCurve::Point(position) => Some(*position),
        _ => None,
    }
}
