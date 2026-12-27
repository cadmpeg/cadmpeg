// SPDX-License-Identifier: Apache-2.0

use super::super::resolve_surviving;
use super::*;

fn selection(own: &[StoredMember], atomics: &[&[StoredMember]]) -> DesignSketchProfileOperand {
    let atomics = atomics.iter().map(|ring| (*ring, None)).collect::<Vec<_>>();
    atomic_operand_of_loops(&[(own, false)], &atomics)
}

/// A disc of radius 1 (curve 2) under a slot whose sides (curves 3 and 4)
/// touch the disc, and a top line (curve 1) that extends beyond both sides.
/// Curve 9 is a later line on the top line.
fn slot_over_disc() -> Vec<SketchEntity> {
    let id = rounded_id();
    let mut entities = vec![
        line(&id, 1, (-2., 3.), (2., 3.)),
        SketchEntity::new(
            cadmpeg_f3d_native::ids::neutral_sketch_curve_id(&id, 2, 0),
            id.clone(),
            SketchGeometry::circle(
                Point2::new(0., 0.),
                cadmpeg_ir::scalar::Length::new(1.).unwrap(),
            )
            .unwrap(),
        ),
        line(&id, 3, (-1., 3.), (-1., 0.)),
        line(&id, 4, (1., 3.), (1., 0.)),
        line(&id, 9, (-3., 3.), (3., 3.)),
    ];
    for (entity, primary) in entities.iter_mut().zip([1, 2, 3, 4, 9]) {
        entity.native_ref = Some(format!("stream:curve-{primary}"));
    }
    entities
}

fn slot_curves() -> Vec<SketchCurveIdentity> {
    [1, 2, 3, 4, 9]
        .map(|primary| curve_identity(primary, None))
        .to_vec()
}

const WHOLE: [StoredMember; 5] = [
    (1, 1, [2, 3]),
    (3, 0, [1, 1]),
    (5, 1, [1, 1]),
    (4, 1, [1, 1]),
    (2, 0, [2, 2]),
];
const DISC: [StoredMember; 1] = [(2, 0, [1, 1])];
const SLOT: [StoredMember; 5] = [
    (1, 1, [2, 3]),
    (3, 0, [1, 1]),
    (4, 1, [1, 1]),
    (2, 1, [1, 2]),
    (5, 1, [1, 1]),
];

fn surviving(
    profile: &DesignSketchProfileOperand,
    entities: &[SketchEntity],
    curves: &[SketchCurveIdentity],
) -> Option<PlanarProfileRef> {
    let sketch = sketch_of(rounded_id());
    with_resolution(entities, |_, resolution| {
        assert!(resolve("stream", profile, &sketch, curves, entities, resolution, true)?.is_none());
        resolve_surviving("stream", profile, &sketch, curves, entities, resolution)
    })
}

#[test]
fn the_surviving_curves_of_a_selection_bound_its_atomic_regions() {
    let entities = slot_over_disc();
    let profile = selection(&WHOLE, &[&DISC, &SLOT]);
    let Some(PlanarProfileRef::SketchRegions { regions, .. }) =
        surviving(&profile, &entities, &slot_curves())
    else {
        panic!("the disc and the slot");
    };
    let named = regions
        .as_slice()
        .iter()
        .map(|region| {
            let SketchProfileRegion::Trimmed {
                outer_boundary,
                hole_boundaries,
            } = region
            else {
                panic!("a trimmed region");
            };
            assert!(hole_boundaries.is_empty());
            outer_boundary
                .iter()
                .map(|use_| use_.entity.clone())
                .collect::<std::collections::HashSet<_>>()
        })
        .collect::<Vec<_>>();
    let ids = |indices: &[usize]| {
        indices
            .iter()
            .map(|index| entities[*index].id().clone())
            .collect::<std::collections::HashSet<_>>()
    };
    assert_eq!(named.len(), 2);
    assert!(named.contains(&ids(&[1])));
    assert!(named.contains(&ids(&[0, 1, 2, 3])));
}

#[test]
fn surviving_curves_that_leave_the_boundary_open_select_no_region() {
    let mut entities = slot_over_disc();
    entities.remove(3);
    let mut curves = slot_curves();
    curves.remove(3);
    let profile = selection(&WHOLE, &[&DISC, &SLOT]);
    assert!(surviving(&profile, &entities, &curves).is_none());
}

#[test]
fn surviving_curves_that_run_against_one_another_select_no_region() {
    let entities = slot_over_disc();
    let mut whole = WHOLE;
    whole[0].1 = 0;
    let mut slot = SLOT;
    slot[0].1 = 0;
    let profile = selection(&whole, &[&DISC, &slot]);
    assert!(surviving(&profile, &entities, &slot_curves()).is_none());
}

#[test]
fn a_loop_without_a_surviving_curve_selects_no_region() {
    let entities = slot_over_disc();
    let profile = selection(&WHOLE, &[&[(5, 0, [1, 1])], &SLOT]);
    assert!(surviving(&profile, &entities, &slot_curves()).is_none());
}

#[test]
fn a_selection_whose_curves_all_survive_is_left_alone() {
    let entities = slot_over_disc();
    let sketch = sketch_of(rounded_id());
    let curves = slot_curves();
    let profile = selection(&DISC, &[]);
    with_resolution(&entities, |_, resolution| {
        assert!(
            resolve("stream", &profile, &sketch, &curves, &entities, resolution, true)?.is_some()
        );
        Ok(())
    });
    let selected = with_resolution(&entities, |_, resolution| {
        resolve_surviving("stream", &profile, &sketch, &curves, &entities, resolution)
    });
    assert!(selected.is_none());
}

#[test]
fn a_surviving_disc_or_slot_selects_its_region() {
    let entities = slot_over_disc();
    for (ring, expected) in [
        (&[(2, 0, [1, 1]), (5, 0, [1, 1])][..], &[1][..]),
        (&SLOT[..], &[0, 1, 2, 3][..]),
    ] {
        let profile = selection(ring, &[]);
        let Some(PlanarProfileRef::SketchRegions { regions, .. }) =
            surviving(&profile, &entities, &slot_curves())
        else {
            panic!("one closed region");
        };
        let [SketchProfileRegion::Trimmed {
            outer_boundary,
            hole_boundaries,
        }] = regions.as_slice()
        else {
            panic!("one trimmed region");
        };
        assert!(hole_boundaries.is_empty());
        assert_eq!(
            outer_boundary
                .iter()
                .map(|use_| use_.entity.clone())
                .collect::<HashSet<_>>(),
            expected
                .iter()
                .map(|index| entities[*index].id().clone())
                .collect(),
        );
    }
}

#[test]
fn a_held_curve_without_decoded_geometry_is_not_a_removed_curve() {
    let entities = slot_over_disc();
    let mut curves = slot_curves();
    curves.push(curve_identity(5, None));
    let profile = selection(&WHOLE, &[&DISC, &SLOT]);
    assert!(surviving(&profile, &entities, &curves).is_none());
}
