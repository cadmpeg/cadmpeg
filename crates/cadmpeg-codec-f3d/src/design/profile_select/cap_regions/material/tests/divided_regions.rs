// SPDX-License-Identifier: Apache-2.0
//! Parts of a stated profile that the step leaves.

use super::{
    block, body, cells, names, picked_regions, sketch, Block, SketchEntity, SketchProfileRegion,
    TOLERANCE,
};
use crate::design::extrude_travel::{TravelEnd, TravelSides};
use crate::design::geometry::ProfileGeometryWork;
use crate::design::profile_select::cap_regions::material::divided::without_left_regions;
use crate::design::profile_select::ScopedExtrudeProfileResolution;
use crate::test_support::extrusion::travel;
use crate::test_support::history::{delta_state, history};
use cadmpeg_f3d_native::records::feature::extrude::DesignExtrudeOperation;

/// The region of the cells that a new body over `x` shows.
fn region_over(entities: &[SketchEntity], x: [f64; 2]) -> SketchProfileRegion {
    let new_body = travel(
        DesignExtrudeOperation::NewBody,
        TravelSides::One(TravelEnd::ThroughAll),
    );
    let states = [body(&[]), body(&[block(10, x, 0.0, 2.0)])].map(|state| (state, Vec::new()));
    let regions = picked_regions(entities, states, &new_body).expect("a new body shows its region");
    let [region] = regions.as_slice() else {
        panic!("one region: {regions:?}");
    };
    region.clone()
}

/// The regions over the cells that start at `cells_at`.
fn stated(cells_at: &[f64]) -> Vec<SketchProfileRegion> {
    cells_at
        .iter()
        .map(|low| region_over(&cells(), [*low, low + 1.0]))
        .collect()
}

fn kept(
    stated: &[SketchProfileRegion],
    [before, after]: [&[Block]; 2],
    operation: DesignExtrudeOperation,
) -> Option<Vec<SketchProfileRegion>> {
    let through = travel(operation, TravelSides::One(TravelEnd::ThroughAll));
    let id = "synthetic:test:history#divided-profile";
    let states = [(2, after), (1, before)]
        .into_iter()
        .map(|(state, blocks)| {
            let record = delta_state(format!("synthetic:test:state#{state}"), id, state);
            (record, Some(body(blocks)), Vec::new())
        })
        .collect();
    let history = history(id.into(), 0, None, false, states);
    let entities = cells();
    crate::test_support::with_decode_context(|ctx| {
        let work = ProfileGeometryWork::new();
        let resolution = ScopedExtrudeProfileResolution {
            entities: &entities,
            spatial_entities: &[],
            histories: std::slice::from_ref(&history),
            linear_tolerance: TOLERANCE,
            angular_tolerance: TOLERANCE,
            profile_work: &work,
            ctx,
        };
        without_left_regions(&sketch(), stated, resolution, (2, 1), &through)
    })
    .unwrap()
}

#[test]
fn a_new_body_leaves_a_stated_region_over_air() {
    let after = [block(11, [1.0, 2.0], 0.0, 2.0)];
    assert_eq!(
        kept(
            &stated(&[0.0, 1.0]),
            [&[], &after],
            DesignExtrudeOperation::NewBody
        ),
        Some(stated(&[1.0]))
    );
}

#[test]
fn a_cut_leaves_a_stated_region_whose_material_stays() {
    let before = [block(10, [0.0, 3.0], -1.0, 2.0)];
    let after = [
        block(11, [0.0, 1.0], -1.0, 2.0),
        block(12, [2.0, 3.0], -1.0, 2.0),
    ];
    assert_eq!(
        kept(
            &stated(&[1.0, 2.0]),
            [&before, &after],
            DesignExtrudeOperation::Cut
        ),
        Some(stated(&[1.0]))
    );
}

#[test]
fn a_region_that_is_full_before_a_join_stays_in_the_profile() {
    let right = block(10, [2.0, 3.0], 0.0, 2.0);
    let after = [right, block(11, [1.0, 2.0], 0.0, 2.0)];
    let join = |cells_at: &[f64]| {
        kept(
            &stated(cells_at),
            [&[right], &after],
            DesignExtrudeOperation::Join,
        )
    };
    assert_eq!(join(&[1.0, 2.0]), None);
    assert_eq!(join(&[0.0, 1.0, 2.0]), Some(stated(&[1.0, 2.0])));
}

#[test]
fn a_change_off_the_stated_regions_leaves_them_as_they_are() {
    let after = [
        block(11, [1.0, 2.0], 0.0, 2.0),
        block(12, [2.0, 3.0], 0.0, 2.0),
    ];
    assert_eq!(
        kept(
            &stated(&[0.0, 1.0]),
            [&[], &after],
            DesignExtrudeOperation::NewBody
        ),
        None
    );
}

#[test]
fn a_change_over_a_part_of_a_stated_region_leaves_it_whole() {
    let undivided = cells()
        .into_iter()
        .filter(|entity| !entity.id().as_str().ends_with("#first"))
        .collect::<Vec<_>>();
    let wide = region_over(&undivided, [0.0, 2.0]);
    let SketchProfileRegion::Trimmed { outer_boundary, .. } = &wide else {
        panic!("trimmed region");
    };
    assert!(!names(outer_boundary).contains("first"));
    let after = [block(11, [1.0, 2.0], 0.0, 2.0)];
    let mut regions = vec![wide];
    regions.extend(stated(&[2.0]));
    assert_eq!(
        kept(&regions, [&[], &after], DesignExtrudeOperation::NewBody),
        None
    );
}
