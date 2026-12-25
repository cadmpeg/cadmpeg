// SPDX-License-Identifier: Apache-2.0
use cadmpeg_ir::math::{Point3, Vector3};

use super::{frame_of, placement, SketchFrame};
use crate::native::named_records::NamedRecords;
use crate::native::CatiaNative;
use crate::test_support::test_feature_tree::{named_stream, NamedEntity, Property};

const STORED: [f64; 9] = [0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 7.0, 8.0, 9.0];

fn stored_placement(block: Vec<f64>) -> Option<SketchFrame> {
    let source = named_stream(&[
        NamedEntity::new(5, "SketchSupport").property("DataBloc", Property::Reals(block))
    ]);
    let native = CatiaNative::decode(&source);
    let records = NamedRecords::new(&source, &native);
    let graph = native.object_graphs[0].id.clone();
    placement(records.record(&graph, 5).expect("the support record"))
}

#[test]
fn a_support_block_is_the_horizontal_the_vertical_and_the_origin() {
    assert_eq!(
        stored_placement(STORED.to_vec()),
        Some(SketchFrame {
            origin: Point3::new(7.0, 8.0, 9.0),
            normal: Vector3::new(1.0, 0.0, 0.0),
            u_axis: Vector3::new(0.0, 1.0, 0.0),
        })
    );
}

#[test]
fn a_block_of_another_length_is_no_placement() {
    assert_eq!(stored_placement(STORED[..8].to_vec()), None);
}

#[test]
fn a_frame_has_two_orthogonal_unit_axes() {
    let mut skewed = STORED;
    skewed[4] = 1.0;
    skewed[5] = 0.0;
    assert_eq!(frame_of(&skewed), None);
    let mut long = STORED;
    long[1] = 2.0;
    assert_eq!(frame_of(&long), None);
}
