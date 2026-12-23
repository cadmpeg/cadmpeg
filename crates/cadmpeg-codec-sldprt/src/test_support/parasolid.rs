// SPDX-License-Identifier: Apache-2.0
//! Synthetic Parasolid stream and B-rep body byte builders for crate tests.
#![allow(clippy::unwrap_used)]

use cadmpeg_parasolid::test_support::xt_nodes::XtNodes;

pub(crate) mod construction_curve;
pub(crate) mod mesh;
pub(crate) mod sequence;
pub(crate) mod wide;

/// The transmit description of a current-body partition stream.
pub(crate) const PARTITION_DESCRIPTION: &str =
    ": TRANSMIT FILE (partition) created by modeller version 3501251";

/// The transmit description of a plain stream, such as a feature-input sketch.
pub(crate) const PLAIN_DESCRIPTION: &str = ": TRANSMIT FILE created by modeller version 3501251";

/// The transmit description of a deltas stream.
pub(crate) const DELTAS_DESCRIPTION: &str =
    ": TRANSMIT FILE (deltas) created by modeller version 3501251";

/// The embedded base-13006 schema token of a body stream.
pub(crate) const BODY_SCHEMA: &str = "SCH_3501251_35102_13006";

/// A minimal transmit stream: the [`parasolid_with_body`] header and eight
/// zero bytes.
pub(crate) fn parasolid_payload(description: &str, schema: &str) -> Vec<u8> {
    parasolid_with_body(description, schema, &[0u8; 8])
}

/// A transmit stream: `PS`, the big-endian `u32` description length and
/// description, the `u32` schema length and schema token, then `body`.
pub(crate) fn parasolid_with_body(description: &str, schema: &str, body: &[u8]) -> Vec<u8> {
    let mut b = b"PS".to_vec();
    b.extend_from_slice(&u32::try_from(description.len()).unwrap().to_be_bytes());
    b.extend_from_slice(description.as_bytes());
    b.extend_from_slice(&u32::try_from(schema.len()).unwrap().to_be_bytes());
    b.extend_from_slice(schema.as_bytes());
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

const MAGIC: [u8; 8] = [0xc2, 0xbc, 0x92, 0x8f, 0x99, 0x6e, 0x00, 0x00];

pub(crate) fn be16(b: &mut Vec<u8>, v: u16) {
    b.extend_from_slice(&v.to_be_bytes());
}

pub(crate) fn be32(b: &mut Vec<u8>, v: u32) {
    b.extend_from_slice(&v.to_be_bytes());
}

pub(crate) fn bef64(b: &mut Vec<u8>, v: f64) {
    b.extend_from_slice(&v.to_be_bytes());
}

/// A compact analytic plane carrier (tag `00 32`, 9 f64): origin, normal, refdir.
pub(crate) fn plane_carrier(
    attr: u16,
    origin: [f64; 3],
    normal: [f64; 3],
    refdir: [f64; 3],
) -> Vec<u8> {
    let mut b = vec![0x00, 0x32];
    be16(&mut b, attr);
    be32(&mut b, 0); // ordinal
    for _ in 0..5 {
        be16(&mut b, 0); // refs[5]
    }
    b.push(0x2b); // marker
    for v in origin.into_iter().chain(normal).chain(refdir) {
        bef64(&mut b, v);
    }
    b
}

/// A face on a rolling-ball blend of radius 0.1 m between the floor `z = 0` and
/// a wall `x = 0` that a line swept along `y` states, with the wall's own face
/// when `wall_face` is set. `vertex_miss` lifts one face vertex off the blend,
/// in metres.
pub(crate) fn blend_on_swept_wall_body(wall_face: bool, vertex_miss: f64) -> Vec<u8> {
    swept_wall_blend(wall_face, vertex_miss, 0.1, false, None)
}

/// The [`blend_on_swept_wall_body`] with its wall face, its blend radius
/// stated as `signed_radius` metres, and its spine on the line or, when
/// `charted` is set, on an intersection chart of the planes `z = 0.1` and
/// `x = 0.1`.
pub(crate) fn blend_on_swept_wall_body_along(signed_radius: f64, charted: bool) -> Vec<u8> {
    swept_wall_blend(true, 0.0, signed_radius, charted, None)
}

/// A solved blend fixture whose third EDGE names a `BLEND_BOUND`.
pub(crate) fn blend_bound_edge_body(boundary: u16) -> Vec<u8> {
    blend_bound_edge_body_with_sense(boundary, b'+')
}

/// The [`blend_bound_edge_body`] with the `BLEND_BOUND` common-header
/// `sense` byte.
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

/// The [`triangle_body`] on the rolling-ball blend 180 of radius 0.002 m
/// between the plane 181 and the untyped support 182, along the line 183.
pub(crate) fn blend_triangle_body() -> Vec<u8> {
    let mut nodes = triangle_sheet(&[Triangle::at(10, [0.0; 3]).on_surface(180)]);
    nodes
        .blend_surface(180, [181, 182], 183, 0.002)
        .plane(181, [0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0])
        .line(183, [0.0; 3], [1.0, 0.0, 0.0]);
    nodes.stream_body()
}

/// A unit cylinder 100 about `+z` whose face 10 has two closed loops: LOOP
/// 20 is EDGE 40 on the circle 70 at `z = 0`, and LOOP 21 is EDGE 41 on the
/// circle 71 at `z = 1`, against its sense. Each edge closes at its vertex
/// on `x = -1`.
pub(crate) fn closed_cylinder_body() -> Vec<u8> {
    let mut nodes = XtNodes::new();
    nodes
        .body(900, 3, 901, 902)
        .region(902, 900, 901, (1, 1), b'S')
        .shell(901, 900, 902, 10)
        .face(10, 901, 20, 100, true, (1, 1), 1)
        .loop_(20, 30, 10, 21)
        .loop_(21, 31, 10, 1)
        .fin(30, 20, 30, 30, 50, 1, 40, true)
        .fin(31, 21, 31, 31, 51, 1, 41, false)
        .edge(40, 30, 70)
        .edge(41, 31, 71)
        .vertex(50, 30, 60)
        .vertex(51, 31, 61)
        .point(60, [-1.0, 0.0, 0.0])
        .point(61, [-1.0, 0.0, 1.0])
        .cylinder(100, [0.0; 3], [0.0, 0.0, 1.0], 1.0, [1.0, 0.0, 0.0])
        .circle(70, [0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], 1.0)
        .circle(71, [0.0, 0.0, 1.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], 1.0);
    nodes.stream_body()
}

/// The octant of the unit sphere 100 bounded by three great-circle edges:
/// EDGE 40 on the circle 72 about `+z` from `(1,0,0)` to `(0,1,0)`, EDGE 41
/// on the circle 70 about `+x` to `(0,0,1)`, and EDGE 42 on the circle 71
/// about `+y` back to `(1,0,0)`. FIN `30 + i` ends at VERTEX
/// `50 + (i + 1) % 3`; VERTEXes 50, 51, and 52 are at POINTs 60, 61, and 62.
pub(crate) fn sphere_patch_body() -> Vec<u8> {
    let mut nodes = XtNodes::new();
    nodes
        .body(900, 3, 901, 902)
        .region(902, 900, 901, (1, 1), b'S')
        .shell(901, 900, 902, 10)
        .face(10, 901, 20, 100, true, (1, 1), 1)
        .loop_(20, 30, 10, 1);
    for i in 0..3 {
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
            .edge(40 + i, 30 + i, [72, 70, 71][usize::from(i)])
            .vertex(50 + i, 30 + (i + 2) % 3, 60 + i);
    }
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

/// Bridge `00 0e`: `refs[2]` = loop head, `refs[4]` = surface carrier.
pub(crate) fn bridge(attr: u16, loop_attr: u16, surface_attr: u16) -> Vec<u8> {
    let mut b = vec![0x00, 0x0e];
    be16(&mut b, attr); // p+0
    be32(&mut b, 0); // p+2 seq
    be16(&mut b, 0); // p+6 ref0
    b.extend_from_slice(&MAGIC); // p+8..16
    let refs = [0u16, 0, loop_attr, 0, surface_attr];
    for r in refs {
        be16(&mut b, r); // p+16..26
    }
    b.push(0x2b); // p+26 marker
    b.extend_from_slice(&[0u8; 10]); // p+27..37 tail
    b
}

pub(crate) const FACE_COLOR_DEFINITION_ID: u16 = 16;

/// Add the `SDL/TYSA_COLOUR` KEY 15 and its `ATTRIB_DEF`
/// [`FACE_COLOR_DEFINITION_ID`] to `nodes`.
pub(crate) fn face_color_definition(nodes: &mut XtNodes) {
    let family = b"SDL/TYSA_COLOUR";
    let mut key = vec![0x00, 0x4f];
    be32(
        &mut key,
        u32::try_from(family.len()).expect("length fits u32"),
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
    nodes.record(&key).record(&definition);
}

/// Records on `nodes` a color attribute of face `face` whose slots are `first_slot`, four zeros and
/// `attr`, then the color record `attr` of `rgb`.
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
    let slot_count = match u8::try_from(flags).expect("flags fit u8") {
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
        be16(&mut b, (*slot).max(1));
    }
    for _ in slots.len()..slot_count {
        be16(&mut b, 1);
    }
    b
}

pub(crate) fn entity53_color(attr: u16, rgb: [f64; 3]) -> Vec<u8> {
    let mut b = vec![0x00, 0x53];
    be32(&mut b, 3);
    be16(&mut b, attr);
    for value in rgb {
        bef64(&mut b, value);
    }
    b
}

/// Loop head `00 0f`: `refs[1]` = first coedge, `refs[2]` = owning bridge.
pub(crate) fn loop_head(attr: u16, first_coedge: u16, bridge_attr: u16) -> Vec<u8> {
    let mut b = vec![0x00, 0x0f];
    be16(&mut b, attr); // p+0
    be32(&mut b, 0); // p+2 seq
    let refs = [0u16, first_coedge, bridge_attr, 0];
    for r in refs {
        be16(&mut b, r); // p+6..14
    }
    b
}

pub(crate) fn framed_topology_loop(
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

pub(crate) fn tripled_coedge(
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

pub(crate) fn framed_topology_fin(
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
pub(crate) fn edge_use(attr: u16, curve_attr: u16) -> Vec<u8> {
    edge_use_with_canonical(attr, 0, curve_attr, 900)
}

/// Bare edge-use `refs[0]` names the forward coedge that stores the edge
/// direction. A zero canonical reference is reserved for compact fixtures
/// whose unique forward coedge supplies the same relation.
fn edge_use_with_canonical(
    attr: u16,
    canonical_coedge: u16,
    curve_attr: u16,
    owner: u16,
) -> Vec<u8> {
    let mut b = vec![0x00, 0x10];
    be16(&mut b, attr); // p+0
    be32(&mut b, 0); // p+2 seq
    be16(&mut b, 0); // p+6 ref0
    b.extend_from_slice(&MAGIC); // p+8..16
    let refs = [canonical_coedge, 0, 0, curve_attr, 0, 0];
    for r in refs {
        be16(&mut b, r); // p+16..28
    }
    be16(&mut b, owner);
    b
}

fn tripled_vertex_use(attr: u16, point_attr: u16) -> Vec<u8> {
    framed_topology_vertex(attr, 0, [0, 0, 0, 0, point_attr], None, 0, true, false)
}

pub(crate) fn framed_topology_vertex(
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
        bytes.extend(MAGIC);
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
        let p = off + 2 + usize::from(bytes.get(off + 2) == Some(&0xff));
        for (tolerance, owner_at, tripled) in [(16, 24, false), (21, 29, true)] {
            if bytes.get(p + tolerance..p + tolerance + MAGIC.len()) != Some(MAGIC.as_slice()) {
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

/// World point `00 1d`: xyz f64 BE (metres) at body+14.
pub(crate) fn world_point(attr: u16, xyz: [f64; 3]) -> Vec<u8> {
    let mut b = vec![0x00, 0x1d];
    be16(&mut b, attr); // p+0
    be32(&mut b, 0); // p+2 seq
    for _ in 0..4 {
        be16(&mut b, 0); // p+6..14 refs[4]
    }
    for v in xyz {
        bef64(&mut b, v); // p+14..38
    }
    b
}

pub(crate) fn tripled_world_point(attr: u16, xyz: [f64; 3]) -> Vec<u8> {
    let mut b = vec![0x00, 0x1d];
    be16(&mut b, attr);
    be32(&mut b, 0);
    for reference in [0u16, 0, 0, 0] {
        be16(&mut b, reference);
        b.push(1);
    }
    for value in xyz {
        bef64(&mut b, value);
    }
    b
}

pub(crate) fn tripled_triangle_body() -> Vec<u8> {
    let mut b = Vec::new();
    b.extend(plane_carrier(
        100,
        [0.0, 0.0, 0.0],
        [0.0, 0.0, 1.0],
        [0.0, 1.0, 0.0],
    ));
    b.extend(bridge(10, 20, 100));
    b.extend(loop_head(20, 30, 10));
    b.extend(tripled_coedge(30, 20, 31, 50, 40));
    b.extend(tripled_coedge(31, 20, 32, 51, 41));
    b.extend(tripled_coedge(32, 20, 30, 52, 42));
    b.extend(edge_use(40, 0));
    b.extend(edge_use(41, 0));
    b.extend(edge_use(42, 0));
    b.extend(tripled_vertex_use(50, 60));
    b.extend(tripled_vertex_use(51, 61));
    b.extend(tripled_vertex_use(52, 62));
    b.extend(tripled_world_point(60, [0.0, 0.0, 0.0]));
    b.extend(tripled_world_point(61, [1.0, 0.0, 0.0]));
    b.extend(tripled_world_point(62, [0.0, 1.0, 0.0]));
    typed_single_face_ownership(&mut b, 900, 901, 902, 10, 100, 1);
    b
}

fn typed_ref(bytes: &mut Vec<u8>, value: u32) {
    assert!(
        value <= 0x7fff,
        "synthetic typed reference must fit one cell"
    );
    be16(bytes, u16::try_from(value).expect("value fits u16"));
}

fn typed_prefix(bytes: &mut Vec<u8>, tag: [u8; 2], attr: u16, node_id: u32) {
    bytes.extend_from_slice(&tag);
    bytes.push(0xff);
    be16(bytes, attr);
    be32(bytes, node_id);
}

/// Append one validated XT ownership graph for a compact face bridge.
pub(crate) fn typed_single_face_ownership(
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
    bytes.extend_from_slice(&MAGIC);
    for value in [1, 1, 0, u32::from(shell_attr), u32::from(surface_attr)] {
        typed_ref(bytes, value);
    }
    bytes.push(0x2b);
    for _ in 0..5 {
        typed_ref(bytes, 1);
    }
}

/// One triangular face of a [`triangle_sheet`]. The face is node `base`, its
/// loop `base + 10`, its FINs `base + 20..=22`, its edges `base + 30..=32`,
/// its vertices `base + 40..=42`, and its points `base + 50..=52`. FIN
/// `base + 20 + i` ends at vertex `base + 40 + i`; the ring runs
/// `origin + (0,1,0)` → `origin` → `origin + (1,0,0)`.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Triangle {
    /// Node index of the face; every other index follows from it.
    pub(crate) base: u16,
    /// Corner of the triangle, metres.
    pub(crate) origin: [f64; 3],
    /// The face's surface, or a plane at `base + 90` when absent.
    pub(crate) surface: Option<u16>,
    /// The edges' curves, or lines at `base + 60..=62` when absent.
    pub(crate) curves: Option<[u16; 3]>,
    /// The head of the face's attribute chain, or null when absent.
    pub(crate) attributes: Option<u16>,
    /// The stored type of the triangle's body: `1` solid or `3` sheet.
    pub(crate) body_type: u8,
    /// The `res_linear` of the triangle's body, metres.
    pub(crate) linear_resolution: f64,
    /// The loop after the triangle's ring loop in the face's loop chain.
    pub(crate) next_loop: u16,
}

impl Triangle {
    /// A planar triangle with line edges.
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

    /// This triangle with LOOP `next_loop` after its ring loop.
    pub(crate) const fn with_next_loop(mut self, next_loop: u16) -> Self {
        self.next_loop = next_loop;
        self
    }

    /// This triangle in a body whose `res_linear` is `linear_resolution`.
    pub(crate) const fn with_resolution(mut self, linear_resolution: f64) -> Self {
        self.linear_resolution = linear_resolution;
        self
    }

    /// This triangle with its face attribute chain starting at `attributes`.
    pub(crate) const fn with_attributes(mut self, attributes: u16) -> Self {
        self.attributes = Some(attributes);
        self
    }

    /// This triangle in a body of `body_type`.
    pub(crate) const fn of_body_type(mut self, body_type: u8) -> Self {
        self.body_type = body_type;
        self
    }

    /// This triangle on `surface`.
    pub(crate) const fn on_surface(mut self, surface: u16) -> Self {
        self.surface = Some(surface);
        self
    }

    /// This triangle with edges on `curves`.
    pub(crate) const fn with_curves(mut self, curves: [u16; 3]) -> Self {
        self.curves = Some(curves);
        self
    }
}

/// One sheet body per triangle: the `i`-th triangle's BODY is `900 + 3i`,
/// its SHELL `901 + 3i`, and its REGION `902 + 3i`.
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

/// Add the face, loop, FINs, edges, vertices, points, and default carriers
/// of `triangle` in `shell` to `nodes`.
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

/// The line `base + 60 + edge` that carries edge `edge` of the [`Triangle`]
/// at `base` and `origin`.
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

/// One triangular planar sheet face in the standard XT node form: the
/// [`Triangle`] at base 10, so plane 100, FACE 10, LOOP 20, FINs 30–32, EDGEs
/// 40–42 on lines 70–72, VERTEXes 50–52 at POINTs 60–62, and BODY 900, SHELL
/// 901, REGION 902.
pub(crate) fn triangle_body() -> Vec<u8> {
    triangle_nodes().stream_body()
}

/// A sheet whose one face is a plane through the origin with normal `+y`: the
/// plane of a sketch whose own normal is `+z` lies at an angle to it.
pub(crate) fn tilted_triangle_body() -> Vec<u8> {
    let mut nodes = triangle_sheet(&[Triangle::at(10, [0.0, 0.0, 0.0]).on_surface(200)]);
    nodes.plane(200, [0.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]);
    nodes.stream_body()
}

/// The [`triangle_body`] whose BODY stores `res_linear` `linear_resolution`.
pub(crate) fn triangle_body_with_resolution(linear_resolution: f64) -> Vec<u8> {
    triangle_sheet(&[Triangle::at(10, [0.0, 0.0, 0.0]).with_resolution(linear_resolution)])
        .stream_body()
}

/// The nodes of [`triangle_body`], for fixtures that add records to them.
pub(crate) fn triangle_nodes() -> cadmpeg_parasolid::test_support::xt_nodes::XtNodes {
    triangle_sheet(&[Triangle::at(10, [0.0, 0.0, 0.0])])
}

/// A bare `00 4f` KEY record naming an attribute family.
pub(crate) fn attribute_name(node: u16, name: &str) -> Vec<u8> {
    let mut b = vec![0x00, 0x4f];
    b.extend(u32::try_from(name.len()).unwrap().to_be_bytes());
    b.extend(node.to_be_bytes());
    b.extend(name.as_bytes());
    b
}

/// A bare `00 50` `ATTRIB_DEF` record named by KEY `identifier`.
pub(crate) fn attribute_definition(node: u16, identifier: u16, fields: &[u8]) -> Vec<u8> {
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
pub(crate) fn int_value(node: u16, value: u32) -> Vec<u8> {
    let mut b = vec![0x00, 0x52];
    b.extend(1_u32.to_be_bytes());
    b.extend(node.to_be_bytes());
    b.extend(value.to_be_bytes());
    b
}

/// A bare `00 51` ATTRIBUTE whose one field names `INT_VALUES` node `value_node`.
pub(crate) fn int_attribute(node: u16, definition: u16, owner: u16, value_node: u16) -> Vec<u8> {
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

/// Add the KEY `base` naming `family`, its `ATTRIB_DEF` `base + 1` with
/// field codes `fields`, the `INT_VALUES` `base + 2` holding `values`, and
/// the ATTRIBUTE `base + 3` on `owner` whose integer-list field names the
/// values to `nodes`.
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

/// Add an `SWEntUnchanged` family and one instance carrying face key `key`
/// on face `face` to `nodes`.
pub(crate) fn face_key_attribute(nodes: &mut XtNodes, face: u16, key: u32) {
    nodes
        .record(&attribute_name(701, "SWEntUnchanged"))
        .record(&attribute_definition(702, 701, &[1]))
        .record(&int_value(703, key))
        .record(&int_attribute(704, 702, face, 703));
}

/// The [`triangle_body`] on the `OFFSET_SURF` 180 at 0.002 m from `support`,
/// with the plane 100 under it. A `support` of 181 nests a second offset at
/// 0.003 m from the plane; a `support` of 180 closes an offset cycle.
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

/// The [`triangle_body`] on the bilinear NURBS surface 180 over descriptor
/// 181, whose first edge lies on the degree-2 NURBS curve 170 over
/// descriptor 171.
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

/// The solid-body [`Triangle`] at face `base + 10` and `(x, 0, 0)` whose
/// face attribute chain starts at `owner`.
pub(crate) const fn owned_triangle(base: u16, owner: u16, x: f64) -> Triangle {
    owned_triangle_with_kind(base, owner, x, 1)
}

/// The [`owned_triangle`] whose BODY stores `res_linear` `linear_resolution`.
pub(crate) const fn owned_triangle_with_resolution(
    base: u16,
    owner: u16,
    x: f64,
    linear_resolution: f64,
) -> Triangle {
    owned_triangle(base, owner, x).with_resolution(linear_resolution)
}

/// The [`owned_triangle`] in a body of `body_type`.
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

/// One solid-body triangular face on `surface` with corners `points` in ring
/// order: BODY `900 + base`, SHELL `901 + base`, REGION `902 + base`, FACE
/// `base + 10`, LOOP `base + 20`, FINs `base + 30..=32`, EDGEs
/// `base + 40..=42` on the lines `base + 70..=72`, VERTEXes `base + 50..=52`,
/// and POINTs `base + 60..=62`. FIN `base + 30 + i` runs from corner `i` to
/// corner `(i + 1) % 3`.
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
/// The [`Triangle`] at base 10 and `(x, 0, 0)` on the untyped surface 999,
/// whose first edge lies on the untyped curve 999.
pub(crate) fn untyped_triangle(x: f64) -> Vec<u8> {
    let origin = [x, 0.0, 0.0];
    let mut nodes = triangle_sheet(&[Triangle::at(10, origin)
        .on_surface(999)
        .with_curves([999, 71, 72])]);
    triangle_line(&mut nodes, 10, origin, 1);
    triangle_line(&mut nodes, 10, origin, 2);
    nodes.stream_body()
}

/// One sheet face bounded by one closed edge: BODY 900, SHELL 901, REGION
/// 902, FACE 10 on surface 100, LOOP 20, FIN 30, EDGE 40 on `curve`, and
/// VERTEX 50 at POINT 60, `point`. The caller adds surface 100 and `curve`.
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

/// A unit circle 70 about the origin in the `xy` plane, closed at `(1,0,0)`.
pub(super) fn circular_sketch_body() -> Vec<u8> {
    let mut nodes = closed_edge_sheet(70, [1.0, 0.0, 0.0]);
    nodes
        .plane(100, [0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0])
        .circle(70, [0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], 1.0);
    nodes.stream_body()
}

/// An ellipse 70 about the origin with major radius 2 along `y` and minor
/// radius 1, closed at `(0,2,0)`.
pub(super) fn elliptical_sketch_body() -> Vec<u8> {
    let mut nodes = closed_edge_sheet(70, [0.0, 2.0, 0.0]);
    nodes
        .plane(100, [0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0])
        .ellipse(70, [0.0; 3], [0.0, 0.0, 1.0], [0.0, 1.0, 0.0], 2.0, 1.0);
    nodes.stream_body()
}

/// A quarter-disc sheet: EDGE 40 is the unit-circle arc 70 from `(1,0,0)` to
/// `(0,1,0)`, EDGE 41 the line 71 to the origin, and EDGE 42 the line 72 back
/// to `(1,0,0)`. FIN `30 + i` ends at VERTEX `50 + (i + 1) % 3`; VERTEXes 50,
/// 51, and 52 are at POINTs 60, 61, and 62.
pub(super) fn arc_sketch_body() -> Vec<u8> {
    let mut nodes = XtNodes::new();
    nodes
        .body(900, 3, 901, 902)
        .region(902, 900, 901, (1, 1), b'S')
        .shell(901, 900, 902, 10)
        .face(10, 901, 20, 100, true, (1, 1), 1)
        .loop_(20, 30, 10, 1);
    for i in 0..3 {
        nodes.fin(
            30 + i,
            20,
            30 + (i + 1) % 3,
            30 + (i + 2) % 3,
            50 + (i + 1) % 3,
            1,
            40 + i,
            true,
        );
        nodes.edge(40 + i, 30 + i, 70 + i);
        nodes.vertex(50 + i, 30 + (i + 2) % 3, 60 + i);
    }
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

/// The [`triangle_body`] whose first edge, from `(0,1,0)` to the origin,
/// lies on the degree-2 Bézier NURBS curve 200 over descriptor 210, with
/// knots `0,0,0,1,1,1`. A `rational` curve weights its middle pole by 0.5.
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
