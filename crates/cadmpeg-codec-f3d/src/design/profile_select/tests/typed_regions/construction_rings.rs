// SPDX-License-Identifier: Apache-2.0
//! Stored rings that name a curve which is construction geometry now.

use super::placed_profile::{place, places};
use super::ring_before_cap::{line, SketchPoint};
use super::*;
use crate::design::extrude_travel::{TravelEnd, TravelSides};
use crate::design::profile_select::cap_regions::material::tests::{body, Block};
use crate::design::profiles::{PlanarProfileRef, ProfileRef};
use crate::loss::F3dLossCode;
use crate::test_support::extrusion::distance;
use crate::test_support::history::linked_state;
use cadmpeg_core::json;
use cadmpeg_f3d_native::records::feature::extrude::DesignExtrudeOperation;
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::geometry::pcurve::PcurveNurbs;
use std::collections::BTreeSet;

const BOTTOM: u64 = 103;
const RIGHT: u64 = 106;
const TOP: u64 = 109;
const LEFT: u64 = 112;
const SIDE: u64 = 115;
const LATER: u64 = 201;
const SPLINE: u64 = 204;
const CHORD: u64 = 207;
/// A side of the picked area that is construction geometry now.
const TURNED: u64 = 121;

const SEGMENTS: [(u64, SketchPoint, SketchPoint); 5] = [
    (BOTTOM, (0.0, 0.0), (20.0, 0.0)),
    (RIGHT, (20.0, 0.0), (20.0, 10.0)),
    (TOP, (20.0, 10.0), (0.0, 10.0)),
    (LEFT, (0.0, 10.0), (0.0, 0.0)),
    (SIDE, (14.0, 0.0), (14.0, 10.0)),
];

const RING: [(u64, [u32; 2]); 4] = [
    (BOTTOM, [1, 2]),
    (TURNED, [1, 1]),
    (TOP, [2, 2]),
    (LEFT, [1, 1]),
];

struct Case {
    /// Where the construction curve bounds the picked area along u.
    turned_at: f64,
    further: Vec<(u64, SketchGeometry)>,
    /// The parts of the body along u, before and after the step.
    before: Vec<[f64; 2]>,
    after: Vec<[f64; 2]>,
    /// A post that the step leaves, along u and v.
    post: Option<[[f64; 2]; 2]>,
    operation: DesignExtrudeOperation,
    is_placed: bool,
}

impl Default for Case {
    fn default() -> Self {
        Self {
            turned_at: 12.0,
            further: Vec::new(),
            before: vec![[0.0, 20.0]],
            after: vec![[14.0, 20.0]],
            post: None,
            operation: DesignExtrudeOperation::Cut,
            is_placed: true,
        }
    }
}

struct Bound {
    profile: ProfileRef,
    losses: Vec<cadmpeg_ir::report::loss::LossNote>,
}

impl Bound {
    fn holds(&self, code: F3dLossCode) -> bool {
        self.losses.iter().any(|loss| loss.code == code.kind())
    }

    /// The curves around each region of a profile that the rings show.
    fn outlines(&self) -> Vec<BTreeSet<String>> {
        let ProfileRef::Planar(PlanarProfileRef::SketchRegions { regions, .. }) = &self.profile
        else {
            panic!("regions: {:?} {:?}", self.profile, self.losses);
        };
        assert!(self.holds(F3dLossCode::FeatureProfileRegionIdentitiesStale));
        assert!(!self.holds(F3dLossCode::FeatureProfileRegionUnresolved));
        regions
            .as_slice()
            .iter()
            .map(|region| {
                region
                    .trimmed_uses()
                    .map(|use_| use_.entity.as_str().to_owned())
                    .collect()
            })
            .collect()
    }

    fn is_native(&self) -> bool {
        let native = matches!(
            self.profile,
            ProfileRef::Planar(PlanarProfileRef::SketchSelection { .. })
        );
        native && self.holds(F3dLossCode::FeatureProfileRegionUnresolved)
    }
}

fn curves(ids: &[u64]) -> BTreeSet<String> {
    let sketch = neutral_sketch_id(&placement());
    ids.iter()
        .map(|id| neutral_sketch_curve_id(&sketch, *id, 0).as_str().to_owned())
        .collect()
}

/// The body lies 30 and 2 millimetres beside the Sketch. The placement of the
/// component of the Sketch moves it onto the body.
fn bind(case: Case) -> Bound {
    let shapes = SEGMENTS
        .into_iter()
        .chain([(TURNED, (case.turned_at, 0.0), (case.turned_at, 10.0))])
        .map(|(id, start, end)| (id, line(start, end)))
        .chain(case.further)
        .collect::<Vec<_>>();
    let members = RING
        .iter()
        .map(|(id, [piece, pieces])| {
            json!({
                "kind": 3, "kind_offset": 0, "curve_primary_id": id, "curve_primary_id_offset": 4,
                "incidence_words": [0, 0, 0, 0, piece, pieces, 0, 0], "incidence_words_offset": 8,
            })
        })
        .collect::<Vec<_>>();
    let scope = typed_region_scope(&[json!({
        "region_ordinal": 0, "hole": false, "member_count_offset": 340, "members": members,
    })]);
    let state =
        |id: i64, previous: Option<i64>, parts: &[[f64; 2]], post: Option<[[f64; 2]; 2]>| {
            let parts = parts.iter().map(|along| [*along, [0.0, 10.0]]);
            let blocks = (10 * id..)
                .zip(parts.chain(post))
                .map(|(slot, [u, v])| Block {
                    slot,
                    x: u.map(|at| at + 30.0),
                    y: v.map(|at| at + 2.0),
                    bottom: -1.0,
                    tops: [2.0, 2.0],
                })
                .collect::<Vec<_>>();
            let mut state = linked_state(id, previous);
            state.1 = Some(body(&blocks));
            state
        };
    let states = vec![
        state(2, Some(1), &case.after, case.post),
        state(1, None, &case.before, None),
    ];
    let (profile, inferred, losses) = bind_changed_sketch(
        &ProfileGeometryWork::new(),
        (&shapes, &[TURNED]),
        &[BOTTOM, RIGHT, TOP, LEFT],
        states,
        &scope,
        1.0e-7,
        |extrusion| {
            extrusion.profile_places = case
                .is_placed
                .then(|| places(place(1.0, 0.0), place(4.0, 0.2)));
            extrusion.travel.operation = case.operation;
            extrusion.travel.sides = TravelSides::One(match case.operation {
                DesignExtrudeOperation::Cut => TravelEnd::ThroughAll,
                _ => distance(3.0),
            });
        },
    );
    assert_eq!(
        inferred,
        matches!(
            profile,
            ProfileRef::Planar(PlanarProfileRef::SketchRegions { .. })
        )
    );
    Bound { profile, losses }
}

#[test]
fn a_side_that_is_construction_geometry_now_bounds_no_region() {
    let bound = bind(Case::default());
    assert_eq!(bound.outlines(), [curves(&[BOTTOM, SIDE, TOP, LEFT])]);
}

#[test]
fn material_that_a_join_adds_shows_the_region_too() {
    let bound = bind(Case {
        before: vec![[14.0, 20.0]],
        after: vec![[0.0, 14.0], [14.0, 20.0]],
        operation: DesignExtrudeOperation::Join,
        ..Case::default()
    });
    assert_eq!(bound.outlines(), [curves(&[BOTTOM, SIDE, TOP, LEFT])]);
}

/// The step changes the area of the stored ring, more than the region, a block
/// beside it, or a body that the Sketch does not lie on, or it leaves a post in
/// the region.
#[test]
fn a_step_that_does_not_fit_the_region_keeps_the_pick() {
    let cases = [
        Case {
            after: vec![[12.0, 20.0]],
            ..Case::default()
        },
        Case {
            after: vec![[16.0, 20.0]],
            ..Case::default()
        },
        Case {
            after: vec![[0.0, 20.0]],
            ..Case::default()
        },
        Case {
            is_placed: false,
            ..Case::default()
        },
        Case {
            before: vec![[0.0, 20.0], [25.0, 28.0]],
            ..Case::default()
        },
        Case {
            post: Some([[3.0, 3.5], [2.0, 2.5]]),
            ..Case::default()
        },
    ];
    for (index, case) in cases.into_iter().enumerate() {
        let bound = bind(case);
        assert!(bound.is_native(), "case {index}: {:?}", bound.profile);
    }
}

/// The first region lies past the area for the most part. The second one leaves
/// a part of the area out, and the step fits it.
#[test]
fn a_region_that_does_not_keep_the_sides_of_the_area_keeps_the_pick() {
    let mostly_beside = bind(Case {
        turned_at: 2.0,
        ..Case::default()
    });
    assert!(mostly_beside.is_native(), "{:?}", mostly_beside.profile);
    let too_small = bind(Case {
        turned_at: 6.0,
        further: vec![(LATER, line((4.0, 0.0), (4.0, 10.0)))],
        after: vec![[4.0, 20.0]],
        ..Case::default()
    });
    assert!(too_small.is_native(), "{:?}", too_small.profile);
}

#[test]
fn the_rings_pick_a_region_without_work_for_the_step() {
    let bound = bind(Case {
        further: vec![(LATER, line((4.0, 0.0), (4.0, 10.0)))],
        before: vec![[4.0, 20.0]],
        ..Case::default()
    });
    let mut outlines = bound.outlines();
    outlines.sort();
    let mut expected = [
        curves(&[BOTTOM, LATER, TOP, LEFT]),
        curves(&[BOTTOM, SIDE, TOP, LATER]),
    ];
    expected.sort();
    assert_eq!(outlines, expected);
}

#[test]
fn a_region_with_a_spline_beside_the_rings_takes_no_part() {
    let spline = PcurveNurbs::from_lanes(
        2,
        vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        [(-20.0, 0.0), (-16.0, 8.0), (-12.0, 0.0)]
            .map(|(u, v)| Point2::new(u, v))
            .to_vec(),
        None,
        false,
    )
    .unwrap();
    let bound = bind(Case {
        further: vec![
            (SPLINE, SketchGeometry::Curve(PlanarCurve::Nurbs(spline))),
            (CHORD, line((-20.0, 0.0), (-12.0, 0.0))),
        ],
        ..Case::default()
    });
    assert_eq!(bound.outlines(), [curves(&[BOTTOM, SIDE, TOP, LEFT])]);
}
