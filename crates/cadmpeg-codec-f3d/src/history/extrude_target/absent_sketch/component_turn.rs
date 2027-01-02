// SPDX-License-Identifier: Apache-2.0
//! Take the stored profile normal of a selection into the component of its
//! Extrude, where the component stands once and an occurrence turns it, and drop
//! the selections whose component has no such place. The selections of lost
//! faces keep their normal. The normal has the frame of the root component, and
//! the B-rep states have the frame of the component. An Extrude that stores the
//! place of its component at the pick is compared with that place.

use std::collections::BTreeSet;

use cadmpeg_core::CodecError;
use cadmpeg_ir::math::Vector3;

use super::super::opposed_normal::turned;
use super::{SketchlessProfile, EPS_NORMAL};
use crate::container::ContainerScan;
use crate::design::decode::components::{decode_local_components, StreamComponents};
use crate::design::decode::scopes::component_context::scope_components;
use crate::design::extrusions::Extrusion;
use cadmpeg_f3d_native::ids::native_stream;
use cadmpeg_f3d_native::records::entity_header::SegmentType;
use cadmpeg_f3d_native::records::feature::assembly_features::DesignComponentOccurrence;
use cadmpeg_f3d_native::records::feature::extrude::profile_places::DesignProfilePlaces;
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
use cadmpeg_f3d_native::records::recipes::DesignComponentNamingSpace;
use cadmpeg_f3d_native::records::sketch_placement::SketchPlacementMatrix;

pub(crate) struct Sources<'a> {
    pub(crate) extrusions: &'a [Extrusion<'a>],
    pub(crate) scopes: &'a [DesignParameterScope],
    pub(crate) types: &'a [SegmentType],
    pub(crate) naming_spaces: &'a [DesignComponentNamingSpace],
    pub(crate) occurrences: &'a [DesignComponentOccurrence],
}

pub(crate) fn drop_turned(
    scan: &ContainerScan<'_>,
    selections: &mut Vec<SketchlessProfile>,
    sources: &Sources<'_>,
) -> Result<(), CodecError> {
    let is_placed = |selection: &SketchlessProfile| {
        sources.extrusions.iter().any(|extrusion| {
            extrusion.scope.id == selection.scope_id && extrusion.profile_places.is_some()
        })
    };
    let may_turn = |selection: &SketchlessProfile| {
        !is_placed(selection)
            && sources.occurrences.iter().any(|occurrence| {
                native_stream(&occurrence.id) == native_stream(&selection.scope_id)
                    && turns(occurrence, selection.normal)
            })
    };
    if !selections.iter().any(may_turn) {
        return Ok(());
    }
    let owners = scope_components(scan, sources.scopes, sources.types)?;
    let streams = decode_local_components(scan, sources.naming_spaces)?;
    selections.retain_mut(|selection| {
        if !may_turn(selection) {
            return true;
        }
        let normal = native_stream(&selection.scope_id).and_then(|stream| {
            let component = owners.get(&selection.scope_id).copied().flatten()?;
            let components = streams.get(stream)?;
            let occurrences = sources
                .occurrences
                .iter()
                .filter(|held| native_stream(&held.id) == Some(stream))
                .collect::<Vec<_>>();
            let component = u64::from(component);
            if keeps(selection.normal, component, components, &occurrences) {
                return Some(selection.normal);
            }
            selection.is_turned = true;
            in_component(selection.normal, component, components, &occurrences)
        });
        if selection.cached_faces.is_some() {
            selection.is_turned |= normal.is_none();
            return true;
        }
        match normal {
            Some(normal) => {
                selection.normal = normal;
                true
            }
            None => false,
        }
    });
    Ok(())
}

fn turns(occurrence: &DesignComponentOccurrence, normal: Vector3) -> bool {
    occurrence
        .transform()
        .is_some_and(|placement| moves_axis(placement.value, normal))
}

/// Whether the component of an Extrude was turned at the pick, so that `normal`
/// has another direction in it.
pub(super) fn is_turned(places: &DesignProfilePlaces, normal: Vector3) -> bool {
    moves_axis(places.own.placement, normal)
}

fn moves_axis(placement: SketchPlacementMatrix, axis: Vector3) -> bool {
    axis.dot(axis) - turned(placement, axis).dot(axis) > EPS_NORMAL
}

/// The direction `normal` of the root component in the frame of `component`,
/// where `component` and each one that holds it stand once.
fn in_component(
    normal: Vector3,
    component: u64,
    components: &StreamComponents,
    occurrences: &[&DesignComponentOccurrence],
) -> Option<Vector3> {
    let mut seen = BTreeSet::new();
    let mut placements = Vec::new();
    let mut component = component;
    while components.root_component? != component {
        if !seen.insert(component) {
            return None;
        }
        let mut placed = occurrences
            .iter()
            .filter(|held| held.component_record_index == component);
        let (Some(occurrence), None) = (placed.next(), placed.next()) else {
            return None;
        };
        placements.extend(occurrence.transform().map(|placement| placement.value));
        let (holder, _) = components
            .roots
            .iter()
            .find(|(_, definition)| definition.root_entity == occurrence.owner_entity)?;
        component = *holder;
    }
    Some(placements.into_iter().rev().fold(normal, turned_back))
}

/// The direction that `placement` turns into `axis`.
fn turned_back(axis: Vector3, placement: SketchPlacementMatrix) -> Vector3 {
    let rows = placement.rows();
    let [x, y, z] = [0, 1, 2]
        .map(|column| Vector3::new(rows[0][column], rows[1][column], rows[2][column]).dot(axis));
    Vector3::new(x, y, z)
}

/// Whether each occurrence of `component`, and each one that holds it, leaves
/// `normal` as it is.
fn keeps(
    normal: Vector3,
    component: u64,
    components: &StreamComponents,
    occurrences: &[&DesignComponentOccurrence],
) -> bool {
    let mut seen = BTreeSet::new();
    let mut open = vec![component];
    while let Some(component) = open.pop() {
        if !seen.insert(component) || components.root_component == Some(component) {
            continue;
        }
        let mut placed = false;
        for occurrence in occurrences
            .iter()
            .filter(|held| held.component_record_index == component)
        {
            placed = true;
            let holder = components
                .roots
                .iter()
                .find(|(_, definition)| definition.root_entity == occurrence.owner_entity);
            let Some((holder, _)) = holder.filter(|_| !turns(occurrence, normal)) else {
                return false;
            };
            open.push(*holder);
        }
        if !placed {
            return false;
        }
    }
    true
}

#[cfg(test)]
mod tests;
