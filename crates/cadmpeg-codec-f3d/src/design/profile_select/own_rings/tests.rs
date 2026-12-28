// SPDX-License-Identifier: Apache-2.0

use super::sole_region;
use crate::design::geometry::ProfileGeometryWork;
use crate::design::profile_select::tests::resolution_rules::circle_entity;
use crate::design::profiles::{SketchProfileBoundaryUse, SketchProfileRegion};
use crate::design::test_support::empty_sketch;
use cadmpeg_ir::design::ids::SketchId;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::scalar::DirectedParameterRange;
use std::f64::consts::{PI, TAU};

/// The range of the one use that the pieces of a circle become.
fn whole(pieces: &[([f64; 2], bool)]) -> Option<[f64; 2]> {
    let sketch = empty_sketch(SketchId::mint("synthetic:test:sketch#whole").unwrap());
    let circle = circle_entity(&sketch.id, "circle", Point2::new(0.0, 0.0), 2.0);
    let ring: Vec<_> = pieces
        .iter()
        .map(|(range, reversed)| SketchProfileBoundaryUse {
            entity: circle.id().clone(),
            parameter_range: DirectedParameterRange::new(*range).unwrap(),
            reversed: *reversed,
        })
        .collect();
    let region = SketchProfileRegion::trimmed(ring, Vec::new()).unwrap();
    let entities = [circle];
    let SketchProfileRegion::Trimmed { outer_boundary, .. } = sole_region(
        &[region],
        &sketch,
        &entities,
        1.0e-7,
        &ProfileGeometryWork::new(),
    )?
    else {
        panic!("a trimmed region");
    };
    let [use_] = outer_boundary.as_slice() else {
        panic!("one use");
    };
    Some(use_.parameter_range.endpoints())
}

#[test]
fn pieces_of_a_circle_join_only_when_they_follow_each_other_around_it() {
    assert_eq!(
        whole(&[([0.0, PI], false), ([PI, TAU], false)]),
        Some([0.0, TAU])
    );
    assert_eq!(
        whole(&[([PI, TAU], false), ([0.0, PI], false)]),
        Some([0.0, TAU])
    );
    assert_eq!(whole(&[([0.0, 1.0], false), ([5.0, TAU], false)]), None);
    assert_eq!(whole(&[([0.0, PI], false), ([PI, TAU], true)]), None);
    assert_eq!(whole(&[([0.0, 4.0], false), ([PI, TAU], false)]), None);
}

#[test]
fn region_of_one_face_notes_piece_partition_when_rings_join_split_edges() {
    use crate::design::geometry::profile_notes::ProfileNotes;
    use crate::design::profile_select::ScopedExtrudeProfileResolution;
    use crate::design::sketches::{SketchEntity, SketchEntityUse, SketchGeometry};
    use cadmpeg_ir::design::ids::SketchEntityId;
    let sketch = empty_sketch(SketchId::mint("synthetic:test:sketch#partition").unwrap());
    let line = |name: &str, a: (f64, f64), b: (f64, f64)| {
        SketchEntity::new(
            SketchEntityId::mint(format!("synthetic:test:edge#{name}")).unwrap(),
            sketch.id.clone(),
            SketchGeometry::line(Point2::new(a.0, a.1), Point2::new(b.0, b.1)).unwrap(),
        )
    };
    let entities = vec![
        line("bottom", (0.0, 0.0), (4.0, 0.0)),
        line("right", (4.0, 0.0), (4.0, 4.0)),
        line("top", (4.0, 4.0), (0.0, 4.0)),
        line("left", (0.0, 4.0), (0.0, 0.0)),
        line("tri-a", (2.0, 0.0), (3.0, 2.0)),
        line("tri-b", (3.0, 2.0), (1.0, 2.0)),
        line("tri-c", (1.0, 2.0), (2.0, 0.0)),
    ];
    let use_ = |index: usize, reversed: bool| {
        (
            SketchEntityUse {
                entity: entities[index].id().clone(),
                reversed,
            },
            [1, 1],
        )
    };
    let outer = vec![
        use_(0, false),
        use_(1, false),
        use_(2, false),
        use_(3, false),
    ];
    let hole = vec![use_(4, true), use_(6, true), use_(5, true)];
    let rings = [outer, hole];
    crate::test_support::with_decode_context(|ctx| {
        let work = ProfileGeometryWork::new();
        let resolution = ScopedExtrudeProfileResolution {
            entities: &entities,
            spatial_entities: &[],
            histories: &[],
            linear_tolerance: 1.0e-7,
            angular_tolerance: 1.0e-9,
            profile_work: &work,
            ctx,
        };
        let region =
            super::region_of_one_face(&rings, &sketch, resolution, super::Coincident::Refused)
                .unwrap();
        assert!(region.is_some(), "expected the holed region to resolve");
        assert!(
            work.assumed().holds(ProfileNotes::PIECE_PARTITION),
            "region_of_one_face must charge PIECE_PARTITION when edges are joined"
        );
    });
}
