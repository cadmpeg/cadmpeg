// SPDX-License-Identifier: Apache-2.0
//! Whether the closed regions of a whole-sketch extrude's `Sketch` pick are
//! the profile the decoder resolved from the stored records (§6 "Sources",
//! "Loops"; §6.1 "Profiles and regions").
//!
//! A `SolidWorks` extrude states no loop rule, so its `Sketch` pick takes the
//! regions its sketch's closed loops bound alternately. The stored profile
//! loops are the contours `SolidWorks` extruded. The check compares the faces
//! of the sketch's arrangement that the two take, and what the curves outside
//! the stored loops bound. It only reports: the pick stays the `Sketch` pick.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeSet, HashMap, HashSet};
use std::f64::consts::TAU;

use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
use cadmpeg_ir::design::ops::sketch::{
    EntityDefinition, EntityForm, Planar, PlanarCurve, SketchEntity,
};
use cadmpeg_ir::design::regions::{ArrangedEntity, Arrangement, EntityRole, Face, FaceUse};
use cadmpeg_ir::design::selection::{BoundaryUse, PickTarget, Picked, SketchRegion};

use super::sketch::selection;

pub(super) mod contours;

#[cfg(test)]
mod tests;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Difference {
    Extra,
    Missing,
    Hole,
    InternalEdge,
    Duplicate,
    Dangling,
    LoopsMeet,
}

impl Difference {
    pub(super) fn text(self) -> &'static str {
        match self {
            Self::Extra => "extra region outside the stored profile",
            Self::Missing => "missing region, a stored profile curve closes no region",
            Self::Hole => "missing region, the pick leaves out a region of the stored profile",
            Self::InternalEdge => "only internal edges inside the stored profile, the same solid",
            Self::Duplicate => "duplicate curve, a curve repeats a stored profile curve",
            Self::Dangling => "dangling curves or curve ends, which close no region",
            Self::LoopsMeet => "curves outside the stored profile close regions that meet others",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Unchecked {
    NoProfileCurve,
    NoStoredLoop,
    CurveKind,
    Unplaced,
    BlockInstance,
    Budget,
}

impl Unchecked {
    pub(super) fn text(self) -> &'static str {
        match self {
            Self::NoProfileCurve => "the sketch holds no profile curve",
            Self::NoStoredLoop => "no stored profile loop",
            Self::CurveKind => "a curve other than a line, an arc or a circle",
            Self::Unplaced => "a curve the check cannot place",
            Self::BlockInstance => "a block instance the check cannot place",
            Self::Budget => "more curves than the check compares",
        }
    }
}

pub(crate) fn curves<'a>(
    sketch: &SketchId,
    entities: &'a [SketchEntity<Planar>],
) -> Result<HashMap<&'a SketchEntityId, &'a PlanarCurve>, Unchecked> {
    let represented_instances = entities
        .iter()
        .filter(|entity| &entity.sketch == sketch)
        .filter_map(|entity| match &entity.definition {
            EntityDefinition::Defined { form, .. } => match form.as_ref() {
                EntityForm::Instanced { instance, .. } => Some(instance),
                _ => None,
            },
            EntityDefinition::Free(_) => None,
        })
        .collect::<HashSet<_>>();
    let mut curves = HashMap::new();
    for entity in entities.iter().filter(|entity| &entity.sketch == sketch) {
        let arranged = ArrangedEntity::from(entity);
        match arranged.role() {
            EntityRole::Construction | EntityRole::Point => continue,
            EntityRole::NonCurve => {
                if matches!(
                    &entity.definition,
                    EntityDefinition::Defined { form, .. }
                        if matches!(form.as_ref(), EntityForm::BlockInstance(_))
                ) {
                    if represented_instances.contains(&entity.id) {
                        continue;
                    }
                    return Err(Unchecked::BlockInstance);
                }
                let curve = entity
                    .definition
                    .solved_curve()
                    .ok_or(Unchecked::Unplaced)?;
                curves.insert(&entity.id, curve);
            }
            EntityRole::Curve => {
                let curve = entity
                    .definition
                    .solved_curve()
                    .ok_or(Unchecked::Unplaced)?;
                curves.insert(&entity.id, curve);
            }
        }
    }
    Ok(curves)
}

type Curves<'a> = HashMap<&'a SketchEntityId, &'a PlanarCurve>;

struct Drawn<'a> {
    id: &'a SketchEntityId,
    sketch: &'a SketchId,
    curve: &'a PlanarCurve,
}

impl<'a> From<&'a Drawn<'_>> for ArrangedEntity<'a> {
    fn from(drawn: &'a Drawn<'_>) -> Self {
        Self {
            id: drawn.id,
            sketch: drawn.sketch,
            construction: false,
            point: false,
            non_curve: false,
            curve: Some(std::borrow::Cow::Borrowed(drawn.curve)),
        }
    }
}

pub(crate) fn arrange(
    sketch: &SketchId,
    curves: &Curves<'_>,
    first: impl Fn(&SketchEntityId) -> bool,
) -> Result<Arrangement, Unchecked> {
    let round = |curve: &PlanarCurve| {
        matches!(
            curve,
            PlanarCurve::Line { .. } | PlanarCurve::Circle { .. } | PlanarCurve::Arc { .. }
        )
    };
    if !curves.values().all(|curve| round(curve)) {
        return Err(Unchecked::CurveKind);
    }
    arrange_all(sketch, curves, first)
}

/// The arrangement of `curves`, of which some can be ellipses and splines.
fn arrange_all(
    sketch: &SketchId,
    curves: &Curves<'_>,
    first: impl Fn(&SketchEntityId) -> bool,
) -> Result<Arrangement, Unchecked> {
    let mut drawn = Vec::with_capacity(curves.len());
    for (&id, &curve) in curves {
        if let PlanarCurve::Arc { start, end, .. } = curve {
            if f64::rem_euclid(end.get() - start.get(), TAU) == 0.0 {
                return Err(Unchecked::Unplaced);
            }
        }
        drawn.push(Drawn { id, sketch, curve });
    }
    drawn.sort_by_key(|drawn| (!first(drawn.id), drawn.id));
    Arrangement::new(&drawn, sketch).map_err(|_| Unchecked::Budget)
}

fn faces(arrangement: &Arrangement) -> Result<&[Face], Unchecked> {
    let faces = arrangement.faces().map_err(|_| Unchecked::Budget)?;
    Ok(faces.faces())
}

fn borders<'a>(arrangement: &'a Arrangement, entity: &SketchEntityId) -> &'a [Option<usize>] {
    arrangement.borders(entity).unwrap_or_default()
}

pub(crate) fn region_curves(
    sketch: &SketchId,
    curves: &Curves<'_>,
) -> Option<Vec<HashSet<SketchEntityId>>> {
    let arrangement = arrange(sketch, curves, |_| false).ok()?;
    Some(
        faces(&arrangement)
            .ok()?
            .iter()
            .map(|face| {
                rings(face)
                    .flatten()
                    .map(|usage| usage.entity.clone())
                    .collect()
            })
            .collect(),
    )
}

pub(crate) fn taken(
    arrangement: &Arrangement,
    picks: impl Iterator<Item = PickTarget>,
) -> Option<Vec<BTreeSet<usize>>> {
    let picks = selection(picks.map(Picked::new).collect()).ok()?;
    arrangement.taken(&picks).ok()
}

pub(crate) fn whole_chains(arrangement: &Arrangement) -> Option<Vec<Vec<&SketchEntityId>>> {
    let mut chains = arrangement
        .whole_loops()?
        .into_iter()
        .map(|held| {
            let mut uses = held.uses.iter().collect::<Vec<_>>();
            let first = (0..uses.len()).min_by_key(|&index| &uses[index].entity)?;
            uses.rotate_left(first);
            if uses[0].reversed {
                uses[1..].reverse();
            }
            Some(uses.into_iter().map(|usage| &usage.entity).collect())
        })
        .collect::<Option<Vec<Vec<_>>>>()?;
    chains.sort_by_key(|chain| chain[0]);
    Some(chains)
}

fn whole(usage: &FaceUse) -> bool {
    usage.fragment.is_none() && !usage.doubled
}

pub(super) fn check(
    sketch: &SketchId,
    loops: &[Vec<SketchEntityId>],
    curves: &Curves<'_>,
) -> Result<Vec<Difference>, Unchecked> {
    if curves.is_empty() {
        return Err(Unchecked::NoProfileCurve);
    }
    if loops.is_empty() {
        return Err(Unchecked::NoStoredLoop);
    }
    let stored = loops.iter().flatten().collect::<HashSet<_>>();
    let arrangement = arrange(sketch, curves, |entity| stored.contains(entity))?;
    let faces = faces(&arrangement)?;
    let mut found = BTreeSet::new();
    let mut edges = HashSet::<usize>::new();
    for &entity in &stored {
        let borders = borders(&arrangement, entity);
        if borders.iter().all(Option::is_none) {
            found.insert(Difference::Missing);
        }
        edges.extend(borders.iter().flatten());
    }
    let mut divides = false;
    for &entity in curves.keys().filter(|entity| !stored.contains(*entity)) {
        for edge in borders(&arrangement, entity) {
            match edge {
                None => {
                    found.insert(Difference::Dangling);
                }
                Some(edge) if edges.contains(edge) => {
                    found.insert(Difference::Duplicate);
                }
                Some(_) => divides = true,
            }
        }
    }
    let drawn = stored.iter().filter(|entity| curves.contains_key(*entity));
    let drawn = drawn.copied().collect::<Vec<_>>();
    if divides && !drawn.is_empty() {
        let picked = taken(
            &arrangement,
            std::iter::once(PickTarget::Sketch(sketch.clone())),
        );
        let profile = taken(
            &arrangement,
            drawn
                .into_iter()
                .map(|entity| PickTarget::SketchEntity(entity.clone())),
        );
        match (picked, profile) {
            (Some(picked), Some(profile)) => {
                let union = |regions: Vec<BTreeSet<usize>>| {
                    regions.into_iter().flatten().collect::<BTreeSet<_>>()
                };
                let (picked, profile) = (union(picked), union(profile));
                if !picked.is_subset(&profile) {
                    found.insert(Difference::Extra);
                }
                if !profile.is_subset(&picked) {
                    found.insert(Difference::Hole);
                }
                let mut beside = HashSet::new();
                let inner = picked
                    .intersection(&profile)
                    .flat_map(|&face| rings(&faces[face]).flatten())
                    .filter(|usage| !stored.contains(&usage.entity));
                for usage in inner {
                    let piece = usage.fragment.map_or(0, |fragment| fragment.index);
                    if !beside.insert((&usage.entity, piece)) {
                        found.insert(Difference::InternalEdge);
                    }
                }
            }
            _ => {
                found.insert(Difference::LoopsMeet);
            }
        }
    }
    Ok(found.into_iter().collect())
}

fn rings(face: &Face) -> impl Iterator<Item = &Vec<FaceUse>> {
    std::iter::once(&face.outer).chain(&face.holes)
}

pub(super) fn stored_regions(
    sketch: &SketchId,
    loops: &[Vec<SketchEntityId>],
    curves: &Curves<'_>,
) -> Option<Vec<SketchRegion>> {
    let mut boundary = HashMap::new();
    let mut of = HashMap::new();
    for (index, entity) in loops
        .iter()
        .enumerate()
        .flat_map(|(index, entities)| entities.iter().map(move |entity| (index, entity)))
    {
        boundary.insert(entity, *curves.get(entity)?);
        if of.insert(entity, index).is_some() {
            return None;
        }
    }
    let arrangement = arrange(sketch, &boundary, |_| false).ok()?;
    let faces = faces(&arrangement).ok()?;
    let index = |ring: &Vec<FaceUse>| {
        let index = *of.get(&ring.first()?.entity)?;
        let same = ring.len() == loops[index].len()
            && ring
                .iter()
                .all(|usage| whole(usage) && of.get(&usage.entity) == Some(&index));
        same.then_some(index)
    };
    let picks = boundary
        .keys()
        .map(|entity| PickTarget::SketchEntity((*entity).clone()));
    let mut regions = Vec::new();
    for region in taken(&arrangement, picks)? {
        let [face] = region.into_iter().collect::<Vec<_>>()[..] else {
            return None;
        };
        let face = &faces[face];
        let outer = index(&face.outer)?;
        let mut holes = face.holes.iter().map(index).collect::<Option<Vec<_>>>()?;
        holes.sort_unstable();
        regions.push((outer, holes));
    }
    regions.sort_unstable();
    let held = regions.iter().try_fold(0_usize, |acc, (_, holes)| {
        holes.len().checked_add(1).and_then(|n| acc.checked_add(n))
    })?;
    if regions.is_empty() || held != loops.len() {
        return None;
    }
    let uses = |index: usize| {
        loops[index]
            .iter()
            .map(|entity| BoundaryUse::whole(entity.clone()))
            .collect()
    };
    let regions = regions.into_iter().map(|(outer, holes)| SketchRegion {
        outer: uses(outer),
        holes: holes.into_iter().map(uses).collect(),
        ..SketchRegion::new()
    });
    Some(regions.collect())
}

fn face_region(face: &Face) -> SketchRegion {
    let uses = |ring: &Vec<FaceUse>| {
        let uses = ring.iter().map(|usage| BoundaryUse {
            fragment: usage.fragment,
            reversed: Some(usage.reversed),
            ..BoundaryUse::new(usage.entity.clone())
        });
        uses.collect::<Vec<_>>()
    };
    SketchRegion {
        outer: uses(&face.outer),
        holes: face.holes.iter().map(uses).collect(),
        ..SketchRegion::new()
    }
}

pub(super) fn bounded_regions(
    sketch: &SketchId,
    loops: &[Vec<SketchEntityId>],
    curves: &Curves<'_>,
) -> Option<Vec<SketchRegion>> {
    let stored = loops.iter().flatten().collect::<HashSet<_>>();
    let arrangement = arrange(sketch, curves, |entity| stored.contains(entity)).ok()?;
    let faces = faces(&arrangement).ok()?;
    let drawn = stored
        .iter()
        .filter(|entity| curves.contains_key(**entity))
        .map(|entity| PickTarget::SketchEntity((*entity).clone()));
    let bounded = taken(&arrangement, drawn)?
        .into_iter()
        .flatten()
        .collect::<BTreeSet<_>>();
    if bounded.is_empty() {
        return None;
    }
    let regions = bounded.into_iter();
    regions
        .map(|face| faces.get(face).map(face_region))
        .collect()
}

pub(super) fn needed<'a>(
    sketch: &SketchId,
    live: &Curves<'a>,
    state_zero: &Curves<'a>,
) -> HashSet<&'a SketchEntityId> {
    if state_zero.is_empty() {
        return HashSet::new();
    }
    let mut all = live.clone();
    all.extend(state_zero);
    let closed = |curves: &Curves<'a>| -> Result<HashSet<_>, Unchecked> {
        let arrangement = arrange(sketch, curves, |entity| live.contains_key(entity))?;
        faces(&arrangement)?;
        let closed = live.keys().copied().filter(|entity| {
            let mut edges = borders(&arrangement, entity).iter();
            edges.any(Option::is_some)
        });
        Ok(closed.collect())
    };
    let needed = match closed(&all).and_then(|with| Ok((with, closed(live)?))) {
        Ok((with, without)) => !with.is_subset(&without),
        Err(why) => why == Unchecked::Budget,
    };
    if needed {
        state_zero.keys().copied().collect()
    } else {
        HashSet::new()
    }
}
