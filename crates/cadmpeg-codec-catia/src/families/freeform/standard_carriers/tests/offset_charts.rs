// SPDX-License-Identifier: Apache-2.0
//! Parameters of a curve on an offset surface.

use super::super::*;
use super::b2_frame;
use cadmpeg_ir::eval::{self, admission::EvaluationAdmission};
use std::f64::consts::{FRAC_PI_2, PI, TAU};

fn scalars(out: &mut Vec<u8>, values: &[f64]) {
    out.extend(values.iter().flat_map(|value| value.to_le_bytes()));
}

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
        eval::decode::surface_point(EvaluationAdmission::Standard, &surface, u, v)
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

fn cylinder_with_tail(u: [f64; 2], tail: u8, value: f64) -> Vec<u8> {
    let mut payload = vec![0; 24];
    payload.push(0x2e);
    scalars(&mut payload, &[1.0, 1.0, 3.0, u[0], u[1], -5.0, 5.0]);
    payload.push(tail);
    scalars(&mut payload, &[value]);
    b2_frame(0x28, 0x05, &payload)
}

#[test]
fn a_cylinder_repeats_the_origin_of_its_range() {
    let range = [1.0, 7.0];
    let origin = 4.0 - 3.0 * PI;
    assert_close(
        point_on_last_record(
            &cylinder_with_tail(range, 0x03, origin),
            [3.0 * FRAC_PI_2, 2.0],
        ),
        [0.0, 3.0, 2.0],
    );
    // Any finite range origin whose full-turn domain [ro, ro + 2*PI*R] contains [u0, u1]
    // is accepted; an origin whose domain misses [u0, u1] is refused.
    assert_close(
        point_on_last_record(
            &cylinder_with_tail(range, 0x03, origin + 0.5),
            [3.0 * FRAC_PI_2, 2.0],
        ),
        [0.0, 3.0, 2.0],
    );
    let stream = cylinder_with_tail(range, 0x03, origin - 20.0);
    let records = crate::wire::records::consolidated_records(&stream);
    let journal = AllocationJournal::new(&records);
    let tables = CarrierTables::build(&stream, &records);
    crate::test_support::with_service_context(|ctx| {
        let a5_by_pos = HashMap::new();
        let resolver = tables.resolver(ctx, &stream, &[], &journal, &a5_by_pos);
        let mut refusal = crate::nurbs::LaneRefusals::new();
        assert!(resolver
            .resolve_surface_and_chart(records.last().expect("a record"), None, &mut refusal, 0)
            .expect("no resource limit")
            .is_none());
    });
}

#[test]
fn a_cylinder_states_the_scale_of_its_angular_chart() {
    let stream = cylinder_with_tail([0.0, 3.0 * PI], 0x06, 2.0);
    assert_close(
        point_on_last_record(&stream, [0.75 * PI, 2.0]),
        [0.0, 3.0, 2.0],
    );
}
