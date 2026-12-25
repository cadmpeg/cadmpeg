// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::layout::{
    assembly_wide_operand_path_identity_locator as identity_locator,
    assembly_wide_operand_path_locator as locator_prefix,
};
use crate::records::feature::scope::DesignScopePayloadMut;
use crate::records::identity::ReferenceRun;
use cadmpeg_core::serde_erase::json;

const SCOPE: u32 = 100;
const ROOT_TABLE: u32 = 200;
const TABLE_A: u32 = 201;
const TABLE_B: u32 = 202;
const COMPONENT: u32 = 203;
const TIMESTAMP: u32 = 204;
const LOCATOR_A: u32 = 205;
const LOCATOR_B: u32 = 208;
const TRAILER: u32 = 900;
const FIRST_CONSTRAINT: u32 = 300;
/// Records that one constraint can add, with its eight locators.
const CONSTRAINT_STRIDE: u32 = 40;
/// Records of one locator: the locator, its typed path, and the wrapper of the
/// path.
const LOCATOR_RECORDS: u32 = 3;
const PATH_TYPE: &str = "96CBEA21-17E0-4BCB-BA77-04EA87B47934";
const WRAPPER_TYPE: &str = "FF415D89-A1DB-44AC-B824-E9A772B86ED4";
/// Agreement of two points computed from the same pose chain.
const EPS_SAME_POINT: f64 = 1e-12;
const ASSET_A: u8 = 0x41;
const ASSET_B: u8 = 0x42;

#[derive(Clone, Copy)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent fixture toggles model orthogonal stream mutations"
)]
struct Variant {
    /// Whether the second operand's table also stores an entry.
    both_moved: bool,
    /// Whether the first operand's table stores an entry.
    first_moved: bool,
    /// The relation code of the first constraint.
    code: u8,
    point_rules: [u32; 2],
    /// Whether the first point's selection stores the other operand's
    /// identity.
    same_identity: bool,
    /// Whether the first operand's pose is a turn with a translation.
    turned: bool,
    /// Whether the first constraint is flipped.
    flipped: bool,
    /// Whether the table lists an extra, unrelated member.
    extra_member: bool,
    /// The operation tables and the locators of the second operand, where it
    /// is displaced.
    displaced: Option<Displaced>,
}

/// The second operand at a pose, with operation tables that name both operands
/// by occurrence number.
#[derive(Clone, Copy)]
struct Displaced {
    /// The translation along X that its group and point locators store.
    stored: f64,
    /// The identity flag of these locators.
    flag: u8,
    /// The pose that the scope gives it: a translation along X, or the
    /// identity marker for zero. The scope moves neither operand without one.
    solved: Option<f64>,
    /// Whether the table of the first operand states its pose again for the
    /// scope.
    repeated: bool,
}

const DISPLACED: Displaced = Displaced {
    stored: 5.0,
    flag: 0,
    solved: Some(2.0),
    repeated: false,
};
/// The operation that creates each occurrence.
const CREATION: u32 = 90;

const VALID: Variant = Variant {
    both_moved: false,
    first_moved: true,
    code: 5,
    point_rules: [11, 11],
    same_identity: false,
    turned: false,
    flipped: false,
    extra_member: false,
    displaced: None,
};

/// The record types of a stream, by record index: type GUID and version.
type StreamTypes = crate::design::decode::meta::StreamTypes<'static>;

/// A stream, its record types, and the members of its scope.
type Built = (Vec<u8>, StreamTypes, Vec<u32>);

struct Stream {
    bytes: Vec<u8>,
    types: StreamTypes,
}

fn put_reference(bytes: &mut [u8], at: usize, index: u32) {
    bytes[at] = 1;
    bytes[at + 1..at + 5].copy_from_slice(&index.to_le_bytes());
}

fn put_reals(bytes: &mut [u8], at: usize, values: &[f64]) {
    for (lane, value) in values.iter().enumerate() {
        bytes[at + lane * size_of::<f64>()..][..size_of::<f64>()]
            .copy_from_slice(&value.to_le_bytes());
    }
}

impl Stream {
    fn new() -> Self {
        Self {
            bytes: Vec::new(),
            types: crate::design::decode::meta::StreamTypes::default(),
        }
    }

    fn header(&mut self, index: u32, tag: [u8; 3]) {
        self.bytes.extend_from_slice(&[3, 0, 0, 0]);
        self.bytes.extend_from_slice(&tag);
        self.bytes.extend_from_slice(&index.to_le_bytes());
    }

    /// A record of `length` bytes from its header to its paired header.
    fn closed(
        &mut self,
        index: u32,
        (guid, version): (&'static str, u32),
        length: usize,
        fill: impl FnOnce(&mut [u8]),
    ) {
        let mut body = vec![0; length];
        fill(&mut body);
        self.header(index, *b"300");
        self.bytes.extend_from_slice(&body[11..]);
        self.header(index, *b"257");
        self.types.insert(u64::from(index), (guid, version));
    }

    /// A record with no paired header; the next header ends it.
    fn open(
        &mut self,
        index: u32,
        (guid, version): (&'static str, u32),
        length: usize,
        fill: impl FnOnce(&mut [u8]),
    ) {
        let mut body = vec![0; length];
        fill(&mut body);
        self.header(index, *b"301");
        self.bytes.extend_from_slice(&body[11..]);
        self.types.insert(u64::from(index), (guid, version));
    }

    /// A locator that names `table` and ends in `word`, with the pose of
    /// `displaced`. Its typed path and the wrapper of the path follow it.
    fn locator(&mut self, index: u32, table: u32, displaced: Option<Displaced>, word: u32) {
        let (length, backlink, wrapper, last) = if displaced.is_some() {
            (
                posed_locator::LEN,
                posed_locator::SCOPE_BACKLINK,
                posed_locator::WRAPPER_REFERENCE,
                posed_locator::DISCRIMINATOR,
            )
        } else {
            (
                locator::LEN,
                identity_locator::SCOPE_BACKLINK,
                identity_locator::WRAPPER_REFERENCE,
                identity_locator::DISCRIMINATOR,
            )
        };
        self.open(index, (LOCATOR_TYPE, 5), length, |bytes| {
            bytes[locator_prefix::PREFIX_WORD..][..4].copy_from_slice(&3_u32.to_le_bytes());
            put_reference(bytes, locator::OPERATION_TABLE, table);
            bytes[locator::IDENTITY_FLAG] = displaced.map_or(1, |displaced| displaced.flag);
            if let Some(displaced) = displaced {
                put_reals(
                    bytes,
                    posed_locator::TRANSFORM,
                    &translation(displaced.stored),
                );
            }
            put_reference(bytes, backlink, SCOPE);
            put_reference(bytes, wrapper, index + 2);
            bytes[last..][..4].copy_from_slice(&word.to_le_bytes());
        });
        self.open(index + 1, (PATH_TYPE, 4), 425, |bytes| bytes[21] = 1);
        self.open(index + 2, (WRAPPER_TYPE, 1), 37, |bytes| {
            bytes[22] = 1;
            put_reference(bytes, 26, index + 1);
        });
    }
}

fn translation(shift: f64) -> [f64; 16] {
    let mut matrix = [0.0; 16];
    for lane in [0, 5, 10, 15] {
        matrix[lane] = 1.0;
    }
    matrix[3] = shift;
    matrix
}

/// The pose of the other operand: 30 degrees about Z with a translation.
fn other_pose(point: [f64; 3]) -> [f64; 3] {
    let (sin, cos) = 30.0_f64.to_radians().sin_cos();
    [
        cos * point[0] - sin * point[1] + 2.0,
        sin * point[0] + cos * point[1] - 1.0,
        point[2] + 3.0,
    ]
}

/// Where the moved point lands: the other operand's point in the world, plus
/// the offset along the world normal of its face (its local Z).
fn target(other: [f64; 3], offset: f64) -> [f64; 3] {
    let origin = other_pose([0.0; 3]);
    let tilted = other_pose([0.0, 0.0, 1.0]);
    let point = other_pose(other);
    [0, 1, 2].map(|lane| point[lane] + offset * (tilted[lane] - origin[lane]))
}

/// A world pose of the moved operand that places `moved` at `target`: a turn
/// of -30 degrees about Z and the translation that completes it.
fn turned_pose(moved: [f64; 3], target: [f64; 3]) -> [f64; 16] {
    let (sin, cos) = (-30.0_f64).to_radians().sin_cos();
    let rotated = [
        cos * moved[0] - sin * moved[1],
        sin * moved[0] + cos * moved[1],
        moved[2],
    ];
    [
        cos,
        -sin,
        0.0,
        target[0] - rotated[0],
        sin,
        cos,
        0.0,
        target[1] - rotated[1],
        0.0,
        0.0,
        1.0,
        target[2] - rotated[2],
        0.0,
        0.0,
        0.0,
        1.0,
    ]
}

/// A version-four operation table that names its occurrence by `number`, with
/// one entry for each operation. A zero translation is stored as the identity
/// marker.
fn numbered_table(number: u32, entries: &[(u32, f64)]) -> Vec<u8> {
    let reference = |index: u32| {
        let mut bytes = [0; 11];
        put_reference(&mut bytes, 0, index);
        bytes
    };
    let mut table = vec![0; 11 + 4];
    table.extend_from_slice(&[0; 4 + 6 + 4 + 4]);
    table.push(3);
    table.extend_from_slice(&1_u32.to_le_bytes());
    table.extend_from_slice(&number.to_le_bytes());
    // A reference to record 2 of segment 1, then the root component.
    table.extend_from_slice(&[1, 2, 0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 0, 0, 0]);
    table.extend_from_slice(&reference(3));
    let count = u32::try_from(entries.len()).unwrap();
    table.extend_from_slice(&(count - 1).to_le_bytes());
    table.extend_from_slice(&count.to_le_bytes());
    for (operation, shift) in entries {
        table.extend_from_slice(&[1, 0]);
        table.extend_from_slice(&reference(*operation));
        table.push(u8::from(*shift == 0.0));
        if *shift != 0.0 {
            for value in translation(*shift) {
                table.extend_from_slice(&value.to_le_bytes());
            }
        }
    }
    table
}

fn pose_entry(table: &mut [u8], at: usize, scope: u32, matrix: [f64; 16]) {
    put_reference(table, at, scope);
    put_reals(table, at + 12, &matrix);
}

/// One constraint with the relation record at `base`, returned with its ten
/// table members.
fn constraint(stream: &mut Stream, base: u32, angular_form: bool, variant: Variant) -> Vec<u32> {
    let [relation, owner, group_a, group_b, selection_ga, selection_gb] =
        [0, 1, 2, 3, 4, 5].map(|lane| base + lane);
    let [point_a, point_b, selection_pa, selection_pb] = [6, 7, 8, 9].map(|lane| base + lane);
    let group_locators = [0, 1, 2, 3].map(|lane| base + 10 + lane * LOCATOR_RECORDS);
    let point_locators = [4, 5, 6, 7].map(|lane| base + 10 + lane * LOCATOR_RECORDS);
    stream.closed(owner, (OWNER_TYPE, 0), 104, |_| {});
    for (lane, locator_index) in group_locators.into_iter().chain(point_locators).enumerate() {
        let table = if lane % 2 == 0 {
            ROOT_TABLE
        } else if lane % 4 == 1 {
            TABLE_A
        } else {
            TABLE_B
        };
        let displaced = variant.displaced.filter(|_| table == TABLE_B);
        stream.locator(locator_index, table, displaced, 0);
    }
    for (selection_index, asset) in [
        (selection_ga, ASSET_A),
        (selection_gb, ASSET_B),
        (
            selection_pa,
            if variant.same_identity {
                ASSET_B
            } else {
                ASSET_A
            },
        ),
        (selection_pb, ASSET_B),
    ] {
        stream.closed(selection_index, (SELECTION_TYPE, 3), 344, |bytes| {
            bytes[selection::ASSET_LENGTH..][..4].copy_from_slice(&36_u32.to_le_bytes());
            bytes[selection::CONTEXT_LENGTH..][..4].copy_from_slice(&36_u32.to_le_bytes());
            bytes[selection::ASSET_UUID..selection::CONTEXT_LENGTH].fill(asset);
            bytes[selection::CONTEXT_UUID..selection::CONTEXT_UUID + 72].fill(asset);
        });
    }
    for (group_index, selection_index, first, second) in [
        (group_a, selection_ga, group_locators[0], group_locators[1]),
        (group_b, selection_gb, group_locators[2], group_locators[3]),
    ] {
        stream.closed(group_index, (GROUP_TYPE, 1), group::LEN, |bytes| {
            bytes[group::MEMBER_COUNT..][..4].copy_from_slice(&1_u32.to_le_bytes());
            put_reference(bytes, group::SELECTION, selection_index);
            put_reference(bytes, group::FIRST_LOCATOR, first);
            put_reference(bytes, group::SECOND_LOCATOR, second);
        });
    }
    for (point_index, selection_index, first, second, rule, position) in [
        (
            point_a,
            selection_pa,
            point_locators[0],
            point_locators[1],
            variant.point_rules[0],
            [0.5, 1.5, 2.5],
        ),
        (
            point_b,
            selection_pb,
            point_locators[2],
            point_locators[3],
            variant.point_rules[1],
            [-0.5, 0.25, 4.0],
        ),
    ] {
        stream.closed(point_index, (POINT_TYPE, 3), point::LEN, |bytes| {
            put_reals(bytes, point::POSITION, &position);
            bytes[point::REFERENCE_TYPE..][..4].copy_from_slice(&rule.to_le_bytes());
            put_reals(bytes, point::DIRECTION, &[-1.0; 3]);
            bytes[point::SELECTION_COUNT..][..4].copy_from_slice(&1_u32.to_le_bytes());
            put_reference(bytes, point::SELECTION, selection_index);
            put_reference(bytes, point::FIRST_LOCATOR, first);
            put_reference(bytes, point::SECOND_LOCATOR, second);
        });
    }
    let (kind, offsets, length) = if angular_form {
        (ANGULAR_RELATION_TYPE, ANGULAR, angular::LEN)
    } else {
        (LINEAR_RELATION_TYPE, LINEAR, linear::LEN)
    };
    stream.closed(relation, (kind, 0), length, |bytes| {
        if angular_form {
            bytes[angular::SENSE_WORD..][..4].copy_from_slice(&2_u32.to_le_bytes());
        } else {
            bytes[linear::RELATION_CODE] = variant.code;
            let word = if variant.flipped { 1_u32 } else { 2 };
            bytes[linear::FLIP_WORD..][..4].copy_from_slice(&word.to_le_bytes());
        }
        for (offset, index) in [
            (offsets.owner, owner),
            (offsets.first_point, point_a),
            (offsets.first_locator, LOCATOR_A),
            (offsets.component, COMPONENT),
            (offsets.first_group, group_a),
            (offsets.second_group, group_b),
            (offsets.second_point, point_b),
            (offsets.second_locator, LOCATOR_B),
            (offsets.timestamp_table, TIMESTAMP),
            (offsets.scope_backlink, SCOPE),
        ] {
            put_reference(bytes, offset, index);
        }
    });
    vec![
        relation,
        owner,
        group_a,
        selection_ga,
        group_b,
        selection_gb,
        point_a,
        selection_pa,
        point_b,
        selection_pb,
    ]
}

/// A stream with two constraints, a linear one and an angular one, and the
/// scope that lists their twenty records.
fn build(variant: Variant) -> Built {
    let mut stream = Stream::new();
    stream.types.insert(u64::from(SCOPE), (SCOPE_TYPE, 1));
    stream.closed(COMPONENT, (COMPONENT_TYPE, 7), 20, |_| {});
    stream.closed(TIMESTAMP, (TIMESTAMP_TYPE, 1), 20, |_| {});
    for (locator_index, table) in [(LOCATOR_A, TABLE_A), (LOCATOR_B, TABLE_B)] {
        stream.locator(locator_index, table, None, 2);
    }
    stream.open(ROOT_TABLE, (TABLE_TYPE, 4), 60, |_| {});
    if let Some(displaced) = variant.displaced {
        let mut entries = vec![(CREATION, 0.0)];
        entries.extend(displaced.repeated.then_some((SCOPE, 0.0)));
        let first = numbered_table(1, &entries);
        let mut entries = vec![(CREATION, DISPLACED.stored)];
        entries.extend(displaced.solved.map(|shift| (SCOPE, shift)));
        let second = numbered_table(2, &entries);
        for (index, table) in [(TABLE_A, first), (TABLE_B, second)] {
            stream.open(index, (TABLE_TYPE, 4), table.len(), |bytes| {
                bytes.copy_from_slice(&table);
            });
        }
    } else {
        push_plain_tables(&mut stream, variant);
    }
    let mut members = constraint(&mut stream, FIRST_CONSTRAINT, false, variant);
    members.extend(constraint(
        &mut stream,
        FIRST_CONSTRAINT + CONSTRAINT_STRIDE,
        true,
        variant,
    ));
    if variant.extra_member {
        members.push(COMPONENT);
    }
    stream.open(TRAILER, (TABLE_TYPE, 4), 20, |_| {});
    (stream.bytes, stream.types, members)
}

/// Operation tables that hold the entries of the scope at a place that the
/// table grammar does not read.
fn push_plain_tables(stream: &mut Stream, variant: Variant) {
    stream.open(TABLE_A, (TABLE_TYPE, 4), 200, |bytes| {
        if variant.first_moved {
            pose_entry(
                bytes,
                30,
                SCOPE,
                if variant.turned {
                    turned_pose([0.5, 1.5, 2.5], target([-0.5, 0.25, 4.0], 0.75))
                } else {
                    translation(1.5)
                },
            );
        }
    });
    stream.open(TABLE_B, (TABLE_TYPE, 4), 200, |bytes| {
        if variant.both_moved {
            pose_entry(bytes, 40, SCOPE, translation(-2.0));
        }
    });
}

fn scope_over(members: &[u32]) -> DesignParameterScope {
    let mut scope = DesignParameterScope::empty(
        "f3d:Design/BulkStream.dat:design-parameter-scope#100",
        DesignFeatureKind::GeometricRelationship,
        SCOPE,
    );
    scope
        .try_edit(|draft| {
            draft.byte_offset = 0;
            draft.frame_length = 600;
            draft.reference_count_offset = 9;
            draft.reference_members = ReferenceRun::unlocated(members.to_vec());
            draft.layout_fixture_in_frame();
        })
        .unwrap();
    scope
}

fn read_variant(variant: Variant) -> Option<DesignGeometricRelationship> {
    let (bytes, types, members) = build(variant);
    let records = IndexedRecordOffsets::build(&bytes);
    let scope = scope_over(&members);
    let types = types
        .into_iter()
        .collect::<crate::design::decode::meta::StreamTypes<'_>>();
    read(View::over_retained(&bytes), &records, &scope, &types)
}

#[test]
fn constraints_operands_and_moved_pose_are_read() {
    let relationship = read_variant(VALID).unwrap();
    assert_eq!(relationship.constraints.len(), 2);
    assert_eq!(
        relationship.constraints[0].form,
        DesignGeometricForm::Linear {
            code: 5,
            flipped: false
        }
    );
    assert_eq!(
        relationship.constraints[1].form,
        DesignGeometricForm::Angular { word: 2 }
    );
    let [first, second] = &relationship.constraints[0].sides;
    assert_eq!(first.point_reference_type, 11);
    assert_eq!(first.position, [0.5, 1.5, 2.5]);
    assert_eq!(second.position, [-0.5, 0.25, 4.0]);
    assert_eq!(relationship.operands[0].table, TABLE_A);
    assert_eq!(relationship.operands[1].table, TABLE_B);
    assert_eq!(relationship.operands[0].locator, LOCATOR_A);
    assert_eq!(relationship.moved_operand(), Some(0));
    let pose = relationship.operands[0].pose.unwrap();
    assert!((pose[0][3] - 1.5).abs() < f64::EPSILON);
    assert!(relationship.operands[1].pose.is_none());

    let flipped = read_variant(Variant {
        flipped: true,
        ..VALID
    })
    .unwrap();
    assert_eq!(
        flipped.constraints[0].form,
        DesignGeometricForm::Linear {
            code: 5,
            flipped: true
        }
    );
    let moved_second = read_variant(Variant {
        first_moved: false,
        both_moved: true,
        ..VALID
    })
    .unwrap();
    assert_eq!(moved_second.moved_operand(), Some(1));
}

/// The relationship of `displaced`, and the losses of its stored poses.
fn read_displaced(
    displaced: Displaced,
) -> Option<(
    DesignGeometricRelationship,
    Vec<cadmpeg_ir::report::loss::LossNote>,
)> {
    let (bytes, types, members) = build(Variant {
        displaced: Some(displaced),
        ..VALID
    });
    let records = IndexedRecordOffsets::build(&bytes);
    let scope = scope_over(&members);
    let types = types
        .into_iter()
        .collect::<crate::design::decode::meta::StreamTypes<'_>>();
    let source = View::over_retained(&bytes);
    let relationship = read(source, &records, &scope, &types)?;
    let losses = pose_losses(source, &records, &scope, &types, &relationship);
    Some((relationship, losses))
}

/// The group and point locators of a displaced operand store its pose, and the
/// locator of the relation does not.
#[test]
fn a_displaced_operand_is_read_from_locators_that_store_its_pose() {
    let (relationship, losses) = read_displaced(DISPLACED).unwrap();
    assert_eq!(
        relationship.constraints,
        read_variant(VALID).unwrap().constraints
    );
    let [first, second] = &relationship.operands;
    assert_eq!([first.table, second.table], [TABLE_A, TABLE_B]);
    assert_eq!(relationship.moved_operand(), Some(1));
    assert_eq!(second.pose.unwrap()[0], [1.0, 0.0, 0.0, 2.0]);
    assert!(losses.is_empty(), "{losses:?}");

    // The long form with the identity flag is not a locator.
    assert!(read_displaced(Displaced {
        flag: 1,
        ..DISPLACED
    })
    .is_none());
}

#[test]
fn a_scope_moves_an_operand_to_the_identity_pose_or_moves_neither_operand() {
    let (identity, _) = read_displaced(Displaced {
        solved: Some(0.0),
        ..DISPLACED
    })
    .unwrap();
    assert_eq!(identity.moved_operand(), Some(1));
    assert_eq!(identity.operands[1].pose, Some(IDENTITY_ROWS));

    let (unmoved, losses) = read_displaced(Displaced {
        solved: None,
        ..DISPLACED
    })
    .unwrap();
    assert_eq!(unmoved.moved_operand(), None);
    assert!(unmoved
        .operands
        .iter()
        .all(|operand| operand.pose.is_none()));
    assert!(losses.is_empty(), "{losses:?}");
}

/// An entry that states the pose before it again moves nothing.
#[test]
fn a_repeated_pose_in_an_operation_table_is_no_move() {
    let (moved, losses) = read_displaced(Displaced {
        repeated: true,
        ..DISPLACED
    })
    .unwrap();
    assert_eq!(moved.moved_operand(), Some(1));
    assert!(moved.operands[0].pose.is_none());
    assert!(losses.is_empty(), "{losses:?}");

    let (unmoved, losses) = read_displaced(Displaced {
        solved: Some(DISPLACED.stored),
        repeated: true,
        ..DISPLACED
    })
    .unwrap();
    assert!(unmoved
        .operands
        .iter()
        .all(|operand| operand.pose.is_none()));
    assert!(losses.is_empty(), "{losses:?}");
}

#[test]
fn a_locator_pose_that_the_operation_table_does_not_state_is_charged() {
    for solved in [DISPLACED.solved, None] {
        let (relationship, losses) = read_displaced(Displaced {
            stored: 4.0,
            solved,
            ..DISPLACED
        })
        .unwrap();
        assert_eq!(relationship.operands[1].table, TABLE_B);
        assert_eq!(
            crate::test_support::loss_codes(&losses),
            [crate::loss::F3dLossCode::AssemblyGeometricOperandPoseAssumed.kind()]
        );
    }
}

/// An occurrence number that names no record leaves the path empty.
#[test]
fn occurrence_numbers_of_a_table_name_the_records_of_its_path() {
    let table = numbered_table(2, &[(CREATION, 5.0)]);
    let mut stream = Stream::new();
    stream.open(TABLE_B, (TABLE_TYPE, 4), table.len(), |bytes| {
        bytes.copy_from_slice(&table);
    });
    let history = parse_history(&stream.bytes, TABLE_VERSION).unwrap();
    assert_eq!(history.path_numbers, [2]);
    let numbers = |number| BTreeMap::from([(1, 30_u64), (number, 50)]);
    assert_eq!(numbered_path(&history, &numbers(2)), Some(vec![50]));
    assert_eq!(numbered_path(&history, &numbers(3)), None);
}

#[test]
fn inconsistent_constraints_are_not_read() {
    for variant in [
        Variant {
            both_moved: true,
            ..VALID
        },
        Variant {
            first_moved: false,
            ..VALID
        },
        Variant { code: 4, ..VALID },
        Variant {
            same_identity: true,
            ..VALID
        },
        Variant {
            extra_member: true,
            ..VALID
        },
    ] {
        assert!(read_variant(variant).is_none());
    }
    let (bytes, mut types, members) = build(VALID);
    let records = IndexedRecordOffsets::build(&bytes);
    let scope = scope_over(&members);
    types.remove(u64::from(TIMESTAMP));
    let types = types
        .into_iter()
        .collect::<crate::design::decode::meta::StreamTypes<'_>>();
    assert!(read(View::over_retained(&bytes), &records, &scope, &types).is_none());
}

#[test]
fn payload_survives_serialization_and_rejects_an_empty_constraint_run() {
    let relationship = read_variant(VALID).unwrap();
    let (_, _, members) = build(VALID);
    let mut scope = scope_over(&members);
    let DesignScopePayloadMut::GeometricRelationship(slot) = scope.payload_mut() else {
        panic!("GeometricRelationship scope");
    };
    *slot = Some(relationship);
    let saved = json::to_value(&scope).unwrap();
    assert_eq!(
        json::from_value::<DesignParameterScope>(saved.clone()).unwrap(),
        scope
    );
    let mut malformed = saved;
    malformed["geometric_relationship"]["constraints"] = cadmpeg_core::json!([]);
    assert!(json::from_value::<DesignParameterScope>(malformed).is_err());
}

#[test]
fn moved_pose_places_the_moved_point_on_the_offset_plane_of_the_other_operand() {
    let relationship = read_variant(Variant {
        turned: true,
        ..VALID
    })
    .unwrap();
    let pose = relationship.operands[0].pose.unwrap();
    let [moved, other] = &relationship.constraints[0].sides;
    let world = |row: [f64; 4]| {
        row[0] * moved.position[0]
            + row[1] * moved.position[1]
            + row[2] * moved.position[2]
            + row[3]
    };
    let placed = [world(pose[0]), world(pose[1]), world(pose[2])];
    let expected = target(other.position, 0.75);
    for (placed, expected) in placed.into_iter().zip(expected) {
        assert!((placed - expected).abs() < EPS_SAME_POINT);
    }
}

#[test]
fn linear_assumptions_preserve_constraints_and_report_reference_pairs() {
    for (code, rules, assumed) in [
        (3, [11, 11], false),
        (5, [11, 11], false),
        (6, [5, 5], true),
        (3, [5, 11], true),
        (3, [11, 5], true),
        (5, [5, 11], true),
        (5, [11, 5], true),
        (6, [11, 5], true),
        (6, [5, 11], true),
        (6, [11, 11], true),
    ] {
        let relationship = read_variant(Variant {
            code,
            point_rules: rules,
            ..VALID
        })
        .unwrap();
        assert_eq!(
            relationship.constraints[0].form,
            DesignGeometricForm::Linear {
                code,
                flipped: false
            }
        );
        assert_eq!(
            relationship.constraints[0]
                .sides
                .each_ref()
                .map(|side| side.point_reference_type),
            rules
        );
        let losses = assumption_losses(&relationship);
        assert_eq!(losses.len(), usize::from(assumed));
        if assumed {
            assert_eq!(
                losses[0].code,
                crate::loss::F3dLossCode::AssemblyGeometricLinearAssumed.kind()
            );
        }
    }
}

#[test]
fn operand_occurrence_path_is_decoded_from_version_four_operation_tables() {
    let mut table_a = Vec::new();
    table_a.extend_from_slice(&3_u32.to_le_bytes());
    table_a.extend_from_slice(b"300");
    table_a.extend_from_slice(&u64::from(TABLE_A).to_le_bytes());
    table_a.extend_from_slice(&4_u32.to_le_bytes());
    table_a.extend_from_slice(b"Body");
    table_a.extend_from_slice(&[0_u8; 6]);
    table_a.extend_from_slice(&0_u32.to_le_bytes()); // deps
    table_a.extend_from_slice(&2_u32.to_le_bytes()); // path_count = 2
    for placement_idx in [12_u32, 34_u32] {
        table_a.push(1);
        table_a.extend_from_slice(&placement_idx.to_le_bytes());
        table_a.extend_from_slice(&[0_u8; 6]);
    }
    table_a.push(2); // PATH_ORDINAL_FIELD
    table_a.extend_from_slice(&2_u32.to_le_bytes());
    table_a.extend_from_slice(&0_u32.to_le_bytes());
    table_a.extend_from_slice(&1_u32.to_le_bytes());
    table_a.push(1);
    table_a.extend_from_slice(&ROOT_TABLE.to_le_bytes());
    table_a.extend_from_slice(&[0_u8; 6]);

    let relationship = crate::xref::operation_pose::path_record_indices(&table_a);
    assert_eq!(relationship, Some(vec![12, 34]));
}

/// The table that `LOCATOR_A` names in a stream that `write` fills.
fn table_of_locator(write: impl FnOnce(&mut Stream)) -> Option<u32> {
    let mut stream = Stream::new();
    write(&mut stream);
    stream.open(TABLE_A, (TABLE_TYPE, 4), 60, |_| {});
    let records = IndexedRecordOffsets::build(&stream.bytes);
    let reader = Reader {
        source: View::over_retained(&stream.bytes),
        records: &records,
        types: &stream.types,
    };
    reader.locator_table(LOCATOR_A)
}

#[test]
fn a_locator_ends_at_the_next_indexed_header() {
    let fill = |bytes: &mut [u8]| {
        put_reference(bytes, locator::OPERATION_TABLE, TABLE_A);
        bytes[locator::IDENTITY_FLAG] = 1;
    };
    let kind = (LOCATOR_TYPE, 5);
    assert_eq!(
        table_of_locator(|stream| stream.locator(LOCATOR_A, TABLE_A, None, 0)),
        Some(TABLE_A)
    );
    assert_eq!(
        table_of_locator(|stream| stream.closed(LOCATOR_A, kind, locator::LEN, fill)),
        Some(TABLE_A)
    );
    for length in [locator::LEN - 1, locator::LEN + 1] {
        assert_eq!(
            table_of_locator(|stream| stream.open(LOCATOR_A, kind, length, fill)),
            None
        );
    }
}
