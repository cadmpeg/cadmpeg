// SPDX-License-Identifier: Apache-2.0
use super::super::scope_tables::{RESULT_COMPANION_TYPE, SCOPE_MEMBER_TYPE};
use super::*;
use crate::test_support::streams_fixture::design_metastream_with_records;
use crate::test_support::zip_fixture::f3d_with_smbh_and_instance_properties_and_design_with_metastream;
use crate::test_support::{indexed_header, with_decode_policy};
use cadmpeg_core::decode::DecodePolicy;

const GROUP: u64 = 40;
const STEP: u64 = 41;
const CARRIER: u64 = 42;
const COMPANION: u64 = 43;
const LOCATOR: u64 = 44;
const MATRIX: [f64; 16] = [
    1.0, 0.0, 0.0, 2.5, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
];

/// One group and its step in the order of `f3d.md`, "The new-component group".
#[derive(Clone)]
struct Stored {
    /// The registered versions of the scope-member type.
    versions: &'static [u32],
    group_flag: u8,
    rows: Vec<(u64, Option<[f64; 16]>)>,
    member_byte: Option<u8>,
    step_flags: [u8; 2],
    step_owner: u64,
    /// The inline type GUID of the companion reference.
    companion_type: &'static str,
    /// Whether the references of the group and of the step store a type GUID.
    inline: [bool; 2],
    /// The `u32` after a group flag of one.
    flag_word: u32,
    /// The bytes after the group reference of the step.
    step_end: &'static [u8],
    /// Whether a later row of the type table registers the locator, the step
    /// and the carrier again.
    repeated: bool,
}

impl Default for Stored {
    fn default() -> Self {
        Self {
            versions: &[2],
            group_flag: 0,
            rows: Vec::new(),
            member_byte: Some(1),
            step_flags: [0, 0],
            step_owner: GROUP,
            companion_type: RESULT_COMPANION_TYPE,
            inline: [false; 2],
            flag_word: 0,
            step_end: &[],
            repeated: false,
        }
    }
}

/// A local reference to `record`, with the type `guid` where `inline` is set.
fn reference(out: &mut Vec<u8>, record: u64, guid: &str, inline: bool) {
    out.push(1);
    out.extend(record.to_le_bytes());
    if inline {
        out.extend(36_u32.to_le_bytes());
        out.extend(guid.as_bytes());
    }
    out.extend([0; 2]);
}

impl Stored {
    fn read(&self) -> (Vec<DesignNewComponent>, Vec<LossNote>) {
        self.read_within(&DecodePolicy::service())
    }

    fn read_within(&self, policy: &DecodePolicy) -> (Vec<DesignNewComponent>, Vec<LossNote>) {
        let mut bulk = Vec::new();
        let [group, step] = self.inline;
        let mut records = vec![(GROUP, 0)];
        indexed_header(&mut bulk, *b"256", 40);
        bulk.extend([0; 9]);
        bulk.push(self.group_flag);
        if self.group_flag == 1 {
            bulk.extend(self.flag_word.to_le_bytes());
        }
        bulk.extend(u32::try_from(self.rows.len()).unwrap().to_le_bytes());
        for (locator, matrix) in &self.rows {
            reference(&mut bulk, *locator, OPERAND_PATH_LOCATOR_TYPE_GUID, group);
            bulk.push(u8::from(matrix.is_none()));
            for value in matrix.iter().flatten() {
                bulk.extend(value.to_le_bytes());
            }
        }
        reference(&mut bulk, STEP, DERIVED_INSTANCE_RELATION_TYPE_GUID, group);
        bulk.extend([0; 7]);
        records.push((STEP, u64::try_from(bulk.len()).unwrap()));
        indexed_header(&mut bulk, *b"257", 41);
        bulk.extend([0; 10]);
        reference(&mut bulk, CARRIER, OCCURRENCE_PLACEMENT_TYPE_GUID, step);
        bulk.extend(self.member_byte);
        bulk.extend(self.step_flags);
        reference(&mut bulk, COMPANION, self.companion_type, step);
        bulk.push(0);
        reference(&mut bulk, self.step_owner, GROUP_TYPE, step);
        bulk.extend(self.step_end);
        records.push((CARRIER, u64::try_from(bulk.len()).unwrap()));
        indexed_header(&mut bulk, *b"258", 42);
        let mut types: Vec<(&str, &str, u32, &str, &[u64])> = vec![
            (GROUP_TYPE, GROUP_BASE, 2, "Fusion", &[GROUP]),
            (
                DERIVED_INSTANCE_RELATION_TYPE_GUID,
                STEP_BASE,
                0,
                "Fusion",
                &[STEP],
            ),
            (OCCURRENCE_PLACEMENT_TYPE_GUID, "", 1, "Fusion", &[CARRIER]),
            (RESULT_COMPANION_TYPE, "", 1, "Fusion", &[COMPANION]),
            (OPERAND_PATH_LOCATOR_TYPE_GUID, "", 1, "Fusion", &[LOCATOR]),
        ];
        for version in self.versions {
            types.push((SCOPE_MEMBER_TYPE, "", *version, "Fusion", &[]));
        }
        if self.repeated {
            types.push((GROUP_BASE, "", 1, "Fusion", &[STEP, CARRIER, LOCATOR]));
        }
        let archive = f3d_with_smbh_and_instance_properties_and_design_with_metastream(
            &[],
            &[],
            &bulk,
            &design_metastream_with_records(&types, &records),
        );
        crate::test_support::zip_fixture::with_scan(&archive, |scan| {
            let mut losses = Vec::new();
            let groups = with_decode_policy(policy, |ctx| decode(ctx, scan, &mut losses)).unwrap();
            (groups, losses)
        })
    }

    /// The one group, and its one loss as its code and text.
    fn one(&self) -> (DesignNewComponent, Option<(String, String)>) {
        let (mut groups, losses) = self.read();
        assert_eq!(groups.len(), 1);
        assert!(losses.len() < 2);
        let loss = losses.first();
        (
            groups.remove(0),
            loss.map(|loss| (loss.code.local_code().to_owned(), loss.message.clone())),
        )
    }
}

#[test]
fn version_2_of_the_scope_member_type_states_the_byte_of_a_creation_step() {
    for (versions, member_byte, assumed) in [
        (&[2][..], Some(1), false),
        (&[1], None, false),
        (&[2], None, true),
        (&[], None, true),
        (&[1, 2], None, true),
        (&[1], Some(1), true),
        (&[], Some(1), true),
        (&[1, 2], Some(1), true),
    ] {
        let (group, loss) = Stored {
            versions,
            member_byte,
            ..Stored::default()
        }
        .one();
        assert_eq!(group.occurrence_record_index, 42);
        assert!(!group.no_result && !group.rolled_back);
        assert_eq!(loss.is_some(), assumed, "{versions:?} {member_byte:?}");
        if let Some((code, text)) = loss {
            assert_eq!(code, "history.new-component-step-flag-assumed");
            assert!(text.contains("the byte of value 1"));
        }
    }
    let other = Stored {
        member_byte: Some(2),
        ..Stored::default()
    };
    assert!(other.read().0.is_empty());
}

#[test]
fn a_step_keeps_its_flags_in_both_versions() {
    for (versions, member_byte) in [(&[1][..], None), (&[2][..], Some(1))] {
        for step_flags in [[1, 0], [0, 1], [1, 1]] {
            let (group, loss) = Stored {
                versions,
                member_byte,
                step_flags,
                ..Stored::default()
            }
            .one();
            assert_eq!(
                [group.no_result, group.rolled_back],
                step_flags.map(|flag| flag == 1)
            );
            let (code, text) = loss.unwrap();
            assert_eq!(code, "history.new-component-step-flag-assumed");
            assert!(text.contains("the no-result flag or the rolled-back flag"));
        }
    }
    let other = Stored {
        step_flags: [0, 2],
        ..Stored::default()
    };
    assert!(other.read().0.is_empty());
}

#[test]
fn a_group_keeps_its_rows_before_the_step_reference() {
    for group_flag in [0, 1] {
        let plain = Stored {
            group_flag,
            ..Stored::default()
        };
        let (group, loss) = plain.one();
        assert!(group.rows.is_empty() && loss.is_none());
        let (group, loss) = Stored {
            rows: vec![(LOCATOR, Some(MATRIX)), (LOCATOR, None)],
            ..plain
        }
        .one();
        let rows = group
            .rows
            .iter()
            .map(|row| {
                (
                    row.locator_record_index,
                    row.matrix.map(|matrix| matrix.map(f64::from)),
                )
            })
            .collect::<Vec<_>>();
        assert_eq!(rows, [(44, Some(MATRIX)), (44, None)]);
        assert_eq!(group.step_record_index, 41);
        let (code, text) = loss.unwrap();
        assert_eq!(code, "history.new-component-form-assumed");
        assert!(text.contains("store rows"));
    }
}

#[test]
fn a_budget_that_refuses_the_rows_leaves_the_group_unread() {
    let mut policy = DecodePolicy::service();
    policy.limits.max_retained_bytes = 0;
    let plain = Stored::default();
    assert_eq!(plain.read_within(&policy).0.len(), 1);
    let rows = Stored {
        rows: vec![(LOCATOR, None)],
        ..plain
    };
    assert_eq!(rows.read().0.len(), 1);
    for refused in [
        rows,
        Stored {
            inline: [false, true],
            ..Stored::default()
        },
    ] {
        let (groups, losses) = refused.read_within(&policy);
        assert!(groups.is_empty());
        assert_eq!(losses.len(), 1);
        assert_eq!(losses[0].code.local_code(), "history.new-component-unread");
    }
}

#[test]
fn a_record_that_two_type_rows_register_keeps_both_types() {
    let (group, loss) = Stored {
        repeated: true,
        rows: vec![(LOCATOR, None)],
        ..Stored::default()
    }
    .one();
    assert_eq!(
        (group.step_record_index, group.occurrence_record_index),
        (41, 42)
    );
    assert_eq!(loss.unwrap().0, "history.new-component-form-assumed");
}

#[test]
fn an_inline_type_guid_moves_the_rest_of_the_group_and_the_step() {
    for inline in [[true, false], [false, true], [true, true]] {
        let (group, loss) = Stored {
            inline,
            ..Stored::default()
        }
        .one();
        assert_eq!(
            (group.step_record_index, group.occurrence_record_index),
            (41, 42)
        );
        let (code, text) = loss.unwrap();
        assert_eq!(code, "history.new-component-form-assumed");
        assert!(text.contains("inline type GUID"));
    }
}

#[test]
fn a_group_is_read_only_when_each_part_has_its_form() {
    let mut nonfinite = MATRIX;
    nonfinite[3] = f64::NAN;
    for stored in [
        Stored {
            group_flag: 2,
            ..Stored::default()
        },
        Stored {
            group_flag: 1,
            flag_word: 1,
            ..Stored::default()
        },
        Stored {
            step_end: &[0],
            ..Stored::default()
        },
        Stored {
            companion_type: OPERAND_PATH_LOCATOR_TYPE_GUID,
            inline: [false, true],
            ..Stored::default()
        },
        Stored {
            rows: vec![(COMPANION, None)],
            ..Stored::default()
        },
        Stored {
            rows: vec![(LOCATOR, Some(nonfinite))],
            ..Stored::default()
        },
        Stored {
            step_owner: CARRIER,
            ..Stored::default()
        },
    ] {
        let (groups, losses) = stored.read();
        assert!(groups.is_empty() && losses.is_empty());
    }
}
