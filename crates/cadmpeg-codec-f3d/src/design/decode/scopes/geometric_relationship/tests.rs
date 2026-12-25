// SPDX-License-Identifier: Apache-2.0

use super::*;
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
const LOCATOR_B: u32 = 206;
const TRAILER: u32 = 900;
/// Distance from a locator's record index to that of its path record.
const LOCATOR_PATH_STRIDE: u32 = 1000;
const FIRST_CONSTRAINT: u32 = 300;
/// Records that one constraint adds, with its eight locators.
const CONSTRAINT_STRIDE: u32 = 20;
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
}
const VALID: Variant = Variant {
    both_moved: false,
    first_moved: true,
    code: 5,
    point_rules: [11, 11],
    same_identity: false,
    turned: false,
    flipped: false,
    extra_member: false,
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

    /// An operand locator and the path record that ends it.
    fn locator(&mut self, index: u32, table: u32) {
        self.open(index, (LOCATOR_TYPE, 5), locator::LEN, |bytes| {
            put_reference(bytes, locator::OPERATION_TABLE, table);
            bytes[locator::IDENTITY_FLAG] = 1;
        });
        self.header(index + LOCATOR_PATH_STRIDE, *b"302");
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
    let group_locators = [10, 11, 12, 13].map(|lane| base + lane);
    let point_locators = [14, 15, 16, 17].map(|lane| base + lane);
    stream.closed(owner, (OWNER_TYPE, 0), 104, |_| {});
    for (lane, locator_index) in group_locators.into_iter().chain(point_locators).enumerate() {
        let table = if lane % 2 == 0 {
            ROOT_TABLE
        } else if lane % 4 == 1 {
            TABLE_A
        } else {
            TABLE_B
        };
        stream.locator(locator_index, table);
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
        if !angular_form {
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
        stream.locator(locator_index, table);
    }
    stream.open(ROOT_TABLE, (TABLE_TYPE, 4), 60, |_| {});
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
        table_of_locator(|stream| stream.locator(LOCATOR_A, TABLE_A)),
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
