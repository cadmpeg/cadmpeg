// SPDX-License-Identifier: Apache-2.0
//! Selections of the operands of projected features.

use cadmpeg_f3d_native::history_records::AsmHistoricalFaceSample;
use cadmpeg_ir::design::selection::{
    Anchor, MemberOrder, PickTarget, Picked, Picks, Selection, Witness,
};
use cadmpeg_ir::topology::Sense;

pub(super) type Projected<T> = Result<T, &'static str>;

pub(super) fn selection<O: MemberOrder>(picks: Vec<Picked>) -> Projected<Selection<O>> {
    Selection::named(Anchor::Input, picks)
}

pub(super) fn unread<O: MemberOrder>() -> Selection<O> {
    Selection::new(Anchor::Input, Picks::Unread)
}

pub(super) fn face_witness(sample: &AsmHistoricalFaceSample) -> Witness {
    let sense = if sample.reversed {
        Sense::Reversed
    } else {
        Sense::Forward
    };
    let stated = Witness::of_surface(&sample.surface.to_solved(), sense);
    Witness {
        surface: stated.surface,
        direction: stated.direction,
        ..Witness::default()
    }
}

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
    fn the_witness_of_a_reversed_plane_face_points_against_the_axis() {
        use cadmpeg_ir::math::{Point3, Vector3};
        let plane = cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
            Point3::new(0.0, 0.0, 1.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap();
        let witness = face_witness(&AsmHistoricalFaceSample {
            face: 1,
            surface: cadmpeg_f3d_native::history_records::HistoricalFaceSurface::Plane(plane),
            reversed: true,
        });
        assert_eq!(
            witness.direction.map(|direction| *direction.as_raw()),
            Some(Vector3::new(0.0, 0.0, -1.0))
        );
    }

    #[test]
    fn profiles_of_unordered_sketches_use_current_scope() {
        let sketch = cadmpeg_ir::design::ids::SketchId::mint("f3d:model:sketch#1").unwrap();
        let selection = selection(vec![Picked::new(PickTarget::Sketch(sketch.clone()))]).unwrap();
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
            let selection = selection(vec![Picked::new(target)]).unwrap();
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
