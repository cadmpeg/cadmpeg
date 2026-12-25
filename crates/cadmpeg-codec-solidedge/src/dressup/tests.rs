// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::unwrap_used)]

use std::f64::consts::{FRAC_PI_2, FRAC_PI_3, FRAC_PI_4};

use cadmpeg_ir::codec::DecodeResult;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{FeatureOperation, OperationFamily};
use cadmpeg_ir::design::ops::dressup::ShellFeature;
use cadmpeg_ir::design::ops::dressup::{
    CenterSource, Chamfer, ChamferSet, ChamferSize, Fillet, FilletSet, FilletSize, Hole, HoleHead,
    HolePositions, HoleShape, StationAt, ThreadLength,
};
use cadmpeg_ir::design::ops::shared::Limit;
use cadmpeg_ir::design::ops::sketch::{EntityDefinition, PlanarCurve};
use cadmpeg_ir::design::options::{NativeOption, Targets, Thickness, WallSide};
use cadmpeg_ir::design::selection::{Anchor, MemberOrder, PickTarget, Picks, Selection};
use cadmpeg_ir::geometry::InlineSurface;
use cadmpeg_ir::math::Vector3;

use crate::test_support::{
    decode, dressup_document, face_record, topology_proxy, Dress, HoleProps, Member2d,
    ProfileFrame, Slot,
};

/// Agreement of a computed millimetre or radian value with the hand-computed
/// one.
const EPS_VALUE: f64 = 1e-9;

const HOLE: &str = "JMHoleFunction";
const ROUND: &str = "JMRoundFunction";
const CHAMFER: &str = "JMChamferFunction";
const THINWALL: &str = "JMThinwallAssocFunctionNew";

/// A profile on the XY plane with normal +Z.
const XY: ProfileFrame = ProfileFrame {
    origin: [0.0, 0.0, 0.0],
    normal: [0.0, 0.0, 1.0],
    x_axis: [1.0, 0.0, 0.0],
};

fn codes(result: &DecodeResult) -> Vec<String> {
    result
        .report()
        .losses
        .iter()
        .map(|loss| loss.code.local_code().to_owned())
        .collect()
}

fn operation(result: &DecodeResult) -> &FeatureOperation {
    &result.ir().design.features[0].definition.operation
}

fn unresolved(result: &DecodeResult, family: OperationFamily) -> bool {
    operation(result) == &FeatureOperation::unresolved(family)
}

/// Whether the feature names its sketch. A feature that does not read keeps
/// its family; an `Unresolved` and a `Native` operation both state their
/// sketches as whole-sketch selections.
fn names_profile(result: &DecodeResult) -> bool {
    let (FeatureOperation::Unresolved {
        native_options: options,
        ..
    }
    | FeatureOperation::Native {
        native_options: options,
        ..
    }) = operation(result)
    else {
        return false;
    };
    options
        .keys()
        .any(|key| key.as_str() == "solidedge:profile")
}

fn props(kind: u32, diameter: f64) -> HoleProps {
    HoleProps {
        kind,
        diameter,
        head_diameter: 0.0,
        head_depth: 0.0,
        sink_degrees: 0.0,
        depth: 0.0,
        thread_depth: 0.0,
        thread: None,
    }
}

/// A hole feature with `positions`, stored extent `kind` and `side`, and the
/// further slots `extra`.
fn hole_with(
    props: HoleProps,
    kind: f64,
    side: f64,
    positions: &[[f64; 2]],
    extra: &[(usize, Dress)],
) -> DecodeResult {
    let members: Vec<Member2d> = positions.iter().copied().map(Member2d::Hole).collect();
    let mut slots = vec![
        (96, Dress::Props(props)),
        (208, Dress::Value(Slot::Double(kind))),
        (236, Dress::Value(Slot::Double(side))),
    ];
    slots.extend_from_slice(extra);
    decode(dressup_document(HOLE, Some((&XY, &members)), &slots))
}

fn hole(result: &DecodeResult) -> &Hole {
    match operation(result) {
        FeatureOperation::Hole(hole) => hole,
        other => panic!("expected a hole, found {other:?}"),
    }
}

fn bore(hole: &Hole) -> &cadmpeg_ir::design::ops::dressup::Bore {
    match &hole.shape {
        HoleShape::Bore(bore) => bore,
        other => panic!("expected a bore, found {other:?}"),
    }
}

fn mm(dimension: Option<&Dimension<cadmpeg_ir::scalar::PositiveLength>>) -> f64 {
    match dimension {
        Some(Dimension::Literal(value)) => value.get(),
        other => panic!("expected a literal length, found {other:?}"),
    }
}

fn radians(dimension: Option<&Dimension<cadmpeg_ir::scalar::InteriorAngle>>) -> f64 {
    match dimension {
        Some(Dimension::Literal(value)) => value.get(),
        other => panic!("expected a literal angle, found {other:?}"),
    }
}

fn blind_mm(hole: &Hole) -> f64 {
    match &hole.extent {
        Some(Limit::Amount(Dimension::Literal(length))) => length.get(),
        other => panic!("expected a blind extent, found {other:?}"),
    }
}

/// The positions of the hole: the points of the sketch that the hole names as
/// a whole, on the XY profile plane, as `[u, v, 0]` in millimetres.
fn points(result: &DecodeResult, hole: &Hole) -> Vec<[f64; 3]> {
    let HolePositions::Points { points, centers } = &hole.positions else {
        panic!("expected sketch positions, found {:?}", hole.positions);
    };
    assert_eq!(
        centers.as_ref().unwrap().iter().collect::<Vec<_>>(),
        [&CenterSource::Points]
    );
    let Picks::Named(picks) = &points.picks else {
        panic!("expected a named pick");
    };
    let [pick] = picks.as_slice() else {
        panic!("expected one pick");
    };
    let PickTarget::Sketch(sketch) = &pick.target else {
        panic!("expected a whole-sketch pick");
    };
    result
        .ir()
        .design
        .sketch_entities
        .iter()
        .filter(|entity| &entity.sketch == sketch)
        .map(|entity| match &entity.definition {
            EntityDefinition::Free(PlanarCurve::Point(point)) => {
                let at = point.get();
                [at.u, at.v, 0.0]
            }
            other => panic!("expected a point, found {other:?}"),
        })
        .collect()
}

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() <= EPS_VALUE
}

#[test]
fn simple_hole_four_millimetres_through_all() {
    let result = hole_with(props(0, 0.004), 16.0, 1.0, &[[0.01, 0.02]], &[]);
    let hole = hole(&result);
    assert!(near(mm(bore(hole).diameter.as_ref()), 4.0));
    assert_eq!(bore(hole).head, Some(HoleHead::Plain));
    assert_eq!(hole.extent, Some(Limit::ThroughAll));
    assert_eq!(hole.thread, None);
    assert!(matches!(
        &hole.targets,
        Some(Targets::Selected(Selection {
            at: Anchor::Input,
            picks: Picks::Unread,
            ..
        }))
    ));
    let at = points(&result, hole);
    assert_eq!(at.len(), 1);
    assert!(near(at[0][0], 10.0) && near(at[0][1], 20.0) && near(at[0][2], 0.0));
    let found = codes(&result);
    assert!(!found.contains(&"feature.dressup-unread".to_owned()));
    assert!(!found.contains(&"feature.operands-pending".to_owned()));
    assert!(!found.contains(&"feature.selection-unread".to_owned()));
}

#[test]
fn six_millimetre_hole() {
    let result = hole_with(props(0, 0.006), 16.0, 1.0, &[[0.0, 0.0]], &[]);
    assert!(near(mm(bore(hole(&result)).diameter.as_ref()), 6.0));
}

#[test]
fn side_one_drills_against_the_profile_normal_and_side_two_along_it() {
    let against = hole_with(props(0, 0.004), 16.0, 1.0, &[[0.0, 0.0]], &[]);
    let along = hole_with(props(0, 0.004), 16.0, 2.0, &[[0.0, 0.0]], &[]);
    let direction = |result: &DecodeResult| {
        let unit = hole(result).direction.as_ref().unwrap().resolved.unwrap();
        Vector3::from(unit)
    };
    assert!(near(direction(&against).z, -1.0));
    assert!(near(direction(&along).z, 1.0));
}

#[test]
fn blind_hole_takes_its_depth_from_the_dimension() {
    let depth = (264, Dress::Value(Slot::Dim(0.008)));
    let result = hole_with(props(0, 0.004), 13.0, 1.0, &[[0.0, 0.0]], &[depth]);
    assert!(near(blind_mm(hole(&result)), 8.0));
}

#[test]
fn blind_hole_falls_back_to_the_stored_depth() {
    let mut stored = props(0, 0.004);
    stored.depth = 0.012;
    let result = hole_with(stored, 13.0, 1.0, &[[0.0, 0.0]], &[]);
    assert!(near(blind_mm(hole(&result)), 12.0));
}

#[test]
fn counterbore_eight_by_three() {
    let mut stored = props(2, 0.004);
    stored.head_diameter = 0.008;
    stored.head_depth = 0.003;
    let result = hole_with(stored, 16.0, 1.0, &[[0.0, 0.0]], &[]);
    match &bore(hole(&result)).head {
        Some(HoleHead::Counterbore { diameter, depth }) => {
            assert!(near(mm(diameter.as_ref()), 8.0));
            assert!(near(mm(depth.as_ref()), 3.0));
        }
        other => panic!("expected a counterbore, found {other:?}"),
    }
}

#[test]
fn counterbore_depth_prefers_its_dimension() {
    let mut stored = props(2, 0.004);
    stored.head_diameter = 0.008;
    stored.head_depth = 0.001;
    let depth = (124, Dress::Value(Slot::Dim(0.003)));
    let result = hole_with(stored, 16.0, 1.0, &[[0.0, 0.0]], &[depth]);
    match &bore(hole(&result)).head {
        Some(HoleHead::Counterbore { depth, .. }) => assert!(near(mm(depth.as_ref()), 3.0)),
        other => panic!("expected a counterbore, found {other:?}"),
    }
}

#[test]
fn countersink_eight_millimetres_ninety_degrees() {
    let mut stored = props(1, 0.004);
    stored.head_diameter = 0.008;
    stored.sink_degrees = 90.0;
    let result = hole_with(stored, 16.0, 1.0, &[[0.0, 0.0]], &[]);
    match &bore(hole(&result)).head {
        Some(HoleHead::Countersink(cone)) => {
            assert!(near(mm(cone.diameter.as_ref()), 8.0));
            assert!(near(radians(cone.angle.as_ref()), FRAC_PI_2));
        }
        other => panic!("expected a countersink, found {other:?}"),
    }
}

#[test]
fn countersink_angle_prefers_its_dimension_in_radians() {
    let mut stored = props(1, 0.004);
    stored.head_diameter = 0.008;
    stored.sink_degrees = 90.0;
    let angle = (152, Dress::Value(Slot::Dim(FRAC_PI_3)));
    let result = hole_with(stored, 16.0, 1.0, &[[0.0, 0.0]], &[angle]);
    match &bore(hole(&result)).head {
        Some(HoleHead::Countersink(cone)) => assert!(near(radians(cone.angle.as_ref()), FRAC_PI_3)),
        other => panic!("expected a countersink, found {other:?}"),
    }
}

#[test]
fn tapped_hole_with_counterbore_states_bore_head_and_a_thread_loss() {
    let mut stored = props(3, 0.005);
    stored.head_diameter = 0.010;
    stored.head_depth = 0.004;
    let result = hole_with(stored, 16.0, 1.0, &[[0.0, 0.0]], &[]);
    let hole = hole(&result);
    assert!(near(mm(bore(hole).diameter.as_ref()), 5.0));
    match &bore(hole).head {
        Some(HoleHead::Counterbore { diameter, depth }) => {
            assert!(near(mm(diameter.as_ref()), 10.0));
            assert!(near(mm(depth.as_ref()), 4.0));
        }
        other => panic!("expected a counterbore, found {other:?}"),
    }
    assert_eq!(hole.thread, None);
    assert_eq!(
        result.ir().design.features[0].unstated,
        Some(cadmpeg_ir::topology::Unstated::Members)
    );
    let found = codes(&result);
    assert_eq!(
        found
            .iter()
            .filter(|code| *code == "feature.thread-unread")
            .count(),
        1
    );
}

#[test]
fn tapped_hole_without_a_head_is_a_plain_bore() {
    let result = hole_with(props(3, 0.005), 16.0, 1.0, &[[0.0, 0.0]], &[]);
    assert_eq!(bore(hole(&result)).head, Some(HoleHead::Plain));
}

#[test]
fn two_positions_state_two_points_in_profile_order() {
    let result = hole_with(
        props(0, 0.004),
        16.0,
        1.0,
        &[[0.01, 0.02], [0.03, 0.04]],
        &[],
    );
    let at = points(&result, hole(&result));
    assert_eq!(at.len(), 2);
    assert!(near(at[0][0], 10.0) && near(at[0][1], 20.0));
    assert!(near(at[1][0], 30.0) && near(at[1][1], 40.0));
}

#[test]
fn profile_without_hole_positions_stays_unresolved() {
    let result = hole_with(props(0, 0.004), 16.0, 1.0, &[], &[]);
    assert!(names_profile(&result));
    assert!(codes(&result).contains(&"feature.dressup-unread".to_owned()));
}

#[test]
fn unknown_hole_type_stays_unresolved_and_names_the_feature() {
    let result = hole_with(props(9, 0.004), 16.0, 1.0, &[[0.0, 0.0]], &[]);
    assert!(names_profile(&result));
    let notes = cadmpeg_test_support::losses::charged_local(
        &result.report().losses,
        "feature.dressup-unread",
    );
    assert_eq!(notes.len(), 1);
    assert!(notes[0].contains("0xa"), "{}", notes[0]);
}

#[test]
fn dimension_with_p_144_reads() {
    let depth = (264, Dress::Value(Slot::DimCompact(0.008)));
    let result = hole_with(props(0, 0.004), 13.0, 1.0, &[[0.0, 0.0]], &[depth]);
    assert!(near(blind_mm(hole(&result)), 8.0));
}

#[test]
fn dimension_with_p_148_reads() {
    let depth = (264, Dress::Value(Slot::Dim(0.009)));
    let result = hole_with(props(0, 0.004), 13.0, 1.0, &[[0.0, 0.0]], &[depth]);
    assert!(near(blind_mm(hole(&result)), 9.0));
}

#[test]
fn dimension_whose_repeated_target_differs_does_not_read() {
    let depth = (264, Dress::Value(Slot::DimBroken(0.008)));
    let result = hole_with(props(0, 0.004), 13.0, 1.0, &[[0.0, 0.0]], &[depth]);
    assert!(names_profile(&result));
    assert!(codes(&result).contains(&"feature.dressup-unread".to_owned()));
}

/// A round with one set per radius in `radii` (metres), each of kind
/// `kinds[k]`.
fn round_with(radii: &[Slot], kinds: &[f64]) -> DecodeResult {
    let n = radii.len();
    let mut slots = Vec::new();
    for k in 0..n {
        slots.push((72 + 20 * k, Dress::Proxy));
        slots.push((84 + 20 * n + 20 * k, Dress::Value(Slot::Double(kinds[k]))));
        slots.push((96 + 40 * n + 20 * k, Dress::Value(radii[k])));
    }
    decode(dressup_document(ROUND, None, &slots))
}

fn fillet(result: &DecodeResult) -> &Fillet {
    match operation(result) {
        FeatureOperation::Fillet(fillet) => fillet,
        other => panic!("expected a fillet, found {other:?}"),
    }
}

fn radius(set: &FilletSet) -> f64 {
    match set {
        FilletSet::Edges { edges, section, .. } => {
            assert_eq!(edges.picks, Picks::Unread);
            match &section.size {
                Some(FilletSize::Radius(Dimension::Literal(radius))) => radius.get(),
                other => panic!("expected a constant radius, found {other:?}"),
            }
        }
        other => panic!("expected an edge set, found {other:?}"),
    }
}

#[test]
fn round_with_one_set_of_two_millimetres() {
    let result = round_with(&[Slot::Dim(0.002)], &[1.0]);
    let fillet = fillet(&result);
    assert_eq!(fillet.sets.len(), 1);
    assert!(near(radius(&fillet.sets[0]), 2.0));
    let found = codes(&result);
    assert_eq!(
        found
            .iter()
            .filter(|code| *code == "feature.selection-unread")
            .count(),
        1
    );
    assert!(!found.contains(&"feature.operands-pending".to_owned()));
}

#[test]
fn round_with_two_sets() {
    let result = round_with(&[Slot::Dim(0.002), Slot::Dim(0.003)], &[1.0, 1.0]);
    let fillet = fillet(&result);
    assert_eq!(fillet.sets.len(), 2);
    assert!(near(radius(&fillet.sets[0]), 2.0));
    assert!(near(radius(&fillet.sets[1]), 3.0));
}

/// A variable-radius round on the edge from `start` along +x of `length`,
/// whose vertices are `vertices` with the radii `radii`.
fn variable_round(vertices: [[f64; 3]; 2], radii: [f64; 2], length: f64) -> DecodeResult {
    let edge = Dress::Edge {
        start: [-0.02, -0.015, 0.02],
        direction: [1.0, 0.0, 0.0],
        length,
    };
    variable_round_on(edge, vertices, radii)
}

fn variable_round_on(edge: Dress, vertices: [[f64; 3]; 2], radii: [f64; 2]) -> DecodeResult {
    decode(dressup_document(
        ROUND,
        None,
        &[
            (72, edge),
            (104, Dress::Value(Slot::Double(2.0))),
            (168, Dress::Vertex(vertices[0])),
            (188, Dress::Vertex(vertices[1])),
            (220, Dress::Value(Slot::Dim(radii[0]))),
            (240, Dress::Value(Slot::Dim(radii[1]))),
        ],
    ))
}

fn stations(result: &DecodeResult) -> Vec<(f64, f64)> {
    match &fillet(result).sets[0] {
        FilletSet::Edges { section, .. } => match &section.size {
            Some(FilletSize::Variable(stations)) => stations
                .points
                .iter()
                .map(|point| {
                    let StationAt::Parameter {
                        fraction: Some(Dimension::Literal(fraction)),
                        ..
                    } = &point.at
                    else {
                        panic!("expected a station at a fraction");
                    };
                    let Some(Dimension::Literal(value)) = &point.value else {
                        panic!("expected a literal radius");
                    };
                    (fraction.get(), value.get())
                })
                .collect(),
            other => panic!("expected a variable radius, found {other:?}"),
        },
        other => panic!("expected an edge set, found {other:?}"),
    }
}

#[test]
fn variable_radius_round_states_a_station_at_each_vertex() {
    let result = variable_round(
        [[-0.02, -0.015, 0.02], [0.02, -0.015, 0.02]],
        [0.002, 0.004],
        0.04,
    );
    let found = stations(&result);
    assert_eq!(found.len(), 2);
    assert!(near(found[0].0, 0.0) && near(found[0].1, 2.0));
    assert!(near(found[1].0, 1.0) && near(found[1].1, 4.0));
}

#[test]
fn a_variable_radius_round_reads_a_repeated_edge_record_once() {
    const EDGE: ([f64; 3], [f64; 3], f64) = ([-0.02, -0.015, 0.02], [1.0, 0.0, 0.0], 0.04);
    const OTHER: ([f64; 3], [f64; 3], f64) = ([0.02, -0.015, 0.02], [0.0, 1.0, 0.0], 0.03);
    let round = |edges| {
        variable_round_on(
            Dress::Edges(edges),
            [[-0.02, -0.015, 0.02], [0.02, -0.015, 0.02]],
            [0.002, 0.004],
        )
    };
    let repeated = round(&[EDGE, EDGE]);
    assert_eq!(stations(&repeated).len(), 2);
    assert!(!codes(&repeated).contains(&"feature.dressup-unread".to_owned()));
    let several = round(&[EDGE, OTHER]);
    assert!(unresolved(&several, OperationFamily::Fillet));
    assert!(codes(&several).contains(&"feature.dressup-unread".to_owned()));
}

#[test]
fn variable_radius_stations_run_in_order_of_fraction() {
    let result = variable_round(
        [[0.02, -0.015, 0.02], [-0.02, -0.015, 0.02]],
        [0.005, 0.002],
        0.04,
    );
    let found = stations(&result);
    assert!(near(found[0].0, 0.0) && near(found[0].1, 2.0));
    assert!(near(found[1].0, 1.0) && near(found[1].1, 5.0));
}

#[test]
fn variable_radius_vertices_at_one_end_stay_unresolved() {
    let result = variable_round(
        [[-0.02, -0.015, 0.02], [-0.02, -0.015, 0.02]],
        [0.002, 0.004],
        0.04,
    );
    assert!(unresolved(&result, OperationFamily::Fillet));
    assert!(codes(&result).contains(&"feature.dressup-unread".to_owned()));
}

#[test]
fn variable_radius_vertex_off_the_edge_stays_unresolved() {
    let result = variable_round(
        [[-0.02, -0.015, 0.02], [0.01, -0.015, 0.02]],
        [0.002, 0.004],
        0.04,
    );
    assert!(unresolved(&result, OperationFamily::Fillet));
    assert!(codes(&result).contains(&"feature.dressup-unread".to_owned()));
}

#[test]
fn round_set_of_another_kind_stays_unresolved() {
    let result = round_with(&[Slot::Dim(0.002), Slot::Dim(0.003)], &[1.0, 2.0]);
    assert!(unresolved(&result, OperationFamily::Fillet));
    let found = codes(&result);
    assert!(found.contains(&"feature.dressup-unread".to_owned()));
    assert!(!found.contains(&"feature.selection-unread".to_owned()));
    assert!(found.contains(&"feature.operands-pending".to_owned()));
}

#[test]
fn round_set_without_a_radius_stays_unresolved() {
    let result = round_with(&[Slot::Empty], &[1.0]);
    assert!(unresolved(&result, OperationFamily::Fillet));
    assert!(codes(&result).contains(&"feature.dressup-unread".to_owned()));
}

/// A chamfer of `kind` with the given setbacks.
fn chamfer_with(kind: f64, first: Slot, second: Slot) -> DecodeResult {
    decode(dressup_document(
        CHAMFER,
        None,
        &[
            (68, Dress::Value(Slot::Double(kind))),
            (96, Dress::Proxy),
            (128, Dress::Proxy),
            (156, Dress::Value(first)),
            (184, Dress::Value(second)),
        ],
    ))
}

fn chamfer(result: &DecodeResult) -> &Chamfer {
    match operation(result) {
        FeatureOperation::Chamfer(chamfer) => chamfer,
        other => panic!("expected a chamfer, found {other:?}"),
    }
}

fn length(dimension: &Dimension<cadmpeg_ir::scalar::PositiveLength>) -> f64 {
    match dimension {
        Dimension::Literal(value) => value.get(),
        other => panic!("expected a literal length, found {other:?}"),
    }
}

#[test]
fn equal_distance_chamfer() {
    let result = chamfer_with(41.0, Slot::Dim(0.003), Slot::Empty);
    let set = &chamfer(&result).sets[0];
    assert_eq!(set.edges.picks, Picks::Unread);
    assert!(set.reference.is_none());
    match set.size.as_ref().unwrap() {
        ChamferSize::Distance(distance) => assert!(near(length(distance), 3.0)),
        other => panic!("expected one distance, found {other:?}"),
    }
    assert!(codes(&result).contains(&"feature.selection-unread".to_owned()));
}

#[track_caller]
fn assert_two_distances(set: &ChamferSet, first_mm: f64, second_mm: f64) {
    match set.size.as_ref().unwrap() {
        ChamferSize::Distances { first, second } => {
            assert!(near(mm(first.as_ref()), first_mm));
            assert!(near(mm(second.as_ref()), second_mm));
        }
        other => panic!("expected two distances, found {other:?}"),
    }
}

#[test]
fn two_distance_chamfer() {
    let result = chamfer_with(43.0, Slot::Dim(0.003), Slot::Dim(0.005));
    let set = &chamfer(&result).sets[0];
    assert_eq!(set.reference.as_ref().unwrap().picks, Picks::Unread);
    assert_two_distances(set, 3.0, 5.0);
}

#[test]
fn two_distance_chamfer_keeps_slot_order_when_values_exchange() {
    let result = chamfer_with(43.0, Slot::Dim(0.005), Slot::Dim(0.003));
    assert_two_distances(&chamfer(&result).sets[0], 5.0, 3.0);
}

#[test]
fn distance_and_angle_chamfer() {
    let result = chamfer_with(42.0, Slot::Dim(0.003), Slot::Dim(FRAC_PI_4));
    let set = &chamfer(&result).sets[0];
    assert_eq!(set.reference.as_ref().unwrap().picks, Picks::Unread);
    match set.size.as_ref().unwrap() {
        ChamferSize::DistanceAngle { distance, angle } => {
            assert!(near(mm(distance.as_ref()), 3.0));
            assert!(near(radians(angle.as_ref()), FRAC_PI_4));
        }
        other => panic!("expected a distance and angle, found {other:?}"),
    }
}

#[test]
fn unknown_chamfer_type_stays_unresolved() {
    let result = chamfer_with(44.0, Slot::Dim(0.003), Slot::Empty);
    assert!(unresolved(&result, OperationFamily::Chamfer));
    assert!(codes(&result).contains(&"feature.dressup-unread".to_owned()));
}

/// A tapped hole of type `kind` that stores the thread block M6x1: minor
/// diameter 4.917 mm and major diameter 6 mm.
fn threaded(kind: u32) -> DecodeResult {
    let mut stored = props(kind, 0.005);
    stored.thread = Some((4.917, 6.0, "M6x1"));
    hole_with(stored, 16.0, 1.0, &[[0.0, 0.0]], &[])
}

#[test]
fn tapped_hole_states_its_thread() {
    let result = threaded(3);
    let thread = hole(&result).thread.as_ref().unwrap();
    assert_eq!(thread.standard.as_ref().unwrap().standard.as_str(), "M6x1");
    assert!(near(mm(thread.minor_diameter.as_ref()), 4.917));
    assert!(near(mm(thread.major_diameter.as_ref()), 6.0));
    assert!(!codes(&result).contains(&"feature.thread-unread".to_owned()));
}

#[test]
fn a_thread_with_exchanged_diameters_is_unread() {
    let mut stored = props(3, 0.005);
    stored.thread = Some((6.0, 4.917, "M6x1"));
    let result = hole_with(stored, 16.0, 1.0, &[[0.0, 0.0]], &[]);
    assert_eq!(hole(&result).thread, None);
    assert!(codes(&result).contains(&"feature.thread-unread".to_owned()));
}

#[test]
fn thread_depth_is_a_blind_thread_length_in_millimetres() {
    for depth in [7.5, 12.0] {
        let mut stored = props(3, 0.005);
        stored.thread = Some((6.647, 8.0, "M8x1.25"));
        stored.thread_depth = depth;
        let result = hole_with(stored, 16.0, 1.0, &[[0.0, 0.0]], &[]);
        let thread = hole(&result).thread.as_ref().unwrap();
        match &thread.length {
            Some(ThreadLength::Blind(length)) => assert!(near(mm(Some(length)), depth)),
            other => panic!("expected a blind thread length, found {other:?}"),
        }
        assert!(codes(&result).contains(&"feature.thread-depth-assumed".to_owned()));
    }
}

#[test]
fn zero_thread_depth_states_no_thread_length() {
    let result = threaded(3);
    assert_eq!(hole(&result).thread.as_ref().unwrap().length, None);
    assert!(!codes(&result).contains(&"feature.thread-depth-assumed".to_owned()));
}

#[test]
fn counterbore_values_of_a_simple_hole_do_not_apply() {
    let mut stored = props(0, 0.005);
    stored.head_diameter = 0.012;
    stored.head_depth = 0.004;
    stored.thread_depth = 9.5;
    let result = hole_with(
        stored,
        13.0,
        1.0,
        &[[0.0, 0.0]],
        &[(264, Dress::Value(Slot::Dim(0.015)))],
    );
    let hole = hole(&result);
    assert_eq!(bore(hole).head, Some(HoleHead::Plain));
    assert_eq!(hole.thread, None);
}

#[test]
fn thread_values_of_a_hole_of_another_type_do_not_apply() {
    for kind in [0, 1, 2] {
        let mut stored = props(kind, 0.005);
        stored.thread = Some((4.917, 6.0, "M6x1"));
        stored.head_diameter = 0.010;
        stored.head_depth = 0.004;
        stored.sink_degrees = 90.0;
        let result = hole_with(stored, 16.0, 1.0, &[[0.0, 0.0]], &[]);
        assert_eq!(hole(&result).thread, None);
        assert!(!codes(&result).contains(&"feature.thread-unread".to_owned()));
    }
}

#[test]
fn counterbore_hole_without_a_selected_thread_states_bore_head_and_depth() {
    let mut stored = props(2, 0.005);
    stored.head_diameter = 0.011;
    stored.head_depth = 0.001;
    stored.thread = Some((-1.0, -1.0, ""));
    let extra = [
        (124, Dress::Value(Slot::Dim(0.005))),
        (264, Dress::Value(Slot::Dim(0.015))),
    ];
    let result = hole_with(stored, 13.0, 1.0, &[[0.0, 0.0]], &extra);
    let hole = hole(&result);
    assert!(near(mm(bore(hole).diameter.as_ref()), 5.0));
    match &bore(hole).head {
        Some(HoleHead::Counterbore { diameter, depth }) => {
            assert!(near(mm(diameter.as_ref()), 11.0));
            assert!(near(mm(depth.as_ref()), 5.0));
        }
        other => panic!("expected a counterbore, found {other:?}"),
    }
    assert!(near(blind_mm(hole), 15.0));
    assert_eq!(hole.thread, None);
    assert!(!codes(&result).contains(&"feature.thread-unread".to_owned()));
}

#[test]
fn a_designation_that_is_not_printable_ascii_leaves_the_thread_unread() {
    let mut stored = props(3, 0.005);
    stored.thread = Some((4.917, 6.0, "M6\u{e9}"));
    let result = hole_with(stored, 16.0, 1.0, &[[0.0, 0.0]], &[]);
    assert_eq!(hole(&result).thread, None);
    assert!(codes(&result).contains(&"feature.thread-unread".to_owned()));
}

/// A thin wall of `kind` and `thickness` (metres) with the open-face proxy
/// `faces`.
fn thinwall_with(kind: f64, thickness: Slot, faces: Dress) -> DecodeResult {
    decode(dressup_document(
        THINWALL,
        None,
        &[
            (68, Dress::Value(Slot::Double(kind))),
            (96, Dress::Value(thickness)),
            (124, faces),
        ],
    ))
}

fn shell(result: &DecodeResult) -> &ShellFeature {
    match operation(result) {
        FeatureOperation::Shell(shell) => shell,
        other => panic!("expected a shell, found {other:?}"),
    }
}

#[test]
fn thin_wall_of_two_millimetres_hollows_inward() {
    let result = thinwall_with(4.0, Slot::Dim(0.002), Dress::Proxy);
    let shell = shell(&result);
    match shell.thickness.as_ref().unwrap() {
        Thickness::OneSide {
            value,
            side: Some(WallSide::Inside),
        } => assert!(near(mm(value.as_ref()), 2.0)),
        other => panic!("expected an inward wall, found {other:?}"),
    }
    assert_eq!(shell.removed.picks, Picks::Unread);
    assert!(codes(&result).contains(&"feature.selection-unread".to_owned()));
}

#[test]
fn thin_wall_of_another_type_stays_unresolved() {
    let result = thinwall_with(5.0, Slot::Dim(0.002), Dress::Proxy);
    assert!(unresolved(&result, OperationFamily::Shell));
    assert!(codes(&result).contains(&"feature.dressup-unread".to_owned()));
}

/// The surfaces of the open faces, each of a pick with a native name.
fn open_surfaces(shell: &ShellFeature) -> Vec<Option<&InlineSurface>> {
    let Picks::Named(members) = &shell.removed.picks else {
        panic!("expected named faces, found {:?}", shell.removed.picks);
    };
    members
        .as_slice()
        .iter()
        .map(|pick| {
            assert!(matches!(pick.target, PickTarget::Native { within: None }));
            assert!(pick.native.is_some());
            pick.witness.as_ref().and_then(|w| w.surface.as_ref())
        })
        .collect()
}

fn one_open_face() -> Vec<u8> {
    topology_proxy(1, 0, 1, &face_record(14, [0.0, 0.0, 0.02], 1.0))
}

fn two_open_faces() -> Vec<u8> {
    let plane = face_record(14, [0.0, 0.0, 0.02], 1.0);
    let cylinder = face_record(23, [0.01, 0.0, 0.0], 0.005);
    topology_proxy(10, 0, 2, &[plane, cylinder].concat())
}

fn a_plane_and_an_unread_face() -> Vec<u8> {
    let plane = face_record(14, [0.0, 0.0, 0.02], 1.0);
    let unread = face_record(9, [0.01, 0.0, 0.0], 0.005);
    topology_proxy(10, 0, 2, &[plane, unread].concat())
}

fn one_record_of_two() -> Vec<u8> {
    topology_proxy(10, 0, 2, &face_record(14, [0.0, 0.0, 0.02], 1.0))
}

#[test]
fn thin_wall_states_its_open_face_with_the_stored_plane() {
    let result = thinwall_with(4.0, Slot::Dim(0.002), Dress::Proxied(one_open_face));
    let surfaces = open_surfaces(shell(&result));
    let [Some(InlineSurface::Plane(plane))] = surfaces.as_slice() else {
        panic!("expected one plane, found {surfaces:?}");
    };
    assert!(near(plane.origin().get().z, 20.0));
    assert!(!codes(&result).contains(&"feature.selection-unread".to_owned()));
}

#[test]
fn thin_wall_states_each_of_several_open_faces() {
    let result = thinwall_with(4.0, Slot::Dim(0.002), Dress::Proxied(two_open_faces));
    let surfaces = open_surfaces(shell(&result));
    let [Some(InlineSurface::Plane(_)), Some(InlineSurface::Cylinder(cylinder))] =
        surfaces.as_slice()
    else {
        panic!("expected a plane and a cylinder, found {surfaces:?}");
    };
    assert!(near(cylinder.origin().get().x, 10.0));
    assert!(near(cylinder.radius().get(), 5.0));
    assert!(!codes(&result).contains(&"feature.selection-unread".to_owned()));
}

#[test]
fn thin_wall_keeps_the_faces_that_read_beside_an_unread_record() {
    let result = thinwall_with(4.0, Slot::Dim(0.002), Dress::Proxied(one_record_of_two));
    assert_eq!(open_surfaces(shell(&result)).len(), 1);
    assert!(result
        .ir()
        .design
        .features
        .iter()
        .any(|feature| feature.unstated.is_some()));
    assert!(codes(&result).contains(&"feature.selection-unread".to_owned()));
}

#[test]
fn thin_wall_names_an_open_face_whose_record_does_not_read() {
    let result = thinwall_with(
        4.0,
        Slot::Dim(0.002),
        Dress::Proxied(a_plane_and_an_unread_face),
    );
    let surfaces = open_surfaces(shell(&result));
    assert!(matches!(
        surfaces.as_slice(),
        [Some(InlineSurface::Plane(_)), None]
    ));
    assert!(codes(&result).contains(&"feature.selection-unread".to_owned()));
}

#[test]
fn thin_wall_without_a_proxy_stays_unresolved() {
    let result = thinwall_with(4.0, Slot::Dim(0.002), Dress::Value(Slot::Empty));
    assert!(unresolved(&result, OperationFamily::Shell));
    assert!(codes(&result).contains(&"feature.dressup-unread".to_owned()));
}

/// The straight edge the proxies of the tests store, in metres.
const EDGE_START: [f64; 3] = [0.010, 0.020, 0.030];
const EDGE_DIRECTION: [f64; 3] = [0.0, 0.0, 1.0];
const EDGE_LENGTH: f64 = 0.015;

fn assert_edge_pick<O: MemberOrder + std::fmt::Debug>(selection: &Selection<O>) {
    let Picks::Named(members) = &selection.picks else {
        panic!("expected a named selection, found {:?}", selection.picks);
    };
    let [pick] = members.as_slice() else {
        panic!("expected one pick");
    };
    assert!(matches!(pick.target, PickTarget::Native { within: None }));
    let [start, end] = pick.witness.as_ref().unwrap().endpoints.unwrap();
    let (start, end) = (start.get(), end.get());
    assert!(near(start.x, 10.0) && near(start.y, 20.0) && near(start.z, 30.0));
    assert!(near(end.x, 10.0) && near(end.y, 20.0) && near(end.z, 45.0));
}

#[test]
fn chamfer_of_a_straight_edge_states_the_edge_line() {
    let result = decode(dressup_document(
        CHAMFER,
        None,
        &[
            (68, Dress::Value(Slot::Double(41.0))),
            (
                128,
                Dress::Edge {
                    start: EDGE_START,
                    direction: EDGE_DIRECTION,
                    length: EDGE_LENGTH,
                },
            ),
            (156, Dress::Value(Slot::Dim(0.003))),
        ],
    ));
    assert_edge_pick(&chamfer(&result).sets[0].edges);
    assert!(!codes(&result).contains(&"feature.selection-unread".to_owned()));
}

#[test]
fn round_of_a_straight_edge_states_the_edge_line() {
    let result = decode(dressup_document(
        ROUND,
        None,
        &[
            (
                72,
                Dress::Edge {
                    start: EDGE_START,
                    direction: EDGE_DIRECTION,
                    length: EDGE_LENGTH,
                },
            ),
            (104, Dress::Value(Slot::Double(1.0))),
            (136, Dress::Value(Slot::Dim(0.002))),
        ],
    ));
    match &fillet(&result).sets[0] {
        FilletSet::Edges { edges, .. } => assert_edge_pick(edges),
        other => panic!("expected an edge set, found {other:?}"),
    }
    assert!(!codes(&result).contains(&"feature.selection-unread".to_owned()));
}

#[test]
fn next_face_hole_states_extent_and_assumption() {
    let result = hole_with(props(0, 0.004), 14.0, 1.0, &[[0.0, 0.0]], &[]);
    assert!(matches!(hole(&result).extent, Some(Limit::Next)));
    assert!(codes(&result).contains(&"feature.hole-extent-assumed".to_owned()));
    assert!(!codes(&result).contains(&"feature.dressup-unread".to_owned()));
    assert!(cadmpeg_ir::validate::validate_neutral(result.ir())
        .unwrap()
        .is_ok());
}

#[test]
fn next_face_hole_rejects_wrong_extent_class() {
    let result = hole_with(
        props(0, 0.004),
        14.0,
        1.0,
        &[[0.0, 0.0]],
        &[(208, Dress::Value(Slot::Dim(14.0)))],
    );
    assert!(matches!(
        operation(&result),
        FeatureOperation::Unresolved { .. }
    ));
    assert!(codes(&result).contains(&"feature.dressup-unread".to_owned()));
    assert!(!codes(&result).contains(&"feature.hole-extent-assumed".to_owned()));
}

#[test]
fn next_face_hole_rejects_wrong_side_class() {
    let result = hole_with(
        props(0, 0.004),
        14.0,
        1.0,
        &[[0.0, 0.0]],
        &[(236, Dress::Value(Slot::Dim(1.0)))],
    );
    assert!(matches!(
        operation(&result),
        FeatureOperation::Unresolved { .. }
    ));
    assert!(!codes(&result).contains(&"feature.hole-extent-assumed".to_owned()));
}

#[test]
fn unlisted_hole_extent_stays_unresolved() {
    let result = hole_with(props(0, 0.004), 99.0, 1.0, &[[0.0, 0.0]], &[]);
    assert!(matches!(
        operation(&result),
        FeatureOperation::Unresolved { .. }
    ));
    assert!(codes(&result).contains(&"feature.dressup-unread".to_owned()));
}

#[test]
fn side_three_hole_states_both_sides_of_the_profile_plane() {
    for kind in [13.0, 14.0, 16.0] {
        let stored = HoleProps {
            depth: 0.005,
            ..props(0, 0.004)
        };
        let result = hole_with(stored, kind, 3.0, &[[0.0, 0.0]], &[]);
        let direction = hole(&result).direction.as_ref().unwrap().resolved.unwrap();
        assert!(near(Vector3::from(direction).z, -1.0));
        match &hole(&result).extent {
            Some(Limit::Amount(Dimension::Literal(depth))) if kind == 13.0 => {
                assert!(near(depth.get(), 5.0));
            }
            Some(Limit::Next) if kind == 14.0 => {}
            Some(Limit::ThroughAll) if kind == 16.0 => {}
            other => panic!("unexpected extent of kind {kind}: {other:?}"),
        }
        assert_eq!(hole_side(&result), Some("both"));
        assert_eq!(
            result.ir().design.features[0].unstated,
            Some(cadmpeg_ir::topology::Unstated::Members)
        );
        assert!(cadmpeg_ir::validate::validate_neutral(result.ir())
            .unwrap()
            .is_ok());
        let codes = codes(&result);
        let charged = |code: &str| codes.iter().filter(|found| *found == code).count();
        assert_eq!(charged("feature.hole-side-assumed"), 1);
        assert_eq!(charged("feature.dressup-unread"), 0);
    }
}

#[test]
fn one_sided_hole_states_no_side_option() {
    for side in [1.0, 2.0] {
        let result = hole_with(props(0, 0.004), 16.0, side, &[[0.0, 0.0]], &[]);
        assert_eq!(hole_side(&result), None);
        assert_eq!(result.ir().design.features[0].unstated, None);
        assert!(!codes(&result).contains(&"feature.hole-side-assumed".to_owned()));
    }
}

/// The text of the native hole side option.
fn hole_side(result: &DecodeResult) -> Option<&str> {
    match hole(result).native_options.get("solidedge:hole-side") {
        Some(NativeOption::Text(Dimension::Literal(text))) => Some(text.as_str()),
        None => None,
        other => panic!("expected side text, found {other:?}"),
    }
}

#[test]
fn a_chamfer_of_four_edges_states_four_picks() {
    const RING: [([f64; 3], [f64; 3], f64); 4] = [
        ([0.0, 0.0, 0.01], [1.0, 0.0, 0.0], 0.02),
        ([0.02, 0.0, 0.01], [0.0, 1.0, 0.0], 0.03),
        ([0.02, 0.03, 0.01], [-1.0, 0.0, 0.0], 0.02),
        ([0.0, 0.03, 0.01], [0.0, -1.0, 0.0], 0.03),
    ];
    // An edge without length does not read.
    const PARTLY: [([f64; 3], [f64; 3], f64); 2] = [
        ([0.0, 0.0, 0.01], [1.0, 0.0, 0.0], 0.02),
        ([0.02, 0.0, 0.01], [0.0, 1.0, 0.0], 0.0),
    ];
    for (edges, picks, unread) in [(&RING[..], 4, false), (&PARTLY[..], 2, true)] {
        let result = decode(dressup_document(
            CHAMFER,
            None,
            &[
                (68, Dress::Value(Slot::Double(41.0))),
                (128, Dress::Edges(edges)),
                (156, Dress::Value(Slot::Dim(0.003))),
            ],
        ));
        let Picks::Named(named) = &chamfer(&result).sets[0].edges.picks else {
            panic!("expected named edges");
        };
        assert_eq!(named.as_slice().len(), picks);
        assert_eq!(
            codes(&result).contains(&"feature.selection-unread".to_owned()),
            unread
        );
        let mut ir = result.ir().clone();
        ir.source = None;
        assert!(cadmpeg_ir::validate::validate_neutral(&ir)
            .unwrap()
            .findings
            .iter()
            .all(|finding| finding.severity < cadmpeg_ir::report::Severity::Error));
    }
}

#[test]
fn round_of_a_spline_edge_states_the_edge() {
    let result = decode(dressup_document(
        ROUND,
        None,
        &[
            (
                72,
                Dress::Spline {
                    poles: &[[0.0, 0.0, 0.0], [0.01, 0.01, 0.0], [0.02, 0.0, 0.0]],
                    knots: &[0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
                },
            ),
            (104, Dress::Value(Slot::Double(1.0))),
            (136, Dress::Value(Slot::Dim(0.002))),
        ],
    ));
    let FilletSet::Edges { edges, .. } = &fillet(&result).sets[0] else {
        panic!("expected an edge set");
    };
    let Picks::Named(picks) = &edges.picks else {
        panic!("expected a named selection");
    };
    let [pick] = picks.as_slice() else {
        panic!("expected one pick");
    };
    let [start, end] = pick.witness.as_ref().unwrap().endpoints.unwrap();
    assert!(near(start.get().x, 0.0) && near(end.get().x, 20.0));
    let found = codes(&result);
    assert!(!found.contains(&"feature.selection-unread".to_owned()));
    assert!(!found.contains(&"feature.round-radius-assumed".to_owned()));
}

#[test]
fn round_with_a_double_object_in_a_radius_slot_states_the_radius_and_the_assumption() {
    let result = round_with(&[Slot::Dim(0.002), Slot::Double(0.003)], &[1.0, 1.0]);
    let fillet = fillet(&result);
    assert!(near(radius(&fillet.sets[0]), 2.0));
    assert!(near(radius(&fillet.sets[1]), 3.0));
    let found = codes(&result);
    let assumed = found
        .iter()
        .filter(|code| *code == "feature.round-radius-assumed");
    assert_eq!(assumed.count(), 1);
}

#[test]
fn round_with_a_double_object_that_is_no_length_stays_unresolved() {
    for value in [0.0, -0.002, f64::NAN] {
        let result = round_with(&[Slot::Double(value)], &[1.0]);
        assert!(unresolved(&result, OperationFamily::Fillet));
        let found = codes(&result);
        assert!(found.contains(&"feature.dressup-unread".to_owned()));
        assert!(!found.contains(&"feature.round-radius-assumed".to_owned()));
    }
}

fn push_utf16_counted(out: &mut Vec<u8>, text: &str) {
    out.extend_from_slice(&u32::try_from(text.len()).unwrap().to_le_bytes());
    for unit in text.encode_utf16() {
        out.extend_from_slice(&unit.to_le_bytes());
    }
}

fn threaded_hole_doc(
    threaded: u32,
    kind_code: u32,
    prop_diam_m: f64,
    bore_diam_m: f64,
    triple: [f64; 3],
    (designation, prefix, standard): (&str, &str, &str),
) -> DecodeResult {
    use crate::test_support::{
        feature_with_groups, part_body_with_profile, profile_2d_body, profile_body, slot_object,
        Object, ProfileFrame, EXTENT_CLASSES, EXTENT_SET,
    };
    let mut classes = EXTENT_CLASSES.to_vec();
    let prop_form = u16::try_from(classes.len()).unwrap();
    classes.push("CLSID_JMHolePropData");
    let hole2d_form = u16::try_from(classes.len()).unwrap();
    classes.push("CLSID_JHole2d");

    let mut body = part_body_with_profile("JMHoleFunction", 68, EXTENT_SET + 1);
    let end = body.len() - 68 - 4;
    body.resize(end + 268, 0);
    body[end + 96..end + 100].copy_from_slice(&400_u32.to_le_bytes());
    body[end + 208..end + 212].copy_from_slice(&401_u32.to_le_bytes());
    body[end + 236..end + 240].copy_from_slice(&402_u32.to_le_bytes());

    let mut prop = vec![0_u8; 100 - 8];
    prop[0..4].copy_from_slice(&0_u32.to_le_bytes());
    prop[12 - 8..20 - 8].copy_from_slice(&prop_diam_m.to_le_bytes());
    prop[80 - 8..84 - 8].copy_from_slice(&threaded.to_le_bytes());
    prop[92 - 8..100 - 8].copy_from_slice(&10.0_f64.to_le_bytes());
    let name = b"JMHoleDataToHole2dUpdateFunc\0";
    prop.extend_from_slice(&u32::try_from(name.len()).unwrap().to_le_bytes());
    prop.extend_from_slice(name);
    prop.extend_from_slice(&1_u32.to_le_bytes());
    prop.extend_from_slice(&0x10_u32.to_le_bytes());
    prop.extend_from_slice(&0x8000_0000_u32.to_le_bytes());
    prop.extend_from_slice(&400_u32.to_le_bytes());
    prop.extend_from_slice(&[0_u8; 16]);
    prop.extend_from_slice(&kind_code.to_le_bytes());
    for value in triple {
        prop.extend_from_slice(&value.to_le_bytes());
    }
    push_utf16_counted(&mut prop, designation);
    for word in [1_u32, 2, 1] {
        prop.extend_from_slice(&word.to_le_bytes());
    }
    prop.extend_from_slice(&[0_u8; 24]);
    prop.extend_from_slice(&1_u32.to_le_bytes());
    prop.extend_from_slice(&[0_u8; 28]);
    push_utf16_counted(&mut prop, prefix);
    for word in [0_u32, 3, 2] {
        prop.extend_from_slice(&word.to_le_bytes());
    }
    prop.extend_from_slice(&[0_u8; 12]);
    push_utf16_counted(&mut prop, standard);

    let mut hole2d = vec![0_u8; 48 - 8];
    hole2d[40 - 8..48 - 8].copy_from_slice(&bore_diam_m.to_le_bytes());
    let frame = ProfileFrame {
        origin: [0.0, 0.0, 0.0],
        normal: [0.0, 0.0, 1.0],
        x_axis: [1.0, 0.0, 0.0],
    };
    let mut p2d = profile_2d_body(&[200]);
    p2d.extend(crate::test_support::second_member_table(&[200], 1));
    let extra = vec![
        Object {
            id: EXTENT_SET + 1,
            form: 6,
            flags: 0,
            body: profile_body(&frame, EXTENT_SET + 2, 1),
        },
        Object {
            id: EXTENT_SET + 2,
            form: 7,
            flags: 0,
            body: p2d,
        },
        Object {
            id: 200,
            form: hole2d_form,
            flags: 0,
            body: hole2d,
        },
        Object {
            id: 400,
            form: prop_form,
            flags: 0,
            body: prop,
        },
        slot_object(401, Slot::Double(16.0)).unwrap(),
        slot_object(402, Slot::Double(1.0)).unwrap(),
    ];
    decode(feature_with_groups(body, extra, &classes))
}

#[test]
fn threaded_hole_flag_states_bore_diameter_and_inline_thread() {
    #[allow(clippy::approx_constant)]
    let metric_triple = [4.0, 3.242, 3.141];
    let metric = threaded_hole_doc(
        1,
        0,
        0.004,
        0.003_242,
        metric_triple,
        ("M4", "M", "DIN Metric"),
    );
    let h = hole(&metric);
    assert!(near(mm(bore(h).diameter.as_ref()), 3.242));
    let thread = h.thread.as_ref().expect("metric thread");
    assert!(near(mm(thread.major_diameter.as_ref()), 4.0));
    assert!(near(mm(thread.minor_diameter.as_ref()), 3.242));
    let std = thread.standard.as_ref().expect("standard");
    assert_eq!(std.standard.as_str(), "DIN Metric");
    assert_eq!(
        std.size.as_ref().map(|d| match d {
            Dimension::Literal(s) => s.as_str(),
            _ => "",
        }),
        Some("M4")
    );

    let inch = threaded_hole_doc(
        1,
        0,
        0.009_921_875,
        0.009_921_2,
        [0.4375, 0.3834, 0.3762],
        ("7/16-20 UNF", "UNF", "ANSI Inch"),
    );
    let h_in = hole(&inch);
    assert!(near(mm(bore(h_in).diameter.as_ref()), 9.9212));
    let thread_in = h_in.thread.as_ref().expect("inch thread");
    assert!(near(mm(thread_in.major_diameter.as_ref()), 11.1125));
    assert!(near(mm(thread_in.minor_diameter.as_ref()), 9.73836));
    assert!(matches!(
        &thread_in.length,
        Some(ThreadLength::Blind(len)) if near(mm(Some(len)), 254.0)
    ));
    assert_eq!(
        thread_in.standard.as_ref().map(|s| s.standard.as_str()),
        Some("ANSI Inch")
    );

    let stale = threaded_hole_doc(
        0,
        0,
        0.0036,
        0.0036,
        [0.25, 0.169, 0.159],
        ("M.25", "M", "DIN Metric"),
    );
    assert_eq!(hole(&stale).thread, None);
    assert!(near(mm(bore(hole(&stale)).diameter.as_ref()), 3.6));

    let external = threaded_hole_doc(
        1,
        1,
        0.004,
        0.003_242,
        metric_triple,
        ("M4", "M", "DIN Metric"),
    );
    assert_eq!(hole(&external).thread, None);
    assert!(codes(&external).contains(&"feature.thread-unread".to_owned()));
}

#[test]
fn counterbore_depth_and_hole_depth_accept_double_value_objects() {
    let mut stored = props(2, 0.006);
    stored.head_diameter = 0.018;
    stored.head_depth = 0.001;
    stored.depth = 0.002;
    let extra = [
        (124, Dress::Value(Slot::Double(0.016))),
        (264, Dress::Value(Slot::Double(0.020))),
    ];
    let result = hole_with(stored, 13.0, 1.0, &[[0.0, 0.0]], &extra);
    let h = hole(&result);
    assert!(matches!(
        &bore(h).head,
        Some(HoleHead::Counterbore { diameter, depth })
            if near(mm(diameter.as_ref()), 18.0) && near(mm(depth.as_ref()), 16.0)
    ));
    assert!(matches!(
        &h.extent,
        Some(Limit::Amount(Dimension::Literal(depth))) if near(depth.get(), 20.0)
    ));
    assert!(!codes(&result).contains(&"feature.dressup-unread".to_owned()));
}

#[test]
fn disagreeing_hole_2d_bores_reject_hole_instead_of_falling_back() {
    use crate::test_support::{
        feature_with_groups, part_body_with_profile, profile_2d_body, profile_body, slot_object,
        Object, ProfileFrame, EXTENT_CLASSES, EXTENT_SET,
    };
    let mut classes = EXTENT_CLASSES.to_vec();
    let prop_form = u16::try_from(classes.len()).unwrap();
    classes.push("CLSID_JMHolePropData");
    let hole2d_form = u16::try_from(classes.len()).unwrap();
    classes.push("CLSID_JHole2d");

    let mut body = part_body_with_profile("JMHoleFunction", 68, EXTENT_SET + 1);
    let end = body.len() - 68 - 4;
    body.resize(end + 268, 0);
    body[end + 96..end + 100].copy_from_slice(&400_u32.to_le_bytes());

    let mut prop = vec![0_u8; 100 - 8];
    prop[0..4].copy_from_slice(&0_u32.to_le_bytes());
    prop[12 - 8..20 - 8].copy_from_slice(&0.005_f64.to_le_bytes());

    let hole2d = |x: f64, bore_diam_m: f64| {
        let mut h = vec![0_u8; 48 - 8];
        h[16 - 8..24 - 8].copy_from_slice(&x.to_le_bytes());
        h[40 - 8..48 - 8].copy_from_slice(&bore_diam_m.to_le_bytes());
        h
    };
    let frame = ProfileFrame {
        origin: [0.0, 0.0, 0.0],
        normal: [0.0, 0.0, 1.0],
        x_axis: [1.0, 0.0, 0.0],
    };
    let mut p2d = profile_2d_body(&[200, 201]);
    p2d.extend(crate::test_support::second_member_table(&[200, 201], 1));
    let extra = vec![
        Object {
            id: EXTENT_SET + 1,
            form: 6,
            flags: 0,
            body: profile_body(&frame, EXTENT_SET + 2, 1),
        },
        Object {
            id: EXTENT_SET + 2,
            form: 7,
            flags: 0,
            body: p2d,
        },
        Object {
            id: 200,
            form: hole2d_form,
            flags: 0,
            body: hole2d(0.0, 0.006),
        },
        Object {
            id: 201,
            form: hole2d_form,
            flags: 0,
            body: hole2d(0.01, 0.008),
        },
        Object {
            id: 400,
            form: prop_form,
            flags: 0,
            body: prop,
        },
        slot_object(401, Slot::Double(16.0)).unwrap(),
        slot_object(402, Slot::Double(1.0)).unwrap(),
    ];
    let result = decode(feature_with_groups(body, extra, &classes));
    assert!(codes(&result).contains(&"feature.dressup-unread".to_owned()));
    assert!(matches!(
        result.ir().design.features[0].definition.operation,
        FeatureOperation::Unresolved { .. }
    ));
}
