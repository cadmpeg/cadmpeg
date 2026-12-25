// SPDX-License-Identifier: Apache-2.0
//! Resolve stored profile rings as the area that their own curves enclose.

use super::{
    native_stream, profile_curve_selection_curves, sketch_profile_member_entity, DesignOperandRole,
    DesignParameterScope, EntitySelectionPathResolution, ScopedExtrudeProfileResolution,
    SketchCurveSelectionResolution,
};
use crate::design::geometry::counted_incidence::named_pieces;
use crate::design::geometry::ring_assumptions::RingAssumptions;
use crate::design::geometry::ProfileGeometryWork;
use crate::design::profiles::{PlanarProfileRef, SketchProfileBoundaryUse, SketchProfileRegion};
use crate::design::sketches::{Sketch, SketchEntity, SketchEntityUse};
use crate::records::sketch_geometry::SketchCurveIdentity;
use crate::records::sketch_placement::DesignSketchPlacement;
use crate::records::topology::construction::DesignConstructionOperandGroup;
use crate::records::topology::sketch_profile::{
    DesignSketchProfileOperand, DesignSketchProfileRegion,
};
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::geometry::procedural_curves::DirectedParameterRange;
use std::collections::{BTreeSet, HashSet};
use std::ops::Deref;

/// The curves of one stored loop, each with its traversal and its piece
/// ordinal and piece count.
pub(super) type Ring = Vec<(SketchEntityUse, [u32; 2])>;

/// Whether the curves of a stored region may run along one another on its
/// boundary.
#[derive(Clone, Copy)]
pub(super) enum Coincident {
    /// Such a region has no reading.
    Refused,
    /// The region is read, and the assumption on the traversal flags of these
    /// curves is noted.
    Assumed,
    /// As `Assumed`, for a profile with a ring of which a line was lengthened
    /// after the pick. A circle with a coincident twin can also have the
    /// assumed node at angle pi, which is noted. A profile without such a line
    /// has no reading.
    AssumedWithLengthenedLines,
    /// As `Assumed`, and the entries of fewer than half of the edges of a loop
    /// can run against it, when these edges are lines.
    AssumedWithLinesAgainstFlags,
    /// As `Assumed`, and a curve of a ring that has another number of pieces now
    /// than its entry counts can bound the ring with other pieces, or not bound
    /// it.
    AssumedWithChangedCurves,
}

/// Read the rings of the one profile that `scope` stores.
pub(super) fn of_extrude(
    scope: &DesignParameterScope,
    selection: &SketchCurveSelectionResolution<'_>,
    resolution: ScopedExtrudeProfileResolution<'_>,
    coincident: Coincident,
) -> Result<Option<PlanarProfileRef>, CodecError> {
    let Some(stream) = native_stream(&scope.id) else {
        return Ok(None);
    };
    if let Some(operand) = scope
        .extrude_profile()
        .filter(|operand| operand.planar_region_selection().is_some())
    {
        if !operand_is_whole(scope, operand, selection) {
            return Ok(None);
        }
        let Some(placement) =
            DesignSketchPlacement::sole_of_sketch(selection.placements, stream, &operand.entity_id)
        else {
            return Ok(None);
        };
        let id = crate::record_ids::neutral_sketch_id(placement);
        let Some(sketch) = selection.sketches.iter().find(|sketch| sketch.id == id) else {
            return Ok(None);
        };
        return resolve_operand(
            stream,
            operand,
            sketch,
            selection.curve_identities,
            resolution,
            coincident,
        );
    }
    let mut groups = selection.groups.iter().filter(|group| {
        native_stream(&group.id) == Some(stream)
            && group.scope_record_index == scope.record_index
            && group.role() == DesignOperandRole::PROFILE
    });
    let (Some(group), None) = (groups.next(), groups.next()) else {
        return Ok(None);
    };
    resolve_group(group, &selection.path_resolution(), resolution, coincident)
}

/// Whether `operand` states the whole profile of `scope`: no profile group
/// holds another member.
pub(super) fn operand_is_whole(
    scope: &DesignParameterScope,
    operand: &DesignSketchProfileOperand,
    selection: &SketchCurveSelectionResolution<'_>,
) -> bool {
    selection
        .groups
        .iter()
        .filter(|group| {
            native_stream(&group.id) == native_stream(&scope.id)
                && group.scope_record_index == scope.record_index
                && group.role() == DesignOperandRole::PROFILE
        })
        .all(|group| matches!(group.members(), [member] if member.value == operand.record_index))
}

/// Read the rings of a sketch-profile operand's nested region selection.
fn resolve_operand(
    stream: &str,
    operand: &DesignSketchProfileOperand,
    sketch: &Sketch,
    curves: &[SketchCurveIdentity],
    resolution: ScopedExtrudeProfileResolution<'_>,
    coincident: Coincident,
) -> Result<Option<PlanarProfileRef>, CodecError> {
    let (Some(selection), Ok(owner)) = (
        operand.planar_region_selection(),
        u32::try_from(operand.entity_id.suffix()),
    ) else {
        return Ok(None);
    };
    let mut regions = Vec::new();
    for selected in selection.selected_regions() {
        let Some(parts) = selected.resolution() else {
            return Ok(None);
        };
        for loops in parts {
            let Some(rings) =
                operand_region(stream, owner, &loops, sketch, curves, resolution.entities)
            else {
                return Ok(None);
            };
            regions.push(rings);
        }
    }
    resolve(&regions, sketch, resolution, coincident)
}

/// The exterior ring and then the hole rings of one region of an operand.
/// `None` when a member names no single curve of the Sketch.
pub(super) fn operand_region(
    stream: &str,
    owner: u32,
    loops: &[&DesignSketchProfileRegion],
    sketch: &Sketch,
    curves: &[SketchCurveIdentity],
    entities: &[SketchEntity],
) -> Option<Vec<Ring>> {
    let mut exterior = None;
    let mut rings = Vec::new();
    for stored_loop in loops {
        let mut ring = Ring::new();
        for member in &stored_loop.members {
            let entity =
                sketch_profile_member_entity(stream, owner, member, sketch, curves, entities)?;
            ring.push((
                SketchEntityUse {
                    entity: entity.clone(),
                    reversed: member.incidence_flag,
                },
                member.incidence_values.map(u32::from),
            ));
        }
        if stored_loop.hole {
            rings.push(ring);
        } else if exterior.replace(ring).is_some() {
            return None;
        }
    }
    rings.insert(0, exterior?);
    Some(rings)
}

/// Read the rings of the profile curve selections of `group`.
pub(super) fn resolve_group(
    group: &DesignConstructionOperandGroup,
    path: &EntitySelectionPathResolution<'_>,
    resolution: ScopedExtrudeProfileResolution<'_>,
    coincident: Coincident,
) -> Result<Option<PlanarProfileRef>, CodecError> {
    let Some(stream) = native_stream(&group.id) else {
        return Ok(None);
    };
    let Some((sketch, named)) = profile_curve_selection_curves(group, stream, path, true) else {
        return Ok(None);
    };
    let Some(sketch) = path.sketches.iter().find(|source| source.id == sketch) else {
        return Ok(None);
    };
    let mut named = named.into_iter();
    let mut regions = Vec::new();
    for (ordinal, member) in group.members().iter().enumerate() {
        let Some(selection) = path.profile_curves.iter().find(|selection| {
            native_stream(&selection.id) == Some(stream)
                && selection.scope_record_index == group.scope_record_index
                && selection.group_record_index == group.record_index
                && usize::try_from(selection.group_member_ordinal).ok() == Some(ordinal)
                && selection.record_index == member.value
        }) else {
            return Ok(None);
        };
        for stored in &selection.groups {
            let start = regions.len();
            let mut composed = HashSet::new();
            for (position, loops) in std::iter::once(&stored.region)
                .chain(&stored.further)
                .enumerate()
            {
                let mut exterior = None;
                let mut holes = Vec::new();
                for stored_loop in loops {
                    let mut ring = Ring::new();
                    for entry in &stored_loop.entries {
                        let ([direction @ (0 | 1), ordinal, count], Some(entity)) =
                            (entry.entry_fields, named.next())
                        else {
                            return Ok(None);
                        };
                        ring.push((
                            SketchEntityUse {
                                entity,
                                reversed: direction == 1,
                            },
                            [ordinal, count],
                        ));
                    }
                    if !stored_loop.outer {
                        holes.push(ring);
                    } else if exterior.replace(ring).is_some() {
                        return Ok(None);
                    }
                }
                // The further regions compose the first one.
                if position == 0 && !stored.further.is_empty() {
                    composed = exterior
                        .iter()
                        .chain(&holes)
                        .flatten()
                        .map(|(use_, _)| use_.entity.clone())
                        .collect();
                    continue;
                }
                let Some(exterior) = exterior else {
                    return Ok(None);
                };
                holes.insert(0, exterior);
                regions.push(holes);
            }
            for (use_, _) in regions.iter().skip(start).flatten().flatten() {
                composed.remove(&use_.entity);
            }
            if !composed.is_empty() {
                return Ok(None);
            }
        }
    }
    if named.next().is_some() {
        return Ok(None);
    }
    resolve(&regions, sketch, resolution, coincident)
}

/// The areas that `stored` encloses, one exterior ring and its hole rings per
/// region. `None` when the curves of a region do not close its rings with the
/// stored pieces.
fn resolve(
    stored: &[Vec<Ring>],
    sketch: &Sketch,
    resolution: ScopedExtrudeProfileResolution<'_>,
    coincident: Coincident,
) -> Result<Option<PlanarProfileRef>, CodecError> {
    let restated;
    let stored = if matches!(coincident, Coincident::AssumedWithLengthenedLines) {
        let mut lengthened = false;
        let mut current = Vec::with_capacity(stored.len());
        for rings in stored {
            let changed = with_lengthened_lines(rings, resolution);
            lengthened |= changed.is_some();
            current.push(changed.unwrap_or_else(|| rings.clone()));
        }
        if !lengthened {
            return Ok(None);
        }
        restated = current;
        restated.as_slice()
    } else {
        stored
    };
    let mut regions = Vec::new();
    for rings in stored {
        let Some(region) = region(rings, sketch, resolution, coincident)? else {
            return Ok(None);
        };
        if !regions.contains(&region) {
            regions.push(region);
        }
    }
    Ok(PlanarProfileRef::sketch_regions(sketch.id.clone(), regions).ok())
}

/// `rings` with their entries restated for the lines that were lengthened after
/// the pick. `None` when no ring has such a line.
fn with_lengthened_lines(
    rings: &[Ring],
    resolution: ScopedExtrudeProfileResolution<'_>,
) -> Option<Vec<Ring>> {
    let mut lengthened = false;
    let mut current = Vec::with_capacity(rings.len());
    for ring in rings {
        let restated = crate::design::geometry::counted_incidence::members_of_lengthened_lines(
            ring,
            resolution.entities,
            resolution.linear_tolerance,
            resolution.profile_work,
        );
        lengthened |= restated.is_some();
        current.push(restated.unwrap_or_else(|| ring.clone()));
    }
    lengthened.then_some(current)
}

/// The area that `rings` enclose, the exterior ring first. `None` when their
/// curves do not close them with the stored pieces.
///
/// With [`Coincident::Refused`] the area is one face of the curves of the
/// rings. Else it can also hold pieces of these curves that no entry names.
pub(super) fn region(
    rings: &[Ring],
    sketch: &Sketch,
    resolution: ScopedExtrudeProfileResolution<'_>,
    coincident: Coincident,
) -> Result<Option<SketchProfileRegion>, CodecError> {
    let face = region_of_one_face(rings, sketch, resolution, coincident)?;
    if face.is_some() || matches!(coincident, Coincident::Refused) {
        return Ok(face);
    }
    region_of_named_pieces(rings, sketch, resolution, coincident)
}

/// The area inside the loops that the named pieces of `rings` make.
fn region_of_named_pieces(
    rings: &[Ring],
    sketch: &Sketch,
    resolution: ScopedExtrudeProfileResolution<'_>,
    coincident: Coincident,
) -> Result<Option<SketchProfileRegion>, CodecError> {
    let ScopedExtrudeProfileResolution {
        entities,
        linear_tolerance: tolerance,
        profile_work: work,
        ctx,
        ..
    } = resolution;
    let stored = |flags| {
        named_pieces::loops_of_rings(rings, sketch, entities, (tolerance, flags), work, ctx)
    };
    let traced = match coincident {
        Coincident::AssumedWithChangedCurves => {
            named_pieces::loops_of_changed_rings(rings, sketch, entities, tolerance, work, ctx)?
        }
        Coincident::AssumedWithLinesAgainstFlags => stored(named_pieces::Flags::FewLinesAgainst)?,
        Coincident::Refused | Coincident::Assumed | Coincident::AssumedWithLengthenedLines => {
            stored(named_pieces::Flags::WithLoop)?
        }
    };
    let Some(traced) = traced else {
        return Ok(None);
    };
    let Some(region) = trimmed_region(
        &traced.outer,
        traced.holes.iter().map(Deref::deref),
        sketch,
        entities,
        tolerance,
        work,
    ) else {
        return Ok(None);
    };
    if traced.coincident {
        work.note_coincident_direction_assumed();
    }
    Ok(Some(region))
}

/// The area that the curves of `rings` bound as one face of their arrangement.
fn region_of_one_face(
    rings: &[Ring],
    sketch: &Sketch,
    resolution: ScopedExtrudeProfileResolution<'_>,
    coincident: Coincident,
) -> Result<Option<SketchProfileRegion>, CodecError> {
    let ScopedExtrudeProfileResolution {
        entities,
        linear_tolerance: tolerance,
        profile_work: work,
        ctx,
        ..
    } = resolution;
    let own = entities
        .iter()
        .filter(|entity| {
            entity.sketch == sketch.id
                && rings
                    .iter()
                    .flatten()
                    .any(|(use_, _)| &use_.entity == entity.id())
        })
        .cloned()
        .collect::<Vec<_>>();
    if own.iter().any(|entity| entity.construction) {
        return Ok(None);
    }
    let Some(selected) = crate::design::geometry::arrangement_regions_of_own_rings(
        sketch, &own, rings, tolerance, work, ctx,
    )?
    else {
        return Ok(None);
    };
    let lengthened = matches!(coincident, Coincident::AssumedWithLengthenedLines);
    let allowed = RingAssumptions::PIECE_PARTITION
        | RingAssumptions::COINCIDENT.when(!matches!(coincident, Coincident::Refused))
        | RingAssumptions::COINCIDENT_CIRCLE_PIECE.when(lengthened);
    if !allowed.holds(selected.assumptions) {
        return Ok(None);
    }
    let region = sole_region(&selected.regions, sketch, entities, tolerance, work);
    if region.is_some() && selected.assumptions.holds(RingAssumptions::COINCIDENT) {
        work.note_coincident_direction_assumed();
    }
    if region.is_some()
        && selected
            .assumptions
            .holds(RingAssumptions::COINCIDENT_CIRCLE_PIECE)
    {
        work.note_coincident_circle_piece_assumed();
    }
    Ok(region)
}

/// The one region of `regions`, as [`trimmed_region`] states it.
pub(super) fn sole_region(
    regions: &[SketchProfileRegion],
    sketch: &Sketch,
    entities: &[SketchEntity],
    tolerance: f64,
    work: &ProfileGeometryWork,
) -> Option<SketchProfileRegion> {
    let [SketchProfileRegion::Trimmed {
        outer_boundary,
        hole_boundaries,
    }] = regions
    else {
        return None;
    };
    let holes = hole_boundaries.iter().map(Deref::deref);
    trimmed_region(outer_boundary, holes, sketch, entities, tolerance, work)
}

/// The region of an exterior loop and its hole loops, where a loop that one
/// closed curve makes is one use of the whole curve. The arrangement divides
/// such a curve at points that no curve cuts. `None` when a piece ends between
/// two cuts of the complete Sketch: it has no neutral fragment.
fn trimmed_region<'a>(
    outer: &[SketchProfileBoundaryUse],
    holes: impl Iterator<Item = &'a [SketchProfileBoundaryUse]>,
    sketch: &Sketch,
    entities: &[SketchEntity],
    tolerance: f64,
    work: &ProfileGeometryWork,
) -> Option<SketchProfileRegion> {
    let outer = whole_curve(outer)?;
    let holes = holes.map(whole_curve).collect::<Option<Vec<_>>>()?;
    work.trimmed_sketch_region(sketch, entities, &outer, &holes, tolerance)?;
    SketchProfileRegion::trimmed(outer, holes).ok()
}

fn whole_curve(ring: &[SketchProfileBoundaryUse]) -> Option<Vec<SketchProfileBoundaryUse>> {
    let first = ring.first()?;
    if ring.len() == 1 || ring.iter().any(|use_| use_.entity != first.entity) {
        return Some(ring.to_vec());
    }
    let ends = ring
        .iter()
        .flat_map(|use_| use_.parameter_range.endpoints());
    let low = ends.clone().fold(f64::INFINITY, f64::min);
    let high = ends.fold(f64::NEG_INFINITY, f64::max);
    Some(vec![SketchProfileBoundaryUse {
        parameter_range: DirectedParameterRange::new([low, high]).ok()?,
        ..first.clone()
    }])
}

/// The curves of an exterior loop and of each hole loop.
type RegionCurves<'a> = (
    BTreeSet<&'a SketchEntityId>,
    BTreeSet<BTreeSet<&'a SketchEntityId>>,
);

/// Whether the regions `own` of the stored rings have the loops of the
/// whole-loop regions `whole`.
pub(super) fn states_loops(
    own: &PlanarProfileRef,
    whole: &PlanarProfileRef,
    sketches: &[Sketch],
) -> bool {
    match (region_curves(own, sketches), region_curves(whole, sketches)) {
        (Some(own), Some(whole)) => own == whole,
        _ => false,
    }
}

fn region_curves<'a>(
    profile: &'a PlanarProfileRef,
    sketches: &'a [Sketch],
) -> Option<BTreeSet<RegionCurves<'a>>> {
    let PlanarProfileRef::SketchRegions { sketch, regions } = profile else {
        return None;
    };
    let source = sketches.iter().find(|source| source.id == *sketch)?;
    regions
        .iter()
        .map(|region| -> Option<RegionCurves<'a>> {
            let mut rings = region
                .rings(source)?
                .into_iter()
                .map(|ring| ring.curves().collect());
            Some((rings.next()?, rings.collect()))
        })
        .collect()
}
