// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::test_support::design_errors;
use cadmpeg_ir::design::construction::{InputReference, Relation, ScalarDimension, Subject};
use cadmpeg_ir::design::selection::PrincipalEntity;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::scalar::Length;

fn plane(z: f64) -> Dress {
    Dress::Plane {
        point: [0.0, 0.0, z],
        normal: [0.0, 0.0, 1.0],
    }
}

fn between(stored: HoleProps, first: Dress, second: Dress) -> DecodeResult {
    hole_with(
        stored,
        15.0,
        99.0,
        &[[0.002, 0.003]],
        &[(292, first), (320, second)],
    )
}

pub(super) fn placed(hole: &Hole) -> Vec<[f64; 3]> {
    let HolePositions::Placed(points) = &hole.positions else {
        panic!("expected placed positions, found {:?}", hole.positions);
    };
    points
        .iter()
        .map(|point| {
            let at = point.resolved.unwrap().get();
            [at.x, at.y, at.z]
        })
        .collect()
}

fn extent_mm(hole: &Hole) -> f64 {
    match hole.extent.as_ref().unwrap() {
        Limit::Amount(Dimension::Literal(depth)) => depth.get(),
        other => panic!("expected a depth, found {other:?}"),
    }
}

fn drills_z(hole: &Hole) -> f64 {
    Vector3::from(hole.direction.as_ref().unwrap().resolved.unwrap()).z
}

fn end_z(hole: &Hole) -> f64 {
    match hole.extent.as_ref().unwrap() {
        Limit::ToPlane(plane) => plane.resolved.as_ref().unwrap().origin.get().z,
        other => panic!("expected a plane, found {other:?}"),
    }
}

fn assert_unread(result: &DecodeResult) {
    let feature = &result.ir().design.features[0];
    assert!(matches!(
        feature.definition.operation,
        FeatureOperation::Hole(_)
    ));
    assert_eq!(
        feature.unstated,
        Some(cadmpeg_ir::topology::Unstated::Members)
    );
    assert!(codes(result).contains(&"feature.dressup-unread".to_owned()));
}

fn assert_unread_limit(result: &DecodeResult) {
    assert_unread(result);
    let h = hole(result);
    assert_eq!(h.extent, None);
    assert!(near(mm(bore(h).diameter.as_ref()), 4.0));
    assert!(matches!(h.positions, HolePositions::Points { .. }));
    assert_eq!(design_errors(result), Vec::<String>::new());
}

fn assert_unread_thread(result: &DecodeResult) {
    assert_unread(result);
    let h = hole(result);
    assert_eq!(h.thread, None);
    assert_eq!(bore(h).diameter, None);
    assert!(near(extent_mm(h), 9.0));
    assert!(matches!(h.positions, HolePositions::Points { .. }));
    assert!(codes(result).contains(&"feature.thread-unread".to_owned()));
    assert_eq!(design_errors(result), Vec::<String>::new());
}

fn assert_position_links(
    ir: &CadIr,
    hole: &Hole,
    coordinates: &[[f64; 2]],
    distance: &Dimension<Length>,
) {
    let sketch = &ir.design.sketches[0];
    let HolePositions::Placed(positions) = &hole.positions else {
        panic!("expected placed positions");
    };
    assert_eq!(positions.len(), coordinates.len());
    for (position, [u, v]) in positions.iter().zip(coordinates) {
        assert_eq!(position.built_from_value(), None);
        assert!(position.after.is_empty());
        let [projection, offset] = position.inputs.as_slice() else {
            panic!("expected projection and offset inputs");
        };
        for (input, relation) in [
            (projection, Relation::Projection),
            (offset, Relation::Offset),
        ] {
            let role = input.role.as_ref().unwrap();
            assert_eq!(role.subject, Subject::Whole);
            assert_eq!(role.relation, relation);
            let Some(InputReference::Picks(selection)) = &input.reference else {
                panic!("expected a pick reference");
            };
            assert_eq!(selection.at, Anchor::Input);
            let Picks::Named(picks) = &selection.picks else {
                panic!("expected named picks");
            };
            let [pick] = picks.as_slice() else {
                panic!("expected one pick per input");
            };
            assert_eq!(pick.resolved, None);
            if relation == Relation::Projection {
                let PickTarget::SketchEntity(id) = &pick.target else {
                    panic!("expected an individual sketch point");
                };
                let entity = ir
                    .design
                    .sketch_entities
                    .iter()
                    .find(|entity| &entity.id == id)
                    .unwrap();
                assert_eq!(entity.sketch, sketch.id);
                let Some(PlanarCurve::Point(point)) = entity.definition.solved_curve() else {
                    panic!("expected a sketch point");
                };
                assert!(near(point.get().u, *u) && near(point.get().v, *v));
            } else {
                assert_eq!(
                    pick.target,
                    PickTarget::SketchFrame {
                        sketch: sketch.id.clone(),
                        entity: PrincipalEntity::XyPlane,
                    }
                );
            }
        }
        assert_eq!(projection.value, None);
        assert_eq!(
            offset.value,
            Some(ScalarDimension::Length(distance.clone()))
        );
    }
    assert!(!hole.native_options.contains_key("solidedge:hole-profile"));
}

fn assert_linked_positions(result: &DecodeResult, coordinates: &[[f64; 2]], distance: f64) {
    assert_position_links(
        result.ir(),
        hole(result),
        coordinates,
        &Dimension::Literal(Length::new(distance).unwrap()),
    );
    assert!(!codes(result).contains(&"feature.hole-positions-resolved".to_owned()));
}

#[test]
fn finite_both_sides_hole_places_each_start_and_keeps_each_depth() {
    let stored = HoleProps {
        depth: 0.005,
        ..props(0, 0.004)
    };
    let frame = ProfileFrame {
        origin: [0.01, 0.02, 0.03],
        normal: [0.0, -1.0, 0.0],
        x_axis: [1.0, 0.0, 0.0],
    };
    let result = decode(dressup_document(
        HOLE,
        Some((
            &frame,
            &[
                Member2d::Hole([0.002, 0.003]),
                Member2d::Hole([-0.004, 0.001]),
            ],
        )),
        &[
            (96, Dress::Props(stored)),
            (208, Dress::Value(Slot::Double(13.0))),
            (236, Dress::Value(Slot::Double(3.0))),
        ],
    ));
    let h = hole(&result);
    assert_linked_positions(&result, &[[2.0, 3.0], [-4.0, 1.0]], 5.0);
    let start = placed(h);
    assert_eq!(start.len(), 2);
    for (found, expected) in start.iter().zip([[12.0, 15.0, 33.0], [6.0, 15.0, 31.0]]) {
        for (value, expected) in found.iter().zip(expected) {
            assert!(near(*value, expected));
        }
    }
    assert!(near(extent_mm(h), 10.0));
    let direction = Vector3::from(h.direction.as_ref().unwrap().resolved.unwrap());
    assert!(near(direction.y, 1.0));
    assert_eq!(hole_side(&result), Some("both"));
    assert!(!codes(&result).contains(&"feature.hole-side-assumed".to_owned()));
    assert_eq!(design_errors(&result), Vec::<String>::new());
}

#[test]
fn two_point_hole_from_four_to_minus_six_mm_keeps_each_point_link() {
    let result = hole_with(
        props(0, 0.004),
        15.0,
        99.0,
        &[[0.002, 0.003], [-0.004, 0.001]],
        &[(292, plane(0.004)), (320, plane(-0.006))],
    );
    let h = hole(&result);
    assert_linked_positions(&result, &[[2.0, 3.0], [-4.0, 1.0]], 4.0);
    for (found, expected) in placed(h).iter().zip([[2.0, 3.0, 4.0], [-4.0, 1.0, 4.0]]) {
        for (value, expected) in found.iter().zip(expected) {
            assert!(near(*value, expected));
        }
    }
    assert!(near(drills_z(h), -1.0));
    assert!(near(end_z(h), -6.0));
    assert_eq!(design_errors(&result), Vec::<String>::new());
}

#[test]
fn both_sides_hole_keeps_start_and_length_literal_beside_a_named_depth() {
    use crate::test_support::hole_positions::named_depth_document;

    for depth in [0.005, 0.007] {
        for slot in [Slot::Double(depth), Slot::Dim(depth)] {
            let result = decode(named_depth_document(
                HoleProps {
                    depth: 0.004,
                    ..props(0, 0.004)
                },
                &XY,
                &[
                    Member2d::Hole([0.002, 0.003]),
                    Member2d::Hole([-0.004, 0.001]),
                ],
                slot,
            ));
            assert_position_links(
                result.ir(),
                hole(&result),
                &[[2.0, 3.0], [-4.0, 1.0]],
                &Dimension::Literal(Length::new(depth * 1000.0).unwrap()),
            );
            for at in placed(hole(&result)) {
                assert!(near(at[2], depth * 1000.0));
            }
            assert!(near(extent_mm(hole(&result)), depth * 2000.0));
            assert!(codes(&result).contains(&"parameters.link-mismatch".to_owned()));
            assert!(!codes(&result).contains(&"feature.hole-positions-resolved".to_owned()));
            assert_eq!(design_errors(&result), Vec::<String>::new());
        }
    }
}

#[test]
fn start_position_links_follow_member_order_when_the_entity_arena_is_reversed() {
    use crate::test_support::hole_positions::reproject_positions;

    let members = [
        Member2d::Hole([0.002, 0.003]),
        Member2d::Hole([-0.004, 0.001]),
    ];
    let result = hole_with(
        HoleProps {
            depth: 0.005,
            ..props(0, 0.004)
        },
        13.0,
        3.0,
        &[[0.002, 0.003], [-0.004, 0.001]],
        &[],
    );
    let mut ir = result.ir().clone();
    ir.design.sketch_entities.reverse();
    let losses = reproject_positions(&mut ir, &XY, &members);
    let FeatureOperation::Hole(hole) = &ir.design.features[0].definition.operation else {
        panic!("expected a hole");
    };
    assert_position_links(
        &ir,
        hole,
        &[[2.0, 3.0], [-4.0, 1.0]],
        &Dimension::Literal(Length::new(5.0).unwrap()),
    );
    assert!(!losses
        .iter()
        .any(|loss| loss.code.local_code() == "feature.hole-positions-resolved"));
}

#[test]
fn a_missing_individual_point_keeps_resolved_positions_and_the_profile_loss() {
    use crate::test_support::hole_positions::reproject_positions;

    let members = [
        Member2d::Hole([0.002, 0.003]),
        Member2d::Hole([-0.004, 0.001]),
    ];
    let result = hole_with(
        HoleProps {
            depth: 0.005,
            ..props(0, 0.004)
        },
        13.0,
        3.0,
        &[[0.002, 0.003], [-0.004, 0.001]],
        &[],
    );
    let mut ir = result.ir().clone();
    ir.design.sketch_entities.remove(1);
    let losses = reproject_positions(&mut ir, &XY, &members);
    let FeatureOperation::Hole(hole) = &ir.design.features[0].definition.operation else {
        panic!("expected a hole");
    };
    let HolePositions::Placed(positions) = &hole.positions else {
        panic!("expected placed positions");
    };
    assert!(positions
        .iter()
        .all(|position| position.built_from_value().is_some()));
    for (found, expected) in placed(hole).iter().zip([[2.0, 3.0, 5.0], [-4.0, 1.0, 5.0]]) {
        for (value, expected) in found.iter().zip(expected) {
            assert!(near(*value, expected));
        }
    }
    let Some(NativeOption::OrderedSelection(selection)) =
        hole.native_options.get("solidedge:hole-profile")
    else {
        panic!("expected retained profile selection");
    };
    let Picks::Named(picks) = &selection.picks else {
        panic!("expected named picks");
    };
    assert_eq!(picks.as_slice().len(), 1);
    assert_eq!(
        picks.as_slice()[0].target,
        PickTarget::Sketch(ir.design.sketches[0].id.clone())
    );
    assert_eq!(picks.as_slice()[0].resolved, None);
    assert_eq!(
        losses
            .iter()
            .filter(|loss| loss.code.local_code() == "feature.hole-positions-resolved")
            .count(),
        1
    );
    ir.source = None;
    let report = cadmpeg_check::validate::validate_neutral(&ir).unwrap();
    let errors: Vec<_> = report
        .findings
        .iter()
        .filter(|finding| finding.severity >= cadmpeg_ir::report::Severity::Error)
        .map(|finding| &finding.rule)
        .collect();
    assert!(errors.is_empty(), "{errors:?}");
}

#[test]
fn six_mm_both_sides_hole_removes_a_twenty_mm_cylinder() {
    for depth_slot in [None, Some(Slot::Dim(0.01)), Some(Slot::Double(0.01))] {
        let extra: Vec<_> = depth_slot
            .map(|slot| (264, Dress::Value(slot)))
            .into_iter()
            .collect();
        let result = hole_with(
            HoleProps {
                depth: if depth_slot.is_some() { 0.004 } else { 0.01 },
                ..props(0, 0.006)
            },
            13.0,
            3.0,
            &[[0.0, 0.0]],
            &extra,
        );
        let h = hole(&result);
        assert_linked_positions(&result, &[[0.0, 0.0]], 10.0);
        let start_z = placed(h)[0][2];
        let stop_z = start_z + drills_z(h) * extent_mm(h);
        assert!(near(start_z, 10.0));
        assert!(near(stop_z, -10.0));
        let cut_length = start_z.max(stop_z).min(25.0) - start_z.min(stop_z).max(-25.0);
        let radius = mm(bore(h).diameter.as_ref()) / 2.0;
        let removed_volume = std::f64::consts::PI * radius.powi(2) * cut_length;
        let expected_volume = std::f64::consts::PI * 9.0 * 20.0;
        assert!(near(removed_volume, expected_volume));
        let report = cadmpeg_check::validate::validate_neutral(result.ir()).unwrap();
        let rules: Vec<_> = report
            .findings
            .iter()
            .map(|finding| &finding.rule)
            .collect();
        assert!(rules.is_empty(), "{rules:?}");
    }
}

#[test]
fn plain_hole_between_planes_uses_both_planes_in_either_order() {
    for (from, to, sign) in [
        (0.009, -0.016, -1.0),
        (-0.016, 0.009, 1.0),
        (0.0, 0.007, 1.0),
    ] {
        let result = between(props(0, 0.004), plane(from), plane(to));
        let h = hole(&result);
        assert!(near(drills_z(h), sign));
        assert!(near(end_z(h), to * 1000.0));
        if from == 0.0 {
            assert!(matches!(h.positions, HolePositions::Points { .. }));
            assert!(!codes(&result).contains(&"feature.hole-positions-resolved".to_owned()));
        } else {
            assert_linked_positions(&result, &[[2.0, 3.0]], from * 1000.0);
            let at = placed(h)[0];
            assert!(near(at[0], 2.0) && near(at[1], 3.0) && near(at[2], from * 1000.0));
        }
        assert_eq!(design_errors(&result), Vec::<String>::new());
    }
}

#[test]
fn headed_hole_between_planes_starts_on_profile_and_ignores_first_plane() {
    for kind in [1, 2, 3] {
        let stored = HoleProps {
            head_diameter: 0.008,
            head_depth: 0.002,
            sink_degrees: 90.0,
            ..props(kind, 0.004)
        };
        for to in [-0.007, 0.009] {
            for first in [plane(to), Dress::Value(Slot::Empty), Dress::Proxy] {
                let result = between(stored, first, plane(to));
                let h = hole(&result);
                assert!(matches!(h.positions, HolePositions::Points { .. }));
                assert!(near(drills_z(h), to.signum()));
                assert!(near(end_z(h), to * 1000.0));
                assert_eq!(
                    codes(&result).contains(&"feature.hole-extent-assumed".to_owned()),
                    kind == 3
                );
                assert_eq!(design_errors(&result), Vec::<String>::new());
            }
        }
    }
}

#[test]
fn unread_or_nonparallel_hole_limits_and_coincident_plain_limits_are_refused() {
    let bad = [
        Dress::Value(Slot::Empty),
        Dress::Value(Slot::Double(0.01)),
        Dress::Proxy,
        Dress::Plane {
            point: [0.0, 0.0, 0.01],
            normal: [1.0, 0.0, 0.0],
        },
        Dress::Plane {
            point: [0.0, 0.0, 0.01],
            normal: [0.0; 3],
        },
        Dress::Plane {
            point: [f64::NAN, 0.0, 0.01],
            normal: [0.0, 0.0, 1.0],
        },
    ];
    for bad in bad {
        assert_unread_limit(&between(props(0, 0.004), bad, plane(0.02)));
        assert_unread_limit(&between(props(0, 0.004), plane(0.0), bad));
    }
    assert_unread_limit(&between(props(0, 0.004), plane(0.01), plane(0.01)));
    for kind in [1, 2] {
        let stored = HoleProps {
            head_diameter: 0.008,
            head_depth: 0.002,
            sink_degrees: 90.0,
            ..props(kind, 0.004)
        };
        assert_unread_limit(&between(stored, plane(0.01), plane(0.0)));
    }
}

#[test]
fn one_sided_holes_keep_sketch_links_direction_and_stored_depth() {
    for (side, sign) in [(1.0, -1.0), (2.0, 1.0)] {
        let result = hole_with(
            HoleProps {
                depth: 0.005,
                ..props(0, 0.004)
            },
            13.0,
            side,
            &[[0.002, 0.003]],
            &[],
        );
        let h = hole(&result);
        assert!(matches!(h.positions, HolePositions::Points { .. }));
        assert!(near(drills_z(h), sign));
        assert!(near(extent_mm(h), 5.0));
        assert_eq!(hole_side(&result), None);
        assert!(!codes(&result).contains(&"feature.hole-positions-resolved".to_owned()));
    }
}

#[test]
fn headed_side_three_holes_retain_the_stored_extent() {
    for kind in [1, 2] {
        let result = hole_with(
            HoleProps {
                depth: 0.005,
                head_diameter: 0.008,
                head_depth: 0.002,
                sink_degrees: 90.0,
                ..props(kind, 0.004)
            },
            13.0,
            3.0,
            &[[0.0, 0.0]],
            &[],
        );
        assert!(near(extent_mm(hole(&result)), 5.0));
        assert!(codes(&result).contains(&"feature.hole-side-assumed".to_owned()));
    }
}

fn threaded_bore() -> HoleProps {
    HoleProps {
        depth: 0.009,
        thread_depth: 6.0,
        thread: Some((6.647, 6.350, "M8")),
        tap_drill: Some((8.0, 6.8)),
        ..props(0, 0.008)
    }
}

fn thread_mm(hole: &Hole) -> Option<f64> {
    match &hole.thread.as_ref().unwrap().length {
        Some(ThreadLength::Blind(Dimension::Literal(depth))) => Some(depth.get()),
        None => None,
        other => panic!("expected a blind thread length, found {other:?}"),
    }
}

#[test]
fn type_zero_thread_uses_tap_drill_nominal_and_minor_diameters() {
    let result = hole_with(threaded_bore(), 13.0, 1.0, &[[0.0, 0.0]], &[]);
    let h = hole(&result);
    assert!(near(mm(bore(h).diameter.as_ref()), 6.8));
    let thread = h.thread.as_ref().unwrap();
    assert!(near(mm(thread.major_diameter.as_ref()), 8.0));
    assert!(near(mm(thread.minor_diameter.as_ref()), 6.647));
    assert_eq!(thread_mm(h), Some(6.0));
    assert!(codes(&result).contains(&"feature.hole-thread-assumed".to_owned()));
    assert_eq!(design_errors(&result), Vec::<String>::new());
}

#[test]
fn type_zero_thread_requires_matching_nominal_and_valid_tap_drill() {
    let result = hole_with(
        HoleProps {
            diameter: 0.005,
            ..threaded_bore()
        },
        13.0,
        1.0,
        &[[0.0, 0.0]],
        &[],
    );
    assert!(near(mm(bore(hole(&result)).diameter.as_ref()), 5.0));
    assert_eq!(hole(&result).thread, None);
    for drill in [0.0, -1.0, 8.0, 9.0, f64::NAN, f64::INFINITY] {
        let stored = HoleProps {
            tap_drill: Some((8.0, drill)),
            ..threaded_bore()
        };
        assert_unread_thread(&hole_with(stored, 13.0, 1.0, &[[0.0, 0.0]], &[]));
    }
}

#[test]
fn thread_length_between_planes_counts_from_profile_plane() {
    for (from, to, expected) in [
        (0.009, -0.016, Some(15.0)),
        (-0.016, 0.009, Some(22.0)),
        (0.009, 0.016, None),
    ] {
        let result = between(threaded_bore(), plane(from), plane(to));
        assert_eq!(thread_mm(hole(&result)), expected);
        if expected.is_none() {
            assert!(matches!(
                hole(&result).native_options.get("solidedge:thread-depth"),
                Some(NativeOption::Length(Dimension::Literal(depth))) if near(depth.get(), 6.0)
            ));
        }
    }
}

#[test]
fn both_sides_thread_retains_depth_without_a_blind_length() {
    let result = hole_with(threaded_bore(), 13.0, 3.0, &[[0.0, 0.0]], &[]);
    let h = hole(&result);
    assert_linked_positions(&result, &[[0.0, 0.0]], 9.0);
    assert!(near(extent_mm(h), 18.0));
    assert_eq!(thread_mm(h), None);
    assert!(matches!(
        h.native_options.get("solidedge:thread-depth"),
        Some(NativeOption::Length(Dimension::Literal(depth))) if near(depth.get(), 6.0)
    ));
    assert!(codes(&result).contains(&"feature.thread-depth-assumed".to_owned()));
    assert_eq!(design_errors(&result), Vec::<String>::new());
}

fn modified_thread(modify: fn(&mut Vec<u8>)) -> DecodeResult {
    let stored = threaded_bore();
    hole_with(
        stored,
        13.0,
        1.0,
        &[[0.0, 0.0]],
        &[(96, Dress::ModifiedProps(stored, modify))],
    )
}

#[test]
fn truncated_thread_names_mismatched_size_and_absent_drill_are_refused() {
    let edits: [fn(&mut Vec<u8>); 5] = [
        |bytes| {
            bytes.truncate(1073 - 8);
        },
        |bytes| {
            bytes.truncate(bytes.len() - 1);
        },
        |bytes| {
            bytes[1069 - 8..1073 - 8].copy_from_slice(&u32::MAX.to_le_bytes());
        },
        |bytes| {
            bytes[1073 - 8..1073 - 8 + 2].copy_from_slice(&u16::MAX.to_le_bytes());
        },
        |bytes| {
            let third = 1073 - 8 + 4 + 98 + 4 + 2 * 10 + 4 + 2 * 15;
            bytes[third + 4..third + 6].copy_from_slice(&u16::from(b'X').to_le_bytes());
        },
    ];
    for modify in edits {
        assert_unread_thread(&modified_thread(modify));
    }
}

#[test]
fn matching_type_zero_thread_keeps_an_authoritative_profile_bore() {
    use crate::test_support::{
        feature_with_groups, part_body_with_profile, profile_2d_body, profile_body,
        second_member_table, slot_object, Object, EXTENT_CLASSES,
    };
    let mut classes = EXTENT_CLASSES.to_vec();
    classes.extend(["CLSID_JHole2d", "CLSID_JMHolePropData"]);
    let mut body = part_body_with_profile(HOLE, 68, 101);
    let end = body.len() - 72;
    body.resize(end + 268, 0);
    for (after, id) in [(96, 400_u32), (208, 401), (236, 402)] {
        body[end + after..end + after + 4].copy_from_slice(&id.to_le_bytes());
    }
    let mut p2d = profile_2d_body(&[200]);
    p2d.extend(second_member_table(&[200], 1));
    let mut position = vec![0; 48 - 8];
    position[40 - 8..48 - 8].copy_from_slice(&0.0067_f64.to_le_bytes());
    let mut prop = vec![0; 1073 - 8];
    prop[12 - 8..20 - 8].copy_from_slice(&0.008_f64.to_le_bytes());
    prop[1045 - 8..1053 - 8].copy_from_slice(&8.0_f64.to_le_bytes());
    prop[1053 - 8..1061 - 8].copy_from_slice(&6.647_f64.to_le_bytes());
    prop[1069 - 8..1073 - 8].copy_from_slice(&2_u32.to_le_bytes());
    prop.extend("M8".encode_utf16().flat_map(u16::to_le_bytes));
    let objects = vec![
        Object {
            id: 101,
            form: 6,
            flags: 0,
            body: profile_body(&XY, 102, 1),
        },
        Object {
            id: 102,
            form: 7,
            flags: 0,
            body: p2d,
        },
        Object {
            id: 200,
            form: 20,
            flags: 0,
            body: position,
        },
        Object {
            id: 400,
            form: 21,
            flags: 0,
            body: prop,
        },
        slot_object(401, Slot::Double(16.0)).unwrap(),
        slot_object(402, Slot::Double(1.0)).unwrap(),
    ];
    let result = decode(feature_with_groups(body, objects, &classes));
    let h = hole(&result);
    assert!(near(mm(bore(h).diameter.as_ref()), 6.7));
    assert!(near(
        mm(h.thread.as_ref().unwrap().major_diameter.as_ref()),
        8.0
    ));
    assert!(!codes(&result).contains(&"feature.dressup-unread".to_owned()));
}
