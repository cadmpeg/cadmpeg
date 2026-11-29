// SPDX-License-Identifier: Apache-2.0

use super::*;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::scalar::Length;
use cadmpeg_ir::sketches::{
    Sketch, SketchEntity, SketchEntityId, SketchEntityUse, SketchGeometry,
    SketchGeometryDefinition, SketchId,
};

const TOLERANCE: f64 = 1.0e-6;

/// One circle loop per `(centre u, radius)` on the line `v = 0`, in order.
fn circles(loops: &[(f64, f64)]) -> (Sketch, Vec<SketchEntity>) {
    let sketch_id = SketchId::mint("synthetic:test:id#sketch").unwrap();
    let mut entities = Vec::new();
    let mut profiles = Vec::new();
    for (ordinal, (u, radius)) in loops.iter().enumerate() {
        let id = SketchEntityId::mint(format!("synthetic:test:id#circle-{ordinal}")).unwrap();
        profiles.push(vec![SketchEntityUse {
            entity: id.clone(),
            reversed: false,
        }]);
        entities.push(SketchEntity::new(
            id,
            sketch_id.clone(),
            SketchGeometry::try_from(SketchGeometryDefinition::Circle {
                center: Point2::new(*u, 0.0),
                radius: Length::new(*radius).unwrap(),
            })
            .unwrap(),
        ));
    }
    let sketch = Sketch {
        id: sketch_id,
        name: None,
        configuration: None,
        visible: None,
        placement: cadmpeg_ir::sketches::SketchPlacement::try_resolved(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap(),
        profiles: cadmpeg_ir::sketches::SketchProfiles::try_from(profiles).unwrap(),
        native_ref: None,
    };
    (sketch, entities)
}

fn loops(outer: u32, holes: &[u32]) -> SketchProfileRegion {
    SketchProfileRegion::loops(outer, holes.to_vec()).unwrap()
}

fn divide(
    sketch: &Sketch,
    entities: &[SketchEntity],
    regions: &[SketchProfileRegion],
) -> Option<Vec<SketchProfileRegion>> {
    crate::test_support::with_decode_context(|ctx| {
        atomic_loop_regions(
            sketch,
            entities,
            regions,
            TOLERANCE,
            &ProfileGeometryWork::new(),
            ctx,
        )
    })
    .unwrap()
}

#[test]
fn region_whose_hole_skips_a_nested_loop_divides_at_that_loop() {
    // Loop 0 holds loop 2, loop 2 holds loop 1.
    let (sketch, entities) = circles(&[(0.0, 9.0), (0.0, 1.0), (0.0, 4.0)]);
    assert_eq!(
        divide(&sketch, &entities, &[loops(0, &[1])]),
        Some(vec![loops(0, &[2]), loops(2, &[1])])
    );
}

#[test]
fn region_that_lists_no_hole_for_an_inner_loop_covers_that_loop() {
    // Loop 0 holds loop 1, and loop 2 lies apart.
    let (sketch, entities) = circles(&[(0.0, 4.0), (0.0, 1.0), (20.0, 1.0)]);
    assert_eq!(
        divide(&sketch, &entities, &[loops(0, &[]), loops(2, &[])]),
        Some(vec![loops(0, &[1]), loops(1, &[]), loops(2, &[])])
    );
}

#[test]
fn atomic_regions_stay_as_stored() {
    let (sketch, entities) = circles(&[(0.0, 9.0), (0.0, 1.0), (0.0, 4.0)]);
    assert_eq!(
        divide(
            &sketch,
            &entities,
            &[loops(0, &[2]), loops(2, &[1]), loops(1, &[])]
        ),
        None
    );
}

#[test]
fn hole_outside_its_exterior_leaves_the_regions_undivided() {
    let (sketch, entities) = circles(&[(0.0, 4.0), (20.0, 1.0), (0.0, 1.0)]);
    assert_eq!(divide(&sketch, &entities, &[loops(0, &[1])]), None);
}

#[test]
fn loop_that_crosses_the_exterior_leaves_the_regions_undivided() {
    // Loop 2 crosses loop 0, and loop 0 holds loop 1.
    let (sketch, entities) = circles(&[(0.0, 4.0), (0.0, 1.0), (4.0, 2.0)]);
    assert_eq!(divide(&sketch, &entities, &[loops(0, &[])]), None);
}
