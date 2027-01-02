// SPDX-License-Identifier: Apache-2.0
use std::f64::consts::PI;
use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::design::construction::{
    kinds, AnyConstruction, Construction, ConstructionInput, InputReference, Relation,
    ScalarDimension, Subject,
};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::datum::DatumElement;
use cadmpeg_ir::design::selection::{PickTarget, Picks, PrincipalEntity};
use cadmpeg_ir::math::Vector3;

use crate::layout::reference_plane_parent_slots as slots;
use crate::loss::SolidEdgeLossCode;
use crate::test_support;
use crate::test_support::{PlanePart, ProfileFrame};
use crate::SolidEdgeCodec;

const EPS_VALUE: f64 = 1e-9;

struct Decoded {
    plane: Construction<kinds::Plane>,
    options: usize,
    native_options: cadmpeg_ir::design::options::NativeOptions,
    losses: Vec<cadmpeg_ir::report::loss::LossNote>,
}

fn decode_plane(parts: &[(u32, PlanePart)], id: u32) -> Decoded {
    decode_plane_with_tolerance(parts, id, None)
}

fn decode_plane_with_tolerance(
    parts: &[(u32, PlanePart)],
    id: u32,
    linear_mm: Option<f64>,
) -> Decoded {
    let result = SolidEdgeCodec
        .decode(
            &mut Cursor::new(test_support::driven_planes_document(parts)),
            &DecodeOptions::default(),
        )
        .unwrap();
    let mut ir = result.ir().clone();
    ir.source = None;
    if let Some(linear_mm) = linear_mm {
        ir.tolerances.linear = cadmpeg_ir::scalar::PositiveLength::new(linear_mm).unwrap();
    }
    let report = cadmpeg_check::validate::validate_neutral(&ir).unwrap();
    let bad: Vec<_> = report
        .findings
        .iter()
        .filter(|finding| {
            finding.severity >= cadmpeg_ir::report::Severity::Error
                || finding.rule.as_str() == "design.construction-misses-input"
        })
        .collect();
    assert!(bad.is_empty(), "{bad:?}");
    let feature = ir
        .design
        .features
        .iter()
        .find(|feature| feature.id == crate::feature_list::feature_id(id))
        .unwrap();
    let FeatureOperation::Datum(datum) = &feature.definition.operation else {
        panic!("expected datum")
    };
    let DatumElement::Plane(plane) = &datum.element else {
        panic!("expected plane")
    };
    Decoded {
        plane: plane.clone(),
        options: datum.native_options.len(),
        native_options: datum.native_options.clone(),
        losses: result.report().losses.clone(),
    }
}

impl Decoded {
    fn charges(&self, code: SolidEdgeLossCode) -> bool {
        self.losses
            .iter()
            .any(|loss| loss.code == code.note("").code)
    }

    fn assert_follows(&self) {
        assert!(self.options >= 4);
        assert!(self.charges(SolidEdgeLossCode::FeaturePlaneOriginAssumed));
        assert!(!self.charges(SolidEdgeLossCode::FeaturePlaneConstructionAssumed));
        assert!(!self.charges(SolidEdgeLossCode::FeaturePlaneUnread));
    }

    fn assert_stays(&self) {
        assert!(self.plane.inputs.is_empty());
        assert!(self.plane.resolved.is_some());
        assert!(self.charges(SolidEdgeLossCode::FeaturePlaneConstructionAssumed));
        assert!(!self.charges(SolidEdgeLossCode::FeaturePlaneOriginAssumed));
    }
}

fn role(input: &ConstructionInput) -> (Subject, &Relation) {
    let role = input.role.as_ref().unwrap();
    (role.subject, &role.relation)
}

fn target(input: &ConstructionInput) -> &PickTarget {
    let Some(InputReference::Picks(selection)) = &input.reference else {
        panic!("expected picks")
    };
    let Picks::Named(picks) = &selection.picks else {
        panic!("expected named picks")
    };
    &picks.as_slice()[0].target
}

fn principal(entity: PrincipalEntity) -> PickTarget {
    PickTarget::Principal {
        entity,
        container: None,
    }
}

fn distance(input: &ConstructionInput) -> f64 {
    let Some(ScalarDimension::Length(Dimension::Literal(length))) = &input.value else {
        panic!("expected a length")
    };
    length.get()
}

fn measured(kind: f64, value: f64, side: f64) -> Vec<(u32, PlanePart)> {
    vec![
        (10, PlanePart::Double(kind)),
        (11, PlanePart::Dimension(value)),
        (12, PlanePart::Double(side)),
    ]
}

fn plane(
    point: [f64; 3],
    normal: [f64; 3],
    x_axis: [f64; 3],
    parent: u32,
    more: &[(usize, u32)],
) -> PlanePart {
    let mut all = vec![(slots::KIND, 10), (slots::FIRST_PARENT, parent)];
    all.extend_from_slice(more);
    PlanePart::Plane {
        point,
        normal,
        x_axis,
        slots: all,
    }
}

const MEASURED: [(usize, u32); 2] = [(slots::MEASURE, 11), (slots::SIDE, 12)];
const X: [f64; 3] = [1.0, 0.0, 0.0];
const Z: [f64; 3] = [0.0, 0.0, 1.0];
const BACK: [f64; 3] = [0.0, -1.0, 0.0];

#[test]
fn a_parallel_plane_states_its_parent_and_twelve_mm_offset_or_keeps_the_frame() {
    for (stored_z_m, agrees) in [(0.012, true), (0.015, false)] {
        let mut parts = measured(11.0, 0.012, 2.0);
        parts.push((20, plane([0.0, 0.0, stored_z_m], Z, X, 1, &MEASURED)));
        let decoded = decode_plane(&parts, 20);
        if agrees {
            decoded.assert_follows();
            let [offset] = decoded.plane.inputs.as_slice() else {
                panic!("expected one offset input")
            };
            assert_eq!(role(offset), (Subject::Whole, &Relation::Offset));
            assert_eq!(target(offset), &principal(PrincipalEntity::XyPlane));
            assert!((distance(offset) - 12.0).abs() < EPS_VALUE);
        } else {
            decoded.assert_stays();
        }
        let resolved = decoded.plane.resolved.unwrap();
        let origin = resolved.origin.get();
        assert!((origin.z - stored_z_m * 1000.0).abs() < EPS_VALUE);
        assert!(origin.x.abs() < EPS_VALUE && origin.y.abs() < EPS_VALUE);
        assert_eq!(Vector3::from(resolved.normal), Vector3::new(0.0, 0.0, 1.0));
        assert_eq!(Vector3::from(resolved.x_axis), Vector3::new(1.0, 0.0, 0.0));
    }
}

#[test]
fn a_plane_on_a_face_takes_its_x_axis_from_the_edge() {
    for (sense, direction, reversed) in [(3.0, X, false), (4.0, [-1.0, 0.0, 0.0], true)] {
        let mut parts = measured(11.0, 0.002, 1.0);
        parts.extend([
            (13, PlanePart::Double(sense)),
            (14, PlanePart::Face([0.0, 0.0, 0.01], Z)),
            (15, PlanePart::Edge([0.0, 0.0, 0.01], direction)),
        ]);
        let mut more = MEASURED.to_vec();
        more.extend([(slots::EDGE, 15), (slots::EDGE_SENSE, 13)]);
        parts.push((20, plane([0.003, 0.0, 0.008], Z, X, 14, &more)));
        let decoded = decode_plane(&parts, 20);
        decoded.assert_follows();
        let [offset, edge] = decoded.plane.inputs.as_slice() else {
            panic!("expected two inputs")
        };
        assert_eq!(role(offset), (Subject::Whole, &Relation::Offset));
        assert!((distance(offset) + 2.0).abs() < EPS_VALUE);
        assert_eq!(target(offset), &PickTarget::Native { within: None });
        assert_eq!(role(edge), (Subject::XAxis, &Relation::Parallel));
        assert_eq!(edge.reversed, Some(reversed));
    }
}

#[test]
fn a_second_parent_directs_the_x_axis_of_a_parallel_plane() {
    for (sense, x_axis, reversed) in [(3.0, [0.0, 1.0, 0.0], false), (4.0, [0.0, -1.0, 0.0], true)]
    {
        let parts = [
            (10, PlanePart::Double(11.0)),
            (13, PlanePart::Double(sense)),
            (14, PlanePart::Face([0.0, 0.0, 0.01], Z)),
            (
                20,
                plane(
                    [0.0, 0.0, 0.01],
                    Z,
                    x_axis,
                    14,
                    &[(slots::SECOND_PARENT, 2), (slots::EDGE_SENSE, 13)],
                ),
            ),
        ];
        let decoded = decode_plane(&parts, 20);
        decoded.assert_follows();
        let [whole, axis] = decoded.plane.inputs.as_slice() else {
            panic!("expected two inputs")
        };
        assert_eq!(role(whole), (Subject::Whole, &Relation::Coincident));
        assert_eq!(role(axis), (Subject::XAxis, &Relation::Parallel));
        assert_eq!(axis.reversed, Some(reversed));
        let Some(InputReference::Built(built)) = &axis.reference else {
            panic!("expected a nested construction")
        };
        let AnyConstruction::Axis(line) = built.as_ref() else {
            panic!("expected an axis")
        };
        assert!(line
            .inputs
            .iter()
            .all(|input| role(input) == (Subject::Whole, &Relation::Coincident)));
        assert_eq!(
            target(&line.inputs[1]),
            &principal(PrincipalEntity::YzPlane)
        );
    }
}

#[test]
fn a_plane_without_a_distance_coincides_with_an_earlier_datum() {
    let mut parts = measured(11.0, 0.01, 2.0);
    parts.push((20, plane([0.0, 0.0, 0.01], Z, X, 1, &MEASURED)));
    parts.push((21, plane([0.0, 0.0, 0.01], Z, X, 20, &[])));
    let decoded = decode_plane(&parts, 21);
    decoded.assert_follows();
    let [input] = decoded.plane.inputs.as_slice() else {
        panic!("expected one input")
    };
    assert_eq!(role(input), (Subject::Whole, &Relation::Coincident));
    assert_eq!(
        target(input),
        &PickTarget::Datum {
            feature: crate::feature_list::feature_id(20),
            part: None
        }
    );
}

#[test]
fn a_plane_whose_parent_comes_later_stays_at_its_stored_position() {
    let parts = [
        (10, PlanePart::Double(11.0)),
        (20, plane([0.0; 3], Z, X, 21, &[])),
        (21, plane([0.0; 3], Z, X, 1, &[])),
    ];
    let decoded = decode_plane(&parts, 20);
    assert!(decoded.plane.inputs.is_empty());
    assert!(decoded.charges(SolidEdgeLossCode::FeaturePlaneConstructionAssumed));
}

#[test]
fn a_plane_through_a_key_point_is_parallel_to_its_parent() {
    let parts = [
        (10, PlanePart::Double(11.0)),
        (16, PlanePart::Vertex([0.004, 0.006, 0.001])),
        (
            20,
            plane([0.0, 0.006, 0.0], BACK, X, 3, &[(slots::KEY_POINT, 16)]),
        ),
    ];
    let decoded = decode_plane(&parts, 20);
    decoded.assert_follows();
    let [parallel, point] = decoded.plane.inputs.as_slice() else {
        panic!("expected two inputs")
    };
    assert_eq!(role(parallel), (Subject::Whole, &Relation::Parallel));
    assert_eq!(parallel.reversed, Some(true));
    assert_eq!(target(parallel), &principal(PrincipalEntity::XzPlane));
    assert_eq!(role(point), (Subject::Whole, &Relation::Coincident));
    assert_eq!(target(point), &PickTarget::Native { within: None });
}

#[test]
fn an_angled_plane_turns_about_the_line_of_its_parents() {
    let angle = PI / 6.0;
    let mut parts = measured(12.0, angle, 2.0);
    parts.push((13, PlanePart::Double(3.0)));
    let mut more = MEASURED.to_vec();
    more.extend([(slots::SECOND_PARENT, 2), (slots::EDGE_SENSE, 13)]);
    parts.push((
        20,
        plane([0.0; 3], [angle.sin(), -angle.cos(), 0.0], Z, 3, &more),
    ));
    let decoded = decode_plane(&parts, 20);
    decoded.assert_follows();
    let [line, turn] = decoded.plane.inputs.as_slice() else {
        panic!("expected two inputs")
    };
    assert_eq!(role(line), (Subject::Whole, &Relation::Coincident));
    let Some(InputReference::Built(built)) = &line.reference else {
        panic!("expected a nested construction")
    };
    let AnyConstruction::Axis(axis) = built.as_ref() else {
        panic!("expected an axis")
    };
    assert_eq!(
        target(&axis.inputs[0]),
        &principal(PrincipalEntity::XzPlane)
    );
    assert_eq!(
        target(&axis.inputs[1]),
        &principal(PrincipalEntity::YzPlane)
    );
    let direction = Vector3::from(axis.resolved.as_ref().unwrap().direction);
    assert!((direction - Vector3::new(0.0, 0.0, 1.0)).norm() < EPS_VALUE);
    assert_eq!(role(turn), (Subject::Whole, &Relation::Angle));
    assert_eq!(target(turn), &principal(PrincipalEntity::XzPlane));
    let Some(ScalarDimension::Angle(Dimension::Literal(stated))) = &turn.value else {
        panic!("expected an angle")
    };
    assert!((stated.get() - (angle - PI)).abs() < EPS_VALUE);
}

#[test]
fn a_construction_that_does_not_give_the_stored_plane_stays_native() {
    for (kind, z, side, second) in [
        (11.0, 0.01, 1.0, 0),
        (11.0, 0.02, 2.0, 0),
        (11.0, 0.01, 3.0, 0),
        (13.0, 0.01, 2.0, 0),
        (11.0, 0.01, 2.0, 2),
    ] {
        let mut parts = measured(kind, 0.01, side);
        let mut all = MEASURED.to_vec();
        all.push((slots::SECOND_PARENT, second));
        parts.push((20, plane([0.0, 0.0, z], Z, X, 1, &all)));
        decode_plane(&parts, 20).assert_stays();
    }
}

fn angled_about_edge(side: f64, z: f64, sense: f64, x_axis: f64) -> Vec<(u32, PlanePart)> {
    let angle = PI / 6.0;
    let mut parts = measured(12.0, angle, side);
    parts.extend([
        (13, PlanePart::Double(sense)),
        (14, PlanePart::Face([0.0, 0.0, 0.07], Z)),
        (15, PlanePart::Edge([0.0, 0.0, 0.07], X)),
    ]);
    let mut more = MEASURED.to_vec();
    more.extend([(slots::EDGE, 15), (slots::EDGE_SENSE, 13)]);
    parts.push((
        20,
        plane(
            [0.017, 0.012 * angle.cos(), 0.07 + z * 0.012 * angle.sin()],
            [0.0, -z * angle.sin(), angle.cos()],
            [x_axis, 0.0, 0.0],
            14,
            &more,
        ),
    ));
    parts
}

#[test]
fn a_plane_at_an_angle_to_a_face_turns_about_its_edge() {
    for (side, z, sense, x_axis) in [
        (2.0, 1.0, 3.0, 1.0),
        (2.0, 1.0, 4.0, -1.0),
        (1.0, -1.0, 3.0, 1.0),
        (1.0, -1.0, 4.0, -1.0),
    ] {
        let decoded = decode_plane(&angled_about_edge(side, z, sense, x_axis), 20);
        decoded.assert_follows();
        let [edge, turn, axis] = decoded.plane.inputs.as_slice() else {
            panic!("expected three inputs")
        };
        assert_eq!(role(edge), (Subject::Whole, &Relation::Coincident));
        let Some(InputReference::Built(built)) = &edge.reference else {
            panic!("expected a nested construction")
        };
        let AnyConstruction::Axis(line) = built.as_ref() else {
            panic!("expected an axis")
        };
        let direction = Vector3::from(line.resolved.as_ref().unwrap().direction);
        assert!((direction - Vector3::new(1.0, 0.0, 0.0)).norm() < EPS_VALUE);
        assert_eq!(role(turn), (Subject::Whole, &Relation::Angle));
        let Some(ScalarDimension::Angle(Dimension::Literal(stated))) = &turn.value else {
            panic!("expected an angle")
        };
        assert!((stated.get() - z * PI / 6.0).abs() < EPS_VALUE);
        assert_eq!(role(axis), (Subject::XAxis, &Relation::Parallel));
        assert_eq!(axis.reversed, Some(sense == 4.0));
    }
}

#[test]
fn an_angled_plane_on_the_other_side_of_its_stored_point_stays() {
    decode_plane(&angled_about_edge(1.0, 1.0, 3.0, 1.0), 20).assert_stays();
}

fn through_three_points(order: [u32; 3]) -> Vec<(u32, PlanePart)> {
    vec![
        (10, PlanePart::Double(18.0)),
        (12, PlanePart::Double(2.0)),
        (14, PlanePart::Vertex([0.01, 0.0, 0.0])),
        (15, PlanePart::Vertex([0.01, 0.02, 0.0])),
        (16, PlanePart::Vertex([0.01, 0.0, 0.03])),
        (
            20,
            plane(
                [0.01, 0.0, 0.0],
                X,
                [0.0, 1.0, 0.0],
                order[0],
                &[
                    (slots::SECOND_PARENT, order[1]),
                    (slots::EDGE, order[2]),
                    (slots::SIDE, 12),
                ],
            ),
        ),
    ]
}

#[test]
fn a_plane_through_three_points_states_its_whole_placement() {
    let decoded = decode_plane(&through_three_points([14, 15, 16]), 20);
    assert!(decoded.options >= 4);
    assert!(!decoded.charges(SolidEdgeLossCode::FeaturePlaneOriginAssumed));
    assert!(!decoded.charges(SolidEdgeLossCode::FeaturePlaneConstructionAssumed));
    let [first, second, third, origin, axis] = decoded.plane.inputs.as_slice() else {
        panic!("expected five inputs")
    };
    for point in [first, second, third] {
        assert_eq!(role(point), (Subject::Whole, &Relation::Coincident));
    }
    assert_eq!(role(origin), (Subject::Origin, &Relation::Coincident));
    assert_eq!(role(axis), (Subject::XAxis, &Relation::Parallel));
}

#[test]
fn three_points_in_another_order_do_not_give_the_stored_plane() {
    decode_plane(&through_three_points([14, 16, 15]), 20).assert_stays();
}

#[test]
fn a_plane_normal_to_an_arc_points_away_from_it_at_each_end() {
    assert_normal_to_arc(false);
}

#[test]
fn a_plane_normal_to_a_projected_arc_points_away_from_it_at_each_end() {
    assert_normal_to_arc(true);
}

/// The arc is free, or a projection of an element of another document.
fn assert_normal_to_arc(projected: bool) {
    for (end, point, normal, x_axis, ratio) in [
        (14.0, [0.008, 0.0, 0.07], BACK, [-1.0, 0.0, 0.0], 0.0),
        (
            15.0,
            [0.0, 0.008, 0.07],
            [-1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            1.0,
        ),
    ] {
        let frame = ProfileFrame {
            origin: [0.0, 0.0, 0.07],
            normal: Z,
            x_axis: X,
        };
        let members = if projected { vec![32, 33] } else { vec![32] };
        let mut parts = vec![
            (10, PlanePart::Double(13.0)),
            (11, PlanePart::Double(end)),
            (30, PlanePart::Profile(frame, 31)),
            (31, PlanePart::ProfileList(members)),
            (32, PlanePart::Arc(0.008, 0.0, PI / 2.0)),
            (
                20,
                plane(
                    point,
                    normal,
                    x_axis,
                    30,
                    &[
                        (slots::SECOND_PARENT, 1),
                        (slots::EDGE, 30),
                        (slots::MEASURE, 11),
                    ],
                ),
            ),
        ];
        if projected {
            parts.push((
                33,
                PlanePart::Projection {
                    source: 40,
                    result: 32,
                },
            ));
            parts.push((40, PlanePart::ExternalSource));
        }
        let decoded = decode_plane(&parts, 20);
        decoded.assert_follows();
        assert_eq!(
            decoded.charges(SolidEdgeLossCode::SketchExternalProjectionUnchecked),
            projected
        );
        let [on, across, origin] = decoded.plane.inputs.as_slice() else {
            panic!("expected three inputs")
        };
        assert_eq!(role(on), (Subject::Whole, &Relation::AtParameter));
        assert_eq!(role(across), (Subject::Whole, &Relation::Perpendicular));
        assert_eq!(across.reversed, Some(ratio == 0.0));
        assert_eq!(role(origin), (Subject::Origin, &Relation::AtParameter));
        assert!(matches!(target(across), PickTarget::SketchEntity(_)));
        let Some(ScalarDimension::Ratio(Dimension::Literal(stated))) = &on.value else {
            panic!("expected a ratio")
        };
        assert!((stated.get() - ratio).abs() < EPS_VALUE);
    }
}

fn set_slot(parts: &mut [(u32, PlanePart)], after: usize, target: u32) {
    let (_, PlanePart::Plane { slots, .. }) = parts.iter_mut().find(|(id, _)| *id == 20).unwrap()
    else {
        panic!("expected plane")
    };
    slots.retain(|(offset, _)| *offset != after);
    slots.push((after, target));
}

#[test]
fn parallel_parent_refusals_keep_the_stored_frame() {
    for case in 0..10 {
        let mut parts = measured(11.0, 0.01, 2.0);
        parts.extend([
            (13, PlanePart::Double(3.0)),
            (14, PlanePart::Face([0.0; 3], Z)),
            (15, PlanePart::Edge([0.0; 3], X)),
            (16, PlanePart::Vertex([0.0, 0.0, 0.01])),
            (20, plane([0.0, 0.0, 0.01], Z, X, 14, &MEASURED)),
        ]);
        match case {
            0 => set_slot(&mut parts, slots::FIRST_PARENT, 999),
            1 => set_slot(&mut parts, slots::FIRST_PARENT, 15),
            2 => set_slot(&mut parts, slots::KEY_POINT, 16),
            3 => {
                set_slot(&mut parts, slots::KEY_POINT, 15);
                set_slot(&mut parts, slots::MEASURE, 0);
            }
            4 => {
                set_slot(&mut parts, slots::SECOND_PARENT, 2);
                set_slot(&mut parts, slots::EDGE, 15);
            }
            5 => {
                set_slot(&mut parts, slots::EDGE, 16);
                set_slot(&mut parts, slots::EDGE_SENSE, 13);
            }
            6 => {
                parts.push((17, PlanePart::Double(5.0)));
                set_slot(&mut parts, slots::EDGE, 15);
                set_slot(&mut parts, slots::EDGE_SENSE, 17);
            }
            7 => {
                parts.push((17, PlanePart::Double(4.0)));
                set_slot(&mut parts, slots::EDGE, 15);
                set_slot(&mut parts, slots::EDGE_SENSE, 17);
            }
            8 => {
                set_slot(&mut parts, slots::SECOND_PARENT, 1);
                set_slot(&mut parts, slots::EDGE_SENSE, 13);
            }
            9 => set_slot(&mut parts, slots::MEASURE, 999),
            _ => panic!("unexpected case"),
        }
        let decoded = decode_plane(&parts, 20);
        decoded.assert_stays();
        assert!((decoded.plane.resolved.unwrap().origin.get().z - 10.0).abs() < EPS_VALUE);
    }
}

#[test]
fn angled_parent_refusals_keep_the_stored_frame() {
    for case in 0..9 {
        let mut parts = angled_about_edge(2.0, 1.0, 3.0, 1.0);
        match case {
            0 => set_slot(&mut parts, slots::KEY_POINT, 15),
            1 => set_slot(&mut parts, slots::SECOND_PARENT, 1),
            2 => set_slot(&mut parts, slots::FIRST_PARENT, 1),
            3 => {
                parts.push((16, PlanePart::Edge([0.0; 3], X)));
                set_slot(&mut parts, slots::EDGE, 16);
            }
            4 => {
                parts.push((16, PlanePart::Edge([0.0, 0.0, 0.07], Z)));
                set_slot(&mut parts, slots::EDGE, 16);
            }
            5..=7 => {
                let angle = [0.0, PI, f64::NAN][case - 5];
                parts.push((16, PlanePart::Dimension(angle)));
                set_slot(&mut parts, slots::MEASURE, 16);
            }
            8 => set_slot(&mut parts, slots::EDGE_SENSE, 0),
            _ => panic!("unexpected case"),
        }
        decode_plane(&parts, 20).assert_stays();
    }
    for (side, sense, second) in [(1.0, 3.0, 2), (2.0, 4.0, 2), (2.0, 3.0, 1)] {
        let mut parts = measured(12.0, PI / 6.0, side);
        parts.extend([
            (13, PlanePart::Double(sense)),
            (
                20,
                plane(
                    [0.0; 3],
                    Z,
                    X,
                    1,
                    &[
                        (slots::SECOND_PARENT, second),
                        (slots::MEASURE, 11),
                        (slots::SIDE, 12),
                        (slots::EDGE_SENSE, 13),
                    ],
                ),
            ),
        ]);
        decode_plane(&parts, 20).assert_stays();
    }
}

#[test]
fn three_point_refusals_keep_the_stored_frame() {
    for case in 0..8 {
        let mut parts = through_three_points([14, 15, 16]);
        match case {
            0 => set_slot(&mut parts, slots::SECOND_PARENT, 14),
            1 => {
                parts.push((17, PlanePart::Vertex([0.01, 0.04, 0.0])));
                set_slot(&mut parts, slots::EDGE, 17);
            }
            2 => set_slot(&mut parts, slots::SIDE, 0),
            3 => set_slot(&mut parts, slots::MEASURE, 12),
            4 => set_slot(&mut parts, slots::EDGE_SENSE, 12),
            5 => set_slot(&mut parts, slots::KEY_POINT, 14),
            6 | 7 => {
                let (_, PlanePart::Plane { point, x_axis, .. }) = parts.last_mut().unwrap() else {
                    panic!("expected plane")
                };
                if case == 6 {
                    point[1] = 0.001;
                } else {
                    *x_axis = Z;
                }
            }
            _ => panic!("unexpected case"),
        }
        decode_plane(&parts, 20).assert_stays();
    }
}

fn arc_normal_parts() -> Vec<(u32, PlanePart)> {
    vec![
        (10, PlanePart::Double(13.0)),
        (11, PlanePart::Double(14.0)),
        (
            30,
            PlanePart::Profile(
                ProfileFrame {
                    origin: [0.0; 3],
                    normal: Z,
                    x_axis: X,
                },
                31,
            ),
        ),
        (31, PlanePart::ProfileList(vec![32])),
        (32, PlanePart::Arc(0.008, 0.0, PI / 2.0)),
        (
            20,
            plane(
                [0.008, 0.0, 0.0],
                BACK,
                [-1.0, 0.0, 0.0],
                30,
                &[
                    (slots::SECOND_PARENT, 1),
                    (slots::EDGE, 30),
                    (slots::MEASURE, 11),
                ],
            ),
        ),
    ]
}

#[test]
fn arc_parent_refusals_keep_the_stored_frame() {
    for case in 0..10 {
        let mut parts = arc_normal_parts();
        match case {
            0 => set_slot(&mut parts, slots::EDGE, 1),
            1 => set_slot(&mut parts, slots::SIDE, 11),
            2 => set_slot(&mut parts, slots::KEY_POINT, 1),
            3 => {
                parts.push((12, PlanePart::Double(16.0)));
                set_slot(&mut parts, slots::MEASURE, 12);
            }
            4 | 5 => {
                let (_, PlanePart::Plane { point, normal, .. }) = parts.last_mut().unwrap() else {
                    panic!("expected plane")
                };
                if case == 4 {
                    point[0] = 0.007;
                } else {
                    *normal = [0.0, 1.0, 0.0];
                }
            }
            6 => {
                let (_, list) = parts.iter_mut().find(|(id, _)| *id == 31).unwrap();
                *list = PlanePart::ProfileList(vec![32, 33]);
                parts.push((33, PlanePart::Arc(0.004, 0.0, PI / 2.0)));
            }
            7 => parts.swap(2, 5),
            8 => set_slot(&mut parts, slots::SECOND_PARENT, 32),
            9 => {
                let (_, curve) = parts.iter_mut().find(|(id, _)| *id == 32).unwrap();
                *curve = PlanePart::Line;
            }
            _ => panic!("unexpected case"),
        }
        decode_plane(&parts, 20).assert_stays();
    }
}

#[test]
fn ambiguous_arc_end_scalars_keep_the_readable_endpoint_with_a_loss() {
    let mut parts = arc_normal_parts();
    let (_, end) = parts.iter_mut().find(|(id, _)| *id == 11).unwrap();
    *end = PlanePart::Double(15.0);
    let decoded = decode_plane(&parts, 20);
    decoded.assert_follows();
    assert_eq!(
        decoded.plane.inputs[0].value,
        Some(ScalarDimension::Ratio(Dimension::Literal(
            cadmpeg_ir::scalar::FiniteReal::new(0.0).unwrap()
        )))
    );
}

#[test]
fn moved_parent_parameters_keep_the_dependency_and_signed_offset() {
    for distance_m in [-0.025, 0.01, 0.04] {
        let mut parts = measured(11.0, distance_m, 1.0);
        parts.extend([
            (14, PlanePart::Face([0.0, 0.0, 0.03], Z)),
            (
                20,
                plane([0.0, 0.0, 0.03 - distance_m], Z, X, 14, &MEASURED),
            ),
        ]);
        let decoded = decode_plane(&parts, 20);
        decoded.assert_follows();
        assert!((distance(&decoded.plane.inputs[0]) + distance_m * 1000.0).abs() < EPS_VALUE);
        assert_eq!(
            target(&decoded.plane.inputs[0]),
            &PickTarget::Native { within: None }
        );
    }
}

#[test]
fn a_plane_without_one_function_name_uses_the_fixed_slots() {
    let slots = [(40, 10), (68, 1), (152, 11), (180, 12)];
    for case in 0..4 {
        let mut body = test_support::driven_plane_body([0.0, 0.0, 0.01], Z, X, &slots);
        match case {
            0 => body.truncate(438 - 8 + 2),
            1 => body[430 - 8..434 - 8].copy_from_slice(&0_u32.to_le_bytes()),
            2 => {
                body.extend_from_slice(&23_u32.to_le_bytes());
                body.extend_from_slice(b"JMCreateReferencePlane\0");
            }
            3 => body[371 - 8..375 - 8].copy_from_slice(&99_u32.to_le_bytes()),
            _ => panic!("unexpected case"),
        }
        let mut parts = measured(11.0, 0.01, 2.0);
        parts.push((20, PlanePart::RawPlane(body)));
        let decoded = decode_plane(&parts, 20);
        if case < 2 {
            decoded.assert_stays();
        } else {
            assert_eq!(decoded.plane.inputs.len(), 1);
            assert!((distance(&decoded.plane.inputs[0]) - 10.0).abs() < EPS_VALUE);
        }
    }
}

#[test]
fn a_face_parent_with_multiple_or_nonplanar_records_stays_stored() {
    let class = [0x76, 0xe3, 0xfe, 0x7c, 0x16, 0x3a];
    for case in 0..3 {
        let mut proxy = test_support::plane_proxy_body(
            class,
            Some(14),
            &[0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 0.0, 0.0],
        );
        match case {
            0 => {
                let second = proxy[16..].to_vec();
                proxy.extend(second);
            }
            1 => proxy[15 - 8..19 - 8].copy_from_slice(&2_u32.to_le_bytes()),
            2 => proxy[40 - 8] = 3,
            _ => panic!("unexpected case"),
        }
        let mut parts = measured(11.0, 0.01, 2.0);
        parts.extend([
            (14, PlanePart::RawProxy(proxy)),
            (20, plane([0.0, 0.0, 0.01], Z, X, 14, &MEASURED)),
        ]);
        decode_plane(&parts, 20).assert_stays();
    }
}

#[test]
fn name_relative_offsets_keep_the_specified_tolerance_and_normal_flip() {
    for (shift, error_mm, normal) in [(17, 0.0, Z), (3, 0.0005, Z), (3, 0.0, [0.0, 0.0, -1.0])] {
        let mut body = test_support::driven_plane_body(
            [0.0, 0.0, 0.01 + error_mm / 1000.0],
            normal,
            X,
            &[(40, 10), (68, 1), (152, 11), (180, 12)],
        );
        body.splice(371 - 8..371 - 8, vec![0; shift]).for_each(drop);
        let mut parts = measured(11.0, 0.01, 2.0);
        parts.push((20, PlanePart::RawPlane(body)));
        let decoded = decode_plane_with_tolerance(&parts, 20, Some(1e-3));
        assert_eq!(decoded.plane.inputs.len(), 1);
        assert!((distance(&decoded.plane.inputs[0]) - 10.0).abs() < EPS_VALUE);
        assert!(decoded.charges(SolidEdgeLossCode::FeaturePlaneOriginAssumed));
        assert!(!decoded.charges(SolidEdgeLossCode::FeaturePlaneConstructionAssumed));
    }
}

#[test]
fn an_offset_without_a_typed_key_point_slot_follows_its_parent() {
    let operands = [(40, 10), (68, 1), (152, 11), (180, 12)];
    let mut body = test_support::driven_plane_body([0.0, 0.0, 0.01], Z, X, &operands);
    let key_point = 398 + slots::KEY_POINT - 8;
    body[key_point - 8..key_point].fill(0);
    let mut parts = measured(11.0, 0.01, 2.0);
    parts.push((20, PlanePart::RawPlane(body)));
    let decoded = decode_plane(&parts, 20);
    assert_eq!(decoded.plane.inputs.len(), 1);
    assert!((distance(&decoded.plane.inputs[0]) - 10.0).abs() < EPS_VALUE);
    assert!(!decoded.charges(SolidEdgeLossCode::FeaturePlaneConstructionAssumed));
}

#[test]
fn named_constructions_keep_native_values() {
    use cadmpeg_ir::design::names::CodecName;
    use cadmpeg_ir::design::options::NativeOption;

    let mut parts = measured(11.0, 0.01, 2.0);
    parts.push((20, plane([0.0, 0.0, 0.01], Z, X, 1, &MEASURED)));
    let decoded = decode_plane(&parts, 20);
    let key = CodecName::new(
        &cadmpeg_ir::codec_id!("solidedge"),
        "plane-first-parent-object",
    )
    .unwrap();
    assert_eq!(
        decoded.native_options.get(&key),
        Some(&NativeOption::Integer(Dimension::Literal(1)))
    );
}

#[test]
fn unread_named_slots_keep_the_stored_frame() {
    let mut body = test_support::driven_plane_body(
        [0.0, 0.0, 0.01],
        Z,
        X,
        &[(40, 10), (68, 1), (152, 11), (180, 12)],
    );
    body.splice(371 - 8..371 - 8, [0; 3]).for_each(drop);
    body[374 - 8..378 - 8].copy_from_slice(&99_u32.to_le_bytes());
    body.extend_from_slice(&23_u32.to_le_bytes());
    body.extend_from_slice(b"JMCreateReferencePlane\0");
    let mut parts = measured(11.0, 0.01, 2.0);
    parts.push((20, PlanePart::RawPlane(body)));
    let decoded = decode_plane(&parts, 20);
    decoded.assert_stays();
    let resolved = decoded.plane.resolved.as_ref().unwrap();
    assert!((resolved.origin.get().z - 10.0).abs() < EPS_VALUE);
    assert_eq!(Vector3::from(resolved.normal), Vector3::new(0.0, 0.0, 1.0));
    assert_eq!(Vector3::from(resolved.x_axis), Vector3::new(1.0, 0.0, 0.0));
    assert!(decoded.charges(SolidEdgeLossCode::FeaturePlaneUnread));
}
