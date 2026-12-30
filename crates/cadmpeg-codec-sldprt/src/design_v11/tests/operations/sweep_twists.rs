// SPDX-License-Identifier: Apache-2.0
//! The twist that the options of a sweep state.

use std::f64::consts::{FRAC_PI_2, PI};

use cadmpeg_ir::design::ops::swept::{SweepOrientation, Twist};
use cadmpeg_ir::scalar::Angle;

use super::*;
use crate::carchive::reader::SweepTwist;

const ORIENTATION: &str = "definition.operation.value.controls.orientation";
const TWIST: &str = "definition.operation.value.controls.twist";

/// What the design states of a sweep: whether it follows its path, its twist, the message of its
/// unread operands, and the marks of its inferred controls and its assumed law.
struct Stated {
    follows: bool,
    twist: Option<Twist>,
    parameter: ParameterId,
    unread: String,
    inferred: [bool; 2],
    assumed: bool,
}

fn stated(twist: Option<SweepTwist>, radius: Option<f64>) -> Stated {
    let ir = part_with_history(
        br#"<Keywords Name="Part"><Feature Name="Sweep1" id="9"><Dimension Name="D4">90deg</Dimension></Feature></Keywords>"#,
        &[("moSweep_c", "Sweep1", 9)],
    );
    let native = crate::test_support::native::sldprt_native(&ir);
    let record = record_id(&native, "Sweep1");
    let mut objects = objects(&native.feature_histories, &native.feature_input_lanes);
    objects.sweeps.insert(
        record.clone(),
        SweepOperands {
            path: None,
            radius: radius.and_then(PositiveLength::new),
        },
    );
    objects
        .sweep_twists
        .extend(twist.map(|twist| (record, twist)));
    let (timeline, entries, typed) = typed_timeline_with(&ir, &native, None, objects);
    let feature = timeline_feature(&timeline, "Sweep1");
    let Operation::Sweep(sweep) = &feature.definition.operation else {
        panic!("expected sweep")
    };
    let orientation = &sweep.controls.orientation;
    Stated {
        follows: matches!(orientation, Some(SweepOrientation::FollowPath)),
        twist: sweep.controls.twist.clone(),
        parameter: entries.owned(&feature.id, "D4").unwrap().clone(),
        unread: unread(feature, &typed),
        inferred: [ORIENTATION, TWIST]
            .map(|field| typed.inferred.contains(&(feature.id.clone(), field))),
        assumed: noted(&typed.operations, SldprtLossCode::DesignSweepLawAssumed).is_some(),
    }
}

fn angle(value: f64) -> Angle {
    Angle::new(value).unwrap()
}

#[test]
fn the_twist_of_a_sweep_is_its_dimension_where_that_holds_the_angle() {
    for radius in [None, Some(4.0)] {
        for (twist, bound) in [
            (FRAC_PI_2, true),
            (FRAC_PI_2 + 5.0e-4, true),
            (FRAC_PI_2 + 2.0e-3, false),
            (5.0 * PI, false),
            (0.0, false),
        ] {
            let read = stated(Some(SweepTwist::Angle(angle(twist))), radius);
            let expected = if bound {
                Dimension::Parameter(read.parameter)
            } else {
                Dimension::Literal(angle(twist))
            };
            assert!(read.follows);
            assert_eq!(read.twist, Some(Twist::Angle(expected)));
            assert_eq!(read.inferred, [true, true]);
            assert!(!read.assumed);
            assert!(!read.unread.contains("the twist of a sweep"));
        }
    }
}

#[test]
fn a_twist_whose_values_differ_stays_unread() {
    for radius in [None, Some(4.0)] {
        let read = stated(Some(SweepTwist::Conflicting), radius);
        assert!(read.follows);
        assert_eq!(read.twist, None);
        assert_eq!(read.inferred, [true, false]);
        assert!(read.unread.contains("the twist of a sweep"));
        assert!(!read.unread.contains("the orientation and the twist"));
    }
}

#[test]
fn a_sweep_whose_options_state_no_twist_keeps_its_law() {
    for twist in [None, Some(SweepTwist::Unstated)] {
        let open = stated(twist, None);
        assert_eq!((open.follows, open.twist), (false, None));
        assert!(open
            .unread
            .contains("the orientation and the twist of a sweep"));
        let circle = stated(twist, Some(4.0));
        assert!(circle.follows);
        let zero = Dimension::Literal(Angle::ZERO);
        assert_eq!(circle.twist, Some(Twist::Angle(zero)));
    }
}
