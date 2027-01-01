// SPDX-License-Identifier: Apache-2.0
//! The origin of a record that the stream stores no record of (`cadir-v11.md`
//! §3.2): it has no provenance and is derived. Each stream here also holds
//! stored records, which keep their position.

use std::collections::BTreeSet;
use std::f64::consts::FRAC_PI_2;

use cadmpeg_ir::codec::DecodeResult;
use cadmpeg_ir::Exactness;
use cadmpeg_parasolid::test_support::{transmit::transmit_prefix, xt_nodes::XtNodes};

use super::decode;
use crate::test_support::transmit_file;

/// The identities of the B-rep records that the decoder built. Each other
/// record states a position and is not derived as a whole.
pub(super) fn built(decoded: &DecodeResult) -> BTreeSet<&str> {
    let model = &decoded.ir().geometry;
    let annotations = &decoded.source_fidelity().annotations;
    let mut built = BTreeSet::new();
    macro_rules! sort {
        ($($arena:ident),*) => {$(
            for record in &model.$arena {
                let id = record.id.as_str();
                let derived = annotations
                    .exactness()
                    .get(id)
                    .is_some_and(|note| note.entity() == Exactness::Derived);
                assert_ne!(derived, annotations.provenance.contains_key(id), "{id}");
                if derived {
                    built.insert(id);
                }
            }
        )*};
    }
    sort!(
        bodies,
        regions,
        shells,
        faces,
        loops,
        coedges,
        edges,
        vertices,
        points,
        surfaces,
        curves,
        pcurves,
        procedural_surfaces,
        procedural_curves
    );
    built
}

fn decode_nodes(nodes: &XtNodes) -> DecodeResult {
    let mut stream = transmit_prefix(b": TRANSMIT FILE", b"SCH_3201255_32001_13006");
    stream.extend(nodes.stream_body());
    decode(&transmit_file("binary", "\n", &stream)).unwrap()
}

/// Two triangles on the planes `z = 0` and `y = 0` that share the tolerant
/// EDGE 41, whose curve is null.
fn hinge() -> XtNodes {
    let half = std::f64::consts::FRAC_1_SQRT_2;
    let (short, long) = (1.0 / 5.0_f64.sqrt(), 2.0 / 5.0_f64.sqrt());
    let mut nodes = XtNodes::new();
    nodes
        .line(76, [0.0, 1.0, 0.0], [0.0, -1.0, 0.0])
        .line(77, [1.0, 0.0, 0.0], [-half, half, 0.0])
        .line(78, [0.0, 0.0, 0.0], [short, 0.0, -long])
        .line(79, [0.5, 0.0, -1.0], [short, 0.0, long])
        .body(900, 3, 901, 902)
        .region(902, 900, 901, (1, 1), b'S')
        .shell(901, 900, 902, 10)
        .face(10, 901, 20, 100, true, (11, 1), 1)
        .face(11, 901, 21, 101, true, (1, 10), 1)
        .loop_(20, 30, 10, 1)
        .loop_(21, 33, 11, 1)
        .fin(30, 20, 31, 32, 50, 1, 40, true)
        .fin(32, 20, 30, 31, 52, 1, 42, true)
        .fin(33, 21, 34, 35, 50, 31, 41, false)
        .fin(34, 21, 35, 33, 53, 1, 43, true)
        .fin(35, 21, 33, 34, 51, 1, 44, true)
        .edge(40, 30, 76)
        .tolerant_edge(41, 31, 2.0e-6)
        .edge(42, 32, 77)
        .edge(43, 34, 78)
        .edge(44, 35, 79)
        .vertex(50, 30, 60)
        .vertex(51, 31, 61)
        .vertex(52, 32, 62)
        .vertex(53, 34, 63)
        .point(60, [0.0, 0.0, 0.0])
        .point(61, [1.0, 0.0, 0.0])
        .point(62, [0.0, 1.0, 0.0])
        .point(63, [0.5, 0.0, -1.0])
        .plane(100, [0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0])
        .plane(101, [0.0; 3], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0])
        .fin(31, 20, 32, 30, 51, 33, 41, true);
    nodes
}

#[test]
fn the_curve_lifted_from_a_fin_to_its_edge_has_no_source_record() {
    let mut nodes = hinge();
    nodes
        .byte_at(18, 0)
        .byte_at(19, 70)
        .planar_nurbs_curve(80, 81, 1, &[[0.0, 0.0], [1.0, 0.0]], &[0.0, 1.0], &[2, 2])
        .sp_curve(70, 100, 80);
    assert_eq!(
        built(&decode_nodes(&nodes)),
        BTreeSet::from([
            "xt:s0:edge-parametric-curve#41",
            "xt:s0:edge-parametric-construction#41",
        ])
    );
}

#[test]
fn the_intersection_of_a_tolerant_edge_has_no_source_record() {
    assert_eq!(
        built(&decode_nodes(&hinge())),
        BTreeSet::from(["xt:s0:tolerant-curve#41", "xt:s0:tolerant-intersection#41",])
    );
}

/// One octant of a sphere. The FIN of the tolerant EDGE 42 names a curve at the
/// pole.
#[test]
fn the_degenerate_curve_of_a_pole_edge_has_no_source_record() {
    const RADIUS: f64 = 0.01;
    let (x, y, z) = ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]);
    let mut nodes = XtNodes::new();
    nodes
        .body(900, 3, 901, 902)
        .region(902, 900, 901, (1, 1), b'S')
        .shell(901, 900, 902, 10)
        .face(10, 901, 20, 100, true, (1, 1), 1)
        .loop_(20, 30, 10, 1)
        .fin(30, 20, 31, 33, 51, 1, 40, true)
        .fin(31, 20, 32, 30, 52, 1, 41, true)
        .fin(32, 20, 33, 31, 52, 1, 42, true)
        .byte_at(18, 0)
        .byte_at(19, 70)
        .fin(33, 20, 30, 32, 50, 1, 43, true)
        .edge(40, 30, 76)
        .edge(41, 31, 77)
        .tolerant_edge(42, 32, 2.0e-6)
        .edge(43, 33, 78)
        .vertex(50, 33, 60)
        .vertex(51, 30, 61)
        .vertex(52, 31, 62)
        .point(60, x.map(|value| value * RADIUS))
        .point(61, y.map(|value| value * RADIUS))
        .point(62, z.map(|value| value * RADIUS))
        .circle(76, [0.0; 3], z, x, RADIUS)
        .circle(77, [0.0; 3], x, y, RADIUS)
        .circle(78, [0.0; 3], y, z, RADIUS)
        .sphere(100, [0.0; 3], RADIUS, z, x)
        .planar_nurbs_curve(
            80,
            81,
            1,
            &[[FRAC_PI_2, FRAC_PI_2], [0.0, FRAC_PI_2]],
            &[0.0, 1.0],
            &[2, 2],
        )
        .sp_curve(70, 100, 80);
    assert_eq!(
        built(&decode_nodes(&nodes)),
        BTreeSet::from(["xt:s0:edge-parametric-curve#42"])
    );
}

/// A disc whose boundary EDGE 40 names a circle and no VERTEX.
#[test]
fn the_vertex_of_a_ring_edge_has_no_source_record() {
    let mut nodes = XtNodes::new();
    nodes
        .body(900, 3, 901, 902)
        .region(902, 900, 901, (1, 1), b'S')
        .shell(901, 900, 902, 10)
        .face(10, 901, 20, 100, true, (1, 1), 1)
        .loop_(20, 30, 10, 1)
        .fin(30, 20, 30, 30, 1, 1, 40, true)
        .edge(40, 30, 76)
        .circle(76, [0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], 0.01)
        .plane(100, [0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    assert_eq!(
        built(&decode_nodes(&nodes)),
        BTreeSet::from(["xt:s0:point#closed-edge-40", "xt:s0:vertex#closed-edge-40",])
    );
}

#[test]
fn the_topology_around_bare_points_has_no_source_record() {
    let mut nodes = XtNodes::new();
    nodes.point(60, [0.0; 3]).point(61, [0.01, 0.0, 0.0]);
    assert_eq!(
        built(&decode_nodes(&nodes)),
        BTreeSet::from([
            "xt:derived:point-body#0",
            "xt:derived:point-region#0",
            "xt:derived:point-shell#0",
            "xt:derived:point-vertex#0",
            "xt:derived:point-vertex#1",
        ])
    );
}
