// SPDX-License-Identifier: Apache-2.0
//! Parameters of a curve on an offset surface.

use super::super::*;
use super::b2_frame;
use cadmpeg_ir::eval::{self, admission::EvaluationAdmission};
use std::f64::consts::{FRAC_PI_2, PI, TAU};

fn scalars(out: &mut Vec<u8>, values: &[f64]) {
    out.extend(values.iter().flat_map(|value| value.to_le_bytes()));
}

/// A cylinder about Z at the origin, whose U starts at X.
fn cylinder(radius: f64) -> Vec<u8> {
    let mut payload = vec![0; 24];
    payload.push(0x2e);
    scalars(
        &mut payload,
        &[1.0, 1.0, radius, 0.0, TAU * radius, -5.0, 5.0],
    );
    payload.push(0x07);
    b2_frame(0x28, 0x05, &payload)
}

/// A class-`31` offset of the record before it.
fn offset_of_previous(distance: f64, [u0, u1]: [f64; 2], [v0, v1]: [f64; 2]) -> Vec<u8> {
    let mut payload = vec![0x05];
    scalars(&mut payload, &[distance, u0, v0, u1, v1]);
    b2_frame(0x31, 0x05, &payload)
}

/// The point that the native parameters `uv` name on the surface of the last
/// record of `stream`.
fn point_on_last_record(stream: &[u8], uv: [f64; 2]) -> Point3 {
    let records = crate::wire::records::consolidated_records(stream);
    let journal = AllocationJournal::new(&records);
    let tables = CarrierTables::build(stream, &records);
    crate::test_support::with_service_context(|ctx| {
        let a5_by_pos = HashMap::new();
        let resolver = tables.resolver(ctx, stream, &[], &journal, &a5_by_pos);
        let mut refusal = crate::nurbs::LaneRefusals::new();
        let (surface, chart) = resolver
            .resolve_surface_and_chart(records.last().expect("a record"), None, &mut refusal, 0)
            .expect("no resource limit")
            .expect("a surface");
        let [u, v] = chart.point(uv);
        eval::decode::surface_point_solved(EvaluationAdmission::Standard, &surface, u, v)
            .expect("a point")
            .get()
    })
}

fn assert_close(point: Point3, expected: [f64; 3]) {
    let expected = Point3::new(expected[0], expected[1], expected[2]);
    assert!(
        point.distance(expected) < 1.0e-9,
        "{point:?} is not {expected:?}"
    );
}

#[test]
fn a_construction_use_takes_the_chart_of_its_result() {
    // Allocation references `09` and `05` name the records two and one before.
    let mut wrapper = vec![0x05, 0x09];
    scalars(&mut wrapper, &[-2.0]);
    wrapper.push(0x05);
    scalars(&mut wrapper, &[0.0, 20.0 * PI, -5.0, 5.0]);
    let stream = [
        cylinder(12.0),
        cylinder(10.0),
        b2_frame(0x30, 0x05, &wrapper),
    ]
    .concat();
    // A quarter turn of arc length on the radius of ten.
    assert_close(
        point_on_last_record(&stream, [10.0 * FRAC_PI_2, 3.0]),
        [0.0, 10.0, 3.0],
    );
}

#[test]
fn a_construction_use_that_names_its_support_twice_is_an_offset() {
    let mut wrapper = vec![0x05, 0x05];
    scalars(&mut wrapper, &[-2.0]);
    wrapper.push(0x05);
    scalars(&mut wrapper, &[0.0, 24.0 * PI, -5.0, 5.0]);
    let stream = [cylinder(12.0), b2_frame(0x30, 0x05, &wrapper)].concat();
    assert_close(
        point_on_last_record(&stream, [12.0 * FRAC_PI_2, 3.0]),
        [0.0, 10.0, 3.0],
    );
}

#[test]
fn a_computed_offset_keeps_the_chart_of_its_support() {
    let stream = [
        cylinder(12.0),
        offset_of_previous(-1.0, [0.0, 24.0 * PI], [-5.0, 5.0]),
    ]
    .concat();
    // A quarter turn of arc length on the support, whose radius is twelve.
    assert_close(
        point_on_last_record(&stream, [12.0 * FRAC_PI_2, 3.0]),
        [0.0, 11.0, 3.0],
    );
}

#[test]
fn a_cone_offset_moves_each_point_along_the_normal_of_the_support() {
    let (half_angle, angular_scale, distance) = (0.4_f64, 3.0, 0.5);
    let mut cone = Vec::new();
    scalars(&mut cone, &[0.0, 0.0, 0.0]);
    scalars(&mut cone, &[1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0]);
    let radial_angle = FRAC_PI_2 - half_angle;
    scalars(&mut cone, &[radial_angle, 0.0, 0.0, TAU, 2.0, 10.0]);
    scalars(&mut cone, &[angular_scale, 1.0, 0.0, 0.0, TAU]);
    let cone = b2_frame(0x29, 0x05, &cone);
    let (sine, cosine) = half_angle.sin_cos();
    for slant in [2.0, 6.0] {
        let uv = [angular_scale * FRAC_PI_2, slant];
        assert_close(
            point_on_last_record(&cone, uv),
            [0.0, slant * sine, slant * cosine],
        );
        let stream = [
            cone.clone(),
            offset_of_previous(distance, [0.0, angular_scale * TAU], [2.0, 10.0]),
        ]
        .concat();
        assert_close(
            point_on_last_record(&stream, uv),
            [
                0.0,
                slant * sine + distance * cosine,
                slant * cosine - distance * sine,
            ],
        );
    }
}

#[test]
fn a_sphere_takes_both_angles_on_its_construction_radius() {
    let (radius, construction_radius) = (11.0, 12.0);
    let mut sphere = Vec::new();
    scalars(&mut sphere, &[0.0, 0.0, 0.0]);
    scalars(
        &mut sphere,
        &[radius, 0.0, 0.0, 0.0, radius, 0.0, 0.0, 0.0, radius],
    );
    scalars(&mut sphere, &[radius, 0.0, TAU, -FRAC_PI_2, FRAC_PI_2]);
    scalars(&mut sphere, &[construction_radius, 0.0]);
    let (sine, cosine) = 0.5_f64.sin_cos();
    assert_close(
        point_on_last_record(
            &b2_frame(0x2a, 0x05, &sphere),
            [construction_radius * FRAC_PI_2, construction_radius * 0.5],
        ),
        [0.0, radius * cosine, radius * sine],
    );
}

/// The stored angle of a torus or cone record runs from its first transverse
/// direction to its second, which can be on either side of the axis.
#[test]
fn a_left_handed_frame_turns_the_angle_the_other_way() {
    let left_handed = [1.0, 0.0, 0.0, 0.0, -1.0, 0.0, 0.0, 0.0, 1.0];
    let (major_scale, minor_scale) = (14.0, 4.0);
    let mut torus = Vec::new();
    scalars(&mut torus, &[0.0, 0.0, 0.0]);
    scalars(&mut torus, &left_handed);
    scalars(&mut torus, &[7.0, 2.0, 0.0, TAU, 0.0, TAU]);
    scalars(
        &mut torus,
        &[0.0, TAU, 0.0, TAU, major_scale, minor_scale, 0.0],
    );
    assert_close(
        point_on_last_record(
            &b2_frame(0x2b, 0x05, &torus),
            [major_scale * FRAC_PI_2, minor_scale * FRAC_PI_2],
        ),
        [0.0, -7.0, 2.0],
    );

    let (slope, radius, angular_scale, slant) = (0.4_f64, 4.0, 3.0, 6.0);
    let mut cone = Vec::new();
    scalars(&mut cone, &[0.0, 0.0, 0.0]);
    scalars(&mut cone, &left_handed);
    scalars(&mut cone, &[slope, radius, 0.0, TAU, 2.0, 10.0]);
    scalars(&mut cone, &[angular_scale, 1.0, 0.0, 0.0, TAU]);
    let (sine, cosine) = slope.sin_cos();
    assert_close(
        point_on_last_record(
            &b2_frame(0x29, 0x05, &cone),
            [angular_scale * FRAC_PI_2, slant],
        ),
        [0.0, -(radius + slant * cosine), slant * sine],
    );
}
