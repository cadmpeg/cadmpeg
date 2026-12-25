// SPDX-License-Identifier: Apache-2.0
//! The marked `Revolve` scope of a join, cut or intersect operation that stores the
//! Symmetric flag and no Project Axis flag.

use super::super::path_feature::exact_path_feature_construction;
use crate::test_support::{indexed_header, lp_utf16, push_marked_reference};
use cadmpeg_core::serde_erase::json;
use cadmpeg_f3d_native::records::feature::extrude::DesignExtrudeOperation;
use cadmpeg_f3d_native::records::feature::path_features::{
    DesignPathFeatureConstruction, DesignRevolveConstruction, DesignRevolveSecondSide,
    DesignRevolveTravel,
};
use cadmpeg_f3d_native::records::identity::Located;
use cadmpeg_f3d_native::records::parameters::DesignParameterOwner;
use cadmpeg_ir::scalar::PositiveAngle;
use std::f64::consts::{FRAC_PI_3, TAU};

const SCOPE: u32 = 70;
const ANGLE: u32 = 90;
const OPPOSITE: u32 = 93;
const STREAM: &str = "f3d:Design/BulkStream.dat";

#[derive(Clone, Debug)]
struct Fixture {
    marker: u8,
    zero_value: u32,
    operation: u32,
    extent_kind: u32,
    direction_kind: u8,
    solid: u8,
    symmetric: u8,
    two_sides: u8,
    angles: [f64; 2],
    extra_padding: usize,
    members: u32,
}

const CUT: Fixture = Fixture {
    marker: 1,
    zero_value: 0,
    operation: 2,
    extent_kind: 2,
    direction_kind: 0,
    solid: 1,
    symmetric: 1,
    two_sides: 0,
    angles: [FRAC_PI_3; 2],
    extra_padding: 0,
    members: 9,
};

impl Fixture {
    fn bytes(&self) -> Vec<u8> {
        let mut bytes = Vec::new();
        indexed_header(&mut bytes, *b"331", SCOPE);
        bytes.extend_from_slice(&[0; 9]);
        bytes.push(self.marker);
        bytes.extend_from_slice(&self.zero_value.to_le_bytes());
        bytes.extend_from_slice(&self.operation.to_le_bytes());
        bytes.extend_from_slice(&self.extent_kind.to_le_bytes());
        bytes.push(self.direction_kind);
        bytes.extend_from_slice(&[self.solid, self.symmetric, self.two_sides]);
        push_marked_reference(&mut bytes, OPPOSITE);
        push_marked_reference(&mut bytes, ANGLE);
        let table = (0..self.members - 2)
            .map(|ordinal| SCOPE + 1 + ordinal)
            .chain([ANGLE, OPPOSITE])
            .collect::<Vec<_>>();
        let padding = 388 + self.extra_padding - bytes.len() - 90 - 11 * table.len();
        bytes.extend(std::iter::repeat_n(0, padding));
        bytes.extend_from_slice(&u32::try_from(table.len()).unwrap().to_le_bytes());
        for record in table {
            push_marked_reference(&mut bytes, record);
        }
        bytes.extend_from_slice(&17_u32.to_le_bytes());
        lp_utf16(&mut bytes, "Revolve");
        let mut tail = [0; 78];
        tail[0..4].copy_from_slice(&2_u32.to_le_bytes());
        tail[31..35].copy_from_slice(&16_u32.to_le_bytes());
        bytes.extend_from_slice(&tail);
        indexed_header(&mut bytes, *b"258", SCOPE);
        bytes
    }

    fn decode(&self) -> Option<DesignRevolveConstruction> {
        let bytes = self.bytes();
        let records = crate::design::test_support::indexed_record_offsets_for_test(&bytes);
        let scope = super::parse_revolve_scope(&bytes, &records, SCOPE, STREAM);
        let owners = [(ANGLE, 0), (OPPOSITE, 1)].map(|(record, ordinal)| {
            json::from_value::<DesignParameterOwner>(cadmpeg_core::json!({
                "id": format!("{STREAM}:design-parameter-owner#{record}"),
                "byte_offset": record * 100,
                "frame_length": 104,
                "class_tag": "351",
                "record_index": record,
                "scope_record_index": SCOPE,
                "local_ordinal": ordinal,
                "evaluated_value": self.angles[ordinal],
                "evaluated_value_offset": record * 100 + 40,
                "parameter_record_index": record + 1,
                "owned_ordinal": 3,
                "variant": 0,
                "companion_record_index": record + 2,
            }))
            .unwrap()
        });
        match exact_path_feature_construction(&bytes, &records, &scope, &owners)? {
            DesignPathFeatureConstruction::Revolve(construction) => Some(construction),
            _ => None,
        }
    }
}

#[test]
fn a_symmetric_boolean_scope_reads_one_angle_for_both_sides() {
    let angle = PositiveAngle::new(FRAC_PI_3).unwrap();
    for (operation, solid, expected) in [
        (1, 1, DesignExtrudeOperation::Join),
        (2, 1, DesignExtrudeOperation::Cut),
        (3, 0, DesignExtrudeOperation::Intersect),
    ] {
        let fixture = Fixture {
            operation,
            solid,
            ..CUT
        };
        assert_eq!(
            fixture.decode(),
            Some(DesignRevolveConstruction {
                operation: expected,
                operation_offset: 25,
                travel: DesignRevolveTravel::Angle(angle),
                angle_record_index: ANGLE,
                angle_offset: 9040,
                opposite_angle: None,
                second_side: Some(DesignRevolveSecondSide {
                    symmetric: true,
                    angle: angle.into(),
                    angle_record_index: OPPOSITE,
                    angle_offset: 9340,
                }),
                solid: Some(solid == 1),
                reversed: false,
            })
        );
    }
}

#[test]
fn a_symmetric_boolean_full_turn_stores_a_zero_opposite_angle() {
    let turn = Fixture {
        angles: [TAU, 0.0],
        ..CUT
    }
    .decode()
    .expect("a full turn");
    assert!(turn.turns_full());
    assert_eq!(
        turn.opposite_angle,
        Some(Located {
            value: OPPOSITE,
            offset: 9340
        })
    );
}

#[test]
fn every_other_value_of_a_symmetric_boolean_scope_is_refused() {
    for fixture in [
        Fixture { marker: 0, ..CUT },
        Fixture {
            zero_value: 1,
            ..CUT
        },
        Fixture {
            operation: 4,
            ..CUT
        },
        Fixture {
            extent_kind: 1,
            ..CUT
        },
        Fixture {
            direction_kind: 1,
            ..CUT
        },
        Fixture { solid: 2, ..CUT },
        Fixture {
            symmetric: 0,
            ..CUT
        },
        Fixture {
            two_sides: 1,
            ..CUT
        },
        Fixture {
            angles: [FRAC_PI_3, 0.0],
            ..CUT
        },
        Fixture {
            angles: [FRAC_PI_3, 1.0],
            ..CUT
        },
        Fixture {
            extra_padding: 1,
            ..CUT
        },
        Fixture { members: 8, ..CUT },
    ] {
        assert_eq!(fixture.decode(), None, "{fixture:?}");
    }
}
