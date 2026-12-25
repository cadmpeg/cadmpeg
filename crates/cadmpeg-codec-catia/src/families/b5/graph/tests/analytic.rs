// SPDX-License-Identifier: Apache-2.0

use crate::families::b5::graph::tests::{object_stream_pcurve, parse_extrusion_surface};
use crate::families::b5::graph::{
    analytic_offset_magnitude_agrees, counted_cardinality, is_referenced_geometry_class,
    parse_offset_surface, parse_profile, parse_sphere_great_circle_pcurve, parse_surface,
    surface_alias_target, B5ExtrusionDirectrix, B5ExtrusionSurface, B5OffsetSurface,
    B5OpaquePcurve, B5Pcurve, B5PcurveParameterization, B5Profile, B5Record,
    B5SphereGreatCirclePcurve, B5Surface,
};
use crate::wire;
use cadmpeg_ir::geometry::nurbs::NurbsSurface;
use std::collections::{BTreeMap, HashMap};

const OUTSIDE_DIRECTRIX_MARGIN: f64 = 1.0e-9;

fn evaluate_pcurve(pcurve: &B5Pcurve, parameter: f64) -> Option<[f64; 2]> {
    crate::test_support::with_service_context(|ctx| {
        super::super::evaluate_pcurve(ctx, pcurve, parameter)
    })
    .expect("evaluate pcurve")
}

use super::super::parse_line_pcurve;

use super::super::parse_circle_pcurve;

use super::super::parse_class_1a_pcurve;

#[allow(clippy::too_many_arguments)]
fn rational_arc_pcurve(
    record: &B5Record,
    surface: u32,
    center: [f64; 2],
    reference_x: [f64; 2],
    reference_y: [f64; 2],
    radius: f64,
    parameter_range: [f64; 2],
    angle_range: [f64; 2],
) -> Option<B5Pcurve> {
    super::super::rational_arc_pcurve(crate::families::b5::graph::RationalArcPcurveInputs {
        record,
        surface,
        center,
        reference_x,
        reference_y,
        radius,
        parameter_range,
        angle_range,
        stations: &[],
    })
}

use super::super::parse_opaque_pcurve;

#[test]
fn circle_pcurve_rejects_unbounded_subdivision_counts() {
    let mut payload = vec![0x81, 0x81];
    payload.extend_from_slice(&[0; 16]);
    payload.extend_from_slice(&[0x05, 0x05]);
    for value in [1.0e-300, 0.0, 1.0, 1.0, 0.0] {
        payload.extend_from_slice(&f64::to_le_bytes(value));
    }
    let record = B5Record {
        offset: 0,
        family: 0xb5,
        class: 0x19,
        object_id: 0,
        payload,
    };
    assert!(parse_circle_pcurve(&record, &[]).is_none());
}

#[test]
fn rational_arc_pcurve_retains_an_interior_knot_in_a_wide_parameter_range() {
    let record = B5Record {
        offset: 0,
        family: 0xb5,
        class: 0x19,
        object_id: 7,
        payload: Vec::new(),
    };
    let pcurve = rational_arc_pcurve(
        &record,
        1,
        [0.0, 0.0],
        [1.0, 0.0],
        [0.0, 1.0],
        1.0,
        [-f64::MAX, f64::MAX],
        [0.0, std::f64::consts::PI],
    )
    .expect("wide parameter interval has finite interior knot");
    assert_eq!(
        pcurve
            .distinct_knots
            .iter()
            .map(|knot| knot.get())
            .collect::<Vec<_>>(),
        vec![-f64::MAX, 0.0, f64::MAX]
    );
}

#[test]
fn sparse_reference_tokens_fill_selected_id_bytes() {
    let mut position = 0;
    assert_eq!(
        wire::tokens::object_ref(&[0x28, 0x34, 0x02], &mut position),
        Some(0x02_0034)
    );
    assert_eq!(position, 3);
    position = 0;
    assert_eq!(
        wire::tokens::object_ref(&[0x20, 0x07], &mut position),
        Some(0x07_0000)
    );
    assert_eq!(position, 2);
    position = 0;
    assert_eq!(wire::tokens::object_ref(&[0x8b], &mut position), Some(11));
    assert_eq!(position, 1);
}

#[test]
fn counted_cardinality_widens_with_reference_tokens() {
    let mut position = 0;
    assert_eq!(counted_cardinality(&[0x81], &mut position), Some(1));
    assert_eq!(position, 1);
    position = 0;
    assert_eq!(counted_cardinality(&[0x08, 0x81], &mut position), Some(129));
    assert_eq!(position, 2);
    position = 0;
    assert_eq!(
        counted_cardinality(&[0x18, 0x35, 0x01], &mut position),
        Some(309)
    );
    assert_eq!(position, 3);
}

#[test]
fn revolution_surface_requires_complete_sparse_reference_chart() {
    let mut payload = vec![0; 175];
    payload[0] = 0x81;
    payload[1..4].copy_from_slice(&[0x30, 0x86, 0x16]);
    payload[4..12].copy_from_slice(&1.0f64.to_le_bytes());
    payload[28..36].copy_from_slice(&1.0f64.to_le_bytes());
    payload[60..68].copy_from_slice(&1.0f64.to_le_bytes());
    payload[92..100].copy_from_slice(&1.0f64.to_le_bytes());
    for (offset, value) in [
        (100, 0.0f64),
        (108, 2.0 * std::f64::consts::PI),
        (116, -1.0),
        (124, 1.0),
        (134, 2.0),
        (142, 1.0),
        (150, 1.0),
        (158, 0.0),
        (167, std::f64::consts::PI),
    ] {
        payload[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
    }
    payload[132..134].copy_from_slice(&[0x05, 0x05]);
    payload[166] = 0x01;
    let record = B5Record {
        offset: 0,
        family: 0xb5,
        class: 0x2d,
        object_id: 0x16_8601,
        payload,
    };
    assert_eq!(
        parse_surface(&record),
        Some(B5Surface::Revolution {
            profile_curve: 0x16_8600,
            axis_origin: crate::test_support::test_b5::point([1.0, 0.0, 0.0]),
            axis_direction: crate::test_support::test_b5::unit([0.0, 0.0, 1.0]),
            profile_range: crate::test_support::test_b5::increasing([-1.0, 1.0]),
            angular_range: crate::test_support::test_b5::increasing([
                0.0,
                2.0 * std::f64::consts::PI
            ]),
            angular_scale: crate::test_support::test_b5::positive(2.0)
        })
    );
    let mut left_handed = record.clone();
    left_handed.payload[92..100].copy_from_slice(&(-1.0f64).to_le_bytes());
    assert_eq!(parse_surface(&left_handed), None);
    let mut wrong_lead = record.clone();
    wrong_lead.payload[0] = 0x80;
    assert_eq!(parse_surface(&wrong_lead), None);
    let mut away_from_zero = record.clone();
    away_from_zero.payload[100..108].copy_from_slice(&1.0f64.to_le_bytes());
    away_from_zero.payload[167..175].copy_from_slice(&(std::f64::consts::PI + 0.5).to_le_bytes());
    assert!(matches!(
        parse_surface(&away_from_zero),
        Some(B5Surface::Revolution { angular_range, .. })
            if angular_range.endpoints() == [1.0, 2.0 * std::f64::consts::PI]
    ));
    let mut over_one_turn = record;
    over_one_turn.payload[134..142].copy_from_slice(&0.5f64.to_le_bytes());
    assert_eq!(parse_surface(&over_one_turn), None);
}

#[test]
fn line_profile_requires_its_complete_unit_metric_chart() {
    let mut payload = vec![0; 73];
    payload[0] = 0x80;
    for (offset, values) in [(1, [1.0f64, 2.0, 3.0]), (25, [0.0, 0.0, 1.0])] {
        for (index, value) in values.into_iter().enumerate() {
            payload[offset + 8 * index..offset + 8 * index + 8]
                .copy_from_slice(&value.to_le_bytes());
        }
    }
    payload[49..57].copy_from_slice(&1.0f64.to_le_bytes());
    payload[57..65].copy_from_slice(&(-2.0f64).to_le_bytes());
    payload[65..73].copy_from_slice(&4.0f64.to_le_bytes());
    let record = B5Record {
        offset: 0,
        family: 0xb5,
        class: 0x0e,
        object_id: 7,
        payload,
    };
    assert_eq!(
        parse_profile(&record),
        Some(B5Profile::Line {
            point: crate::test_support::test_b5::point([1.0, 2.0, 3.0]),
            direction: crate::test_support::test_b5::exact_unit([0.0, 0.0, 1.0]),
            parameter_range: crate::test_support::test_b5::increasing([-2.0, 4.0]),
        })
    );

    let mut nonunit = record.clone();
    nonunit.payload[41..49].copy_from_slice(&2.0f64.to_le_bytes());
    assert_eq!(parse_profile(&nonunit), None);
    let mut wrong_metric = record.clone();
    wrong_metric.payload[49..57].copy_from_slice(&2.0f64.to_le_bytes());
    assert_eq!(parse_profile(&wrong_metric), None);
    let mut unordered = record.clone();
    unordered.payload[65..73].copy_from_slice(&(-3.0f64).to_le_bytes());
    assert_eq!(parse_profile(&unordered), None);
    let mut wrong_lead = record;
    wrong_lead.payload[0] = 0x81;
    assert_eq!(parse_profile(&wrong_lead), None);
}

#[test]
fn arc_profile_requires_its_complete_centered_periodic_chart() {
    let mut payload = vec![0; 113];
    payload[0] = 0x80;
    for (offset, values) in [
        (1, [1.0f64, 2.0, 3.0]),
        (25, [1.0, 0.0, 0.0]),
        (49, [0.0, 1.0, 0.0]),
    ] {
        for (index, value) in values.into_iter().enumerate() {
            payload[offset + 8 * index..offset + 8 * index + 8]
                .copy_from_slice(&value.to_le_bytes());
        }
    }
    let radius = 2.0f64;
    let parameter_range = [0.5 * radius, 1.5 * radius];
    let chart_origin =
        (parameter_range[0] + parameter_range[1]) * 0.5 - std::f64::consts::PI * radius;
    payload[73..81].copy_from_slice(&radius.to_le_bytes());
    payload[81..89].copy_from_slice(&parameter_range[0].to_le_bytes());
    payload[89..97].copy_from_slice(&parameter_range[1].to_le_bytes());
    payload[97..105].copy_from_slice(&1.0f64.to_le_bytes());
    payload[105..113].copy_from_slice(&chart_origin.to_le_bytes());
    let record = B5Record {
        offset: 0,
        family: 0xb5,
        class: 0x0f,
        object_id: 8,
        payload,
    };
    assert_eq!(
        parse_profile(&record),
        Some(B5Profile::Arc {
            center: crate::test_support::test_b5::point([1.0, 2.0, 3.0]),
            direction_x: crate::test_support::test_b5::exact_unit([1.0, 0.0, 0.0]),
            direction_y: crate::test_support::test_b5::exact_unit([0.0, 1.0, 0.0]),
            radius: crate::test_support::test_b5::positive_length(radius),
            parameter_range: crate::test_support::test_b5::increasing(parameter_range),
        })
    );

    let mut nonorthogonal = record.clone();
    nonorthogonal.payload[49..57].copy_from_slice(&1.0f64.to_le_bytes());
    assert_eq!(parse_profile(&nonorthogonal), None);
    let mut overlong = record.clone();
    overlong.payload[89..97].copy_from_slice(
        &(parameter_range[0] + std::f64::consts::TAU * radius + 1.0).to_le_bytes(),
    );
    assert_eq!(parse_profile(&overlong), None);
    let mut wrong_fixed = record.clone();
    wrong_fixed.payload[97..105].copy_from_slice(&0.0f64.to_le_bytes());
    assert_eq!(parse_profile(&wrong_fixed), None);
    let mut wrong_origin = record;
    wrong_origin.payload[105..113].copy_from_slice(&0.0f64.to_le_bytes());
    assert_eq!(parse_profile(&wrong_origin), None);
}

#[test]
fn cone_surface_reads_the_native_slant_chart() {
    let mut payload = vec![0; 185];
    payload[0] = 0x80;
    for (offset, values) in [
        (1, [1.0f64, 2.0, 3.0]),
        (25, [1.0, 0.0, 0.0]),
        (49, [0.0, 1.0, 0.0]),
        (73, [0.0, 0.0, 1.0]),
    ] {
        for (index, value) in values.into_iter().enumerate() {
            payload[offset + 8 * index..offset + 8 * index + 8]
                .copy_from_slice(&value.to_le_bytes());
        }
    }
    for (offset, value) in [
        (97, 0.25f64),
        (105, 4.0),
        (113, 0.5),
        (121, 0.5 + std::f64::consts::PI),
        (129, 0.0),
        (137, 8.0),
        (145, 3.0),
        (153, 1.0),
        (169, 0.5 - std::f64::consts::FRAC_PI_2),
        (177, 0.5 + 3.0 * std::f64::consts::FRAC_PI_2),
    ] {
        payload[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
    }
    let record = B5Record {
        offset: 0,
        family: 0xb5,
        class: 0x29,
        object_id: 7,
        payload,
    };
    assert_eq!(
        parse_surface(&record),
        Some(B5Surface::Cone {
            origin: crate::test_support::test_b5::point([1.0, 2.0, 3.0]),
            frame: crate::test_support::test_b5::frame([0.0, 0.0, 1.0], [1.0, 0.0, 0.0]),
            direction_y: crate::test_support::test_b5::unit([0.0, 1.0, 0.0]),
            radial_angle: crate::test_support::test_b5::positive_angle(0.25),
            reference_radius: crate::test_support::test_b5::finite(4.0),
            slant_shift: crate::test_support::test_b5::finite(0.0),
            angular_range: crate::test_support::test_b5::increasing([
                0.5,
                0.5 + std::f64::consts::PI
            ]),
            slant_range: crate::test_support::test_b5::increasing([0.0, 8.0]),
            angular_scale: crate::test_support::test_b5::positive(3.0),
            angular_domain: crate::test_support::test_b5::increasing([
                0.5 - std::f64::consts::FRAC_PI_2,
                0.5 + 3.0 * std::f64::consts::FRAC_PI_2,
            ]),
            surface: Some(
                cadmpeg_ir::geometry::analytic::ConeSurface::try_new(
                    cadmpeg_ir::math::Point3::new(1.0, 2.0, 3.0),
                    cadmpeg_ir::math::Vector3::new(0.0, 0.0, 1.0),
                    cadmpeg_ir::math::Vector3::new(1.0, 0.0, 0.0),
                    4.0,
                    1.0,
                    std::f64::consts::FRAC_PI_2 - 0.25,
                )
                .expect("the origin-chart cone carrier"),
            ),
        })
    );

    let mut opposite_handed = record.clone();
    opposite_handed.payload[89..97].copy_from_slice(&(-1.0f64).to_le_bytes());
    assert!(parse_surface(&opposite_handed).is_some());

    let mut malformed = record.clone();
    malformed.payload[169..177].copy_from_slice(&0.0f64.to_le_bytes());
    assert_eq!(parse_surface(&malformed), None);
    let mut degenerate = record.clone();
    degenerate.payload[97..105].copy_from_slice(&0.0_f64.to_le_bytes());
    assert_eq!(parse_surface(&degenerate), None);
    let mut nonunit = record.clone();
    nonunit.payload[25..33].copy_from_slice(&2.0f64.to_le_bytes());
    assert_eq!(parse_surface(&nonunit), None);
    let mut nonorthogonal = record.clone();
    nonorthogonal.payload[49..57].copy_from_slice(&1.0f64.to_le_bytes());
    assert_eq!(parse_surface(&nonorthogonal), None);
    let mut invalid_axis = record.clone();
    invalid_axis.payload[73..81].copy_from_slice(&1.0f64.to_le_bytes());
    assert_eq!(parse_surface(&invalid_axis), None);
    let mut wrong_lead = record;
    wrong_lead.payload[0] = 0x81;
    assert_eq!(parse_surface(&wrong_lead), None);
}

#[test]
fn plane_surface_requires_complete_unit_chart_frame() {
    let mut payload = vec![0; 121];
    payload[0] = 0x80;
    for (offset, value) in [
        (1usize, 1.0f64),
        (9, 2.0),
        (17, 3.0),
        (25, 1.0),
        (57, 1.0),
        (73, 1.0),
        (81, 1.0),
        (89, -4.0),
        (97, 8.0),
        (105, -2.0),
        (113, 6.0),
    ] {
        payload[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
    }
    let record = B5Record {
        offset: 0,
        family: 0xb5,
        class: 0x27,
        object_id: 7,
        payload,
    };
    assert_eq!(
        parse_surface(&record),
        Some(B5Surface::Plane {
            origin: crate::test_support::test_b5::point([1.0, 2.0, 3.0]),
            frame: crate::test_support::test_b5::plane_frame([1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
            direction_v: crate::test_support::test_b5::exact_unit([0.0, 1.0, 0.0]),
            u_range: crate::test_support::test_b5::increasing([-4.0, 8.0]),
            v_range: crate::test_support::test_b5::increasing([-2.0, 6.0])
        })
    );
    let mut wrong_family = record.clone();
    wrong_family.family = 0xa8;
    assert_eq!(parse_surface(&wrong_family), None);

    let mut nonunit = record.clone();
    nonunit.payload[25..33].copy_from_slice(&2.0f64.to_le_bytes());
    assert_eq!(parse_surface(&nonunit), None);
    let mut parallel = record.clone();
    parallel.payload[49..57].copy_from_slice(&1.0f64.to_le_bytes());
    parallel.payload[57..65].copy_from_slice(&0.0f64.to_le_bytes());
    assert_eq!(parse_surface(&parallel), None);
    let mut reversed_range = record;
    reversed_range.payload[97..105].copy_from_slice(&(-5.0f64).to_le_bytes());
    assert_eq!(parse_surface(&reversed_range), None);
}

#[test]
fn cylinder_surface_retains_independent_angular_gauge_and_domain() {
    let radius = 6.0;
    let angular_factor = 2.0;
    let angular_scale = radius / angular_factor;
    let chart_origin = 1.0;
    let mut payload = vec![0; 137];
    payload[0] = 0x80;
    for (offset, value) in [
        (1usize, 1.0f64),
        (9, 2.0),
        (17, 3.0),
        (25, 1.0),
        (57, 1.0),
        (73, radius),
        (81, 2.0),
        (89, 10.0),
        (97, -4.0),
        (105, 5.0),
        (113, angular_factor),
        (121, 1.0),
        (129, chart_origin),
    ] {
        payload[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
    }
    let record = B5Record {
        offset: 0,
        family: 0xb5,
        class: 0x28,
        object_id: 7,
        payload,
    };
    assert_eq!(
        parse_surface(&record),
        Some(B5Surface::Cylinder {
            origin: crate::test_support::test_b5::point([1.0, 2.0, 3.0]),
            frame: crate::test_support::test_b5::frame([0.0, 0.0, 1.0], [1.0, 0.0, 0.0]),
            radius: crate::test_support::test_b5::positive_length(radius),
            u_range: crate::test_support::test_b5::increasing([2.0, 10.0]),
            v_range: crate::test_support::test_b5::increasing([-4.0, 5.0]),
            angular_scale: crate::test_support::test_b5::finite(angular_scale),
            chart_origin: crate::test_support::test_b5::finite(chart_origin)
        })
    );

    let mut outside_domain = record.clone();
    outside_domain.payload[89..97].copy_from_slice(
        &(chart_origin + std::f64::consts::TAU * angular_scale + 1.0).to_le_bytes(),
    );
    assert_eq!(parse_surface(&outside_domain), None);

    let mut overflowing_domain = record.clone();
    overflowing_domain.payload[73..81].copy_from_slice(&f64::MAX.to_le_bytes());
    overflowing_domain.payload[113..121].copy_from_slice(&1.0f64.to_le_bytes());
    assert_eq!(parse_surface(&overflowing_domain), None);

    let mut wrong_fixed_scalar = record;
    wrong_fixed_scalar.payload[121..129].copy_from_slice(&2.0f64.to_le_bytes());
    assert_eq!(parse_surface(&wrong_fixed_scalar), None);
}

#[test]
fn sphere_surface_validates_radius_scaled_frame_and_chart() {
    let construction_radius = 3.0;
    let azimuth_range = [0.0, 1.0];
    let chart_origin =
        construction_radius * ((azimuth_range[0] + azimuth_range[1]) * 0.5 - std::f64::consts::PI);
    let mut payload = vec![0; 153];
    payload[0] = 0x80;
    for (offset, value) in [
        (1usize, 1.0f64),
        (9, 2.0),
        (17, 3.0),
        (25, 2.0),
        (57, 2.0),
        (89, 2.0),
        (97, 2.0),
        (105, 0.0),
        (113, 1.0),
        (121, -1.0),
        (129, 1.0),
        (137, construction_radius),
        (145, chart_origin),
    ] {
        payload[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
    }
    let record = B5Record {
        offset: 0,
        family: 0xb5,
        class: 0x2a,
        object_id: 7,
        payload,
    };
    assert_eq!(
        parse_surface(&record),
        Some(B5Surface::Sphere {
            center: crate::test_support::test_b5::point([1.0, 2.0, 3.0]),
            frame: crate::test_support::test_b5::frame([0.0, 0.0, 1.0], [1.0, 0.0, 0.0]),
            direction_y: crate::test_support::test_b5::unit([0.0, 1.0, 0.0]),
            radius: crate::test_support::test_b5::positive_length(2.0),
            azimuth_range: crate::test_support::test_b5::increasing(azimuth_range),
            latitude_range: crate::test_support::test_b5::increasing([-1.0, 1.0]),
            construction_radius: crate::test_support::test_b5::positive_length(construction_radius),
            chart_origin: crate::test_support::test_b5::finite(chart_origin)
        })
    );
    let tiny_radius = 1e-200_f64;
    let mut tiny = record.clone();
    for (offset, value) in [
        (25usize, tiny_radius),
        (57, tiny_radius),
        (89, tiny_radius),
        (97, tiny_radius),
    ] {
        tiny.payload[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
    }
    assert!(matches!(
        parse_surface(&tiny),
        Some(B5Surface::Sphere {
            frame,
            direction_y,
            radius,
            ..
        }) if frame == crate::test_support::test_b5::frame([0.0, 0.0, 1.0], [1.0, 0.0, 0.0])
            && direction_y == crate::test_support::test_b5::unit([0.0, 1.0, 0.0])
            && radius.get() == tiny_radius
    ));
    tiny.payload[25..33].copy_from_slice(&(2.0 * tiny_radius).to_le_bytes());
    assert_eq!(parse_surface(&tiny), None);

    let tiny_construction_radius = 1e-200_f64;
    let tiny_chart_origin = tiny_construction_radius
        * ((azimuth_range[0] + azimuth_range[1]) * 0.5 - std::f64::consts::PI);
    let mut tiny_chart = record.clone();
    tiny_chart.payload[137..145].copy_from_slice(&tiny_construction_radius.to_le_bytes());
    tiny_chart.payload[145..153].copy_from_slice(&tiny_chart_origin.to_le_bytes());
    assert!(parse_surface(&tiny_chart).is_some());
    tiny_chart.payload[145..153].copy_from_slice(&(tiny_chart_origin + f64::EPSILON).to_le_bytes());
    assert!(parse_surface(&tiny_chart).is_some());
    tiny_chart.payload[145..153].copy_from_slice(&1e-12_f64.to_le_bytes());
    assert_eq!(parse_surface(&tiny_chart), None);

    let mut left_handed = record.clone();
    left_handed.payload[89..97].copy_from_slice(&(-2.0f64).to_le_bytes());
    assert_eq!(parse_surface(&left_handed), None);

    let mut overlong_azimuth = record.clone();
    overlong_azimuth.payload[113..121]
        .copy_from_slice(&(std::f64::consts::TAU + 1.0).to_le_bytes());
    assert_eq!(parse_surface(&overlong_azimuth), None);

    let mut invalid_latitude = record.clone();
    invalid_latitude.payload[121..129].copy_from_slice(&(-std::f64::consts::PI).to_le_bytes());
    assert_eq!(parse_surface(&invalid_latitude), None);

    let mut wrong_chart_origin = record;
    wrong_chart_origin.payload[145..153].copy_from_slice(&0.0f64.to_le_bytes());
    assert_eq!(parse_surface(&wrong_chart_origin), None);
}

#[test]
fn torus_surface_separates_geometric_radii_from_chart_scales() {
    let mut payload = vec![0; 201];
    payload[0] = 0x80;
    for (offset, values) in [
        (1, [1.0f64, 2.0, 3.0]),
        (25, [1.0, 0.0, 0.0]),
        (49, [0.0, 1.0, 0.0]),
        (73, [0.0, 0.0, 1.0]),
    ] {
        for (index, value) in values.into_iter().enumerate() {
            payload[offset + 8 * index..offset + 8 * index + 8]
                .copy_from_slice(&value.to_le_bytes());
        }
    }
    payload[97..105].copy_from_slice(&5.0f64.to_le_bytes());
    payload[105..113].copy_from_slice(&2.0f64.to_le_bytes());
    for (offset, value) in [
        (113, 0.0),
        (121, std::f64::consts::TAU),
        (129, 0.0),
        (137, std::f64::consts::TAU),
        (145, 0.0),
        (153, std::f64::consts::PI),
        (161, -std::f64::consts::FRAC_PI_2),
        (169, 3.0 * std::f64::consts::FRAC_PI_2),
    ] {
        payload[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
    }
    payload[177..185].copy_from_slice(&4.0f64.to_le_bytes());
    payload[185..193].copy_from_slice(&3.0f64.to_le_bytes());
    let record = B5Record {
        offset: 0,
        family: 0xb5,
        class: 0x2b,
        object_id: 7,
        payload,
    };
    assert_eq!(
        parse_surface(&record),
        Some(B5Surface::Torus {
            center: crate::test_support::test_b5::point([1.0, 2.0, 3.0]),
            frame: crate::test_support::test_b5::frame([0.0, 0.0, 1.0], [1.0, 0.0, 0.0]),
            direction_y: crate::test_support::test_b5::exact_unit([0.0, 1.0, 0.0]),
            major_radius: crate::test_support::test_b5::positive_length(5.0),
            minor_radius: crate::test_support::test_b5::positive_length(2.0),
            major_angular_range: crate::test_support::test_b5::increasing([
                0.0,
                std::f64::consts::TAU
            ]),
            major_angular_domain: crate::test_support::test_b5::increasing([
                0.0,
                std::f64::consts::TAU
            ]),
            minor_angular_range: crate::test_support::test_b5::increasing([
                0.0,
                std::f64::consts::PI
            ]),
            minor_angular_domain: crate::test_support::test_b5::increasing([
                -std::f64::consts::FRAC_PI_2,
                3.0 * std::f64::consts::FRAC_PI_2,
            ]),
            major_scale: crate::test_support::test_b5::positive(4.0),
            minor_scale: crate::test_support::test_b5::positive(3.0)
        })
    );

    let mut malformed = record.clone();
    malformed.payload[129..137].copy_from_slice(&0.5f64.to_le_bytes());
    assert_eq!(parse_surface(&malformed), None);
    let mut left_handed = record.clone();
    left_handed.payload[89..97].copy_from_slice(&(-1.0f64).to_le_bytes());
    let Some(B5Surface::Torus {
        frame, direction_y, ..
    }) = parse_surface(&left_handed)
    else {
        panic!("torus with an opposite axis");
    };
    assert_eq!(frame.axis().as_raw().z, -1.0);
    assert_eq!(frame.reference().as_raw().x, 1.0);
    assert_eq!(direction_y.get(), [0.0, 1.0, 0.0]);
    let mut skewed = record.clone();
    skewed.payload[73..81].copy_from_slice(&1.0f64.to_le_bytes());
    assert_eq!(parse_surface(&skewed), None);
    let mut wrong_lead = record.clone();
    wrong_lead.payload[0] = 0x81;
    assert_eq!(parse_surface(&wrong_lead), None);
    let mut full_turn_shift = record.clone();
    full_turn_shift.payload[193..201].copy_from_slice(&(-std::f64::consts::TAU).to_le_bytes());
    assert_eq!(parse_surface(&full_turn_shift), parse_surface(&record));
    let mut nonzero_tail = record.clone();
    nonzero_tail.payload[200] = 1;
    assert_eq!(parse_surface(&nonzero_tail), None);

    let mut crossing = record;
    let limit = (-0.5_f64).acos();
    for (offset, value) in [
        (97, 1.0),
        (105, 2.0),
        (145, -1.0),
        (153, 2.0),
        (161, -limit),
        (169, limit),
    ] {
        crossing.payload[offset..offset + 8].copy_from_slice(&f64::to_le_bytes(value));
    }
    assert!(matches!(
        parse_surface(&crossing),
        Some(B5Surface::Torus { minor_angular_domain, .. })
            if minor_angular_domain.endpoints() == [-limit, limit]
    ));
    crossing.payload[169..177].copy_from_slice(&(limit + 0.1).to_le_bytes());
    assert_eq!(parse_surface(&crossing), None);
}

#[test]
fn torus_frames_admit_the_native_1e12_distance_band() {
    let mut payload = vec![0; 201];
    payload[0] = 0x80;
    let set = |payload: &mut Vec<u8>, offset: usize, values: &[f64]| {
        for (index, value) in values.iter().enumerate() {
            payload[offset + 8 * index..offset + 8 * index + 8]
                .copy_from_slice(&value.to_le_bytes());
        }
    };
    set(&mut payload, 1, &[1.0, 2.0, 3.0]);
    set(&mut payload, 25, &[1.0, 0.0, 0.0]);
    set(&mut payload, 49, &[0.0, 1.0, 0.0]);
    set(
        &mut payload,
        97,
        &[
            5.0,
            2.0,
            0.0,
            std::f64::consts::TAU,
            0.0,
            std::f64::consts::TAU,
            0.0,
            std::f64::consts::PI,
            -std::f64::consts::FRAC_PI_2,
            3.0 * std::f64::consts::FRAC_PI_2,
            4.0,
            3.0,
        ],
    );
    let torus = |axis: [f64; 3]| {
        let mut payload = payload.clone();
        set(&mut payload, 73, &axis);
        parse_surface(&B5Record {
            offset: 0,
            family: 0xb5,
            class: 0x2b,
            object_id: 7,
            payload,
        })
    };
    // One component 0.9e-12 from the cross product is inside the native
    // 1e-12 distance. The frame holds the stored axis and direction_x.
    let axis = [0.0, 0.9e-12, 1.0];
    let Some(B5Surface::Torus { frame, .. }) = torus(axis) else {
        panic!("the torus frame is admitted");
    };
    assert_eq!(
        *frame.axis().as_raw(),
        cadmpeg_ir::math::Vector3::from(axis)
    );
    assert_eq!(
        *frame.reference().as_raw(),
        cadmpeg_ir::math::Vector3::new(1.0, 0.0, 0.0)
    );
    // One component 1.5e-12 from the cross product: inside the cone's 2e-12
    // band, outside the torus's 1e-12 band.
    assert_eq!(torus([0.0, 1.5e-12, 1.0]), None);
}

#[test]
fn line_pcurve_decodes_every_complete_mode() {
    let record = |mode: u8, values: &[f64]| {
        let mut payload = vec![0x81, 0x82, mode];
        for value in values {
            payload.extend_from_slice(&value.to_le_bytes());
        }
        B5Record {
            offset: 0,
            family: 0xb5,
            class: 0x18,
            object_id: 7,
            payload,
        }
    };

    let general = parse_line_pcurve(&record(0x01, &[2.0, 3.0, 4.0, -2.0, 1.0, 5.0]), &[])
        .expect("general line pcurve");
    assert_eq!(general.surface, 2);
    assert_eq!(
        general.distinct_knots,
        crate::test_support::test_b5::finite_lane(&[1.0, 5.0])
    );
    assert_eq!(general.control_points, [[6.0, 1.0], [22.0, -7.0]]);
    let tiny = parse_line_pcurve(&record(0x01, &[0.0, 0.0, 1e-200, -1e-200, 1.0, 5.0]), &[])
        .expect("tiny nonzero line direction");
    assert_eq!(tiny.control_points, [[1e-200, -1e-200], [5e-200, -5e-200]]);
    let mut wrong_family = record(0x01, &[2.0, 3.0, 4.0, -2.0, 1.0, 5.0]);
    wrong_family.family = 0xa8;
    assert!(parse_line_pcurve(&wrong_family, &[]).is_none());

    let constant_u =
        parse_line_pcurve(&record(0x05, &[3.0, -2.0, 7.0]), &[]).expect("constant-U pcurve");
    assert_eq!(
        constant_u.distinct_knots,
        crate::test_support::test_b5::finite_lane(&[-2.0, 7.0])
    );
    assert_eq!(constant_u.control_points, [[3.0, -2.0], [3.0, 7.0]]);

    let constant_v =
        parse_line_pcurve(&record(0x09, &[3.0, -2.0, 7.0]), &[]).expect("constant-V pcurve");
    assert_eq!(
        constant_v.distinct_knots,
        crate::test_support::test_b5::finite_lane(&[-2.0, 7.0])
    );
    assert_eq!(constant_v.control_points, [[-2.0, 3.0], [7.0, 3.0]]);

    let stations = crate::test_support::test_b5::finite_lane(&[-9.0, 7.0, 12.0]);
    let widened = parse_line_pcurve(&record(0x09, &[3.0, -2.0, 7.0]), &stations)
        .expect("stations outside the stored interval");
    assert_eq!(
        widened.distinct_knots,
        crate::test_support::test_b5::finite_lane(&[-9.0, 12.0])
    );
    assert_eq!(widened.control_points, [[-9.0, 3.0], [12.0, 3.0]]);
}

#[test]
fn line_pcurve_rejects_degenerate_or_unclosed_payloads() {
    let record = |mode: u8, values: &[f64]| {
        let mut payload = vec![0x81, 0x82, mode];
        for value in values {
            payload.extend_from_slice(&value.to_le_bytes());
        }
        B5Record {
            offset: 0,
            family: 0xb5,
            class: 0x18,
            object_id: 7,
            payload,
        }
    };

    assert!(parse_line_pcurve(&record(0x01, &[2.0, 3.0, 0.0, 0.0, 1.0, 5.0]), &[]).is_none());
    assert!(parse_line_pcurve(&record(0x05, &[3.0, 2.0, 2.0]), &[]).is_none());
    assert!(parse_line_pcurve(&record(0x0d, &[3.0, -2.0, 7.0]), &[]).is_none());

    let mut tailed = record(0x09, &[3.0, -2.0, 7.0]);
    tailed.payload.push(0);
    assert!(parse_line_pcurve(&tailed, &[]).is_none());
}

#[test]
fn circle_pcurve_preserves_arc_length_parameterization() {
    let mut payload = vec![0x81, 0x18, 0x34, 0x12];
    for value in [0.0, 0.0, 2.0, 0.0, 2.0 * std::f64::consts::PI, 1.0, 0.0] {
        if payload.len() == 20 {
            payload.extend_from_slice(&[0x05, 0x05]);
        }
        payload.extend_from_slice(&value.to_le_bytes());
    }
    let record = B5Record {
        offset: 0,
        family: 0xb5,
        class: 0x19,
        object_id: 0x1235,
        payload,
    };
    let pcurve = parse_circle_pcurve(&record, &[]).expect("circle pcurve");
    assert_eq!(pcurve.surface, 0x1234);
    assert_eq!(pcurve.degree, 2);
    assert_eq!(
        pcurve.distinct_knots,
        crate::test_support::test_b5::finite_lane(&[
            0.0,
            std::f64::consts::PI,
            2.0 * std::f64::consts::PI
        ])
    );
    assert_eq!(pcurve.multiplicities, [3, 2, 3]);
    assert_eq!(pcurve.control_points.len(), 5);
    let weights = pcurve.weights.expect("rational weights");
    assert_eq!(weights.len(), 5);
    assert!((weights[1].get() - std::f64::consts::FRAC_1_SQRT_2).abs() < 1.0e-12);
    assert!((pcurve.control_points[0][0] - 2.0).abs() < 1.0e-12);
    assert!((pcurve.control_points[4][0] + 2.0).abs() < 1.0e-12);
    let mut wrong_family = record;
    wrong_family.family = 0xa8;
    assert!(parse_circle_pcurve(&wrong_family, &[]).is_none());
}

/// A class-`1a` arc about `(3, 4)`.
fn ellipse_record(
    semi_axes: [f64; 2],
    rotation: f64,
    range: [f64; 2],
    orientation: f64,
    period_origin: f64,
) -> B5Record {
    let mut payload = vec![0x81, 0x18, 0x34, 0x12];
    for value in [3.0_f64, 4.0] {
        payload.extend_from_slice(&value.to_le_bytes());
    }
    payload.extend_from_slice(&[0x05, 0x05]);
    for value in [
        semi_axes[0],
        semi_axes[1],
        rotation,
        range[0],
        range[1],
        orientation,
        period_origin,
    ] {
        payload.extend_from_slice(&value.to_le_bytes());
    }
    B5Record {
        offset: 0,
        family: 0xb5,
        class: 0x1a,
        object_id: 0x1235,
        payload,
    }
}

/// A class-`1a` arc with radii 4 and 3 and a major direction at a right angle
/// to U.
fn turned_ellipse(range: [f64; 2], orientation: f64, period_origin: f64) -> B5Record {
    ellipse_record(
        [4.0, 3.0],
        std::f64::consts::FRAC_PI_2,
        range,
        orientation,
        period_origin,
    )
}

/// A class-`1a` half turn from station zero.
fn half_ellipse(semi_axes: [f64; 2], rotation: f64, orientation: f64) -> B5Record {
    let end = std::f64::consts::PI * semi_axes[0].hypot(semi_axes[1]);
    ellipse_record(semi_axes, rotation, [0.0, end], orientation, -0.5 * end)
}

#[test]
fn class_1a_pcurve_is_a_rotated_ellipse_in_the_scaled_angle() {
    let half_turn = 5.0 * std::f64::consts::PI;
    let pcurve = parse_class_1a_pcurve(
        &half_ellipse([4.0, 3.0], std::f64::consts::FRAC_PI_2, 1.0),
        &[],
    )
    .expect("class-1a pcurve");
    assert_eq!(pcurve.surface, 0x1234);
    assert_eq!(pcurve.multiplicities, [3, 2, 3]);
    for (parameter, expected) in [
        (0.0, [3.0, 8.0]),
        (0.5 * half_turn, [0.0, 4.0]),
        (half_turn, [3.0, 0.0]),
    ] {
        let point = evaluate_pcurve(&pcurve, parameter).expect("ellipse point");
        assert!((point[0] - expected[0]).abs() < 1.0e-12, "{parameter}");
        assert!((point[1] - expected[1]).abs() < 1.0e-12, "{parameter}");
    }
    let reversed = parse_class_1a_pcurve(&half_ellipse([4.0, 3.0], 0.0, -1.0), &[])
        .and_then(|pcurve| evaluate_pcurve(&pcurve, 0.5 * half_turn))
        .expect("reversed ellipse point");
    assert!((reversed[0] - 3.0).abs() < 1.0e-12);
    assert!((reversed[1] - 1.0).abs() < 1.0e-12);
}

#[test]
fn class_1a_pcurve_requires_its_period_origin_and_both_half_axes() {
    let mut other_origin = half_ellipse([4.0, 3.0], 0.0, 1.0);
    let at = other_origin.payload.len() - 8;
    other_origin.payload[at..].copy_from_slice(&0.0_f64.to_le_bytes());
    assert!(parse_class_1a_pcurve(&other_origin, &[]).is_none());
    assert!(parse_class_1a_pcurve(&half_ellipse([4.0, 0.0], 0.0, 1.0), &[]).is_none());
    assert!(parse_class_1a_pcurve(&half_ellipse([4.0, 3.0], 0.0, 2.0), &[]).is_none());
    let mut wrong_family = half_ellipse([4.0, 3.0], 0.0, 1.0);
    wrong_family.family = 0xa8;
    assert!(parse_class_1a_pcurve(&wrong_family, &[]).is_none());
}

#[test]
fn an_arc_has_its_native_parameter_at_each_station() {
    let scale = 5.0;
    let half_turn = scale * std::f64::consts::PI;
    let record = turned_ellipse([0.0, half_turn], 1.0, -0.5 * half_turn);
    let angles = [0.3_f64, 1.9];
    let stations = crate::test_support::test_b5::finite_lane(&[
        0.0,
        angles[0] * scale,
        angles[1] * scale,
        half_turn,
    ]);
    let pcurve = parse_class_1a_pcurve(&record, &stations).expect("ellipse pcurve");
    for angle in angles {
        let point = evaluate_pcurve(&pcurve, angle * scale).expect("point of the ellipse");
        assert!((point[0] - (3.0 - 3.0 * angle.sin())).abs() < 1.0e-12);
        assert!((point[1] - (4.0 + 4.0 * angle.cos())).abs() < 1.0e-12);
    }
}

/// The unit plane `x = 0` with U along Y and V along Z.
fn unit_plane_record(object_id: u32) -> B5Record {
    use crate::layout::b5_plane_payload as layout;
    let mut payload = vec![0; layout::LEN];
    payload[layout::LEAD] = 0x80;
    for offset in [
        layout::DIRECTION_U + 8,
        layout::DIRECTION_V + 16,
        layout::FIXED_VALUES,
        layout::FIXED_VALUES + 8,
        layout::U_RANGE + 8,
        layout::V_RANGE + 8,
    ] {
        payload[offset..offset + 8].copy_from_slice(&1.0_f64.to_le_bytes());
    }
    B5Record {
        offset: 0,
        family: 0xb5,
        class: 0x27,
        object_id,
        payload,
    }
}

#[test]
fn a_curve_over_an_ellipse_of_a_plane_is_a_revolution_profile() {
    let scale = 5.0;
    let half_turn = scale * std::f64::consts::PI;
    let ellipse = turned_ellipse([0.0, half_turn], 1.0, -0.5 * half_turn);
    let plane = unit_plane_record(0x1234);
    let mut payload = vec![0x81, 0x18, 0x35, 0x12, 0x81, 0x01];
    for value in [1.0, 9.0, 0.0_f64] {
        payload.extend_from_slice(&value.to_le_bytes());
    }
    payload.push(0x01);
    let wrapper = B5Record {
        offset: 0,
        family: 0xb5,
        class: 0x24,
        object_id: 7,
        payload,
    };
    let by_id = HashMap::from([(0x1234, &plane), (0x1235, &ellipse), (7, &wrapper)]);
    let Some(B5Profile::Conic {
        center,
        directions,
        scale: profile_scale,
        parameter_range,
    }) = super::super::plane_conic_profile(&wrapper, &by_id, &BTreeMap::new())
    else {
        panic!("conic profile");
    };
    assert_eq!(parameter_range.endpoints(), [1.0, 9.0]);
    assert!((profile_scale.get() - scale).abs() < 1.0e-12);
    let center = center.get();
    for angle in [0.0_f64, 0.7, 2.5] {
        let point = [
            [center.x, center.y, center.z],
            directions[0].get().into(),
            directions[1].get().into(),
        ];
        let [x, y, z] = [0, 1, 2].map(|axis| {
            point[0][axis]
                + profile_scale.get()
                    * (angle.cos() * point[1][axis] + angle.sin() * point[2][axis])
        });
        assert!(x.abs() < 1.0e-12);
        assert!((y - (3.0 - 3.0 * angle.sin())).abs() < 1.0e-12);
        assert!((z - (4.0 + 4.0 * angle.cos())).abs() < 1.0e-12);
    }
}

#[test]
fn a_class_1a_payload_outside_the_ellipse_grammar_remains_opaque() {
    let half_turn = 5.0 * std::f64::consts::PI;
    let domain_start = -0.5 * half_turn;
    let accepted = turned_ellipse([0.0, half_turn], 1.0, domain_start);
    assert!(parse_opaque_pcurve(&accepted).is_none());
    let mut wrong_family = accepted;
    wrong_family.family = 0xa8;
    assert!(parse_class_1a_pcurve(&wrong_family, &[]).is_none());
    for record in [
        turned_ellipse([0.0, half_turn], 0.5, domain_start),
        turned_ellipse([0.0, half_turn], 1.0, 0.0),
        turned_ellipse([half_turn, 0.0], 1.0, domain_start),
        turned_ellipse([0.0, 3.0 * half_turn], 1.0, 0.5 * half_turn),
    ] {
        assert!(parse_class_1a_pcurve(&record, &[]).is_none());
        assert!(parse_opaque_pcurve(&record).is_some());
    }
}

#[test]
fn pcurve_evaluation_preserves_the_native_parameter() {
    let pcurve = B5Pcurve {
        object_id: 1,
        surface: 2,
        degree: 1,
        distinct_knots: crate::test_support::test_b5::finite_lane(&[-1.0, 1.0]),
        multiplicities: vec![2, 2],
        control_points: vec![
            crate::test_support::test_b5::finite_vector([2.0, 3.0]),
            crate::test_support::test_b5::finite_vector([4.0, 7.0]),
        ],
        weights: None,
        parameter_range: None,
        parameterization: B5PcurveParameterization::Native,
        class_21_suffix_scalar: None,
        lifted_endpoints: None,
    };
    assert_eq!(evaluate_pcurve(&pcurve, 0.0), Some([3.0, 5.0]));
    assert_eq!(evaluate_pcurve(&pcurve, -1.0), Some([2.0, 3.0]));
    assert_eq!(evaluate_pcurve(&pcurve, 1.0), Some([4.0, 7.0]));
}

#[test]
fn opaque_conic_pcurves_retain_support_identity_and_payload() {
    let mut ellipse = vec![0x81, 0x82];
    ellipse.extend_from_slice(&[0; 16]);
    ellipse.extend_from_slice(&[0x05, 0x05]);
    ellipse.extend_from_slice(&[0; 56]);
    let ellipse_record = B5Record {
        offset: 0,
        family: 0xb5,
        class: 0x1a,
        object_id: 7,
        payload: ellipse.clone(),
    };
    assert_eq!(
        parse_opaque_pcurve(&ellipse_record),
        Some(B5OpaquePcurve {
            object_id: 7,
            surface: 2,
            class: 0x1a,
            payload: ellipse,
            sphere_great_circle: None,
        })
    );

    let mut class_1d = vec![0x81, 0x82];
    class_1d.extend_from_slice(&[0; 32]);
    class_1d.extend_from_slice(&[0x05, 0x81]);
    class_1d.extend_from_slice(&[0; 24]);
    class_1d.push(0x1d);
    class_1d.extend_from_slice(&[0; 40]);
    let class_1d_record = B5Record {
        class: 0x1d,
        payload: class_1d.clone(),
        ..ellipse_record
    };
    assert_eq!(
        parse_opaque_pcurve(&class_1d_record),
        Some(B5OpaquePcurve {
            object_id: 7,
            surface: 2,
            class: 0x1d,
            payload: class_1d,
            sphere_great_circle: None,
        })
    );
    let mut wrong_family = class_1d_record;
    wrong_family.family = 0xa8;
    assert_eq!(parse_opaque_pcurve(&wrong_family), None);
}

#[test]
fn class_1d_pcurve_decodes_a_sphere_great_circle_plane() {
    let radius = 5.0;
    let chart_scale = 8.0;
    let chart_origin = 11.0;
    let mut payload = vec![0x81, 0x82];
    for value in [
        chart_scale * 0.25,
        chart_scale * 1.25,
        chart_origin,
        chart_origin + std::f64::consts::TAU * chart_scale,
    ] {
        payload.extend_from_slice(&value.to_le_bytes());
    }
    payload.extend_from_slice(&[0x05, 0x81]);
    for value in [2.0_f64, -1.0, 0.0] {
        payload.extend_from_slice(&value.to_le_bytes());
    }
    payload.push(0x1d);
    for value in [chart_scale, -0.75, 1.0 / chart_scale, -1.25, 0.0] {
        payload.extend_from_slice(&value.to_le_bytes());
    }
    let record = B5Record {
        offset: 0,
        family: 0xb5,
        class: 0x1d,
        object_id: 7,
        payload,
    };
    let sphere = B5Surface::Sphere {
        center: crate::test_support::test_b5::point([0.0; 3]),
        frame: crate::test_support::test_b5::frame([0.0, 0.0, 1.0], [1.0, 0.0, 0.0]),
        direction_y: crate::test_support::test_b5::unit([0.0, 1.0, 0.0]),
        radius: crate::test_support::test_b5::positive_length(radius),
        azimuth_range: crate::test_support::test_b5::increasing([0.0, 1.5]),
        latitude_range: crate::test_support::test_b5::increasing([-1.0, 1.0]),
        construction_radius: crate::test_support::test_b5::positive_length(chart_scale),
        chart_origin: crate::test_support::test_b5::finite(chart_origin),
    };

    assert_eq!(
        parse_sphere_great_circle_pcurve(&record, &sphere),
        Some(B5SphereGreatCirclePcurve {
            u_bounds: crate::test_support::test_b5::increasing([
                chart_scale * 0.25,
                chart_scale * 1.25
            ]),
            v_bounds: crate::test_support::test_b5::finite_pair([
                chart_origin,
                chart_origin + std::f64::consts::TAU * chart_scale,
            ]),
            chart_shift: crate::test_support::test_b5::finite(2.0),
            direction: crate::test_support::test_b5::finite(-1.0),
            chart_scale: crate::test_support::test_b5::positive(chart_scale),
            slope: crate::test_support::test_b5::finite(-0.75),
            phase: crate::test_support::test_b5::finite(-1.25),
            reflected: None,
        })
    );

    let parsed = parse_sphere_great_circle_pcurve(&record, &sphere).expect("principal curve");
    let at_lower = super::super::sphere_great_circle_point(
        &parsed,
        &sphere,
        crate::test_support::test_b5::finite(chart_scale * 0.25),
    )
    .expect("point at lower bound");
    let expected_azimuth = (2.0 - chart_scale * 0.25) / chart_scale;
    let expected_latitude = (-0.75 * (expected_azimuth - (2.0 / chart_scale - 1.25)).cos()).atan();
    let expected = [
        radius * expected_latitude.cos() * expected_azimuth.cos(),
        radius * expected_latitude.cos() * expected_azimuth.sin(),
        radius * expected_latitude.sin(),
    ];
    for (left, right) in crate::test_support::test_b5::coordinates(at_lower)
        .into_iter()
        .zip(expected)
    {
        assert!((left - right).abs() < 1.0e-12);
    }

    let mut outside_surface_chart = record.clone();
    outside_surface_chart.payload[2..10].copy_from_slice(&(-1.0_f64).to_le_bytes());
    assert_eq!(
        parse_sphere_great_circle_pcurve(&outside_surface_chart, &sphere),
        None
    );

    let mut approximate_reciprocal = outside_surface_chart.clone();
    approximate_reciprocal.payload[2..10].copy_from_slice(&(chart_scale * 0.25).to_le_bytes());
    let reciprocal_offset = 2 + 32 + 2 + 24 + 1 + 16;
    approximate_reciprocal.payload[reciprocal_offset..reciprocal_offset + 8]
        .copy_from_slice(&f64::from_bits((1.0 / chart_scale).to_bits() + 1).to_le_bytes());
    assert_eq!(
        parse_sphere_great_circle_pcurve(&approximate_reciprocal, &sphere),
        None
    );

    let mut approximate_chart_scale = outside_surface_chart;
    approximate_chart_scale.payload[2..10].copy_from_slice(&(chart_scale * 0.25).to_le_bytes());
    let scale_offset = 2 + 32 + 2 + 24 + 1;
    approximate_chart_scale.payload[scale_offset..scale_offset + 8]
        .copy_from_slice(&f64::from_bits(chart_scale.to_bits() + 1).to_le_bytes());
    assert_eq!(
        parse_sphere_great_circle_pcurve(&approximate_chart_scale, &sphere),
        None
    );

    let mut rounded_surface_bounds = sphere;
    let rounded_lower = f64::from_bits(0.25_f64.to_bits() + 1);
    let B5Surface::Sphere { azimuth_range, .. } = &mut rounded_surface_bounds else {
        panic!("unexpected branch")
    };
    *azimuth_range = crate::test_support::test_b5::increasing([rounded_lower, 1.5]);
    assert!(parse_sphere_great_circle_pcurve(&record, &rounded_surface_bounds).is_some());
}

#[test]
fn an_equator_reflected_class_1d_pcurve_reverses_the_latitude() {
    let scale = 8.0;
    let sphere = B5Surface::Sphere {
        center: crate::test_support::test_b5::point([0.0; 3]),
        frame: crate::test_support::test_b5::frame([0.0, 0.0, 1.0], [1.0, 0.0, 0.0]),
        direction_y: crate::test_support::test_b5::unit([0.0, 1.0, 0.0]),
        radius: crate::test_support::test_b5::positive_length(5.0),
        azimuth_range: crate::test_support::test_b5::increasing([0.0, 1.5]),
        latitude_range: crate::test_support::test_b5::increasing([-1.0, 1.0]),
        construction_radius: crate::test_support::test_b5::positive_length(scale),
        chart_origin: crate::test_support::test_b5::finite(0.0),
    };
    let push = |bytes: &mut Vec<u8>, values: &[f64]| {
        for value in values {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
    };
    let mut expression = vec![0x05, 0x81];
    push(&mut expression, &[0.0, 1.0, 0.0]);
    expression.push(0x1d);
    push(&mut expression, &[scale, 0.75, -1.0 / scale, 0.5, 0.0]);
    let bounds = [0.0, scale, 0.0, std::f64::consts::TAU * scale];
    let record = |tail: &[u8]| {
        let mut payload = vec![0x81, 0x82];
        push(&mut payload, &bounds);
        payload.extend_from_slice(tail);
        B5Record {
            offset: 0,
            family: 0xb5,
            class: 0x1d,
            object_id: 7,
            payload,
        }
    };
    let reflected = |v_selector: [f64; 3]| {
        let mut tail = vec![0x11, 0x82];
        push(&mut tail, &[1.0, 0.0, 0.0]);
        tail.extend_from_slice(&expression);
        tail.extend_from_slice(&[0x11, 0x82]);
        push(&mut tail, &v_selector);
        tail.extend_from_slice(&expression);
        record(&tail)
    };
    let principal = parse_sphere_great_circle_pcurve(&record(&expression), &sphere)
        .expect("principal great circle");
    let opposite = parse_sphere_great_circle_pcurve(&reflected([0.0, -1.0, 0.0]), &sphere)
        .expect("reflected great circle");
    for parameter in [0.0, 3.0, scale] {
        let parameter = crate::test_support::test_b5::finite(parameter);
        let point = |pcurve| {
            crate::test_support::test_b5::coordinates(
                super::super::sphere_great_circle_point(pcurve, &sphere, parameter)
                    .expect("point of the great circle"),
            )
        };
        let [above, below] = [point(&principal), point(&opposite)];
        for (left, right) in above.into_iter().zip([below[0], below[1], -below[2]]) {
            assert!((left - right).abs() < 1.0e-12);
        }
    }
    let unknown = reflected([0.0, 1.0, 0.0]);
    assert!(parse_sphere_great_circle_pcurve(&unknown, &sphere).is_none());
    assert!(parse_opaque_pcurve(&unknown).is_none());

    // Reflected curve with direction = -1 and nonzero chart_shift uses intrinsic t bounds.
    let shift = 2.0;
    let mut shifted_expr = vec![0x05, 0x81];
    push(&mut shifted_expr, &[shift, -1.0, 0.0]);
    shifted_expr.push(0x1d);
    push(
        &mut shifted_expr,
        &[scale, 0.75, 1.0 / scale, 0.5 - shift / scale, 0.0],
    );
    let mut shifted_tail = vec![0x11, 0x82];
    push(&mut shifted_tail, &[1.0, 0.0, 0.0]);
    shifted_tail.extend_from_slice(&shifted_expr);
    shifted_tail.extend_from_slice(&[0x11, 0x82]);
    push(&mut shifted_tail, &[0.0, -1.0, 0.0]);
    shifted_tail.extend_from_slice(&shifted_expr);
    let shifted_record = record(&shifted_tail);
    let shifted = parse_sphere_great_circle_pcurve(&shifted_record, &sphere)
        .expect("shifted reversed great circle");
    assert_eq!(shifted.direction.get(), -1.0);
    assert_eq!(
        shifted
            .reflected
            .map(cadmpeg_ir::topology::IncreasingParameterInterval::endpoints),
        Some([shift - scale, shift])
    );
    let at_u0 = super::super::sphere_great_circle_point(
        &shifted,
        &sphere,
        crate::test_support::test_b5::finite(shift),
    )
    .expect("point at U = u_min");
    let at_u0_principal = super::super::sphere_great_circle_point(
        &principal,
        &sphere,
        crate::test_support::test_b5::finite(0.0),
    )
    .expect("principal point at U = 0");
    let [c0, c1] = [at_u0, at_u0_principal].map(crate::test_support::test_b5::coordinates);
    assert!((c0[0] - c1[0]).abs() < 1.0e-12);
    assert!((c0[1] - c1[1]).abs() < 1.0e-12);
    assert!((c0[2] + c1[2]).abs() < 1.0e-12);
    assert!(super::super::sphere_great_circle_point(
        &shifted,
        &sphere,
        crate::test_support::test_b5::finite(shift + 0.5),
    )
    .is_none());
}

#[test]
fn surface_aliases_require_their_complete_class_layout() {
    let alias = B5Record {
        offset: 0,
        family: 0xb5,
        class: 0x2e,
        object_id: 9,
        payload: vec![0x38, 0x34, 0x12, 0x00],
    };
    assert_eq!(surface_alias_target(&alias), Some(0x1234));

    let counted = B5Record {
        payload: vec![0x81, 0x38, 0x34, 0x12, 0x00],
        ..alias.clone()
    };
    assert_eq!(surface_alias_target(&counted), Some(0x1234));

    let mut tailed = alias.clone();
    tailed.payload.push(0x05);
    assert_eq!(surface_alias_target(&tailed), None);

    let chart_alias = B5Record {
        class: 0x38,
        payload: vec![0x81, 0x38, 0x34, 0x12, 0x00, 0x05, 0x05, 0x09],
        ..alias
    };
    assert_eq!(surface_alias_target(&chart_alias), Some(0x1234));

    let mut truncated_chart_alias = chart_alias;
    truncated_chart_alias.payload.pop();
    assert_eq!(surface_alias_target(&truncated_chart_alias), None);
}

#[test]
fn cone_frames_admit_the_native_distance_band_on_either_side_of_the_axis() {
    let mut payload = vec![0; 185];
    payload[0] = 0x80;
    let set = |payload: &mut Vec<u8>, offset: usize, values: &[f64]| {
        for (index, value) in values.iter().enumerate() {
            payload[offset + 8 * index..offset + 8 * index + 8]
                .copy_from_slice(&value.to_le_bytes());
        }
    };
    set(&mut payload, 1, &[1.0, 2.0, 3.0]);
    set(&mut payload, 25, &[1.0, 0.0, 0.0]);
    set(&mut payload, 49, &[0.0, 1.0, 0.0]);
    set(
        &mut payload,
        97,
        &[0.25, 4.0, 0.5, 0.5 + std::f64::consts::PI],
    );
    set(&mut payload, 129, &[2.0, 8.0, 3.0, 1.0, 0.0]);
    set(
        &mut payload,
        169,
        &[
            0.5 - std::f64::consts::FRAC_PI_2,
            0.5 + 3.0 * std::f64::consts::FRAC_PI_2,
        ],
    );
    let cone = |axis: [f64; 3]| {
        let mut payload = payload.clone();
        set(&mut payload, 73, &axis);
        parse_surface(&B5Record {
            offset: 0,
            family: 0xb5,
            class: 0x29,
            object_id: 7,
            payload,
        })
    };
    // One component 1.5e-12 from the cross product, on either side of the axis. The carrier holds the stored
    // axis and direction_x.
    for axis in [[0.0, 1.5e-12, 1.0], [0.0, -1.5e-12, -1.0]] {
        let Some(B5Surface::Cone {
            surface: Some(surface),
            ..
        }) = cone(axis)
        else {
            panic!("the cone and its carrier are admitted");
        };
        assert_eq!(
            *surface.frame().axis().as_raw(),
            cadmpeg_ir::math::Vector3::from(axis)
        );
        assert_eq!(
            *surface.frame().reference().as_raw(),
            cadmpeg_ir::math::Vector3::new(1.0, 0.0, 0.0)
        );
        assert_eq!(surface.radius().get(), 4.0 + 2.0 * 0.25_f64.cos());
    }
    assert!(cone([5.0e-8, 0.0, 1.0]).is_some());
    assert_eq!(cone([2.0e-7, 0.0, 1.0]), None);
    // An apex whose axis point at the slant start overflows keeps the record
    // and has no carrier.
    let mut overflow = payload.clone();
    set(&mut overflow, 1, &[0.0, 0.0, f64::MAX]);
    set(&mut overflow, 73, &[0.0, 0.0, 1.0]);
    set(&mut overflow, 129, &[1.0e308, 1.5e308]);
    assert!(matches!(
        parse_surface(&B5Record {
            offset: 0,
            family: 0xb5,
            class: 0x29,
            object_id: 7,
            payload: overflow,
        }),
        Some(B5Surface::Cone { surface: None, .. })
    ));
}

#[test]
fn extrusion_surface_uses_complete_sampled_map_reference_lift() {
    let mut pcurve_payload = vec![0x81, 0x86, 0x05];
    for value in [2.0f64, -3.0, 4.0] {
        pcurve_payload.extend_from_slice(&value.to_le_bytes());
    }
    let pcurve = B5Record {
        offset: 0,
        family: 0xb5,
        class: 0x18,
        object_id: 3,
        payload: pcurve_payload,
    };
    let mut wrapper_payload = vec![0x81, 0x83, 0x81, 0x01];
    for value in [-3.0f64, 4.0, 0.0] {
        wrapper_payload.extend_from_slice(&value.to_le_bytes());
    }
    wrapper_payload.push(0x01);
    let wrapper = B5Record {
        offset: 0,
        family: 0xb5,
        class: 0x24,
        object_id: 2,
        payload: wrapper_payload,
    };
    let mut directrix_payload = vec![0x82, 0x82, 0x84, 0x81, 0x15];
    for value in [-3.0f64, 4.0, 0.0, 10.0, 20.0] {
        directrix_payload.extend_from_slice(&value.to_le_bytes());
    }
    directrix_payload.push(0x82);
    for value in [-3.0_f64, 4.0, 20.0, 10.0, -3.0, 4.0, 0.0] {
        directrix_payload.extend_from_slice(&value.to_le_bytes());
    }
    directrix_payload.push(0x01);
    let directrix = B5Record {
        offset: 0,
        family: 0xa8,
        class: 0x25,
        object_id: 5,
        payload: directrix_payload,
    };
    let records = HashMap::from([(2, &wrapper), (3, &pcurve), (5, &directrix)]);
    let pcurves = BTreeMap::from([(4, object_stream_pcurve(7, vec![10.0, 20.0], 0))]);
    let mut payload = vec![0x81, 0x85];
    for value in [0.0f64, 0.0, 1.0, -2.0, 6.0, 1.0, 0.0, -3.0, 4.0] {
        payload.extend_from_slice(&value.to_le_bytes());
    }
    payload.extend_from_slice(&[0x05, 0x05]);
    let record = B5Record {
        offset: 0,
        family: 0xb5,
        class: 0x2c,
        object_id: 8,
        payload,
    };

    assert_eq!(
        parse_extrusion_surface(&record, &records, &pcurves),
        Some(B5ExtrusionSurface {
            object_id: 8,
            direction: crate::test_support::test_b5::unit([0.0, 0.0, 1.0]),
            parameter_bounds: crate::test_support::test_b5::increasing_bounds([
                [-3.0, 4.0],
                [-2.0, 6.0]
            ]),
            directrix: B5ExtrusionDirectrix::SurfaceCurve {
                object_id: 5,
                support: (6, 3, crate::test_support::test_b5::finite_pair([-3.0, 4.0])),
                parameter_range: crate::test_support::test_b5::increasing([-3.0, 4.0]),
            },
        })
    );
    let mut co_wrapper_payload = vec![0x81, 0x84, 0x81, 0x01];
    for value in [10.0_f64, 20.0, 0.0] {
        co_wrapper_payload.extend_from_slice(&value.to_le_bytes());
    }
    co_wrapper_payload.push(1);
    let co_wrapper = B5Record {
        offset: 0,
        family: 0xb5,
        class: 0x24,
        object_id: 9,
        payload: co_wrapper_payload,
    };
    for (reference, co_curve) in [(2, 4), (3, 4), (2, 9), (3, 9)] {
        let mut candidate = directrix.clone();
        candidate.payload[1] = 0x80 + reference;
        candidate.payload[2] = 0x80 + co_curve;
        let candidates = HashMap::from([
            (2, &wrapper),
            (3, &pcurve),
            (5, &candidate),
            (9, &co_wrapper),
        ]);
        let parsed = parse_extrusion_surface(&record, &candidates, &pcurves)
            .expect("either operand may be a wrapper");
        assert!(matches!(
            parsed.directrix,
            B5ExtrusionDirectrix::SurfaceCurve {
                object_id: 5,
                support: (6, 3, _),
                ..
            }
        ));
    }
    for (offset, value) in [(4, 0x14), (45, 0x83), (1, 0x8f), (2, 0x8f)] {
        let mut candidate = directrix.clone();
        candidate.payload[offset] = value;
        let candidates = HashMap::from([(2, &wrapper), (3, &pcurve), (5, &candidate)]);
        assert!(parse_extrusion_surface(&record, &candidates, &pcurves).is_none());
    }
    let mut incomplete = directrix.clone();
    incomplete.payload = vec![0x82, 0x82, 0x84, 0];
    for value in [-3.0_f64, 4.0, 0.01] {
        incomplete.payload.extend_from_slice(&value.to_le_bytes());
    }
    incomplete.payload.push(1);
    let candidates = HashMap::from([(2, &wrapper), (3, &pcurve), (5, &incomplete)]);
    assert!(parse_extrusion_surface(&record, &candidates, &pcurves).is_none());

    // The limits of a sampled map do not count the arcs of its support pcurve.
    let mut shifted_map = record.clone();
    shifted_map.payload[58..66].copy_from_slice(&10.0_f64.to_le_bytes());
    shifted_map.payload[66..74].copy_from_slice(&17.0_f64.to_le_bytes());
    let jet_records = HashMap::from([(2, &wrapper), (5, &directrix)]);
    let mut jet_pcurves = BTreeMap::from([(4, object_stream_pcurve(7, vec![10.0, 20.0], 0))]);
    jet_pcurves.insert(3, object_stream_pcurve(6, vec![-3.0, 4.0], 0));
    assert!(parse_extrusion_surface(&record, &jet_records, &jet_pcurves).is_some());
    assert!(parse_extrusion_surface(&shifted_map, &jet_records, &jet_pcurves).is_none());

    jet_pcurves.insert(
        3,
        object_stream_pcurve(6, vec![-3.0, -1.25, 0.5, 2.25, 4.0], 0),
    );
    assert!(parse_extrusion_surface(&record, &jet_records, &jet_pcurves).is_some());
    assert!(parse_extrusion_surface(&shifted_map, &jet_records, &jet_pcurves).is_none());

    let directrix_lower_bound = 2 + 7 * 8;
    let mut trimmed_interval = record.clone();
    trimmed_interval.payload[directrix_lower_bound..directrix_lower_bound + 8]
        .copy_from_slice(&(-2.0_f64).to_le_bytes());
    assert!(
        parse_extrusion_surface(&trimmed_interval, &records, &pcurves).is_some(),
        "the extrusion may use a strict subinterval of its directrix"
    );
    let mut outside_interval = record.clone();
    outside_interval.payload[directrix_lower_bound..directrix_lower_bound + 8]
        .copy_from_slice(&(-3.0_f64 - OUTSIDE_DIRECTRIX_MARGIN).to_le_bytes());
    assert_eq!(
        parse_extrusion_surface(&outside_interval, &records, &pcurves),
        None,
        "the active interval must remain inside the directrix domain"
    );

    for controls in [[0x01, 0x29], [0x05, 0x29], [0x05, 0x11]] {
        let mut candidate = trimmed_interval.clone();
        let tail = candidate.payload.len() - 2;
        candidate.payload[tail..].copy_from_slice(&controls);
        assert_eq!(
            parse_extrusion_surface(&candidate, &records, &pcurves)
                .map(|extrusion| extrusion.parameter_bounds[0].endpoints()),
            Some([-3.0, 4.0]),
            "limits in more than one arc of a sampled map keep its complete range {controls:02x?}"
        );
    }
    let mut descending_arcs = record.clone();
    let tail = descending_arcs.payload.len() - 2;
    descending_arcs.payload[tail..].copy_from_slice(&[0x09, 0x05]);
    assert_eq!(
        parse_extrusion_surface(&descending_arcs, &records, &pcurves),
        None
    );
}

#[test]
fn sampled_map_offset_uses_active_reference_range_inside_full_pcurve_domain() {
    let mut line_payload = vec![0x81, 0x86, 0x05];
    for value in [2.0_f64, 0.0, 1.0] {
        line_payload.extend_from_slice(&value.to_le_bytes());
    }
    let line = B5Record {
        offset: 0,
        family: 0xb5,
        class: 0x18,
        object_id: 1,
        payload: line_payload,
    };
    let map = B5Record {
        offset: 0,
        family: 0xa8,
        class: 0x25,
        object_id: 4,
        payload: crate::test_support::test_parameter_map::payload(17, true, 0.0),
    };
    let mut payload = vec![0x81, 0x84];
    for value in [0.25_f64, 0.75] {
        payload.extend_from_slice(&value.to_le_bytes());
    }
    payload.push(0x05);
    for value in [0.5_f64, 0.0, 0.0, 1.0, 2.0, 3.0] {
        payload.extend_from_slice(&value.to_le_bytes());
    }
    let offset = B5Record {
        offset: 0,
        family: 0xb5,
        class: 0x14,
        object_id: 5,
        payload,
    };
    let records = HashMap::from([(1, &line), (4, &map)]);
    let pcurves = BTreeMap::from([(2, object_stream_pcurve(7, vec![2.0, 3.0], 0))]);
    let parsed = crate::test_support::with_service_context(|ctx| {
        super::super::parse_extrusion_directrix(ctx, &offset, &records, &pcurves)
    })
    .expect("bounded directrix parse")
    .expect("active map interval closes");
    let B5ExtrusionDirectrix::Offset {
        source,
        source_parameter_range,
        ..
    } = parsed.clone()
    else {
        panic!("offset source");
    };
    assert_eq!(source_parameter_range.endpoints(), [0.25, 0.75]);
    assert!(matches!(*source, B5ExtrusionDirectrix::SurfaceCurve {
        object_id: 4, support: (6, 1, _), parameter_range,
    } if parameter_range.endpoints() == [0.25, 0.75]));
    let source_extrusion = B5ExtrusionSurface {
        object_id: 9,
        direction: crate::test_support::test_b5::unit([0.0, 0.0, 1.0]),
        parameter_bounds: crate::test_support::test_b5::increasing_bounds([
            [0.25, 0.75],
            [0.0, 1.0],
        ]),
        directrix: *source,
    };
    let carrier_extrusion = B5ExtrusionSurface {
        object_id: 10,
        direction: source_extrusion.direction,
        parameter_bounds: crate::test_support::test_b5::increasing_bounds([[2.0, 3.0], [0.0, 1.0]]),
        directrix: parsed,
    };
    assert!(super::super::extrusion_offset_construction_agrees(
        &source_extrusion,
        &carrier_extrusion,
        crate::test_support::test_b5::finite(0.5),
        crate::test_support::test_b5::increasing_bounds([[2.0, 3.0], [0.0, 1.0]]),
    ));
    let mut wrong = offset;
    wrong.payload[2..10].copy_from_slice(&0.0_f64.to_le_bytes());
    assert!(crate::test_support::with_service_context(|ctx| {
        super::super::parse_extrusion_directrix(ctx, &wrong, &records, &pcurves)
    })
    .expect("bounded directrix parse")
    .is_none());
}

mod circle;
mod offsets;
