// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::unwrap_used)]

use cadmpeg_ir::codec::DecodeResult;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::swept::{HelicalSection, HelicalSweep, HelixLaw, HelixShape};
use cadmpeg_ir::design::options::{Boolean, Hand, NativeOption};
use cadmpeg_ir::design::selection::{PickTarget, Picks};

use crate::sketches::sketch_id;
use crate::test_support::decode;
use crate::test_support::design_errors;
use crate::test_support::{helix_document, HelixSpec, Member2d, ProfileFrame, Slot, EXTENT_SET};

/// Agreement of a computed millimetre value with the hand-computed one.
const EPS_VALUE: f64 = 1e-9;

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

/// A circle of radius 1 mm centred 10 mm from the origin along x.
fn circle() -> Vec<Member2d> {
    vec![Member2d::Circle([0.010, 0.0, 0.001])]
}

fn helix(spec: &HelixSpec) -> DecodeResult {
    decode(helix_document(&XY, &circle(), spec))
}

fn sweep_of(result: &DecodeResult) -> &HelicalSweep {
    match &result.ir().design.features[0].definition.operation {
        FeatureOperation::HelicalSweep(sweep) => sweep,
        other => panic!("expected a helical sweep, found {other:?}"),
    }
}

fn axis_of(sweep: &HelicalSweep) -> [f64; 3] {
    let frame = sweep
        .helix
        .placement
        .resolved
        .as_ref()
        .expect("synthetic helix value");
    let z = cadmpeg_ir::math::Vector3::from(frame.z_axis);
    [z.x, z.y, z.z]
}

fn assert_vector(found: [f64; 3], expected: [f64; 3]) {
    for (found, expected) in found.into_iter().zip(expected) {
        assert!(
            (found - expected).abs() <= EPS_VALUE,
            "{found} != {expected}"
        );
    }
}

#[test]
fn a_right_hand_helix_runs_along_the_axis() {
    let result = helix(&HelixSpec::default());
    let sweep = sweep_of(&result);
    assert_eq!(sweep.helix.hand, Some(Dimension::Literal(Hand::Right)));
    assert_vector(axis_of(sweep), [0.0, 1.0, 0.0]);
    let frame = sweep
        .helix
        .placement
        .resolved
        .as_ref()
        .expect("synthetic helix value");
    let x = cadmpeg_ir::math::Vector3::from(frame.x_axis);
    assert_vector([x.x, x.y, x.z], [1.0, 0.0, 0.0]);
    let HelixShape::Helix {
        law: Some(HelixLaw::PitchHeight { pitch, height }),
        taper: None,
    } = &sweep.helix.shape
    else {
        panic!(
            "expected a pitch and height law, found {:?}",
            sweep.helix.shape
        );
    };
    let (Some(Dimension::Literal(pitch)), Some(Dimension::Literal(height))) = (pitch, height)
    else {
        panic!("expected literal values");
    };
    assert!((pitch.get() - 5.0).abs() <= EPS_VALUE);
    assert!((height.get() - 20.0).abs() <= EPS_VALUE);
    assert_eq!(sweep.helix.start, None);
    assert!(matches!(sweep.output.boolean, Some(Boolean::NewBody)));
    assert_eq!(design_errors(&result), Vec::<String>::new());
    let HelicalSection::Profile(profile) = &sweep.section else {
        panic!("expected a profile section");
    };
    let Picks::Named(members) = &profile.picks else {
        panic!("expected a named selection");
    };
    assert_eq!(
        members.as_slice()[0].target,
        PickTarget::Sketch(sketch_id(EXTENT_SET + 1))
    );
    let found = codes(&result);
    assert!(!found.contains(&"feature.kind-unknown".to_owned()));
    assert!(!found.contains(&"feature.extent-unread".to_owned()));
    assert!(!found.contains(&"feature.helix-hand-assumed".to_owned()));
}

#[test]
fn the_revolutions_and_unsettled_slots_stay_native() {
    let result = helix(&HelixSpec::default());
    let options = &sweep_of(&result).native_options;
    let real = |name: &str| match options
        .iter()
        .find(|(key, _)| key.as_str() == format!("solidedge:{name}").as_str())
    {
        Some((_, NativeOption::Real(Dimension::Literal(value)))) => value.get(),
        other => panic!("expected a real option {name}, found {other:?}"),
    };
    assert!((real("revolutions") - 4.0).abs() <= EPS_VALUE);
    assert!((real("taper_angle")).abs() <= EPS_VALUE);
    assert!((real("slot_520") - 1.0).abs() <= EPS_VALUE);
}

#[test]
fn the_end_value_runs_against_the_axis() {
    let result = helix(&HelixSpec {
        from: 30.0,
        ..HelixSpec::default()
    });
    let sweep = sweep_of(&result);
    assert_vector(axis_of(sweep), [0.0, -1.0, 0.0]);
    assert_eq!(sweep.helix.hand, Some(Dimension::Literal(Hand::Right)));
    assert!(!codes(&result).contains(&"feature.helix-hand-assumed".to_owned()));
}

#[test]
fn hand_value_one_is_assumed_left() {
    let result = helix(&HelixSpec {
        hand: 1.0,
        ..HelixSpec::default()
    });
    assert_eq!(
        sweep_of(&result).helix.hand,
        Some(Dimension::Literal(Hand::Left))
    );
    assert!(codes(&result).contains(&"feature.helix-hand-assumed".to_owned()));
}

#[test]
fn an_oblique_axis_gives_the_radial_direction_from_the_axis() {
    // The axis through the origin along (3, 4, 0) / 5; the circle centre
    // (8, -6, 0) mm lies 10 mm from it along (0.8, -0.6, 0).
    let result = decode(helix_document(
        &XY,
        &[Member2d::Circle([0.008, -0.006, 0.001])],
        &HelixSpec {
            axis_direction: [0.6, 0.8, 0.0],
            ..HelixSpec::default()
        },
    ));
    let sweep = sweep_of(&result);
    assert_vector(axis_of(sweep), [0.6, 0.8, 0.0]);
    let frame = sweep
        .helix
        .placement
        .resolved
        .as_ref()
        .expect("synthetic helix value");
    let x = cadmpeg_ir::math::Vector3::from(frame.x_axis);
    assert_vector([x.x, x.y, x.z], [0.8, -0.6, 0.0]);
}

#[test]
fn a_spline_profile_gives_the_radial_direction() {
    // A closed spline that starts and ends at (0, 10) mm.
    const POLES: &[[f64; 2]] = &[[0.0, 0.010], [0.004, 0.014], [-0.004, 0.014], [0.0, 0.010]];
    let result = decode(helix_document(
        &XY,
        &[Member2d::Spline(POLES, &[(4, 0.0), (4, 1.0)])],
        &HelixSpec {
            axis_direction: [1.0, 0.0, 0.0],
            ..HelixSpec::default()
        },
    ));
    let frame = sweep_of(&result)
        .helix
        .placement
        .resolved
        .as_ref()
        .expect("synthetic helix value");
    let x = cadmpeg_ir::math::Vector3::from(frame.x_axis);
    assert_vector([x.x, x.y, x.z], [0.0, 1.0, 0.0]);
}

fn unread(result: &DecodeResult) {
    assert!(matches!(
        &result.ir().design.features[0].definition.operation,
        FeatureOperation::Unresolved { native_options, .. }
            if native_options.keys().any(|key| key.as_str() == "solidedge:profile")
    ));
    assert!(codes(result).contains(&"feature.extent-unread".to_owned()));
}

#[test]
fn a_pitch_that_does_not_make_the_height_is_unread() {
    unread(&helix(&HelixSpec {
        pitch: 0.004,
        ..HelixSpec::default()
    }));
}

#[test]
fn an_extent_kind_other_than_finite_is_unread() {
    unread(&helix(&HelixSpec {
        kind: 16.0,
        ..HelixSpec::default()
    }));
}

#[test]
fn an_unknown_start_end_or_hand_value_is_unread() {
    unread(&helix(&HelixSpec {
        from: 31.0,
        ..HelixSpec::default()
    }));
    unread(&helix(&HelixSpec {
        hand: 3.0,
        ..HelixSpec::default()
    }));
}

#[test]
fn a_pitch_or_taper_slot_that_names_no_readable_object_leaves_the_helix_unread() {
    for slot in [352, 408, 436, 464, 492] {
        unread(&helix(&HelixSpec {
            unread_slot: Some(slot),
            ..HelixSpec::default()
        }));
    }
}

#[test]
fn an_unread_option_selector_marks_the_helix_as_incomplete() {
    let result = helix(&HelixSpec {
        unread_slot: Some(520),
        ..HelixSpec::default()
    });
    sweep_of(&result);
    assert_eq!(
        result.ir().design.features[0].unstated,
        Some(cadmpeg_ir::topology::Unstated::Members)
    );
    assert!(codes(&result).contains(&"feature.extent-unread".to_owned()));
}

#[test]
fn a_profile_centred_on_the_axis_is_unread() {
    unread(&decode(helix_document(
        &XY,
        &[Member2d::Circle([0.0, 0.0, 0.001])],
        &HelixSpec::default(),
    )));
}

#[test]
fn a_feature_without_a_profile_is_unread() {
    unread(&decode(helix_document(&XY, &[], &HelixSpec::default())));
}

/// The stored angle of the decoded helix taper.
#[track_caller]
fn angle_taper(result: &DecodeResult) -> f64 {
    let HelixShape::Helix {
        taper: Some(cadmpeg_ir::design::ops::swept::HelixTaper::Angle(Dimension::Literal(angle))),
        ..
    } = &sweep_of(result).helix.shape
    else {
        panic!("expected angle taper")
    };
    angle.get()
}

#[test]
fn taper_angle_sign_sets_radius_direction() {
    for angle in [-0.24, -0.12, 0.12, 0.24] {
        let result = helix(&HelixSpec {
            taper_angle: angle,
            ..HelixSpec::default()
        });
        let value = angle_taper(&result);
        assert!((value + angle).abs() <= EPS_VALUE);
    }
}

#[test]
fn radius_taper_converts_metres_to_millimetres() {
    let result = helix(&HelixSpec {
        radii: [0.008, 0.032],
        ..HelixSpec::default()
    });
    let HelixShape::Helix {
        taper:
            Some(cadmpeg_ir::design::ops::swept::HelixTaper::Radius(
                cadmpeg_ir::design::ops::shared::Law::Linear {
                    start: Some(Dimension::Literal(start)),
                    end: Some(Dimension::Literal(end)),
                },
            )),
        ..
    } = &sweep_of(&result).helix.shape
    else {
        panic!("expected radius taper")
    };
    assert!((start.get() - 8.0).abs() <= EPS_VALUE);
    assert!((end.get() - 32.0).abs() <= EPS_VALUE);
}

#[test]
fn delta_pitch_keeps_the_native_law() {
    for pitch_options in [[0.0, 0.0008], [0.0, 0.0005]] {
        let result = helix(&HelixSpec {
            pitch_options,
            ..HelixSpec::default()
        });
        assert!(!codes(&result).contains(&"feature.helix-pitch-assumed".to_owned()));
        let sweep = sweep_of(&result);
        for name in ["end_pitch", "delta_pitch"] {
            let expected = format!("solidedge:{name}");
            assert!(sweep
                .native_options
                .iter()
                .any(|(key, _)| key.as_str() == expected.as_str()));
        }
    }
}

#[test]
fn plane_limits_keep_the_direct_plane_references() {
    let result = helix(&HelixSpec {
        kind: 15.0,
        first_limit_stored: -0.025,
        ..HelixSpec::default()
    });
    let FeatureOperation::Unresolved { native_options, .. } =
        &result.ir().design.features[0].definition.operation
    else {
        panic!("unresolved helix")
    };
    for (name, expected) in [
        ("solidedge:first_limit", 900),
        ("solidedge:second_limit", 901),
    ] {
        assert!(
            native_options.iter().any(|(key, value)| key.as_str() == name
                && matches!(value, NativeOption::Integer(Dimension::Literal(id)) if *id == expected)),
            "expected {name} = {expected}; native option keys: {:?}; losses: {:?}",
            native_options
                .keys()
                .map(cadmpeg_ir::design::names::CodecName::as_str)
                .collect::<Vec<_>>(),
            codes(&result)
        );
    }
    // §6.5: the first limit stores the negated offset distance in metres.
    let offset = native_options
        .iter()
        .find(|(key, _)| key.as_str() == "solidedge:first_limit_offset")
        .map(|(_, value)| match value {
            NativeOption::Length(Dimension::Literal(length)) => length.get(),
            other => panic!("expected a literal length, found {other:?}"),
        })
        .expect("synthetic helix value");
    assert!((offset - 25.0).abs() <= EPS_VALUE);
    assert!(!native_options
        .keys()
        .any(|key| key.as_str() == "solidedge:second_limit_offset"));
    unread(&result);
}

fn taper_side_of(result: &DecodeResult) -> Option<f64> {
    sweep_of(result)
        .native_options
        .iter()
        .find(|(key, _)| key.as_str() == "solidedge:taper_side")
        .map(|(_, value)| match value {
            NativeOption::Real(Dimension::Literal(value)) => value.get(),
            other => panic!("expected a real taper side, found {other:?}"),
        })
}

#[test]
fn a_taper_side_with_a_radius_taper_ignores_the_side() {
    let result = helix(&HelixSpec {
        radii: [0.012, 0.009],
        taper_side: Slot::Double(4.0),
        ..HelixSpec::default()
    });
    assert!(matches!(
        sweep_of(&result).helix.shape,
        HelixShape::Helix { taper: Some(_), .. }
    ));
    assert!((taper_side_of(&result).expect("synthetic helix value") - 4.0).abs() <= EPS_VALUE);
    assert!(!codes(&result).contains(&"feature.helix-taper-side-assumed".to_owned()));
}

#[test]
fn a_taper_side_without_a_taper_stays_native_without_a_loss() {
    let result = helix(&HelixSpec {
        taper_side: Slot::Double(1.0),
        ..HelixSpec::default()
    });
    assert!((taper_side_of(&result).expect("synthetic helix value") - 1.0).abs() <= EPS_VALUE);
    assert!(!codes(&result).contains(&"feature.helix-taper-side-assumed".to_owned()));
}

#[test]
fn an_empty_taper_side_field_states_nothing() {
    let result = helix(&HelixSpec {
        taper_angle: 0.12,
        ..HelixSpec::default()
    });
    assert_eq!(taper_side_of(&result), None);
    assert!(!codes(&result).contains(&"feature.helix-taper-side-assumed".to_owned()));
}

#[test]
fn a_taper_side_field_naming_another_class_is_unread() {
    let result = helix(&HelixSpec {
        taper_angle: 0.12,
        taper_side: Slot::Dim(2.0),
        ..HelixSpec::default()
    });
    assert_eq!(taper_side_of(&result), None);
    let found = codes(&result);
    assert!(found.contains(&"feature.helix-taper-side-unread".to_owned()));
    assert!(!found.contains(&"feature.helix-taper-side-assumed".to_owned()));
    assert!(!found.contains(&"feature.extent-unread".to_owned()));
}

#[test]
fn end_pitch_and_delta_pitch_keep_the_axial_law() {
    for (options, expected) in [
        (
            [0.011, 0.0],
            "z(t) = 7*t + 0*t^2/2 + (11 - 7)*t^2/(2*5) mm; 0 <= t <= 5",
        ),
        (
            [0.0, 0.2],
            "z(t) = 7*t + 2.8000000000000003*t^2/2 + (7 - 7)*t^2/(2*5) mm; 0 <= t <= 5",
        ),
    ] {
        let result = helix(&HelixSpec {
            pitch: 0.007,
            turns: 5.0,
            height: 0.035,
            pitch_options: options,
            ..HelixSpec::default()
        });
        let HelixShape::Helix {
            law: Some(HelixLaw::Native(law)),
            ..
        } = &sweep_of(&result).helix.shape
        else {
            panic!("native pitch law")
        };
        assert_eq!(law.as_str(), expected);
        assert!(!codes(&result).contains(&"feature.helix-pitch-assumed".to_owned()));
        assert!(!codes(&result).contains(&"feature.extent-unread".to_owned()));
    }
}

#[test]
fn profile_rotation_sets_the_radial_start_direction() {
    for angle in [0.3_f64, 0.8] {
        let result = decode(helix_document(
            &XY,
            &[Member2d::Circle([
                0.010 * angle.cos(),
                0.010 * angle.sin(),
                0.001,
            ])],
            &HelixSpec {
                axis_direction: [0.0, 0.0, 1.0],
                ..HelixSpec::default()
            },
        ));
        let frame = sweep_of(&result)
            .helix
            .placement
            .resolved
            .as_ref()
            .expect("synthetic helix value");
        let x = cadmpeg_ir::math::Vector3::from(frame.x_axis);
        assert_vector([x.x, x.y, x.z], [angle.cos(), angle.sin(), 0.0]);
    }
}

#[test]
fn axial_laws_match_angular_positions() {
    for (turns, end_positions, delta_positions) in [
        (
            2.0_f64,
            [2.625, 5.500_005, 12.0],
            [2.500_313, 5.001_251, 10.005_003],
        ),
        (
            3.0,
            [2.583_335, 5.333_334, 18.0],
            [2.500_312, 5.001_251, 15.011_258],
        ),
        (5.0, [2.55, 5.2, 30.0], [2.500_318, 5.001_246, 25.031_289]),
    ] {
        for ((t, end), delta) in [0.5, 1.0, turns]
            .into_iter()
            .zip(end_positions)
            .zip(delta_positions)
        {
            assert!((5.0 * t + t * t / turns - end).abs() < 0.000_022);
            assert!((5.0 * t / (1.0 - 0.0005 * t / 2.0) - delta).abs() < 0.000_022);
        }
        let result = helix(&HelixSpec {
            turns,
            height: 0.006 * turns,
            pitch_options: [0.007, 0.0],
            ..HelixSpec::default()
        });
        assert!(!codes(&result).contains(&"feature.helix-pitch-assumed".to_owned()));
        let HelixShape::Helix {
            law: Some(HelixLaw::Native(law)),
            ..
        } = &sweep_of(&result).helix.shape
        else {
            panic!("native end-pitch law");
        };
        assert_eq!(
            law.as_str(),
            format!("z(t) = 5*t + 0*t^2/2 + (7 - 5)*t^2/(2*{turns}) mm; 0 <= t <= {turns}")
        );
    }
}

#[test]
fn angle_taper_side_sets_the_radius_direction() {
    for (side, sign) in [
        (Slot::Empty, -1.0),
        (Slot::Double(4.0), -1.0),
        (Slot::Double(5.0), 1.0),
    ] {
        let result = helix(&HelixSpec {
            taper_angle: 0.12,
            taper_side: side,
            ..HelixSpec::default()
        });
        let angle = angle_taper(&result);
        assert!((angle - sign * 0.12).abs() <= EPS_VALUE);
        assert!(!codes(&result).contains(&"feature.helix-taper-side-assumed".to_owned()));
    }
}

#[test]
fn combined_pitch_options_select_constant_pitch() {
    let result = helix(&HelixSpec {
        pitch_options: [0.007, 0.005],
        ..HelixSpec::default()
    });
    let HelixShape::Helix {
        law:
            Some(HelixLaw::PitchHeight {
                pitch: Some(Dimension::Literal(pitch)),
                height: Some(Dimension::Literal(height)),
            }),
        ..
    } = &sweep_of(&result).helix.shape
    else {
        panic!("constant pitch")
    };
    assert!((pitch.get() - 5.0).abs() <= EPS_VALUE);
    assert!((height.get() - 20.0).abs() <= EPS_VALUE);
    assert!(!codes(&result).contains(&"feature.helix-pitch-assumed".to_owned()));
}

#[test]
fn pitch_ratio_matches_quadratic_axial_positions() {
    for (ratio, positions) in [
        (0.10, &[5.277_782, 11.111_111][..]),
        (
            0.10,
            &[
                5.357_143, 11.428_574, 18.214_288, 25.714_317, 33.928_574, 42.857_143,
            ][..],
        ),
        (0.05, &[5.138_888, 10.555_560, 16.249_999, 22.222_222][..]),
        (0.10, &[5.312_506, 11.250_000, 17.812_502, 25.000_000][..]),
        (0.20, &[5.833_356, 13.333_345, 22.500_005, 33.333_333][..]),
        (0.005, &[5.0126, 10.0505, 15.1136, 20.2020][..]),
        (0.0005, &[5.0013, 10.0050, 15.0113, 20.0200][..]),
    ] {
        let result = helix(&HelixSpec {
            pitch_options: [0.0, ratio],
            turns: f64::from(u32::try_from(positions.len()).expect("few positions")),
            ..HelixSpec::default()
        });
        let HelixShape::Helix {
            law: Some(HelixLaw::Native(law)),
            ..
        } = &sweep_of(&result).helix.shape
        else {
            panic!("native quadratic pitch law")
        };
        let increment: f64 = law
            .as_str()
            .split(" + ")
            .nth(1)
            .expect("quadratic term")
            .split('*')
            .next()
            .expect("quadratic coefficient")
            .parse()
            .expect("finite coefficient");
        assert!(!codes(&result).contains(&"feature.helix-pitch-assumed".to_owned()));
        for (index, expected) in positions.iter().copied().enumerate() {
            let turns = f64::from(u32::try_from(index + 1).expect("few positions"));
            let actual = 5.0 * turns + increment * turns * turns / 2.0;
            assert!((actual - expected).abs() <= 1e-4);
        }
    }
}

#[test]
fn thin_wall_controls_remain_native_with_a_named_loss() {
    for values in [
        [0.0, 0.0, 0.0, 0.0, 4.0],
        [1.0, 0.0, 0.0, 0.0005, 1.0],
        [1.0, 1.0, 0.0, 0.0005, 1.0],
        [1.0, 0.0, 1.0, 0.0005, 1.0],
        [1.0, 0.0, 0.0, 0.0005, 2.0],
        [1.0, 0.0, 0.0, 0.001, 1.0],
    ] {
        let result = helix(&HelixSpec {
            thin_wall_options: Some(values),
            ..HelixSpec::default()
        });
        let sweep = sweep_of(&result);
        for ((_, name), expected) in super::THIN_WALL_SLOTS.into_iter().zip(values) {
            let key = format!("solidedge:{name}");
            let value = sweep
                .native_options
                .iter()
                .find(|(name, _)| name.as_str() == key)
                .expect("native thin-wall value")
                .1;
            if name == "thin_wall_thickness" {
                let NativeOption::Length(Dimension::Literal(value)) = value else {
                    panic!("thin-wall thickness length")
                };
                assert!((value.get() - expected * 1000.0).abs() <= EPS_VALUE);
            } else {
                assert_eq!(
                    value,
                    &NativeOption::Real(Dimension::Literal(
                        cadmpeg_ir::scalar::FiniteReal::new(expected).expect("finite scalar")
                    ))
                );
            }
        }
        assert!(codes(&result).contains(&"feature.helix-thin-wall-native".to_owned()));
    }
}

#[test]
fn singular_or_larger_pitch_ratios_are_invalid() {
    for (ratio, turns) in [(0.5, 4.0), (0.6, 4.0), (1.0, 4.0), (0.25, 8.0)] {
        let result = helix(&HelixSpec {
            pitch_options: [0.0, ratio],
            turns,
            ..HelixSpec::default()
        });
        assert!(codes(&result).contains(&"feature.helix-pitch-invalid".to_owned()));
        assert!(matches!(
            result.ir().design.features[0].definition.operation,
            FeatureOperation::Unresolved { .. }
        ));
    }
}

#[test]
fn a_named_option_that_does_not_read_marks_the_helix_as_incomplete() {
    const TAPER_SIDE: usize = 380;
    for slot in [TAPER_SIDE, 520, 636, 656, 676, 696, 716] {
        let result = helix(&HelixSpec {
            unread_slot: Some(slot),
            ..HelixSpec::default()
        });
        assert_eq!(
            result.ir().design.features[0].unstated,
            Some(cadmpeg_ir::topology::Unstated::Members),
            "slot {slot}"
        );
        let code = if slot == TAPER_SIDE {
            "feature.helix-taper-side-unread"
        } else {
            "feature.extent-unread"
        };
        assert!(codes(&result).iter().any(|found| found == code));
        assert!(design_errors(&result).is_empty());
    }
}

#[test]
fn a_helix_whose_slots_read_is_not_marked_as_incomplete() {
    let result = helix(&HelixSpec::default());
    assert_eq!(result.ir().design.features[0].unstated, None);
}

fn helix_cutout_with_axis_length(
    function: &str,
    height: f64,
    pitch: f64,
    turns: f64,
    axis_length: Option<f64>,
) -> DecodeResult {
    use crate::test_support::{
        feature_with_groups, part_body_with_profile, profile_group, slot_object, Object,
        EXTENT_CLASSES, EXTENT_SET,
    };
    let mut body = part_body_with_profile(function, 128, EXTENT_SET + 1);
    let end = body.len() - 128 - 4;
    body.resize(end + 640, 0);
    // Write a SYSTEMTIME-shaped non-thin-wall word block at offset 624.
    body[end + 624..end + 628].copy_from_slice(&0_u32.to_le_bytes());
    body[end + 628..end + 632].copy_from_slice(&1_u32.to_le_bytes());
    body[end + 632..end + 636].copy_from_slice(&0x0006_07e6_u32.to_le_bytes());
    body[end + 636..end + 640].copy_from_slice(&0x0012_001c_u32.to_le_bytes());
    let mut extra = profile_group(EXTENT_SET, &XY, 1, 200, &circle());
    let mut axis = vec![0_u8; 77 - 8];
    axis[12 - 8] = 3;
    for (at, value) in [
        (13, 0.0_f64),
        (21, 0.0),
        (29, 0.0),
        (37, 0.0),
        (45, 1.0),
        (53, 0.0),
    ] {
        axis[at - 8..at - 8 + 8].copy_from_slice(&value.to_le_bytes());
    }
    if let Some(len) = axis_length {
        axis[69 - 8..69 - 8 + 8].copy_from_slice(&len.to_le_bytes());
    }
    body[end + 68..end + 72].copy_from_slice(&600_u32.to_le_bytes());
    extra.push(Object {
        id: 600,
        form: 16,
        flags: 0,
        body: axis,
    });
    for (index, (after, value)) in [
        (96, 29.0),
        (156, 13.0),
        (184, height),
        (212, pitch),
        (240, turns),
        (268, 2.0),
        (520, 1.0),
    ]
    .into_iter()
    .enumerate()
    {
        let id = 601 + u32::try_from(index).unwrap();
        body[end + after..end + after + 4].copy_from_slice(&id.to_le_bytes());
        extra.push(slot_object(id, Slot::Double(value)).unwrap());
    }
    decode(feature_with_groups(body, extra, &EXTENT_CLASSES))
}

#[test]
fn helix_cutout_and_axis_length_fallback_ignore_non_list_tail() {
    let cutout =
        helix_cutout_with_axis_length("JMHelixCutoutFunction", 0.0, 0.002, 0.0, Some(0.01));
    let sweep = sweep_of(&cutout);
    assert_eq!(sweep.helix.hand, Some(Dimension::Literal(Hand::Right)));
    assert!(matches!(
        sweep.output.boolean,
        Some(Boolean::Apply {
            op: cadmpeg_ir::design::options::BooleanOp::Cut,
            ..
        })
    ));
    let found = codes(&cutout);
    assert!(found.contains(
        &crate::loss::SolidEdgeLossCode::FeatureHelixCutoutAssumed
            .note("")
            .code
            .local_code()
            .to_owned()
    ));
    assert!(!found.contains(&"feature.helix-thin-wall-native".to_owned()));
    assert!(!found.contains(&"feature.extent-unread".to_owned()));

    let derived_pitch =
        helix_cutout_with_axis_length("JMHelixProtrusionFunction", 0.0, 0.0, 5.0, Some(0.2));
    let HelixShape::Helix {
        law:
            Some(HelixLaw::PitchHeight {
                pitch: Some(Dimension::Literal(p)),
                height: Some(Dimension::Literal(h)),
            }),
        ..
    } = &sweep_of(&derived_pitch).helix.shape
    else {
        panic!("expected pitch and height law");
    };
    assert!((p.get() - 40.0).abs() <= EPS_VALUE);
    assert!((h.get() - 200.0).abs() <= EPS_VALUE);

    let refused = helix_cutout_with_axis_length("JMHelixCutoutFunction", 0.0, 0.002, 0.0, None);
    assert!(matches!(
        refused.ir().design.features[0].definition.operation,
        FeatureOperation::Unresolved { .. }
    ));
    assert!(codes(&refused).contains(&"feature.extent-unread".to_owned()));
}

#[test]
fn helix_notes_name_object_and_truncated_thin_wall_slot_is_unread() {
    use crate::test_support::{
        feature_with_groups, part_body_with_profile, profile_group, slot_object, Object,
        EXTENT_CLASSES, EXTENT_SET,
    };
    let mut body = part_body_with_profile("JMHelixProtrusionFunction", 128, EXTENT_SET + 1);
    let end = body.len() - 128 - 4;
    // Truncate inside the 5-entry thin-wall list after writing its header.
    body.resize(end + 660, 0);
    body[end + 624..end + 628].copy_from_slice(&0x8000_0010_u32.to_le_bytes());
    body[end + 628..end + 632].copy_from_slice(&5_u32.to_le_bytes());
    body[end + 632..end + 636].copy_from_slice(&0x8000_0000_u32.to_le_bytes());
    let mut extra = profile_group(EXTENT_SET, &XY, 1, 200, &circle());
    let mut axis = vec![0_u8; 77 - 8];
    axis[12 - 8] = 3;
    axis[45 - 8..45 - 8 + 8].copy_from_slice(&1.0_f64.to_le_bytes());
    body[end + 68..end + 72].copy_from_slice(&600_u32.to_le_bytes());
    extra.push(Object {
        id: 600,
        form: 16,
        flags: 0,
        body: axis,
    });
    for (index, (after, value)) in [
        (96, 29.0),
        (156, 13.0),
        (184, 0.02),
        (212, 0.01),
        (240, 2.0),
        (268, 2.0),
        (380, 9.0),
        (352, 0.1),
        (520, 1.0),
    ]
    .into_iter()
    .enumerate()
    {
        let id = 601 + u32::try_from(index).unwrap();
        body[end + after..end + after + 4].copy_from_slice(&id.to_le_bytes());
        extra.push(slot_object(id, Slot::Double(value)).unwrap());
    }
    let result = decode(feature_with_groups(body, extra, &EXTENT_CLASSES));
    let taper_note = result
        .report()
        .losses
        .iter()
        .find(|loss| loss.code.local_code() == "feature.helix-taper-side-assumed")
        .unwrap();
    assert!(
        taper_note.message.contains("feature object 0x"),
        "{}",
        taper_note.message
    );
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code.local_code() == "feature.extent-unread"
            && loss.message.contains("thin_wall_")));
}

#[test]
fn helix_with_clean_end_before_optional_slots_reads_and_cutoff_slot_errors() {
    use crate::test_support::{
        feature_with_groups, part_body_with_profile, profile_group, slot_object, EXTENT_CLASSES,
        EXTENT_SET,
    };

    let build = |keep_after_end: usize| {
        let mut body = part_body_with_profile("JMHelixProtrusionFunction", 128, EXTENT_SET + 1);
        let end = body.len() - 128 - 4;
        body.resize(end + 524, 0);
        let mut extra = profile_group(
            EXTENT_SET,
            &XY,
            1,
            200,
            &[Member2d::Circle([0.01, 0.0, 0.001])],
        );
        for (index, (after, slot)) in [
            (
                68,
                Slot::Axis {
                    point: [0.0, 0.0, 0.0],
                    direction: [0.0, 1.0, 0.0],
                },
            ),
            (96, Slot::Double(29.0)),
            (156, Slot::Double(13.0)),
            (184, Slot::Double(0.02)),
            (212, Slot::Double(0.005)),
            (240, Slot::Double(4.0)),
            (268, Slot::Double(2.0)),
            (352, Slot::Double(0.0)),
            (408, Slot::Double(0.0)),
            (436, Slot::Double(0.0)),
            (464, Slot::Double(0.0)),
            (492, Slot::Double(0.0)),
        ]
        .into_iter()
        .enumerate()
        {
            let id = 600 + u32::try_from(index).unwrap();
            if let Some(object) = slot_object(id, slot) {
                body[end + after..end + after + 4].copy_from_slice(&id.to_le_bytes());
                extra.push(object);
            }
        }
        body.truncate(end + keep_after_end);
        decode(feature_with_groups(body, extra, &EXTENT_CLASSES))
    };

    let before_taper_side = build(360);
    assert_eq!(sweep_of(&before_taper_side).native_options.len(), 2);

    let before_end_radius = build(470);
    assert_eq!(sweep_of(&before_end_radius).native_options.len(), 5);

    let cutoff_end_radius = build(494);
    unread(&cutoff_end_radius);

    let types = crate::psm::TypeTable::parse(&crate::test_support::type_table(&[], &[])).unwrap();
    let (cluster_bytes, map_bytes) = crate::test_support::cluster_and_map(&[]);
    let map = crate::psm::SpaceMap::parse(&map_bytes).unwrap();
    let maps = [(0, map)];
    let cluster = crate::psm::Cluster::parse_many(&cluster_bytes, &maps).unwrap();
    let clean = vec![0_u8; 360];
    let clean_obj = crate::psm::Object {
        id: 10,
        form: 0,
        flags: 0,
        bytes: &clean,
    };
    assert_eq!(super::taper_side(&cluster, &types, &clean_obj, 0), Ok(None));
    let cutoff = vec![0_u8; 382];
    let cutoff_obj = crate::psm::Object {
        id: 10,
        form: 0,
        flags: 0,
        bytes: &cutoff,
    };
    assert!(super::taper_side(&cluster, &types, &cutoff_obj, 0).is_err());
}
