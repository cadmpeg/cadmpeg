// SPDX-License-Identifier: Apache-2.0
//! The curves of a Sketch that the stored rings of an Extrude name, and the
//! curves that these rings could name and do not.

use std::collections::BTreeSet;

use cadmpeg_f3d_native::history_records::fast_map::{FastMap, FastSet};
use cadmpeg_f3d_native::ids::{native_stream, neutral_sketch_curve_id};
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
use cadmpeg_f3d_native::records::topology::sketch_profile::DesignSketchProfileOperand;
use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::numeric::planar::segment::PlanarSegment;

use super::stored_rings::{member_selections, Entry, Loop, Ring, StoredRegion};
use super::transition_check::{lies_on, profile_groups};
use super::{ScopedExtrudeProfileResolution, SketchCurveSelectionResolution};
use crate::design::geometry::counted_incidence::named_pieces::{parts_of_ring, NamedPart};
use crate::design::geometry::sketch_geometry_parameter_range;
use crate::design::profiles::SketchProfileBoundaryUse;
use crate::design::sketches::{Sketch, SketchEntityUse, SketchGeometry};
use cadmpeg_ir::design::ops::sketch::PlanarCurve;

/// How much of the parameter range of a curve the pieces of it can miss by
/// rounding.
const WHOLE_RANGE_SLACK: f64 = 1.0e-9;

/// A curve with the length of its whole parameter range.
type WholeCurve = (SketchEntityId, f64);

pub(super) struct RingNames {
    named: Vec<(SketchEntityId, PlanarSegment)>,
    omitted: FastSet<SketchEntityId>,
    /// The curves of each stored hole ring in which no exterior ring picks a part.
    holes: Vec<Vec<WholeCurve>>,
    /// The rings of the picked parts, with every curve that they name.
    parts: Vec<Ring>,
}

impl RingNames {
    #[cfg(test)]
    pub(super) fn new(
        named: Vec<(SketchEntityId, PlanarSegment)>,
        omitted: FastSet<SketchEntityId>,
    ) -> Self {
        Self {
            named,
            omitted,
            holes: Vec::new(),
            parts: Vec::new(),
        }
    }

    #[cfg(test)]
    pub(super) fn with_parts(self, parts: Vec<Ring>) -> Self {
        Self { parts, ..self }
    }

    #[cfg(test)]
    pub(super) fn with_holes(self, holes: Vec<Vec<(SketchEntityId, f64)>>) -> Self {
        Self { holes, ..self }
    }

    /// The names of the rings of `scope` in `sketch`. A persistent identity is
    /// a value of a counter, so a curve with an identity below a named one was
    /// there when the rings were stored. `None` when a ring is not read, when
    /// the Sketch holds no named curve, or when a named curve is no line,
    /// circle or arc.
    pub(super) fn of_extrude(
        scope: &DesignParameterScope,
        sketch: &Sketch,
        selection: &SketchCurveSelectionResolution<'_>,
        resolution: ScopedExtrudeProfileResolution<'_>,
    ) -> Option<Self> {
        let stream = native_stream(&scope.id)?;
        let (owner, names) = operand_names(scope).or_else(|| group_names(scope, selection))?;
        let highest = names.iter().copied().max()?;
        let mut named = Vec::new();
        let mut omitted = FastSet::default();
        for curve in selection.paths.curve_identities.iter().filter(|curve| {
            native_stream(&curve.id) == Some(stream) && curve.owner_reference == Some(owner)
        }) {
            let primary = curve.primary_id.get();
            let id = neutral_sketch_curve_id(&sketch.id, primary, curve.secondary_id);
            let entity = resolution
                .profile_work
                .find_entity(resolution.entities, &id)
                .filter(|entity| !entity.construction);
            let Some(entity) = entity else {
                continue;
            };
            if names.contains(&primary) {
                named.push((id, entity.geometry.whole_segment()?));
            } else if primary < highest && curve.tail_marker != Some(1) {
                omitted.insert(id);
            }
        }
        let whole_curve = |(primary, secondary): (u64, u64)| {
            let id = neutral_sketch_curve_id(&sketch.id, primary, secondary);
            let entity = resolution
                .profile_work
                .find_entity(resolution.entities, &id)
                .filter(|entity| !entity.construction)?;
            let range = match &entity.geometry {
                SketchGeometry::Curve(PlanarCurve::Circle { .. }) => std::f64::consts::TAU,
                geometry => {
                    let [from, to] = sketch_geometry_parameter_range(geometry)?;
                    (to - from).abs()
                }
            };
            Some((id, range))
        };
        let stored = stored_regions(scope, selection).unwrap_or_default();
        let parts = rings_of_parts(&stored)
            .map(|ring| {
                let entries = ring.entries.iter().map(|entry| {
                    let (primary, secondary) = entry.identity();
                    let use_ = SketchEntityUse {
                        entity: neutral_sketch_curve_id(&sketch.id, primary, secondary),
                        reversed: entry.reversed,
                    };
                    (use_, entry.piece)
                });
                entries.collect::<Ring>()
            })
            .collect();
        let holes = hole_rings(&stored, |name| whole_curve(name).is_some())
            .into_iter()
            .filter_map(|ring| ring.into_iter().map(whole_curve).collect())
            .collect();
        (!named.is_empty()).then_some(Self {
            named,
            omitted,
            holes,
            parts,
        })
    }

    /// The sides that the rings of the picked parts name. `None` when the work
    /// budget is exhausted.
    pub(super) fn sides(
        &self,
        resolution: ScopedExtrudeProfileResolution<'_>,
    ) -> Option<NamedSides<'_>> {
        let mut parts = FastMap::<_, Vec<_>>::default();
        let mut unread = FastSet::default();
        for ring in &self.parts {
            let read = parts_of_ring(
                ring,
                resolution.entities,
                resolution.linear_tolerance,
                resolution.profile_work,
            )?;
            for part in read.parts {
                parts.entry(part.curve.clone()).or_default().push(part);
            }
            unread.extend(read.unread);
        }
        Some(NamedSides {
            parts,
            unread,
            omitted: &self.omitted,
        })
    }

    /// Whether `boundary` is a stored hole ring: it runs along each curve of
    /// the ring from end to end, and along no other curve.
    pub(super) fn bound_hole(&self, boundary: &[SketchProfileBoundaryUse]) -> bool {
        self.holes.iter().any(|ring| {
            let is_whole = |(curve, range): &WholeCurve| {
                let covered = boundary
                    .iter()
                    .filter(|use_| use_.entity == *curve)
                    .map(|use_| {
                        let [from, to] = use_.parameter_range.endpoints();
                        (to - from).abs()
                    })
                    .sum::<f64>();
                covered >= range * (1.0 - WHOLE_RANGE_SLACK)
            };
            ring.iter().all(is_whole)
                && boundary
                    .iter()
                    .all(|use_| ring.iter().any(|(curve, _)| *curve == use_.entity))
        })
    }

    /// Whether the rings could name `curve` and name no curve at `point` of it.
    pub(super) fn omit(&self, curve: &SketchEntityId, point: Point2, tolerance: f64) -> bool {
        self.omitted.contains(curve)
            && self
                .named
                .iter()
                .all(|(_, named)| named.distance(point) > tolerance)
    }

    /// Whether a named curve lies on a curve of `idle` and on none of `picked`.
    /// The rings then name a side of a region that is not picked, as when a
    /// lost curve divided that region.
    pub(super) fn claim(
        &self,
        idle: &FastSet<&SketchEntityId>,
        picked: &FastSet<&SketchEntityId>,
        resolution: ScopedExtrudeProfileResolution<'_>,
    ) -> bool {
        self.named.iter().any(|(curve, _)| {
            lies_on(curve, idle.iter().copied(), resolution)
                && !lies_on(curve, picked.iter().copied(), resolution)
        })
    }
}

fn stored_regions(
    scope: &DesignParameterScope,
    selection: &SketchCurveSelectionResolution<'_>,
) -> Option<Vec<StoredRegion>> {
    let operand = scope
        .extrude_profile()
        .and_then(DesignSketchProfileOperand::planar_region_selection);
    if let Some(operand) = operand {
        let regions = operand.selected_regions();
        return Some(regions.iter().map(StoredRegion::of_operand).collect());
    }
    let mut groups = profile_groups(scope, selection);
    let (Some(group), None) = (groups.next(), groups.next()) else {
        return None;
    };
    let mut regions = Vec::new();
    for member in member_selections(group, selection.paths.profile_curves) {
        for group in &member?.groups {
            regions.push(StoredRegion::of_selection(group)?);
        }
    }
    Some(regions)
}

/// Where the rings of the picked parts name a piece of a curve.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Named {
    /// With the picked area on the asked side.
    Here,
    /// With the picked area on the other side alone.
    Across,
    /// On no side, of a curve that is as old as the rings.
    Nowhere,
    /// On no side, of a curve that can be later than the rings.
    Later,
}

/// The parts of the curves of a Sketch that the rings of the picked parts name.
pub(super) struct NamedSides<'a> {
    parts: FastMap<SketchEntityId, Vec<NamedPart>>,
    /// The curves of which the rings name parts that are not known.
    unread: FastSet<SketchEntityId>,
    omitted: &'a FastSet<SketchEntityId>,
}

impl NamedSides<'_> {
    /// How the rings name `curve` at `parameter`, asked for the area on its left
    /// or on its right. `None` when a ring names it at a part that is not known.
    pub(super) fn beside(
        &self,
        curve: &SketchEntityId,
        parameter: f64,
        on_left: bool,
    ) -> Option<Named> {
        let parts = self.parts.get(curve);
        let mut across = false;
        for part in parts.into_iter().flatten() {
            if part.holds(parameter) {
                if part.reversed != on_left {
                    return Some(Named::Here);
                }
                across = true;
            }
        }
        if self.unread.contains(curve) {
            return None;
        }
        if across {
            return Some(Named::Across);
        }
        let is_old = parts.is_some() || self.omitted.contains(curve);
        Some(if is_old { Named::Nowhere } else { Named::Later })
    }
}

/// The rings of the picked parts. The first region of a group with further
/// regions repeats their curves.
fn rings_of_parts(regions: &[StoredRegion]) -> impl Iterator<Item = &Loop> {
    regions.iter().flat_map(|region| {
        let own = std::slice::from_ref(&region.first);
        let parts = if region.further.is_empty() {
            own
        } else {
            region.further.as_slice()
        };
        parts.iter().flatten()
    })
}

/// The curves of each hole ring around the picked area. An exterior ring that
/// has a curve of the hole ring, and beside its curves only ones that the Sketch
/// no longer holds, bounds a picked part of the hole. That hole ring is left out.
fn hole_rings(
    regions: &[StoredRegion],
    is_held: impl Fn((u64, u64)) -> bool,
) -> Vec<BTreeSet<(u64, u64)>> {
    let curves = |ring: &Loop| {
        let names = ring.entries.iter().map(Entry::identity);
        names.collect::<BTreeSet<_>>()
    };
    let exteriors = regions
        .iter()
        .flat_map(|region| region.first.iter().chain(region.further.iter().flatten()))
        .filter(|ring| ring.outer)
        .map(curves)
        .collect::<Vec<_>>();
    let is_picked = |hole: &BTreeSet<(u64, u64)>| {
        exteriors.iter().any(|ring| {
            !ring.is_disjoint(hole)
                && ring
                    .iter()
                    .all(|name| hole.contains(name) || !is_held(*name))
        })
    };
    regions
        .iter()
        .flat_map(|region| &region.first)
        .filter(|ring| !ring.outer)
        .map(curves)
        .filter(|ring| !ring.is_empty() && !is_picked(ring))
        .collect()
}

/// The owner of the curves and the primary identities that the rings name.
type Names = (u32, FastSet<u64>);

fn operand_names(scope: &DesignParameterScope) -> Option<Names> {
    let operand = scope.extrude_profile()?;
    let owner = u32::try_from(operand.entity_id.suffix()).ok()?;
    let regions = operand.planar_region_selection()?.selected_regions();
    let names = regions
        .iter()
        .flat_map(|region| region.own.iter().chain(region.atomic.iter().flatten()))
        .flat_map(|ring| &ring.members)
        .map(|member| u64::from(member.curve_primary_id.get()))
        .collect();
    Some((owner, names))
}

fn group_names(
    scope: &DesignParameterScope,
    selection: &SketchCurveSelectionResolution<'_>,
) -> Option<Names> {
    let mut groups = profile_groups(scope, selection);
    let (Some(group), None) = (groups.next(), groups.next()) else {
        return None;
    };
    let mut owner = None;
    let mut names = FastSet::default();
    for member in member_selections(group, selection.paths.profile_curves) {
        let member = member?;
        let member_owner = member.owner_text.parse::<u32>().ok()?;
        if *owner.get_or_insert(member_owner) != member_owner {
            return None;
        }
        names.extend(
            member
                .groups
                .iter()
                .flat_map(|group| std::iter::once(&group.region).chain(&group.further))
                .flatten()
                .flat_map(|ring| &ring.entries)
                .map(|entry| entry.primary_id),
        );
    }
    Some((owner?, names))
}

#[cfg(test)]
mod tests;
