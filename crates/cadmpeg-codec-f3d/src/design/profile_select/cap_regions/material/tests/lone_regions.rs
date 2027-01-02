// SPDX-License-Identifier: Apache-2.0
//! The changed regions of a Cut or a Join without the stored rings.

use super::{
    block, body, cells, names, sketch, unread, AsmHistoricalTopology, Block, SketchProfileRegion,
    TOLERANCE, UNREAD,
};
use crate::design::extrude_travel::{ExtrudeTravel, TravelEnd, TravelSides};
use crate::design::geometry::ProfileGeometryWork;
use crate::design::profile_select::cap_regions::material::lone_regions::{
    area_within, changed_regions_alone,
};
use crate::design::profile_select::ScopedExtrudeProfileResolution;
use crate::design::profiles::PlanarProfileRef;
use crate::test_support::extrusion::{distance, travel};
use crate::test_support::history::{delta_state, history};
use cadmpeg_f3d_native::records::feature::extrude::DesignExtrudeOperation;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::numeric::planar::segment::PlanarSegment;
use std::collections::BTreeSet;

#[derive(Debug, PartialEq)]
struct Alone {
    regions: Vec<BTreeSet<String>>,
    idle: usize,
    left: usize,
    left_curves: BTreeSet<String>,
}

fn alone_between(
    [before, after]: [AsmHistoricalTopology; 2],
    travel: &ExtrudeTravel,
) -> Option<Alone> {
    let id = "synthetic:test:history#lone-regions";
    let states = [(2, after), (1, before)]
        .into_iter()
        .map(|(state, topology)| {
            let record = delta_state(format!("synthetic:test:state#{state}"), id, state);
            (record, Some(topology), Vec::new())
        })
        .collect();
    let history = history(id.into(), 0, None, false, states);
    let entities = cells();
    let shown = crate::test_support::with_decode_context(|ctx| {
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
        changed_regions_alone(&sketch(), resolution, (2, 1), travel)
    })
    .unwrap()?;
    let PlanarProfileRef::SketchRegions { regions, .. } = shown.profile else {
        panic!("sketch regions");
    };
    let regions = regions.as_slice().iter().map(|region| {
        let SketchProfileRegion::Trimmed { outer_boundary, .. } = region else {
            panic!("trimmed region");
        };
        names(outer_boundary.as_slice())
    });
    let left_curves = shown.left_curves.iter().map(|curve| {
        let id = curve.as_str();
        id[id.rfind('#').unwrap() + 1..].to_owned()
    });
    Some(Alone {
        regions: regions.collect(),
        idle: shown.idle,
        left: shown.left_points.len(),
        left_curves: left_curves.collect(),
    })
}

fn through(operation: DesignExtrudeOperation) -> ExtrudeTravel {
    travel(operation, TravelSides::One(TravelEnd::ThroughAll))
}

fn alone(states: [&[Block]; 2], operation: DesignExtrudeOperation) -> Option<Alone> {
    alone_between(states.map(body), &through(operation))
}

/// The middle cell, beside one cell where nothing changes and one that the step
/// leaves.
fn middle() -> Alone {
    Alone {
        regions: vec![["bottom", "first", "second", "top"]
            .map(str::to_owned)
            .into()],
        idle: 1,
        left: 1,
        left_curves: BTreeSet::from(["right".to_owned()]),
    }
}

/// The first cell lies over air. The Cut leaves the last cell, and the middle
/// one below the Sketch.
#[test]
fn a_pocket_shows_its_region_beside_air_without_names() {
    let before = [block(10, [1.0, 3.0], -1.0, 2.0)];
    let after = [
        block(11, [1.0, 2.0], -1.0, 0.0),
        block(12, [2.0, 3.0], -1.0, 2.0),
    ];
    assert_eq!(
        alone([&before, &after], DesignExtrudeOperation::Cut),
        Some(middle())
    );
    for operation in [
        DesignExtrudeOperation::NewBody,
        DesignExtrudeOperation::Intersect,
    ] {
        assert_eq!(alone([&before, &after], operation), None);
    }
}

#[test]
fn a_join_shows_its_region_beside_a_full_one_without_names() {
    let full = block(10, [0.0, 1.0], 0.0, 2.0);
    let added = block(11, [1.0, 2.0], 0.0, 2.0);
    assert_eq!(
        alone([&[full], &[full, added]], DesignExtrudeOperation::Join),
        Some(middle())
    );
}

/// The last cell has a wall that is not read. No face then shows that the first
/// cell lies over air.
#[test]
fn a_region_under_an_unread_face_without_a_change_stays_out() {
    let last = block(13, [2.0, 3.0], -1.0, 2.0);
    let full = [block(12, [1.0, 2.0], -1.0, 2.0), last];
    let pocket = [block(11, [1.0, 2.0], -1.0, 0.0), last];
    let states = [unread(&full, UNREAD), unread(&pocket, UNREAD)];
    let cut = through(DesignExtrudeOperation::Cut);
    assert_eq!(alone_between(states, &cut), Some(middle()));
}

/// A Cut through the body, a pocket in a part of the region, and a pocket in
/// each of two regions down to another height.
#[test]
fn planes_that_do_not_cover_the_changed_regions_prove_nothing() {
    let last = block(13, [2.0, 3.0], -1.0, 2.0);
    let cases: [[&[Block]; 2]; 3] = [
        [&[block(10, [1.0, 3.0], -1.0, 2.0)], &[last]],
        [
            &[block(10, [1.4, 3.0], -1.0, 2.0)],
            &[block(11, [1.4, 2.0], -1.0, 0.0), last],
        ],
        [
            &[block(10, [0.0, 3.0], -1.0, 2.0)],
            &[
                block(11, [0.0, 1.0], -1.0, 0.0),
                block(12, [1.0, 2.0], -1.0, 0.5),
                last,
            ],
        ],
    ];
    for (index, states) in cases.into_iter().enumerate() {
        let shown = alone(states, DesignExtrudeOperation::Cut);
        assert_eq!(shown, None, "case {index}");
    }
}

/// The pocket is deeper than the distance of the Cut, or runs on beside the
/// Sketch.
#[test]
fn a_change_off_the_swept_regions_refuses_them() {
    let before = [block(10, [1.0, 3.0], -1.0, 2.0)];
    let after = [
        block(11, [1.0, 2.0], -1.0, 0.0),
        block(12, [2.0, 3.0], -1.0, 2.0),
    ];
    let cut = |length| {
        let sides = TravelSides::One(distance(length));
        alone_between(
            [body(&before), body(&after)],
            &travel(DesignExtrudeOperation::Cut, sides),
        )
    };
    assert_eq!(cut(2.0), Some(middle()));
    assert_eq!(cut(1.5), None);

    let wide = |slot, x, top| Block {
        y: [0.0, 1.5],
        ..block(slot, x, -1.0, top)
    };
    let states: [&[Block]; 2] = [
        &[wide(10, [1.0, 3.0], 2.0)],
        &[wide(11, [1.0, 2.0], 0.0), wide(12, [2.0, 3.0], 2.0)],
    ];
    assert_eq!(alone(states, DesignExtrudeOperation::Cut), None);
}

#[test]
fn the_area_of_a_face_leaves_out_its_holes() {
    let square = |low: f64, high: f64| {
        let corners = [(low, low), (high, low), (high, high), (low, high)];
        (0..4).map(move |side: usize| {
            let [start, end] =
                [corners[side], corners[(side + 1) % 4]].map(|(u, v)| Point2::new(u, v));
            PlanarSegment::Line { start, end }
        })
    };
    let pieces = square(0.0, 5.0).chain(square(1.0, 3.0)).collect::<Vec<_>>();
    let (area, length) = area_within(&pieces, TOLERANCE).unwrap();
    assert!((area - 21.0).abs() < TOLERANCE, "{area}");
    assert!((length - 28.0).abs() < TOLERANCE, "{length}");
    assert!(area_within(&pieces[..7], TOLERANCE).is_none());
    assert!(area_within(&[], TOLERANCE).is_none());
}
