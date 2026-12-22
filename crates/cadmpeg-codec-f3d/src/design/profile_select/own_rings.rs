// SPDX-License-Identifier: Apache-2.0
//! Resolve stored profile rings as the area that their own curves enclose.

use super::cap_regions::overlap::{an_outline_lies_inside, curve_enters_region_interior};
use super::{
    native_stream, profile_curve_selection_curves, sketch_profile_member_entity, DesignOperandRole,
    DesignParameterScope, EntitySelectionPathResolution, ScopedExtrudeProfileResolution,
    SketchCurveSelectionResolution,
};
use crate::design::profiles::{PlanarProfileRef, SketchProfileRegion};
use crate::design::sketches::{Sketch, SketchEntityUse};
use crate::records::sketch_geometry::SketchCurveIdentity;
use crate::records::topology::construction::DesignConstructionOperandGroup;
use crate::records::topology::sketch_profile::DesignSketchProfileOperand;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::ids::SketchEntityId;
use std::collections::HashSet;

/// The curves of one stored loop, each with its traversal and its piece
/// ordinal and piece count.
type Ring = Vec<(SketchEntityUse, [u32; 2])>;

/// The loops of the selected regions, with the record that stores them.
struct StoredRings {
    /// One exterior ring and its hole rings per region.
    regions: Vec<Vec<Ring>>,
    /// The lowest record index of the selection records.
    record_index: u32,
    /// The records use typed references, whose reading no Fusion readback
    /// confirms.
    typed: bool,
}

/// What the stored rings of a profile state.
pub(super) enum OwnRings {
    /// The area that the rings enclose. `assumed` holds when an unlisted
    /// curve reaches into it and the stored form is one that no Fusion
    /// readback confirms.
    Area {
        profile: PlanarProfileRef,
        assumed: bool,
    },
    /// An unlisted closed shape inside the area is older than the selection.
    OlderShape,
}

/// Read the rings of the one profile that `scope` stores.
pub(super) fn of_extrude(
    scope: &DesignParameterScope,
    selection: &SketchCurveSelectionResolution<'_>,
    resolution: ScopedExtrudeProfileResolution<'_>,
) -> Result<Option<OwnRings>, CodecError> {
    let Some(stream) = native_stream(&scope.id) else {
        return Ok(None);
    };
    if let Some(operand) = scope
        .extrude_profile()
        .filter(|operand| operand.planar_region_selection().is_some())
    {
        // The operand states the whole profile when no group holds another
        // member.
        let mut roots = selection.groups.iter().filter(|group| {
            native_stream(&group.id) == Some(stream)
                && group.scope_record_index == scope.record_index
                && group.role() == DesignOperandRole::PROFILE
        });
        if roots.any(
            |group| !matches!(group.members(), [member] if member.value == operand.record_index),
        ) {
            return Ok(None);
        }
        let mut placements = selection.placements.iter().filter(|placement| {
            native_stream(&placement.id) == Some(stream) && placement.entity_id == operand.entity_id
        });
        let (Some(placement), None) = (placements.next(), placements.next()) else {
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
    resolve_group(
        group,
        &selection.path_resolution(),
        selection.curve_identities,
        resolution,
    )
}

/// Read the rings of a sketch-profile operand's nested region selection.
fn resolve_operand(
    stream: &str,
    operand: &DesignSketchProfileOperand,
    sketch: &Sketch,
    curves: &[SketchCurveIdentity],
    resolution: ScopedExtrudeProfileResolution<'_>,
) -> Result<Option<OwnRings>, CodecError> {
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
            let mut exterior = None;
            let mut holes = Vec::new();
            for stored_loop in loops {
                let mut ring = Ring::new();
                for member in &stored_loop.members {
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
                    ring.push((
                        SketchEntityUse {
                            entity: entity.clone(),
                            reversed: member.incidence_flag,
                        },
                        member.incidence_values.map(u32::from),
                    ));
                }
                if stored_loop.hole {
                    holes.push(ring);
                } else if exterior.replace(ring).is_some() {
                    return Ok(None);
                }
            }
            let Some(exterior) = exterior else {
                return Ok(None);
            };
            holes.insert(0, exterior);
            regions.push(holes);
        }
    }
    resolve(
        stream,
        &StoredRings {
            regions,
            record_index: operand.record_index,
            typed: false,
        },
        sketch,
        curves,
        resolution,
    )
}

/// Read the rings of the profile curve selections of `group`.
pub(super) fn resolve_group(
    group: &DesignConstructionOperandGroup,
    path: &EntitySelectionPathResolution<'_>,
    curves: &[SketchCurveIdentity],
    resolution: ScopedExtrudeProfileResolution<'_>,
) -> Result<Option<OwnRings>, CodecError> {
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
    let mut record_index = u32::MAX;
    let mut typed = false;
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
        record_index = record_index.min(selection.record_index);
        typed |= !selection.compact_references();
        for stored in &selection.groups {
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
                    continue;
                }
                let Some(exterior) = exterior else {
                    return Ok(None);
                };
                holes.insert(0, exterior);
                regions.push(holes);
            }
        }
    }
    if named.next().is_some() {
        return Ok(None);
    }
    resolve(
        stream,
        &StoredRings {
            regions,
            record_index,
            typed,
        },
        sketch,
        curves,
        resolution,
    )
}

fn resolve(
    stream: &str,
    stored: &StoredRings,
    sketch: &Sketch,
    curves: &[SketchCurveIdentity],
    resolution: ScopedExtrudeProfileResolution<'_>,
) -> Result<Option<OwnRings>, CodecError> {
    let ScopedExtrudeProfileResolution {
        entities,
        linear_tolerance: tolerance,
        profile_work: work,
        ctx,
        ..
    } = resolution;
    let listed = stored
        .regions
        .iter()
        .flatten()
        .flatten()
        .map(|(use_, _)| &use_.entity)
        .collect::<HashSet<_>>();
    if listed.is_empty() {
        return Ok(None);
    }
    let older = curves
        .iter()
        .filter(|curve| {
            native_stream(&curve.id) == Some(stream) && curve.record_index < stored.record_index
        })
        .map(|curve| curve.id.as_str())
        .collect::<HashSet<_>>();
    let unlisted = |entity: &&crate::design::sketches::SketchEntity| {
        entity.sketch == sketch.id && !entity.construction && !listed.contains(entity.id())
    };
    let older_shapes = entities
        .iter()
        .filter(unlisted)
        .filter(|entity| {
            entity
                .native_ref
                .as_deref()
                .is_some_and(|native| older.contains(native))
        })
        .cloned()
        .collect::<Vec<_>>();
    let empty = HashSet::<SketchEntityId>::new();
    let mut regions = Vec::new();
    let mut inferred_form = stored.typed;
    let mut reached = false;
    for rings in &stored.regions {
        inferred_form |= rings.len() > 1;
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
            rings,
            (&empty, &empty),
            tolerance,
            work,
            ctx,
        )?
        else {
            return Ok(None);
        };
        if !selected.identity_unique
            || selected.crossing_runs_assumed()
            || selected.assumptions.coincident
            || selected.assumptions.island_absence
            || selected.assumptions.coincident_circle_piece
        {
            return Ok(None);
        }
        let [region] = selected.regions.as_slice() else {
            return Ok(None);
        };
        let SketchProfileRegion::Trimmed {
            outer_boundary,
            hole_boundaries,
        } = region
        else {
            return Ok(None);
        };
        let holes = hole_boundaries
            .iter()
            .map(|hole| hole.to_vec())
            .collect::<Vec<_>>();
        // A piece whose ends lie between two cuts of the complete Sketch has
        // no neutral fragment.
        if work
            .trimmed_sketch_region(sketch, entities, outer_boundary, &holes, tolerance)
            .is_none()
        {
            return Ok(None);
        }
        if !older_shapes.is_empty() {
            let Some(outlines) = crate::design::geometry::closed_shape_outlines(
                sketch,
                &older_shapes,
                tolerance,
                work,
                ctx,
            )?
            else {
                return Ok(None);
            };
            match an_outline_lies_inside(&outlines, &selected.regions, entities, tolerance, ctx)? {
                Some(false) => {}
                Some(true) => return Ok(Some(OwnRings::OlderShape)),
                None => return Ok(None),
            }
        }
        for entity in entities.iter().filter(unlisted) {
            reached = reached
                || curve_enters_region_interior(
                    entity,
                    &selected.regions,
                    entities,
                    tolerance,
                    ctx,
                )?;
        }
        if !regions.contains(region) {
            regions.push(region.clone());
        }
    }
    Ok(PlanarProfileRef::sketch_regions(sketch.id.clone(), regions)
        .ok()
        .map(|profile| OwnRings::Area {
            profile,
            assumed: inferred_form && reached,
        }))
}
