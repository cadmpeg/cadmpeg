// SPDX-License-Identifier: Apache-2.0

use super::{compare, Checked, Stored};
use crate::design::geometry::ProfileGeometryWork;
use crate::design::profile_select::ExtrudeProfileResolution;
use crate::design::profiles::{PlanarProfileRef, SketchProfileBoundaryUse, SketchProfileRegion};
use crate::design::sketches::{Sketch, SketchEntity, SketchEntityUse, SketchGeometry};
use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
use cadmpeg_ir::geometry::procedural_curves::DirectedParameterRange;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::scalar::Length;
use std::collections::HashMap;

const LINEAR_TOLERANCE: f64 = 1.0e-7;
const ANGULAR_TOLERANCE: f64 = 1.0e-9;

/// The circles of the Sketch: centre and radius. Each is also one loop of the
/// Sketch. The last one holds the first one.
const CIRCLES: [((f64, f64), f64); 4] = [
    ((0.0, 3.5), 1.0),
    ((20.0, 0.0), 2.0),
    ((30.0, 0.0), 2.0),
    ((0.0, 0.0), 5.0),
];

fn circle(index: usize) -> SketchEntityId {
    SketchEntityId::mint(format!("f3d:model:sketch-entity#{index}")).unwrap()
}

fn disc(index: usize) -> SketchProfileRegion {
    SketchProfileRegion::trimmed(
        vec![SketchProfileBoundaryUse {
            entity: circle(index),
            parameter_range: DirectedParameterRange::new([0.0, std::f64::consts::TAU]).unwrap(),
            reversed: false,
        }],
        Vec::new(),
    )
    .unwrap()
}

fn sketch_id() -> SketchId {
    SketchId::mint("f3d:model:sketch#circles").unwrap()
}

/// Whole loops of the Sketch.
fn loops(indices: &[u32]) -> PlanarProfileRef {
    PlanarProfileRef::sketch_profiles(sketch_id(), indices.to_vec()).unwrap()
}

fn stored(outline: &[usize], named: &[usize], closed: &[usize], complete: bool) -> Stored {
    Stored {
        outline: outline.iter().copied().map(circle).collect(),
        named: named.iter().copied().map(circle).collect(),
        closed: closed.iter().copied().map(disc).collect(),
        complete,
        absent: false,
    }
}

fn check(shown: &PlanarProfileRef, stored: Stored) -> Checked {
    let entities = CIRCLES
        .iter()
        .enumerate()
        .map(|(index, ((u, v), radius))| {
            SketchEntity::new(
                circle(index),
                sketch_id(),
                SketchGeometry::circle(Point2::new(*u, *v), Length::new(*radius).unwrap()).unwrap(),
            )
        })
        .collect::<Vec<_>>();
    let sketch = Sketch {
        id: sketch_id(),
        name: None,
        visible: None,
        frame: crate::design::test_support::sketch_frame(),
        origin: None,
        profiles: (0..CIRCLES.len())
            .map(|index| {
                vec![SketchEntityUse {
                    entity: circle(index),
                    reversed: false,
                }]
            })
            .collect(),
        native_ref: None,
    };
    let work = ProfileGeometryWork::new();
    let scope_histories = HashMap::new();
    crate::test_support::with_decode_context(|ctx| {
        let resolution = ExtrudeProfileResolution {
            entities: &entities,
            spatial_sketches: &[],
            spatial_entities: &[],
            histories: &[],
            scope_histories: &scope_histories,
            linear_tolerance: LINEAR_TOLERANCE,
            angular_tolerance: ANGULAR_TOLERANCE,
            profile_work: &work,
            ctx,
        }
        .scoped(&[]);
        compare(shown, stored, &sketch, resolution)
    })
    .unwrap()
}

fn region_count(profile: &PlanarProfileRef) -> usize {
    match profile {
        PlanarProfileRef::SketchRegions { regions, .. } => regions.as_slice().len(),
        PlanarProfileRef::SketchProfiles { profiles, .. } => profiles.as_slice().len(),
        _ => panic!("regions of the Sketch"),
    }
}

#[test]
fn regions_that_equal_the_closed_rings_agree() {
    let whole = stored(&[1, 2], &[1, 2], &[1, 2], true);
    assert!(matches!(check(&loops(&[1, 2]), whole), Checked::Agrees));
}

/// The transition shows one part of the profile, or one more.
#[test]
fn closed_rings_replace_other_regions() {
    for shown in [&[1][..], &[1, 2, 3]] {
        let whole = stored(&[1, 2], &[1, 2], &[1, 2], true);
        let Checked::Stored(profile) = check(&loops(shown), whole) else {
            panic!("the stored rings: {shown:?}");
        };
        assert_eq!(region_count(&profile), 2);
    }
}

#[test]
fn regions_that_no_open_ring_contradicts_are_assumed() {
    let Checked::Assumed(profile) = check(&loops(&[1]), stored(&[1], &[1, 2], &[], false)) else {
        panic!("an assumption");
    };
    assert_eq!(region_count(&profile), 1);
}

/// A part whose rings close belongs to the profile, also when the transition
/// does not show it.
#[test]
fn a_closed_part_that_the_transition_does_not_show_is_added() {
    let Checked::Assumed(profile) = check(&loops(&[1]), stored(&[1], &[1, 2], &[2], false)) else {
        panic!("an assumption");
    };
    assert_eq!(region_count(&profile), 2);
}

#[test]
fn a_region_inside_a_part_that_is_not_shown_is_refused() {
    let shown = PlanarProfileRef::sketch_regions(sketch_id(), vec![disc(0)]).unwrap();
    let parts = stored(&[0], &[0, 3], &[3], false);
    assert!(matches!(check(&shown, parts), Checked::Refused));
}

#[test]
fn regions_that_contradict_open_rings_are_refused() {
    // A stored curve around the profile is around no region.
    let lacking = stored(&[1, 2], &[1, 2], &[], false);
    assert!(matches!(check(&loops(&[1]), lacking), Checked::Refused));
    // A region has a curve around it that no ring names.
    let added = stored(&[1], &[1], &[], false);
    assert!(matches!(check(&loops(&[1, 2]), added), Checked::Refused));
    // The curve can stand for one that the Sketch lost.
    let replaced = Stored {
        absent: true,
        ..stored(&[1], &[1], &[], false)
    };
    assert!(matches!(
        check(&loops(&[1, 2]), replaced),
        Checked::Assumed(_)
    ));
}
