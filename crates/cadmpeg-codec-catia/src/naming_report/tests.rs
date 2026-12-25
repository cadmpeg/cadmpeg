// SPDX-License-Identifier: Apache-2.0
use super::*;
use crate::test_support::test_naming_report::{self as synthetic, MemberRow, ResultRow};

const RESULT: [u32; 2] = [20, 30];

fn bytes(version: u8) -> Vec<u8> {
    bytes_with_ends(version, true)
}

fn bytes_with_ends(version: u8, ends_members: bool) -> Vec<u8> {
    synthetic::report_with_ends(
        version,
        &[ResultRow {
            id: 1,
            entity: 41,
            members: vec![2, 3],
            sources: RESULT.to_vec(),
            tags: vec![0x9abc],
        }],
        &[
            MemberRow {
                id: 2,
                result: 1,
                key: "0",
                sources: vec![3],
                tags: vec![0x1234, 0x5678],
            },
            MemberRow {
                id: 3,
                result: 1,
                key: "",
                sources: Vec::new(),
                tags: Vec::new(),
            },
        ],
        ends_members,
    )
}

fn read_segment(report: &[u8]) -> NamingReports {
    let data = synthetic::segment(report);
    let segment = FinjplSegment {
        range: 0..data.len(),
        type_word: 12,
        name: None,
    };
    read(&data, &[segment])
}

fn unread() -> NamingReports {
    NamingReports {
        read: Vec::new(),
        unread: 1,
    }
}

/// The fields that each version adds keep the rows closed.
#[test]
fn each_known_version_reads_the_same_rows() {
    for version in 7..=16 {
        let reports = read_segment(&bytes(version));
        assert_eq!(reports.unread, 0);
        let [report] = reports.read.as_slice() else {
            panic!("one report of version {version}");
        };
        let sources = if version < 12 {
            Vec::new()
        } else {
            RESULT.to_vec()
        };
        assert_eq!(
            report.results,
            [ReportResult {
                id: 1,
                entity: 41,
                members: vec![2, 3],
                sources,
                tags: vec![0x9abc],
            }]
        );
        assert_eq!(
            report.members[&2],
            ReportMember {
                result: 1,
                key: ReportKey::Text("0".to_owned()),
                sources: vec![3],
                tags: vec![0x1234, 0x5678],
            }
        );
        assert_eq!(report.members[&3].key, ReportKey::None);
    }
    for version in [6, 17] {
        assert_eq!(read_segment(&bytes(version)), unread());
    }
}

/// A key of one word is an integer.
#[test]
fn an_integer_key_is_no_text() {
    let member = MemberRow {
        id: 2,
        result: 1,
        key: "*84",
        sources: Vec::new(),
        tags: Vec::new(),
    };
    let result = ResultRow {
        id: 1,
        entity: 41,
        members: vec![2],
        sources: Vec::new(),
        tags: Vec::new(),
    };
    let reports = read_segment(&synthetic::report(12, &[result], &[member]));
    assert_eq!(reports.read[0].members[&2].key, ReportKey::Integer(0x84));
}

/// Some members of version 10 end without their last byte.
#[test]
fn a_member_of_version_10_can_end_after_its_tags() {
    let stored = bytes(10);
    let whole = read_segment(&stored);
    // The last row is the member without a key and without a tag.
    let mut short = stored[..stored.len() - 1].to_vec();
    let length = stored.len() - 21 - row::LEN + row::BODY_LENGTH;
    assert_eq!(short[length], 21);
    short[length] -= 1;
    assert_eq!(read_segment(&short), whole);
}

/// A segment of another type is no report.
#[test]
fn a_segment_without_a_first_result_row_is_no_report() {
    let mut other = bytes(12);
    other[11] = 9;
    let empty = synthetic::report(12, &[], &[]);
    for segment in [other, empty[..2].to_vec(), Vec::new()] {
        assert_eq!(read_segment(&segment), NamingReports::default());
    }
}

#[test]
fn only_versions_9_and_10_leave_out_the_last_byte_of_a_member() {
    for version in 9..=16 {
        let read = read_segment(&bytes_with_ends(version, false));
        if version <= 10 {
            assert_eq!(read, read_segment(&bytes(version)), "version {version}");
        } else {
            assert_eq!(read, unread(), "version {version}");
        }
    }
}

/// A row that does not end at its stored length refuses the report, and so
/// does a truncated one.
#[test]
fn a_row_that_does_not_close_refuses_the_report() {
    let whole = bytes(12);
    let length = 11 + row::BODY_LENGTH;
    let mut longer = whole.clone();
    longer[length] += 1;
    let mut shorter = whole.clone();
    shorter[length] -= 1;
    for report in [longer, shorter, whole[..whole.len() - 1].to_vec()] {
        assert_eq!(read_segment(&report), unread());
    }
}

#[test]
fn a_repeated_member_identity_refuses_the_report() {
    let member = || MemberRow {
        id: 2,
        result: 1,
        key: "",
        sources: Vec::new(),
        tags: Vec::new(),
    };
    let result = ResultRow {
        id: 1,
        entity: 41,
        members: vec![2],
        sources: Vec::new(),
        tags: Vec::new(),
    };
    let report = synthetic::report(12, &[result], &[member(), member()]);
    assert_eq!(read_segment(&report), unread());
}

/// Version 10 stores a two-byte member count; version 11 stores four bytes.
#[test]
fn version_11_counts_result_members_with_four_bytes() {
    let v10 = bytes(10);
    assert_eq!(read_segment(&v10).read.len(), 1);
    let v11 = bytes(11);
    assert_eq!(read_segment(&v11).read.len(), 1);
    let mut v11_short = v11.clone();
    let count_at = 11 + row::LEN + result_body::LEN + 1;
    v11_short.drain(count_at + 2..count_at + 4);
    v11_short[11 + row::BODY_LENGTH] -= 2;
    assert_eq!(read_segment(&v11_short), unread());
}

/// A key with a count and that many four-byte integers keeps the tuple.
#[test]
fn a_number_tuple_key_keeps_its_values() {
    let mut report = synthetic::report(
        12,
        &[ResultRow {
            id: 1,
            entity: 41,
            members: vec![2],
            sources: Vec::new(),
            tags: Vec::new(),
        }],
        &[MemberRow {
            id: 2,
            result: 1,
            key: "",
            sources: Vec::new(),
            tags: Vec::new(),
        }],
    );
    let at = report
        .windows(7)
        .position(|window| window == [0, 0, 0, 4, 0, 5, 0])
        .expect("empty key before integer second key")
        + 1;
    let mut tuple = vec![12, 0];
    for word in [2_u32, 1, 7] {
        tuple.extend(word.to_le_bytes());
    }
    report.splice(at..at + 2, tuple);
    let member_len_at = report
        .windows(6)
        .position(|window| window == [3, 0, 2, 0, 0, 0])
        .expect("member row header")
        + row::BODY_LENGTH;
    let new_len =
        u32::from_le_bytes(report[member_len_at..member_len_at + 4].try_into().unwrap()) + 12;
    report[member_len_at..member_len_at + 4].copy_from_slice(&new_len.to_le_bytes());
    let reports = read_segment(&report);
    assert_eq!(reports.unread, 0);
    assert_eq!(
        reports.read[0].members[&2].key,
        ReportKey::Numbers(vec![1, 7])
    );
    assert_eq!(reports.read[0].members[&2].key.text(), None);
}
