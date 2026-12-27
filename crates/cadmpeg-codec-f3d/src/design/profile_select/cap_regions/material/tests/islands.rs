// SPDX-License-Identifier: Apache-2.0
//! Regions that hold a separate part of the Sketch.

use super::super::around_islands;
use super::{body, lines, names, regions_between, sketch, Block, TOLERANCE};
use crate::design::extrude_travel::{TravelEnd, TravelSides};
use crate::design::geometry::{atomic_sketch_regions, AtomicSketchRegion, ProfileGeometryWork};
use crate::design::profile_select::cap_regions::sample_regions;
use crate::design::profiles::SketchProfileRegion;
use crate::design::sketches::{SketchEntity, SketchGeometry};
use crate::test_support::extrusion::travel;
use cadmpeg_f3d_native::records::feature::extrude::DesignExtrudeOperation;
use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::scalar::PositiveLength;
use cadmpeg_ir::units::{FinitePoint2, UnitVector2};
use std::collections::BTreeSet;
use std::sync::Arc;

/// The names of the curves around a region and around each of its holes.
type Shape = (BTreeSet<String>, Vec<BTreeSet<String>>);

/// A rectangle around a square that a line divides into two halves.
fn divided_island() -> Vec<SketchEntity> {
    lines(&[
        ("bottom", (0.0, 0.0), (7.0, 0.0)),
        ("right", (7.0, 0.0), (7.0, 4.0)),
        ("top", (7.0, 4.0), (0.0, 4.0)),
        ("left", (0.0, 4.0), (0.0, 0.0)),
        ("inner-bottom", (2.0, 1.0), (4.0, 1.0)),
        ("inner-right", (4.0, 1.0), (4.0, 3.0)),
        ("inner-top", (4.0, 3.0), (2.0, 3.0)),
        ("inner-left", (2.0, 3.0), (2.0, 1.0)),
        ("divider", (3.0, 1.0), (3.0, 3.0)),
    ])
}

fn block(slot: i64, x: [f64; 2], y: [f64; 2]) -> Block {
    Block {
        slot,
        x,
        y,
        bottom: -1.0,
        tops: [2.0, 2.0],
    }
}

fn around() -> Vec<Block> {
    vec![
        block(11, [0.0, 2.0], [0.0, 4.0]),
        block(12, [4.0, 7.0], [0.0, 4.0]),
        block(13, [2.0, 4.0], [0.0, 1.0]),
        block(14, [2.0, 4.0], [3.0, 4.0]),
    ]
}

fn halves() -> [Block; 2] {
    [
        block(15, [2.0, 3.0], [1.0, 3.0]),
        block(16, [3.0, 4.0], [1.0, 3.0]),
    ]
}

fn picked(
    entities: &[SketchEntity],
    before: &[Block],
    after: &[Block],
    operation: DesignExtrudeOperation,
) -> Option<BTreeSet<Shape>> {
    let through = travel(operation, TravelSides::One(TravelEnd::ThroughAll));
    let states = [before, after].map(|blocks| (body(blocks), Vec::new()));
    let regions = regions_between(entities, states, &through)?;
    let shapes = regions.iter().map(|region| {
        let SketchProfileRegion::Trimmed {
            outer_boundary,
            hole_boundaries,
        } = region
        else {
            panic!("trimmed region");
        };
        let holes = hole_boundaries.iter().map(|hole| names(hole.as_slice()));
        (names(outer_boundary.as_slice()), holes.collect())
    });
    Some(shapes.collect())
}

fn named<const N: usize>(names: [&str; N]) -> BTreeSet<String> {
    names.map(str::to_owned).into()
}

fn frame() -> Shape {
    (
        named(["bottom", "right", "top", "left"]),
        vec![named([
            "inner-bottom",
            "inner-right",
            "inner-top",
            "inner-left",
        ])],
    )
}

fn half(side: &str) -> Shape {
    (
        named(["inner-bottom", "divider", "inner-top", side]),
        Vec::new(),
    )
}

#[test]
fn a_divided_part_that_is_not_picked_is_one_hole_of_the_region_around_it() {
    let entities = divided_island();
    assert_eq!(
        picked(&entities, &[], &around(), DesignExtrudeOperation::NewBody),
        Some([frame()].into())
    );
    let full = [around(), halves().to_vec()].concat();
    assert_eq!(
        picked(&entities, &full, &halves(), DesignExtrudeOperation::Cut),
        Some([frame()].into())
    );
}

#[test]
fn a_picked_region_inside_a_hole_is_a_region_beside_the_one_around_it() {
    let entities = divided_island();
    let new_body = |after: &[Block]| picked(&entities, &[], after, DesignExtrudeOperation::NewBody);
    let without_right_half = [
        block(11, [0.0, 3.0], [0.0, 4.0]),
        block(12, [4.0, 7.0], [0.0, 4.0]),
        block(13, [3.0, 4.0], [0.0, 1.0]),
        block(14, [3.0, 4.0], [3.0, 4.0]),
    ];
    assert_eq!(
        new_body(&without_right_half),
        Some([frame(), half("inner-left")].into())
    );
    assert_eq!(
        new_body(&[block(11, [0.0, 7.0], [0.0, 4.0])]),
        Some([frame(), half("inner-left"), half("inner-right")].into())
    );
}

#[test]
fn a_region_inside_that_shows_nothing_leaves_the_profile_undecided() {
    let [_, right] = halves();
    let before = [around(), vec![right]].concat();
    assert_eq!(
        picked(
            &divided_island(),
            &before,
            &[right],
            DesignExtrudeOperation::Cut
        ),
        None
    );
}

#[test]
fn a_closed_curve_inside_that_the_arrangement_leaves_out_states_no_region() {
    let mut entities = divided_island();
    entities.push(SketchEntity::new(
        SketchEntityId::mint("synthetic:test:curve#ellipse").unwrap(),
        sketch().id,
        SketchGeometry::Curve(PlanarCurve::Ellipse {
            center: FinitePoint2::new(Point2::new(1.0, 2.0)).unwrap(),
            major: UnitVector2::new([1.0, 0.0]).unwrap(),
            radii: [0.5, 0.25].map(|radius| PositiveLength::new(radius).unwrap()),
            range: None,
        }),
    ));
    assert_eq!(
        picked(&entities, &[], &around(), DesignExtrudeOperation::NewBody),
        None
    );
}

#[test]
fn a_part_inside_that_is_not_read_in_full_states_no_region() {
    let entities = divided_island();
    let mut regions = crate::test_support::with_decode_context(|ctx| {
        atomic_sketch_regions(
            &sketch(),
            &entities,
            TOLERANCE,
            &ProfileGeometryWork::new(),
            ctx,
        )
    })
    .unwrap()
    .and_then(Arc::into_inner)
    .unwrap();
    let outer = regions
        .iter()
        .position(AtomicSketchRegion::encloses_island)
        .unwrap();
    let stated = |regions: &[AtomicSketchRegion], inside: usize| {
        let mut sampled = sample_regions(regions, TOLERANCE, &ProfileGeometryWork::new()).unwrap();
        assert_eq!(sampled[outer].nested.len(), 2);
        sampled[outer].nested.truncate(inside);
        let region = SketchProfileRegion::trimmed(regions[outer].boundary.clone(), Vec::new());
        around_islands(&sampled, &[outer], vec![region.unwrap()])
    };
    assert!(stated(&regions, 2).is_some());
    assert_eq!(stated(&regions, 1), None);
    regions[outer].islands = None;
    assert_eq!(stated(&regions, 2), None);
}
