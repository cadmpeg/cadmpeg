// SPDX-License-Identifier: Apache-2.0
//! Resolve stored profile rings as the area that their own curves enclose.

use super::stored_rings::{member_selections, operand_loops, rings, Ring, StoredRegion};
use super::{
    native_stream, profile_curve_selection_curves, sketch_profile_entity, DesignOperandRole,
    DesignParameterScope, EntitySelectionPathResolution, ScopedExtrudeProfileResolution,
    SketchCurveSelectionResolution,
};
use crate::design::geometry::counted_incidence::named_pieces;
use crate::design::geometry::profile_notes::ProfileNotes;
use crate::design::geometry::ProfileGeometryWork;
use crate::design::profiles::{PlanarProfileRef, SketchProfileBoundaryUse, SketchProfileRegion};
use crate::design::sketch_curves::CurveName;
use crate::design::sketches::{Sketch, SketchEntity};
use cadmpeg_core::CodecError;
use cadmpeg_f3d_native::records::sketch_geometry::SketchCurveIdentity;
use cadmpeg_f3d_native::records::sketch_placement::DesignSketchPlacement;
use cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup;
use cadmpeg_f3d_native::records::topology::entity_selection::DesignProfileCurveSelection;
use cadmpeg_f3d_native::records::topology::sketch_profile::{
    DesignSketchProfileOperand, DesignSketchProfileRegion,
};
use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::geometry::procedural_curves::DirectedParameterRange;
use std::collections::{BTreeSet, HashSet};
use std::ops::Deref;

#[derive(Clone, Copy)]
pub(super) enum Coincident {
    Refused,
    Assumed,
    AssumedWithLengthenedLines,
    AssumedWithLinesAgainstFlags,
    /// As `Assumed`, and a curve of a ring that has another number of pieces now
    /// than its entry counts can bound the ring with other pieces, or not bound
    /// it.
    AssumedWithChangedCurves,
    /// As `AssumedWithChangedCurves`, and lines can run against their flags.
    AssumedWithChangedCurvesAndLinesAgainstFlags,
}

impl Coincident {
    /// The readings of rings whose Sketch was edited after the pick, or whose
    /// lines run against their flags, in the order in which they are tried.
    pub(super) const OF_EDITED_SKETCH: [Self; 4] = [
        Self::AssumedWithLengthenedLines,
        Self::AssumedWithLinesAgainstFlags,
        Self::AssumedWithChangedCurves,
        Self::AssumedWithChangedCurvesAndLinesAgainstFlags,
    ];

    pub(super) fn lines_against_flags(self) -> bool {
        matches!(
            self,
            Self::AssumedWithLinesAgainstFlags | Self::AssumedWithChangedCurvesAndLinesAgainstFlags
        )
    }

    pub(super) fn changed_curves(self) -> bool {
        matches!(
            self,
            Self::AssumedWithChangedCurves | Self::AssumedWithChangedCurvesAndLinesAgainstFlags
        )
    }
}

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
        let path = selection.path_resolution();
        return resolve_operand(stream, operand, &path, resolution, coincident);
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

/// The area of the stored rings of the only profile group of a Revolve.
pub(super) fn of_revolve(
    group: &DesignConstructionOperandGroup,
    operand: Option<&DesignSketchProfileOperand>,
    path: &EntitySelectionPathResolution<'_>,
    resolution: ScopedExtrudeProfileResolution<'_>,
    coincident: Coincident,
) -> Result<Option<PlanarProfileRef>, CodecError> {
    let Some(stream) = native_stream(&group.id) else {
        return Ok(None);
    };
    match operand.filter(|operand| operand.planar_region_selection().is_some()) {
        Some(operand) => resolve_operand(stream, operand, path, resolution, coincident),
        None => resolve_group(group, path, resolution, coincident),
    }
}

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

fn resolve_operand(
    stream: &str,
    operand: &DesignSketchProfileOperand,
    path: &EntitySelectionPathResolution<'_>,
    resolution: ScopedExtrudeProfileResolution<'_>,
    coincident: Coincident,
) -> Result<Option<PlanarProfileRef>, CodecError> {
    let Some(placement) =
        DesignSketchPlacement::sole_of_sketch(path.placements, stream, &operand.entity_id)
    else {
        return Ok(None);
    };
    let id = crate::record_ids::neutral_sketch_id(placement);
    let Some(sketch) = path.sketches.iter().find(|sketch| sketch.id == id) else {
        return Ok(None);
    };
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
            let Some(rings) = operand_region(
                stream,
                owner,
                &loops,
                sketch,
                path.curve_identities,
                resolution.entities,
            ) else {
                return Ok(None);
            };
            regions.push(rings);
        }
    }
    resolve(&regions, sketch, resolution, coincident)
}

pub(super) fn operand_region(
    stream: &str,
    owner: u32,
    loops: &[&DesignSketchProfileRegion],
    sketch: &Sketch,
    curves: &[SketchCurveIdentity],
    entities: &[SketchEntity],
) -> Option<Vec<Ring>> {
    rings(&operand_loops(loops), |entry| {
        let name = CurveName::of_entry(stream, owner, entry.primary_id, entry.secondary_id);
        sketch_profile_entity(name, sketch, curves, entities).cloned()
    })
}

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
    let Some(regions) = group_regions(group, path.profile_curves, named) else {
        return Ok(None);
    };
    resolve(&regions, sketch, resolution, coincident)
}

/// The stored regions of `group` whose rings close with their stored pieces.
pub(super) fn closed_regions(
    group: &DesignConstructionOperandGroup,
    path: &EntitySelectionPathResolution<'_>,
    sketch: &Sketch,
    resolution: ScopedExtrudeProfileResolution<'_>,
) -> Result<Vec<SketchProfileRegion>, CodecError> {
    let stored = native_stream(&group.id)
        .and_then(|stream| profile_curve_selection_curves(group, stream, path, true))
        .filter(|(owner, _)| *owner == sketch.id)
        .and_then(|(_, named)| group_regions(group, path.profile_curves, named));
    let mut closed = Vec::new();
    for rings in stored.iter().flatten() {
        closed.extend(region(rings, sketch, resolution, Coincident::Refused)?);
    }
    Ok(closed)
}

/// The rings of each region that the profile curve selections of `group`
/// store. `named` has the curve of each entry in stored order. `None` when a
/// region has no reading or two exteriors, or its further regions leave out a
/// curve of it.
pub(super) fn group_regions(
    group: &DesignConstructionOperandGroup,
    selections: &[DesignProfileCurveSelection],
    named: Vec<SketchEntityId>,
) -> Option<Vec<Vec<Ring>>> {
    let mut named = named.into_iter();
    let mut regions = Vec::new();
    for selection in member_selections(group, selections) {
        for stored in &selection?.groups {
            let region = StoredRegion::of_selection(stored)?;
            if region.further.is_empty() {
                regions.push(rings(&region.first, |_| named.next())?);
                continue;
            }
            if region.first.iter().filter(|stored| stored.outer).count() > 1 {
                return None;
            }
            let mut composed = region
                .first
                .iter()
                .flat_map(|stored| &stored.entries)
                .map(|_| named.next())
                .collect::<Option<HashSet<_>>>()?;
            for loops in &region.further {
                let part = rings(loops, |_| named.next())?;
                for (use_, _) in part.iter().flatten() {
                    composed.remove(&use_.entity);
                }
                regions.push(part);
            }
            if !composed.is_empty() {
                return None;
            }
        }
    }
    named.next().is_none().then_some(regions)
}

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

/// The region of `rings`, where each entry names a piece that its curve has
/// today and runs with its loop.
pub(super) fn region_of_every_entry(
    rings: &[Ring],
    sketch: &Sketch,
    resolution: ScopedExtrudeProfileResolution<'_>,
) -> Result<Option<SketchProfileRegion>, CodecError> {
    let ScopedExtrudeProfileResolution {
        entities,
        linear_tolerance: tolerance,
        profile_work: work,
        ctx,
        ..
    } = resolution;
    let reading = (tolerance, named_pieces::Flags::EachWithLoop);
    let traced = named_pieces::loops_of_rings(rings, sketch, entities, reading, work, ctx)?;
    Ok(traced.and_then(|traced| {
        let holes = traced.holes.iter().map(Deref::deref);
        trimmed_region(&traced.outer, holes, sketch, entities, tolerance, work)
    }))
}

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
    let flags = if coincident.lines_against_flags() {
        named_pieces::Flags::LinesAgainst
    } else {
        named_pieces::Flags::WithLoop
    };
    let reading = (tolerance, flags);
    let traced = if coincident.changed_curves() {
        named_pieces::loops_of_changed_rings(rings, sketch, entities, reading, work, ctx)?
    } else {
        named_pieces::loops_of_rings(rings, sketch, entities, reading, work, ctx)?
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
        work.note(ProfileNotes::COINCIDENT);
    }
    Ok(Some(region))
}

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
    let Some(selected) = crate::design::geometry::arrangement_regions_matching_counted_rings(
        sketch,
        &own,
        (rings, true),
        (&HashSet::new(), &HashSet::new()),
        tolerance,
        work,
        ctx,
    )?
    else {
        return Ok(None);
    };
    let lengthened = matches!(coincident, Coincident::AssumedWithLengthenedLines);
    let allowed = ProfileNotes::PIECE_PARTITION
        | ProfileNotes::COINCIDENT.when(!matches!(coincident, Coincident::Refused))
        | ProfileNotes::COINCIDENT_CIRCLE_PIECE.when(lengthened);
    if !allowed.holds(selected.assumptions) {
        return Ok(None);
    }
    let region = sole_region(&selected.regions, sketch, entities, tolerance, work);
    if region.is_some() && selected.assumptions.holds(ProfileNotes::COINCIDENT) {
        work.note(ProfileNotes::COINCIDENT);
    }
    if region.is_some()
        && selected
            .assumptions
            .holds(ProfileNotes::COINCIDENT_CIRCLE_PIECE)
    {
        work.note(ProfileNotes::COINCIDENT_CIRCLE_PIECE);
    }
    Ok(region)
}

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

type RegionCurves<'a> = (
    BTreeSet<&'a SketchEntityId>,
    BTreeSet<BTreeSet<&'a SketchEntityId>>,
);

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
