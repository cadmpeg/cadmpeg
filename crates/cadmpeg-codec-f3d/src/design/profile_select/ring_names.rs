// SPDX-License-Identifier: Apache-2.0
//! The curves of a Sketch that the stored rings of an Extrude name, and the
//! curves that these rings could name and do not.

use cadmpeg_f3d_native::history_records::fast_map::{FastMap, FastSet};
use cadmpeg_f3d_native::ids::{native_stream, neutral_sketch_curve_id};
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
use cadmpeg_f3d_native::records::topology::sketch_profile::DesignSketchProfileOperand;
use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::numeric::planar::segment::PlanarSegment;

use super::stored_rings::{member_selections, Loop, Ring, StoredRegion};
use super::transition_check::{lies_on, profile_groups};
use super::{ScopedExtrudeProfileResolution, SketchCurveSelectionResolution};
use crate::design::geometry::counted_incidence::named_pieces::{parts_of_ring, NamedPart};
use crate::design::geometry::point_on_sketch_curve;
use crate::design::sketch_curves::{CurveName, SketchCurveIndex};
use crate::design::sketches::{Sketch, SketchEntityUse, SketchGeometry};

/// The course of a named curve.
enum Course {
    Segment(PlanarSegment),
    /// A spline or an ellipse.
    Curved(SketchGeometry),
}

impl Course {
    fn of(geometry: &SketchGeometry) -> Option<Self> {
        if let Some(segment) = geometry.whole_segment() {
            return Some(Self::Segment(segment));
        }
        geometry.curve()?;
        Some(Self::Curved(geometry.clone()))
    }

    fn passes(&self, point: Point2, tolerance: f64) -> bool {
        match self {
            Self::Segment(segment) => segment.distance(point) <= tolerance,
            Self::Curved(geometry) => point_on_sketch_curve(point, geometry, tolerance),
        }
    }
}

pub(super) struct RingNames {
    named: Vec<(SketchEntityId, Course)>,
    omitted: FastSet<SketchEntityId>,
    /// The curves that the exterior rings of the first regions name.
    outline: FastSet<SketchEntityId>,
    /// The rings of the picked parts, with every curve that they name.
    parts: Vec<Ring>,
    /// The curves of names in `parts` that several curves share.
    shared: FastSet<SketchEntityId>,
}

impl RingNames {
    #[cfg(test)]
    pub(super) fn new(
        named: Vec<(SketchEntityId, SketchGeometry)>,
        omitted: FastSet<SketchEntityId>,
    ) -> Self {
        let named = named
            .into_iter()
            .map(|(curve, geometry)| Some((curve, Course::of(&geometry)?)));
        Self {
            named: named.collect::<Option<_>>().expect("curves"),
            omitted,
            outline: FastSet::default(),
            parts: Vec::new(),
            shared: FastSet::default(),
        }
    }

    #[cfg(test)]
    pub(super) fn with_parts(self, parts: Vec<Ring>) -> Self {
        Self { parts, ..self }
    }

    /// The names of the rings of `scope` in `sketch`. A persistent identity is
    /// a value of a counter, so a curve with an identity below a named one was
    /// there when the rings were stored. `None` when a ring is not read, when
    /// the Sketch holds no named curve, or when a named curve is text.
    pub(super) fn of_extrude(
        scope: &DesignParameterScope,
        sketch: &Sketch,
        selection: &SketchCurveSelectionResolution<'_>,
        resolution: ScopedExtrudeProfileResolution<'_>,
        index: &SketchCurveIndex<'_>,
    ) -> Option<Self> {
        let stream = native_stream(&scope.id)?;
        let (owner, names) = operand_names(scope).or_else(|| group_names(scope, selection))?;
        let highest = names.iter().copied().max()?;
        let stored = stored_regions(scope, selection).unwrap_or_default();
        let around = stored
            .iter()
            .flat_map(|region| &region.first)
            .filter(|stored| stored.outer)
            .flat_map(|stored| &stored.entries)
            .map(|entry| entry.primary_id)
            .collect::<FastSet<_>>();
        let mut named = Vec::new();
        let mut omitted = FastSet::default();
        let mut outline = FastSet::default();
        for &curve in index.owner_curves(stream, owner) {
            let primary = curve.primary_id.get();
            let id = index.entity_id(&sketch.id, curve);
            let entity = resolution
                .profile_work
                .find_entity(resolution.entities, &id)
                .filter(|entity| !entity.construction);
            let Some(entity) = entity else {
                continue;
            };
            if names.contains(&primary) {
                if around.contains(&primary) {
                    outline.insert(id.clone());
                }
                named.push((id, Course::of(&entity.geometry)?));
            } else if primary < highest && curve.tail_marker != Some(1) {
                omitted.insert(id);
            }
        }
        let (parts, shared) = resolved_rings(&stored, &sketch.id, index, (stream, owner));
        (!named.is_empty()).then_some(Self {
            named,
            omitted,
            outline,
            parts,
            shared,
        })
    }

    /// The sides that the rings of the picked parts name. `None` when the work
    /// budget is exhausted.
    pub(super) fn sides(
        &self,
        resolution: ScopedExtrudeProfileResolution<'_>,
    ) -> Option<NamedSides<'_>> {
        let mut parts = FastMap::<_, Vec<_>>::default();
        let mut unread = self.shared.clone();
        for ring in &self.parts {
            let read = parts_of_ring(
                ring,
                resolution.entities,
                resolution.linear_tolerance,
                resolution.profile_work,
            )?;
            for part in read.parts {
                if !self.shared.contains(&part.curve) {
                    parts.entry(part.curve.clone()).or_default().push(part);
                }
            }
            unread.extend(read.unread);
        }
        Some(NamedSides {
            parts,
            unread,
            omitted: &self.omitted,
        })
    }

    /// Whether the rings could name `curve` and name no curve at `point` of it.
    pub(super) fn omit(&self, curve: &SketchEntityId, point: Point2, tolerance: f64) -> bool {
        self.omitted.contains(curve)
            && self
                .named
                .iter()
                .all(|(_, named)| !named.passes(point, tolerance))
    }

    /// What the named curves say that lie on a curve of `idle` and on none of
    /// `picked`. The rings name a side of a region that is not picked then, as
    /// when a lost curve divided that region.
    pub(super) fn claim(
        &self,
        idle: &FastSet<&SketchEntityId>,
        picked: &FastSet<&SketchEntityId>,
        resolution: ScopedExtrudeProfileResolution<'_>,
    ) -> Claim {
        let mut claim = Claim::None;
        for (curve, _) in &self.named {
            if !lies_on(curve, idle.iter().copied(), resolution)
                || lies_on(curve, picked.iter().copied(), resolution)
            {
                continue;
            }
            if !self.outline.contains(curve) {
                return Claim::Inner;
            }
            claim = Claim::Outline;
        }
        claim
    }
}

/// Which rings name a side of a region that is not picked.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Claim {
    None,
    /// Exterior rings of first regions name each such side. The comparison of
    /// these rings with the picked regions tells whether an edit took the curves
    /// off their rings.
    Outline,
    /// A hole ring or a ring of a further region alone names one.
    Inner,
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
    for member in member_selections(group, selection.paths.profile_curves)? {
        for group in &member.groups {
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

/// The rings of the picked parts with the curves that their entries name, and
/// the curves of each name that several curves share. Such an entry does not
/// show which of them it names.
fn resolved_rings(
    regions: &[StoredRegion],
    sketch: &SketchId,
    index: &SketchCurveIndex<'_>,
    (stream, owner): (&str, u32),
) -> (Vec<Ring>, FastSet<SketchEntityId>) {
    let mut shared = FastSet::default();
    let mut rings = Vec::new();
    for ring in rings_of_parts(regions) {
        let mut resolved = Ring::new();
        for entry in &ring.entries {
            let (primary, secondary) = entry.identity();
            let name = CurveName::of_entry(stream, owner, primary, secondary);
            let entity = if let Some(curve) = index.sole(name) {
                index.entity_id(sketch, curve)
            } else {
                let curves = index.named(name);
                shared.extend(curves.map(|curve| index.entity_id(sketch, curve)));
                neutral_sketch_curve_id(sketch, primary, secondary)
            };
            let use_ = SketchEntityUse {
                entity,
                reversed: entry.reversed,
            };
            resolved.push((use_, entry.piece));
        }
        rings.push(resolved);
    }
    (rings, shared)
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
    for member in member_selections(group, selection.paths.profile_curves)? {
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
