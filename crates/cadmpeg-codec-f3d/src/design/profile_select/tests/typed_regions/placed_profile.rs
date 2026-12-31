// SPDX-License-Identifier: Apache-2.0
//! New bodies whose Sketch lies in another component.

use super::ring_before_cap::{line, SketchPoint};
use super::*;
use crate::design::extrude_travel::TravelSides;
use crate::design::profiles::{PlanarProfileRef, ProfileRef};
use crate::loss::F3dLossCode;
use crate::test_support::extrusion::distance;
use crate::test_support::history::{linked_state, plane_faces, PlaneFace};
use cadmpeg_core::json;
use cadmpeg_f3d_native::records::feature::extrude::limit_face::DesignOccurrencePlace;
use cadmpeg_f3d_native::records::feature::extrude::profile_places::DesignProfilePlaces;
use cadmpeg_f3d_native::records::feature::extrude::DesignExtrudeOperation;
use cadmpeg_f3d_native::records::sketch_placement::SketchPlacementMatrix;
use cadmpeg_ir::design::regions::TrimmedBoundaryUse;

type Segment = (u64, SketchPoint, SketchPoint);

/// A rectangle of 4 by 3, of which one side is two lines and another one runs
/// past its corner.
const OUTLINE: [Segment; 5] = [
    (203, (-3.0, -2.0), (-1.0, -2.0)),
    (206, (-1.0, -2.0), (1.0, -2.0)),
    (209, (1.0, -2.0), (1.0, 2.0)),
    (212, (-3.0, 1.0), (1.0, 1.0)),
    (215, (-3.0, 1.0), (-3.0, -2.0)),
];
const HELD: [u64; 5] = [203, 206, 209, 212, 215];
/// A curve that the stored ring names and the Sketch does not hold.
const LOST: u64 = 218;

const SECTION: [SketchPoint; 4] = [(0.0, 0.0), (4.0, 0.0), (4.0, 3.0), (0.0, 3.0)];

pub(super) fn place(u: f64, v: f64) -> DesignOccurrencePlace {
    let mut rows = SketchPlacementMatrix::IDENTITY.rows();
    rows[0][3] = u;
    rows[1][3] = v;
    DesignOccurrencePlace {
        keys: Vec::new(),
        placement: rows.try_into().unwrap(),
    }
}

pub(super) fn places(
    own: DesignOccurrencePlace,
    source: DesignOccurrencePlace,
) -> DesignProfilePlaces {
    DesignProfilePlaces {
        group_record_index: 9,
        own,
        source,
    }
}

/// The relative placement moves the Sketch by 3 and 2 millimetres.
pub(super) fn moved() -> DesignProfilePlaces {
    places(place(1.0, 0.0), place(1.3, 0.2))
}

struct Case {
    segments: Vec<Segment>,
    named: Vec<u64>,
    before: Vec<PlaneFace>,
    after: Vec<PlaneFace>,
    /// The angle between the stored line and the chord of each edge after the step.
    turn: f64,
    places: Option<DesignProfilePlaces>,
    operation: DesignExtrudeOperation,
    length: f64,
}

impl Default for Case {
    fn default() -> Self {
        Self {
            segments: OUTLINE.to_vec(),
            named: HELD.to_vec(),
            before: Vec::new(),
            after: vec![
                (1, 0.0, vec![SECTION.to_vec()]),
                (2, 1.0, vec![SECTION.to_vec()]),
            ],
            turn: 0.0,
            places: Some(moved()),
            operation: DesignExtrudeOperation::NewBody,
            length: 1.0,
        }
    }
}

struct Bound {
    profile: ProfileRef,
    inferred: bool,
    losses: Vec<cadmpeg_ir::report::loss::LossNote>,
}

impl Bound {
    fn regions(&self) -> &[SketchProfileRegion] {
        let ProfileRef::Planar(PlanarProfileRef::SketchRegions { regions, .. }) = &self.profile
        else {
            panic!("regions: {:?} {:?}", self.profile, self.losses);
        };
        regions.as_slice()
    }

    fn is_native(&self) -> bool {
        let native = matches!(
            self.profile,
            ProfileRef::Planar(PlanarProfileRef::SketchSelection { .. })
        );
        native && self.holds(F3dLossCode::FeatureProfileRegionUnresolved)
    }

    fn holds(&self, code: F3dLossCode) -> bool {
        self.losses.iter().any(|loss| loss.code == code.kind())
    }
}

fn bind(case: Case) -> Bound {
    bind_with(&ProfileGeometryWork::new(), case)
}

fn bind_with(work: &ProfileGeometryWork, case: Case) -> Bound {
    let shapes = case
        .segments
        .iter()
        .map(|&(id, start, end)| (id, line(start, end)))
        .collect::<Vec<_>>();
    let members = case
        .named
        .iter()
        .chain([&LOST])
        .map(|id| {
            json!({
                "kind": 3, "kind_offset": 0, "curve_primary_id": id, "curve_primary_id_offset": 4,
                "incidence_words": [0, 0, 0, 0, 1, 1, 0, 0], "incidence_words_offset": 8,
            })
        })
        .collect::<Vec<_>>();
    let scope = typed_region_scope(&[json!({
        "region_ordinal": 0, "hole": false, "member_count_offset": 340, "members": members,
    })]);
    let mut state = linked_state(2, Some(1));
    let mut after = plane_faces(&case.after);
    for line in &mut after.curve_axes {
        let (u, v) = (line.direction.x, line.direction.y);
        line.direction = Vector3::new(u - case.turn * v, v + case.turn * u, 0.0);
    }
    state.1 = Some(after);
    let mut previous = linked_state(1, None);
    previous.1 = Some(plane_faces(&case.before));
    let (profile, inferred, losses) = bind_changed_region(
        work,
        &shapes,
        &HELD,
        vec![state, previous],
        &scope,
        1.0e-7,
        |extrusion| {
            extrusion.profile_places = case.places;
            extrusion.travel.operation = case.operation;
            extrusion.travel.sides = TravelSides::One(distance(case.length));
        },
    );
    Bound {
        profile,
        inferred,
        losses,
    }
}

fn names(uses: &[TrimmedBoundaryUse]) -> Vec<String> {
    let mut names = uses
        .iter()
        .map(|use_| use_.entity.as_str().to_owned())
        .collect::<Vec<_>>();
    names.sort();
    names
}

fn curve_names(ids: &[u64]) -> Vec<String> {
    let sketch = neutral_sketch_id(&placement());
    let mut names = ids
        .iter()
        .map(|id| neutral_sketch_curve_id(&sketch, *id, 0).as_str().to_owned())
        .collect::<Vec<_>>();
    names.sort();
    names
}

/// Twice the area that the uses enclose, positive when they run
/// counterclockwise.
fn doubled_area(uses: &[TrimmedBoundaryUse], segments: &[Segment]) -> f64 {
    let sketch = neutral_sketch_id(&placement());
    let starts = uses
        .iter()
        .map(|use_| {
            let (_, a, b) = segments
                .iter()
                .find(|(id, ..)| neutral_sketch_curve_id(&sketch, *id, 0) == use_.entity)
                .unwrap();
            let [low, high] = use_.parameter_range.endpoints();
            let at = if use_.reversed { high } else { low };
            (a.0 + at * (b.0 - a.0), a.1 + at * (b.1 - a.1))
        })
        .collect::<Vec<_>>();
    starts
        .iter()
        .zip(starts.iter().cycle().skip(1))
        .map(|(a, b)| a.0 * b.1 - b.0 * a.1)
        .sum()
}

#[test]
fn the_placements_of_a_pick_take_its_sketch_onto_the_new_body() {
    let bound = bind(Case::default());
    let [SketchProfileRegion::Trimmed {
        outer_boundary,
        hole_boundaries,
    }] = bound.regions()
    else {
        panic!("one trimmed region: {:?}", bound.profile);
    };
    assert_eq!(names(outer_boundary), curve_names(&HELD));
    assert!(hole_boundaries.is_empty());
    assert!((doubled_area(outer_boundary, &OUTLINE) - 24.0).abs() <= 1.0e-6);
    let long = &curve_names(&[209])[0];
    let use_ = outer_boundary
        .iter()
        .find(|use_| use_.entity.as_str() == long)
        .unwrap();
    let [low, high] = use_.parameter_range.endpoints();
    assert!(low.abs() <= 1.0e-6 && (high - 0.75).abs() <= 1.0e-6);
    assert!(bound.inferred);
    assert!(bound.holds(F3dLossCode::FeatureProfileAfterStateCapAssumed));
    assert!(!bound.holds(F3dLossCode::FeatureProfileRegionUnresolved));
}

#[test]
fn a_sketch_that_its_placements_do_not_take_onto_the_body_keeps_the_pick() {
    for places in [
        None,
        Some(places(place(1.3, 0.2), place(1.0, 0.0))),
        Some(places(place(0.0, 0.0), place(1.3, 0.2))),
        Some(places(place(1.0, 0.0), place(1.0, 0.0))),
    ] {
        let bound = bind(Case {
            places,
            ..Case::default()
        });
        assert!(bound.is_native(), "{:?}", bound.profile);
    }
}

#[test]
fn only_a_whole_prism_of_a_new_body_shows_the_profile() {
    let start = (1, 0.0, vec![SECTION.to_vec()]);
    let end = (2, 1.0, vec![SECTION.to_vec()]);
    let narrow = vec![(0.0, 0.0), (3.0, 0.0), (3.0, 3.0), (0.0, 3.0)];
    let far = vec![(8.0, 0.0), (9.0, 0.0), (9.0, 1.0), (8.0, 1.0)];
    let cases = [
        Case {
            operation: DesignExtrudeOperation::Join,
            ..Case::default()
        },
        Case {
            length: 2.0,
            ..Case::default()
        },
        Case {
            after: vec![start.clone()],
            ..Case::default()
        },
        Case {
            after: vec![start.clone(), (2, 1.0, vec![narrow])],
            ..Case::default()
        },
        Case {
            after: vec![start, end, (3, 0.5, vec![far.clone()])],
            ..Case::default()
        },
        Case {
            before: vec![(3, 0.5, vec![far])],
            ..Case::default()
        },
    ];
    for (index, case) in cases.into_iter().enumerate() {
        let bound = bind(case);
        assert!(bound.is_native(), "case {index}: {:?}", bound.profile);
    }
}

#[test]
fn every_named_curve_that_the_sketch_holds_meets_the_outline() {
    let with = |segment: Segment| {
        let mut case = Case::default();
        case.named.push(segment.0);
        case.segments.push(segment);
        bind(case)
    };
    assert!(with((221, (-1.0, 0.0), (0.0, 0.0))).is_native());
    assert_eq!(with((221, (1.0, 1.0), (5.0, 5.0))).regions().len(), 1);
}

#[test]
fn a_reading_past_the_work_cap_keeps_the_pick_with_the_loss_of_the_cap() {
    let run = |limit: Option<usize>| {
        let mut work = ProfileGeometryWork::new();
        work.isolated_limit = limit.unwrap_or(work.isolated_limit);
        let bound = bind_with(&work, Case::default());
        let capped = F3dLossCode::FeatureProfileArrangementCapped.kind();
        (
            bound.is_native(),
            work.losses().iter().any(|loss| loss.code == capped),
        )
    };
    assert_eq!(run(None), (false, false));
    assert_eq!(run(Some(0)), (true, true));
    let named = HELD.len() * (OUTLINE.len() + SECTION.len());
    assert_eq!(run(Some(named)), (true, true));
}

#[test]
fn section_edges_within_the_tolerance_of_their_lines_show_the_profile() {
    let turned = |turn| {
        bind(Case {
            turn,
            ..Case::default()
        })
    };
    let bound = turned(2.0e-8);
    assert_eq!(bound.regions().len(), 1);
    assert!(bound.holds(F3dLossCode::FeatureProfileAfterStateCapAssumed));
    assert!(turned(5.0e-8).is_native());
}

#[test]
fn an_edge_without_a_sketch_curve_keeps_the_pick() {
    let mut case = Case::default();
    case.segments[1].1 = (-0.5, -2.0);
    assert!(bind(case).is_native());
}

#[test]
fn a_named_curve_comes_before_the_other_curves_on_its_edge() {
    let mut case = Case::default();
    case.segments.push((201, (-3.0, 4.0), (-3.0, -2.0)));
    let bound = bind(case);
    let [SketchProfileRegion::Trimmed { outer_boundary, .. }] = bound.regions() else {
        panic!("one trimmed region: {:?}", bound.profile);
    };
    assert_eq!(names(outer_boundary), curve_names(&HELD));
}

/// The loops of the faces run in either direction.
#[test]
fn each_face_of_the_start_section_is_a_region_with_its_holes() {
    let ring = |id: u64, corners: [SketchPoint; 4]| {
        (0..4_u8).map(move |side| {
            let [start, end] = [side, (side + 1) % 4].map(|corner| corners[usize::from(corner)]);
            (id + u64::from(side), start, end)
        })
    };
    let hole = [(-2.0, -1.0), (0.0, -1.0), (0.0, 0.0), (-2.0, 0.0)];
    let second = [(5.0, 0.0), (7.0, 0.0), (7.0, 1.0), (5.0, 1.0)];
    let segments = OUTLINE
        .into_iter()
        .chain(ring(231, hole))
        .chain(ring(241, second))
        .collect::<Vec<_>>();
    let on_body = |corners: [SketchPoint; 4]| corners.map(|(u, v)| (u + 3.0, v + 2.0)).to_vec();
    let turned = SECTION.into_iter().rev().collect::<Vec<_>>();
    let sections = |first: i64, height: f64| {
        [
            (first, height, vec![on_body(hole), turned.clone()]),
            (first + 1, height, vec![on_body(second)]),
        ]
    };
    let bound = bind(Case {
        segments: segments.clone(),
        after: sections(1, 0.0)
            .into_iter()
            .chain(sections(11, 1.0))
            .collect(),
        ..Case::default()
    });
    let areas = bound
        .regions()
        .iter()
        .map(|region| {
            let SketchProfileRegion::Trimmed {
                outer_boundary,
                hole_boundaries,
            } = region
            else {
                panic!("a trimmed region: {region:?}");
            };
            let holes = hole_boundaries
                .iter()
                .map(|hole| doubled_area(hole, &segments).round())
                .collect::<Vec<_>>();
            (doubled_area(outer_boundary, &segments).round(), holes)
        })
        .collect::<Vec<_>>();
    assert_eq!(areas, [(24.0, vec![-4.0]), (4.0, vec![])]);
}
