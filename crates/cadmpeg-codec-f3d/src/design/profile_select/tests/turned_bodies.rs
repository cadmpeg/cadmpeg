// SPDX-License-Identifier: Apache-2.0
//! Revolves whose rings name a curve that the Sketch lost, and the new body of
//! their full turn.

use super::super::cap_regions::turned::tests::{add_body, Face, Turned};
use super::super::{
    bind_loft_and_revolve_sketch_selections, ProfileGeometryWork, SketchProfileResolution,
};
use super::coincident_losses::{line, profile_group, sketch_of, STREAM};
use crate::design::profiles::{PlanarProfileRef, ProfileRef};
use crate::design::revolutions::Revolution;
use crate::design::sketches::SketchGeometry;
use crate::loss::F3dLossCode;
use crate::test_support::history::{history, history_scope, linked_state};
use crate::test_support::multiple_profiles::fixture_with_member_ring;
use crate::test_support::zip_fixture::with_scan;
use cadmpeg_f3d_native::history_records::AsmHistoricalTopology;
use cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind;
use cadmpeg_f3d_native::records::feature::swept_selection::DesignAxisSense;
use cadmpeg_ir::design::construction::AxisValue;
use cadmpeg_ir::math::{Point2, Point3};
use cadmpeg_ir::scalar::{FinitePoint3, Length};
use std::f64::consts::TAU;

const DISC: [Turned; 3] = [
    (Face::Plane, [(0.0, 4.0), (0.0, 0.0)]),
    (Face::Cylinder, [(0.0, 4.0), (2.0, 4.0)]),
    (Face::Plane, [(2.0, 4.0), (2.0, 0.0)]),
];

/// The profile, what the axis is assumed from, and the codes of the losses.
/// The rings name the first three curves and one that the Sketch lost.
fn bind(
    operation: &str,
    angle: f64,
    solid: Option<bool>,
    elsewhere: bool,
) -> (
    Option<PlanarProfileRef>,
    Option<DesignAxisSense>,
    Vec<String>,
) {
    let bound = bind_about(None, operation, angle, solid, elsewhere);
    assert_eq!(bound.axis.is_some(), bound.sense.is_some());
    (bound.profile, bound.sense, bound.codes)
}

struct Bound {
    profile: Option<PlanarProfileRef>,
    axis: Option<AxisValue>,
    sense: Option<DesignAxisSense>,
    codes: Vec<String>,
}

/// [`bind`] of a Revolve whose axis selection stores the line `axis`.
fn bind_about(
    axis: Option<AxisValue>,
    operation: &str,
    angle: f64,
    solid: Option<bool>,
    elsewhere: bool,
) -> Bound {
    let shapes = vec![
        line((0.0, 0.0), (2.0, 0.0)),
        line((2.0, 0.0), (2.0, 4.0)),
        line((2.0, 4.0), (0.0, 4.0)),
        line((0.0, 4.0), (0.0, 0.0)),
        SketchGeometry::circle(Point2::new(9.0, 9.0), Length::new(1.0).unwrap()).unwrap(),
    ];
    let (placements, sketches, sketch_entities, curves) = sketch_of(shapes);
    let (archive, _, headers, entities) = fixture_with_member_ring(&[1, 2, 3, 99], [0, 1, 1]);
    let mut groups = [profile_group(8, 9, 100)];
    let scope = history_scope(
        &format!("{STREAM}:scope#8"),
        DesignFeatureKind::Revolve,
        8,
        Some(2),
        Some(1),
    );
    let mut stored = cadmpeg_core::json!({
        "operation": operation, "operation_offset": 1,
        "angle": angle, "angle_record_index": 20, "angle_offset": 2
    });
    if let Some(solid) = solid {
        stored["solid"] = solid.into();
    }
    let stored = cadmpeg_core::serde_erase::json::from_value(stored).unwrap();
    let mut after = AsmHistoricalTopology::default();
    add_body(&mut after, 1000, &DISC);
    let mut state = linked_state(2, Some(1));
    state.1 = Some(after);
    let histories = [history(
        "stream:history".into(),
        0,
        None,
        false,
        vec![state, linked_state(1, None)],
    )];
    let mut revolutions = [Revolution {
        scope: &scope,
        stored: &stored,
        group: groups[0].id.clone(),
        profile: None,
        inferred: false,
        axis_stored: axis.is_some(),
        axis,
        axis_sense: None,
        face_against: None,
        side_faces: None,
        elsewhere,
    }];
    let resolution = SketchProfileResolution {
        entities: &entities,
        histories: &histories,
        ..super::planar_resolution(&[], &placements, &curves, &sketches, &sketch_entities)
    };
    let header_index =
        crate::design::decode::operands::face_sources::indexed_operand_headers(&headers);
    let bound = with_scan(&archive, |scan| {
        bind_loft_and_revolve_sketch_selections(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            &ProfileGeometryWork::new(),
            scan,
            &mut groups,
            &header_index,
            &resolution,
            (std::slice::from_ref(&scope), &mut revolutions),
        )
        .unwrap()
    });
    let codes = bound.losses.iter().map(|loss| loss.code.to_string());
    let codes = codes.collect();
    let [revolution] = revolutions;
    let profile = match revolution.profile {
        Some(ProfileRef::Planar(profile)) => Some(profile),
        _ => None,
    };
    Bound {
        profile,
        axis: revolution.axis,
        sense: revolution.axis_sense,
        codes,
    }
}

#[test]
fn a_line_that_the_axis_selection_stores_comes_before_the_axis_of_the_body() {
    let of_body = bind_about(None, "new_body", TAU, None, false).axis.unwrap();
    let mut stored = of_body.clone();
    stored.direction = of_body.direction.negated();
    let bound = bind_about(Some(stored.clone()), "new_body", TAU, None, false);
    assert!(matches!(
        bound.profile,
        Some(PlanarProfileRef::SketchRegions { .. })
    ));
    assert_eq!((bound.axis, bound.sense), (Some(stored.clone()), None));

    stored.origin = FinitePoint3::new(Point3::new(0.0, 1.0, 0.0)).unwrap();
    let bound = bind_about(Some(stored.clone()), "new_body", TAU, None, false);
    assert!(matches!(
        bound.profile,
        Some(PlanarProfileRef::SketchSelection { .. })
    ));
    assert_eq!((bound.axis, bound.sense), (Some(stored), None));
}

#[test]
fn a_full_turn_that_makes_a_body_states_its_profile_and_its_axis() {
    for solid in [None, Some(true)] {
        let (profile, axis, codes) = bind("new_body", TAU, solid, false);
        let Some(PlanarProfileRef::SketchRegions { regions, .. }) = profile else {
            panic!("regions: {codes:?}");
        };
        let [region] = regions.as_slice() else {
            panic!("one region: {regions:?}");
        };
        assert_eq!(region.trimmed_uses().count(), 4);
        assert_eq!(axis, Some(DesignAxisSense::NewBody));
        let assumed = F3dLossCode::FeatureProfileTransitionRegionAssumed;
        assert_eq!(codes, [assumed.kind().to_string()]);
    }
}

#[test]
fn a_turn_without_a_whole_body_beside_its_sketch_keeps_its_native_profile() {
    for (operation, angle, solid, elsewhere) in [
        ("new_body", 3.0, None, false),
        ("new_body", TAU, Some(false), false),
        ("join", TAU, None, false),
        ("cut", TAU, None, false),
        ("new_body", TAU, None, true),
    ] {
        let case = format!("{operation} {angle} {solid:?} {elsewhere}");
        let (profile, axis, codes) = bind(operation, angle, solid, elsewhere);
        assert!(
            matches!(profile, Some(PlanarProfileRef::SketchSelection { .. })),
            "{case}"
        );
        assert_eq!(axis, None, "{case}");
        let native = F3dLossCode::FeatureProfileRegionUnresolved;
        assert_eq!(codes, [native.kind().to_string()], "{case}");
    }
}
