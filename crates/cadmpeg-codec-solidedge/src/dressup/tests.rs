// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::unwrap_used)]

use std::f64::consts::FRAC_PI_4;

use cadmpeg_ir::codec::DecodeResult;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{FeatureOperation, OperationFamily};
use cadmpeg_ir::design::ops::dressup::ShellFeature;
use cadmpeg_ir::design::ops::dressup::{
    CenterSource, Chamfer, ChamferSize, Fillet, FilletSet, FilletSize, Hole, HoleHead,
    HolePositions, HoleShape, StationAt, ThreadLength,
};
use cadmpeg_ir::design::ops::shared::Limit;
use cadmpeg_ir::design::ops::sketch::{EntityDefinition, PlanarCurve};
use cadmpeg_ir::design::options::{NativeOption, Targets, Thickness, WallSide};
use cadmpeg_ir::design::selection::{
    Anchor, MemberOrder, PickTarget, Picked, Picks, Propagation, Selection, SelectionRule,
};
use cadmpeg_ir::geometry::InlineSurface;
use cadmpeg_ir::math::Vector3;

use crate::test_support::{
    decode, dressup_document, face_record, topology_proxy, Dress, HoleProps, Member2d,
    ProfileFrame, Slot,
};

const EPS_VALUE: f64 = 1e-9;

const HOLE: &str = "JMHoleFunction";
const ROUND: &str = "JMRoundFunction";
const CHAMFER: &str = "JMChamferFunction";
const THINWALL: &str = "JMThinwallAssocFunctionNew";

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
        tap_drill: None,
    }
}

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
fn round_with_two_sets() {
    let result = round_with(&[Slot::Dim(0.002), Slot::Dim(0.003)], &[1.0, 1.0]);
    let fillet = fillet(&result);
    assert_eq!(fillet.sets.len(), 2);
    assert!(near(radius(&fillet.sets[0]), 2.0));
    assert!(near(radius(&fillet.sets[1]), 3.0));
}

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
fn variable_radius_vertices_at_one_end_leave_the_radius_unread() {
    let result = variable_round(
        [[-0.02, -0.015, 0.02], [-0.02, -0.015, 0.02]],
        [0.002, 0.004],
        0.04,
    );
    assert_eq!(set_sizes(fillet(&result)), [None]);
    assert_one_operand_unread(&result);
}

fn set_sizes(fillet: &Fillet) -> Vec<Option<&FilletSize>> {
    let sizes = fillet.sets.iter().map(|set| match set {
        FilletSet::Edges { section, .. } => section.size.as_ref(),
        other => panic!("expected an edge set, found {other:?}"),
    });
    sizes.collect()
}

fn assert_one_operand_unread(result: &DecodeResult) {
    let codes = codes(result);
    let unread = codes
        .iter()
        .filter(|code| *code == "feature.dressup-unread");
    assert_eq!(unread.count(), 1);
    assert_eq!(
        result.ir().design.features[0].unstated,
        Some(cadmpeg_ir::topology::Unstated::Members)
    );
}

#[test]
fn a_round_set_of_an_unknown_kind_keeps_the_other_set() {
    let result = round_with(&[Slot::Dim(0.002), Slot::Dim(0.003)], &[1.0, 7.0]);
    let fillet = fillet(&result);
    assert_eq!(fillet.sets.len(), 2);
    assert!(near(radius(&fillet.sets[0]), 2.0));
    assert!(set_sizes(fillet)[1].is_none());
    assert_one_operand_unread(&result);
}

#[test]
fn round_and_chamfer_keep_readable_sets_when_one_edge_proxy_fails() {
    let good_edge: &[StraightEdge] = &[([0.0, 0.0, 0.01], [1.0, 0.0, 0.0], 0.02)];
    let round_slots = [
        (72, Dress::Edges(good_edge)),
        (92, Dress::Proxy),
        (124, Dress::Value(Slot::Double(1.0))),
        (144, Dress::Value(Slot::Double(1.0))),
        (176, Dress::Value(Slot::Dim(0.002))),
        (196, Dress::Value(Slot::Dim(0.003))),
    ];
    let round_result = decode(dressup_document(ROUND, None, &round_slots));
    let round = fillet(&round_result);
    assert_eq!(round.sets.len(), 2);
    let set_sizes = set_sizes(round);
    assert!(set_sizes[0].is_some());
    assert!(set_sizes[1].is_some());
    assert!(codes(&round_result).contains(&"feature.selection-unread".to_owned()));

    let chamfer_slots = [
        (68, Dress::Value(Slot::Double(41.0))),
        (128, Dress::Edges(good_edge)),
        (148, Dress::Proxy),
        (176, Dress::Value(Slot::Dim(0.003))),
    ];
    let chamfer_result = decode(dressup_document(CHAMFER, None, &chamfer_slots));
    let chamfer = chamfer(&chamfer_result);
    assert_eq!(chamfer.sets.len(), 2);
    assert!(chamfer.sets[1].size.is_some());
    assert!(codes(&chamfer_result).contains(&"feature.selection-unread".to_owned()));
}

#[test]
fn a_counterbore_whose_depth_slot_names_another_class_keeps_the_rest() {
    let mut stored = props(2, 0.004);
    stored.head_diameter = 0.008;
    let depth = (super::HOLE_COUNTERBORE_DEPTH_AFTER_NAME, Dress::Proxy);
    let result = hole_with(stored, 16.0, 1.0, &[[0.0, 0.0]], &[depth]);
    let hole = hole(&result);
    assert_eq!(points(&result, hole).len(), 1);
    assert_eq!(hole.extent, Some(Limit::ThroughAll));
    assert!(near(mm(bore(hole).diameter.as_ref()), 4.0));
    let Some(HoleHead::Counterbore { diameter, depth }) = &bore(hole).head else {
        panic!("expected a counterbore, found {:?}", bore(hole).head);
    };
    assert!(near(mm(diameter.as_ref()), 8.0));
    assert!(depth.is_none());
    assert_one_operand_unread(&result);
}

#[test]
fn a_variable_radius_edge_with_a_lost_record_leaves_the_radius_unread() {
    let two_stated: fn() -> Vec<u8> = || {
        let mut proxy = 2_u32.to_le_bytes().to_vec();
        proxy.extend_from_slice(&[0; 11]);
        proxy.extend_from_slice(&[
            0xce, 0x11, 0x9a, 0x5e, 0x08, 0x00, 0x36, 0x9b, 0x41, 0x02, 3,
        ]);
        for value in [-0.02, -0.015, 0.02, 1.0, 0.0, 0.0, 0.0, 0.04, 0.0_f64] {
            proxy.extend_from_slice(&value.to_le_bytes());
        }
        proxy
    };
    let ends = [[-0.02, -0.015, 0.02], [0.02, -0.015, 0.02]];
    let result = variable_round_on(Dress::Proxied(two_stated), ends, [0.002, 0.004]);
    assert_eq!(set_sizes(fillet(&result)), [None]);
    assert!(codes(&result).contains(&"feature.dressup-unread".to_owned()));
}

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
fn a_thread_with_exchanged_diameters_is_unread() {
    let mut stored = props(3, 0.005);
    stored.thread = Some((6.0, 4.917, "M6x1"));
    let result = hole_with(stored, 16.0, 1.0, &[[0.0, 0.0]], &[]);
    assert_eq!(hole(&result).thread, None);
    assert!(codes(&result).contains(&"feature.thread-unread".to_owned()));
}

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

fn one_record_of_two() -> Vec<u8> {
    topology_proxy(10, 0, 2, &face_record(14, [0.0, 0.0, 0.02], 1.0))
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
fn next_face_hole_states_extent_and_assumption() {
    let result = hole_with(props(0, 0.004), 14.0, 1.0, &[[0.0, 0.0]], &[]);
    assert!(matches!(hole(&result).extent, Some(Limit::Next)));
    assert!(codes(&result).contains(&"feature.hole-extent-assumed".to_owned()));
    assert!(!codes(&result).contains(&"feature.dressup-unread".to_owned()));
    assert!(cadmpeg_check::validate::validate_neutral(result.ir())
        .unwrap()
        .is_ok());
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
                assert!(near(depth.get(), 10.0));
                assert!(near(hole_extents::placed(hole(&result))[0][2], 5.0));
            }
            Some(Limit::Next) if kind == 14.0 => {}
            Some(Limit::ThroughAll) if kind == 16.0 => {}
            other => panic!("unexpected extent of kind {kind}: {other:?}"),
        }
        assert_eq!(hole_side(&result), Some("both"));
        assert_eq!(
            result.ir().design.features[0].unstated,
            if kind == 13.0 {
                None
            } else {
                Some(cadmpeg_ir::topology::Unstated::Members)
            }
        );
        assert!(cadmpeg_check::validate::validate_neutral(result.ir())
            .unwrap()
            .is_ok());
        let codes = codes(&result);
        let charged = |code: &str| codes.iter().filter(|found| *found == code).count();
        assert_eq!(
            charged("feature.hole-side-assumed"),
            usize::from(kind != 13.0)
        );
        assert_eq!(charged("feature.dressup-unread"), 0);
    }
}

fn hole_side(result: &DecodeResult) -> Option<&str> {
    match hole(result).native_options.get("solidedge:hole-side") {
        Some(NativeOption::Text(Dimension::Literal(text))) => Some(text.as_str()),
        None => None,
        other => panic!("expected side text, found {other:?}"),
    }
}

/// The edges of a selection that states that the feature stops at them.
/// `None` is a selection that does not state it.
#[track_caller]
fn listed_edges<O: MemberOrder>(selection: &Selection<O>) -> Option<&[Picked]> {
    match &selection.picks {
        Picks::Rule {
            terms,
            excluded,
            resolved: None,
        } => {
            assert!(excluded.is_empty());
            let [term] = terms.as_slice() else {
                panic!("expected one term");
            };
            assert_eq!(term.rule, SelectionRule::Explicit);
            assert_eq!(term.propagation, Some(Propagation::Off));
            Some(term.seeds.as_slice())
        }
        _ => None,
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
        let edges = &chamfer(&result).sets[0].edges;
        let found = if unread {
            let Picks::Named(named) = &edges.picks else {
                panic!("expected named picks, found {:?}", edges.picks);
            };
            named.as_slice()
        } else {
            listed_edges(edges).unwrap()
        };
        assert_eq!(found.len(), picks);
        assert_eq!(
            codes(&result).contains(&"feature.selection-unread".to_owned()),
            unread
        );
        let mut ir = result.ir().clone();
        ir.source = None;
        assert!(cadmpeg_check::validate::validate_neutral(&ir)
            .unwrap()
            .findings
            .iter()
            .all(|finding| finding.severity < cadmpeg_ir::report::Severity::Error));
    }
}

/// The start, the direction and the length of a stored straight edge, in metres.
type StraightEdge = ([f64; 3], [f64; 3], f64);

#[test]
fn a_chamfer_with_several_edge_sets_states_each_set_with_the_setback() {
    const SETS: [&[StraightEdge]; 3] = [
        &[([0.0, 0.0, 0.01], [1.0, 0.0, 0.0], 0.02)],
        &[
            ([0.02, 0.0, 0.01], [0.0, 1.0, 0.0], 0.03),
            ([0.02, 0.03, 0.01], [-1.0, 0.0, 0.0], 0.02),
        ],
        &[([0.0, 0.03, 0.01], [0.0, -1.0, 0.0], 0.03)],
    ];
    for n in 1..=SETS.len() {
        for (kind, read) in [(41.0, true), (43.0, n == 1)] {
            let mut slots = vec![
                (68, Dress::Value(Slot::Double(kind))),
                (136 + 20 * n, Dress::Value(Slot::Dim(0.003))),
                (164 + 20 * n, Dress::Value(Slot::Dim(0.004))),
            ];
            for (k, set) in SETS.iter().take(n).enumerate() {
                slots.push((128 + 20 * k, Dress::Edges(set)));
            }
            let result = decode(dressup_document(CHAMFER, None, &slots));
            if !read {
                assert!(unresolved(&result, OperationFamily::Chamfer));
                assert!(codes(&result).contains(&"feature.dressup-unread".to_owned()));
                continue;
            }
            let chamfer = chamfer(&result);
            assert_eq!(chamfer.sets.len(), n);
            for (set, stored) in chamfer.sets.iter().zip(SETS) {
                assert_eq!(listed_edges(&set.edges).unwrap().len(), stored.len());
                let first = match set.size.as_ref().unwrap() {
                    ChamferSize::Distance(distance) => Some(distance),
                    ChamferSize::Distances { first, .. } => first.as_ref(),
                    other => panic!("expected a setback, found {other:?}"),
                };
                assert!(near(mm(first), 3.0));
            }
        }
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
    // The feature continues along the edges that are tangent to a spline.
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
fn disagreeing_hole_2d_bores_state_no_diameter() {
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
    for (after, id) in [(96, 400_u32), (208, 401), (236, 402)] {
        body[end + after..end + after + 4].copy_from_slice(&id.to_le_bytes());
    }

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
    assert!(bore(hole(&result)).diameter.is_none());
    assert_one_operand_unread(&result);
}

mod hole_extents;

/// A topology proxy, frame included, that stores the geometry records
/// `records`, each a kind and its values.
fn stored_edges(records: &[(u8, &[f64])]) -> Vec<u8> {
    counted_edges(u32::try_from(records.len()).unwrap(), records)
}

/// The proxy of [`stored_edges`] that states `count` geometry records.
fn counted_edges(count: u32, records: &[(u8, &[f64])]) -> Vec<u8> {
    let mut bytes = vec![0; 24];
    bytes[15..19].copy_from_slice(&count.to_le_bytes());
    for (kind, values) in records {
        bytes.extend_from_slice(match kind {
            16 => &[0x16, 0x66, 0x43, 0x6b, 0x16, 0x3a],
            15 => &[0x92, 0xda, 0x66, 0x66, 0x16, 0x3a],
            _ => &[0x74, 0x0c, 0x54, 0x25, 0x15, 0x3a],
        });
        bytes.extend_from_slice(&[0xce, 0x11, 0x9a, 0x5e, 0x08, 0, 0x36, 0x9b, 0x41, 0x02]);
        bytes.push(*kind);
        for value in *values {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
    }
    bytes
}

/// The bytes of a topology proxy.
type StoredProxy = fn() -> Vec<u8>;

/// The top edges of a plate: a line, the arc tangent to it and the line
/// tangent to the arc, in metres.
const FIRST: (u8, &[f64]) = (3, &[0.0, 0.0, 0.01, 1.0, 0.0, 0.0, 0.0, 0.04]);
const ARC: (u8, &[f64]) = (
    16,
    &[
        0.04,
        0.015,
        0.01,
        0.0,
        0.0,
        1.0,
        0.0,
        -0.015,
        0.0,
        1.0,
        0.0,
        std::f64::consts::FRAC_PI_2,
    ],
);
const LAST: (u8, &[f64]) = (3, &[0.055, 0.015, 0.01, 0.0, 1.0, 0.0, 0.0, 0.03]);
const CIRCLE: (u8, &[f64]) = (
    15,
    &[0.02, 0.02, 0.01, 0.0, 0.0, 1.0, 0.004, 0.0, 0.0, 1.0, 0.0],
);

#[test]
fn a_round_stops_at_its_edges_where_each_arc_end_meets_a_stored_edge() {
    let cases: [(&[StoredProxy], Option<bool>); 8] = [
        // A straight edge does not take the arc of a convex corner.
        (&[|| stored_edges(&[FIRST])], Some(true)),
        (&[|| stored_edges(&[FIRST, LAST])], Some(true)),
        // An arc takes the straight edges that are tangent to it.
        (&[|| stored_edges(&[ARC])], None),
        (&[|| stored_edges(&[FIRST, ARC])], None),
        (&[|| stored_edges(&[FIRST, ARC, LAST])], Some(true)),
        // The sets of one round store the edges together.
        (
            &[
                || stored_edges(&[FIRST]),
                || stored_edges(&[ARC]),
                || stored_edges(&[LAST]),
            ],
            Some(true),
        ),
        (&[|| stored_edges(&[FIRST]), || stored_edges(&[ARC])], None),
        // A closed edge has no end to continue from.
        (&[|| stored_edges(&[CIRCLE])], Some(false)),
    ];
    for (index, (proxies, assumed)) in cases.into_iter().enumerate() {
        let n = proxies.len();
        let mut slots = Vec::new();
        for (k, proxy) in proxies.iter().enumerate() {
            slots.push((72 + 20 * k, Dress::Proxied(*proxy)));
            slots.push((84 + 20 * n + 20 * k, Dress::Value(Slot::Double(1.0))));
            slots.push((96 + 40 * n + 20 * k, Dress::Value(Slot::Dim(0.002))));
        }
        let result = decode(dressup_document(ROUND, None, &slots));
        let fillet = fillet(&result);
        assert_eq!(fillet.sets.len(), n, "{index}");
        for set in &fillet.sets {
            let FilletSet::Edges { edges, .. } = set else {
                panic!("expected an edge set");
            };
            assert_eq!(listed_edges(edges).is_some(), assumed.is_some(), "{index}");
            assert_eq!(
                matches!(edges.picks, Picks::Named(_)),
                assumed.is_none(),
                "{index}"
            );
        }
        let found = codes(&result);
        assert!(!found.contains(&"feature.selection-unread".to_owned()));
        assert_eq!(
            found.contains(&"feature.edge-stop-assumed".to_owned()),
            assumed == Some(true),
            "{index}"
        );
    }
}

#[test]
fn a_round_or_chamfer_that_states_more_edges_than_it_stores_states_no_stop() {
    let proxy = Dress::Proxied(|| counted_edges(2, &[FIRST]));
    let rounded = decode(dressup_document(
        ROUND,
        None,
        &[
            (72, proxy),
            (104, Dress::Value(Slot::Double(1.0))),
            (136, Dress::Value(Slot::Dim(0.002))),
        ],
    ));
    let FilletSet::Edges { edges, .. } = &fillet(&rounded).sets[0] else {
        panic!("expected an edge set");
    };
    assert!(matches!(edges.picks, Picks::Named(_)));
    let chamfered = decode(dressup_document(
        CHAMFER,
        None,
        &[
            (68, Dress::Value(Slot::Double(41.0))),
            (128, proxy),
            (156, Dress::Value(Slot::Dim(0.003))),
        ],
    ));
    assert!(matches!(
        chamfer(&chamfered).sets[0].edges.picks,
        Picks::Named(_)
    ));
    for result in [&rounded, &chamfered] {
        let found = codes(result);
        assert!(found.contains(&"feature.selection-unread".to_owned()));
        assert!(!found.contains(&"feature.edge-stop-assumed".to_owned()));
    }
}

#[test]
fn a_chamfer_stops_at_its_edges() {
    let cases: [StoredProxy; 4] = [
        || stored_edges(&[FIRST, LAST]),
        || stored_edges(&[ARC]),
        || stored_edges(&[ARC, LAST]),
        || stored_edges(&[LAST, ARC, FIRST]),
    ];
    for proxy in cases {
        let result = decode(dressup_document(
            CHAMFER,
            None,
            &[
                (68, Dress::Value(Slot::Double(41.0))),
                (128, Dress::Proxied(proxy)),
                (156, Dress::Value(Slot::Dim(0.003))),
            ],
        ));
        let edges = &chamfer(&result).sets[0].edges;
        assert!(listed_edges(edges).is_some());
        assert!(!codes(&result).contains(&"feature.edge-stop-assumed".to_owned()));
    }
}

#[test]
fn malformed_dressup_feature_marks_unstated_members() {
    use crate::test_support::{feature_with_groups, part_body, DRESSUP_CLASSES};
    let result = decode(feature_with_groups(
        part_body("JMHoleFunction"),
        Vec::new(),
        &DRESSUP_CLASSES,
    ));
    assert!(codes(&result).contains(&"feature.dressup-unread".to_owned()));
    assert_eq!(
        result.ir().design.features[0].unstated,
        Some(cadmpeg_ir::topology::Unstated::Members)
    );
}

#[test]
fn hole_keeps_readable_positions_when_one_position_is_non_finite() {
    let result = hole_with(
        props(0, 0.005),
        13.0,
        3.0,
        &[[0.002, 0.003], [f64::NAN, 0.001]],
        &[],
    );
    let h = hole(&result);
    let found = points(&result, h);
    assert_eq!(found.len(), 1);
    assert!((found[0][0] - 2.0).abs() < 1.0e-9 && (found[0][1] - 3.0).abs() < 1.0e-9);
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.message.contains("1 hole position(s) are unreadable")));
}
