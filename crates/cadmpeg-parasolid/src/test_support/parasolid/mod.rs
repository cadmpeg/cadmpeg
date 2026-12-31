#![allow(missing_docs)]
// SPDX-License-Identifier: Apache-2.0
//! Synthetic Parasolid stream and B-rep body byte builders for crate tests.

use crate::records::fields::{NULL_REAL, NULL_REAL_BYTES};
use crate::xmt::past_escape;
pub mod construction_curve;
pub mod wide;

/// A minimal Parasolid stream payload: `PS\0\0`, description, padding, a
/// length-prefixed schema token, then the class-definition record `body`.
pub fn parasolid_payload(description: &str, schema: &str) -> Vec<u8> {
    parasolid_with_body(description, schema, &[0u8; 8])
}

pub fn parasolid_with_body(description: &str, schema: &str, body: &[u8]) -> Vec<u8> {
    let mut b = Vec::new();
    b.extend_from_slice(&[b'P', b'S', 0x00, 0x00]);
    b.extend_from_slice(
        &(u16::try_from(description.len())
            .unwrap_or_else(|error| panic!("length fits u16: {error:?}")))
        .to_be_bytes(),
    );
    b.extend_from_slice(description.as_bytes());
    b.extend_from_slice(&[0x00, 0x00]);
    b.push(u8::try_from(schema.len()).unwrap_or_else(|error| panic!("length fits u8: {error:?}")));
    b.extend_from_slice(schema.as_bytes());
    b.extend_from_slice(body);
    b
}

pub const DIRTY_TERMINAL_KNOT: [u8; 8] = 0x7ff8_0000_0000_0001u64.to_be_bytes();

pub fn be16(b: &mut Vec<u8>, v: u16) {
    b.extend_from_slice(&v.to_be_bytes());
}

pub fn be32(b: &mut Vec<u8>, v: u32) {
    b.extend_from_slice(&v.to_be_bytes());
}

pub fn bef64(b: &mut Vec<u8>, v: f64) {
    b.extend_from_slice(&v.to_be_bytes());
}

fn push_f64s(b: &mut Vec<u8>, values: impl IntoIterator<Item = f64>) {
    for value in values {
        bef64(b, value);
    }
}

fn compact_carrier_header(tag: u8, attr: u16, ref_value: u16) -> Vec<u8> {
    let mut b = vec![0x00, tag];
    be16(&mut b, attr);
    be32(&mut b, 0);
    for _ in 0..5 {
        be16(&mut b, ref_value);
    }
    b.push(0x2b);
    b
}

fn compact_carrier(tag: u8, attr: u16, values: impl IntoIterator<Item = f64>) -> Vec<u8> {
    let mut b = compact_carrier_header(tag, attr, 0);
    push_f64s(&mut b, values);
    b
}

/// A compact analytic plane carrier (tag `00 32`, 9 f64): origin, normal, refdir.
pub fn plane_carrier(attr: u16, origin: [f64; 3], normal: [f64; 3], refdir: [f64; 3]) -> Vec<u8> {
    compact_carrier(0x32, attr, origin.into_iter().chain(normal).chain(refdir))
}

/// A compact type-60 offset surface over one support-surface attribute.
pub fn offset_surface_carrier(attr: u16, support: u16, distance: f64) -> Vec<u8> {
    let mut bytes = compact_carrier_header(0x3c, attr, 1);
    bytes.extend([b'V', 1]);
    be16(&mut bytes, support);
    push_f64s(&mut bytes, [distance, 1.0]);
    bytes
}

/// A compact type-56 constant-radius rolling-ball blend.
fn blend_surface_carrier(attr: u16, supports: [u16; 2], spine: u16, signed_radius: f64) -> Vec<u8> {
    let mut bytes = compact_carrier_header(0x38, attr, 0);
    bytes.push(b'R');
    for reference in [supports[0], supports[1], spine] {
        be16(&mut bytes, reference);
    }
    push_f64s(&mut bytes, [signed_radius, signed_radius, 1.0, 1.0]);
    bytes
}

/// A compact type-67 surface swept along a unit direction.
fn swept_surface_carrier(attr: u16, profile: u16, direction: [f64; 3]) -> Vec<u8> {
    let mut bytes = compact_carrier_header(0x43, attr, 0);
    be16(&mut bytes, profile);
    push_f64s(&mut bytes, direction);
    bytes
}

/// A face on a rolling-ball blend of radius 0.1 m between the floor `z = 0` and
/// a wall `x = 0` that a line swept along `y` states, with the wall's own face
/// when `wall_face` is set. `vertex_miss` lifts one face vertex off the blend,
/// in metres.
pub fn blend_on_swept_wall_body(wall_face: bool, vertex_miss: f64) -> Vec<u8> {
    let (floor, wall, wall_profile, spine, blend) = (181, 190, 191, 183, 180);
    let mut body = owned_triangle_on(
        0,
        500,
        [[0.1, 0.0, 0.0], [0.0, 0.0, 0.1], [0.1, 1.0, -vertex_miss]],
        blend,
        1,
    );
    if wall_face {
        body.extend(owned_triangle_on(
            300,
            700,
            [[0.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            wall,
            1,
        ));
    }
    body.extend(blend_surface_carrier(blend, [floor, wall], spine, 0.1));
    body.extend(plane_carrier(
        floor,
        [0.0, 0.0, 0.0],
        [0.0, 0.0, 1.0],
        [1.0, 0.0, 0.0],
    ));
    body.extend(swept_surface_carrier(wall, wall_profile, [0.0, 1.0, 0.0]));
    body.extend(linear_nurbs_curve_carrier_through(
        wall_profile,
        200,
        [0.0, 0.0, 0.0],
        [0.0, 0.0, 1.0],
    ));
    body.extend(line_carrier(spine, [0.1, 0.0, 0.1], [0.0, 1.0, 0.0]));
    body
}

/// A rolling-ball blend whose first support is a support pair.
pub fn pair_blend_surface_carrier(
    attr: u16,
    supports: [u16; 2],
    spine: u16,
    signed_radius: f64,
) -> Vec<u8> {
    let mut bytes = blend_surface_carrier(attr, supports, spine, signed_radius);
    bytes[19] = b'E';
    bytes
}

pub fn blend_triangle_body() -> Vec<u8> {
    let mut body = triangle_body();
    let bridge = body
        .windows(2)
        .position(|window| window == [0x00, 0x0e])
        .unwrap_or_else(|| panic!("bridge"));
    body[bridge + 26..bridge + 28].copy_from_slice(&180u16.to_be_bytes());
    body.extend(blend_surface_carrier(180, [181, 182], 183, 0.002));
    body.extend(plane_carrier(
        181,
        [0.0, 0.0, 0.0],
        [0.0, 0.0, 1.0],
        [1.0, 0.0, 0.0],
    ));
    body.extend(line_carrier(183, [0.0, 0.0, 0.0], [1.0, 0.0, 0.0]));
    body
}

/// A compact analytic line carrier (tag `00 1e`, 6 f64): point, direction.
pub fn line_carrier(attr: u16, point: [f64; 3], dir: [f64; 3]) -> Vec<u8> {
    compact_carrier(0x1e, attr, point.into_iter().chain(dir))
}

/// A compact analytic line carrier in Deltas framing: each reference is
/// followed by a `01` status byte.
pub fn prefixed_line_carrier(attr: u16, point: [f64; 3], dir: [f64; 3]) -> Vec<u8> {
    let mut b = vec![0x00, 0x1e];
    be16(&mut b, attr);
    be32(&mut b, 0);
    for _ in 0..5 {
        be16(&mut b, 0);
        b.push(1);
    }
    b.push(0x2b);
    push_f64s(&mut b, point.into_iter().chain(dir));
    b
}

pub fn cylinder_carrier(attr: u16, origin: [f64; 3], axis: [f64; 3], radius: f64) -> Vec<u8> {
    compact_carrier(
        0x33,
        attr,
        origin
            .into_iter()
            .chain(axis)
            .chain([radius, 1.0, 0.0, 0.0]),
    )
}

pub fn cone_carrier(
    attr: u16,
    origin: [f64; 3],
    axis: [f64; 3],
    radius: f64,
    half_angle: f64,
    reference: [f64; 3],
) -> Vec<u8> {
    compact_carrier(
        0x34,
        attr,
        origin
            .into_iter()
            .chain(axis)
            .chain([radius, half_angle.sin(), half_angle.cos()])
            .chain(reference),
    )
}

pub fn torus_carrier(
    attr: u16,
    center: [f64; 3],
    axis: [f64; 3],
    major_radius: f64,
    minor_radius: f64,
    reference: [f64; 3],
) -> Vec<u8> {
    compact_carrier(
        0x36,
        attr,
        center
            .into_iter()
            .chain(axis)
            .chain([major_radius, minor_radius])
            .chain(reference),
    )
}

pub fn sphere_carrier(attr: u16, center: [f64; 3], radius: f64) -> Vec<u8> {
    compact_carrier(
        0x35,
        attr,
        center
            .into_iter()
            .chain([radius, 0.0, 0.0, 1.0, 1.0, 0.0, 0.0]),
    )
}

const COMPACT_MARKER_AT: usize = 18;

pub fn circle_carrier(attr: u16, center: [f64; 3], axis: [f64; 3], radius: f64) -> Vec<u8> {
    let reference = cadmpeg_ir::scalar::UnitVector3::normalized(cadmpeg_ir::math::Vector3::from(
        axis,
    ))
    .map_or([1.0, 0.0, 0.0], |unit| {
        let r = *cadmpeg_ir::scalar::reference::ReferenceRule::PARASOLID_AXIS
            .direction(unit)
            .as_raw();
        [r.x, r.y, r.z]
    });
    compact_carrier(
        0x1f,
        attr,
        center
            .into_iter()
            .chain(axis)
            .chain(reference)
            .chain([radius]),
    )
}

pub fn ellipse_carrier(
    attr: u16,
    center: [f64; 3],
    axis: [f64; 3],
    major_direction: [f64; 3],
    major_radius: f64,
    minor_radius: f64,
) -> Vec<u8> {
    compact_carrier(
        0x20,
        attr,
        center
            .into_iter()
            .chain(axis)
            .chain(major_direction)
            .chain([major_radius, minor_radius]),
    )
}

pub fn closed_cylinder_body() -> Vec<u8> {
    let mut b = Vec::new();
    b.extend(cylinder_carrier(100, [0.0, 0.0, 0.0], [0.0, 0.0, 1.0], 1.0));
    b.extend(circle_carrier(70, [0.0, 0.0, 0.0], [0.0, 0.0, 1.0], 1.0));
    b.extend(circle_carrier(71, [0.0, 0.0, 1.0], [0.0, 0.0, 1.0], 1.0));
    b.extend(bridge(10, 20, 100));
    let mut first = loop_head(20, 30, 10);
    first[14..16].copy_from_slice(&21u16.to_be_bytes());
    b.extend(first);
    b.extend(loop_head(21, 31, 10));
    b.extend(coedge(30, 20, 30, 50, 0, 40, false));
    b.extend(coedge(31, 21, 31, 51, 0, 41, false));
    b.extend(edge_use_with_canonical(40, 30, 70, 900));
    b.extend(edge_use_with_canonical(41, 31, 71, 900));
    b.extend(vertex_use(50, 60));
    b.extend(vertex_use(51, 61));
    b.extend(world_point(60, [-1.0, 0.0, 0.0]));
    b.extend(world_point(61, [-1.0, 0.0, 1.0]));
    complete_fixture_vertex_owners(&mut b);
    b
}

pub fn sphere_patch_body() -> Vec<u8> {
    let mut b = sphere_carrier(100, [0.0, 0.0, 0.0], 1.0);
    for (attr, axis) in [
        (70, [1.0, 0.0, 0.0]),
        (71, [0.0, 1.0, 0.0]),
        (72, [0.0, 0.0, 1.0]),
    ] {
        let mut circle = circle_carrier(attr, [0.0, 0.0, 0.0], axis, 1.0);
        circle[COMPACT_MARKER_AT] = 0x2d;
        b.extend(circle);
    }
    b.extend(bridge(10, 20, 100));
    push_triangle_loop(
        &mut b,
        [72, 70, 71],
        [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
    );
    complete_fixture_vertex_owners(&mut b);
    b
}

pub fn f64_array(tag: u8, attr: u16, values: &[f64]) -> Vec<u8> {
    let mut b = vec![0x00, tag, 0x2b];
    be32(
        &mut b,
        u32::try_from(values.len()).unwrap_or_else(|error| panic!("length fits u32: {error:?}")),
    );
    be16(&mut b, attr);
    for value in values {
        bef64(&mut b, *value);
    }
    b
}

pub fn u16_array(attr: u16, values: &[u16]) -> Vec<u8> {
    let mut b = vec![0x00, 0x7f, 0x2b];
    be32(
        &mut b,
        u32::try_from(values.len()).unwrap_or_else(|error| panic!("length fits u32: {error:?}")),
    );
    be16(&mut b, attr);
    for value in values {
        be16(&mut b, *value);
    }
    b
}

fn remove_array_type_markers(bytes: &mut Vec<u8>) {
    let mut offset = 0;
    while offset + 2 < bytes.len() {
        if bytes[offset] == 0
            && matches!(bytes[offset + 1], 0x2d | 0x7f | 0x80)
            && bytes[offset + 2] == 0x2b
        {
            bytes.remove(offset + 2);
        }
        offset += 1;
    }
}

/// Bytes of a bare `00 86` `B_CURVE` record with short pointers, its tag
/// and its body (`parasolid.md` §6.2).
const B_CURVE_RECORD_LEN: usize = 2 + crate::layout::b_curve_short::LEN;

/// A bare `00 86` `B_CURVE` record `wrapper_attr` whose `nurbs` pointer names
/// `descriptor_attr`: node identifier 1, null pointers, sense `+`.
fn b_curve(wrapper_attr: u16, descriptor_attr: u16) -> Vec<u8> {
    let mut b = compact_carrier_header(0x86, wrapper_attr, 1);
    b[4..8].copy_from_slice(&1u32.to_be_bytes());
    be16(&mut b, descriptor_attr);
    be16(&mut b, 1);
    b
}

fn bezier_curve_carrier(
    wrapper_attr: u16,
    descriptor_attr: u16,
    degree: u16,
    dimension: u16,
    flags: u32,
    poles: &[f64],
) -> Vec<u8> {
    let control_attr = descriptor_attr + 1;
    let mult_attr = descriptor_attr + 2;
    let knot_attr = descriptor_attr + 3;
    let mut b = b_curve(wrapper_attr, descriptor_attr);
    b.extend_from_slice(&[0x00, 0x88]);
    be16(&mut b, descriptor_attr);
    be16(&mut b, degree);
    be32(
        &mut b,
        u32::try_from(poles.len() / usize::from(dimension))
            .unwrap_or_else(|error| panic!("pole count fits u32: {error:?}")),
    );
    be16(&mut b, dimension);
    be32(&mut b, 2);
    b.push(0);
    be32(&mut b, flags);
    be16(&mut b, control_attr);
    be16(&mut b, mult_attr);
    be16(&mut b, knot_attr);
    b.extend(f64_array(0x2d, control_attr, poles));
    b.extend(u16_array(mult_attr, &[degree + 1, degree + 1]));
    b.extend(f64_array(0x80, knot_attr, &[0.0, 1.0]));
    b
}

pub fn nurbs_curve_carrier(wrapper_attr: u16, descriptor_attr: u16) -> Vec<u8> {
    bezier_curve_carrier(
        wrapper_attr,
        descriptor_attr,
        2,
        3,
        0,
        &[0.0, 0.0, 0.0, 0.5, 1.0, 0.0, 1.0, 0.0, 0.0],
    )
}

pub fn typed_nurbs_curve_carrier(wrapper_attr: u16, descriptor_attr: u16) -> Vec<u8> {
    let mut bytes = nurbs_curve_carrier(wrapper_attr, descriptor_attr);
    let descriptor = bytes.split_off(B_CURVE_RECORD_LEN);
    bytes.truncate(4);
    be32(&mut bytes, 0x1a);
    for reference in [
        descriptor_attr + 20,
        descriptor_attr + 21,
        descriptor_attr + 22,
    ] {
        be16(&mut bytes, reference);
    }
    be16(&mut bytes, 1);
    bytes.push(0x2b);
    be16(&mut bytes, descriptor_attr);
    be16(&mut bytes, descriptor_attr + 1);
    bytes.extend(descriptor);
    remove_array_type_markers(&mut bytes);
    bytes
}

fn rational_nurbs_curve_carrier(wrapper_attr: u16, descriptor_attr: u16) -> Vec<u8> {
    bezier_curve_carrier(
        wrapper_attr,
        descriptor_attr,
        2,
        4,
        0x0000_0100,
        &[0.0, 0.0, 0.0, 1.0, 0.25, 0.5, 0.0, 0.5, 1.0, 0.0, 0.0, 1.0],
    )
}

pub fn linear_nurbs_curve_carrier(wrapper_attr: u16, descriptor_attr: u16) -> Vec<u8> {
    linear_nurbs_curve_carrier_through(
        wrapper_attr,
        descriptor_attr,
        [0.0, 0.0, 0.0],
        [1.0, 0.0, 0.0],
    )
}

/// A degree-one B-spline carrier with poles `first` and `last` in metres.
pub fn linear_nurbs_curve_carrier_through(
    wrapper_attr: u16,
    descriptor_attr: u16,
    first: [f64; 3],
    last: [f64; 3],
) -> Vec<u8> {
    let poles = [first, last].concat();
    bezier_curve_carrier(wrapper_attr, descriptor_attr, 1, 3, 0, &poles)
}

pub fn bounded_curve_wrapper(
    attr: u16,
    source_attr: u16,
    start: [f64; 3],
    end: [f64; 3],
    start_parameter: f64,
    end_parameter: f64,
) -> Vec<u8> {
    let mut bytes = compact_carrier_header(0x85, attr, 0);
    be16(&mut bytes, source_attr);
    push_f64s(
        &mut bytes,
        start
            .into_iter()
            .chain(end)
            .chain([start_parameter, end_parameter]),
    );
    bytes
}

pub fn nurbs_surface_carrier(wrapper_attr: u16, descriptor_attr: u16, bridge_attr: u16) -> Vec<u8> {
    nurbs_surface_carrier_with_v_knot_storage(
        wrapper_attr,
        descriptor_attr,
        bridge_attr,
        &[2, 2],
        &[0.0, 1.0],
    )
}

pub fn compact_f64_array(attr: u16, values: &[f64]) -> Vec<u8> {
    let mut bytes = vec![
        0,
        u8::try_from(values.len())
            .unwrap_or_else(|error| panic!("compact f64 array count: {error:?}")),
    ];
    be16(&mut bytes, attr);
    for value in values {
        bef64(&mut bytes, *value);
    }
    bytes
}

fn compact_u16_array(attr: u16, values: &[u16]) -> Vec<u8> {
    let mut bytes = vec![
        0,
        u8::try_from(values.len())
            .unwrap_or_else(|error| panic!("compact u16 array count: {error:?}")),
    ];
    be16(&mut bytes, attr);
    for value in values {
        be16(&mut bytes, *value);
    }
    bytes
}

pub fn compact_counted_nurbs_surface_carrier(
    wrapper_attr: u16,
    descriptor_attr: u16,
    bridge_attr: u16,
) -> Vec<u8> {
    let mut bytes = nurbs_surface_carrier(wrapper_attr, descriptor_attr, bridge_attr);
    let arrays = bytes
        .windows(3)
        .position(|window| window == [0x00, 0x2d, 0x2b])
        .unwrap_or_else(|| panic!("first long array"));
    bytes.truncate(arrays);
    bytes.extend(compact_f64_array(
        descriptor_attr + 1,
        &[0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 1.0, 0.0, 0.0, 1.0, 1.0, 0.5],
    ));
    for attr in [descriptor_attr + 2, descriptor_attr + 3] {
        bytes.extend(compact_u16_array(attr, &[2, 2, 0, 0]));
    }
    for attr in [descriptor_attr + 4, descriptor_attr + 5] {
        bytes.extend(compact_f64_array(
            attr,
            &[
                0.0,
                1.0,
                f64::from_bits(0x7ff8_0000_0000_0001),
                f64::from_bits(0x7ff8_0000_0000_0002),
            ],
        ));
    }
    bytes
}

pub fn nurbs_surface_carrier_with_terminal_knot_slot(
    wrapper_attr: u16,
    descriptor_attr: u16,
    bridge_attr: u16,
) -> Vec<u8> {
    nurbs_surface_carrier_with_v_knot_storage(
        wrapper_attr,
        descriptor_attr,
        bridge_attr,
        &[2, 2, 0],
        &[0.0, 1.0, f64::from_bits(0x7ff8_0000_0000_0001)],
    )
}

pub fn nurbs_surface_carrier_with_v_knot_storage(
    wrapper_attr: u16,
    descriptor_attr: u16,
    bridge_attr: u16,
    v_multiplicities: &[u16],
    v_unique_knots: &[f64],
) -> Vec<u8> {
    let control_attr = descriptor_attr + 1;
    let u_mult_attr = descriptor_attr + 2;
    let v_mult_attr = descriptor_attr + 3;
    let u_knot_attr = descriptor_attr + 4;
    let v_knot_attr = descriptor_attr + 5;
    let mut b = vec![0x00, 0x7c];
    be16(&mut b, wrapper_attr);
    be32(&mut b, 1);
    for reference in [0, bridge_attr, 0, 0, 0] {
        be16(&mut b, reference);
    }
    b.push(0x2b);
    be16(&mut b, descriptor_attr);
    be16(&mut b, 0);
    b.extend_from_slice(&[0x00, 0x7e]);
    be16(&mut b, descriptor_attr);
    b.extend_from_slice(&[0, 0]);
    be16(&mut b, 1);
    be16(&mut b, 1);
    be32(&mut b, 2);
    be32(&mut b, 2);
    b.extend_from_slice(&[1, 1]);
    be32(&mut b, 2);
    be32(&mut b, 2);
    b.push(0);
    b.extend_from_slice(&[0, 0]);
    b.push(0x0c);
    be16(&mut b, 3);
    for reference in [
        control_attr,
        u_mult_attr,
        v_mult_attr,
        u_knot_attr,
        v_knot_attr,
    ] {
        be16(&mut b, reference);
    }
    b.extend(f64_array(
        0x2d,
        control_attr,
        &[0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 1.0, 0.0, 0.0, 1.0, 1.0, 0.5],
    ));
    b.extend(u16_array(u_mult_attr, &[2, 2]));
    b.extend(u16_array(v_mult_attr, v_multiplicities));
    b.extend(f64_array(0x80, u_knot_attr, &[0.0, 1.0]));
    b.extend(f64_array(0x80, v_knot_attr, v_unique_knots));
    b
}

pub fn rational_nurbs_surface_carrier(
    wrapper_attr: u16,
    descriptor_attr: u16,
    bridge_attr: u16,
) -> Vec<u8> {
    let mut bytes = nurbs_surface_carrier(wrapper_attr, descriptor_attr, bridge_attr);
    let descriptor = bytes
        .windows(2)
        .position(|window| window == [0x00, 0x7e])
        .unwrap();
    bytes[descriptor + 28] = 1;
    bytes[descriptor + 32..descriptor + 34].copy_from_slice(&4u16.to_be_bytes());
    let control = bytes
        .windows(3)
        .position(|window| window == [0x00, 0x2d, 0x2b])
        .unwrap();
    let old_end = control + 9 + 12 * 8;
    let mut replacement = f64_array(
        0x2d,
        descriptor_attr + 1,
        &[
            0.0, 0.0, 0.0, 1.0, 0.0, 0.5, 0.0, 0.5, 1.0, 0.0, 0.0, 1.0, 0.5, 0.5, 0.25, 0.5,
        ],
    );
    bytes.splice(control..old_end, replacement.drain(..));
    bytes
}

pub fn markerless_nurbs_surface_carrier(
    wrapper_attr: u16,
    descriptor_attr: u16,
    bridge_attr: u16,
) -> Vec<u8> {
    let mut bytes = nurbs_surface_carrier(wrapper_attr, descriptor_attr, bridge_attr);
    remove_array_type_markers(&mut bytes);
    bytes
}

/// Bridge `00 0e`: `refs[2]` = loop head, `refs[4]` = surface carrier.
pub fn bridge(attr: u16, loop_attr: u16, surface_attr: u16) -> Vec<u8> {
    let mut b = vec![0x00, 0x0e];
    be16(&mut b, attr);
    be32(&mut b, 0);
    be16(&mut b, 0);
    b.extend_from_slice(&NULL_REAL_BYTES);
    let refs = [0u16, 0, loop_attr, 0, surface_attr];
    for r in refs {
        be16(&mut b, r);
    }
    b.push(0x2b);
    b.extend_from_slice(&[0u8; 10]);
    b
}

pub fn bridge_owned(attr: u16, loop_attr: u16, surface_attr: u16, owner: u16) -> Vec<u8> {
    let mut b = bridge(attr, loop_attr, surface_attr);
    b[8..10].copy_from_slice(&owner.to_be_bytes());
    b
}

pub const FACE_COLOR_DEFINITION_ID: u16 = 16;

pub fn face_color_definition() -> Vec<u8> {
    face_color_definition_records().concat()
}

/// The class record and the instance record of the face colour definition.
pub fn face_color_definition_records() -> [Vec<u8>; 2] {
    let family = b"SDL/TYSA_COLOUR";
    let mut key = vec![0x00, 0x4f];
    be32(
        &mut key,
        u32::try_from(family.len()).unwrap_or_else(|error| panic!("length fits u32: {error:?}")),
    );
    be16(&mut key, 15);
    key.extend_from_slice(family);
    let mut definition = vec![0x00, 0x50];
    be32(&mut definition, 1);
    be16(&mut definition, FACE_COLOR_DEFINITION_ID);
    be16(&mut definition, 1);
    be16(&mut definition, 15);
    be32(&mut definition, 8001);
    definition.extend([0; 8]);
    be16(&mut definition, 1);
    definition.extend([0; 14]);
    definition.push(2);
    [key, definition]
}

pub fn entity51(flags: u32, attr: u16, disc: u16, slots: &[u16]) -> Vec<u8> {
    let slot_count =
        match u8::try_from(flags).unwrap_or_else(|error| panic!("flags fit u8: {error:?}")) {
            flo @ 1..=0x20 => 5 + usize::from(flo),
            flo => panic!("unsupported synthetic entity flo {flo}"),
        };
    assert!(slots.len() <= slot_count, "too many synthetic entity slots");
    let mut b = vec![0x00, 0x51];
    be32(&mut b, flags);
    be16(&mut b, attr);
    be32(&mut b, 1);
    be16(&mut b, disc);
    for slot in slots {
        be16(&mut b, *slot);
    }
    for _ in slots.len()..slot_count {
        be16(&mut b, 1);
    }
    b
}

pub fn entity53_color(attr: u16, rgb: [f64; 3]) -> Vec<u8> {
    let mut b = vec![0x00, 0x53];
    be32(&mut b, 3);
    be16(&mut b, attr);
    for value in rgb {
        bef64(&mut b, value);
    }
    b
}

/// Loop head `00 0f`: `refs[1]` = first coedge, `refs[2]` = owning bridge.
pub fn loop_head(attr: u16, first_coedge: u16, bridge_attr: u16) -> Vec<u8> {
    let mut b = vec![0x00, 0x0f];
    be16(&mut b, attr);
    be32(&mut b, 0);
    let refs = [0u16, first_coedge, bridge_attr, 0];
    for r in refs {
        be16(&mut b, r);
    }
    b
}

pub fn framed_topology_loop(
    attr: u16,
    node: u32,
    refs: [u16; 4],
    tripled: bool,
    first_of_type: bool,
) -> Vec<u8> {
    let mut bytes = vec![0, 0x0f];
    if first_of_type {
        bytes.push(0xff);
    }
    be16(&mut bytes, attr);
    be32(&mut bytes, node);
    for reference in refs {
        be16(&mut bytes, reference);
        if tripled {
            bytes.push(1);
        }
    }
    bytes
}

/// Coedge `00 11`: `refs[1]` owner loop, `refs[3]` next, `refs[4]` start
/// vertex-use, `refs[5]` twin, `refs[6]` edge-use; marker is the local sense.
#[allow(clippy::too_many_arguments)]
pub fn coedge(
    attr: u16,
    owner_loop: u16,
    next: u16,
    start_vuse: u16,
    twin: u16,
    edge_use: u16,
    reversed: bool,
) -> Vec<u8> {
    let mut b = vec![0x00, 0x11];
    be16(&mut b, attr);
    let refs = [0u16, owner_loop, 0, next, start_vuse, twin, edge_use, 0, 0];
    for r in refs {
        be16(&mut b, r);
    }
    b.push(if reversed { 0x2d } else { 0x2b });
    b
}

pub fn tripled_coedge(
    attr: u16,
    owner_loop: u16,
    next: u16,
    start_vuse: u16,
    edge_use: u16,
) -> Vec<u8> {
    let mut b = vec![0x00, 0x11];
    be16(&mut b, attr);
    for reference in [0, owner_loop, 0, next, start_vuse, 0, edge_use, 0, 0] {
        be16(&mut b, reference);
        b.push(1);
    }
    b.push(0x2b);
    b
}

pub fn framed_topology_fin(
    attr: u16,
    refs: [u16; 9],
    tripled: bool,
    first_of_type: bool,
    reversed: bool,
) -> Vec<u8> {
    let mut bytes = vec![0, 0x11];
    if first_of_type {
        bytes.push(0xff);
    }
    be16(&mut bytes, attr);
    for reference in refs {
        be16(&mut bytes, reference);
        if tripled {
            bytes.push(1);
        }
    }
    bytes.push(if reversed { 0x2d } else { 0x2b });
    bytes
}

/// Edge-use `00 10`: `refs[3]` = support curve carrier (0 = none).
pub fn edge_use(attr: u16, curve_attr: u16) -> Vec<u8> {
    edge_use_with_canonical(attr, 0, curve_attr, 900)
}

fn edge_use_with_canonical(
    attr: u16,
    canonical_coedge: u16,
    curve_attr: u16,
    owner: u16,
) -> Vec<u8> {
    let mut b = vec![0x00, 0x10];
    be16(&mut b, attr);
    be32(&mut b, 0);
    be16(&mut b, 0);
    b.extend_from_slice(&NULL_REAL_BYTES);
    let refs = [canonical_coedge, 0, 0, curve_attr, 0, 0];
    for r in refs {
        be16(&mut b, r);
    }
    be16(&mut b, owner);
    b
}

fn prefixed_edge_use(attr: u16, curve_attr: u16) -> Vec<u8> {
    let mut b = vec![0x00, 0x10];
    be16(&mut b, attr);
    be32(&mut b, 0);
    be16(&mut b, 0);
    b.extend_from_slice(&[1, 0, 0]);
    b.extend_from_slice(&NULL_REAL_BYTES);
    for reference in [0u16, 0, curve_attr] {
        b.push(1);
        be16(&mut b, reference);
    }
    b
}

pub fn suffix_prefixed_edge_use(attr: u16, curve_attr: u16) -> Vec<u8> {
    let mut b = vec![0x00, 0x10];
    be16(&mut b, attr);
    be32(&mut b, 0);
    be16(&mut b, 0);
    b.extend_from_slice(&[1, 0, 0]);
    b.extend_from_slice(&NULL_REAL_BYTES);
    for reference in [0x0101, 0x0102, curve_attr] {
        be16(&mut b, reference);
        b.push(1);
    }
    b
}

/// The compact common header of `tag`: `attr`, an ordinal, five references
/// and the sense marker.
pub fn sp_curve_header(tag: u8, attr: u16) -> Vec<u8> {
    let mut bytes = vec![0x00, tag];
    be16(&mut bytes, attr);
    be32(&mut bytes, 1);
    for reference in [0, 11, 0, 0, 0] {
        be16(&mut bytes, reference);
    }
    bytes.push(0x2b);
    bytes
}

/// A two-dimensional `00 86` B-curve (attr 60, descriptor 61, arrays 62 to
/// 64), degree 1 from `from` to `to`; `rational` stores the poles as
/// `u·w v·w w` with weights 1 and 2.
pub fn planar_b_curve(from: [f64; 2], to: [f64; 2], rational: bool) -> Vec<u8> {
    let mut bytes = sp_curve_header(0x86, 60);
    be16(&mut bytes, 61);
    bytes.extend_from_slice(&[0x00, 0x88]);
    be16(&mut bytes, 61);
    be16(&mut bytes, 1);
    be32(&mut bytes, 2);
    be16(&mut bytes, if rational { 3 } else { 2 });
    be32(&mut bytes, 2);
    bytes.extend_from_slice(&[0, 0, 0, u8::from(rational), 0]);
    for reference in [62, 63, 64] {
        be16(&mut bytes, reference);
    }
    let poles = if rational {
        vec![from[0], from[1], 1.0, to[0] * 2.0, to[1] * 2.0, 2.0]
    } else {
        vec![from[0], from[1], to[0], to[1]]
    };
    bytes.extend(f64_array(0x2d, 62, &poles));
    bytes.extend(u16_array(63, &[2, 2]));
    bytes.extend(f64_array(0x80, 64, &[0.0, 1.0]));
    bytes
}

/// An `SP_CURVE` (attr 70) on `surface` naming the B-curve 60, and a bounded
/// curve (attr 75) over `[0, 1]` with the stored ends `ends`, in metres.
pub fn sp_curve_records(surface: u16, ends: [[f64; 3]; 2]) -> Vec<u8> {
    let mut bytes = sp_curve_header(0x89, 70);
    for reference in [surface, 60, 0] {
        be16(&mut bytes, reference);
    }
    bef64(&mut bytes, NULL_REAL);
    bytes.extend(sp_curve_header(0x85, 75));
    be16(&mut bytes, 70);
    for value in ends.into_iter().flatten().chain([0.0, 1.0]) {
        bef64(&mut bytes, value);
    }
    bytes
}

/// `coedge` bytes with `curve` as the fin's own curve, `refs[7]` (spec §7.6).
pub fn with_fin_curve(mut coedge: Vec<u8>, curve: u16) -> Vec<u8> {
    coedge[18..20].copy_from_slice(&curve.to_be_bytes());
    coedge
}

/// A tolerant `00 10` edge-use: the null `1` in its curve slot and
/// `tolerance_m` in its tolerance slot (spec §7.6).
pub fn tolerant_edge_use(attr: u16, tolerance_m: f64) -> Vec<u8> {
    let mut b = edge_use(attr, 1);
    b[10..18].copy_from_slice(&tolerance_m.to_be_bytes());
    b
}

/// Vertex-use `00 12`: `refs[4]` = world-point attr; magic at body+16.
pub fn vertex_use(attr: u16, point_attr: u16) -> Vec<u8> {
    framed_topology_vertex(attr, 0, [0, 0, 0, 0, point_attr], None, 0, false, false)
}

fn tripled_vertex_use(attr: u16, point_attr: u16) -> Vec<u8> {
    framed_topology_vertex(attr, 0, [0, 0, 0, 0, point_attr], None, 0, true, false)
}

pub fn framed_topology_vertex(
    attr: u16,
    node: u32,
    refs: [u16; 5],
    tolerance: Option<f64>,
    owner: u16,
    tripled: bool,
    first_of_type: bool,
) -> Vec<u8> {
    let mut bytes = vec![0, 0x12];
    if first_of_type {
        bytes.push(0xff);
    }
    be16(&mut bytes, attr);
    be32(&mut bytes, node);
    for reference in refs {
        be16(&mut bytes, reference);
        if tripled {
            bytes.push(1);
        }
    }
    if let Some(tolerance) = tolerance {
        bef64(&mut bytes, tolerance);
    } else {
        bytes.extend(NULL_REAL_BYTES);
    }
    be16(&mut bytes, owner);
    if tripled {
        bytes.push(1);
    }
    bytes
}

fn fixture_vertex_owner_offsets(bytes: &[u8]) -> Vec<usize> {
    let mut offsets = Vec::new();
    for off in 0..bytes.len().saturating_sub(27) {
        if bytes.get(off..off + 2) != Some(&[0, 0x12]) {
            continue;
        }
        let Some(p) = past_escape(bytes, off + 2) else {
            continue;
        };
        for (tolerance, owner_at, tripled) in [(16, 24, false), (21, 29, true)] {
            if bytes.get(p + tolerance..p + tolerance + NULL_REAL_BYTES.len())
                != Some(NULL_REAL_BYTES.as_slice())
            {
                continue;
            }
            if bytes.get(p + owner_at..p + owner_at + 2) != Some(&[0, 0]) {
                continue;
            }
            if tripled && bytes.get(p + owner_at + 2) != Some(&1) {
                continue;
            }
            offsets.push(p + owner_at);
        }
    }
    offsets
}

fn bind_fixture_vertex_owners(bytes: &mut [u8], owner: u16) {
    for at in fixture_vertex_owner_offsets(bytes) {
        bytes[at..at + 2].copy_from_slice(&owner.to_be_bytes());
    }
}

pub fn fixture_vertex_owner_class(attr: u16) -> Vec<u8> {
    let mut bytes = Vec::new();
    typed_prefix(&mut bytes, [0, 0x0c], attr, 100_000 + u32::from(attr));
    for _ in 0..6 {
        typed_ref(&mut bytes, 0);
    }
    bef64(&mut bytes, 1000.0);
    bef64(&mut bytes, 1.0e-8);
    for _ in 0..3 {
        typed_ref(&mut bytes, 0);
    }
    bytes.push(1);
    typed_ref(&mut bytes, 0);
    bytes.extend([6, 1]);
    for reference in [
        0,
        0,
        0,
        0,
        if attr == 0x7ffd { 0x7ffc } else { 0x7ffd },
        0,
        0,
    ] {
        typed_ref(&mut bytes, reference);
    }
    bytes
}

pub fn complete_fixture_vertex_owners(bytes: &mut Vec<u8>) {
    use cadmpeg_core::decode::View;
    if fixture_vertex_owner_offsets(bytes).is_empty() {
        return;
    }
    let mut bodies = std::collections::BTreeSet::new();
    for off in 0..bytes.len().saturating_sub(9) {
        if bytes.get(off..off + 3) != Some(&[0, 0x0c, 0xff]) {
            continue;
        }
        let Some(attr) = View::u16_be_at(bytes, off + 3) else {
            continue;
        };
        if View::u32_be_at(bytes, off + 5) == Some(100_000 + u32::from(attr)) {
            bodies.insert(attr);
        }
    }
    assert!(
        bodies.len() <= 1,
        "multi-owner fixtures must set each VERTEX owner explicitly"
    );
    if let Some(owner) = bodies.first() {
        bind_fixture_vertex_owners(bytes, *owner);
    } else {
        let owner = (0x7f00u16..=0x7ffe)
            .rev()
            .find(|attr| !bytes.windows(2).any(|window| window == attr.to_be_bytes()))
            .unwrap_or_else(|| panic!("reserved fixture owner index"));
        bind_fixture_vertex_owners(bytes, owner);
        bytes.extend(fixture_vertex_owner_class(owner));
    }
}

/// World point `00 1d`: xyz f64 BE (metres) at body+14.
pub fn world_point(attr: u16, xyz: [f64; 3]) -> Vec<u8> {
    let mut b = vec![0x00, 0x1d];
    be16(&mut b, attr);
    be32(&mut b, 0);
    for _ in 0..4 {
        be16(&mut b, 0);
    }
    push_f64s(&mut b, xyz);
    b
}

pub fn tripled_world_point(attr: u16, xyz: [f64; 3]) -> Vec<u8> {
    let mut b = vec![0x00, 0x1d];
    be16(&mut b, attr);
    be32(&mut b, 0);
    for _ in 0..4 {
        be16(&mut b, 0);
        b.push(1);
    }
    push_f64s(&mut b, xyz);
    b
}

fn push_triangle_topology(b: &mut Vec<u8>, edge_curves: [u16; 3]) {
    b.extend(loop_head(20, 30, 10));
    for (c, next, v, e) in [
        (30u16, 31u16, 50u16, 40u16),
        (31, 32, 51, 41),
        (32, 30, 52, 42),
    ] {
        b.extend(coedge(c, 20, next, v, 0, e, false));
    }
    for (e, curve) in [40u16, 41, 42].into_iter().zip(edge_curves) {
        b.extend(edge_use(e, curve));
    }
    for (v, p) in [(50u16, 60u16), (51, 61), (52, 62)] {
        b.extend(vertex_use(v, p));
    }
}

fn push_triangle_loop(b: &mut Vec<u8>, edge_curves: [u16; 3], points: [[f64; 3]; 3]) {
    push_triangle_topology(b, edge_curves);
    for (p, xyz) in [60u16, 61, 62].into_iter().zip(points) {
        b.extend(world_point(p, xyz));
    }
}

pub fn tripled_triangle_body() -> Vec<u8> {
    let mut b = plane_carrier(100, [0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.0, 1.0, 0.0]);
    b.extend(bridge(10, 20, 100));
    b.extend(loop_head(20, 30, 10));
    for (c, next, v, e) in [(30, 31, 50, 40), (31, 32, 51, 41), (32, 30, 52, 42)] {
        b.extend(tripled_coedge(c, 20, next, v, e));
    }
    for e in [40, 41, 42] {
        b.extend(edge_use(e, 0));
    }
    for (v, p) in [(50, 60), (51, 61), (52, 62)] {
        b.extend(tripled_vertex_use(v, p));
    }
    for (p, xyz) in [
        (60, [0.0, 0.0, 0.0]),
        (61, [1.0, 0.0, 0.0]),
        (62, [0.0, 1.0, 0.0]),
    ] {
        b.extend(tripled_world_point(p, xyz));
    }
    typed_single_face_ownership(&mut b, 900, 901, 902, 10, 100, 1);
    b
}

pub fn prefixed_edge_triangle_body() -> Vec<u8> {
    let mut b = tripled_triangle_body();
    b.extend(prefixed_line_carrier(70, [0.0, 0.0, 0.0], [1.0, 0.0, 0.0]));
    b.extend(prefixed_edge_use(40, 70));
    b
}

pub fn suffix_prefixed_edge_triangle_body() -> Vec<u8> {
    let mut b = tripled_triangle_body();
    b.extend(prefixed_line_carrier(
        0x0103,
        [0.0, 0.0, 0.0],
        [1.0, 0.0, 0.0],
    ));
    b.extend(suffix_prefixed_edge_use(40, 0x0103));
    b
}

fn typed_ref(bytes: &mut Vec<u8>, value: u32) {
    assert!(
        value <= 0x7fff,
        "synthetic typed reference must fit one cell"
    );
    be16(
        bytes,
        u16::try_from(value).unwrap_or_else(|error| panic!("value fits u16: {error:?}")),
    );
}

fn typed_prefix(bytes: &mut Vec<u8>, tag: [u8; 2], attr: u16, node_id: u32) {
    bytes.extend_from_slice(&tag);
    bytes.push(0xff);
    be16(bytes, attr);
    be32(bytes, node_id);
}

fn typed_single_face_ownership(
    bytes: &mut Vec<u8>,
    body_attr: u16,
    shell_attr: u16,
    region_attr: u16,
    face_attr: u16,
    surface_attr: u16,
    body_type: u8,
) {
    bind_fixture_vertex_owners(bytes, body_attr);
    typed_prefix(
        bytes,
        [0x00, 0x0c],
        body_attr,
        100_000 + u32::from(body_attr),
    );
    for value in [5, 6, 1, 1, 1, 1] {
        typed_ref(bytes, value);
    }
    bef64(bytes, 1000.0);
    bef64(bytes, 1.0e-8);
    for value in [1, 1, 1] {
        typed_ref(bytes, value);
    }
    bytes.push(1);
    typed_ref(bytes, 2);
    bytes.push(body_type);
    bytes.push(1);
    for value in [u32::from(shell_attr), 1, 1, 1, 1, 1, 1] {
        typed_ref(bytes, value);
    }
    typed_ref(bytes, u32::from(region_attr));
    typed_ref(bytes, 1);
    typed_ref(bytes, 1);
    typed_ref(bytes, 1);

    typed_prefix(
        bytes,
        [0x00, 0x0d],
        shell_attr,
        200_000 + u32::from(shell_attr),
    );
    for value in [
        1,
        u32::from(body_attr),
        1,
        1,
        1,
        1,
        u32::from(region_attr),
        1,
    ] {
        typed_ref(bytes, value);
    }

    typed_prefix(
        bytes,
        [0x00, 0x13],
        region_attr,
        300_000 + u32::from(region_attr),
    );
    for value in [1, u32::from(body_attr), 1, 1, u32::from(shell_attr)] {
        typed_ref(bytes, value);
    }
    bytes.push(b'S');

    typed_prefix(
        bytes,
        [0x00, 0x0e],
        face_attr,
        400_000 + u32::from(face_attr),
    );
    typed_ref(bytes, 1);
    bytes.extend_from_slice(&NULL_REAL_BYTES);
    for value in [1, 1, 0, u32::from(shell_attr), u32::from(surface_attr)] {
        typed_ref(bytes, value);
    }
    bytes.push(0x2b);
    for _ in 0..5 {
        typed_ref(bytes, 1);
    }
}

/// One triangular planar face: a plane carrier, a bridge, a loop, three coedges
/// forming a closed ring, three edge-uses, three vertex-uses, and three points.
pub fn triangle_body() -> Vec<u8> {
    let mut b = plane_carrier(100, [0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    b.extend(bridge(10, 20, 100));
    push_triangle_loop(
        &mut b,
        [0, 0, 0],
        [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
    );
    typed_single_face_ownership(&mut b, 900, 901, 902, 10, 100, 1);
    b
}

/// A bare `00 4f` KEY record naming an attribute family.
pub fn attribute_name(node: u16, name: &str) -> Vec<u8> {
    let mut b = vec![0x00, 0x4f];
    b.extend(u32::try_from(name.len()).unwrap().to_be_bytes());
    b.extend(node.to_be_bytes());
    b.extend(name.as_bytes());
    b
}

/// A bare `00 50` `ATTRIB_DEF` record named by KEY `identifier`.
pub fn attribute_definition(node: u16, identifier: u16, fields: &[u8]) -> Vec<u8> {
    let mut b = vec![0x00, 0x50];
    b.extend(u32::try_from(fields.len()).unwrap().to_be_bytes());
    b.extend(node.to_be_bytes());
    b.extend(1_u16.to_be_bytes());
    b.extend(identifier.to_be_bytes());
    b.extend(9000_u32.to_be_bytes());
    b.extend([0; 8]);
    b.extend(1_u16.to_be_bytes());
    b.extend([0; 14]);
    b.extend(fields);
    b
}

/// A bare `00 52` `INT_VALUES` record with one value.
pub fn int_value(node: u16, value: u32) -> Vec<u8> {
    let mut b = vec![0x00, 0x52];
    b.extend(1_u32.to_be_bytes());
    b.extend(node.to_be_bytes());
    b.extend(value.to_be_bytes());
    b
}

/// A bare `00 51` ATTRIBUTE whose one field names `INT_VALUES` node `value_node`.
pub fn int_attribute(node: u16, definition: u16, owner: u16, value_node: u16) -> Vec<u8> {
    let mut b = vec![0x00, 0x51];
    b.extend(1_u32.to_be_bytes());
    b.extend(node.to_be_bytes());
    b.extend(u32::from(node).to_be_bytes());
    b.extend(definition.to_be_bytes());
    b.extend(owner.to_be_bytes());
    for reference in [1_u16, 1, 1, 1, value_node] {
        b.extend(reference.to_be_bytes());
    }
    b
}

/// An `SWEntUnchanged` family and one instance carrying face key `key` on `face_attr`.
pub fn face_key_attribute(face_attr: u16, key: u32) -> Vec<u8> {
    let mut b = attribute_name(701, "SWEntUnchanged");
    b.extend(attribute_definition(702, 701, &[1]));
    b.extend(int_value(703, key));
    b.extend(int_attribute(704, 702, face_attr, 703));
    b
}

pub fn nurbs_triangle_body() -> Vec<u8> {
    let mut body = triangle_body();
    let bridge_offset = body.windows(2).position(|w| w == [0x00, 0x0e]).unwrap();
    body[bridge_offset + 26..bridge_offset + 28].copy_from_slice(&180u16.to_be_bytes());
    let edge = body.windows(2).position(|w| w == [0x00, 0x10]).unwrap();
    body[edge + 24..edge + 26].copy_from_slice(&170u16.to_be_bytes());
    body.extend(nurbs_curve_carrier(170, 171));
    body.extend(nurbs_surface_carrier(180, 181, 10));
    body
}

pub fn triangle_body_with_overlapping_point() -> Vec<u8> {
    let mut b = plane_carrier(100, [0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let mut face_bridge = bridge(10, 20, 100);
    face_bridge.splice(31..31, world_point(60, [0.0, 0.0, 0.0]));
    b.extend(face_bridge);
    push_triangle_topology(&mut b, [0, 0, 0]);
    b.extend(world_point(61, [1.0, 0.0, 0.0]));
    b.extend(world_point(62, [0.0, 1.0, 0.0]));
    typed_single_face_ownership(&mut b, 900, 901, 902, 10, 100, 1);
    b
}

pub fn owned_triangle(base: u16, owner: u16, x: f64) -> Vec<u8> {
    owned_triangle_with_kind(base, owner, x, 1)
}

pub fn owned_triangle_with_kind(base: u16, owner: u16, x: f64, body_type: u8) -> Vec<u8> {
    let mut b = plane_carrier(base + 100, [x, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    b.extend(owned_triangle_on(
        base,
        owner,
        [[x, 0.0, 0.0], [x + 1.0, 0.0, 0.0], [x, 1.0, 0.0]],
        base + 100,
        body_type,
    ));
    b
}

/// One triangular face on the surface carrier `surface`, in a typed body of
/// its own. The carrier is the caller's.
pub fn owned_triangle_on(
    base: u16,
    owner: u16,
    points: [[f64; 3]; 3],
    surface: u16,
    body_type: u8,
) -> Vec<u8> {
    let mut b = bridge_owned(base + 10, base + 20, surface, owner);
    b.extend(loop_head(base + 20, base + 30, base + 10));
    for (c, next, v, e) in [(30, 31, 50, 40), (31, 32, 51, 41), (32, 30, 52, 42)] {
        b.extend(coedge(
            base + c,
            base + 20,
            base + next,
            base + v,
            0,
            base + e,
            false,
        ));
    }
    for e in [40, 41, 42] {
        b.extend(edge_use_with_canonical(base + e, 0, 0, owner));
    }
    for (v, p) in [(50, 60), (51, 61), (52, 62)] {
        b.extend(vertex_use(base + v, base + p));
    }
    for (p, xyz) in [60, 61, 62].into_iter().zip(points) {
        b.extend(world_point(base + p, xyz));
    }
    typed_single_face_ownership(
        &mut b,
        owner,
        base + 70,
        base + 80,
        base + 10,
        surface,
        body_type,
    );
    b
}

pub fn untyped_triangle(x: f64) -> Vec<u8> {
    let mut body = bridge(10, 20, 999);
    push_triangle_loop(
        &mut body,
        [999, 0, 0],
        [[x, 0.0, 0.0], [x + 1.0, 0.0, 0.0], [x, 1.0, 0.0]],
    );
    typed_single_face_ownership(&mut body, 900, 901, 902, 10, 999, 1);
    body
}

pub fn circular_sketch_body() -> Vec<u8> {
    let mut body = plane_carrier(100, [0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    body.extend(circle_carrier(70, [0.0, 0.0, 0.0], [0.0, 0.0, 1.0], 1.0));
    body.extend(bridge(10, 20, 100));
    body.extend(loop_head(20, 30, 10));
    body.extend(coedge(30, 20, 30, 50, 0, 40, false));
    body.extend(edge_use(40, 70));
    body.extend(vertex_use(50, 60));
    body.extend(world_point(60, [1.0, 0.0, 0.0]));
    typed_single_face_ownership(&mut body, 900, 901, 902, 10, 100, 1);
    body
}

pub fn arc_sketch_body() -> Vec<u8> {
    let mut body = plane_carrier(100, [0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    body.extend(circle_carrier(70, [0.0, 0.0, 0.0], [0.0, 0.0, 1.0], 1.0));
    body.extend(bridge(10, 20, 100));
    push_triangle_loop(
        &mut body,
        [70, 0, 0],
        [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 0.0]],
    );
    typed_single_face_ownership(&mut body, 900, 901, 902, 10, 100, 1);
    body
}

pub fn count_entity51_family(payload: &[u8], flags: u32, disc: u16) -> usize {
    use cadmpeg_core::decode::View;
    payload
        .windows(14)
        .filter(|window| {
            window[0..2] == [0x00, 0x51]
                && View::u32_be_at(window, 2) == Some(flags)
                && View::u16_be_at(window, 12) == Some(disc)
        })
        .count()
}

pub fn nurbs_sketch_body(rational: bool) -> Vec<u8> {
    let mut body = triangle_body();
    body.extend(if rational {
        rational_nurbs_curve_carrier(70, 80)
    } else {
        nurbs_curve_carrier(70, 80)
    });
    body.extend(edge_use(40, 70));
    body
}

/// Link a void region and a faceless solid region after the single region of
/// an owned-triangle body.
pub fn append_void_and_faceless_regions(
    bytes: &mut Vec<u8>,
    body_attr: u16,
    region_attr: u16,
    void_attr: u16,
    faceless_attr: u16,
) {
    let mut head = vec![0x00, 0x13, 0xff];
    be16(&mut head, region_attr);
    be32(&mut head, 300_000 + u32::from(region_attr));
    let at = bytes
        .windows(head.len())
        .position(|window| window == head)
        .unwrap_or_else(|| panic!("owned triangle region node"));
    let next_region = at + head.len() + 4;
    bytes.splice(next_region..next_region + 2, void_attr.to_be_bytes());

    typed_prefix(
        bytes,
        [0x00, 0x13],
        void_attr,
        300_000 + u32::from(void_attr),
    );
    for value in [
        1,
        u32::from(body_attr),
        u32::from(faceless_attr),
        u32::from(region_attr),
        1,
    ] {
        typed_ref(bytes, value);
    }
    bytes.push(b'V');
    typed_prefix(
        bytes,
        [0x00, 0x13],
        faceless_attr,
        300_000 + u32::from(faceless_attr),
    );
    for value in [1, u32::from(body_attr), 1, u32::from(void_attr), 1] {
        typed_ref(bytes, value);
    }
    bytes.push(b'S');
}
