// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::unwrap_used)]

use std::f64::consts::{FRAC_PI_2, PI, TAU};

use cadmpeg_ir::codec::DecodeResult;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::names::NativeNameValue;
use cadmpeg_ir::design::ops::shared::{Limit, Span};
use cadmpeg_ir::design::ops::swept::{Extrude, ExtrudeDirection, Revolve};
use cadmpeg_ir::design::options::{
    Boolean, BooleanOp, NativeOption, NativeOptions, SymmetricMeasure, Targets,
};
use cadmpeg_ir::design::selection::{Picked, Picks};
use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::math::Vector3;

use crate::test_support::decode;
use crate::test_support::design_errors;
use crate::test_support::square;
use crate::test_support::{
    extent_document, face_record, topology_proxy, EndLimits, Member2d, ProfileFrame, Slot, Slots,
};

const EPS_VALUE: f64 = 1e-9;

const EXTRUDE: &str = "JMProtrusionFunction";
const CUTOUT: &str = "JMCutoutFunction";
const REVOLVE: &str = "JMRevolvedProtrusionFunction";

const XY: ProfileFrame = ProfileFrame {
    origin: [0.0, 0.0, 0.0],
    normal: [0.0, 0.0, 1.0],
    x_axis: [1.0, 0.0, 0.0],
};

const XZ: ProfileFrame = ProfileFrame {
    origin: [0.0, 0.0, 0.0],
    normal: [0.0, -1.0, 0.0],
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

fn bar() -> Vec<Member2d> {
    vec![Member2d::Line([0.01, 0.0, 0.01, 0.02])]
}

fn extrusion(function: &str, kind: f64, side: f64, depth: Slot) -> DecodeResult {
    decode(extent_document(
        function,
        &XY,
        &square(),
        Slots {
            kind: Slot::Double(kind),
            side: Slot::Double(side),
            third: depth,
            angle: Slot::Empty,
        },
    ))
}

fn extrude_of(result: &DecodeResult) -> &Extrude {
    match &result.ir().design.features[0].definition.operation {
        FeatureOperation::Extrude(extrude) => extrude,
        other => panic!("expected an extrude, found {other:?}"),
    }
}

fn mm(limit: &Limit<cadmpeg_ir::scalar::Length>) -> f64 {
    match limit {
        Limit::Amount(Dimension::Literal(length)) => length.get(),
        other => panic!("expected a literal amount, found {other:?}"),
    }
}

fn reversed(extrude: &Extrude) -> bool {
    match &extrude.direction {
        Some(ExtrudeDirection::ProfileNormal {
            reversed: Some(Dimension::Literal(reversed)),
        }) => *reversed,
        other => panic!("expected a profile-normal direction, found {other:?}"),
    }
}

fn one_sided(extrude: &Extrude) -> &Limit<cadmpeg_ir::scalar::Length> {
    match extrude.span.as_ref().unwrap() {
        Span::Between { start, end } => {
            assert_eq!(**start, Limit::AtOrigin);
            end
        }
        other @ Span::Symmetric { .. } => panic!("expected a one-sided span, found {other:?}"),
    }
}

fn is_cut(extrude: &Extrude) -> bool {
    matches!(
        &extrude.output.boolean,
        Some(Boolean::Apply {
            op: BooleanOp::Cut,
            targets: Some(Targets::Selected(selection)),
        }) if selection.picks == Picks::Unread
    )
}

#[test]
fn finite_extrusion_runs_along_the_normal() {
    let result = extrusion(EXTRUDE, 13.0, 2.0, Slot::Dim(0.01));
    let extrude = extrude_of(&result);
    assert!(!reversed(extrude));
    assert!((mm(one_sided(extrude)) - 10.0).abs() <= EPS_VALUE);
    assert_eq!(extrude.output.boolean, Some(Boolean::NewBody));
    let found = codes(&result);
    assert!(!found.contains(&"feature.operands-pending".to_owned()));
    assert!(!found.contains(&"feature.extent-unread".to_owned()));
}

#[test]
fn side_three_states_the_total_depth_symmetrically() {
    let result = extrusion(EXTRUDE, 13.0, 3.0, Slot::Dim(0.01));
    let extrude = extrude_of(&result);
    match extrude.span.as_ref().unwrap() {
        Span::Symmetric {
            amount: Some(Dimension::Literal(amount)),
            measure,
            limit: None,
        } => {
            assert!((amount.get() - 10.0).abs() <= EPS_VALUE);
            assert_eq!(*measure, Some(SymmetricMeasure::Total));
        }
        other => panic!("expected a symmetric span, found {other:?}"),
    }
}

#[test]
fn side_six_runs_a_through_extent_to_both_sides() {
    for (kind, wanted) in [(16.0, Limit::ThroughAll), (14.0, Limit::Next)] {
        let result = extrusion(CUTOUT, kind, 6.0, Slot::Empty);
        let extrude = extrude_of(&result);
        match extrude.span.as_ref().unwrap() {
            Span::Between { start, end } => {
                assert_eq!(**start, wanted);
                assert_eq!(**end, wanted);
            }
            other @ Span::Symmetric { .. } => {
                panic!("expected a span between two limits, found {other:?}")
            }
        }
        assert!(is_cut(extrude));
    }
}

fn between(planes: [([f64; 3], [f64; 3]); 2]) -> DecodeResult {
    decode(crate::test_support::limit_plane_document(
        CUTOUT,
        &XY,
        &square(),
        planes,
    ))
}

#[test]
fn an_extent_between_two_planes_starts_at_the_lower_one_in_either_order() {
    let planes = [
        ([0.0, 0.0, 0.004], [0.0, 0.0, 1.0]),
        ([0.5, 0.0, -0.003], [0.0, 0.0, -1.0]),
    ];
    for planes in [planes, [planes[1], planes[0]]] {
        let result = between(planes);
        let extrude = extrude_of(&result);
        assert!(!reversed(extrude));
        assert!(is_cut(extrude));
        let Some(Span::Between { start, end }) = &extrude.span else {
            panic!("expected a span between two limits")
        };
        for (limit, height) in [(start, -3.0), (end, 4.0)] {
            let Limit::ToPlane(plane) = limit.as_ref() else {
                panic!("expected a plane limit")
            };
            let origin = plane.resolved.as_ref().unwrap().origin.get();
            assert!((origin.z - height).abs() < EPS_VALUE);
        }
        assert_eq!(design_errors(&result), Vec::<String>::new());
        assert!(codes(&result).contains(&"feature.limit-planes-assumed".to_owned()));
        assert!(!codes(&result).contains(&"feature.extent-unread".to_owned()));
    }
}

#[test]
fn perpendicular_or_coincident_limiting_planes_leave_the_extent_unread() {
    for second in [
        ([0.0, 0.0, 0.004], [0.0, 1.0, 0.0]),
        ([0.2, 0.1, 0.004], [0.0, 0.0, 1.0]),
    ] {
        let result = between([([0.0, 0.0, 0.004], [0.0, 0.0, 1.0]), second]);
        assert!(codes(&result).contains(&"feature.extent-unread".to_owned()));
        assert!(!codes(&result).contains(&"feature.limit-planes-assumed".to_owned()));
    }
}

fn revolution(side: f64, angle: Slot, axis_point: [f64; 3]) -> DecodeResult {
    revolution_of(&bar(), side, angle, axis_point)
}

fn revolution_of(
    members: &[Member2d],
    side: f64,
    angle: Slot,
    axis_point: [f64; 3],
) -> DecodeResult {
    revolution_of_kind(13.0, members, side, angle, axis_point)
}

fn revolution_of_kind(
    kind: f64,
    members: &[Member2d],
    side: f64,
    angle: Slot,
    axis_point: [f64; 3],
) -> DecodeResult {
    decode(extent_document(
        REVOLVE,
        &XZ,
        members,
        Slots {
            kind: Slot::Double(kind),
            side: Slot::Double(side),
            third: Slot::Axis {
                point: axis_point,
                direction: [0.0, 0.0, 1.0],
            },
            angle,
        },
    ))
}

fn revolve_of(result: &DecodeResult) -> &Revolve {
    match &result.ir().design.features[0].definition.operation {
        FeatureOperation::Revolve(revolve) => revolve,
        other => panic!("expected a revolve, found {other:?}"),
    }
}

fn sweep(revolve: &Revolve) -> f64 {
    match revolve.span.as_ref().unwrap() {
        Span::Between { start, end } => {
            assert_eq!(**start, Limit::AtOrigin);
            match &**end {
                Limit::Amount(Dimension::Literal(angle)) => angle.get(),
                other => panic!("expected a literal angle, found {other:?}"),
            }
        }
        other @ Span::Symmetric { .. } => panic!("expected a span between limits, found {other:?}"),
    }
}

#[test]
fn full_turn_about_z_through_the_origin() {
    let result = revolution(2.0, Slot::Dim(TAU), [0.0; 3]);
    let revolve = revolve_of(&result);
    assert!((sweep(revolve) + TAU).abs() <= EPS_VALUE);
    let axis = revolve.axis.as_ref().unwrap().resolved.as_ref().unwrap();
    assert!(axis.origin.get().x.abs() <= EPS_VALUE);
    assert!((cadmpeg_ir::math::Vector3::from(axis.direction).z - 1.0).abs() <= EPS_VALUE);
    assert!(!codes(&result).contains(&"feature.operands-pending".to_owned()));
}

#[test]
fn extent_kind_17_states_a_full_turn_to_both_sides() {
    let result = revolution_of_kind(17.0, &bar(), 3.0, Slot::Double(TAU), [0.0; 3]);
    match revolve_of(&result).span.as_ref().unwrap() {
        Span::Symmetric {
            amount: Some(Dimension::Literal(amount)),
            measure,
            limit: None,
        } => {
            assert!((amount.get() - TAU).abs() <= EPS_VALUE);
            assert_eq!(*measure, Some(SymmetricMeasure::Total));
        }
        other => panic!("expected a symmetric span, found {other:?}"),
    }
    let codes = codes(&result);
    assert!(!codes.contains(&"feature.extent-unread".to_owned()));
    assert!(!codes.contains(&"feature.revolve-angle-assumed".to_owned()));
    assert_eq!(design_errors(&result), Vec::<String>::new());
}

#[test]
fn arc_crossing_the_axis_between_its_ends_stays_unresolved() {
    let arc = [Member2d::Arc([
        0.01,
        0.0,
        0.015,
        30_f64.to_radians(),
        330_f64.to_radians(),
    ])];
    let result = revolution_of(&arc, 2.0, Slot::Dim(FRAC_PI_2), [0.0; 3]);
    assert!(!matches!(
        &result.ir().design.features[0].definition.operation,
        FeatureOperation::Revolve(_)
    ));
    assert!(codes(&result).contains(&"feature.extent-unread".to_owned()));
}

#[test]
fn consecutive_profiles_share_the_shifted_extent() {
    for function in [EXTRUDE, CUTOUT] {
        for (count, profile_side) in [
            (1, Slot::Double(1.0)),
            (2, Slot::Double(2.0)),
            (2, Slot::Empty),
            (4, Slot::Empty),
        ] {
            let result = decode(crate::test_support::multi_profile_extent_document(
                function,
                count,
                false,
                None,
                profile_side,
                Slot::Dim(0.007),
            ));
            assert!(
                design_errors(&result).is_empty(),
                "{:?}",
                design_errors(&result)
            );
            let extrude = extrude_of(&result);
            let Picks::Named(profiles) = &extrude.profile.picks else {
                panic!("expected profiles");
            };
            assert_eq!(profiles.as_slice().len(), count);
            assert_eq!(result.ir().design.sketches.len(), count);
            let Some(Span::Between { end, .. }) = &extrude.span else {
                panic!("expected finite span");
            };
            assert!((mm(end) - 7.0).abs() < EPS_VALUE);
            assert_eq!(
                codes(&result)
                    .iter()
                    .filter(|code| code.as_str() == "feature.profile-combination-assumed")
                    .count(),
                usize::from(count > 1)
            );
            assert!(!codes(&result)
                .iter()
                .any(|code| code == "feature.extent-unread"));
        }
    }
}

#[test]
fn empty_combined_profile_side_keeps_the_stored_depth() {
    let result = decode(crate::test_support::multi_profile_extent_with_side(
        EXTRUDE,
        2,
        false,
        Slot::Dim(0.007),
        Slot::Empty,
    ));
    let Some(Span::Between { end, .. }) = &extrude_of(&result).span else {
        panic!("expected finite extent");
    };
    assert!((mm(end) - 7.0).abs() < EPS_VALUE);
    assert!(!codes(&result).contains(&"feature.profile-side-assumed".to_owned()));
    assert!(design_errors(&result).is_empty());

    let xy = || ProfileFrame {
        origin: [0.0, 0.0, 0.0],
        normal: [0.0, 0.0, 1.0],
        x_axis: [1.0, 0.0, 0.0],
    };
    let open = decode(crate::test_support::profile_run_document(
        EXTRUDE,
        &[
            (xy(), vec![Member2d::Line([0.0, 0.0, 0.01, 0.0])]),
            (xy(), vec![Member2d::Line([0.0, 0.005, 0.01, 0.005])]),
        ],
        false,
        Slot::Empty,
        Slot::Dim(0.007),
    ));
    assert!(codes(&open).contains(&"feature.profile-side-assumed".to_owned()));

    let unclamped_spline = decode(crate::test_support::profile_run_document(
        EXTRUDE,
        &[
            (xy(), vec![Member2d::Circle([0.0, 0.0, 0.01])]),
            (
                xy(),
                vec![Member2d::Spline(
                    &[[0.0, 0.0], [0.01, 0.01], [0.02, 0.01], [0.03, 0.0]],
                    &[(3, 0.0), (2, 1.0), (2, 2.0)],
                )],
            ),
        ],
        false,
        Slot::Empty,
        Slot::Dim(0.007),
    ));
    assert!(codes(&unclamped_spline).contains(&"feature.profile-side-assumed".to_owned()));

    let empty_profile = decode(crate::test_support::profile_run_document(
        EXTRUDE,
        &[
            (xy(), vec![Member2d::Circle([0.0, 0.0, 0.01])]),
            (xy(), vec![]),
        ],
        false,
        Slot::Empty,
        Slot::Dim(0.007),
    ));
    assert!(codes(&empty_profile).contains(&"feature.profile-side-assumed".to_owned()));

    let repeated_member = decode(crate::test_support::profile_run_document(
        EXTRUDE,
        &[
            (xy(), vec![Member2d::Circle([0.0, 0.0, 0.01])]),
            (
                xy(),
                vec![Member2d::Circle([0.0, 0.0, 0.004]), Member2d::Repeat(0)],
            ),
        ],
        false,
        Slot::Empty,
        Slot::Dim(0.007),
    ));
    assert!(codes(&repeated_member).contains(&"feature.profile-side-assumed".to_owned()));
}

#[test]
fn key_point_protrusion_and_cutout_keep_the_vertex_pick() {
    for function in [EXTRUDE, CUTOUT] {
        let result = extrusion(function, 72.0, 2.0, Slot::KeyPoint([0.003, 0.004, 0.02]));
        let Limit::ToPoint(point) = one_sided(extrude_of(&result)) else {
            panic!("expected point limit")
        };
        let p = point.resolved.as_ref().unwrap().get();
        assert!((p.x - 3.0).abs() < EPS_VALUE);
        assert!((p.y - 4.0).abs() < EPS_VALUE);
        assert!((p.z - 20.0).abs() < EPS_VALUE);
        let reference = point.inputs[0].reference.as_ref().unwrap();
        let cadmpeg_ir::design::construction::InputReference::Picks(selection) = reference else {
            panic!("expected vertex pick")
        };
        let Picks::Named(picks) = &selection.picks else {
            panic!("expected named vertex")
        };
        assert_eq!(picks.as_slice().len(), 1);
        let pick = &picks.as_slice()[0];
        assert!(pick.native.is_some());
        assert_eq!(pick.witness.as_ref().unwrap().point, point.resolved);
        assert_eq!(design_errors(&result), Vec::<String>::new());
        assert!(!codes(&result).contains(&"feature.extent-unread".to_owned()));
        assert!(codes(&result).contains(&"feature.key-point-pick-assumed".to_owned()));
    }
}

#[test]
fn a_key_point_extent_to_both_sides_is_symmetric_about_the_profile() {
    for function in [EXTRUDE, CUTOUT] {
        let result = extrusion(function, 72.0, 3.0, Slot::KeyPoint([0.003, 0.004, 0.02]));
        let Some(Span::Symmetric {
            amount: None,
            measure: None,
            limit: Some(limit),
        }) = &extrude_of(&result).span
        else {
            panic!("expected a symmetric span with a limit")
        };
        let Limit::ToPoint(point) = limit.as_ref() else {
            panic!("expected point limit")
        };
        assert!((point.resolved.as_ref().unwrap().get().z - 20.0).abs() < EPS_VALUE);
        assert_eq!(design_errors(&result), Vec::<String>::new());
        let codes = codes(&result);
        assert!(codes.contains(&"feature.key-point-sides-assumed".to_owned()));
        assert!(codes.contains(&"feature.key-point-pick-assumed".to_owned()));
        assert!(!codes.contains(&"feature.extent-unread".to_owned()));
    }
}

#[test]
fn a_through_next_extent_to_both_sides_is_symmetric_about_the_profile() {
    for function in [EXTRUDE, CUTOUT] {
        let result = extrusion(function, 14.0, 6.0, Slot::Empty);
        let Some(Span::Symmetric {
            amount: None,
            measure: None,
            limit: Some(limit),
        }) = &extrude_of(&result).span
        else {
            panic!(
                "expected a symmetric span with a limit, found {:?}",
                extrude_of(&result).span
            );
        };
        assert!(matches!(limit.as_ref(), Limit::Next), "{limit:?}");
        assert_eq!(design_errors(&result), Vec::<String>::new());
    }
}

#[test]
fn tilted_limits_faces_and_shifted_profiles() {
    let root = ([0.0, 0.0, 0.0], [0.0, 0.0, 1.0]);
    let tilted = ([0.0, 0.0, 0.02], [0.6, 0.0, 0.8]);
    for count in [1, 2] {
        for planes in [[root, tilted], [tilted, root]] {
            let result = decode(crate::test_support::limit_extent_document(
                CUTOUT,
                &XY,
                &square(),
                planes,
                EndLimits::PLANE,
                count,
            ));
            let Some(Span::Between { start, end }) = &extrude_of(&result).span else {
                panic!("expected limits")
            };
            let normal_x = |limit: &Limit<_>| {
                let Limit::ToPlane(plane) = limit else {
                    panic!("expected a plane")
                };
                Vector3::from(plane.resolved.as_ref().unwrap().normal).x
            };
            assert_eq!([normal_x(start), normal_x(end)], [0.0, 0.6]);
        }
        for side in [1.0, 2.0] {
            let result = decode(crate::test_support::limit_extent_document(
                CUTOUT,
                &XY,
                &square(),
                [root, tilted],
                EndLimits {
                    side: Some(side),
                    plane: false,
                    face: Some(&[]),
                },
                count,
            ));
            let Some(Span::Between { start, end }) = &extrude_of(&result).span else {
                panic!("expected limits")
            };
            let (plane, face) = if side == 2.0 {
                (start, end)
            } else {
                (end, start)
            };
            assert!(matches!(plane.as_ref(), Limit::ToPlane(_)));
            let Limit::ToGeometry { target, .. } = face.as_ref() else {
                panic!("expected face limit")
            };
            let Picks::Named(picks) = &target.picks else {
                panic!("expected native face pick")
            };
            assert!(picks.as_slice().iter().all(|pick| pick.native.is_some()));
            assert!(codes(&result).contains(&"feature.limit-planes-assumed".to_owned()));
            assert!(codes(&result).contains(&"feature.selection-unread".to_owned()));
        }
        let empty: &[u8] = &[];
        for (plane, face) in [(true, Some(empty)), (false, None)] {
            let result = decode(crate::test_support::limit_extent_document(
                CUTOUT,
                &XY,
                &square(),
                [root, tilted],
                EndLimits {
                    side: Some(2.0),
                    plane,
                    face,
                },
                count,
            ));
            assert!(codes(&result).contains(&"feature.extent-unread".to_owned()));
        }
    }
}

fn limit_normals(result: &DecodeResult) -> [f64; 2] {
    let Some(Span::Between { start, end }) = &extrude_of(result).span else {
        panic!("expected limits")
    };
    [start, end].map(|limit| {
        let Limit::ToPlane(plane) = limit.as_ref() else {
            panic!("expected a plane")
        };
        Vector3::from(plane.resolved.as_ref().unwrap().normal).x
    })
}

fn between_with_side(planes: [([f64; 3], [f64; 3]); 2], side: Option<f64>) -> DecodeResult {
    decode(crate::test_support::limit_extent_document(
        CUTOUT,
        &XY,
        &square(),
        planes,
        EndLimits {
            side,
            plane: true,
            face: None,
        },
        1,
    ))
}

#[test]
fn planes_that_cross_in_the_profile_keep_their_stored_order_as_an_assumption() {
    let root = ([0.0, 0.0, 0.0], [0.0, 0.0, 1.0]);
    let crossing = ([0.0, 0.0, 0.004], [0.6, 0.0, 0.8]);
    for (planes, normals) in [
        ([root, crossing], [0.0, 0.6]),
        ([crossing, root], [0.6, 0.0]),
    ] {
        for side in [None, Some(1.0), Some(2.0)] {
            let result = between_with_side(planes, side);
            assert_eq!(limit_normals(&result), normals);
            assert!(codes(&result).contains(&"feature.limit-order-assumed".to_owned()));
            assert!(!codes(&result).contains(&"feature.extent-unread".to_owned()));
            assert_eq!(design_errors(&result), Vec::<String>::new());
        }
    }
}

#[test]
fn arcs_and_spline_poles_take_part_in_the_plane_order() {
    const BULGE: [[f64; 2]; 4] = [[0., -0.005], [0.01, -0.005], [0.01, 0.005], [0., 0.005]];
    const CLAMPED: [(u32, f64); 2] = [(4, 0.), (4, 1.)];
    let chord = Member2d::Line([0., 0.005, 0., -0.005]);
    let root = ([0.0, 0.0, 0.0], [0.0, 0.0, 1.0]);
    let radius = (0.005_f64.powi(2) + 0.006_f64.powi(2)) / 0.012;
    let half = 0.005_f64.atan2(radius - 0.006);
    let arc = Member2d::Arc([0.006 - radius, 0., radius, -half, half]);
    let half_ellipse = [0., 0., 0.006, 0., 5. / 6., -FRAC_PI_2, FRAC_PI_2];
    let elliptical = Member2d::EllipticalArc(half_ellipse, 1);
    let spline = Member2d::Spline(&BULGE, &CLAMPED);
    for (curve, meets, assumed) in [
        (arc, 0.008, false),
        (arc, 0.004, true),
        (elliptical, 0.008, false),
        (elliptical, 0.004, true),
        (spline, 0.012, false),
        (spline, 0.008, true),
    ] {
        let tilted = ([meets, 0.0, 0.0], [0.6, 0.0, 0.8]);
        let result = decode(crate::test_support::limit_extent_document(
            CUTOUT,
            &XY,
            &[chord, curve],
            [tilted, root],
            EndLimits::PLANE,
            1,
        ));
        assert_eq!(
            codes(&result).contains(&"feature.limit-order-assumed".to_owned()),
            assumed
        );
        if !assumed {
            assert_eq!(limit_normals(&result), [0.0, 0.6]);
        }
    }
}

fn end_operand(face: &[u8], side: f64) -> DecodeResult {
    decode(crate::test_support::limit_extent_document(
        EXTRUDE,
        &XY,
        &square(),
        [([0.0; 3], [0.0, 0.0, 1.0]); 2],
        EndLimits {
            side: Some(side),
            plane: false,
            face: Some(face),
        },
        1,
    ))
}

fn end_operand_pick(result: &DecodeResult, side: f64) -> &Picked {
    let Some(Span::Between { start, end }) = &extrude_of(result).span else {
        panic!("expected limits")
    };
    let limit = if side == 1.0 { start } else { end };
    let Limit::ToGeometry { target, .. } = limit.as_ref() else {
        panic!("expected a geometry limit")
    };
    let Picks::Named(picks) = &target.picks else {
        panic!("expected a named pick")
    };
    &picks.as_slice()[0]
}

#[test]
fn an_end_face_states_its_surface() {
    use cadmpeg_ir::geometry::InlineSurface;
    let plane = face_record(14, [0.0, 0.0, 0.02], 1.0);
    let cylinder = face_record(23, [0.0, 0.0, 0.02], 0.005);
    for side in [1.0, 2.0] {
        for record in [&plane, &cylinder] {
            let result = end_operand(&topology_proxy(1, 1, 1, record), side);
            let witness = end_operand_pick(&result, side).witness.as_ref().unwrap();
            assert!(matches!(
                (record[16], witness.surface.as_ref().unwrap()),
                (14, InlineSurface::Plane(_)) | (23, InlineSurface::Cylinder(_))
            ));
            assert!(!codes(&result).contains(&"feature.selection-unread".to_owned()));
            assert_eq!(design_errors(&result), Vec::<String>::new());
        }
    }
    let result = end_operand(&topology_proxy(10, 1, 2, &[plane, cylinder].concat()), 2.0);
    assert!(end_operand_pick(&result, 2.0).witness.is_some());
    assert!(codes(&result).contains(&"feature.selection-unread".to_owned()));
}

#[test]
fn an_end_body_keeps_its_identifier_at_the_unstored_input_state() {
    let bytes = topology_proxy(15, 7, 0, &[]);
    let identifier = NativeNameValue::Integers(vec![7]);
    let result = end_operand(&bytes, 2.0);
    let decoded = end_operand_pick(&result, 2.0);
    assert_eq!(decoded.native.as_ref().unwrap().value, identifier);
    assert!(codes(&result).contains(&"feature.selection-unread".to_owned()));
    assert_eq!(design_errors(&result), Vec::<String>::new());
    let proxy = crate::psm::Object {
        id: 21,
        form: 0,
        flags: 0,
        bytes: &bytes,
    };
    let body = BodyId::compose(
        &cadmpeg_ir::identity_namespace!("solidedge", "model", "body"),
        cadmpeg_ir::identity_key!("synthetic"),
    );
    let keys = std::collections::BTreeMap::from([(7, body)]);
    let (pick, note) = super::end_pick(&proxy, &proxy, &keys);
    assert_eq!(pick.native.unwrap().value, identifier);
    assert_eq!(pick.resolved, None);
    assert_eq!(
        note.unwrap().code.local_code(),
        "feature.limit-body-assumed"
    );
}

#[test]
fn external_key_point_keeps_the_stored_vertex_witness() {
    let result = extrusion(
        EXTRUDE,
        72.0,
        2.0,
        Slot::ExternalKeyPoint(Some([0.003, 0.004, 0.02])),
    );
    let Limit::ToPoint(point) = one_sided(extrude_of(&result)) else {
        panic!("expected point limit")
    };
    assert!((point.resolved.as_ref().unwrap().get().z - 20.0).abs() < EPS_VALUE);
    assert!(!codes(&result).contains(&"feature.extent-unread".to_owned()));
    assert_eq!(design_errors(&result), Vec::<String>::new());
}

#[test]
fn open_profile_side_survives_on_the_typed_extrusion() {
    use cadmpeg_ir::design::names::CodecName;
    let line = bar();
    let ell = vec![
        Member2d::Line([0., 0., 0.01, 0.]),
        Member2d::Line([0.01, 0., 0.01, 0.01]),
    ];
    let two = vec![
        Member2d::Line([0., 0., 0.01, 0.]),
        Member2d::Line([0., 0.01, 0.01, 0.01]),
    ];
    for function in [CUTOUT, EXTRUDE] {
        // Several chains are an assumption only for a protrusion (§6.2).
        let several = usize::from(function == EXTRUDE);
        for (members, losses) in [(&line, 0), (&ell, 0), (&two, several)] {
            for (value, token) in [(1., "left"), (2., "right")] {
                let result = decode(crate::test_support::extent_document_with_profile_side(
                    function,
                    &XY,
                    200,
                    members,
                    Slots {
                        kind: Slot::Double(13.),
                        side: Slot::Double(2.),
                        third: Slot::Dim(0.007),
                        angle: Slot::Empty,
                    },
                    Slot::Double(value),
                    &[],
                ));
                let key = CodecName::new(&cadmpeg_ir::codec_id!("solidedge"), "open-profile-side")
                    .unwrap();
                let Some(NativeOption::Text(Dimension::Literal(side))) =
                    extrude_of(&result).native_options.get(&key)
                else {
                    panic!("expected side text");
                };
                assert_eq!(side.as_str(), token);
                assert_eq!(
                    side_losses(&result),
                    vec!["feature.open-profile-side-assumed"; losses]
                );
            }
        }
    }
}

fn open_side_of(result: &DecodeResult) -> Option<String> {
    side_text(&extrude_of(result).native_options)
}

fn side_text(options: &NativeOptions) -> Option<String> {
    options.values().next().map(|side| match side {
        NativeOption::Text(Dimension::Literal(side)) => side.as_str().to_owned(),
        _ => panic!("expected a text side"),
    })
}

#[test]
fn several_open_profiles_of_a_cutout_select_their_left_for_both_values() {
    let same = |x| Member2d::Line([x, 0., x, 0.01]);
    let opposite = |x: f64| {
        if x > 0. {
            Member2d::Line([x, 0.01, x, 0.])
        } else {
            Member2d::Line([x, 0., x, 0.01])
        }
    };
    let members: [fn(f64) -> Member2d; 2] = [same, opposite];
    for member in members {
        for (function, value, side, losses) in [
            (CUTOUT, 1., "left", 0),
            (CUTOUT, 2., "left", 0),
            (EXTRUDE, 1., "left", 1),
            (EXTRUDE, 2., "right", 1),
        ] {
            let result = decode(crate::test_support::multi_profile_document_of(
                function,
                2,
                false,
                None,
                [Slot::Double(value), Slot::Dim(0.007)],
                member,
            ));
            assert_eq!(open_side_of(&result).as_deref(), Some(side));
            assert_eq!(
                side_losses(&result),
                vec!["feature.open-profile-side-assumed"; losses]
            );
        }
    }
}

fn side_losses(result: &DecodeResult) -> Vec<String> {
    codes(result)
        .into_iter()
        .filter(|code| code.starts_with("feature.open-profile-side"))
        .collect()
}

fn open_revolution(function: &str, members: &[Member2d], side: Slot) -> DecodeResult {
    decode(crate::test_support::extent_document_with_profile_side(
        function,
        &XZ,
        200,
        members,
        Slots {
            kind: Slot::Double(13.0),
            side: Slot::Double(2.0),
            third: Slot::Axis {
                point: [0.0; 3],
                direction: [0.0, 0.0, 1.0],
            },
            angle: Slot::Dim(FRAC_PI_2),
        },
        side,
        &[],
    ))
}

const REVOLVES: [&str; 2] = [REVOLVE, "JMRevolvedCutoutFunction"];

#[test]
fn an_open_revolved_profile_states_the_side_of_its_first_listed_member() {
    let arc = Member2d::DirectedArc([0.02, 0., 0.01, FRAC_PI_2, PI], 1);
    let clockwise = Member2d::DirectedArc([0.02, 0., 0.01, PI, FRAC_PI_2], 0);
    let line = Member2d::Line([0.03, 0.01, 0.02, 0.01]);
    for function in REVOLVES {
        for (members, [first, second]) in [
            (bar(), ["left", "right"]),
            (vec![arc], ["left", "right"]),
            (vec![clockwise], ["right", "left"]),
            (vec![line, arc], ["left", "right"]),
            (vec![arc, line], ["right", "left"]),
        ] {
            for (value, side) in [(1.0, first), (2.0, second)] {
                let result = open_revolution(function, &members, Slot::Double(value));
                let stated = side_text(&revolve_of(&result).native_options);
                assert_eq!(stated.as_deref(), Some(side));
                assert!(side_losses(&result).is_empty());
                assert_eq!(result.ir().design.sketch_entities.len(), members.len());
                assert_eq!(design_errors(&result), Vec::<String>::new());
            }
        }
    }
}

#[test]
fn a_sheet_metal_cutout_reads_as_a_cutout_by_assumption() {
    let assumed = |result: &DecodeResult| {
        codes(result)
            .iter()
            .filter(|code| *code == "feature.sheet-cutout-assumed")
            .count()
    };
    for (kind, side, depth) in [
        (13.0, 2.0, Slot::Dim(0.004)),
        (14.0, 1.0, Slot::Empty),
        (16.0, 2.0, Slot::Empty),
    ] {
        let sheet = extrusion("JMSheetMetalCutoutFunction", kind, side, depth);
        let cut = extrusion(CUTOUT, kind, side, depth);
        assert!(is_cut(extrude_of(&sheet)));
        assert_eq!(extrude_of(&sheet), extrude_of(&cut));
        assert_eq!((assumed(&sheet), assumed(&cut)), (1, 0));
        assert!(design_errors(&sheet).is_empty());
    }
}

#[test]
fn embassy_limiting_vertex_reads_key_point_and_refuses_other_class() {
    use crate::test_support::{
        feature_with_groups, part_body_with_profile, profile_group, slot_object, Object,
        EXTENT_CLASSES, EXTENT_SET,
    };
    let build = |vertex_class: &str, with_guid: bool| {
        let mut classes = EXTENT_CLASSES.to_vec();
        let vertex_form = u16::try_from(classes.len()).unwrap();
        classes.push(vertex_class);
        let mut body = part_body_with_profile("JMProtrusionFunction", 72, EXTENT_SET + 1);
        let end = body.len() - 72 - 4;
        body.resize(end + 200, 0);
        let mut extra = profile_group(EXTENT_SET, &XY, 1, 200, &square());
        for (idx, (after, val)) in [(100, 72.0), (128, 2.0)].into_iter().enumerate() {
            let id = 400 + u32::try_from(idx).unwrap();
            body[end + after..end + after + 4].copy_from_slice(&id.to_le_bytes());
            extra.push(slot_object(id, Slot::Double(val)).unwrap());
        }
        let mut kp = vec![0_u8; 360 - 8];
        kp[200 - 8..204 - 8].copy_from_slice(&411_u32.to_le_bytes());
        body[end + 184..end + 188].copy_from_slice(&410_u32.to_le_bytes());
        extra.push(Object {
            id: 410,
            form: 17,
            flags: 0,
            body: kp,
        });
        let mut vtx = vec![0_u8; 80];
        if with_guid {
            vtx[7..11].copy_from_slice(&1_u32.to_le_bytes());
            vtx[16..32].copy_from_slice(&[
                0x72, 0xc7, 0xd4, 0x1d, 0x15, 0x3a, 0xce, 0x11, 0x9a, 0x5e, 0x08, 0x00, 0x36, 0x9b,
                0x41, 0x02,
            ]);
            vtx[32..40].copy_from_slice(&0.0_f64.to_le_bytes());
            vtx[40..48].copy_from_slice(&0.0_f64.to_le_bytes());
            vtx[48..56].copy_from_slice(&0.015_f64.to_le_bytes());
        }
        extra.push(Object {
            id: 411,
            form: vertex_form,
            flags: 0,
            body: vtx,
        });
        decode(feature_with_groups(body, extra, &classes))
    };
    let ok = build("CLSID_JMembassy", true);
    assert!(matches!(
        extrude_of(&ok).span,
        Some(cadmpeg_ir::design::ops::shared::Span::Between { ref end, .. })
            if matches!(end.as_ref(), cadmpeg_ir::design::ops::shared::Limit::ToPoint(_))
    ));
    assert!(codes(&ok).contains(&"feature.key-point-pick-assumed".to_owned()));
    let refused = build("CLSID_JMPart", true);
    assert!(matches!(
        &refused.ir().design.features[0].definition.operation,
        FeatureOperation::Unresolved { .. }
    ));
    assert!(codes(&refused).contains(&"feature.extent-unread".to_owned()));
}

#[test]
fn extrude_draft_treatment_reports_unread_draft_angle() {
    use crate::test_support::{
        feature_with_groups, part_body_with_profile, profile_group, slot_object, EXTENT_CLASSES,
        EXTENT_SET,
    };
    let build = |with_draft: bool| {
        let mut body = part_body_with_profile("JMProtrusionFunction", 72, EXTENT_SET + 1);
        let end = body.len() - 72 - 4;
        body.resize(end + 500, 0);
        let mut extra = profile_group(EXTENT_SET, &XY, 1, 200, &square());
        for (id, after, slot) in [
            (400_u32, 100_usize, Slot::Double(13.0)),
            (401, 128, Slot::Double(2.0)),
            (402, 184, Slot::Dim(0.01)),
        ] {
            body[end + after..end + after + 4].copy_from_slice(&id.to_le_bytes());
            extra.push(slot_object(id, slot).unwrap());
        }
        if with_draft {
            body[end + 448..end + 452].copy_from_slice(&3_u32.to_le_bytes());
            body[end + 452..end + 456].copy_from_slice(&0x8000_0000_u32.to_le_bytes());
            body[end + 456..end + 460].copy_from_slice(&410_u32.to_le_bytes());
            body[end + 476..end + 480].copy_from_slice(&411_u32.to_le_bytes());
            extra.push(slot_object(410, Slot::Double(173.0)).unwrap());
            extra.push(slot_object(411, Slot::Dim(15.0_f64.to_radians())).unwrap());
        }
        decode(feature_with_groups(body, extra, &EXTENT_CLASSES))
    };

    let drafted = build(true);
    assert!(extrude_of(&drafted).draft.is_none());
    assert_eq!(
        drafted.ir().design.features[0].unstated,
        Some(cadmpeg_ir::topology::Unstated::Members)
    );
    let notes = cadmpeg_test_support::losses::charged_local(
        &drafted.report().losses,
        "feature.extent-unread",
    );
    assert_eq!(notes.len(), 1);
    assert!(notes[0].contains("draft angle"), "{}", notes[0]);

    let plain = build(false);
    assert!(plain.ir().design.features[0].unstated.is_none());
    assert!(cadmpeg_test_support::losses::charged_local(
        &plain.report().losses,
        "feature.extent-unread"
    )
    .is_empty());
}

#[test]
fn revolve_without_stated_sketch_emits_extent_loss_and_marks_unstated() {
    use crate::test_support::{feature_with_groups, part_body, EXTENT_CLASSES};
    let mut body = part_body("JMRevolvedProtrusionFunction");
    body.resize(body.len() + 256, 0);
    let result = decode(feature_with_groups(body, Vec::new(), &EXTENT_CLASSES));
    assert!(codes(&result).contains(&"feature.extent-unread".to_owned()));
    assert_eq!(
        result.ir().design.features[0].unstated,
        Some(cadmpeg_ir::topology::Unstated::Members)
    );
}

mod limit_order;
mod profile_side;

#[test]
fn a_protrusion_after_an_unreadable_feature_still_joins() {
    use crate::feature_list::{Kind, Listed};
    let entry = |object, kind| Listed {
        object,
        kind,
        suppressed: Some(false),
    };
    let result = extrusion(EXTRUDE, 13.0, 1.0, Slot::Double(0.01));
    let boolean_after = |before: Option<Listed>| {
        let mut ir = result.ir().clone();
        let feature = &mut ir.design.features[0];
        let object = 10;
        assert_eq!(feature.id, crate::feature_list::feature_id(object));
        feature
            .definition
            .operation
            .solid_output_mut()
            .unwrap()
            .boolean = Some(Boolean::Apply {
            op: BooleanOp::Join,
            targets: None,
        });
        let protrusion = entry(object, Kind::Function(Some(EXTRUDE.to_owned())));
        let listed: Vec<Listed> = before.into_iter().chain([protrusion]).collect();
        super::create_first_body(&listed, &mut ir);
        let operation = &mut ir.design.features[0].definition.operation;
        operation.solid_output_mut().unwrap().boolean.take()
    };
    assert_eq!(boolean_after(None), Some(Boolean::NewBody));
    assert!(matches!(
        boolean_after(Some(entry(9, Kind::Unreadable))),
        Some(Boolean::Apply { .. })
    ));
    assert!(matches!(
        boolean_after(Some(Listed {
            object: 9,
            kind: Kind::Function(Some(EXTRUDE.to_owned())),
            suppressed: None,
        })),
        Some(Boolean::Apply { .. })
    ));
    assert_eq!(
        boolean_after(Some(Listed {
            object: 9,
            kind: Kind::Function(Some(EXTRUDE.to_owned())),
            suppressed: Some(true),
        })),
        Some(Boolean::NewBody)
    );
}

mod second_extents;
