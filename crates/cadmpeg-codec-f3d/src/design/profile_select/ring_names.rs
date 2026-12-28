// SPDX-License-Identifier: Apache-2.0
//! The curves of a Sketch that the stored rings of an Extrude name, and the
//! curves that these rings could name and do not.

use cadmpeg_f3d_native::history_records::fast_map::FastSet;
use cadmpeg_f3d_native::ids::native_stream;
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::numeric::planar::segment::PlanarSegment;

use super::stored_rings::member_selections;
use super::transition_check::{lies_on, profile_groups};
use super::{ScopedExtrudeProfileResolution, SketchCurveSelectionResolution};
use crate::design::sketch_curves::SketchCurveIndex;
use crate::design::sketches::Sketch;

pub(super) struct RingNames {
    named: Vec<(SketchEntityId, PlanarSegment)>,
    omitted: FastSet<SketchEntityId>,
}

impl RingNames {
    #[cfg(test)]
    pub(super) fn new(
        named: Vec<(SketchEntityId, PlanarSegment)>,
        omitted: FastSet<SketchEntityId>,
    ) -> Self {
        Self { named, omitted }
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
        let index = SketchCurveIndex::new(selection.paths.curve_identities);
        let mut named = Vec::new();
        let mut omitted = FastSet::default();
        for curve in selection.paths.curve_identities.iter().filter(|curve| {
            native_stream(&curve.id) == Some(stream) && curve.owner_reference == Some(owner)
        }) {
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
                named.push((id, entity.geometry.whole_segment()?));
            } else if primary < highest && curve.tail_marker != Some(1) {
                omitted.insert(id);
            }
        }
        (!named.is_empty()).then_some(Self { named, omitted })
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
