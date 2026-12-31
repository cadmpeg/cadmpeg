// SPDX-License-Identifier: Apache-2.0
//! Read stored rings that name curves which are construction geometry now.
//!
//! An edit can turn a curve of a picked outline into construction geometry. The
//! curve bounds no region of the Sketch then, but the Sketch still holds its
//! shape. The rings close with this shape and show the area of the pick.

use super::super::cap_regions::material::ring_areas;
use super::super::own_rings::{self, Coincident};
use super::super::stored_rings::rings;
use super::super::{
    states_of_scope, transition_check, DesignParameterScope, ScopedExtrudeProfileResolution,
    SketchCurveSelectionResolution,
};
use super::{one_sided_curves, rings_are_whole, HeldCurves, StoredProfile};
use crate::design::extrude_travel::ExtrudeTravel;
use crate::design::profiles::{PlanarProfileRef, SketchProfileRegion};
use crate::design::sketch_curves::SketchCurveIndex;
use crate::design::sketches::{Sketch, SketchEntity};
use cadmpeg_core::CodecError;
use cadmpeg_f3d_native::records::feature::extrude::profile_places::DesignProfilePlaces;
use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::math::Point2;
use std::collections::HashSet;

/// The areas that stored rings enclose with the construction curves that they
/// name.
pub(in crate::design::profile_select) struct RingAreas<'a> {
    pub(in crate::design::profile_select) sketch: &'a Sketch,
    pub(in crate::design::profile_select) areas: Vec<SketchProfileRegion>,
    /// The curves of the Sketch, with the named ones as profile geometry.
    entities: Vec<SketchEntity>,
}

impl RingAreas<'_> {
    /// Whether `point` lies inside one of the areas. `None` when this cannot be
    /// told.
    pub(in crate::design::profile_select) fn hold(
        &self,
        point: Point2,
        resolution: ScopedExtrudeProfileResolution<'_>,
    ) -> Result<Option<bool>, CodecError> {
        let drawn = ScopedExtrudeProfileResolution {
            entities: &self.entities,
            ..resolution
        };
        for area in &self.areas {
            let inside = transition_check::is_inside(point, area, self.sketch, drawn)?;
            if inside != Some(false) {
                return Ok(inside);
            }
        }
        Ok(Some(false))
    }
}

/// The areas of the rings of `scope`. `None` when no ring of a first region
/// names a construction curve, or when a ring does not close.
fn enclosed_areas<'a>(
    scope: &'a DesignParameterScope,
    selection: &SketchCurveSelectionResolution<'a>,
    resolution: ScopedExtrudeProfileResolution<'_>,
    curves: &SketchCurveIndex<'_>,
) -> Result<Option<RingAreas<'a>>, CodecError> {
    if !rings_are_whole(scope, selection) {
        return Ok(None);
    }
    let Some(stored) = StoredProfile::of(scope, selection.groups, selection.paths.profile_curves)
    else {
        return Ok(None);
    };
    let Some(held) = HeldCurves::of(&stored, &selection.paths, curves) else {
        return Ok(None);
    };
    let mut sketches = selection.paths.sketches.iter();
    let Some(sketch) = sketches.find(|sketch| sketch.id == held.sketch.id) else {
        return Ok(None);
    };
    let loops = stored.regions.iter().flat_map(|region| &region.first);
    let turned = loops
        .flat_map(|stored| &stored.entries)
        .filter_map(|entry| held.entity(entry))
        .filter(|id| {
            let curve = resolution.profile_work.find_entity(resolution.entities, id);
            curve.is_some_and(|curve| curve.construction)
        })
        .collect::<HashSet<SketchEntityId>>();
    if turned.is_empty() {
        return Ok(None);
    }
    let entities = resolution
        .entities
        .iter()
        .filter(|entity| entity.sketch == sketch.id)
        .map(|entity| {
            let mut entity = entity.clone();
            entity.construction &= !turned.contains(entity.id());
            entity
        })
        .collect::<Vec<_>>();
    let drawn = ScopedExtrudeProfileResolution {
        entities: &entities,
        ..resolution
    };
    let mut areas = Vec::new();
    for region in &stored.regions {
        if !region.is_composed() || !one_sided_curves(region, &held).is_empty() {
            return Ok(None);
        }
        let Some(rings) = rings(&region.first, |entry| held.entity(entry)) else {
            return Ok(None);
        };
        let Some(area) = own_rings::region(&rings, sketch, drawn, Coincident::Assumed)? else {
            return Ok(None);
        };
        if !areas.contains(&area) {
            areas.push(area);
        }
    }
    Ok(Some(RingAreas {
        sketch,
        areas,
        entities,
    }))
}

/// The regions of today that the rings of `scope` pick, when they name
/// construction curves and the stored step changes material over these regions
/// alone. `places` holds the places of the components of the Extrude and of its
/// Sketch, where they are two.
pub(in crate::design::profile_select) fn profile(
    scope: &DesignParameterScope,
    places: Option<&DesignProfilePlaces>,
    travel: &ExtrudeTravel,
    selection: &SketchCurveSelectionResolution<'_>,
    resolution: ScopedExtrudeProfileResolution<'_>,
    curves: &SketchCurveIndex<'_>,
) -> Result<Option<PlanarProfileRef>, CodecError> {
    let Some(states) = states_of_scope(scope, resolution.histories) else {
        return Ok(None);
    };
    let Some(areas) = enclosed_areas(scope, selection, resolution, curves)? else {
        return Ok(None);
    };
    ring_areas::regions_within(&areas, places, resolution, states, travel)
}
