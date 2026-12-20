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

use std::collections::{BTreeSet, HashMap, HashSet};
use std::f64::consts::TAU;

use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
use cadmpeg_ir::design::ops::sketch::{
    EntityDefinition, EntityForm, Planar, PlanarCurve, SketchEntity,
};
use cadmpeg_ir::design::regions::{ArrangedEntity, Arrangement, Face, FaceUse};
use cadmpeg_ir::design::selection::{BoundaryUse, PickTarget, SketchRegion};

use super::sketch::{pick, selection};

#[cfg(test)]
mod tests;

/// How a `Sketch` pick's regions differ from the stored profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Difference {
    /// The pick extrudes a region outside the stored profile.
    Extra,
    /// A curve of the stored profile closes no region of the sketch, so the
    /// pick leaves out a region of the stored profile.
    Missing,
    /// The pick leaves out a region of the stored profile, as a loop inside
    /// the profile cuts a hole there.
    Hole,
    /// Curves outside the stored loops only split a region of the stored
    /// profile that the pick extrudes: the same solid with internal edges.
    InternalEdge,
    /// A curve outside the stored loops lies along a curve of them.
    Duplicate,
    /// Curves outside the stored loops, or parts of them past a contact,
    /// close no region, so the pick leaves them out.
    Dangling,
    /// Curves outside the stored loops close regions with loops that meet,
    /// so which of them the pick extrudes is not established.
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

/// Why the check did not compare a `Sketch` pick's regions with the stored
/// profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Unchecked {
    /// The sketch holds no curve other than points and construction curves,
    /// so the pick takes no region.
    NoProfileCurve,
    /// The decoder resolved no profile loop for the sketch.
    NoStoredLoop,
    /// A curve is no line, arc or circle.
    CurveKind,
    /// A curve states no solved form, or an arc has no sweep.
    Unplaced,
    /// A block instance has no stated copies to compare.
    BlockInstance,
    /// The sketch holds more curves than the check tests.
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

/// The curve of each non-construction entity of `sketch` other than a
/// point.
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
    for entity in entities
        .iter()
        .filter(|entity| &entity.sketch == sketch && entity.construction != Some(true))
    {
        let curve = match &entity.definition {
            EntityDefinition::Free(curve) => curve,
            EntityDefinition::Defined { form, .. }
                if matches!(form.as_ref(), EntityForm::BlockInstance(_)) =>
            {
                if represented_instances.contains(&entity.id) {
                    continue;
                }
                return Err(Unchecked::BlockInstance);
            }
            EntityDefinition::Defined { solved, .. } => {
                solved.as_ref().ok_or(Unchecked::Unplaced)?
            }
        };
        if !matches!(curve, PlanarCurve::Point(_)) {
            curves.insert(&entity.id, curve);
        }
    }
    Ok(curves)
}

/// The curves of a sketch by their entities.
type Curves<'a> = HashMap<&'a SketchEntityId, &'a PlanarCurve>;

/// A curve as the arrangement reads it.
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
            curve: Some(std::borrow::Cow::Borrowed(drawn.curve)),
        }
    }
}

/// The arrangement of `curves`, where the curves that `first` names come
/// before the others, so that they name the pieces they share.
pub(crate) fn arrange(
    sketch: &SketchId,
    curves: &Curves<'_>,
    first: impl Fn(&SketchEntityId) -> bool,
) -> Result<Arrangement, Unchecked> {
    let mut drawn = Vec::with_capacity(curves.len());
    for (&id, &curve) in curves {
        match curve {
            PlanarCurve::Line { .. } | PlanarCurve::Circle { .. } => {}
            PlanarCurve::Arc { start, end, .. } => {
                if (end.get() - start.get()).rem_euclid(TAU) == 0.0 {
                    return Err(Unchecked::Unplaced);
                }
            }
            _ => return Err(Unchecked::CurveKind),
        }
        drawn.push(Drawn { id, sketch, curve });
    }
    drawn.sort_by_key(|drawn| (!first(drawn.id), drawn.id));
    Arrangement::new(&drawn, sketch).map_err(|_| Unchecked::Budget)
}

/// The faces of `arrangement`.
fn faces(arrangement: &Arrangement) -> Result<&[Face], Unchecked> {
    let faces = arrangement.faces().map_err(|_| Unchecked::Budget)?;
    Ok(faces.faces())
}

/// The edge of each piece of `entity` that bounds a face.
fn borders<'a>(arrangement: &'a Arrangement, entity: &SketchEntityId) -> &'a [Option<usize>] {
    arrangement.borders(entity).unwrap_or_default()
}

/// The curves that bound each closed region of the sketch whose curves are
/// `curves`.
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

/// The faces that `picks` take.
pub(crate) fn taken(
    arrangement: &Arrangement,
    picks: impl Iterator<Item = PickTarget>,
) -> Option<Vec<BTreeSet<usize>>> {
    let picks = selection(picks.map(pick).collect()).ok()?;
    arrangement.taken(&picks).ok()
}

/// The closed chains of `curves`, the curves of `arrangement`, where each
/// curve is in one and no curve touches another between its ends: each chain
/// by its curves in walking order, the chains by their first curve. `None`
/// where the curves are no such set.
pub(crate) fn whole_chains<'a>(
    arrangement: &Arrangement,
    curves: &Curves<'a>,
) -> Option<Vec<Vec<&'a SketchEntityId>>> {
    let mut held = HashSet::new();
    let mut chains = Vec::new();
    for face in faces(arrangement).ok()? {
        if face.pinched || !face.open.is_empty() || !face.outer.iter().all(whole) {
            return None;
        }
        let mut uses = face.outer.iter().collect::<Vec<_>>();
        let first = (0..uses.len()).min_by_key(|&index| &uses[index].entity)?;
        uses.rotate_left(first);
        if uses[0].reversed {
            uses[1..].reverse();
        }
        let chain = uses
            .into_iter()
            .map(|usage| Some(*curves.get_key_value(&usage.entity)?.0))
            .collect::<Option<Vec<_>>>()?;
        if !chain.iter().all(|&entity| held.insert(entity)) {
            return None;
        }
        chains.push(chain);
    }
    chains.sort_by_key(|chain| chain[0]);
    (held.len() == curves.len()).then_some(chains)
}

/// Whether the use is of a whole curve that no other repeats.
fn whole(usage: &FaceUse) -> bool {
    usage.fragment.is_none() && !usage.doubled
}

/// How the closed regions of the sketch whose curves are `curves` differ
/// from the stored profile `loops`, in order; empty where they agree.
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

/// The regions that the stored profile `loops` bound alternately, where the
/// loops are closed chains of whole curves of `curves` that meet no other.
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
    // The loop that a ring runs.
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
    let held = regions
        .iter()
        .map(|(_, holes)| 1 + holes.len())
        .sum::<usize>();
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
    });
    Some(regions.collect())
}

/// The faces of the arrangement of `curves` that the stored profile `loops`
/// bound, each as a region of the pieces of curves its rings run. Unlike
/// [`stored_regions`], the loops can run parts of curves that other curves
/// cut. `None` where the loops bound no face.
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
    let uses = |ring: &Vec<FaceUse>| {
        ring.iter()
            .map(|usage| BoundaryUse {
                entity: usage.entity.clone(),
                fragment: usage.fragment,
                reversed: Some(usage.reversed),
            })
            .collect::<Vec<_>>()
    };
    let regions = bounded
        .into_iter()
        .map(|face| {
            let face = faces.get(face)?;
            Some(SketchRegion {
                outer: uses(&face.outer),
                holes: face.holes.iter().map(uses).collect(),
            })
        })
        .collect::<Option<Vec<_>>>()?;
    Some(regions)
}

/// The curves of `state_zero`, where a curve of `live` closes in the whole
/// sketch and closes nothing without them, and where the sketch holds more
/// curves than the check compares; empty elsewhere.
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
