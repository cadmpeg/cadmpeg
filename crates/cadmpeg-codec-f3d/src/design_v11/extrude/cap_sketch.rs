// SPDX-License-Identifier: Apache-2.0
//! State the profile that the stored step of an extrusion shows, or the regions
//! of its lost profile members, as a sketch that the extrusion owns.

use std::collections::BTreeMap;

use cadmpeg_f3d_native::ids::neutral_sketch_curve_id;
use cadmpeg_f3d_native::records::feature::extrude::cap_profile::{
    DesignExtrudeCapProfile, DesignExtrudeCapRegion,
};
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
use cadmpeg_ir::design::construction::{Construction, FrameValue};
use cadmpeg_ir::design::evaluation::EvaluationStatus;
use cadmpeg_ir::design::ids::{FeatureId, SketchId};
use cadmpeg_ir::design::ops::sketch::{
    EntityDefinition, Planar, Sketch, SketchEntity, SketchPlane, SketchSolve,
};
use cadmpeg_ir::design::selection::{
    BoundaryUse, OrderedSelection, PickTarget, Picked, Picks, SketchRegion,
};
use cadmpeg_ir::scalar::{FinitePoint3, FiniteVector3};

use crate::design_v11::{read, selections};

/// The picks of the regions of the owned sketch.
pub(super) fn profile(scope: &DesignParameterScope) -> Option<OrderedSelection> {
    let picks = targets(scope, scope.extrude_cap_profile()?)?.map(Picked::new);
    selections::selection(picks.collect()).ok()
}

/// `profile`, the regions of the other members, with a pick of each region of a
/// lost member behind them. Each pick names the record of its member.
pub(super) fn with_lost_members(
    scope: &DesignParameterScope,
    profile: &OrderedSelection,
) -> Option<OrderedSelection> {
    let lost = scope.extrude_lost_members()?;
    let Picks::Named(members) = &profile.picks else {
        return None;
    };
    let shown = targets(scope, &lost.shown)?
        .zip(&lost.record_indices)
        .map(|(target, record)| read::named(target, *record));
    let picks = members.as_slice().iter().cloned().chain(shown).collect();
    selections::selection(picks).ok()
}

/// The regions of `stored` in the owned sketch.
fn targets<'a>(
    scope: &DesignParameterScope,
    stored: &'a DesignExtrudeCapProfile,
) -> Option<impl Iterator<Item = PickTarget> + 'a> {
    frame(stored)?;
    let sketch = crate::record_ids::neutral_cap_sketch_id(scope);
    let mut curves = 1..;
    Some(
        stored
            .regions
            .iter()
            .map(move |region| PickTarget::SketchRegion {
                sketch: sketch.clone(),
                region: boundary(&sketch, region, &mut curves),
            }),
    )
}

/// What the owned sketch of `scope` holds.
fn stored(scope: &DesignParameterScope) -> Option<&DesignExtrudeCapProfile> {
    let lost = || Some(&scope.extrude_lost_members()?.shown);
    scope.extrude_cap_profile().or_else(lost)
}

/// The sketch that `owner` owns, with its curves in the order of the regions.
pub(in crate::design_v11) fn owned(
    scope: &DesignParameterScope,
    owner: &FeatureId,
) -> Option<(Sketch, Vec<SketchEntity<Planar>>)> {
    let stored = stored(scope)?;
    let id = crate::record_ids::neutral_cap_sketch_id(scope);
    let sketch = Sketch::new(
        id.clone(),
        owner.clone(),
        SketchPlane::Placed(Box::new(Construction {
            inputs: Vec::new(),
            resolved: Some(frame(stored)?),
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

fn frame(stored: &DesignExtrudeCapProfile) -> Option<FrameValue> {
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
