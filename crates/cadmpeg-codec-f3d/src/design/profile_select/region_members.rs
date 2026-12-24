// SPDX-License-Identifier: Apache-2.0
//! Resolve counted partial-curve member rings to atomic regions.

use super::{sketch_profile_member_entity, ScopedExtrudeProfileResolution};
use crate::design::extrude_travel::ExtrudeTravel;
use crate::design::geometry::ring_assumptions::RingAssumptions;
use crate::design::profiles::{PlanarProfileRef, SketchProfileRegion};
use crate::design::sketches::{Sketch, SketchEntity, SketchEntityUse};
use crate::records::sketch_geometry::SketchCurveIdentity;
use crate::records::topology::sketch_profile::{
    DesignSketchProfileOperand, DesignSketchProfileRegionSelection,
};
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::math::Point2;

pub(super) fn resolve(
    stream: &str,
    profile: &DesignSketchProfileOperand,
    sketch: &Sketch,
    curves: &[SketchCurveIdentity],
    entities: &[SketchEntity],
    resolution: ScopedExtrudeProfileResolution<'_>,
    allow_assumptions: bool,
) -> Result<Option<PlanarProfileRef>, CodecError> {
    resolve_with_bridge(
        stream,
        profile,
        sketch,
        curves,
        entities,
        resolution,
        (allow_assumptions, None, false),
    )
}

/// The selection of a counted member list that closes once the curves that
/// the Sketch gained after the selection was stored are dropped from the
/// walk. The strict assumption gate applies. Only the assumed-boundary path
/// calls it, after the arc-bridge reading.
fn resolve_counted_later(
    stream: &str,
    profile: &DesignSketchProfileOperand,
    sketch: &Sketch,
    curves: &[SketchCurveIdentity],
    entities: &[SketchEntity],
    resolution: ScopedExtrudeProfileResolution<'_>,
) -> Result<Option<PlanarProfileRef>, CodecError> {
    resolve_with_bridge(
        stream,
        profile,
        sketch,
        curves,
        entities,
        resolution,
        (false, None, true),
    )
}

/// The curve identities that the region members of `profile` name and that
/// no curve of `sketch` holds.
pub(super) fn absent_members(
    stream: &str,
    profile: &DesignSketchProfileOperand,
    sketch: &Sketch,
    curves: &[SketchCurveIdentity],
    entities: &[SketchEntity],
) -> Vec<u32> {
    let regions = profile
        .planar_region_selection()
        .and_then(crate::records::topology::sketch_profile::DesignSketchProfileRegionSelection::resolution_regions);
    let (Some(regions), Ok(owner)) = (regions, u32::try_from(profile.entity_id.suffix())) else {
        return Vec::new();
    };
    let mut absent = regions
        .iter()
        .flat_map(|region| &region.members)
        .filter(|member| {
            sketch_profile_member_entity(stream, owner, member, sketch, curves, entities).is_none()
        })
        .map(|member| member.curve_primary_id.get())
        .collect::<Vec<_>>();
    absent.sort_unstable();
    absent.dedup();
    absent
}

fn resolve_with_bridge(
    stream: &str,
    profile: &DesignSketchProfileOperand,
    sketch: &Sketch,
    curves: &[SketchCurveIdentity],
    entities: &[SketchEntity],
    resolution: ScopedExtrudeProfileResolution<'_>,
    policy: (bool, Option<SketchEntityUse>, bool),
) -> Result<Option<PlanarProfileRef>, CodecError> {
    let (allow_assumptions, bridge, later_retry) = policy;
    let Some(selection) = profile.planar_region_selection() else {
        return Ok(None);
    };
    let Ok(owner) = u32::try_from(profile.entity_id.suffix()) else {
        return Ok(None);
    };
    let Some(regions) = selection.resolution_regions() else {
        return Ok(None);
    };
    let mut rings = Vec::new();
    let mut split_rings = Vec::new();
    let mut has_split = false;
    let mut all_exact = true;
    for region in regions {
        let mut members = Vec::new();
        let mut concrete = Vec::new();
        let mut split_carriers = Vec::new();
        for member in &region.members {
            if let Some(entity) =
                sketch_profile_member_entity(stream, owner, member, sketch, curves, entities)
            {
                concrete.push(entity.clone());
                if all_exact {
                    members.push((
                        SketchEntityUse {
                            entity: entity.clone(),
                            reversed: member.incidence_flag,
                        },
                        member.incidence_values.map(u32::from),
                    ));
                }
            } else if bridge.is_none() {
                let Some(carrier) = super::sketch_profile_member_split_carrier(
                    stream,
                    owner,
                    member,
                    sketch,
                    curves,
                    entities,
                    resolution.linear_tolerance,
                ) else {
                    return Ok(None);
                };
                has_split = true;
                all_exact = false;
                split_carriers.push(carrier);
            } else {
                return Ok(None);
            }
        }
        if all_exact {
            rings.push(members);
        }
        split_rings.push(crate::design::geometry::SplitMemberRing {
            concrete,
            split_carriers,
        });
    }
    if has_split {
        let unnamed = unnamed_curves(curves, sketch, entities);
        let Some(regions) = crate::design::geometry::arrangement_regions_matching_split_rings(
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
        return Ok(PlanarProfileRef::sketch_regions(sketch.id.clone(), regions).ok());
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
        later_curves(stream, owner, profile, curves, sketch, entities)
    } else {
        std::collections::HashSet::new()
    };
    if later_retry && later.is_empty() {
        return Ok(None);
    }
    let selected = crate::design::geometry::arrangement_regions_matching_counted_rings(
        sketch,
        entities,
        &rings,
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
            if !has_bridge
                && !add_open_exteriors(
                    (stream, owner, selection),
                    (sketch, curves),
                    resolution,
                    &unnamed,
                    &mut regions,
                )?
            {
                return Ok(None);
            }
            if let Ok(resolved) = PlanarProfileRef::sketch_regions(sketch.id.clone(), regions) {
                return Ok(Some(resolved));
            }
        }
        if !has_bridge && !selection.atomic_regions.is_empty() {
            return resolve_atomic_regions(
                stream,
                owner,
                selection,
                sketch,
                curves,
                resolution,
                allow_assumptions,
            );
        }
        return Ok(None);
    };
    let assumed = selected.assumed(allow_assumptions);
    if !allow_assumptions && !RingAssumptions::PIECE_PARTITION.holds(assumed) {
        return Ok(None);
    }
    let mut regions = selected.regions;
    if !has_bridge
        && !add_open_exteriors(
            (stream, owner, selection),
            (sketch, curves),
            resolution,
            &unnamed,
            &mut regions,
        )?
    {
        return Ok(None);
    }
    let profile = PlanarProfileRef::sketch_regions(sketch.id.clone(), regions).ok();
    if profile.is_some() {
        if later_retry {
            resolution.profile_work.note_later_curve_boundary_assumed();
        }
        assumed.charge(resolution.profile_work);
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
    (stream, owner, selection): (&str, u32, &DesignSketchProfileRegionSelection),
    (sketch, curves): (&Sketch, &[SketchCurveIdentity]),
    resolution: ScopedExtrudeProfileResolution<'_>,
    unnamed: &std::collections::HashSet<SketchEntityId>,
    regions: &mut Vec<SketchProfileRegion>,
) -> Result<bool, CodecError> {
    let entities = resolution.entities;
    let mut all_assumed = RingAssumptions::NONE;
    for ring in selection.exteriors_beside_atomic_regions() {
        let members = ring
            .members
            .iter()
            .map(|member| {
                let entity =
                    sketch_profile_member_entity(stream, owner, member, sketch, curves, entities)?;
                Some((
                    SketchEntityUse {
                        entity: entity.clone(),
                        reversed: member.incidence_flag,
                    },
                    member.incidence_values.map(u32::from),
                ))
            })
            .collect::<Option<Vec<_>>>();
        let Some(members) = members else {
            continue;
        };
        if !super::group_union::leaves_open_inside(
            regions,
            &members,
            entities,
            resolution.linear_tolerance,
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
            &[inside],
            (unnamed, &std::collections::HashSet::new()),
            resolution.linear_tolerance,
            resolution.profile_work,
            resolution.ctx,
        )?
        else {
            return Ok(false);
        };
        let assumed = selected.assumed(false);
        let settled = RingAssumptions::PIECE_PARTITION.holds(assumed);
        let [face] = selected.regions.as_slice() else {
            return Ok(false);
        };
        if !settled || !super::group_union::borders(regions, face) {
            return Ok(false);
        }
        all_assumed |= assumed;
        regions.push(face.clone());
    }
    all_assumed.charge(resolution.profile_work);
    Ok(true)
}

fn resolve_atomic_regions(
    stream: &str,
    owner: u32,
    selection: &DesignSketchProfileRegionSelection,
    sketch: &Sketch,
    curves: &[SketchCurveIdentity],
    resolution: ScopedExtrudeProfileResolution<'_>,
    allow_assumptions: bool,
) -> Result<Option<PlanarProfileRef>, CodecError> {
    let entities = resolution.entities;
    let Some(stored_regions) = selection.resolution_regions() else {
        return Ok(None);
    };
    let mut ordinals = Vec::new();
    for region in &stored_regions {
        if !ordinals.contains(&region.region_ordinal) {
            ordinals.push(region.region_ordinal);
        }
    }
    let unnamed = unnamed_curves(curves, sketch, entities);
    let mut all_regions = Vec::new();
    let mut all_assumed = RingAssumptions::NONE;
    for ordinal in ordinals {
        let mut first_members = Vec::new();
        for region in stored_regions
            .iter()
            .filter(|region| region.region_ordinal == ordinal)
        {
            for member in &region.members {
                let Some(entity) =
                    sketch_profile_member_entity(stream, owner, member, sketch, curves, entities)
                else {
                    return Ok(None);
                };
                first_members.push((entity.clone(), member.incidence_values.map(u32::from)));
            }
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
            let mut rings = Vec::new();
            for loop_ in &atomic.loops {
                let mut members = Vec::new();
                for member in &loop_.members {
                    let Some(entity) = sketch_profile_member_entity(
                        stream, owner, member, sketch, curves, entities,
                    ) else {
                        return Ok(None);
                    };
                    members.push((
                        SketchEntityUse {
                            entity: entity.clone(),
                            reversed: member.incidence_flag,
                        },
                        member.incidence_values.map(u32::from),
                    ));
                }
                rings.push(members);
            }
            let Some(mut selected) =
                crate::design::geometry::arrangement_regions_matching_counted_rings(
                    sketch,
                    entities,
                    &rings,
                    (&unnamed, &std::collections::HashSet::new()),
                    resolution.linear_tolerance,
                    resolution.profile_work,
                    resolution.ctx,
                )?
            else {
                return Ok(None);
            };
            let assumed = selected.assumed(allow_assumptions);
            if !allow_assumptions && !RingAssumptions::PIECE_PARTITION.holds(assumed) {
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
    if !add_open_exteriors(
        (stream, owner, selection),
        (sketch, curves),
        resolution,
        &unnamed,
        &mut all_regions,
    )? {
        return Ok(None);
    }
    let profile = PlanarProfileRef::sketch_regions(sketch.id.clone(), all_regions).ok();
    if profile.is_some() {
        all_assumed.charge(resolution.profile_work);
    }
    Ok(profile)
}

/// The selection of the arc-bridge reading, or else of the later-curve
/// boundary reading, with the loss of an arc bridge.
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
            Some(
                crate::loss::F3dLossCode::FeatureProfileArcBridgeAssumed
                    .note("A unique unlisted arc joins selected profile endpoints.".to_owned()),
            ),
        ));
    }
    let selected =
        match resolve_counted_later(stream, profile, sketch, curves, entities, resolution)? {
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

/// The face that every curve of a member list bounds when curves that the
/// list does not name also bound it, as a last fallback after `resolve`
/// found no walk. Only a caller that accepts this assumption calls it.
///
/// A boundary curve is later when its persistent identity is above every
/// named identity of the selection. Curves with tail marker `1` are neither
/// named nor later; they stay on the boundary. `resolve` and its fallbacks
/// have already failed, so no certificate tests the face.
///
/// `axis` is the axis of a Revolve that turns fully. Faces that mirror one
/// another about it can hold the same named curves, and the full turn of a
/// face and of its mirror image is one body. The selection then takes the
/// faces on one side of the axis.
pub(super) fn resolve_later_curve_boundary(
    stream: &str,
    profile: &DesignSketchProfileOperand,
    sketch: &Sketch,
    curves: &[SketchCurveIdentity],
    entities: &[SketchEntity],
    resolution: ScopedExtrudeProfileResolution<'_>,
    axis: Option<&cadmpeg_ir::design::construction::AxisValue>,
) -> Result<Option<PlanarProfileRef>, CodecError> {
    let Some(selection) = profile.planar_region_selection() else {
        return Ok(None);
    };
    let Ok(owner) = u32::try_from(profile.entity_id.suffix()) else {
        return Ok(None);
    };
    let Some(regions) = selection.resolution_regions() else {
        return Ok(None);
    };
    let mut named = Vec::new();
    for region in regions {
        let mut ring = std::collections::HashSet::new();
        for member in &region.members {
            let Some(entity) =
                sketch_profile_member_entity(stream, owner, member, sketch, curves, entities)
            else {
                return Ok(None);
            };
            ring.insert(entity.clone());
        }
        named.push(ring);
    }
    let identities = curves
        .iter()
        .filter(|curve| {
            crate::ids::native_stream(&curve.id) == Some(stream)
                && curve.owner_reference == Some(owner)
        })
        .map(|curve| {
            (
                crate::ids::neutral_sketch_curve_id(
                    &sketch.id,
                    curve.primary_id.get(),
                    curve.secondary_id,
                ),
                curve.primary_id.get(),
            )
        })
        .collect::<std::collections::HashMap<_, _>>();
    let identity = |entity: &SketchEntity| identities.get(entity.id()).copied();
    let mut highest = 0;
    for entity in entities.iter().filter(|entity| entity.sketch == sketch.id) {
        if named.iter().any(|ring| ring.contains(entity.id())) {
            let Some(id) = identity(entity) else {
                return Ok(None);
            };
            highest = highest.max(id);
        }
    }
    let ignored = unnamed_curves(curves, sketch, entities);
    let mirror_axis = axis.and_then(|axis| {
        let crate::design::sketches::SketchFrame {
            origin,
            normal,
            u_axis,
        } = sketch.frame;
        let normal = normal.get().unit()?;
        let u = u_axis.get().unit()?;
        let v = normal.cross(u);
        let direction = axis.direction.as_raw().unit()?;
        if direction.dot(normal).abs() > resolution.angular_tolerance {
            return None;
        }
        let offset = axis.origin.get().vector_from(origin.get());
        Some(crate::design::geometry::MirrorAxis {
            origin: Point2::new(offset.dot(u), offset.dot(v)),
            direction: Point2::new(direction.dot(u), direction.dot(v)),
            tolerance: resolution.linear_tolerance,
        })
    });
    let later = entities
        .iter()
        .filter(|entity| entity.sketch == sketch.id && !entity.construction)
        .filter(|entity| {
            !ignored.contains(entity.id()) && !named.iter().any(|ring| ring.contains(entity.id()))
        })
        .filter(|entity| identity(entity).is_some_and(|id| id > highest))
        .map(|entity| entity.id().clone())
        .collect::<std::collections::HashSet<_>>();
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
        resolution.profile_work.note_later_curve_boundary_assumed();
    }
    Ok(profile)
}

/// The entities of `sketch` whose curve records carry tail marker `1`. A
/// counted region member list never names them.
fn unnamed_curves(
    curves: &[SketchCurveIdentity],
    sketch: &Sketch,
    entities: &[SketchEntity],
) -> std::collections::HashSet<cadmpeg_ir::design::ids::SketchEntityId> {
    let marked = curves
        .iter()
        .filter(|curve| curve.tail_marker == Some(1))
        .map(|curve| curve.id.as_str())
        .collect::<std::collections::HashSet<_>>();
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

/// The regions that the certified Extrude transition selects, when every
/// curve that the counted member rings name bounds one of them.
///
/// A ring names the curves of one face of the arrangement that omits the
/// curves with tail marker `1`; a face that such a curve splits is several
/// atomic regions, and no atomic region has the ring's curves. The transition
/// certificate (the far cap of a Join or `NewBody`, the removed planes of a
/// Cut) fixes the atomic regions that the Extrude takes; each named curve
/// has to bound one of them. A selection that names a curve identity the
/// Sketch no longer holds is left to the stale-identity rule.
pub(super) fn resolve_certified(
    stream: &str,
    profile: &DesignSketchProfileOperand,
    sketch: &Sketch,
    curves: &[SketchCurveIdentity],
    resolution: ScopedExtrudeProfileResolution<'_>,
    states: (i64, i64),
    sweep: &ExtrudeTravel,
) -> Result<Option<PlanarProfileRef>, CodecError> {
    let Some(selection) = &profile.region_selection else {
        return Ok(None);
    };
    let Ok(owner) = u32::try_from(profile.entity_id.suffix()) else {
        return Ok(None);
    };
    let Some(regions) = selection.resolution_regions() else {
        return Ok(None);
    };
    let mut named = Vec::new();
    for region in regions {
        for member in &region.members {
            let has_identity = curves.iter().any(|curve| {
                curve.owner_reference == Some(owner)
                    && curve.primary_id.get() == u64::from(member.curve_primary_id.get())
                    && crate::ids::native_stream(&curve.id) == Some(stream)
            });
            if !has_identity {
                return Ok(None);
            }
            let Some(entity) = sketch_profile_member_entity(
                stream,
                owner,
                member,
                sketch,
                curves,
                resolution.entities,
            ) else {
                return Ok(None);
            };
            named.push(vec![entity.clone()]);
        }
    }
    if named.is_empty() {
        return Ok(None);
    }
    Ok(super::stored_loop_cap::certified_regions_bounded_by(
        sketch, &named, resolution, states, sweep,
    )?
    .filter(|(_, losses)| losses.is_empty())
    .map(|(profile, _)| profile))
}

pub(super) fn resolve_stale(
    stream: &str,
    profile: &DesignSketchProfileOperand,
    sketch: &Sketch,
    curves: &[SketchCurveIdentity],
    resolution: ScopedExtrudeProfileResolution<'_>,
    states: (i64, i64),
    sweep: &ExtrudeTravel,
) -> Result<Option<PlanarProfileRef>, CodecError> {
    let Some(selection) = profile.planar_region_selection() else {
        return Ok(None);
    };
    let Ok(owner) = u32::try_from(profile.entity_id.suffix()) else {
        return Ok(None);
    };
    let mut stale = false;
    let Some(regions) = selection.resolution_regions() else {
        return Ok(None);
    };
    let mut owned = Vec::new();
    for region in regions {
        let mut members = Vec::new();
        for member in &region.members {
            let has_identity = curves.iter().any(|curve| {
                curve.owner_reference == Some(owner)
                    && curve.primary_id.get() == u64::from(member.curve_primary_id.get())
                    && crate::ids::native_stream(&curve.id) == Some(stream)
            });
            if has_identity {
                let Some(entity) = sketch_profile_member_entity(
                    stream,
                    owner,
                    member,
                    sketch,
                    curves,
                    resolution.entities,
                ) else {
                    return Ok(None);
                };
                members.push(entity.clone());
            } else {
                stale = true;
            }
        }
        owned.push(members);
    }
    if !stale {
        return Ok(None);
    }
    let Some(candidate) =
        super::cap_regions::compact::removed_candidate(sketch, resolution, states, sweep)?
    else {
        return Ok(None);
    };
    let PlanarProfileRef::SketchRegions { regions, .. } = &candidate else {
        return Ok(None);
    };
    if regions.len() != owned.len() {
        return Ok(None);
    }
    let mut assignments = vec![None; owned.len()];
    for index in 0..owned.len() {
        let mut visited = vec![false; owned.len()];
        if !assign_region(index, &owned, regions, &mut assignments, &mut visited) {
            return Ok(None);
        }
    }
    Ok(Some(candidate))
}

fn assign_region(
    index: usize,
    owned: &[Vec<cadmpeg_ir::design::ids::SketchEntityId>],
    regions: &[crate::design::profiles::SketchProfileRegion],
    assignments: &mut [Option<usize>],
    visited: &mut [bool],
) -> bool {
    for (target, region) in regions.iter().enumerate() {
        let crate::design::profiles::SketchProfileRegion::Trimmed {
            outer_boundary,
            hole_boundaries,
        } = region
        else {
            continue;
        };
        if visited[target]
            || !owned[index].iter().all(|entity| {
                outer_boundary
                    .iter()
                    .chain(hole_boundaries.iter().flatten())
                    .any(|use_| &use_.entity == entity)
            })
        {
            continue;
        }
        visited[target] = true;
        if assignments[target]
            .is_none_or(|previous| assign_region(previous, owned, regions, assignments, visited))
        {
            assignments[target] = Some(index);
            return true;
        }
    }
    false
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
    let Some(selection) = profile.planar_region_selection() else {
        return Ok(None);
    };
    let Ok(owner) = u32::try_from(profile.entity_id.suffix()) else {
        return Ok(None);
    };
    let Some(regions) = selection.resolution_regions() else {
        return Ok(None);
    };
    let mut rings = Vec::new();
    for region in regions {
        let mut members = Vec::new();
        for member in &region.members {
            let Some(entity) =
                sketch_profile_member_entity(stream, owner, member, sketch, curves, entities)
            else {
                return Ok(None);
            };
            members.push((
                SketchEntityUse {
                    entity: entity.clone(),
                    reversed: member.incidence_flag,
                },
                member.incidence_values.map(u32::from),
            ));
        }
        rings.push(members);
    }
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
        selected.assumptions.charge(resolution.profile_work);
    }
    Ok(result)
}

/// Close a counted member ring that lists every curve of a region except one
/// arc, by adding that arc to the ring.
///
/// The arc is added only when the listed members close no region at all: a
/// ring that closes a region once assumptions are allowed was refused by an
/// assumption gate, not by a missing curve. The arc is the one unlisted
/// non-construction curve whose two ends meet two different listed endpoints;
/// a second such arc, or a line that fits, leaves the selection native. A
/// unique line is not added: a stored selection omits a line as readily as it
/// omits a curve of an unselected neighbour region, so the line does not
/// identify the missing curve the way an arc closing a corner does. Curves
/// that a counted ring never names (tail marker `1`) are not candidates.
pub(super) fn resolve_arc_bridges(
    stream: &str,
    profile: &DesignSketchProfileOperand,
    sketch: &Sketch,
    curves: &[SketchCurveIdentity],
    entities: &[SketchEntity],
    resolution: ScopedExtrudeProfileResolution<'_>,
) -> Result<Option<PlanarProfileRef>, CodecError> {
    let Some(selection) = profile.planar_region_selection() else {
        return Ok(None);
    };
    let Some(regions) = selection.resolution_regions() else {
        return Ok(None);
    };
    let Ok(owner) = u32::try_from(profile.entity_id.suffix()) else {
        return Ok(None);
    };
    let flags = resolution.profile_work.assumed_flags();
    let inferred = resolution.profile_work.inferred_counts();
    let closes_without_bridge = resolve_with_bridge(
        stream,
        profile,
        sketch,
        curves,
        entities,
        resolution,
        (true, None, false),
    )?
    .is_some();
    resolution.profile_work.set_assumed_flags(flags);
    resolution.profile_work.set_inferred_counts(inferred);
    if closes_without_bridge {
        return Ok(None);
    }
    let mut excluded = unnamed_curves(curves, sketch, entities);
    let named = regions
        .iter()
        .flat_map(|region| &region.members)
        .filter_map(|member| {
            sketch_profile_member_entity(stream, owner, member, sketch, curves, entities).cloned()
        })
        .collect::<std::collections::HashSet<_>>();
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
        let selected = resolve_with_bridge(
            stream,
            profile,
            sketch,
            curves,
            entities,
            resolution,
            (
                true,
                Some(SketchEntityUse {
                    entity: bridge.clone(),
                    reversed,
                }),
                false,
            ),
        )?;
        if selected.is_some() {
            return Ok(selected);
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests;

/// The entities of `sketch` whose curve records belong to the owner of
/// `profile` and carry a persistent identity above every identity that the
/// member lists name. Curves with tail marker `1` are not later.
fn later_curves(
    stream: &str,
    owner: u32,
    profile: &DesignSketchProfileOperand,
    curves: &[SketchCurveIdentity],
    sketch: &Sketch,
    entities: &[SketchEntity],
) -> std::collections::HashSet<cadmpeg_ir::design::ids::SketchEntityId> {
    let Some(regions) = profile
        .planar_region_selection()
        .and_then(crate::records::topology::sketch_profile::DesignSketchProfileRegionSelection::resolution_regions)
    else {
        return std::collections::HashSet::new();
    };
    let named = regions
        .iter()
        .flat_map(|region| &region.members)
        .map(|member| u64::from(member.curve_primary_id.get()))
        .collect::<std::collections::HashSet<_>>();
    let Some(highest) = named.iter().copied().max() else {
        return std::collections::HashSet::new();
    };
    let later = curves
        .iter()
        .filter(|curve| {
            crate::ids::native_stream(&curve.id) == Some(stream)
                && curve.owner_reference == Some(owner)
                && curve.tail_marker != Some(1)
                && curve.primary_id.get() > highest
                && !named.contains(&curve.primary_id.get())
        })
        .map(|curve| curve.id.as_str())
        .collect::<std::collections::HashSet<_>>();
    entities
        .iter()
        .filter(|entity| entity.sketch == sketch.id)
        .filter(|entity| {
            entity
                .native_ref
                .as_deref()
                .is_some_and(|native| later.contains(native))
        })
        .map(|entity| entity.id().clone())
        .collect()
}
