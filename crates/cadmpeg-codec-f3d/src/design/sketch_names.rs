// SPDX-License-Identifier: Apache-2.0

use crate::design::features::Feature;
use crate::design::sketches::{Sketch, SpatialSketch};
use crate::loss::F3dLossCode;
use crate::record_ids::{neutral_sketch_id, neutral_spatial_sketch_id};
use cadmpeg_f3d_native::ids::native_stream;
use cadmpeg_f3d_native::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use cadmpeg_f3d_native::records::sketch_placement::DesignSketchPlacement;
use cadmpeg_ir::report::loss::LossNote;

use std::collections::HashMap;

pub(crate) fn exact_scope_placement<'a>(
    scope: &DesignParameterScope,
    placements: &'a [DesignSketchPlacement],
) -> Option<&'a DesignSketchPlacement> {
    let stream = native_stream(&scope.id)?;
    let mut matching = placements.iter().filter(|placement| {
        native_stream(&placement.id) == Some(stream)
            && placement.scope_record_index == Some(scope.record_index)
    });
    let placement = matching.next()?;
    matching.next().is_none().then_some(placement)
}

pub(crate) fn bind_sketch_names(
    features: &[Feature<'_>],
    placements: &[DesignSketchPlacement],
    sketches: &mut [Sketch],
    spatial_sketches: &mut [SpatialSketch],
) -> Vec<LossNote> {
    let mut composed = Vec::new();
    let mut owners = HashMap::new();
    for feature in features
        .iter()
        .filter(|feature| feature.scope.kind() == DesignFeatureKind::Sketch)
    {
        let Some(placement) = exact_scope_placement(feature.scope, placements) else {
            continue;
        };
        if placement.display_name.is_some() {
            continue;
        }
        let name = Some(feature.name.as_str()).filter(|name| {
            !name.is_empty()
                && feature
                    .scope
                    .label
                    .as_ref()
                    .is_none_or(|label| label.value != *name)
        });
        owners
            .entry(neutral_sketch_id(placement))
            .and_modify(|owner| *owner = None)
            .or_insert(Some((placement, name)));
    }
    for (placement, name) in owners.into_values().flatten() {
        let Some(name) = name else { continue };
        let planar = neutral_sketch_id(placement);
        let spatial = neutral_spatial_sketch_id(placement);
        for sketch in sketches.iter_mut().filter(|sketch| sketch.id == planar) {
            sketch.name = Some(name.to_owned());
            composed.push(sketch.id.as_str().to_owned());
        }
        for sketch in spatial_sketches
            .iter_mut()
            .filter(|sketch| sketch.id == spatial)
        {
            sketch.name = Some(name.to_owned());
            composed.push(sketch.id.as_str().to_owned());
        }
    }
    if composed.is_empty() {
        Vec::new()
    } else {
        composed.sort_unstable();
        vec![F3dLossCode::SketchNameComposedFromFeatureOrdinal.note_records(
            &composed.iter().map(String::as_str).collect(),
            "sketch name(s) use the projected Feature name composed from the stored scope kind spelling and feature ordinal; this assumes the default timeline name.",
        )]
    }
}

#[cfg(test)]
mod tests;
