// SPDX-License-Identifier: Apache-2.0
use super::*;
use crate::test_support::extrusion::prologue;
use cadmpeg_f3d_native::records::feature::extrude::opposed_normal::DesignExtrudeCapSide;
use cadmpeg_f3d_native::records::feature::extrude::DesignExtrudeStart;

const OPERATION: usize = 28;

fn at_operation(extent: DesignExtrudeExtent) -> DesignExtrudePrologue {
    let mut stated = prologue(extent, DesignExtrudeStart::ProfilePlane);
    let Some(common) = crate::test_support::extrusion::shifted_mut(&mut stated) else {
        panic!("a reference-aware prologue")
    };
    common.operation_offset = u64_from_index(OPERATION);
    stated
}

fn stored(zeros: [u8; 3], normal: [f64; 3]) -> Vec<u8> {
    let mut bytes = vec![0xff; OPERATION + 15];
    bytes.extend_from_slice(&zeros);
    for value in normal {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes
}

#[test]
fn the_normal_stands_behind_the_three_zero_bytes_of_the_operation_fields() {
    let stated = at_operation(DesignExtrudeExtent::OneSidedDistance);
    assert_eq!(
        pick_normal(&stored([0; 3], [0.0, 0.0, -1.0]), stated),
        Some((Vector3::new(0.0, 0.0, -1.0), 46))
    );
    assert_eq!(
        pick_normal(&stored([0, 1, 0], [0.0, 0.0, -1.0]), stated),
        None
    );
    assert_eq!(pick_normal(&stored([0; 3], [0.0, 0.0, 0.5]), stated), None);
    assert_eq!(pick_normal(&[0; 60], stated), None);
}

#[test]
fn an_opposed_normal_needs_its_place_a_unit_length_and_one_side_for_caps() {
    let distance = at_operation(DesignExtrudeExtent::OneSidedDistance);
    let through_all = at_operation(DesignExtrudeExtent::OneSidedThroughAll);
    let symmetric = at_operation(DesignExtrudeExtent::SymmetricDistance);
    let opposed = DesignExtrudeOpposedNormal {
        normal: Vector3::new(0.0, 0.0, -1.0),
        normal_offset: 46,
        caps: Some(DesignExtrudeCapSide::AgainstSketch),
    };
    assert!(opposed_normal_admitted(opposed, distance));
    assert!(opposed_normal_admitted(opposed, through_all));
    assert!(!opposed_normal_admitted(opposed, symmetric));
    let undecided = DesignExtrudeOpposedNormal {
        caps: None,
        ..opposed
    };
    assert!(opposed_normal_admitted(undecided, symmetric));
    let mut reversed = distance;
    if let Some(common) = crate::test_support::extrusion::shifted_mut(&mut reversed) {
        common.direction_reversed = true;
    }
    assert!(!opposed_normal_admitted(opposed, reversed));
    for refused in [
        DesignExtrudeOpposedNormal {
            normal_offset: 45,
            ..opposed
        },
        DesignExtrudeOpposedNormal {
            normal: Vector3::new(0.0, 0.0, -0.5),
            ..opposed
        },
    ] {
        assert!(!opposed_normal_admitted(refused, distance));
    }
}
