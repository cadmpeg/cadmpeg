// SPDX-License-Identifier: Apache-2.0
//! Synthetic Parasolid stream and B-rep body byte builders for crate tests.
#![allow(clippy::unwrap_used)]

use cadmpeg_parasolid::test_support::parasolid::{
    attribute_definition, attribute_name, entity53_color, face_color_definition_records,
    int_attribute, int_value, FACE_COLOR_DEFINITION_ID,
};
use cadmpeg_parasolid::test_support::transmit::transmit_prefix;
use cadmpeg_parasolid::test_support::xt_nodes::XtNodes;

pub(crate) mod construction_curve;
pub(crate) mod mesh;
pub(crate) mod sequence;
pub(crate) mod wide;

pub(crate) const PARTITION_DESCRIPTION: &str =
    ": TRANSMIT FILE (partition) created by modeller version 3501251";

pub(crate) const PLAIN_DESCRIPTION: &str = ": TRANSMIT FILE created by modeller version 3501251";

pub(crate) const DELTAS_DESCRIPTION: &str =
    ": TRANSMIT FILE (deltas) created by modeller version 3501251";

pub(crate) const BODY_SCHEMA: &str = "SCH_3501251_35102_13006";

pub(crate) fn parasolid_payload(description: &str, schema: &str) -> Vec<u8> {
    parasolid_with_body(description, schema, &[0u8; 8])
}

/// A transmit stream: `PS`, the big-endian `u32` description length and
/// description, the `u32` schema length and schema token, then `body`.
pub(crate) fn parasolid_with_body(description: &str, schema: &str, body: &[u8]) -> Vec<u8> {
    let mut b = transmit_prefix(description.as_bytes(), schema.as_bytes());
    b.extend_from_slice(body);
    b
}

/// A legacy nested wrapper without the chained prefix: the wrapper magic,
/// `decoys` zlib headers that fail to inflate, zero padding, then the zlib
/// member carrying `stream`. `stream` must compress, or the member stores its
/// `PS\0\0` header verbatim and the direct-header scan finds it first.
pub(crate) fn legacy_probe_payload(stream: &[u8], decoys: usize) -> Vec<u8> {
    use std::io::Write as _;

    let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    encoder.write_all(stream).unwrap();
    let member = encoder.finish().unwrap();
    assert!(
        !member.windows(4).any(|window| window == b"PS\0\0"),
        "the zlib member must not expose a raw stream header"
    );
    let mut payload = b"abcdefgh".to_vec();
    payload.extend_from_slice(&crate::layout::zlb_wrapper_header::MAGIC_VALUE);
    for _ in 0..decoys {
        payload.extend_from_slice(&[0x78, 0x9c, 0xff, 0xff]);
    }
    payload.resize(payload.len() + 4096, 0);
    payload.extend_from_slice(&member);
    payload
}

/// Wrapper magic plus forty overlapping stored-block zlib headers. Each
/// candidate reads through the rest of the motif, so the consumed-byte budget
/// runs out (`40 * 41 / 2 * 7 = 5740`, above 16 times this payload's length).
pub(crate) fn legacy_quadratic_probe_payload() -> Vec<u8> {
    let mut payload = b"abcdefgh".to_vec();
    payload.extend_from_slice(&crate::layout::zlb_wrapper_header::MAGIC_VALUE);
    for _ in 0..40 {
        payload.extend_from_slice(&[0x78, 0x01, 0x00, 0x02, 0x00, 0xfd, 0xff]);
    }
    payload
}

pub(crate) fn blend_on_swept_wall_body(wall_face: bool, vertex_miss: f64) -> Vec<u8> {
    swept_wall_blend(wall_face, vertex_miss, 0.1, false, None)
}

pub(crate) fn blend_on_swept_wall_body_along(signed_radius: f64, charted: bool) -> Vec<u8> {
    swept_wall_blend(true, 0.0, signed_radius, charted, None)
}

pub(crate) fn blend_bound_edge_body(boundary: u16) -> Vec<u8> {
    blend_bound_edge_body_with_sense(boundary, b'+')
}

pub(crate) fn blend_bound_edge_body_with_sense(boundary: u16, sense: u8) -> Vec<u8> {
    swept_wall_blend(true, 0.0, 0.1, false, Some((boundary, sense)))
}

fn swept_wall_blend(
    wall_face: bool,
    vertex_miss: f64,
    signed_radius: f64,
    charted: bool,
    boundary: Option<(u16, u8)>,
) -> Vec<u8> {
    let (floor, wall, wall_profile, spine, blend) = (181, 190, 191, 183, 180);
    let mut nodes = XtNodes::new();
    owned_triangle_on_curves(
        &mut nodes,
        0,
        [[0.1, 0.0, 0.0], [0.0, 0.0, 0.1], [0.1, 1.0, -vertex_miss]],
        blend,
        [70, 71, if boundary.is_some() { 195 } else { 72 }],
    );
    if wall_face {
        owned_triangle_on(
            &mut nodes,
            300,
            [[0.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            wall,
        );
    }
    nodes
        .blend_surface(blend, [floor, wall], spine, signed_radius)
        .plane(floor, [0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0])
        .swept_surface(wall, wall_profile, [0.0, 1.0, 0.0])
        .nurbs_curve(
            wall_profile,
            200,
            1,
            &[[0.0; 3], [0.0, 0.0, 1.0]],
            &[0.0, 1.0],
            &[2, 2],
        );
    if charted {
        nodes
            .intersection(spine, [184, 185], 186, (187, 188))
            .plane(184, [0.0, 0.0, 0.1], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0])
            .plane(185, [0.1, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0])
            .chart(
                186,
                (0.0, 1.0),
                1.0e-8,
                &[[0.1, 0.0, 0.1], [0.1, 0.5, 0.1], [0.1, 1.0, 0.1]],
            )
            .limit(187, b'L', [0.1, 0.0, 0.1])
            .limit(188, b'L', [0.1, 1.0, 0.1]);
    } else {
        nodes.line(spine, [0.1, 0.0, 0.1], [0.0, 1.0, 0.0]);
    }
    if let Some((boundary, sense)) = boundary {
        use cadmpeg_parasolid::test_support::sequence::{sequence_of, F};
        let (records, start) = sequence_of(&[(
            59,
            195,
            vec![
                F::I(0),
                F::P(1),
                F::P(1),
                F::P(1),
                F::P(1),
                F::P(1),
                F::C(sense),
                F::S(boundary),
                F::P(blend),
            ],
        )]);
        nodes.raw(&records[start..records.len() - 4]);
    }
    nodes.stream_body()
}

pub(crate) fn blend_triangle_body() -> Vec<u8> {
    let mut nodes = triangle_sheet(&[Triangle::at(10, [0.0; 3]).on_surface(180)]);
    nodes
        .blend_surface(180, [181, 182], 183, 0.002)
        .plane(181, [0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0])
        .line(183, [0.0; 3], [1.0, 0.0, 0.0]);
    nodes.stream_body()
}

pub(crate) fn closed_cylinder_body() -> Vec<u8> {
    two_ring_body(1.0, false, |nodes| {
        nodes.cylinder(100, [0.0; 3], [0.0, 0.0, 1.0], 1.0, [1.0, 0.0, 0.0]);
    })
}

pub(crate) fn two_ring_body(
    top_radius: f64,
    top_forward: bool,
    surface: impl FnOnce(&mut XtNodes),
) -> Vec<u8> {
    let mut nodes = XtNodes::new();
    nodes
        .body(900, 3, 901, 902)
        .region(902, 900, 901, (1, 1), b'S')
        .shell(901, 900, 902, 10)
        .face(10, 901, 20, 100, true, (1, 1), 1)
        .loop_(20, 30, 10, 21)
        .loop_(21, 31, 10, 1)
        .fin(30, 20, 30, 30, 50, 1, 40, true)
        .fin(31, 21, 31, 31, 51, 1, 41, top_forward)
        .edge(40, 30, 70)
        .edge(41, 31, 71)
        .vertex(50, 30, 60)
        .vertex(51, 31, 61)
        .point(60, [-1.0, 0.0, 0.0])
        .point(61, [-top_radius, 0.0, 1.0]);
    surface(&mut nodes);
    let up = [0.0, 0.0, 1.0];
    nodes.circle(70, [0.0; 3], up, [1.0, 0.0, 0.0], 1.0).circle(
        71,
        up,
        up,
        [1.0, 0.0, 0.0],
        top_radius,
    );
    nodes.stream_body()
}

fn three_fin_sheet(curves: [u16; 3]) -> XtNodes {
    let mut nodes = XtNodes::new();
    nodes
        .body(900, 3, 901, 902)
        .region(902, 900, 901, (1, 1), b'S')
        .shell(901, 900, 902, 10)
        .face(10, 901, 20, 100, true, (1, 1), 1)
        .loop_(20, 30, 10, 1);
    for (i, curve) in (0..3).zip(curves) {
        nodes
            .fin(
                30 + i,
                20,
                30 + (i + 1) % 3,
                30 + (i + 2) % 3,
                50 + (i + 1) % 3,
                1,
                40 + i,
                true,
            )
            .edge(40 + i, 30 + i, curve)
            .vertex(50 + i, 30 + (i + 2) % 3, 60 + i);
    }
    nodes
}

pub(crate) fn sphere_patch_body() -> Vec<u8> {
    let mut nodes = three_fin_sheet([72, 70, 71]);
    nodes
        .point(60, [1.0, 0.0, 0.0])
        .point(61, [0.0, 1.0, 0.0])
        .point(62, [0.0, 0.0, 1.0])
        .sphere(100, [0.0; 3], 1.0, [0.0, 0.0, 1.0], [1.0, 0.0, 0.0])
        .circle(70, [0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], 1.0)
        .circle(71, [0.0; 3], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0], 1.0)
        .circle(72, [0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], 1.0);
    nodes.stream_body()
}

pub(crate) fn face_color_definition(nodes: &mut XtNodes) {
    for record in face_color_definition_records() {
        nodes.record(&record);
    }
}

pub(crate) fn record_face_color(
    nodes: &mut XtNodes,
    face: u16,
    first_slot: u16,
    attr: u16,
    rgb: [f64; 3],
) {
    nodes.record(&entity51(
        1,
        face,
        FACE_COLOR_DEFINITION_ID,
        &[first_slot, 0, 0, 0, 0, attr],
    ));
    nodes.record(&entity53_color(attr, rgb));
}

pub(crate) fn entity51(flags: u32, attr: u16, disc: u16, slots: &[u16]) -> Vec<u8> {
    // A SOLIDWORKS slot states the null reference as 1, never 0.
    let slots = slots.iter().map(|slot| (*slot).max(1)).collect::<Vec<_>>();
    cadmpeg_parasolid::test_support::parasolid::entity51(flags, attr, disc, &slots)
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Triangle {
    pub(crate) base: u16,
    pub(crate) origin: [f64; 3],
    pub(crate) surface: Option<u16>,
    pub(crate) curves: Option<[u16; 3]>,
    pub(crate) attributes: Option<u16>,
    pub(crate) body_type: u8,
    pub(crate) linear_resolution: f64,
    pub(crate) next_loop: u16,
}

impl Triangle {
    pub(crate) const fn at(base: u16, origin: [f64; 3]) -> Self {
        Self {
            base,
            origin,
            surface: None,
            curves: None,
            attributes: None,
            body_type: 3,
            linear_resolution: 1.0e-8,
            next_loop: 1,
        }
    }

    pub(crate) const fn with_next_loop(mut self, next_loop: u16) -> Self {
        self.next_loop = next_loop;
        self
    }

    pub(crate) const fn with_resolution(mut self, linear_resolution: f64) -> Self {
        self.linear_resolution = linear_resolution;
        self
    }

    pub(crate) const fn with_attributes(mut self, attributes: u16) -> Self {
        self.attributes = Some(attributes);
        self
    }

    pub(crate) const fn of_body_type(mut self, body_type: u8) -> Self {
        self.body_type = body_type;
        self
    }

    pub(crate) const fn on_surface(mut self, surface: u16) -> Self {
        self.surface = Some(surface);
        self
    }

    pub(crate) const fn with_curves(mut self, curves: [u16; 3]) -> Self {
        self.curves = Some(curves);
        self
    }
}

pub(crate) fn triangle_sheet(
    triangles: &[Triangle],
) -> cadmpeg_parasolid::test_support::xt_nodes::XtNodes {
    let mut nodes = cadmpeg_parasolid::test_support::xt_nodes::XtNodes::new();
    for (index, triangle) in (0_u16..).zip(triangles) {
        let body = 900 + 3 * index;
        nodes
            .body_with_resolution(
                body,
                triangle.body_type,
                body + 1,
                body + 2,
                triangle.linear_resolution,
            )
            .region(body + 2, body, body + 1, (1, 1), b'S')
            .shell(body + 1, body, body + 2, triangle.base);
        triangle_face(&mut nodes, triangle, body + 1);
    }
    nodes
}

pub(crate) fn triangle_face(
    nodes: &mut cadmpeg_parasolid::test_support::xt_nodes::XtNodes,
    triangle: &Triangle,
    shell: u16,
) {
    let base = triangle.base;
    let [x, y, z] = triangle.origin;
    let surface = triangle.surface.unwrap_or(base + 90);
    let curves = triangle.curves.unwrap_or([base + 60, base + 61, base + 62]);
    nodes
        .face(
            base,
            shell,
            base + 10,
            surface,
            true,
            (1, 1),
            triangle.attributes.unwrap_or(1),
        )
        .loop_(base + 10, base + 20, base, triangle.next_loop);
    for i in 0..3 {
        nodes.fin(
            base + 20 + i,
            base + 10,
            base + 20 + (i + 1) % 3,
            base + 20 + (i + 2) % 3,
            base + 40 + i,
            1,
            base + 30 + i,
            true,
        );
    }
    for i in 0..3 {
        nodes.edge(base + 30 + i, base + 20 + i, curves[usize::from(i)]);
    }
    for i in 0..3 {
        nodes.vertex(base + 40 + i, base + 20 + i, base + 50 + i);
    }
    nodes
        .point(base + 50, [x, y, z])
        .point(base + 51, [x + 1.0, y, z])
        .point(base + 52, [x, y + 1.0, z]);
    if triangle.curves.is_none() {
        for edge in 0..3 {
            triangle_line(nodes, base, triangle.origin, edge);
        }
    }
    if triangle.surface.is_none() {
        nodes.plane(base + 90, [x, y, z], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    }
}

pub(crate) fn triangle_line(
    nodes: &mut cadmpeg_parasolid::test_support::xt_nodes::XtNodes,
    base: u16,
    origin: [f64; 3],
    edge: u16,
) {
    let [x, y, z] = origin;
    let (point, direction) = match edge {
        0 => ([x, y + 1.0, z], [0.0, -1.0, 0.0]),
        1 => ([x, y, z], [1.0, 0.0, 0.0]),
        _ => (
            [x + 1.0, y, z],
            [
                -std::f64::consts::FRAC_1_SQRT_2,
                std::f64::consts::FRAC_1_SQRT_2,
                0.0,
            ],
        ),
    };
    nodes.line(base + 60 + edge, point, direction);
}

pub(crate) fn triangle_body() -> Vec<u8> {
    triangle_nodes().stream_body()
}

pub(crate) fn tilted_triangle_body() -> Vec<u8> {
    let mut nodes = triangle_sheet(&[Triangle::at(10, [0.0, 0.0, 0.0]).on_surface(200)]);
    nodes.plane(200, [0.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]);
    nodes.stream_body()
}

pub(crate) fn triangle_body_with_resolution(linear_resolution: f64) -> Vec<u8> {
    triangle_sheet(&[Triangle::at(10, [0.0, 0.0, 0.0]).with_resolution(linear_resolution)])
        .stream_body()
}

pub(crate) fn triangle_nodes() -> cadmpeg_parasolid::test_support::xt_nodes::XtNodes {
    triangle_sheet(&[Triangle::at(10, [0.0, 0.0, 0.0])])
}

pub(crate) fn int_list_attribute(
    nodes: &mut XtNodes,
    family: &str,
    fields: &[u8],
    base: u16,
    owner: u16,
    values: &[u32],
) {
    let mut list = vec![0x00, 0x52];
    list.extend(u32::try_from(values.len()).unwrap().to_be_bytes());
    list.extend((base + 2).to_be_bytes());
    for value in values {
        list.extend(value.to_be_bytes());
    }
    let mut attribute = vec![0x00, 0x51];
    attribute.extend(u32::try_from(fields.len()).unwrap().to_be_bytes());
    attribute.extend((base + 3).to_be_bytes());
    attribute.extend(u32::from(base + 3).to_be_bytes());
    attribute.extend((base + 1).to_be_bytes());
    attribute.extend(owner.to_be_bytes());
    for _ in 0..4 {
        attribute.extend(1_u16.to_be_bytes());
    }
    let list_field = fields.iter().position(|code| *code == 1);
    for at in 0..fields.len() {
        let reference = if Some(at) == list_field { base + 2 } else { 1 };
        attribute.extend(reference.to_be_bytes());
    }
    nodes
        .record(&attribute_name(base, family))
        .record(&attribute_definition(base + 1, base, fields))
        .record(&list)
        .record(&attribute);
}

pub(crate) fn face_key_attribute(nodes: &mut XtNodes, face: u16, key: u32) {
    nodes
        .record(&attribute_name(701, "SWEntUnchanged"))
        .record(&attribute_definition(702, 701, &[1]))
        .record(&int_value(703, key))
        .record(&int_attribute(704, 702, face, 703));
}

pub(crate) fn offset_triangle_body(support: u16) -> Vec<u8> {
    let mut nodes = triangle_sheet(&[Triangle::at(10, [0.0; 3]).on_surface(180)]);
    nodes.offset_surface(180, support, 0.002).plane(
        100,
        [0.0; 3],
        [0.0, 0.0, 1.0],
        [1.0, 0.0, 0.0],
    );
    if support == 181 {
        nodes.offset_surface(181, 100, 0.003);
    }
    nodes.stream_body()
}

pub(crate) fn nurbs_triangle_body() -> Vec<u8> {
    let origin = [0.0, 0.0, 0.0];
    let mut nodes = triangle_sheet(&[Triangle::at(10, origin)
        .on_surface(180)
        .with_curves([170, 71, 72])]);
    triangle_line(&mut nodes, 10, origin, 1);
    triangle_line(&mut nodes, 10, origin, 2);
    nodes
        .nurbs_curve(
            170,
            171,
            2,
            &[[0.0, 0.0, 0.0], [0.5, 1.0, 0.0], [1.0, 0.0, 0.0]],
            &[0.0, 1.0],
            &[3, 3],
        )
        .nurbs_surface(
            180,
            181,
            ([1, 1], [2, 2]),
            &[
                [0.0, 0.0, 0.0],
                [0.0, 1.0, 0.0],
                [1.0, 0.0, 0.0],
                [1.0, 1.0, 0.5],
            ],
            [&[0.0, 1.0], &[0.0, 1.0]],
            [&[2, 2], &[2, 2]],
        );
    nodes.stream_body()
}

pub(crate) const fn owned_triangle(base: u16, owner: u16, x: f64) -> Triangle {
    owned_triangle_with_kind(base, owner, x, 1)
}

pub(crate) const fn owned_triangle_with_resolution(
    base: u16,
    owner: u16,
    x: f64,
    linear_resolution: f64,
) -> Triangle {
    owned_triangle(base, owner, x).with_resolution(linear_resolution)
}

pub(crate) const fn owned_triangle_with_kind(
    base: u16,
    owner: u16,
    x: f64,
    body_type: u8,
) -> Triangle {
    Triangle::at(base + 10, [x, 0.0, 0.0])
        .with_attributes(owner)
        .of_body_type(body_type)
}

pub(crate) fn owned_triangle_on(
    nodes: &mut XtNodes,
    base: u16,
    points: [[f64; 3]; 3],
    surface: u16,
) {
    owned_triangle_on_curves(
        nodes,
        base,
        points,
        surface,
        [base + 70, base + 71, base + 72],
    );
}

fn owned_triangle_on_curves(
    nodes: &mut XtNodes,
    base: u16,
    points: [[f64; 3]; 3],
    surface: u16,
    curves: [u16; 3],
) {
    let body = 900 + base;
    nodes
        .body(body, 1, body + 1, body + 2)
        .region(body + 2, body, body + 1, (1, 1), b'S')
        .shell(body + 1, body, body + 2, base + 10)
        .face(base + 10, body + 1, base + 20, surface, true, (1, 1), 1)
        .loop_(base + 20, base + 30, base + 10, 1);
    for i in 0..3 {
        nodes
            .fin(
                base + 30 + i,
                base + 20,
                base + 30 + (i + 1) % 3,
                base + 30 + (i + 2) % 3,
                base + 50 + (i + 1) % 3,
                1,
                base + 40 + i,
                true,
            )
            .edge(base + 40 + i, base + 30 + i, curves[usize::from(i)])
            .vertex(base + 50 + i, base + 30 + (i + 2) % 3, base + 60 + i)
            .point(base + 60 + i, points[usize::from(i)]);
        let [from, to] = [points[usize::from(i)], points[usize::from((i + 1) % 3)]];
        let chord = [to[0] - from[0], to[1] - from[1], to[2] - from[2]];
        let length = chord.iter().map(|value| value * value).sum::<f64>().sqrt();
        if curves[usize::from(i)] == base + 70 + i {
            nodes.line(base + 70 + i, from, chord.map(|value| value / length));
        }
    }
}
pub(crate) fn untyped_triangle(x: f64) -> Vec<u8> {
    let origin = [x, 0.0, 0.0];
    let mut nodes = triangle_sheet(&[Triangle::at(10, origin)
        .on_surface(999)
        .with_curves([999, 71, 72])]);
    triangle_line(&mut nodes, 10, origin, 1);
    triangle_line(&mut nodes, 10, origin, 2);
    nodes.stream_body()
}

pub(crate) fn closed_edge_sheet(curve: u16, point: [f64; 3]) -> XtNodes {
    let mut nodes = XtNodes::new();
    nodes
        .body(900, 3, 901, 902)
        .region(902, 900, 901, (1, 1), b'S')
        .shell(901, 900, 902, 10)
        .face(10, 901, 20, 100, true, (1, 1), 1)
        .loop_(20, 30, 10, 1)
        .fin(30, 20, 30, 30, 50, 1, 40, true)
        .edge(40, 30, curve)
        .vertex(50, 30, 60)
        .point(60, point);
    nodes
}

pub(super) fn circular_sketch_body() -> Vec<u8> {
    let mut nodes = closed_edge_sheet(70, [1.0, 0.0, 0.0]);
    nodes
        .plane(100, [0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0])
        .circle(70, [0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], 1.0);
    nodes.stream_body()
}

pub(super) fn elliptical_sketch_body() -> Vec<u8> {
    let mut nodes = closed_edge_sheet(70, [0.0, 2.0, 0.0]);
    nodes
        .plane(100, [0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0])
        .ellipse(70, [0.0; 3], [0.0, 0.0, 1.0], [0.0, 1.0, 0.0], 2.0, 1.0);
    nodes.stream_body()
}

pub(super) fn arc_sketch_body() -> Vec<u8> {
    let mut nodes = three_fin_sheet([70, 71, 72]);
    nodes
        .point(60, [1.0, 0.0, 0.0])
        .point(61, [0.0, 1.0, 0.0])
        .point(62, [0.0, 0.0, 0.0])
        .circle(70, [0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], 1.0)
        .line(71, [0.0, 1.0, 0.0], [0.0, -1.0, 0.0])
        .line(72, [0.0, 0.0, 0.0], [1.0, 0.0, 0.0])
        .plane(100, [0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    nodes.stream_body()
}

pub(crate) fn nurbs_sketch_body(rational: bool) -> Vec<u8> {
    let origin = [0.0, 0.0, 0.0];
    let mut nodes = triangle_sheet(&[Triangle::at(10, origin).with_curves([200, 71, 72])]);
    triangle_line(&mut nodes, 10, origin, 1);
    triangle_line(&mut nodes, 10, origin, 2);
    if rational {
        nodes.rational_nurbs_curve(
            200,
            210,
            2,
            &[
                [0.0, 1.0, 0.0, 1.0],
                [0.25, 0.25, 0.0, 0.5],
                [0.0, 0.0, 0.0, 1.0],
            ],
            &[0.0, 1.0],
            &[3, 3],
        );
    } else {
        nodes.nurbs_curve(
            200,
            210,
            2,
            &[[0.0, 1.0, 0.0], [0.5, 0.5, 0.0], [0.0, 0.0, 0.0]],
            &[0.0, 1.0],
            &[3, 3],
        );
    }
    nodes.stream_body()
}
