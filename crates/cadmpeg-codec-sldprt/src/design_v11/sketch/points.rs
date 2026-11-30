// SPDX-License-Identifier: Apache-2.0
//! The points of a sketch's curves: the point entity that stands at the
//! start, end, or center of a curve, and the point minted there for a
//! relation that names it where none stands.

use cadmpeg_core::decode::{DecodeContext, ResourceLimit};
use cadmpeg_ir::design::ops::sketch::{
    DefiningRole, EntityDefinition, EntityRole, Operand, Planar, PlanarCurve,
    SketchEntity as Entity,
};
use cadmpeg_ir::design::options::NativeOptions;
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::sketches::{SketchEntityId, SketchId};
use cadmpeg_ir::units::FinitePoint2;

use super::curves::position;
use crate::design_read::relations::{Named, SketchConstraintDefinitionInput as Kind, SketchLocus};
use crate::design_read::sketches::{SketchEntity, SketchGeometryDefinition as Geometry};

/// A point of a curve.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Place {
    Start,
    End,
    Center,
}

impl Place {
    /// The curve and the point of it that `locus` names, where it names a
    /// point of a curve.
    fn of(locus: &SketchLocus) -> Option<(&SketchEntityId, Self)> {
        match locus {
            SketchLocus::Entity(_) => None,
            SketchLocus::Start(curve) => Some((curve, Self::Start)),
            SketchLocus::End(curve) => Some((curve, Self::End)),
            SketchLocus::Center(curve) => Some((curve, Self::Center)),
        }
    }

    fn role(self) -> DefiningRole {
        match self {
            Self::Start => DefiningRole::Start,
            Self::End => DefiningRole::End,
            Self::Center => DefiningRole::Center,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Start => "start",
            Self::End => "end",
            Self::Center => "center",
        }
    }
}

/// The points of the curves of one sketch.
#[derive(Debug, Default)]
pub(super) struct Points {
    /// The point entity that stands at a point of a curve.
    standing: Vec<(SketchEntityId, Place, SketchEntityId)>,
    /// The points of curves where several entities stand alike.
    ambiguous: Vec<(SketchEntityId, Place, Vec<SketchEntityId>)>,
    /// The points that the relations of the sketch name.
    named: Vec<NamedPoint>,
    /// The points of curves the relations name that have no position, or
    /// whose minted id another entity holds.
    unplaced: Vec<SketchLocus>,
}

/// A point of a curve that a relation names, and the entity that states it.
#[derive(Debug)]
struct NamedPoint {
    locus: SketchLocus,
    entity: SketchEntityId,
    position: FinitePoint2,
    /// The curve and the point of it the entity is minted for.
    minted: Option<(SketchEntityId, Place)>,
}

/// The position of a point entity.
fn point(entity: &SketchEntity) -> Option<FinitePoint2> {
    match entity.geometry.definition() {
        Geometry::Point { position } => Some(*position),
        _ => None,
    }
}

/// Whether `candidate` is the record that `curve` names at `place`. Any
/// point at the center of a curve that names no center record is.
fn recorded(curve: &SketchEntity, place: Place, candidate: &SketchEntity) -> bool {
    if candidate.projection_instance() != curve.projection_instance() {
        return false;
    }
    let record = match (place, curve.endpoint_refs.as_slice(), &curve.center_ref) {
        (Place::Start, [start, _], _) => start,
        (Place::End, [_, end], _) => end,
        (Place::Center, _, Some(center)) => center,
        (Place::Center, _, None) => return true,
        _ => return false,
    };
    candidate.native_ref.as_ref() == Some(record)
}

impl Points {
    /// The points of the curves of `entities` that `kinds` name, and the
    /// entities that stand at a point of a curve within `linear`.
    pub(super) fn new<'k>(
        ctx: &DecodeContext<'_>,
        entities: &[&SketchEntity],
        kinds: impl IntoIterator<Item = &'k Kind>,
        linear: f64,
    ) -> Result<Self, ResourceLimit> {
        let mut out = Self::default();
        out.stand(ctx, entities, linear)?;
        for locus in kinds.into_iter().flat_map(loci) {
            out.name(ctx, locus, entities)?;
        }
        Ok(out)
    }

    fn stand(
        &mut self,
        ctx: &DecodeContext<'_>,
        entities: &[&SketchEntity],
        linear: f64,
    ) -> Result<(), ResourceLimit> {
        let points = entities
            .iter()
            .filter_map(|entity| Some((*entity, point(entity)?)))
            .collect::<Vec<_>>();
        for curve in entities.iter().filter(|curve| point(curve).is_none()) {
            for place in [Place::Start, Place::End, Place::Center] {
                let Some(at) = position(ctx, &curve.geometry, place)? else {
                    continue;
                };
                let mut hits = points
                    .iter()
                    .filter(|(_, stored)| {
                        (stored.u - at.u).portable_hypot(stored.v - at.v) <= linear
                    })
                    .filter(|(candidate, _)| recorded(curve, place, candidate))
                    .map(|(candidate, _)| candidate.id().clone())
                    .collect::<Vec<_>>();
                match (hits.pop(), hits.is_empty()) {
                    (Some(hit), true) => self.standing.push((curve.id().clone(), place, hit)),
                    (Some(hit), false) => {
                        hits.push(hit);
                        self.ambiguous.push((curve.id().clone(), place, hits));
                    }
                    (None, _) => {}
                }
            }
        }
        Ok(())
    }

    /// Finds the entity that states `locus`: the entity that stands there, the
    /// point entity whose own point it is, or a point minted for it.
    fn name(
        &mut self,
        ctx: &DecodeContext<'_>,
        locus: &SketchLocus,
        entities: &[&SketchEntity],
    ) -> Result<(), ResourceLimit> {
        let Some((id, place)) = Place::of(locus) else {
            return Ok(());
        };
        if self.named(locus).is_some() || self.unplaced.contains(locus) {
            return Ok(());
        }
        let standing = self
            .standing
            .iter()
            .find(|(curve, at, _)| curve == id && *at == place)
            .map_or(id, |(_, _, standing)| standing);
        let entity = entities.iter().find(|entity| entity.id() == standing);
        let named = match entity.map(|entity| (entity, point(entity))) {
            Some((_, Some(position))) => Some((standing.clone(), position, None)),
            Some((curve, None)) => {
                let minted = SketchEntityId::mint(format!("{}:{}", id.as_str(), place.name()))
                    .ok()
                    .filter(|minted| entities.iter().all(|entity| entity.id() != minted));
                position(ctx, &curve.geometry, place)?
                    .zip(minted)
                    .map(|(position, minted)| (minted, position, Some((id.clone(), place))))
            }
            None => None,
        };
        match named {
            Some((entity, position, minted)) => self.named.push(NamedPoint {
                locus: locus.clone(),
                entity,
                position,
                minted,
            }),
            None => self.unplaced.push(locus.clone()),
        }
        Ok(())
    }

    fn named(&self, locus: &SketchLocus) -> Option<&NamedPoint> {
        self.named.iter().find(|named| &named.locus == locus)
    }

    /// The operand of the point of a curve that `locus` names.
    pub(super) fn operand(&self, locus: &SketchLocus) -> Option<Operand<Planar>> {
        self.named(locus)
            .map(|named| Operand::Entity(named.entity.clone()))
    }

    /// The position of the point of a curve that `locus` names.
    pub(super) fn position(&self, locus: &SketchLocus) -> Option<[f64; 2]> {
        self.named(locus)
            .map(|named| [named.position.u, named.position.v])
    }

    /// Whether `kind` names a point of a curve that no entity states.
    pub(super) fn unplaced(&self, kind: &Kind) -> bool {
        loci(kind).any(|locus| self.unplaced.contains(locus))
    }

    /// The points of curves where `point` stands, in the order of the curves'
    /// ids.
    pub(super) fn roles(&self, point: &SketchEntityId) -> Vec<EntityRole<Planar>> {
        let mut roles = self
            .standing
            .iter()
            .filter(|(_, _, standing)| standing == point)
            .collect::<Vec<_>>();
        roles.sort_by_key(|(curve, place, _)| (curve.as_str(), *place));
        roles
            .into_iter()
            .map(|(curve, place, _)| EntityRole {
                of: curve.clone(),
                role: place.role(),
            })
            .collect()
    }

    /// The points of curves where several entities stand alike, each as text
    /// that names those entities.
    pub(super) fn ambiguous(&self) -> impl Iterator<Item = String> + '_ {
        self.ambiguous.iter().map(|(curve, place, candidates)| {
            let candidates = candidates
                .iter()
                .map(SketchEntityId::as_str)
                .collect::<Vec<_>>();
            format!(
                "the {} of {curve} ({})",
                place.name(),
                candidates.join(", ")
            )
        })
    }

    /// The points minted for the relations of the sketch.
    pub(super) fn minted<'a>(
        &'a self,
        sketch: &'a SketchId,
    ) -> impl Iterator<Item = Entity<Planar>> + 'a {
        self.named.iter().filter_map(|named| {
            let (curve, place) = named.minted.as_ref()?;
            Some(Entity {
                id: named.entity.clone(),
                sketch: sketch.clone(),
                definition: EntityDefinition::Free(PlanarCurve::Point(named.position)),
                roles: vec![EntityRole {
                    of: curve.clone(),
                    role: place.role(),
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
}

/// The loci that `kind` names.
fn loci(kind: &Kind) -> impl Iterator<Item = &SketchLocus> {
    kind.named().into_iter().filter_map(|named| match named {
        Named::Locus(locus) => Some(locus),
        Named::Entity(_) => None,
    })
}
