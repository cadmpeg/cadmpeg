// SPDX-License-Identifier: Apache-2.0
//! New bodies whose end sections show a profile with a curve that the stored
//! ring does not name.

use super::ring_before_cap::line;
use super::*;
use crate::design::profiles::{PlanarProfileRef, ProfileRef};
use crate::loss::F3dLossCode;
use crate::test_support::history::{linked_state, plane_faces, PlaneFace};
use cadmpeg_core::json;
use cadmpeg_f3d_native::history_records::{
    AsmHistoricalEdgeSample, AsmHistoricalRelation, AsmHistoricalTopology, SharedVec,
};
use cadmpeg_f3d_native::records::feature::extrude::DesignExtrudeOperation;
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::geometry::pcurve::PcurveNurbs;

const BOTTOM: u64 = 303;
const RIGHT: u64 = 306;
const LEFT: u64 = 312;
/// The spline over the two sides, drawn after the pick.
const ARCH: u64 = 330;
const INSIDE: u64 = 321;

/// The height of the arch in the middle of the profile.
const APEX: f64 = 4.0;

const FOOT: [(f64, f64); 4] = [(0.0, 0.0), (4.0, 0.0), (4.0, 3.0), (0.0, 3.0)];
/// The profile and the region beside it as one section.
const WIDE: [(f64, f64); 6] = [
    (0.0, 0.0),
    (4.0, 0.0),
    (8.0, 0.0),
    (8.0, 3.0),
    (4.0, 3.0),
    (0.0, 3.0),
];

fn arch() -> SketchGeometry {
    let curve = PcurveNurbs::from_lanes(
        2,
        vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        vec![
            Point2::new(4.0, 3.0),
            Point2::new(2.0, 5.0),
            Point2::new(0.0, 3.0),
        ],
        None,
        false,
    )
    .unwrap();
    SketchGeometry::Curve(PlanarCurve::Nurbs(curve))
}

/// Make the edge at `position` in the loop of `face` the arch.
fn bend(
    topology: &mut AsmHistoricalTopology,
    (face, height): (i64, f64),
    position: usize,
    apex: f64,
) {
    let member = |rows: &SharedVec<AsmHistoricalRelation>, owner: i64, position: usize| {
        let row = rows.iter().find(|row| row.owner_ref == owner).unwrap();
        row.member_refs[position]
    };
    let ring = member(&topology.face_loops, face, 0);
    let coedge = member(&topology.loop_coedges, ring, position);
    let edge = topology
        .coedge_topology
        .iter()
        .find(|row| row.coedge == coedge)
        .unwrap()
        .edge;
    let curve = topology
        .edge_curves
        .iter()
        .find(|row| row.entity == edge)
        .unwrap()
        .carrier
        .unwrap();
    topology.curve_axes.retain(|row| row.curve != curve);
    topology.edge_samples.push(AsmHistoricalEdgeSample::compact(
        edge,
        Point3::new(2.0, apex, height),
        None,
    ));
}

struct Case {
    named: Vec<u64>,
    before: Vec<PlaneFace>,
    /// The corners at the start and at the end. The arch is over the edge
    /// before the last one.
    sections: [Vec<(f64, f64)>; 2],
    /// The heights of the arch at the start and at the end.
    apexes: [f64; 2],
    operation: DesignExtrudeOperation,
    places: bool,
}

impl Default for Case {
    fn default() -> Self {
        Self {
            named: vec![BOTTOM, RIGHT, LEFT],
            before: Vec::new(),
            sections: [FOOT.to_vec(), FOOT.to_vec()],
            apexes: [APEX; 2],
            operation: DesignExtrudeOperation::NewBody,
            places: false,
        }
    }
}

/// The Sketch also has a region beside the profile, so the ring does not name
/// curves of one Sketch loop alone.
fn bind(case: &Case) -> (ProfileRef, bool, Vec<cadmpeg_ir::report::loss::LossNote>) {
    let shapes = [
        (BOTTOM, line((0.0, 0.0), (4.0, 0.0))),
        (RIGHT, line((4.0, 0.0), (4.0, 3.0))),
        (LEFT, line((0.0, 3.0), (0.0, 0.0))),
        (ARCH, arch()),
        (INSIDE, line((1.0, 1.0), (2.0, 1.0))),
        (351, line((4.0, 0.0), (8.0, 0.0))),
        (354, line((8.0, 0.0), (8.0, 3.0))),
        (357, line((8.0, 3.0), (4.0, 3.0))),
    ];
    let members = case
        .named
        .iter()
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
    let mut topology = plane_faces(&[
        (1, 0.0, vec![case.sections[0].clone()]),
        (2, 1.0, vec![case.sections[1].clone()]),
    ]);
    let arch_edge = |section: usize| case.sections[section].len() - 2;
    bend(&mut topology, (1, 0.0), arch_edge(0), case.apexes[0]);
    bend(&mut topology, (2, 1.0), arch_edge(1), case.apexes[1]);
    let mut state = linked_state(2, Some(1));
    state.1 = Some(topology);
    let mut previous = linked_state(1, None);
    previous.1 = Some(plane_faces(&case.before));
    bind_changed_region(
        &ProfileGeometryWork::new(),
        &shapes,
        &[BOTTOM, 351, 354, 357, ARCH, LEFT],
        vec![state, previous],
        &scope,
        1.0e-6,
        |extrusion| {
            extrusion.travel.operation = case.operation;
            if case.places {
                extrusion.profile_places = Some(super::placed_profile::moved());
            }
        },
    )
}

fn is_native(case: &Case) -> bool {
    let (profile, _, losses) = bind(case);
    matches!(
        profile,
        ProfileRef::Planar(PlanarProfileRef::SketchSelection { .. })
    ) && losses
        .iter()
        .any(|loss| loss.code == F3dLossCode::FeatureProfileRegionUnresolved.kind())
}

#[test]
fn both_end_sections_of_a_new_body_close_a_ring_with_a_later_spline() {
    let (profile, inferred, losses) = bind(&Case::default());
    let ProfileRef::Planar(PlanarProfileRef::SketchRegions { regions, .. }) = &profile else {
        panic!("regions: {profile:?} {losses:?}");
    };
    let [region] = regions.as_slice() else {
        panic!("one region: {regions:?}");
    };
    let sketch = neutral_sketch_id(&placement());
    let bounds = region
        .trimmed_uses()
        .map(|use_| use_.entity.clone())
        .collect::<HashSet<_>>();
    let expected = [BOTTOM, RIGHT, LEFT, ARCH]
        .map(|id| neutral_sketch_curve_id(&sketch, id, 0))
        .into_iter()
        .collect::<HashSet<_>>();
    assert_eq!(bounds, expected);
    assert!(inferred);
    for code in [
        F3dLossCode::FeatureProfileArrangementRegionAssumed,
        F3dLossCode::FeatureProfileAfterStateCapAssumed,
    ] {
        assert!(losses.iter().any(|loss| loss.code == code.kind()));
    }
}

#[test]
fn one_end_section_with_another_edge_keeps_the_pick() {
    assert!(is_native(&Case {
        apexes: [APEX, 4.5],
        ..Case::default()
    }));
    assert!(is_native(&Case {
        apexes: [4.5, APEX],
        ..Case::default()
    }));
}

/// Each section alone shows regions that all named curves bound.
#[test]
fn end_sections_that_show_different_regions_keep_the_pick() {
    let of = |start: &[(f64, f64)], end: &[(f64, f64)]| Case {
        sections: [start.to_vec(), end.to_vec()],
        ..Case::default()
    };
    for (section, count) in [(&FOOT[..], 1), (&WIDE[..], 2)] {
        let (profile, _, losses) = bind(&of(section, section));
        let ProfileRef::Planar(PlanarProfileRef::SketchRegions { regions, .. }) = &profile else {
            panic!("regions: {profile:?} {losses:?}");
        };
        assert_eq!(regions.len(), count);
    }
    assert!(is_native(&of(&FOOT, &WIDE)));
    assert!(is_native(&of(&WIDE, &FOOT)));
}

#[test]
fn a_named_curve_off_the_boundary_keeps_the_pick() {
    assert!(is_native(&Case {
        named: vec![BOTTOM, RIGHT, LEFT, INSIDE],
        ..Case::default()
    }));
}

#[test]
fn only_a_new_body_in_the_component_of_its_sketch_is_read_from_its_sections() {
    assert!(is_native(&Case {
        operation: DesignExtrudeOperation::Join,
        ..Case::default()
    }));
    assert!(is_native(&Case {
        places: true,
        ..Case::default()
    }));
    let far = vec![(8.0, 0.0), (9.0, 0.0), (9.0, 1.0), (8.0, 1.0)];
    assert!(is_native(&Case {
        before: vec![(3, 0.5, vec![far])],
        ..Case::default()
    }));
}
