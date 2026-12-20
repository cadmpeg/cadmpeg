// SPDX-License-Identifier: Apache-2.0
//! Selections of the operands of projected features.

use crate::history_records::{AsmHistoricalFaceSample, HistoricalFaceSurface};
use cadmpeg_ir::design::selection::{
    Anchor, MemberOrder, Members, PickTarget, Picked, Picks, Selection, Witness,
};
use cadmpeg_ir::geometry::InlineSurface;

pub(super) type Projected<T> = Result<T, &'static str>;

pub(super) fn picked(target: PickTarget) -> Picked {
    Picked {
        target,
        context: None,
        native: None,
        domain: None,
        witness: None,
        resolved: None,
        resolution: None,
    }
}

pub(super) fn selection<O: MemberOrder>(picks: Vec<Picked>) -> Projected<Selection<O>> {
    Ok(Selection {
        at: Anchor::Input,
        picks: Picks::Named(Members::new(picks)?),
        native: None,
    })
}

pub(super) fn unread<O: MemberOrder>() -> Selection<O> {
    Selection {
        at: Anchor::Input,
        picks: Picks::Unread,
        native: None,
    }
}

/// The geometry that an input state holds for a face.
pub(super) fn face_witness(sample: &AsmHistoricalFaceSample) -> Witness {
    let surface = match &sample.surface {
        HistoricalFaceSurface::Plane(value) => InlineSurface::Plane(*value),
        HistoricalFaceSurface::Cylinder(value) => InlineSurface::Cylinder(*value),
        HistoricalFaceSurface::Cone(value) => InlineSurface::Cone(*value),
        HistoricalFaceSurface::Sphere(value) => InlineSurface::Sphere(*value),
        HistoricalFaceSurface::Torus(value) => InlineSurface::Torus(*value),
        HistoricalFaceSurface::Nurbs(value) => InlineSurface::Nurbs(value.0.as_ref().clone()),
    };
    Witness {
        surface: Some(surface),
        ..Witness::default()
    }
}

/// A sketch outside the timeline is selected from the current scope.
pub(super) fn profile_anchor(
    mut selection: cadmpeg_ir::design::selection::OrderedSelection,
    unordered: &std::collections::BTreeSet<cadmpeg_ir::design::ids::SketchId>,
    entities: &std::collections::BTreeSet<cadmpeg_ir::design::ids::SketchEntityId>,
) -> cadmpeg_ir::design::selection::OrderedSelection {
    if let Picks::Named(picks) = &selection.picks {
        if picks.as_slice().iter().any(|pick| match &pick.target {
            PickTarget::Sketch(id)
            | PickTarget::SketchRegion { sketch: id, .. }
            | PickTarget::Native {
                within: Some(cadmpeg_ir::design::selection::NativeOwner::Sketch(id)),
            } => unordered.contains(id),
            PickTarget::SketchEntity(id) => entities.contains(id),
            _ => false,
        }) {
            selection.at = Anchor::Current;
        }
    }
    selection
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profiles_of_unordered_sketches_use_current_scope() {
        let sketch = cadmpeg_ir::design::ids::SketchId::mint("f3d:model:sketch#1").unwrap();
        let selection = selection(vec![picked(PickTarget::Sketch(sketch.clone()))]).unwrap();
        assert_eq!(
            profile_anchor(
                selection.clone(),
                &std::collections::BTreeSet::new(),
                &std::collections::BTreeSet::new()
            )
            .at,
            Anchor::Input
        );
        assert_eq!(
            profile_anchor(
                selection,
                &std::collections::BTreeSet::from([sketch]),
                &std::collections::BTreeSet::new()
            )
            .at,
            Anchor::Current
        );
    }
    #[test]
    fn unordered_profile_entities_and_native_parts_keep_their_targets() {
        let sketch = cadmpeg_ir::design::ids::SketchId::mint("f3d:model:sketch#1").unwrap();
        let entity =
            cadmpeg_ir::design::ids::SketchEntityId::mint("f3d:model:sketch-entity#1").unwrap();
        for target in [
            PickTarget::SketchEntity(entity.clone()),
            PickTarget::Native {
                within: Some(cadmpeg_ir::design::selection::NativeOwner::Sketch(
                    sketch.clone(),
                )),
            },
        ] {
            let selection = selection(vec![picked(target)]).unwrap();
            let anchored = profile_anchor(
                selection.clone(),
                &std::collections::BTreeSet::from([sketch.clone()]),
                &std::collections::BTreeSet::from([entity.clone()]),
            );
            assert_eq!(anchored.at, Anchor::Current);
            assert_eq!(anchored.picks, selection.picks);
        }
    }
}
