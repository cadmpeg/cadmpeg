// SPDX-License-Identifier: Apache-2.0
//! Edges whose ends depend on the faces that their rows name.

use super::{assert_valid, decode};
use crate::loss::CreoLossCode;
use crate::test_support::build_prt;
use cadmpeg_test_support::EditableDecodeResult;

/// The stored identifiers of the sides x = 2, y = 9, x = 8 and y = 3.
const SIDES: [&[u8]; 4] = [&[0x85, 0x5a], &[0x89, 0x50], &[0x89, 0x30], &[0x40]];
const BASE: &[u8] = &[0x89, 0x22];
/// Face 2109. The last byte alone is plane 61.
const TOP: &[u8] = &[0x88, 0x3d];
const PLANE_61: &[u8] = &[0x3d];
const CURVES: &[u8] = b"crv_array\0topol_ref_data\0\xe3\xe1\xe3";

/// The chart axes `u` and `v` and the normal of a plane.
type Axes = [[f64; 3]; 3];
const ACROSS_X: Axes = [[0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]];
const ACROSS_Y: Axes = [[0.0, 0.0, 1.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];
const ACROSS_Z: Axes = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
fn scalar(bytes: &mut Vec<u8>, value: f64) {
    if value == 0.0 {
        bytes.push(0x18);
    } else if value == 1.0 {
        bytes.push(0x0f);
    } else {
        bytes.push(0x2d);
        bytes.extend_from_slice(&value.to_be_bytes()[1..]);
    }
}

fn plane_row(id: &[u8], axes: Axes, origin: [f64; 3]) -> Vec<u8> {
    let mut row = id.to_vec();
    row.extend_from_slice(&[0x22, 4, 1, 0, 0]);
    let [u, v, _] = axes;
    let far: [f64; 3] = std::array::from_fn(|axis| origin[axis] + 3.0 * u[axis] + 6.0 * v[axis]);
    for value in [0.0, 0.0, 3.0, 6.0].into_iter().chain(origin).chain(far) {
        scalar(&mut row, value);
    }
    row.push(0xe3);
    for coordinate in 0..3 {
        for axis in axes {
            scalar(&mut row, axis[coordinate]);
        }
    }
    for value in origin {
        scalar(&mut row, value);
    }
    row.push(0xe3);
    row
}

/// A plane row without an envelope and a frame.
fn unplaced_row(id: &[u8], feature: u8, boundary_type: u8, next_surface: &[u8]) -> Vec<u8> {
    let mut row = id.to_vec();
    row.extend_from_slice(&[0x22, feature, 1, boundary_type]);
    row.extend_from_slice(next_surface);
    row.extend_from_slice(&[0xe3, 0x02, 0xe1, 0xe3]);
    row
}

/// The identifier, the faces and the next edges of a line row.
type LineRow<'a> = (u8, [&'a [u8]; 2], [u8; 2]);

/// A line row without parameters.
fn line_row(bytes: &mut Vec<u8>, id: u8, faces: [&[u8]; 2], next_edges: [u8; 2]) {
    bytes.extend_from_slice(&[id, 0, 4, 0x01, 0xf6]);
    bytes.extend(faces.into_iter().flatten());
    bytes.extend_from_slice(&next_edges);
    bytes.extend_from_slice(&[0, 0, 0xe3, 0x04, 0xe1, 0xf5, 0x05, 0xf6, 0xe3]);
}

/// The curves of a box: 10 to 13 on its top, 14 to 17 between its sides, and 18
/// to 21 on its base. Curves 10, 11 and 12 name the top first. Curve 13 names it
/// after a face of one byte, which leaves one reading.
fn box_curves(bytes: &mut Vec<u8>) {
    let [x2, y9, x8, y3] = SIDES;
    line_row(bytes, 10, [TOP, x2], [11, 17]);
    line_row(bytes, 11, [TOP, y9], [12, 14]);
    line_row(bytes, 12, [TOP, x8], [13, 15]);
    line_row(bytes, 13, [y3, TOP], [16, 10]);
    line_row(bytes, 14, [x2, y9], [10, 19]);
    line_row(bytes, 15, [y9, x8], [11, 20]);
    line_row(bytes, 16, [x8, y3], [12, 21]);
    line_row(bytes, 17, [y3, x2], [13, 18]);
    line_row(bytes, 18, [x2, BASE], [14, 21]);
    line_row(bytes, 19, [y9, BASE], [15, 18]);
    line_row(bytes, 20, [x8, BASE], [16, 19]);
    line_row(bytes, 21, [y3, BASE], [17, 20]);
}

/// The sides and the base at z = 2, and one more plane across z.
fn box_planes(across: &[u8], height: f64) -> Vec<Vec<u8>> {
    let [x2, y9, x8, y3] = SIDES;
    vec![
        plane_row(x2, ACROSS_X, [2.0, 3.0, 5.0]),
        plane_row(y9, ACROSS_Y, [2.0, 9.0, 5.0]),
        plane_row(x8, ACROSS_X, [8.0, 3.0, 5.0]),
        plane_row(y3, ACROSS_Y, [2.0, 3.0, 5.0]),
        plane_row(BASE, ACROSS_Z, [2.0, 3.0, 2.0]),
        plane_row(across, ACROSS_Z, [2.0, 3.0, height]),
    ]
}

fn surface_rows(surfaces: &[Vec<u8>]) -> Vec<u8> {
    let mut payload = b"\xe0\x00srf_array\0\xf8".to_vec();
    payload.push(u8::try_from(surfaces.len()).expect("row count"));
    payload.push(0xe3);
    payload.extend(surfaces.iter().flatten());
    payload
}

/// The surface rows and the curves of the box.
fn box_payload(surfaces: &[Vec<u8>]) -> Vec<u8> {
    let mut payload = surface_rows(surfaces);
    payload.extend_from_slice(CURVES);
    box_curves(&mut payload);
    payload
}

fn decoded(sections: &[(&str, Vec<u8>)]) -> EditableDecodeResult {
    let result = decode(build_prt("edge-ends", sections));
    assert_valid(&result);
    result
}

/// The curves that each edge loss names.
fn curves_without_edge(result: &EditableDecodeResult) -> Vec<Vec<u32>> {
    let losses = result.report().losses.iter();
    losses
        .filter(|loss| loss.code == CreoLossCode::TopologyEdgeEndsUnresolved.kind())
        .map(|loss| {
            let words = loss.message.split(|letter: char| !letter.is_ascii_digit());
            words.filter_map(|word| word.parse().ok()).collect()
        })
        .collect()
}

#[test]
fn edges_that_lose_the_corners_of_a_wrong_face_charge_one_loss() {
    // Plane 61 would place the upper corners at z = 9.
    let payload = box_payload(&box_planes(PLANE_61, 9.0));
    let result = decoded(&[("ND:0:VisibGeom:0", payload)]);
    assert_eq!(result.ir().geometry.edges.len(), 4);
    assert_eq!(
        curves_without_edge(&result),
        [[10, 11, 12, 13, 14, 15, 16, 17]]
    );
}

#[test]
fn edges_with_both_ends_charge_no_loss() {
    let payload = box_payload(&box_planes(TOP, 5.0));
    let result = decoded(&[("ND:0:VisibGeom:0", payload)]);
    assert_eq!(result.ir().geometry.edges.len(), 12);
    assert_eq!(result.ir().geometry.faces.len(), 6);
    assert!(curves_without_edge(&result).is_empty());
}

/// Rows beside the loops have next edges on other faces. No other reading of
/// their faces is possible, so nothing is assumed.
#[test]
fn rows_beside_the_loops_charge_no_contradiction() {
    let [x2, y9, ..] = SIDES;
    // Curve 43 names 1370, `85 5a`, and curve 44 names 90, `5a`. Curve 43 has no
    // parameter body that could hold the `85`.
    let beside: [[LineRow<'_>; 2]; 2] = [
        [(41, [x2, BASE], [14, 10]), (42, [x2, &[0]], [12, 18])],
        [(43, [x2, BASE], [44, 18]), (44, [&[0x5a], y9], [0, 0])],
    ];
    for rows in beside {
        let mut payload = box_payload(&box_planes(TOP, 5.0));
        for (id, faces, next_edges) in rows {
            line_row(&mut payload, id, faces, next_edges);
        }
        let result = decoded(&[("ND:0:VisibGeom:0", payload)]);
        assert_eq!(result.ir().geometry.faces.len(), 6);
        assert!(!result
            .report()
            .losses
            .iter()
            .any(|loss| loss.code == CreoLossCode::TopologyCurveFaceContradicted.kind()));
    }
}

#[test]
fn a_closed_curve_without_a_position_charges_the_loss() {
    let hole: &[u8] = &[0x85, 0x01];
    let mut surfaces = box_planes(TOP, 5.0);
    surfaces.push(unplaced_row(hole, 4, 0, &[0]));
    let mut payload = box_payload(&surfaces);
    line_row(&mut payload, 40, [BASE, hole], [40, 40]);
    let result = decoded(&[("ND:0:VisibGeom:0", payload)]);
    assert_eq!(result.ir().geometry.edges.len(), 12);
    assert_eq!(curves_without_edge(&result), [[40]]);
}

/// The loss for the whole topology already covers each edge.
#[test]
fn a_part_without_transferred_topology_charges_no_loss_for_its_edges() {
    let faces = SIDES.into_iter().chain([BASE, PLANE_61]);
    let surfaces: Vec<_> = faces.map(|face| unplaced_row(face, 4, 0, &[0])).collect();
    let result = decoded(&[("ND:0:VisibGeom:0", box_payload(&surfaces))]);
    assert!(result.ir().geometry.edges.is_empty());
    let losses = &result.report().losses;
    assert!(losses
        .iter()
        .any(|loss| loss.code == CreoLossCode::TopologyIncompleteComponents.kind()));
    assert!(curves_without_edge(&result).is_empty());
}

/// Four more faces, each on three of the curves 30 to 35.
const OTHER_FACES: [&[u8]; 4] = [&[0x85, 0x01], &[0x85, 0x02], &[0x85, 0x03], &[0x85, 0x04]];

/// The curves of the four faces. If `joined`, curve 36 joins them to the box.
fn other_curves(bytes: &mut Vec<u8>, joined: bool) {
    let [first, second, third, fourth] = OTHER_FACES;
    line_row(bytes, 30, [fourth, second], [32, 33]);
    line_row(bytes, 31, [fourth, first], [30, 35]);
    line_row(bytes, 32, [third, fourth], [34, 31]);
    line_row(bytes, 33, [second, first], [34, 31]);
    line_row(bytes, 34, [second, third], [30, 35]);
    line_row(bytes, 35, [first, third], [33, 32]);
    if joined {
        line_row(bytes, 36, [BASE, first], [0, 0]);
    }
}

/// A quilt apart from the body stays native, so an unknown end is not why its
/// curves give no edge.
#[test]
fn curves_of_a_quilt_apart_from_the_body_charge_no_loss() {
    let box_and_quilt = |joined| {
        let mut surfaces = box_planes(PLANE_61, 9.0);
        let next = OTHER_FACES.into_iter().skip(1).chain([&[0][..]]);
        surfaces.extend(
            OTHER_FACES
                .into_iter()
                .zip(next)
                .map(|(face, next)| unplaced_row(face, 5, 1, next)),
        );
        let mut payload = box_payload(&surfaces);
        other_curves(&mut payload, joined);
        // Two curves between faces without a surface row are a component that
        // stays native.
        line_row(&mut payload, 50, [&[7], &[8]], [51, 51]);
        line_row(&mut payload, 51, [&[7], &[8]], [50, 50]);
        payload.extend_from_slice(
            b"\xe0\x00qlt_array\0\xf3\xf8\x01\xf7\x33\xfb\xe3\
\xe0\x01quilt_id\0\x46\xe0\x01data_type\0\x39\
\xe0\x01feat_id\0\x05\xe0\x01first_geom_ptr\0\x85\x01\
\xe0\x01used_by_feat_id\0\xf6\xe0\x01next_quilt_ptr\0\x00",
        );
        let geomlists = b"\xe0\x01frst_geom_ptr\0\x85\x5a\xe0\x01first_quilt_ptr\0\x46".to_vec();
        decoded(&[("Geomlists", geomlists), ("ND:0:VisibGeom:0", payload)])
    };
    let apart = box_and_quilt(false);
    assert_eq!(apart.ir().geometry.edges.len(), 4);
    assert_eq!(
        curves_without_edge(&apart),
        [[10, 11, 12, 13, 14, 15, 16, 17]]
    );
    // Curve 36 joins the quilt to the body. With known ends, the curves of its
    // faces, which are not admitted, give edges of the body.
    assert_eq!(
        curves_without_edge(&box_and_quilt(true)),
        [[10, 11, 12, 13, 14, 15, 16, 17, 30, 31, 32, 33, 34, 35, 36]]
    );
}

/// The sides x = 2 and y = 9 have only non-visible rows. Curve 14 between them
/// is an edge of the body like the others.
#[test]
fn a_curve_between_nonvisible_faces_of_the_body_charges_the_loss() {
    let box_with_hidden_sides = |surfaces: &[Vec<u8>]| {
        let (hidden, visible) = surfaces.split_at(2);
        decoded(&[
            ("ND:1:NovisGeom:1", surface_rows(hidden)),
            ("ND:0:VisibGeom:0", box_payload(visible)),
        ])
    };
    let known = box_with_hidden_sides(&box_planes(TOP, 5.0));
    assert_eq!(known.ir().geometry.edges.len(), 12);
    assert!(curves_without_edge(&known).is_empty());
    let unknown = box_with_hidden_sides(&box_planes(PLANE_61, 9.0));
    assert_eq!(unknown.ir().geometry.edges.len(), 4);
    assert_eq!(
        curves_without_edge(&unknown),
        [[10, 11, 12, 13, 14, 15, 16, 17]]
    );
}
