// SPDX-License-Identifier: Apache-2.0
//! e5-family synthetic stream and CATPart builders.

use crate::container::{DIR_MAGIC, OUTER_MAGIC};
use crate::test_support::test_bytes::{be32, le_f32, le_f64};
use crate::test_support::test_container::descriptor;

pub(crate) fn e5_circle_stream() -> Vec<u8> {
    let mut record = vec![0u8; 113];
    record[..3].copy_from_slice(&[0xe5, 0x0d, 0x03]);
    record[3] = 0xc9;
    record[5..7].copy_from_slice(&100u16.to_le_bytes());
    let write = |record: &mut [u8], at: usize, value: f64| {
        record[at..at + 8].copy_from_slice(&le_f64(value));
    };
    for (at, value) in [
        (14, 10.0),
        (22, 20.0),
        (30, 30.0),
        (38, 1.0),
        (70, 1.0),
        (86, 2.5),
    ] {
        write(&mut record, at, value);
    }
    let mut edge = vec![0u8; 20];
    edge[..3].copy_from_slice(&[0xe5, 0x0d, 0x03]);
    edge[3] = 0xff;
    edge[5..7].copy_from_slice(&7u16.to_le_bytes());
    edge[13..20].copy_from_slice(&[0x85, 0x80, 0x81, 0x82, 0x80, 0x80, 0x21]);
    record.extend_from_slice(&edge);
    for xyz in [[12.5f32, 20.0, 30.0], [7.5, 20.0, 30.0]] {
        record.extend_from_slice(&[0x05, 0x08, 0x01]);
        for value in xyz {
            record.extend_from_slice(&le_f32(value));
        }
    }
    record
}

pub(crate) fn e5_torus_stream() -> Vec<u8> {
    let mut record = vec![0u8; 143];
    record[..3].copy_from_slice(&[0xe5, 0x0d, 0x03]);
    record[3] = 0xcc;
    record[5..7].copy_from_slice(&130u16.to_le_bytes());
    let write = |record: &mut [u8], at: usize, value: f64| {
        record[at..at + 8].copy_from_slice(&le_f64(value));
    };
    for (at, value) in [
        (14, 1.0),
        (22, 2.0),
        (30, 3.0),
        (38, 1.0),
        (102, 1.0),
        (110, 12.0),
        (118, 2.0),
    ] {
        write(&mut record, at, value);
    }
    record
}

pub(crate) fn e5_plane_stream() -> Vec<u8> {
    e5_plane_stream_with_transform_scalars(4)
}

pub(crate) fn e5_plane_stream_with_transform_scalars(scalar_count: usize) -> Vec<u8> {
    let mut payload = vec![0u8; 58 + 8 * scalar_count];
    payload[0] = 0x80;
    for (index, value) in [1.0f64, 2.0, 3.0].into_iter().enumerate() {
        payload[1 + 8 * index..9 + 8 * index].copy_from_slice(&le_f64(value));
    }
    payload[25] = 0x33;
    for index in 0..scalar_count {
        payload[26 + 8 * index..34 + 8 * index].copy_from_slice(&le_f64(1.0));
    }
    for (index, value) in [-4.0f64, 7.0, -2.0, 9.0].into_iter().enumerate() {
        let at = 26 + 8 * scalar_count + 8 * index;
        payload[at..at + 8].copy_from_slice(&le_f64(value));
    }
    let mut bytes = Vec::new();
    append_e5_record(&mut bytes, 0xc8, 42, &payload);
    bytes
}

pub(crate) fn e5_catpart() -> Vec<u8> {
    e5_catpart_appending(&[])
}

/// `file` with a coherent E5 walk in its outer preamble.
pub(crate) fn with_e5_preamble(file: Vec<u8>) -> Vec<u8> {
    let mut e5 = e5_circle_stream();
    for id in 2..=10 {
        append_e5_record(&mut e5, 0xfe, id, &[]);
    }
    crate::test_support::test_container::with_outer_preamble(file, &e5)
}

/// [`e5_catpart`] with `records` after its vertex records.
pub(crate) fn e5_catpart_appending(records: &[u8]) -> Vec<u8> {
    let mut main = e5_circle_stream();
    for id in 2..=10 {
        append_e5_record(&mut main, 0xfe, id, &[]);
    }
    main.extend_from_slice(records);
    let surf = vec![0u8];
    let main_off = 16u32;
    let surf_off = main_off + u32::try_from(main.len()).expect("fixture value fits u32");
    let dir_rel = surf_off + u32::try_from(surf.len()).expect("fixture value fits u32");
    let mut dir = Vec::new();
    dir.extend_from_slice(DIR_MAGIC);
    dir.extend_from_slice(&descriptor(
        "MainDataStream",
        main_off,
        u32::try_from(main.len()).expect("fixture value fits u32"),
    ));
    dir.extend_from_slice(&descriptor(
        "SurfacicReps",
        surf_off,
        u32::try_from(surf.len()).expect("fixture value fits u32"),
    ));
    dir.extend_from_slice(b"CB__END");
    let mut inner = Vec::new();
    inner.extend_from_slice(OUTER_MAGIC);
    inner.extend_from_slice(&be32(dir_rel));
    inner.extend_from_slice(&be32(
        u32::try_from(dir.len()).expect("fixture value fits u32"),
    ));
    inner.extend_from_slice(&main);
    inner.extend_from_slice(&surf);
    inner.extend_from_slice(&dir);
    let mut file = Vec::new();
    file.extend_from_slice(OUTER_MAGIC);
    file.extend_from_slice(&be32(
        16 + u32::try_from(inner.len()).expect("fixture value fits u32"),
    ));
    file.extend_from_slice(&be32(0));
    file.extend_from_slice(&inner);
    file
}

pub(crate) fn append_e5_record(bytes: &mut Vec<u8>, class: u8, id: u32, payload: &[u8]) {
    bytes.extend_from_slice(&[0xe5, 0x0d, 0x03, class, 0]);
    bytes.extend_from_slice(
        &(u16::try_from(payload.len()).expect("fixture value fits u16")).to_le_bytes(),
    );
    bytes.extend_from_slice(&[0, 0]);
    bytes.extend_from_slice(&id.to_le_bytes());
    bytes.extend_from_slice(payload);
}

/// A stream with one point group for each of `points`: the identity of the
/// group, which is below 100, and the position. Two groups make a coherent
/// stream.
pub(crate) fn e5_point_groups(points: &[(u8, [f64; 3])]) -> Vec<u8> {
    let mut bytes = Vec::new();
    for &(group, at) in points {
        let next = |step: u8| [0x81, 0x80 + group + step];
        let point = at.iter().flat_map(|value| value.to_le_bytes());
        for (step, class, payload) in [
            (4, 0x0a, std::iter::once(0x80).chain(point).collect()),
            (0, 0xf4, next(1).to_vec()),
            (1, 0x0c, [&next(2)[..], &[3, 0]].concat()),
            (2, 0xfe, [&next(3)[..], &[0]].concat()),
            (3, 0x0d, next(4).to_vec()),
        ] {
            append_e5_record(&mut bytes, class, u32::from(group + step), &payload);
        }
    }
    bytes
}

pub(crate) fn e5_d8_rolling_ball_stream() -> Vec<u8> {
    let mut payload = vec![0x80];
    payload.extend_from_slice(&2_u32.to_le_bytes());
    payload.extend_from_slice(&5_u32.to_le_bytes());
    payload.extend_from_slice(&[0; 8]);
    payload.extend_from_slice(&2_u32.to_le_bytes());
    payload.extend_from_slice(&[0; 4]);
    for knot in [2.0_f64, 5.0] {
        payload.extend_from_slice(&knot.to_le_bytes());
    }
    for multiplicity in [6_u32, 6] {
        payload.extend_from_slice(&multiplicity.to_le_bytes());
    }
    for row in [
        [
            2.0_f64,
            0.0,
            0.0,
            0.0,
            2.0,
            0.0,
            0.0,
            0.0,
            0.0,
            std::f64::consts::FRAC_PI_2,
        ],
        [
            3.0_f64,
            0.0,
            0.0,
            1.0,
            2.0,
            0.0,
            1.0,
            0.0,
            0.0,
            std::f64::consts::FRAC_PI_2,
        ],
    ] {
        for value in row {
            payload.extend_from_slice(&value.to_le_bytes());
        }
    }
    for row in [
        [0.1_f64, 0.2, 0.3, 0.4, 0.5, 0.6, 0.7, 0.8, 0.9, 1.0],
        [1.1_f64, 1.2, 1.3, 1.4, 1.5, 1.6, 1.7, 1.8, 1.9, 2.0],
        [2.1_f64, 2.2, 2.3, 2.4, 2.5, 2.6, 2.7, 2.8, 2.9, 3.0],
        [3.1_f64, 3.2, 3.3, 3.4, 3.5, 3.6, 3.7, 3.8, 3.9, 4.0],
    ] {
        for value in row {
            payload.extend_from_slice(&value.to_le_bytes());
        }
    }
    payload.extend_from_slice(&2.0_f64.to_le_bytes());
    payload.extend_from_slice(&5.0_f64.to_le_bytes());
    payload.extend_from_slice(&0.0_f64.to_le_bytes());
    payload.extend_from_slice(&2.0_f64.to_le_bytes());
    payload.extend_from_slice(&2.0_f64.to_le_bytes());
    payload.extend_from_slice(&(-1_i32).to_le_bytes());
    payload.extend_from_slice(&0.0_f64.to_le_bytes());
    payload.extend_from_slice(&2.0_f64.to_le_bytes());
    payload.extend_from_slice(&[1, 0, 0]);
    let mut stream = Vec::new();
    append_e5_record(&mut stream, 0xd8, 42, &payload);
    stream
}

pub(crate) fn e5_uv_line_payload(surface: u16, offset: f64) -> Vec<u8> {
    let mut payload = vec![0x81, 0x18];
    payload.extend_from_slice(&surface.to_le_bytes());
    for value in [offset, 0.0, 1.0, 0.0, -1.0, 1.0] {
        payload.extend_from_slice(&le_f64(value));
    }
    payload
}

pub(crate) fn e5_torus_topology_stream() -> Vec<u8> {
    let mut bytes = Vec::new();

    let mut torus = vec![0; 130];
    for (offset, value) in [
        (1, 0.0),
        (9, 0.0),
        (17, 0.0),
        (25, 1.0),
        (33, 0.0),
        (41, 0.0),
        (73, 0.0),
        (81, 0.0),
        (89, 1.0),
        (97, 10.0),
        (105, 2.0),
    ] {
        torus[offset..offset + 8].copy_from_slice(&le_f64(value));
    }
    append_e5_record(&mut bytes, 0xcc, 50, &torus);

    for id in [10u32, 20, 30, 40] {
        append_e5_record(&mut bytes, 0xfe, id, &[]);
    }

    let raw_corners = [
        [0.0, 0.0],
        [5.0 * std::f64::consts::PI, std::f64::consts::FRAC_PI_2],
        [5.0 * std::f64::consts::PI, std::f64::consts::PI],
        [0.0, std::f64::consts::PI],
    ];
    for index in 0..4 {
        let start = raw_corners[index];
        let end = raw_corners[(index + 1) % 4];
        let mut payload = vec![0x81, 0xb2];
        for value in [
            start[0],
            start[1],
            end[0] - start[0],
            end[1] - start[1],
            0.0,
            1.0,
        ] {
            payload.extend_from_slice(&le_f64(value));
        }
        append_e5_record(
            &mut bytes,
            0x96,
            60 + u32::try_from(index).expect("fixture value fits u32"),
            &payload,
        );

        let mut support = vec![
            0x81,
            0xbc + u8::try_from(index).expect("fixture value fits u8"),
            0x81,
            0,
            0,
        ];
        support.extend_from_slice(&le_f64(0.0));
        support.extend_from_slice(&le_f64(1.0));
        support.extend_from_slice(&[0; 12]);
        append_e5_record(
            &mut bytes,
            0xc0,
            70 + u32::try_from(index).expect("fixture value fits u32"),
            &support,
        );
    }

    let bound_payload = |parameter: f64| {
        let mut payload = vec![0x84, 0xbc, 0xbd, 0xbe, 0xbf, 0x84];
        for _ in 0..4 {
            payload.extend_from_slice(&le_f64(parameter));
            payload.extend_from_slice(&1_u32.to_le_bytes());
        }
        payload
    };
    append_e5_record(&mut bytes, 0x0e, 0, &bound_payload(0.0));
    append_e5_record(&mut bytes, 0x0e, 1, &bound_payload(1.0));

    for (index, (start, end)) in [(10u8, 20u8), (20, 30), (30, 40), (40, 10)]
        .into_iter()
        .enumerate()
    {
        append_e5_record(
            &mut bytes,
            0xff,
            80 + u32::try_from(index).expect("fixture value fits u32"),
            &[
                0x85,
                0xc6 + u8::try_from(index).expect("fixture value fits u8"),
                0x80 + start,
                0x80 + end,
                0x80,
                0x81,
                0x21,
            ],
        );
    }

    let mut loop_payload = vec![0x89];
    for index in 0..4 {
        loop_payload.extend_from_slice(&[0xbc + index, 0xd0 + index]);
    }
    loop_payload.extend_from_slice(&[0xb2, 0x84]);
    for sign in [1_i16, 1, -1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 0] {
        loop_payload.extend_from_slice(&sign.to_le_bytes());
    }
    append_e5_record(&mut bytes, 0x09, 90, &loop_payload);
    append_e5_record(&mut bytes, 0x00, 91, &[0x82, 0xb2, 0xda, 1, 0]);
    append_e5_record(
        &mut bytes,
        0x08,
        92,
        &[0x81, 0xdb, 0x81, 1, 0, 255, 255, 255, 255],
    );
    append_e5_record(&mut bytes, 0x01, 93, &[0x81, 0xdc]);

    for xyz in [
        [12.0f32, 0.0, 0.0],
        [
            0.0,
            10.0 + std::f32::consts::SQRT_2,
            std::f32::consts::SQRT_2,
        ],
        [0.0, 10.0, 2.0],
        [10.0, 0.0, 2.0],
    ] {
        bytes.extend_from_slice(&[0x05, 0x08, 0x01]);
        for value in xyz {
            bytes.extend_from_slice(&le_f32(value));
        }
    }
    bytes
}

fn e5_unmasked_plane_payload(origin: [f64; 3]) -> Vec<u8> {
    let mut payload = vec![0u8; 121];
    payload[0] = 0x80;
    for (index, value) in origin.into_iter().enumerate() {
        payload[1 + 8 * index..9 + 8 * index].copy_from_slice(&le_f64(value));
    }
    for (index, value) in [1.0f64, 0.0, 0.0, 0.0, 1.0, 0.0].into_iter().enumerate() {
        payload[25 + 8 * index..33 + 8 * index].copy_from_slice(&le_f64(value));
    }
    payload[73..81].copy_from_slice(&le_f64(1.0));
    payload[81..89].copy_from_slice(&le_f64(1.0));
    for (index, value) in [-1.0f64, 2.0, -1.0, 2.0].into_iter().enumerate() {
        payload[89 + 8 * index..97 + 8 * index].copy_from_slice(&le_f64(value));
    }
    payload
}

#[derive(Clone, Copy)]
struct PlaneQuadIds {
    plane: u8,
    vertices: [u8; 4],
    pcurves: [u8; 4],
    supports: [u8; 4],
    edges: [u8; 4],
    loop_id: u8,
    face: u8,
    root: u8,
    body: u8,
    bound0: u8,
    bound1: u8,
}

fn append_plane_quad_body(bytes: &mut Vec<u8>, ids: PlaneQuadIds, origin_z: f32) {
    let PlaneQuadIds {
        plane,
        vertices,
        pcurves,
        supports,
        edges,
        loop_id,
        face,
        root,
        body,
        bound0,
        bound1,
    } = ids;
    append_e5_record(
        bytes,
        0xc8,
        u32::from(plane),
        &e5_unmasked_plane_payload([0.0, 0.0, f64::from(origin_z)]),
    );
    for id in vertices {
        append_e5_record(bytes, 0xfe, u32::from(id), &[]);
    }
    let corners = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
    for index in 0..4 {
        let start = corners[index];
        let end = corners[(index + 1) % 4];
        let mut payload = vec![0x81, 0x80 + plane];
        for value in [
            start[0],
            start[1],
            end[0] - start[0],
            end[1] - start[1],
            0.0,
            1.0,
        ] {
            payload.extend_from_slice(&le_f64(value));
        }
        append_e5_record(bytes, 0x96, u32::from(pcurves[index]), &payload);

        let mut support = vec![0x81, 0x80 + pcurves[index], 0x81, 0, 0];
        support.extend_from_slice(&le_f64(0.0));
        support.extend_from_slice(&le_f64(1.0));
        support.extend_from_slice(&[0; 12]);
        append_e5_record(bytes, 0xc0, u32::from(supports[index]), &support);
    }
    let bound_payload = |parameter: f64| {
        let mut payload = vec![0x84];
        for pcurve in pcurves {
            payload.push(0x80 + pcurve);
        }
        payload.push(0x84);
        for _ in 0..4 {
            payload.extend_from_slice(&le_f64(parameter));
            payload.extend_from_slice(&1_u32.to_le_bytes());
        }
        payload
    };
    append_e5_record(bytes, 0x0e, u32::from(bound0), &bound_payload(0.0));
    append_e5_record(bytes, 0x0e, u32::from(bound1), &bound_payload(1.0));
    for index in 0..4 {
        append_e5_record(
            bytes,
            0xff,
            u32::from(edges[index]),
            &[
                0x85,
                0x80 + supports[index],
                0x80 + vertices[index],
                0x80 + vertices[(index + 1) % 4],
                0x80 + bound0,
                0x80 + bound1,
                0x21,
            ],
        );
    }
    let mut loop_payload = vec![0x89];
    for index in 0..4 {
        loop_payload.extend_from_slice(&[0x80 + pcurves[index], 0x80 + edges[index]]);
    }
    loop_payload.extend_from_slice(&[0x80 + plane, 0x84]);
    for sign in [1_i16, 1, -1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 0] {
        loop_payload.extend_from_slice(&sign.to_le_bytes());
    }
    append_e5_record(bytes, 0x09, u32::from(loop_id), &loop_payload);
    append_e5_record(
        bytes,
        0x00,
        u32::from(face),
        &[0x82, 0x80 + plane, 0x80 + loop_id, 1, 0],
    );
    append_e5_record(
        bytes,
        0x08,
        u32::from(root),
        &[0x81, 0x80 + face, 0x81, 1, 0, 255, 255, 255, 255],
    );
    append_e5_record(bytes, 0x01, u32::from(body), &[0x81, 0x80 + root]);
}

/// Two class-`0x01` bodies of one unit-square face at `z = 0` and `z = 10`.
pub(crate) fn e5_two_plane_bodies_stream() -> Vec<u8> {
    let mut bytes = Vec::new();
    append_plane_quad_body(
        &mut bytes,
        PlaneQuadIds {
            plane: 50,
            vertices: [10, 20, 30, 40],
            pcurves: [60, 61, 62, 63],
            supports: [70, 71, 72, 73],
            edges: [80, 81, 82, 83],
            loop_id: 90,
            face: 91,
            root: 92,
            body: 93,
            bound0: 0,
            bound1: 1,
        },
        0.0,
    );
    append_plane_quad_body(
        &mut bytes,
        PlaneQuadIds {
            plane: 51,
            vertices: [11, 21, 31, 41],
            pcurves: [64, 65, 66, 67],
            supports: [74, 75, 76, 77],
            edges: [84, 85, 86, 87],
            loop_id: 94,
            face: 95,
            root: 96,
            body: 97,
            bound0: 2,
            bound1: 3,
        },
        10.0,
    );
    bytes
}

/// The counted vertex table of a unit square at each height.
pub(crate) fn unit_square_vertex_table(heights: &[f32]) -> Vec<u8> {
    let count = u8::try_from(4 * heights.len()).expect("fixture table fits one count byte");
    let mut bytes = vec![0x01, 0x06, count];
    for &z in heights {
        for [x, y] in [[0.0f32, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]] {
            bytes.extend_from_slice(&[0x05, 0x08, 0x01]);
            for value in [x, y, z] {
                bytes.extend_from_slice(&le_f32(value));
            }
        }
    }
    bytes
}

/// A complete identity affine map for topology fixtures.
pub(crate) fn affine_support(
    curves: [u32; 2],
    range: [cadmpeg_ir::scalar::FiniteReal; 2],
) -> crate::families::e5::support::E5CurveSupport {
    use crate::families::e5::support::{
        E5CurveSupport, E5CurveSupportKind, E5EquivalentParameters, E5ParameterProgram,
    };
    use cadmpeg_ir::scalar::{FiniteReal, NonNegativeLength, NonZeroReal};
    E5CurveSupport {
        kind: E5CurveSupportKind::Intersection {
            curves,
            correspondence: E5EquivalentParameters {
                map_accuracy: NonNegativeLength::new(0.0).unwrap(),
                co_domain: range,
                program: E5ParameterProgram::Affine {
                    scale: NonZeroReal::new(1.0).unwrap(),
                    offset: FiniteReal::new(0.0).unwrap(),
                },
                active_reference_limits: range,
                fit_tolerance: NonNegativeLength::new(0.0).unwrap(),
            },
        },
        range,
    }
}

/// An unnamed root of the three planes of an axis system. The last plane takes
/// `last_origin` as the third coordinate of its origin; the others have 3.
pub(crate) fn e5_axis_system_stream(last_origin: f64) -> Vec<u8> {
    let mut bytes = Vec::new();
    for (index, axes) in [
        [1.0_f64, 0.0, 0.0, 0.0, 1.0, 0.0],
        [0.0, 1.0, 0.0, 0.0, 0.0, 1.0],
        [0.0, 0.0, 1.0, 1.0, 0.0, 0.0],
    ]
    .into_iter()
    .enumerate()
    {
        let index = u8::try_from(index).expect("three planes");
        let mut plane = vec![0x80];
        for value in [1.0, 2.0, if index == 2 { last_origin } else { 3.0 }]
            .into_iter()
            .chain(axes)
            .chain([1.0, 1.0, -1.0e6, 1.0e6, -1.0e6, 1.0e6])
        {
            plane.extend_from_slice(&value.to_le_bytes());
        }
        append_e5_record(&mut bytes, 0xc8, u32::from(1 + index), &plane);
        append_e5_record(
            &mut bytes,
            0x00,
            u32::from(61 + index),
            &[0x82, 0x81 + index, 0x84 + index, 0x01, 0x00],
        );
    }
    let mut root = vec![0x83, 0xbd, 0xbe, 0xbf, 0x83];
    for sign in [3_i16, 1, 1, 1, -1] {
        root.extend_from_slice(&sign.to_le_bytes());
    }
    append_e5_record(&mut bytes, 0x08, 71, &root);
    bytes
}
