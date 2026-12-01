// SPDX-License-Identifier: Apache-2.0
use crate::geometry::intersection_curves::IntcurveSupportSide;
use crate::geometry::pcurve::PcurveGeometry;
use crate::geometry::procedural_curves::{DirectedParameterRange, SupportPcurve};
use crate::scalar::FiniteReal;
use crate::test_support::nurbs::pcurve;
use crate::topology::ParameterInterval;
use cadmpeg_core::serde_erase::json;

#[test]
fn numerical_audit_identity_map_keeps_a_small_finite_parameter() {
    let side = IntcurveSupportSide {
        surface: None,
        pcurve: Some(SupportPcurve::new(
            PcurveGeometry::Nurbs { nurbs: pcurve() },
            Some(DirectedParameterRange::new([0.0, 1e308]).unwrap()),
        )),
    };
    let parameter = 1e-308;
    let mapped = side
        .pcurve_parameter(ParameterInterval::new([0.0, 1e308]).unwrap(), parameter)
        .unwrap()
        .get();
    assert!((mapped / parameter - 1.0).abs() <= 8.0 * f64::EPSILON);
}

#[test]
fn support_mapping_preserves_decreasing_parameter_direction() {
    for endpoints in [[0.0, 0.0], [0.0, f64::NAN], [f64::INFINITY, 0.0]] {
        assert!(DirectedParameterRange::new(endpoints).is_err());
    }
    assert!(serde_json::from_str::<DirectedParameterRange>("[2.0,2.0]").is_err());
    let side = IntcurveSupportSide {
        surface: None,
        pcurve: Some(SupportPcurve::new(
            PcurveGeometry::Nurbs { nurbs: pcurve() },
            Some(DirectedParameterRange::new([5.0, 2.0]).unwrap()),
        )),
    };
    assert_eq!(
        side.pcurve_parameter(ParameterInterval::new([0.0, 1.0]).unwrap(), 0.0)
            .map(FiniteReal::get),
        Some(5.0)
    );
    assert_eq!(
        side.pcurve_parameter(ParameterInterval::new([0.0, 1.0]).unwrap(), 1.0)
            .map(FiniteReal::get),
        Some(2.0)
    );
    let range = side
        .pcurve_parameter_range()
        .expect("the side states its pcurve range");
    assert_eq!(range.endpoints(), [5.0, 2.0]);
    assert_eq!(range.finite_endpoints().map(FiniteReal::get), [5.0, 2.0]);
    assert_eq!(
        json::from_value::<IntcurveSupportSide>(json::to_value(&side).unwrap()).unwrap(),
        side
    );
}

#[test]
fn finite_support_endpoints_do_not_require_a_representable_span() {
    for (solved, mapped, midpoint) in [
        ([-f64::MAX, f64::MAX], [5.0, 2.0], 3.5),
        ([-1.0, 1.0], [-f64::MAX, f64::MAX], 0.0),
        ([-f64::MAX, f64::MAX], [f64::MAX, -f64::MAX], 0.0),
    ] {
        let side = IntcurveSupportSide {
            surface: None,
            pcurve: Some(SupportPcurve::new(
                PcurveGeometry::Nurbs { nurbs: pcurve() },
                Some(DirectedParameterRange::new(mapped).unwrap()),
            )),
        };
        assert_eq!(
            side.pcurve_parameter(ParameterInterval::new(solved).unwrap(), solved[0])
                .map(FiniteReal::get),
            Some(mapped[0])
        );
        assert_eq!(
            side.pcurve_parameter(ParameterInterval::new(solved).unwrap(), 0.0)
                .map(FiniteReal::get),
            Some(midpoint)
        );
        assert_eq!(
            side.pcurve_parameter(ParameterInterval::new(solved).unwrap(), solved[1])
                .map(FiniteReal::get),
            Some(mapped[1])
        );
        assert_eq!(
            side.pcurve_parameter(ParameterInterval::new(solved).unwrap(), f64::NAN)
                .map(FiniteReal::get),
            None
        );
    }
}

#[test]
fn support_mapping_preserves_endpoints_despite_subtraction_cancellation() {
    let side = IntcurveSupportSide {
        surface: None,
        pcurve: Some(SupportPcurve::new(
            PcurveGeometry::Nurbs { nurbs: pcurve() },
            Some(DirectedParameterRange::new([1e16, 1.0]).unwrap()),
        )),
    };
    assert_eq!(
        side.pcurve_parameter(ParameterInterval::new([0.0, 1.0]).unwrap(), 0.0)
            .map(FiniteReal::get),
        Some(1e16)
    );
    assert_eq!(
        side.pcurve_parameter(ParameterInterval::new([0.0, 1.0]).unwrap(), 1.0)
            .map(FiniteReal::get),
        Some(1.0)
    );
}

#[test]
fn an_unstated_discontinuity_list_is_not_a_stated_empty_list() {
    use crate::geometry::intersection_curves::IntcurveSupportContext;
    use crate::topology::IncreasingParameterInterval;

    let side = |range| IntcurveSupportSide {
        surface: None,
        pcurve: Some(SupportPcurve::new(
            PcurveGeometry::Nurbs { nurbs: pcurve() },
            range,
        )),
    };
    let sides = [
        side(Some(DirectedParameterRange::new([1.0, 0.0]).unwrap())),
        side(None),
    ];
    let interval = IncreasingParameterInterval::new([0.25, 3.0]).unwrap();
    let stated_empty = IntcurveSupportContext::try_new(
        sides.clone(),
        interval.endpoints(),
        std::array::from_fn(|_| Vec::new()),
    )
    .unwrap();
    let unstated = IntcurveSupportContext::over_interval(sides, interval);
    assert_eq!(stated_empty.discontinuity_lane_lengths(), Some([0, 0, 0]));
    assert!(unstated.discontinuities().is_none());
    assert_ne!(stated_empty, unstated);
    let stated_wire = json::to_value(&stated_empty).unwrap();
    assert_eq!(
        stated_wire["discontinuities"],
        cadmpeg_core::json!([[], [], []])
    );
    let unstated_wire = json::to_value(&unstated).unwrap();
    assert!(unstated_wire.get("discontinuities").is_none());
    let mut refused = stated_wire;
    refused["discontinuities"] = cadmpeg_core::json!(null);
    let error = json::from_value::<IntcurveSupportContext>(refused)
        .unwrap_err()
        .to_string();
    assert!(error.contains("discontinuities"), "{error}");
}

#[test]
fn a_support_context_holds_its_admitted_interval_and_discontinuities() {
    use crate::geometry::intersection_curves::IntcurveSupportContext;

    let sides = std::array::from_fn(|_| IntcurveSupportSide {
        surface: None,
        pcurve: None,
    });
    let context =
        IntcurveSupportContext::try_new(sides, [2.0, 5.0], [vec![2.5], vec![], vec![3.0, 4.0]])
            .unwrap();
    assert_eq!(
        context.parameter_range(),
        ParameterInterval::new([2.0, 5.0]).unwrap()
    );
    assert_eq!(
        FiniteReal::raw_lanes(context.discontinuities().expect("stated discontinuities")),
        [vec![2.5], vec![], vec![3.0, 4.0]]
    );
    let wire = json::to_value(&context).unwrap();
    assert_eq!(wire["parameter_range"], cadmpeg_core::json!([2.0, 5.0]));
    assert_eq!(
        wire["discontinuities"],
        cadmpeg_core::json!([[2.5], [], [3.0, 4.0]])
    );
    assert_eq!(
        json::from_value::<IntcurveSupportContext>(wire).unwrap(),
        context
    );
}
