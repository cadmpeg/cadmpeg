// SPDX-License-Identifier: Apache-2.0

use std::collections::BTreeMap;

use cadmpeg_ir::unknown::part::Cause;

use super::{decode, Packed};
use crate::brep::convert::nurbs_only;

fn cube() -> crate::brep::Brep {
    nurbs_only(&crate::brep::primitive::cube(2.0))
        .expect("convert")
        .brep
}

#[test]
fn each_manifold_edge_has_a_two_member_radial_ring() {
    let mut packed = Packed::default();
    packed.push(&cube(), true).expect("encode");
    let mut uses: BTreeMap<u32, Vec<usize>> = BTreeMap::new();
    for (edgeuse, edge) in packed.edgeuse_edge.iter().enumerate() {
        uses.entry(*edge).or_default().push(edgeuse);
    }
    for pair in uses.values() {
        let [a, b] = pair.as_slice() else {
            panic!("{pair:?}");
        };
        assert_eq!(
            usize::try_from(packed.edgeuse_next_radial[*a]).expect("index"),
            *b
        );
        assert_eq!(
            usize::try_from(packed.edgeuse_next_radial[*b]).expect("index"),
            *a
        );
        assert_ne!(packed.edgeuse_same[*a], packed.edgeuse_same[*b]);
        assert_ne!(packed.edgeuse_top_entry[*a], packed.edgeuse_top_entry[*b]);
    }
}

#[test]
fn encoded_records_decode_to_the_same_topology() {
    let brep = cube();
    let mut packed = Packed::default();
    packed.push(&brep, true).expect("encode");
    let decoded = decode(&packed).expect("decode");
    let [read] = decoded.breps.as_slice() else {
        panic!("one B-rep");
    };
    assert_eq!(read.faces.len(), brep.faces.len());
    assert_eq!(read.edges.len(), brep.edges.len());
    assert_eq!(read.vertices.len(), brep.vertices.len());
    assert_eq!(read.solids.len(), 1);
    assert_eq!(read.shells.len(), 1);
    assert!(read.shells[0].closed);
    for (written, read) in brep.faces.iter().zip(&read.faces) {
        assert_eq!(written.same_sense, read.same_sense);
        assert_eq!(written.loops.len(), read.loops.len());
    }
    assert_eq!(read.nurbs_pcurves.len(), 24);
    assert_eq!(decoded.untransferred, 0);
}

#[test]
fn two_b_reps_pack_after_one_another() {
    let brep = cube();
    let mut packed = Packed::default();
    packed.push(&brep, true).expect("first");
    packed.push(&brep, true).expect("second");
    assert_eq!(packed.region_count, [2, 2]);
    assert_eq!(packed.extent.len(), 4);
    let decoded = decode(&packed).expect("decode");
    assert_eq!(decoded.breps.len(), 2);
    assert_eq!(decoded.places[1].faces, (6..12).collect::<Vec<_>>());
    assert!(packed.push(&brep, false).is_err());
}

#[test]
fn a_face_with_one_faceuse_is_refused() {
    let mut packed = Packed::default();
    packed.push(&cube(), true).expect("encode");
    packed.faceuse_face.pop();
    packed.faceuse_same.pop();
    packed.shell_faceuse_count[1] -= 1;
    let error = decode(&packed).expect_err("refused");
    assert_eq!(error.cause, Cause::Unreadable, "{error}");
}

#[test]
fn a_face_between_two_solid_regions_is_refused() {
    let mut packed = Packed::default();
    packed.push(&cube(), true).expect("encode");
    packed.region_solid[0] = true;
    let error = decode(&packed).expect_err("refused");
    assert!(error.reason.contains("two solid regions"), "{error}");
    assert_eq!(error.cause, Cause::Undecoded, "{error}");
}

#[test]
fn a_faceuse_that_names_no_face_is_unreadable() {
    let mut packed = Packed::default();
    packed.push(&cube(), true).expect("encode");
    packed.faceuse_face[0] = 99;
    let error = decode(&packed).expect_err("refused");
    assert!(error.reason.contains("names no face"), "{error}");
    assert_eq!(error.cause, Cause::Unreadable, "{error}");
}

#[test]
fn a_trim_curve_array_with_wrong_count_is_refused() {
    let mut packed = Packed::default();
    packed.push(&cube(), true).expect("encode");
    let trims = packed.trim_curves.as_mut().expect("trims");
    let first_vertices = as_usize(trims.vertex_count[0]);
    let first_knots = first_vertices + as_usize(trims.order[0]);
    trims.vertex_count.truncate(1);
    trims.order.truncate(1);
    trims.control_vertices.truncate(first_vertices);
    trims.weights.truncate(first_vertices);
    trims.knots.truncate(first_knots);
    let error = decode(&packed).expect_err("refused");
    assert_eq!(error.cause, Cause::Unreadable, "{error}");
}

fn as_usize(value: u32) -> usize {
    usize::try_from(value).expect("u32 fits usize")
}

#[test]
fn a_b_rep_with_no_trim_curves_reads_with_derived_pcurves() {
    let mut packed = Packed::default();
    packed.push(&cube(), false).expect("encode");
    assert!(packed.trim_curves.is_none());
    let decoded = decode(&packed).expect("decode");
    let brep = &decoded.breps[0];
    assert!(brep
        .oriented_edges
        .iter()
        .all(|oriented| oriented.pcurve.is_some()));
    for (face, record) in brep.faces.iter().enumerate() {
        let surface = &brep.nurbs_surfaces[face];
        for oriented in record
            .loops
            .iter()
            .flat_map(|loop_| &brep.loops[*loop_].oriented_edges)
        {
            let record = &brep.oriented_edges[*oriented];
            let (_, pcurve) = record.pcurve.expect("pcurve");
            let curve = &brep.nurbs_pcurves[pcurve];
            let edge = &brep.edges[record.edge];
            let end = if record.orientation {
                edge.vertices[1]
            } else {
                edge.vertices[0]
            };
            let last = crate::brep::convert::evaluate(curve, curve.knots[curve.points.len()])
                .expect("point");
            let point = crate::brep::convert::surface_point(surface, last).expect("point");
            for (value, expected) in point.iter().zip(brep.vertices[end]) {
                assert!((value - expected).abs() < 1e-9, "{face}");
            }
        }
    }
}
