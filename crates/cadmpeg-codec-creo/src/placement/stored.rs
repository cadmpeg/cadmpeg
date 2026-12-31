// SPDX-License-Identifier: Apache-2.0
//! Reconcile section-location records with stored plane frames.

use super::{
    complete_section_frame, vectors_close_placement, FeatureSectionTransform, PlacementSources,
    EPS_PLACEMENT_GEOMETRY,
};
use crate::feature::definitions::{
    FeatureDefinition, FeatureParameterFrame, FeatureParameterFrameKind,
    FeatureParameterFrameOwner, FeatureSection3d,
};
use crate::loss::CreoLossCode;
use crate::plane::PlaneEquation;
use crate::surface::PlaneLocalSystem;
use crate::vecmath::{add, cross, dot, local_system_lanes, scale, sub};
use cadmpeg_core::decode::exactly_one;
use cadmpeg_ir::report::loss::LossNote;

fn agrees(left: &FeatureSectionTransform, right: &FeatureSectionTransform) -> bool {
    vectors_close_placement(left.origin(), right.origin())
        && vectors_close_placement(left.u_axis(), right.u_axis())
        && vectors_close_placement(left.v_axis(), right.v_axis())
        && vectors_close_placement(left.normal(), right.normal())
}

fn datum_frame(
    definition: &FeatureDefinition,
    definitions: &[FeatureDefinition],
    sources: &PlacementSources<'_>,
    plane_id: u32,
) -> Result<Option<FeatureSectionTransform>, &'static str> {
    let mut owners = sources
        .datums
        .iter()
        .filter(|datum| datum.id == plane_id)
        .map(|datum| datum.feature_id)
        .chain(
            sources
                .geometry_tables
                .iter()
                .filter(|table| {
                    table
                        .kind
                        .datum_ids()
                        .is_some_and(|ids| ids.contains(&plane_id))
                })
                .map(|table| table.feature_id),
        );
    let Some(owner) = owners.next() else {
        return Ok(None);
    };
    if !owners.all(|other| other == owner) {
        return Err("datum plane has conflicting owners");
    }
    if !sources
        .datums
        .iter()
        .any(|datum| datum.id == plane_id && datum.feature_id == owner)
        && !sources.feature_rows.iter().any(|row| {
            row.feature_id == owner
                && row.root_schema_class == Some(crate::feature::schema::SchemaClass::DatumPlane)
        })
    {
        return Ok(None);
    }
    let Some(datum) = exactly_one(definitions.iter().filter(|candidate| {
        candidate.identity.owner_feature_id() == Some(owner) && candidate.section_3d.is_none()
    })) else {
        return Ok(None);
    };
    let frames = datum
        .parameter_frames
        .iter()
        .filter(|frame| frame.kind == FeatureParameterFrameKind::LocalSystem)
        .collect::<Vec<_>>();
    if frames.is_empty() {
        return Ok(None);
    }
    let frame = exactly_one(frames.into_iter()).ok_or("datum frame owner is ambiguous")?;
    let values = frame
        .decoded_values
        .ok_or("datum frame lacks complete axes or origin")?;
    let [u, _, normal, origin] = local_system_lanes(values.get());
    let section = definition
        .section_3d
        .as_ref()
        .ok_or("section record is absent")?;
    let transform = FeatureSectionTransform::new(
        definition.identity.id(),
        definition.identity.owner_feature_id(),
        origin,
        u,
        cross(normal, u),
        section.offset,
    )
    .ok_or("datum frame is not orthonormal")?;
    if !vectors_close_placement(transform.normal(), normal) {
        return Err("datum normal contradicts its axes");
    }
    Ok(Some(transform))
}

/// The sine of the angle at which the cosine is within 1e-9 of one.
const PLANE_PARALLEL_SINE: f64 = 4.472_135_953_881_545_5e-5;

fn plane_agrees(transform: &FeatureSectionTransform, normal: [f64; 3], offset: f64) -> bool {
    let stored = PlaneEquation {
        origin: normal.map(|component| component * offset),
        normal,
    };
    let section = PlaneEquation {
        origin: transform.origin(),
        normal: transform.normal(),
    };
    stored
        .parallel_to(section, PLANE_PARALLEL_SINE)
        .is_some_and(|(_, distance)| {
            distance.abs() <= EPS_PLACEMENT_GEOMETRY * offset.abs().max(1.0)
        })
}

fn copy_transforms(definition: &FeatureDefinition) -> impl Iterator<Item = &FeatureParameterFrame> {
    definition
        .parameter_frames
        .iter()
        .filter(|frame| frame.owner == FeatureParameterFrameOwner::CopyTransform)
}

/// Whether the definition itself states the copy row, and not the feature
/// record in front of it.
fn states_copy(definition: &FeatureDefinition) -> bool {
    copy_transforms(definition).any(|copy| copy.offset >= definition.offset)
}

/// The feature placements that a section must agree with.
fn feature_placements(
    definition: &FeatureDefinition,
) -> impl Iterator<Item = &FeatureParameterFrame> {
    let own_copy = states_copy(definition);
    definition.parameter_frames.iter().filter(move |frame| {
        frame.owner == FeatureParameterFrameOwner::PlacementRecord
            && (frame.kind == FeatureParameterFrameKind::Transform
                || frame.offset < definition.offset
                || own_copy)
    })
}

pub(super) fn has_feature_placement(definition: &FeatureDefinition) -> bool {
    feature_placements(definition)
        .chain(copy_transforms(definition))
        .next()
        .is_some()
}

/// The frame of the section-location record, moved by the copy transform of
/// its feature.
///
/// The feature placement states the same two axes and the same origin. Its
/// origin can lie elsewhere on the section normal, where the feature starts
/// off the sketch plane.
pub(super) fn location(
    definition: &FeatureDefinition,
    section: &FeatureSection3d,
) -> Result<Option<FeatureSectionTransform>, &'static str> {
    let mut locations = definition.parameter_frames.iter().filter(|frame| {
        frame.kind == FeatureParameterFrameKind::LocalSystem
            && frame.owner == FeatureParameterFrameOwner::SectionLocation
    });
    let stated = match (locations.next(), locations.next()) {
        (None, _) => None,
        (Some(_), None) => Some(
            complete_section_frame(definition, section)
                .ok_or("section location lacks one complete right-handed frame")?,
        ),
        (Some(_), Some(_)) => return Err("section location has competing frame records"),
    };
    if !has_feature_placement(definition) {
        return Ok(stated);
    }
    let expected = if states_copy(definition) {
        FeatureParameterFrameKind::LocalSystem
    } else {
        FeatureParameterFrameKind::Transform
    };
    let placement = exactly_one(feature_placements(definition))
        .filter(|frame| {
            let enclosing = frame.offset < definition.offset;
            frame.kind == expected
                && enclosing == (expected == FeatureParameterFrameKind::Transform)
        })
        .ok_or("feature does not state exactly one readable placement record")?
        .decoded_values
        .ok_or("feature placement lacks complete axes or origin")?;
    let stated = stated.ok_or("feature placement has no section location to confirm it")?;
    let mut copies = copy_transforms(definition);
    let (placed, normal) = match (copies.next(), copies.next()) {
        (None, _) => {
            let normal = stated.normal();
            (stated, normal)
        }
        (Some(copy), None) => {
            let [x_axis, y_axis, z_axis, origin] = local_system_lanes(
                copy.decoded_values
                    .ok_or("copy transform is not one complete rotation or reflection")?
                    .get(),
            );
            let turned = |[x, y, z]: [f64; 3]| {
                add(add(scale(x_axis, x), scale(y_axis, y)), scale(z_axis, z))
            };
            let placed = FeatureSectionTransform::new(
                definition.identity.id(),
                definition.identity.owner_feature_id(),
                add(turned(stated.origin()), origin),
                turned(stated.u_axis()),
                turned(stated.v_axis()),
                section.offset,
            )
            .ok_or("copied section frame is not orthonormal")?;
            (placed, turned(stated.normal()))
        }
        (Some(_), Some(_)) => return Err("feature placement has competing copy transforms"),
    };
    let [u, v, stored_normal, origin] = local_system_lanes(placement.get());
    let along = dot(sub(origin, placed.origin()), normal);
    if !vectors_close_placement(u, placed.u_axis())
        || !vectors_close_placement(v, placed.v_axis())
        || !vectors_close_placement(stored_normal, normal)
        || !vectors_close_placement(origin, add(placed.origin(), scale(normal, along)))
    {
        return Err("feature placement and section location disagree");
    }
    Ok(Some(placed))
}

fn candidate(
    definition: &FeatureDefinition,
    definitions: &[FeatureDefinition],
    sources: &PlacementSources<'_>,
    hidden: &[PlaneLocalSystem],
) -> Result<Option<FeatureSectionTransform>, &'static str> {
    let Some(section) = definition.section_3d.as_ref() else {
        return Ok(None);
    };
    let mut stated = location(definition, section)?;
    if let Some(id) = section.sketch_plane_entity_id {
        let datum = datum_frame(definition, definitions, sources, id)?;
        if let Some(datum) = datum {
            if stated.as_ref().is_some_and(|frame| !agrees(frame, &datum)) {
                return Err("section location and datum frame disagree");
            }
            stated = Some(datum);
        }
        // The hidden plane of a copy is the plane of its source section.
        let source = copy_transforms(definition)
            .next()
            .and_then(|_| complete_section_frame(definition, section));
        if let Some(frame) = &stated {
            for datum in sources.datums.iter().filter(|datum| datum.id == id) {
                if !plane_agrees(frame, datum.plane().normal(), datum.plane().offset()) {
                    return Err("section location and datum plane disagree");
                }
            }
            for plane in sources
                .model_planes
                .iter()
                .filter(|plane| plane.surface_id == id)
            {
                let plane = plane.frame();
                if let Some((normal, origin)) = plane.normal().zip(plane.origin) {
                    if !plane_agrees(frame, normal, dot(normal, origin)) {
                        return Err("section location and model plane disagree");
                    }
                }
            }
            let frame = source.as_ref().unwrap_or(frame);
            for plane in hidden.iter().filter(|plane| plane.surface_id == id) {
                let plane = plane.frame();
                if let Some(((normal, u), origin)) =
                    plane.normal().zip(plane.u_axis()).zip(plane.origin)
                {
                    if !vectors_close_placement(frame.origin(), origin)
                        || !vectors_close_placement(frame.u_axis(), u)
                        || !vectors_close_placement(frame.normal(), normal)
                    {
                        return Err("section location and hidden plane frame disagree");
                    }
                }
            }
        }
    }
    Ok(stated)
}

pub(crate) fn reconcile(
    transforms: &mut Vec<FeatureSectionTransform>,
    definitions: &[FeatureDefinition],
    sources: &PlacementSources<'_>,
    hidden: &[PlaneLocalSystem],
    losses: &mut Vec<LossNote>,
) {
    let outcomes = definitions
        .iter()
        .map(|definition| candidate(definition, definitions, sources, hidden))
        .collect::<Vec<_>>();
    for (index, (definition, outcome)) in definitions.iter().zip(&outcomes).enumerate() {
        let Some(section) = definition.section_3d.as_ref() else {
            continue;
        };
        let owner = definition.identity.owner_feature_id();
        let contradicted = owner.is_some()
            && definitions
                .iter()
                .zip(&outcomes)
                .enumerate()
                .filter(|(other, (claim, _))| {
                    *other != index
                        && claim.identity.owner_feature_id() == owner
                        && claim.section_3d.is_some()
                })
                .any(|(_, (_, other))| match (outcome, other) {
                    (Ok(Some(frame)), Ok(Some(other))) => !agrees(frame, other),
                    _ => true,
                });
        let outcome = if contradicted {
            Err("multiple section records claim the same feature without one agreed frame")
        } else {
            outcome.clone()
        };
        match outcome {
            Ok(None) => {
                if !transforms.iter().any(|frame| {
                    frame.definition_id == definition.identity.id()
                        && frame.offset == section.offset
                }) {
                    losses.push(CreoLossCode::SectionFrameUnresolved.note(format!(
                        "section definition {} at {} names plane {:?}; stored origin and in-plane axes are unresolved",
                        definition.identity.id(), section.offset, section.sketch_plane_entity_id)));
                }
            }
            outcome => {
                transforms.retain(|frame| {
                    frame.definition_id != definition.identity.id()
                        || frame.offset != section.offset
                });
                match outcome {
                    Ok(Some(frame)) => transforms.push(frame),
                    Err(reason) => losses.push(CreoLossCode::SectionFrameUnresolved.note(format!(
                        "section definition {} at {} is unplaced: {reason}",
                        definition.identity.id(),
                        section.offset
                    ))),
                    Ok(None) => {}
                }
            }
        }
    }
    transforms.sort_by_key(|frame| frame.offset);
}

#[cfg(test)]
mod tests;
