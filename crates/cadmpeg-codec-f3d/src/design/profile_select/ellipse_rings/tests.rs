// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::design::geometry::{closed_sketch_profiles, trimmed_sketch_region, ProfileGeometryWork};
use crate::design::profile_select::{region_members, ExtrudeProfileResolution};
use crate::records::topology::sketch_profile::{
    DesignRegionIncidence, DesignSketchProfileRegionMember,
};
use crate::test_support::stream_sketch_curve;
use cadmpeg_ir::design::ids::SketchId;
use cadmpeg_ir::geometry::pcurve::PcurveNurbs;
use cadmpeg_ir::scalar::{Angle, Length, PositiveLength};
use cadmpeg_ir::units::{FinitePoint2, UnitVector2};
use std::f64::consts::{PI, TAU};

const TOLERANCE: f64 = 1.0e-7;

/// A member: its curve, its traversal flag, and its piece ordinal and count.
type Member = (u32, bool, [u32; 2]);

/// An ellipse about the origin with radii 10 and 5.
fn ellipse(range: Option<[f64; 2]>) -> SketchGeometry {
    SketchGeometry::Curve(PlanarCurve::Ellipse {
        center: FinitePoint2::new(Point2::new(0.0, 0.0)).unwrap(),
        major: UnitVector2::new([1.0, 0.0]).unwrap(),
        radii: [10.0, 5.0].map(|radius| PositiveLength::new(radius).unwrap()),
        range: range.map(|range| range.map(|angle| Angle::new(angle).unwrap())),
    })
}

fn line(start: (f64, f64), end: (f64, f64)) -> SketchGeometry {
    SketchGeometry::line(Point2::new(start.0, start.1), Point2::new(end.0, end.1)).unwrap()
}

/// The sides of a rectangle about the origin.
fn rectangle() -> Vec<SketchGeometry> {
    let corners = [(-20.0, -8.0), (20.0, -8.0), (20.0, 8.0), (-20.0, 8.0)];
    (0..4)
        .map(|side| line(corners[side], corners[(side + 1) % 4]))
        .collect()
}

/// A Sketch of `geometry` with its profile loops. Its curves have the
/// identities 1, 2 and so on.
struct Fixture {
    sketch: Sketch,
    entities: Vec<SketchEntity>,
    curves: Vec<SketchCurveIdentity>,
}

impl Fixture {
    fn new(geometry: Vec<SketchGeometry>) -> Self {
        let id = SketchId::mint("synthetic:test:sketch#ellipse").unwrap();
        let entities = geometry
            .into_iter()
            .zip(1u64..)
            .map(|(geometry, primary)| {
                let curve = crate::ids::neutral_sketch_curve_id(&id, primary, 0);
                SketchEntity::new(curve, id.clone(), geometry)
            })
            .collect::<Vec<_>>();
        let curves = (1u32..)
            .take(entities.len())
            .map(|primary| stream_sketch_curve(primary, u64::from(primary), 0))
            .collect();
        let profiles = crate::test_support::with_decode_context(|ctx| {
            closed_sketch_profiles(ctx, &id, &entities, TOLERANCE)
        })
        .unwrap()
        .into_iter()
        .collect();
        Self {
            sketch: Sketch {
                id,
                name: None,
                visible: None,
                frame: crate::design::test_support::sketch_frame(),
                origin: None,
                profiles,
                native_ref: None,
            },
            entities,
            curves,
        }
    }

    fn curve(&self, index: usize) -> SketchEntityId {
        self.entities[index - 1].id().clone()
    }

    fn stated(&self, operand: &DesignSketchProfileOperand) -> Option<Vec<SketchProfileRegion>> {
        let Self {
            sketch,
            entities,
            curves,
        } = self;
        stated_regions("stream", operand, sketch, curves, entities, TOLERANCE)
    }

    /// Whether the arrangement of the Sketch curves gives a region.
    fn arranged(&self, operand: &DesignSketchProfileOperand) -> bool {
        crate::test_support::with_decode_context(|ctx| {
            let work = ProfileGeometryWork::new();
            let histories = std::collections::HashMap::new();
            let resolution = ExtrudeProfileResolution {
                entities: &self.entities,
                spatial_sketches: &[],
                spatial_entities: &[],
                histories: &[],
                scope_histories: &histories,
                linear_tolerance: TOLERANCE,
                angular_tolerance: 1.0e-9,
                profile_work: &work,
                ctx,
            }
            .scoped(&[]);
            region_members::resolve(
                "stream",
                operand,
                &self.sketch,
                &self.curves,
                &self.entities,
                resolution,
                true,
            )
        })
        .unwrap()
        .is_some()
    }
}

/// A selection of one region with the exterior ring `outer` and `holes`.
fn operand(outer: &[Member], holes: &[&[Member]]) -> DesignSketchProfileOperand {
    let mut operand: DesignSketchProfileOperand = cadmpeg_core::serde_erase::json::from_value(cadmpeg_core::json!({
        "scope_reference_ordinal":0,"record_index":1,"byte_offset":0,"class_tag":"411","asset_id":"00000000-0000-0000-0000-000000000001","asset_id_offset":1,"entity_id":"1_42","entity_suffix":42,"entity_reference_offset":2,"paired_class_tag":"262","paired_byte_offset":3,
        "region_selection":{"record_index":4,"byte_offset":0,"class_tag":"382","region_count_offset":0,"regions":[{"member_count_offset":0,"members":[{"kind_offset":0,"curve_primary_id":1,"curve_primary_id_offset":0,"incidence_words_offset":0,"incidence_words":[0,0,0,0,1,1,0,0],"kind":3}]}],"companion_class_tag":"291","companion_byte_offset":0}
    })).unwrap();
    let ring = |members: &[Member], hole: bool| DesignSketchProfileRegion {
        member_count_offset: 0,
        region_ordinal: 0,
        hole,
        members: members
            .iter()
            .map(|(curve, flag, piece)| DesignSketchProfileRegionMember {
                kind: 3,
                kind_offset: 0,
                curve_primary_id: std::num::NonZeroU32::new(*curve).unwrap(),
                curve_primary_id_offset: 0,
                curve_secondary_id: None,
                incidence_flag: *flag,
                incidence_values: piece.map(|word| DesignRegionIncidence::try_from(word).unwrap()),
                incidence_words_offset: 0,
            })
            .collect(),
    };
    operand.region_selection.as_mut().unwrap().regions = std::iter::once(ring(outer, false))
        .chain(holes.iter().map(|hole| ring(hole, true)))
        .collect();
    operand
}

fn whole(curves: std::ops::RangeInclusive<u32>) -> Vec<Member> {
    curves.map(|curve| (curve, false, WHOLE_CURVE)).collect()
}

/// The curves of the exterior ring and of each hole ring of the one region.
fn rings(fixture: &Fixture, regions: &[SketchProfileRegion]) -> Vec<BTreeSet<SketchEntityId>> {
    let [SketchProfileRegion::Trimmed {
        outer_boundary,
        hole_boundaries,
    }] = regions
    else {
        panic!("one region of whole curves: {regions:?}");
    };
    let holes = hole_boundaries
        .iter()
        .map(|hole| hole.to_vec())
        .collect::<Vec<_>>();
    let region = trimmed_sketch_region(
        &fixture.sketch,
        &fixture.entities,
        outer_boundary,
        &holes,
        TOLERANCE,
    )
    .expect("a neutral region");
    std::iter::once(&region.outer)
        .chain(&region.holes)
        .map(|ring| {
            assert!(ring.iter().all(|usage| usage.fragment.is_none()));
            ring.iter().map(|usage| usage.entity.clone()).collect()
        })
        .collect()
}

/// A clockwise source ellipse stores the flag 1 on its exterior ring.
#[test]
fn a_whole_ellipse_is_a_region_with_either_traversal_flag() {
    let fixture = Fixture::new(vec![ellipse(None)]);
    for flag in [false, true] {
        let regions = fixture
            .stated(&operand(&[(1, flag, WHOLE_CURVE)], &[]))
            .expect("the ellipse");
        let [SketchProfileRegion::Trimmed { outer_boundary, .. }] = regions.as_slice() else {
            panic!("one region: {regions:?}");
        };
        let [only] = outer_boundary.as_slice() else {
            panic!("one use: {regions:?}");
        };
        assert_eq!(
            only.parameter_range,
            DirectedParameterRange::new([0.0, TAU]).unwrap()
        );
        assert_eq!(
            rings(&fixture, &regions),
            [BTreeSet::from([fixture.curve(1)])]
        );
    }
}

#[test]
fn an_elliptical_arc_and_its_chord_are_a_region() {
    let fixture = Fixture::new(vec![
        ellipse(Some([0.0, PI])),
        line((-10.0, 0.0), (10.0, 0.0)),
    ]);
    let regions = fixture
        .stated(&operand(&whole(1..=2), &[]))
        .expect("the half ellipse");
    assert_eq!(
        rings(&fixture, &regions),
        [BTreeSet::from([fixture.curve(1), fixture.curve(2)])]
    );
    let gap = Fixture::new(vec![
        ellipse(Some([0.0, PI])),
        line((-10.0, 0.0), (9.0, 0.0)),
    ]);
    assert_eq!(gap.stated(&operand(&whole(1..=2), &[])), None);
}

#[test]
fn an_ellipse_is_a_hole_of_a_rectangle() {
    let mut geometry = rectangle();
    geometry.push(ellipse(None));
    let fixture = Fixture::new(geometry);
    let regions = fixture
        .stated(&operand(&whole(1..=4), &[&whole(5..=5)]))
        .expect("the rectangle around the ellipse");
    assert_eq!(
        rings(&fixture, &regions),
        [
            (1..=4).map(|side| fixture.curve(side)).collect(),
            BTreeSet::from([fixture.curve(5)]),
        ]
    );
}

/// The lens of an ellipse and a circle and both crescents have the same two
/// curves, so the traversal flags alone tell them apart.
#[test]
fn a_lens_and_both_crescents_of_a_clockwise_ellipse_stay_unresolved() {
    let circle = SketchGeometry::circle(Point2::new(10.0, 0.0), Length::new(5.0).unwrap()).unwrap();
    let fixture = Fixture::new(vec![ellipse(None), circle]);
    for flags in [[true, false], [false, false], [true, true]] {
        for pieces in [[[1, 2], [1, 2]], [[2, 2], [1, 2]], [WHOLE_CURVE; 2]] {
            let ring = [(1, flags[0], pieces[0]), (2, flags[1], pieces[1])];
            let operand = operand(&ring, &[]);
            assert_eq!(fixture.stated(&operand), None, "{ring:?}");
            assert!(!fixture.arranged(&operand), "{ring:?}");
        }
    }
}

#[test]
fn a_piece_of_an_ellipse_is_not_the_whole_ellipse() {
    let fixture = Fixture::new(vec![ellipse(None)]);
    for piece in [[1, 2], [2, 2]] {
        assert_eq!(fixture.stated(&operand(&[(1, true, piece)], &[])), None);
    }
}

/// An elliptical arc that starts at a vertex of a loop with a spline leaves
/// the loop and its region unchanged.
#[test]
fn a_spline_loop_keeps_its_profile_beside_an_attached_elliptical_arc() {
    let spline = PcurveNurbs::from_lanes(
        2,
        vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        vec![
            Point2::new(10.0, 0.0),
            Point2::new(20.0, -10.0),
            Point2::new(30.0, 0.0),
        ],
        None::<Vec<f64>>,
        false,
    )
    .unwrap();
    let mut geometry = vec![
        SketchGeometry::Curve(PlanarCurve::Nurbs(spline)),
        line((30.0, 0.0), (10.0, 0.0)),
    ];
    let alone = Fixture::new(geometry.clone());
    geometry.push(ellipse(Some([0.0, PI])));
    let beside = Fixture::new(geometry);
    assert_eq!(alone.sketch.profiles.len(), 1);
    assert_eq!(beside.sketch.profiles, alone.sketch.profiles);
    let selection = operand(&whole(1..=2), &[]);
    let loop_region = vec![SketchProfileRegion::loops(0, Vec::new()).unwrap()];
    assert_eq!(alone.stated(&selection), Some(loop_region.clone()));
    assert_eq!(beside.stated(&selection), Some(loop_region));
}

/// The whole-curve reading applies to a selection that names an ellipse.
#[test]
fn a_selection_without_an_ellipse_has_only_the_profile_loops() {
    let selection = operand(&whole(1..=4), &[]);
    for with_ellipse in [false, true] {
        let mut geometry = rectangle();
        if with_ellipse {
            geometry.push(ellipse(None));
        }
        let mut fixture = Fixture::new(geometry);
        assert_eq!(
            fixture.stated(&selection),
            Some(vec![SketchProfileRegion::loops(0, Vec::new()).unwrap()])
        );
        fixture.sketch.profiles.clear();
        assert_eq!(fixture.stated(&selection), None);
    }
}
