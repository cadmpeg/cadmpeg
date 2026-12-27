// SPDX-License-Identifier: Apache-2.0
//! Counted operands whose profile the stored transition certifies.

use super::super::{resolve_certified, resolve_stale};
use super::{atomic_operand_of_loops, StoredMember};
use crate::design::extrude_travel::{ExtrudeTravel, TravelSides, TravelStart};
use crate::design::geometry::ProfileGeometryWork;
use crate::design::profile_select::cap_regions::compact::tests::prism_over;
use crate::design::profile_select::stored_loop_cap::tests::divided_rectangle;
use crate::design::profile_select::stored_loop_cap::tests::stale::{
    added, cut, history_of, Versioned,
};
use crate::design::profile_select::ScopedExtrudeProfileResolution;
use crate::design::sketches::{SketchEntity, SketchGeometry};
use crate::design::test_support::empty_sketch;
use crate::test_support::extrusion::distance;
use crate::test_support::stream_sketch_curve;
use cadmpeg_f3d_native::records::feature::extrude::DesignExtrudeOperation;
use cadmpeg_ir::design::ids::SketchId;
use cadmpeg_ir::math::Point2;

const ABSENT: u32 = 90;

/// Whether the stale reader and the certified reader select a profile for the
/// regions of the curves `stored`, in the Sketch of a divided rectangle and a
/// second line on its right side.
fn selects(
    stored: &[&[u32]],
    states: (Versioned, Versioned),
    operation: DesignExtrudeOperation,
) -> [bool; 2] {
    let sketch = empty_sketch(SketchId::mint("synthetic:test:sketch#counted").unwrap());
    let mut shapes: Vec<SketchGeometry> = divided_rectangle()
        .into_iter()
        .map(|entity| entity.geometry)
        .collect();
    shapes.push(SketchGeometry::line(Point2::new(2.0, 1.0), Point2::new(2.0, 0.0)).unwrap());
    let (entities, curves): (Vec<_>, Vec<_>) = shapes
        .into_iter()
        .zip(1u32..)
        .map(|(shape, primary)| {
            let id =
                cadmpeg_f3d_native::ids::neutral_sketch_curve_id(&sketch.id, primary.into(), 0);
            (
                SketchEntity::new(id, sketch.id.clone(), shape),
                stream_sketch_curve(primary, primary.into(), 0),
            )
        })
        .unzip();
    let members: Vec<Vec<StoredMember>> = stored
        .iter()
        .map(|region| region.iter().map(|primary| (*primary, 0, [1, 1])).collect())
        .collect();
    let own: Vec<(&[StoredMember], bool)> = members
        .iter()
        .map(|members| (members.as_slice(), false))
        .collect();
    let operand = atomic_operand_of_loops(&own, &[]);
    let history = history_of(states);
    let travel = ExtrudeTravel {
        operation,
        reversed: Some(false),
        start: TravelStart::ProfilePlane,
        sides: TravelSides::One(distance(2.0)),
    };
    crate::test_support::with_decode_context(|ctx| {
        let work = ProfileGeometryWork::new();
        let resolution = ScopedExtrudeProfileResolution {
            entities: &entities,
            spatial_entities: &[],
            histories: std::slice::from_ref(&history),
            linear_tolerance: 1.0e-6,
            angular_tolerance: 1.0e-6,
            profile_work: &work,
            ctx,
        };
        [
            resolve_stale(
                "stream",
                &operand,
                &sketch,
                &curves,
                resolution,
                (2, 1),
                &travel,
            )
            .unwrap()
            .is_some(),
            resolve_certified(
                "stream",
                &operand,
                &sketch,
                &curves,
                resolution,
                (2, 1),
                &travel,
            )
            .unwrap()
            .is_some(),
        ]
    })
}

const STALE: [bool; 2] = [true, false];
const CERTIFIED: [bool; 2] = [false, true];
const NATIVE: [bool; 2] = [false, false];

#[test]
fn a_stale_counted_operand_reads_a_cut_and_an_added_body() {
    let halves: [&[u32]; 2] = [&[1, 5, 3, 4], &[1, 2, ABSENT, 5]];
    let new_body = DesignExtrudeOperation::NewBody;
    let join = DesignExtrudeOperation::Join;
    assert_eq!(selects(&halves, cut(), DesignExtrudeOperation::Cut), STALE);
    assert_eq!(selects(&halves, added(prism_over(2.0)), join), STALE);
    assert_eq!(selects(&halves, added(prism_over(2.0)), new_body), STALE);
    assert_eq!(selects(&halves, added(prism_over(1.0)), join), NATIVE);
}

#[test]
fn a_stored_region_without_a_surviving_curve_selects_nothing() {
    let lost: [&[u32]; 2] = [&[1, 5, 3, 4], &[ABSENT]];
    assert_eq!(selects(&lost, cut(), DesignExtrudeOperation::Cut), NATIVE);
}

#[test]
fn a_counted_operand_with_a_curve_on_a_certified_boundary_selects_the_regions() {
    let join = DesignExtrudeOperation::Join;
    let rectangle: [&[u32]; 1] = [&[1, 2, 3, 4]];
    assert_eq!(selects(&rectangle, added(prism_over(2.0)), join), CERTIFIED);
    let coincident: [&[u32]; 1] = [&[1, 7, 3, 4]];
    assert_eq!(
        selects(&coincident, added(prism_over(2.0)), join),
        CERTIFIED
    );
}
