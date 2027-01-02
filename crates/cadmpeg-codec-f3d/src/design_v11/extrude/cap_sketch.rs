// SPDX-License-Identifier: Apache-2.0
//! State the profile that the end faces of an extrusion show, as a sketch that
//! the extrusion owns.

use std::collections::BTreeMap;

use cadmpeg_f3d_native::ids::neutral_sketch_curve_id;
use cadmpeg_f3d_native::records::feature::extrude::cap_profile::DesignExtrudeCapRegion;
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
use cadmpeg_ir::design::construction::{Construction, FrameValue, PlaneValue};
use cadmpeg_ir::design::evaluation::EvaluationStatus;
use cadmpeg_ir::design::ids::{FeatureId, SketchId};
use cadmpeg_ir::design::ops::sketch::{
    EntityDefinition, Planar, Sketch, SketchEntity, SketchPlane, SketchSolve,
};
use cadmpeg_ir::design::selection::{
    BoundaryUse, OrderedSelection, PickTarget, Picked, SketchRegion,
};
use cadmpeg_ir::scalar::{FinitePoint3, FiniteVector3};

use crate::design_v11::selections;

/// The picks of the regions of the owned sketch.
pub(super) fn profile(scope: &DesignParameterScope) -> Option<OrderedSelection> {
    let stored = scope.extrude_cap_profile()?;
    frame(scope)?;
    let sketch = crate::record_ids::neutral_cap_sketch_id(scope);
    let mut curves = 1..;
    let picks = stored
        .regions
        .iter()
        .map(|region| {
            Picked::new(PickTarget::SketchRegion {
                sketch: sketch.clone(),
                region: boundary(&sketch, region, &mut curves),
            })
        })
        .collect();
    selections::selection(picks).ok()
}

/// The sketch that `owner` owns, with its curves in the order of the regions.
pub(in crate::design_v11) fn owned(
    scope: &DesignParameterScope,
    owner: &FeatureId,
) -> Option<(Sketch, Vec<SketchEntity<Planar>>)> {
    let stored = scope.extrude_cap_profile()?;
    let id = crate::record_ids::neutral_cap_sketch_id(scope);
    let sketch = Sketch::new(
        id.clone(),
        owner.clone(),
        SketchPlane::Placed(Box::new(Construction {
            inputs: Vec::new(),
            resolved: Some(frame(scope)?),
            after: Vec::new(),
            solution: None,
            mode: None,
            resolved_in: BTreeMap::new(),
        })),
        SketchSolve::new(EvaluationStatus::Current),
    );
    let entities = stored
        .regions
        .iter()
        .flat_map(DesignExtrudeCapRegion::loops)
        .flatten()
        .zip(1..)
        .map(|(curve, ordinal)| SketchEntity {
            construction: Some(false),
            ..SketchEntity::new(
                neutral_sketch_curve_id(&id, ordinal, 0),
                id.clone(),
                EntityDefinition::Free(curve.curve.clone()),
            )
        })
        .collect();
    Some((sketch, entities))
}

/// The profile plane of `scope`, where the states of its step show it.
pub(super) fn plane(scope: &DesignParameterScope) -> Option<PlaneValue> {
    let frame = frame(scope)?;
    Some(PlaneValue {
        origin: frame.origin,
        normal: frame.z_axis,
        x_axis: frame.x_axis,
    })
}

fn frame(scope: &DesignParameterScope) -> Option<FrameValue> {
    let stored = scope.extrude_cap_profile()?;
    FrameValue::from_normal_and_u_axis(
        FinitePoint3::new(stored.origin)?,
        FiniteVector3::new(stored.normal)?,
        FiniteVector3::new(stored.u_axis)?,
    )
}

fn boundary(
    sketch: &SketchId,
    region: &DesignExtrudeCapRegion,
    curves: &mut impl Iterator<Item = u64>,
) -> SketchRegion {
    let mut loops = region.loops().map(|ring| {
        ring.iter()
            .zip(curves.by_ref())
            .map(|(curve, ordinal)| BoundaryUse {
                reversed: Some(curve.reversed),
                ..BoundaryUse::whole(neutral_sketch_curve_id(sketch, ordinal, 0))
            })
            .collect::<Vec<_>>()
    });
    let outer = loops.next().unwrap_or_default();
    SketchRegion {
        outer,
        holes: loops.collect(),
        ..SketchRegion::new()
    }
}

#[cfg(test)]
mod tests;
