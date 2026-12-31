// SPDX-License-Identifier: Apache-2.0
//! Resolve counted partial-curve member rings to atomic regions.

use super::stored_rings::Ring;
use super::{sole_member_curve_indexed, ScopedExtrudeProfileResolution};
use crate::design::extrude_travel::ExtrudeTravel;
use crate::design::geometry::profile_notes::ProfileNotes;
use crate::design::profiles::{PlanarProfileRef, SketchProfileRegion};
use crate::design::sketches::{Sketch, SketchEntity, SketchEntityUse};
use crate::loss::F3dLossCode;
use cadmpeg_core::CodecError;
use cadmpeg_f3d_native::records::sketch_geometry::SketchCurveIdentity;
use cadmpeg_f3d_native::records::topology::sketch_profile::{
    DesignSketchProfileOperand, DesignSketchProfileRegion, DesignSketchProfileRegionMember,
    DesignSketchProfileRegionSelection,
};
use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::math::Point2;
use std::collections::HashSet;

/// What a reading of the counted rings may add to what the operand states.
#[derive(Default)]
pub(super) struct Reading {
    pub(super) allow_assumptions: bool,
    /// A curve that closes the one ring.
    pub(super) bridge: Option<SketchEntityUse>,
    /// The rings can pass curves that are newer than each named curve.
    pub(super) later_curves: bool,
}

impl Reading {
    pub(super) const STATED: Self = Self {
        allow_assumptions: false,
        bridge: None,
        later_curves: false,
    };
    pub(super) const ASSUMED: Self = Self {
        allow_assumptions: true,
        ..Self::STATED
    };
}

/// The rings of a counted operand beside the curves that its Sketch holds.
struct Members<'a> {
    stream: &'a str,
    owner: u32,
    selection: &'a DesignSketchProfileRegionSelection,
    regions: Vec<&'a DesignSketchProfileRegion>,
    sketch: &'a Sketch,
    curves: &'a [SketchCurveIdentity],
    curve_index: crate::design::sketch_curves::SketchCurveIndex<'a>,
    entities: &'a [SketchEntity],
}

impl<'a> Members<'a> {
    fn of(
        stream: &'a str,
        profile: &'a DesignSketchProfileOperand,
        sketch: &'a Sketch,
        curves: &'a [SketchCurveIdentity],
        entities: &'a [SketchEntity],
    ) -> Option<Self> {
        let selection = profile.planar_region_selection()?;
        Some(Self {
            stream,
            owner: u32::try_from(profile.entity_id.suffix()).ok()?,
            selection,
            regions: selection.resolution_regions()?,
            sketch,
            curves,
            curve_index: crate::design::sketch_curves::SketchCurveIndex::for_slice(curves),
            entities,
        })
    }

    fn all(&self) -> impl Iterator<Item = &'a DesignSketchProfileRegionMember> + '_ {
        self.regions.iter().flat_map(|region| &region.members)
    }

    fn entity(&self, member: &DesignSketchProfileRegionMember) -> Option<&'a SketchEntityId> {
        sole_member_curve_indexed(
            self.stream,
            self.owner,
            member,
            self.sketch,
            &self.curve_index,
            self.entities,
        )
        .map(SketchEntity::id)
    }

    fn use_of(&self, member: &DesignSketchProfileRegionMember) -> Option<SketchEntityUse> {
        Some(SketchEntityUse {
            entity: self.entity(member)?.clone(),
            reversed: member.incidence_flag,
        })
    }

    /// The members of `region` with their traversal and piece. `None` when the
    /// Sketch does not hold one of them.
    fn ring(&self, region: &DesignSketchProfileRegion) -> Option<Ring> {
        let use_of = |member: &DesignSketchProfileRegionMember| {
            Some((self.use_of(member)?, member.incidence_values.map(u32::from)))
        };
        region.members.iter().map(use_of).collect()
    }

    fn rings(&self) -> Option<Vec<Ring>> {
        self.regions
            .iter()
            .map(|region| self.ring(region))
            .collect()
    }

    /// The curves of each region, and whether the Sketch lost the identity of
    /// a member. `None` when an identity has no curve.
    fn surviving(&self) -> Option<(Vec<Vec<SketchEntityId>>, bool)> {
        let mut stale = false;
        let mut regions = Vec::with_capacity(self.regions.len());
        for region in &self.regions {
            let mut held = Vec::new();
            for member in &region.members {
                let has_identity = self.curves.iter().any(|curve| {
                    curve.owner_reference == Some(self.owner)
                        && curve.primary_id.get() == u64::from(member.curve_primary_id.get())
                        && cadmpeg_f3d_native::ids::native_stream(&curve.id) == Some(self.stream)
                });
                if has_identity {
                    held.push(self.entity(member)?.clone());
                } else {
                    stale = true;
                }
            }
            regions.push(held);
        }
        Some((regions, stale))
    }
}

pub(super) fn absent_members(
    stream: &str,
    profile: &DesignSketchProfileOperand,
    sketch: &Sketch,
    curves: &[SketchCurveIdentity],
    entities: &[SketchEntity],
) -> Vec<u32> {
    let Some(members) = Members::of(stream, profile, sketch, curves, entities) else {
        return Vec::new();
    };
    let mut absent = members
        .all()
        .filter(|member| members.entity(member).is_none())
        .map(|member| member.curve_primary_id.get())
        .collect::<Vec<_>>();
    absent.sort_unstable();
    absent.dedup();
    absent
}

pub(super) fn resolve(
    stream: &str,
    profile: &DesignSketchProfileOperand,
    sketch: &Sketch,
    curves: &[SketchCurveIdentity],
    entities: &[SketchEntity],
    resolution: ScopedExtrudeProfileResolution<'_>,
    reading: Reading,
) -> Result<Option<PlanarProfileRef>, CodecError> {
    let Reading {
        allow_assumptions,
        bridge,
        later_curves: later_retry,
    } = reading;
    let Some(members) = Members::of(stream, profile, sketch, curves, entities) else {
        return Ok(None);
    };
    let mut rings = Vec::new();
    let mut split_rings = Vec::new();
    let mut has_split = false;
    for region in &members.regions {
        let mut concrete = Vec::new();
        let mut split_carriers = Vec::new();
        if let Some(ring) = members.ring(region) {
            concrete.extend(ring.iter().map(|(use_, _)| use_.clone()));
            rings.push(ring);
        } else {
            if bridge.is_some() {
                return Ok(None);
            }
            has_split = true;
            for member in &region.members {
                if let Some(use_) = members.use_of(member) {
                    concrete.push(use_);
                    continue;
                }
                let Some(carrier) = super::sketch_profile_member_split_carrier(
                    stream,
                    members.owner,
                    member,
                    sketch,
                    curves,
                    entities,
                    resolution.linear_tolerance,
                ) else {
                    return Ok(None);
                };
                split_carriers.push(carrier);
            }
        }
        split_rings.push(crate::design::geometry::SplitMemberRing {
            concrete,
            split_carriers,
        });
    }
    if has_split {
        let unnamed = unnamed_curves(curves, sketch, entities);
        let Some((mut regions, assumed)) =
            crate::design::geometry::arrangement_regions_matching_split_rings(
                sketch,
                entities,
                &split_rings,
                &unnamed,
                resolution.linear_tolerance,
                resolution.profile_work,
                resolution.ctx,
            )?
        else {
            return Ok(None);
        };
        if !allow_assumptions && assumed != ProfileNotes::NONE {
            return Ok(None);
        }
        if !add_open_exteriors(&members, resolution, &unnamed, &mut regions)? {
            return Ok(None);
        }
        let profile = PlanarProfileRef::sketch_regions(sketch.id.clone(), regions).ok();
        if profile.is_some() {
            resolution.profile_work.note(assumed);
        }
        return Ok(profile);
    }
    let has_bridge = bridge.is_some();
    if let Some(bridge) = bridge {
        let [ring] = rings.as_mut_slice() else {
            return Ok(None);
        };
        ring.push((bridge, [1, 1]));
    }
    let unnamed = unnamed_curves(curves, sketch, entities);
    let later = if later_retry {
        later_curves(&members)
    } else {
        HashSet::new()
    };
    if later_retry && later.is_empty() {
        return Ok(None);
    }
    let selected = crate::design::geometry::arrangement_regions_matching_counted_rings(
        sketch,
        entities,
        (&rings, false),
        (&unnamed, &later),
        resolution.linear_tolerance,
        resolution.profile_work,
        resolution.ctx,
    )?;
    let Some(selected) = selected else {
        if later_retry {
            return Ok(None);
        }
        if let Some(mut regions) = crate::design::geometry::member_loop_union::resolve_rings(
            sketch,
            entities,
            &rings,
            resolution.linear_tolerance,
            resolution.profile_work,
            resolution.ctx,
            allow_assumptions,
        )? {
            if !has_bridge && !add_open_exteriors(&members, resolution, &unnamed, &mut regions)? {
                return Ok(None);
            }
            if let Ok(resolved) = PlanarProfileRef::sketch_regions(sketch.id.clone(), regions) {
                return Ok(Some(resolved));
            }
        }
        if !has_bridge && !members.selection.atomic_regions.is_empty() {
            return resolve_atomic_regions(&members, resolution, allow_assumptions);
        }
        return Ok(None);
    };
    let assumed = selected.assumed(allow_assumptions);
    if !allow_assumptions
        && !ProfileNotes::PIECE_PARTITION.holds(selected.deciding(allow_assumptions))
    {
        return Ok(None);
    }
    let mut regions = selected.regions;
    if !has_bridge && !add_open_exteriors(&members, resolution, &unnamed, &mut regions)? {
        return Ok(None);
    }
    let profile = PlanarProfileRef::sketch_regions(sketch.id.clone(), regions).ok();
    if profile.is_some() {
        if later_retry {
            resolution
                .profile_work
                .note(ProfileNotes::LATER_CURVE_BOUNDARY);
        }
        resolution.profile_work.note(assumed);
    }
    Ok(profile)
}

/// Add the face inside each exterior loop that runs clockwise around a face
/// that `regions` leave open.
///
/// A selected region can state such a loop beside its other exterior loops.
/// Its atomic regions border the loop from outside, and the exterior byte
/// states that the loop is no hole. Returns false when a loop leaves an open
/// area that is not exactly one face, or that only an assumption settles: the
/// regions are then a part of the selection.
fn add_open_exteriors(
    stored: &Members<'_>,
    resolution: ScopedExtrudeProfileResolution<'_>,
    unnamed: &HashSet<SketchEntityId>,
    regions: &mut Vec<SketchProfileRegion>,
) -> Result<bool, CodecError> {
    let Members {
        sketch, entities, ..
    } = *stored;
    let mut all_assumed = ProfileNotes::NONE;
    for ring in stored.selection.exteriors_beside_atomic_regions() {
        let Some(members) = stored.ring(ring) else {
            continue;
        };
        if !super::group_union::leaves_open_inside(
            regions,
            &members,
            entities,
            resolution.linear_tolerance,
            resolution.profile_work,
            resolution.ctx,
        )? {
            continue;
        }
        let inside = members
            .into_iter()
            .map(|(member, piece)| {
                (
                    SketchEntityUse {
                        reversed: !member.reversed,
                        ..member
                    },
                    piece,
                )
            })
            .collect::<Vec<_>>();
        let Some(selected) = crate::design::geometry::arrangement_regions_matching_counted_rings(
            sketch,
            entities,
            (&[inside], false),
            (unnamed, &HashSet::new()),
            resolution.linear_tolerance,
            resolution.profile_work,
            resolution.ctx,
        )?
        else {
            return Ok(false);
        };
        let assumed = selected.assumed(false);
        let settled = ProfileNotes::PIECE_PARTITION.holds(assumed);
        let [face] = selected.regions.as_slice() else {
            return Ok(false);
        };
        if !settled || !super::group_union::borders(regions, face) {
            return Ok(false);
        }
        all_assumed |= assumed;
        regions.push(face.clone());
    }
    resolution.profile_work.note(all_assumed);
    Ok(true)
}

fn resolve_atomic_regions(
    stored: &Members<'_>,
    resolution: ScopedExtrudeProfileResolution<'_>,
    allow_assumptions: bool,
) -> Result<Option<PlanarProfileRef>, CodecError> {
    let Members {
        selection,
        regions: stored_regions,
        sketch,
        curves,
        entities,
        ..
    } = stored;
    let mut ordinals = Vec::new();
    for region in stored_regions {
        if !ordinals.contains(&region.region_ordinal) {
            ordinals.push(region.region_ordinal);
        }
    }
    let unnamed = unnamed_curves(curves, sketch, entities);
    let mut all_regions = Vec::new();
    let mut all_assumed = ProfileNotes::NONE;
    for ordinal in ordinals {
        let mut first_members = Vec::new();
        for region in selection
            .regions
            .iter()
            .filter(|region| region.region_ordinal == ordinal)
        {
            let Some(ring) = stored.ring(region) else {
                return Ok(None);
            };
            first_members.extend(ring.into_iter().map(|(use_, piece)| (use_.entity, piece)));
        }
        let atomics: Vec<_> = selection
            .atomic_regions
            .iter()
            .filter(|atomic| atomic.region_ordinal == ordinal)
            .collect();
        if atomics.is_empty() {
            return Ok(None);
        }
        let mut ordinal_regions = Vec::new();
        for atomic in atomics {
            let rings = atomic.loops.iter().map(|ring| stored.ring(ring));
            let Some(rings) = rings.collect::<Option<Vec<_>>>() else {
                return Ok(None);
            };
            let Some(mut selected) =
                crate::design::geometry::arrangement_regions_matching_counted_rings(
                    sketch,
                    entities,
                    (&rings, false),
                    (&unnamed, &HashSet::new()),
                    resolution.linear_tolerance,
                    resolution.profile_work,
                    resolution.ctx,
                )?
            else {
                return Ok(None);
            };
            let assumed = selected.assumed(allow_assumptions);
            if !allow_assumptions
                && !ProfileNotes::PIECE_PARTITION.holds(selected.deciding(allow_assumptions))
            {
                return Ok(None);
            }
            let Some(resolved) = (selected.regions.len() == 1)
                .then(|| selected.regions.pop())
                .flatten()
            else {
                return Ok(None);
            };
            all_assumed |= assumed;
            ordinal_regions.push(resolved);
        }
        if !super::group_union::further_regions_compose_first(
            &ordinal_regions,
            &first_members,
            entities,
            resolution.linear_tolerance,
            resolution.profile_work,
            resolution.ctx,
        )? {
            return Ok(None);
        }
        for region in ordinal_regions {
            if !all_regions.contains(&region) {
                all_regions.push(region);
            }
        }
    }
    if !add_open_exteriors(stored, resolution, &unnamed, &mut all_regions)? {
        return Ok(None);
    }
    let profile = PlanarProfileRef::sketch_regions(sketch.id.clone(), all_regions).ok();
    if profile.is_some() {
        resolution.profile_work.note(all_assumed);
    }
    Ok(profile)
}

pub(super) fn resolve_assumed_boundary(
    stream: &str,
    profile: &DesignSketchProfileOperand,
    sketch: &Sketch,
    curves: &[SketchCurveIdentity],
    entities: &[SketchEntity],
    resolution: ScopedExtrudeProfileResolution<'_>,
    axis: Option<&cadmpeg_ir::design::construction::AxisValue>,
) -> Result<
    (
        Option<PlanarProfileRef>,
        Option<cadmpeg_ir::report::loss::LossNote>,
    ),
    CodecError,
> {
    let bridged = resolve_arc_bridges(stream, profile, sketch, curves, entities, resolution)?;
    if bridged.is_some() {
        resolution.profile_work.finish_selection();
        return Ok((
            bridged,
            Some(F3dLossCode::FeatureProfileArcBridgeAssumed.note(format!(
                "{stream} record {}: a unique unlisted arc joins selected profile endpoints.",
                profile.record_index
            ))),
        ));
    }
    let later = Reading {
        later_curves: true,
        ..Reading::STATED
    };
    let selected = match resolve(stream, profile, sketch, curves, entities, resolution, later)? {
        Some(selected) => Some(selected),
        None => resolve_later_curve_boundary(
            stream, profile, sketch, curves, entities, resolution, axis,
        )?,
    };
    if selected.is_some() {
        resolution.profile_work.finish_selection();
    }
    Ok((selected, None))
}

/// The curves of `sketch` that the outer rings of the picked regions name and
/// that are no construction geometry. `None` when `profile` has no such ring.
pub(super) fn exterior_curves(
    stream: &str,
    profile: &DesignSketchProfileOperand,
    sketch: &Sketch,
    curves: &[SketchCurveIdentity],
    entities: &[SketchEntity],
) -> Option<HashSet<SketchEntityId>> {
    let owner = u32::try_from(profile.entity_id.suffix()).ok()?;
    let selected = profile.planar_region_selection()?.selected_regions();
    let mut members = selected
        .iter()
        .flat_map(|region| &region.own)
        .filter(|ring| !ring.hole)
        .flat_map(|ring| &ring.members)
        .peekable();
    members.peek()?;
    let index = crate::design::sketch_curves::SketchCurveIndex::for_slice(curves);
    let named = members
        .filter_map(|member| {
            sole_member_curve_indexed(stream, owner, member, sketch, &index, entities)
                .map(SketchEntity::id)
        })
        .filter(|id| {
            entities
                .iter()
                .any(|entity| entity.id() == *id && !entity.construction)
        })
        .cloned()
        .collect();
    Some(named)
}

pub(super) fn resolve_later_curve_boundary(
    stream: &str,
    profile: &DesignSketchProfileOperand,
    sketch: &Sketch,
    curves: &[SketchCurveIdentity],
    entities: &[SketchEntity],
    resolution: ScopedExtrudeProfileResolution<'_>,
    axis: Option<&cadmpeg_ir::design::construction::AxisValue>,
) -> Result<Option<PlanarProfileRef>, CodecError> {
    let Some(members) = Members::of(stream, profile, sketch, curves, entities) else {
        return Ok(None);
    };
    let Some(rings) = members.rings() else {
        return Ok(None);
    };
    let named: Vec<HashSet<_>> = rings
        .into_iter()
        .map(|ring| ring.into_iter().map(|(use_, _)| use_.entity).collect())
        .collect();
    let ignored = unnamed_curves(curves, sketch, entities);
    let mirror_axis = axis.and_then(|axis| {
        let frame = sketch.frame.unit()?;
        let (normal, u, v) = (frame.normal.get(), frame.u_axis.get(), frame.v_axis());
        let direction = axis.direction.as_raw().unit()?;
        if direction.dot(normal).abs() > resolution.angular_tolerance {
            return None;
        }
        let offset = axis.origin.get().vector_from(frame.origin.get());
        Some(crate::design::geometry::MirrorAxis {
            origin: Point2::new(offset.dot(u), offset.dot(v)),
            direction: Point2::new(direction.dot(u), direction.dot(v)),
            tolerance: resolution.linear_tolerance,
        })
    });
    let mut later = later_curves(&members);
    for entity in entities.iter().filter(|entity| entity.construction) {
        later.remove(entity.id());
    }
    let Some(regions) = crate::design::geometry::arrangement_regions_holding_named_curves(
        sketch,
        entities,
        &named,
        &crate::design::geometry::UnnamedBoundaryCurves {
            later,
            ignored,
            mirror_axis,
        },
        resolution.linear_tolerance,
        resolution.profile_work,
        resolution.ctx,
    )?
    else {
        return Ok(None);
    };
    let profile = PlanarProfileRef::sketch_regions(sketch.id.clone(), regions).ok();
    if profile.is_some() {
        resolution
            .profile_work
            .note(ProfileNotes::LATER_CURVE_BOUNDARY);
    }
    Ok(profile)
}

fn unnamed_curves(
    curves: &[SketchCurveIdentity],
    sketch: &Sketch,
    entities: &[SketchEntity],
) -> HashSet<SketchEntityId> {
    let marked = curves
        .iter()
        .filter(|curve| curve.tail_marker == Some(1))
        .map(|curve| curve.id.as_str())
        .collect::<HashSet<_>>();
    entities
        .iter()
        .filter(|entity| entity.sketch == sketch.id)
        .filter(|entity| {
            entity
                .native_ref
                .as_deref()
                .is_some_and(|native| marked.contains(native))
        })
        .map(|entity| entity.id().clone())
        .collect()
}

type Certified = (PlanarProfileRef, Vec<F3dLossCode>);

/// The regions that the stored transition certifies, when the Sketch holds
/// each curve that the operand names.
pub(super) fn resolve_certified(
    stream: &str,
    profile: &DesignSketchProfileOperand,
    sketch: &Sketch,
    curves: &[SketchCurveIdentity],
    resolution: ScopedExtrudeProfileResolution<'_>,
    states: (i64, i64),
    sweep: &ExtrudeTravel,
) -> Result<Option<Certified>, CodecError> {
    let surviving = Members::of(stream, profile, sketch, curves, resolution.entities)
        .and_then(|members| members.surviving());
    let Some((regions, false)) = surviving else {
        return Ok(None);
    };
    certified(&regions, sketch, resolution, states, sweep)
}

/// The regions that the stored transition certifies, when each stored region
/// keeps a curve and one of them lost some.
pub(super) fn resolve_stale(
    stream: &str,
    profile: &DesignSketchProfileOperand,
    sketch: &Sketch,
    curves: &[SketchCurveIdentity],
    resolution: ScopedExtrudeProfileResolution<'_>,
    states: (i64, i64),
    sweep: &ExtrudeTravel,
) -> Result<Option<Certified>, CodecError> {
    let surviving = Members::of(stream, profile, sketch, curves, resolution.entities)
        .and_then(|members| members.surviving());
    let Some((owned, true)) = surviving else {
        return Ok(None);
    };
    if owned.iter().any(Vec::is_empty) {
        return Ok(None);
    }
    let Some((candidate, mut losses)) = certified(&owned, sketch, resolution, states, sweep)?
    else {
        return Ok(None);
    };
    let PlanarProfileRef::SketchRegions { regions, .. } = &candidate else {
        return Ok(None);
    };
    if regions.len() != owned.len() {
        return Ok(None);
    }
    let fits = |index: usize, region: &SketchProfileRegion| {
        let SketchProfileRegion::Trimmed {
            outer_boundary,
            hole_boundaries,
        } = region
        else {
            return false;
        };
        owned[index].iter().all(|entity| {
            outer_boundary
                .iter()
                .chain(hole_boundaries.iter().flatten())
                .any(|use_| &use_.entity == entity)
        })
    };
    if cadmpeg_core::matching::complete(owned.len(), |index| {
        regions
            .iter()
            .enumerate()
            .filter_map(move |(target, region)| fits(index, region).then_some(target))
    })
    .is_none()
    {
        return Ok(None);
    }
    losses.push(F3dLossCode::FeatureProfileRegionIdentitiesStale);
    Ok(Some((candidate, losses)))
}

fn certified(
    regions: &[Vec<SketchEntityId>],
    sketch: &Sketch,
    resolution: ScopedExtrudeProfileResolution<'_>,
    states: (i64, i64),
    sweep: &ExtrudeTravel,
) -> Result<Option<Certified>, CodecError> {
    let entries: Vec<_> = regions
        .iter()
        .flatten()
        .map(|id| vec![id.clone()])
        .collect();
    if entries.is_empty() {
        return Ok(None);
    }
    super::stored_loop_cap::certified_regions_bounded_by(
        sketch, &entries, resolution, states, sweep,
    )
}

pub(super) fn resolve_named(
    stream: &str,
    profile: &DesignSketchProfileOperand,
    sketch: &Sketch,
    curves: &[SketchCurveIdentity],
    entities: &[SketchEntity],
    resolution: ScopedExtrudeProfileResolution<'_>,
    allow_assumptions: bool,
) -> Result<Option<PlanarProfileRef>, CodecError> {
    if !allow_assumptions {
        return Ok(None);
    }
    let rings =
        Members::of(stream, profile, sketch, curves, entities).and_then(|members| members.rings());
    let Some(rings) = rings else {
        return Ok(None);
    };
    let Some(selected) = crate::design::geometry::arrangement_regions_matching_counted_named_rings(
        sketch,
        entities,
        &rings,
        &unnamed_curves(curves, sketch, entities),
        resolution.linear_tolerance,
        resolution.profile_work,
        resolution.ctx,
    )?
    else {
        return Ok(None);
    };
    if !selected.permits_named_assumption(allow_assumptions) {
        return Ok(None);
    }
    let result = PlanarProfileRef::sketch_regions(sketch.id.clone(), selected.regions).ok();
    if result.is_some() {
        resolution.profile_work.note(selected.assumptions);
    }
    Ok(result)
}

pub(super) fn resolve_arc_bridges(
    stream: &str,
    profile: &DesignSketchProfileOperand,
    sketch: &Sketch,
    curves: &[SketchCurveIdentity],
    entities: &[SketchEntity],
    resolution: ScopedExtrudeProfileResolution<'_>,
) -> Result<Option<PlanarProfileRef>, CodecError> {
    let Some(members) = Members::of(stream, profile, sketch, curves, entities) else {
        return Ok(None);
    };
    let flags = resolution.profile_work.assumed();
    let inferred = resolution.profile_work.inferred_counts();
    let closes_without_bridge = resolve(
        stream,
        profile,
        sketch,
        curves,
        entities,
        resolution,
        Reading::ASSUMED,
    )?
    .is_some();
    resolution.profile_work.set_assumed(flags);
    resolution.profile_work.set_inferred_counts(inferred);
    if closes_without_bridge {
        return Ok(None);
    }
    let mut excluded = unnamed_curves(curves, sketch, entities);
    let named = members
        .all()
        .filter_map(|member| members.entity(member).cloned())
        .collect::<HashSet<_>>();
    excluded.extend(named.iter().cloned());
    let mut endpoints = Vec::new();
    for entity in entities.iter().filter(|entity| named.contains(entity.id())) {
        if let Some(ends) =
            crate::design::geometry::sketch_entity_endpoints(entity, resolution.ctx)?
        {
            endpoints.extend(ends);
        }
    }
    let meets = |end: &Point2| {
        endpoints
            .iter()
            .any(|point| (end.u - point.u).hypot(end.v - point.v) <= resolution.linear_tolerance)
    };
    let mut candidates = Vec::new();
    for entity in entities.iter().filter(|entity| {
        entity.sketch == sketch.id && !entity.construction && !excluded.contains(entity.id())
    }) {
        let is_arc = match entity.geometry.curve() {
            Some(PlanarCurve::Arc { .. }) => true,
            Some(PlanarCurve::Line { .. }) => false,
            _ => continue,
        };
        let Some([start, end]) =
            crate::design::geometry::sketch_entity_endpoints(entity, resolution.ctx)?
        else {
            continue;
        };
        let apart = (start.u - end.u).hypot(start.v - end.v) > resolution.linear_tolerance;
        if apart && meets(&start) && meets(&end) {
            candidates.push((entity.id().clone(), is_arc));
        }
    }
    let [(bridge, true)] = candidates.as_slice() else {
        return Ok(None);
    };
    for reversed in [false, true] {
        let reading = Reading {
            bridge: Some(SketchEntityUse {
                entity: bridge.clone(),
                reversed,
            }),
            ..Reading::ASSUMED
        };
        let selected = resolve(
            stream, profile, sketch, curves, entities, resolution, reading,
        )?;
        if selected.is_some() {
            return Ok(selected);
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests;

/// The curves that each stored boundary loop of `profile` names, and the
/// curves that `sketch` gained after the selection was stored.
pub(super) fn stored_loops(
    stream: &str,
    profile: &DesignSketchProfileOperand,
    sketch: &Sketch,
    curves: &[SketchCurveIdentity],
    entities: &[SketchEntity],
) -> Option<super::cap_regions::StoredLoops> {
    let members = Members::of(stream, profile, sketch, curves, entities)?;
    let named = members
        .selection
        .regions
        .iter()
        .map(|ring| {
            ring.members
                .iter()
                .filter_map(|member| members.entity(member).cloned())
                .collect()
        })
        .collect();
    Some(super::cap_regions::StoredLoops {
        named,
        later: later_curves(&members),
    })
}

fn later_curves(members: &Members<'_>) -> HashSet<SketchEntityId> {
    let named = members
        .all()
        .map(|member| u64::from(member.curve_primary_id.get()))
        .collect::<HashSet<_>>();
    let Some(highest) = named.iter().copied().max() else {
        return HashSet::new();
    };
    let later = members
        .curves
        .iter()
        .filter(|curve| {
            cadmpeg_f3d_native::ids::native_stream(&curve.id) == Some(members.stream)
                && curve.owner_reference == Some(members.owner)
                && curve.tail_marker != Some(1)
                && curve.primary_id.get() > highest
                && !named.contains(&curve.primary_id.get())
        })
        .map(|curve| curve.id.as_str())
        .collect::<HashSet<_>>();
    members
        .entities
        .iter()
        .filter(|entity| entity.sketch == members.sketch.id)
        .filter(|entity| {
            entity
                .native_ref
                .as_deref()
                .is_some_and(|native| later.contains(native))
        })
        .map(|entity| entity.id().clone())
        .collect()
}
