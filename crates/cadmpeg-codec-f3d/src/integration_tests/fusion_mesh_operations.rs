// SPDX-License-Identifier: Apache-2.0
//! Current mesh bodies after a mesh operation on a 20 mm cube mesh.

/// The least and greatest corner of each current mesh, in millimetres.
fn boxes(bytes: &'static [u8]) -> Vec<[[f64; 3]; 2]> {
    let result = super::corpus_decode(bytes);
    let mut boxes = result
        .ir()
        .model
        .tessellations
        .iter()
        .map(|tessellation| {
            tessellation.vertices().into_iter().fold(
                [[f64::INFINITY; 3], [f64::NEG_INFINITY; 3]],
                |[least, greatest], point| {
                    let point = point.get();
                    let point = [point.x, point.y, point.z];
                    [
                        std::array::from_fn(|axis| least[axis].min(point[axis])),
                        std::array::from_fn(|axis| greatest[axis].max(point[axis])),
                    ]
                },
            )
        })
        .collect::<Vec<_>>();
    boxes.sort_by(|left, right| left[0][2].total_cmp(&right[0][2]));
    boxes
}

fn assert_boxes(bytes: &'static [u8], expected: &[[[f64; 3]; 2]]) {
    let actual = boxes(bytes);
    assert_eq!(actual.len(), expected.len(), "{actual:?}");
    for (actual, expected) in actual.iter().zip(expected) {
        for (actual, expected) in actual.iter().flatten().zip(expected.iter().flatten()) {
            assert!((actual - expected).abs() < 1e-4, "{actual} {expected}");
        }
    }
}

/// A flipped trim at z = 8 mm keeps the lower piece. The cut keeps the records
/// of the uncut mesh.
#[test]
fn a_cut_mesh_body_transfers_its_current_mesh() {
    assert_boxes(
        include_bytes!("../../../../corpus/f3d/mesh_cut_flip.f3d"),
        &[[[0.0; 3], [20.0, 20.0, 8.0]]],
    );
}

/// A split at z = 8 mm keeps the imported body and makes one body, which names
/// the cut as its scope.
#[test]
fn a_split_mesh_transfers_the_body_that_the_cut_makes() {
    assert_boxes(
        include_bytes!("../../../../corpus/f3d/mesh_cut_splitbody.f3d"),
        &[[[0.0; 3], [20.0, 20.0, 8.0]], [[0.0, 0.0, 8.0], [20.0; 3]]],
    );
}

/// A combine cuts the block from (10, 10, 0) to (30, 30, 30) mm out of the
/// cube. The collection does not list the tool body that the combine consumes.
#[test]
fn a_combined_mesh_body_transfers_without_its_consumed_tool() {
    let bytes = include_bytes!("../../../../corpus/f3d/mesh_comb_cut.f3d");
    assert_boxes(bytes, &[[[0.0; 3], [20.0; 3]]]);
    let result = super::corpus_decode(bytes);
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code.local_code() == "mesh.record-unjoined"));
}
