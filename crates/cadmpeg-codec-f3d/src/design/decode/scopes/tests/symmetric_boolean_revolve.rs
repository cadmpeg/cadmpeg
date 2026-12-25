// SPDX-License-Identifier: Apache-2.0
//! The unmarked `Revolve` scope of a join, cut or intersect operation that
//! stores the Symmetric flag.

use super::super::path_feature::{
    exact_path_feature_construction, referenced_revolve_reference_loss,
};
use crate::design::decode::parameters::parse_parameter_owner;
use crate::records::feature::extrude::DesignExtrudeOperation;
use crate::records::feature::path_features::{
    DesignPathFeatureConstruction, DesignRevolveConstruction, DesignRevolveTravel,
};
use crate::test_support::{indexed_header, lp_utf16, push_reference_u64};
use cadmpeg_ir::report::loss::LossNote;
use std::f64::consts::{FRAC_PI_2, PI};

const SCOPE: u32 = 526;
const ANGLE: u32 = 561;
const OPPOSITE: u32 = 564;
const START_RECORD: u64 = 566;
const SECOND_REFERENCE: u64 = 56;
const STREAM: &str = "Design/BulkStream.dat";

#[derive(Clone)]
struct Fixture {
    zero_run: u8,
    operation: u32,
    extent_kind: u32,
    direction_kind: u8,
    project_axis: u8,
    solid: u8,
    symmetric: u8,
    two_sides: u8,
    angles: [f64; 2],
    label: &'static str,
    second_reference: Option<u64>,
    /// References of the ordered table, in ascending record index.
    table: Vec<u32>,
}

impl Fixture {
    fn new() -> Self {
        Self {
            zero_run: 0,
            operation: 2,
            extent_kind: 2,
            direction_kind: 0,
            project_axis: 0,
            solid: 1,
            symmetric: 1,
            two_sides: 0,
            angles: [PI; 2],
            label: "RootCut",
            second_reference: Some(SECOND_REFERENCE),
            table: vec![527, 530, 534, 543, 547, 556, ANGLE, OPPOSITE, 566],
        }
    }

    fn bytes(&self) -> Vec<u8> {
        let mut bytes = Vec::new();
        indexed_header(&mut bytes, *b"331", SCOPE);
        bytes.extend_from_slice(&[0; 9]);
        bytes.push(self.zero_run);
        bytes.extend_from_slice(&self.operation.to_le_bytes());
        bytes.extend_from_slice(&self.extent_kind.to_le_bytes());
        bytes.extend_from_slice(&[
            self.direction_kind,
            self.project_axis,
            self.solid,
            self.symmetric,
            self.two_sides,
        ]);
        push_reference_u64(&mut bytes, u64::from(OPPOSITE));
        push_reference_u64(&mut bytes, u64::from(ANGLE));
        // The axis group, a null slot, the start record and a null slot.
        push_reference_u64(&mut bytes, 547);
        bytes.push(0);
        push_reference_u64(&mut bytes, START_RECORD);
        bytes.push(0);
        // The counted profile group and the counted body group.
        bytes.extend_from_slice(&1u32.to_le_bytes());
        push_reference_u64(&mut bytes, 534);
        bytes.extend_from_slice(&[0; 12]);
        bytes.extend_from_slice(&1u32.to_le_bytes());
        push_reference_u64(&mut bytes, 527);
        lp_utf16(&mut bytes, "00000000-0000-0000-0000-000000000000");
        bytes.extend_from_slice(&[0; 3]);
        bytes.extend_from_slice(&u32::try_from(self.table.len()).unwrap().to_le_bytes());
        for record in &self.table {
            push_reference_u64(&mut bytes, u64::from(*record));
        }
        bytes.extend_from_slice(&6u32.to_le_bytes());
        lp_utf16(&mut bytes, "Revolve");
        self.tail(&mut bytes);
        indexed_header(&mut bytes, *b"262", SCOPE);
        bytes
    }

    fn tail(&self, bytes: &mut Vec<u8>) {
        bytes.extend_from_slice(&1u32.to_le_bytes());
        bytes.extend_from_slice(&[0; 4]);
        lp_utf16(bytes, self.label);
        bytes.extend_from_slice(&[0; 7]);
        push_reference_u64(bytes, 571);
        match self.second_reference {
            Some(target) => push_reference_u64(bytes, target),
            None => bytes.push(0),
        }
        bytes.extend_from_slice(&5u32.to_le_bytes());
        bytes.extend_from_slice(&260u32.to_le_bytes());
        bytes.extend_from_slice(&0.0015f64.to_le_bytes());
        bytes.extend_from_slice(&260u32.to_le_bytes());
        push_reference_u64(bytes, 570);
        bytes.extend_from_slice(&[1, 0, 0]);
        push_reference_u64(bytes, 569);
        bytes.extend_from_slice(&[0; 2]);
    }

    fn decode(&self) -> Option<(DesignRevolveConstruction, Option<LossNote>)> {
        let bytes = self.bytes();
        let records = crate::design::test_support::indexed_record_offsets_for_test(&bytes);
        let scope = super::parse_revolve_scope(&bytes, &records, SCOPE, &format!("f3d:{STREAM}"));
        let owners = [
            angle_owner(ANGLE, 0, self.angles[0]),
            angle_owner(OPPOSITE, 1, self.angles[1]),
        ];
        let construction = exact_path_feature_construction(&bytes, &records, &scope, &owners)?;
        let DesignPathFeatureConstruction::Revolve(construction) = construction else {
            return None;
        };
        let loss = referenced_revolve_reference_loss(&bytes, &scope, &construction);
        Some((construction, loss))
    }
}

/// The 104-byte owner frame of the angle at `local_ordinal`.
fn angle_owner(
    record: u32,
    local_ordinal: u32,
    angle: f64,
) -> crate::records::parameters::DesignParameterOwner {
    let mut bytes = Vec::new();
    indexed_header(&mut bytes, *b"266", record);
    bytes.extend_from_slice(&[0; 8]);
    bytes.extend_from_slice(&[1, 1, 0, 0, 0]);
    push_reference_u64(&mut bytes, u64::from(SCOPE));
    bytes.extend_from_slice(&local_ordinal.to_le_bytes());
    bytes.push(0);
    bytes.extend_from_slice(&angle.to_le_bytes());
    push_reference_u64(&mut bytes, u64::from(record - 1));
    bytes.extend_from_slice(&u64::from(3 + local_ordinal).to_le_bytes());
    push_reference_u64(&mut bytes, u64::from(SCOPE));
    bytes.extend_from_slice(&[1, 0, 0]);
    push_reference_u64(&mut bytes, u64::from(record + 1));
    bytes.push(0);
    push_reference_u64(&mut bytes, u64::from(SCOPE));
    parse_parameter_owner(&bytes)
        .expect("an angle owner")
        .into_record(STREAM, 0)
        .expect("a located owner")
}

fn symmetric(operation: DesignExtrudeOperation, angle: f64) -> DesignRevolveConstruction {
    use cadmpeg_ir::scalar::{NonZeroAngle, PositiveAngle};
    DesignRevolveConstruction {
        operation,
        operation_offset: 21,
        travel: DesignRevolveTravel::Angle(PositiveAngle::new(angle).unwrap()),
        angle_record_index: ANGLE,
        angle_offset: 40,
        opposite_angle: None,
        second_side: Some(
            crate::records::feature::path_features::DesignRevolveSecondSide {
                symmetric: true,
                angle: NonZeroAngle::new(angle).unwrap(),
                angle_record_index: OPPOSITE,
                angle_offset: 40,
            },
        ),
        solid: Some(true),
        reversed: false,
    }
}

/// f3d.md §3.1: the 400-byte frame stores the angle of each side, so an angle
/// of 180 degrees makes a full turn.
#[test]
fn a_symmetric_cut_reads_the_angle_of_each_side() {
    let fixture = Fixture::new();
    // The family name and the label take 14 bytes each, and the paired header 11.
    assert_eq!(fixture.bytes().len(), 400 + 14 + 14 + 11);
    let cut = symmetric(DesignExtrudeOperation::Cut, PI);
    assert_eq!(fixture.decode(), Some((cut, None)));
    let unlabeled = Fixture {
        label: "",
        ..Fixture::new()
    };
    assert_eq!(unlabeled.decode(), Some((cut, None)));
}

#[test]
fn a_symmetric_boolean_reads_each_operation_and_flag() {
    for (operation, expected) in [
        (1, DesignExtrudeOperation::Join),
        (2, DesignExtrudeOperation::Cut),
        (3, DesignExtrudeOperation::Intersect),
    ] {
        for (project_axis, solid) in [(0, true), (1, false)] {
            let fixture = Fixture {
                operation,
                project_axis,
                solid: u8::from(solid),
                angles: [FRAC_PI_2; 2],
                ..Fixture::new()
            };
            let construction = DesignRevolveConstruction {
                solid: Some(solid),
                ..symmetric(expected, FRAC_PI_2)
            };
            assert_eq!(fixture.decode(), Some((construction, None)));
        }
    }
}

/// DR-657: a null byte in place of the second tail reference makes the frame
/// ten bytes shorter.
#[test]
fn a_symmetric_frame_without_a_second_tail_reference_is_assumed() {
    let fixture = Fixture {
        label: "",
        second_reference: None,
        ..Fixture::new()
    };
    assert_eq!(fixture.bytes().len(), 390 + 14 + 11);
    let (construction, loss) = fixture.decode().expect("the 390-byte frame");
    assert_eq!(construction, symmetric(DesignExtrudeOperation::Cut, PI));
    let loss = loss.expect("the assumed frame");
    assert_eq!(
        loss.code,
        crate::loss::F3dLossCode::FeatureRevolveLayoutAssumed.kind()
    );
    assert!(loss.message.contains("390-byte"), "{loss:?}");
}

#[test]
fn an_unmarked_two_angle_frame_refuses_other_fields() {
    let base = Fixture::new();
    let mut short_table = base.table.clone();
    short_table.remove(0);
    let cases = [
        (
            "zero run",
            Fixture {
                zero_run: 1,
                ..base.clone()
            },
        ),
        (
            "new body",
            Fixture {
                operation: 4,
                ..base.clone()
            },
        ),
        (
            "extent kind",
            Fixture {
                extent_kind: 1,
                ..base.clone()
            },
        ),
        (
            "direction kind",
            Fixture {
                direction_kind: 1,
                ..base.clone()
            },
        ),
        (
            "project axis",
            Fixture {
                project_axis: 2,
                ..base.clone()
            },
        ),
        (
            "solid",
            Fixture {
                solid: 2,
                ..base.clone()
            },
        ),
        (
            "no flag",
            Fixture {
                symmetric: 0,
                ..base.clone()
            },
        ),
        (
            "both flags",
            Fixture {
                two_sides: 1,
                ..base.clone()
            },
        ),
        (
            "two sides",
            Fixture {
                symmetric: 0,
                two_sides: 1,
                ..base.clone()
            },
        ),
        (
            "two angles",
            Fixture {
                angles: [PI, FRAC_PI_2],
                ..base.clone()
            },
        ),
        (
            "eight references",
            Fixture {
                table: short_table,
                ..base.clone()
            },
        ),
        (
            "an ordered tail reference",
            Fixture {
                second_reference: Some(START_RECORD),
                ..base
            },
        ),
    ];
    for (name, fixture) in cases {
        assert_eq!(fixture.decode(), None, "{name}");
    }
}
