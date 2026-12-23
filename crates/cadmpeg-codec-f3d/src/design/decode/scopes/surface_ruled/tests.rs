// SPDX-License-Identifier: Apache-2.0

use super::exact_ruled_surface_operation;
use crate::records::feature::surface_ops::{
    DesignRuledSurfaceCorner, DesignRuledSurfaceMethod, DesignRuledSurfaceOperation,
};

const MEMBERS: [u32; 6] = [11, 12, 13, 14, 15, 16];

struct Prefix {
    property_flag: u8,
    property_block: bool,
    alternate_face: u8,
    mitered: u8,
    ruled_type: u32,
}

impl Prefix {
    const NORMAL: Self = Self {
        property_flag: 1,
        property_block: true,
        alternate_face: 0,
        mitered: 0,
        ruled_type: 0,
    };

    fn bytes(&self) -> Vec<u8> {
        let mut bytes = vec![0; 20];
        bytes.push(self.property_flag);
        if self.property_block {
            bytes.extend([0; 4]);
        }
        bytes.extend([self.alternate_face, self.mitered, 0]);
        reference(&mut bytes, 12);
        reference(&mut bytes, 11);
        bytes.extend(self.ruled_type.to_le_bytes());
        for run in [&[13][..], &[], &[99], &[], &[15]] {
            bytes.extend(u32::try_from(run.len()).unwrap().to_le_bytes());
            for record in run {
                reference(&mut bytes, *record);
            }
        }
        bytes.extend(36u32.to_le_bytes());
        for byte in b"00000000-0000-0000-0000-000000000000" {
            bytes.extend([*byte, 0]);
        }
        bytes.extend([0; 3]);
        bytes
    }

    fn read(&self) -> Option<DesignRuledSurfaceOperation> {
        let bytes = self.bytes();
        exact_ruled_surface_operation(&bytes, 0, bytes.len() + 1, bytes.len(), &MEMBERS)
    }
}

fn reference(bytes: &mut Vec<u8>, record: u32) {
    bytes.push(1);
    bytes.extend(record.to_le_bytes());
    bytes.extend([0; 6]);
}

#[test]
fn a_prefix_names_its_owners_and_reference_runs() {
    for (property_flag, property_block, controls_at) in [
        (0, false, 21),
        (0, true, 25),
        (1, true, 25),
        (2, true, 25),
        (255, true, 25),
    ] {
        let operation = Prefix {
            property_flag,
            property_block,
            ..Prefix::NORMAL
        }
        .read()
        .unwrap();
        assert_eq!(operation.property_flag, property_flag);
        assert_eq!(operation.property_block, property_block);
        assert_eq!(
            operation.controls_offset(),
            usize::try_from(controls_at).unwrap()
        );
        assert_eq!(operation.alternate_face_offset, controls_at);
        assert_eq!(operation.corner_offset, controls_at + 1);
        assert_eq!(operation.method_offset, controls_at + 25);
        assert_eq!(operation.angle_owner_record_index, 12);
        assert_eq!(operation.distance_owner_record_index, 11);
        assert_eq!(operation.edge_group_record_indices, [13]);
        assert_eq!(operation.auxiliary_record_indices, [99]);
        assert_eq!(operation.input_record_indices, [15]);
        assert_eq!(operation.direction, None);
    }
}

#[test]
fn each_control_states_one_setting() {
    use DesignRuledSurfaceCorner::{Mitered, Rounded};
    use DesignRuledSurfaceMethod::{Direction, Normal, Tangent};
    for (alternate_face, mitered, ruled_type, expected) in [
        (0, 0, 0, (false, Rounded, Normal)),
        (1, 0, 0, (true, Rounded, Normal)),
        (0, 1, 0, (false, Mitered, Normal)),
        (0, 0, 1, (false, Rounded, Tangent)),
        (0, 0, 2, (false, Rounded, Direction)),
    ] {
        let operation = Prefix {
            property_flag: 1,
            property_block: true,
            alternate_face,
            mitered,
            ruled_type,
        }
        .read()
        .unwrap();
        assert_eq!(
            (operation.alternate_face, operation.corner, operation.method),
            expected
        );
    }
}

#[test]
fn a_control_outside_its_values_leaves_the_operation_unread() {
    for prefix in [
        Prefix {
            alternate_face: 2,
            ..Prefix::NORMAL
        },
        Prefix {
            mitered: 2,
            ..Prefix::NORMAL
        },
        Prefix {
            ruled_type: 3,
            ..Prefix::NORMAL
        },
        Prefix {
            property_block: false,
            ..Prefix::NORMAL
        },
        Prefix {
            property_flag: 2,
            property_block: false,
            ..Prefix::NORMAL
        },
    ] {
        assert_eq!(prefix.read(), None);
    }
}
