// SPDX-License-Identifier: Apache-2.0
//! The results of bodies over synthetic naming reports (`catia.md` §7.7).

use std::collections::HashSet;

use cadmpeg_core::decode::test_support::work_charged;
use cadmpeg_ir::examples::unit_cube;

use super::{body_tags, results, MAX_TAG_READS_PER_LISTED_ITEM};
use crate::assemble::cgm_source;
use crate::naming_report::{NamingReport, ReportKey, ReportMember, ReportResult};

/// A report whose results have one member for each listed tag.
fn report(listed: &[(u32, &[u32])]) -> NamingReport {
    let mut report = NamingReport {
        results: Vec::new(),
        members: std::collections::HashMap::new(),
    };
    for (id, (entity, tags)) in (1..).zip(listed) {
        let members = tags.iter().map(|tag| id * 100 + tag).collect::<Vec<_>>();
        for (member, tag) in members.iter().zip(*tags) {
            report.members.insert(
                *member,
                ReportMember {
                    result: id,
                    key: ReportKey::None,
                    sources: Vec::new(),
                    tags: vec![*tag],
                },
            );
        }
        report.results.push(ReportResult {
            id,
            entity: *entity,
            members,
            sources: Vec::new(),
            tags: Vec::new(),
        });
    }
    report
}

/// A body is the last result that lists all its tags. A result with a part of
/// them is another state.
#[test]
fn a_body_is_the_last_result_with_all_its_tags() {
    let bodies = [
        HashSet::from([1, 2, 3]),
        HashSet::from([7]),
        HashSet::from([8, 9]),
        HashSet::new(),
    ];
    let reports = [report(&[
        (40, &[1, 2, 3]),
        (41, &[1, 2, 3, 4]),
        (42, &[1, 2]),
        (43, &[7, 8]),
    ])];
    assert_eq!(results(&reports, &bodies), [Some(41), Some(43), None, None]);
}

/// The tag of a face is that of its carrier or its own. A body with an
/// untagged face has no tags.
#[test]
fn a_body_has_the_tags_of_all_its_faces() {
    let mut cube = unit_cube().expect("cube");
    for (tag, surface) in (0x10..).zip(&mut cube.geometry.surfaces) {
        let kind = if tag % 2 == 0 { "carrier" } else { "face" };
        surface.source_object = Some(cgm_source(kind, tag).expect("source object"));
    }
    assert_eq!(body_tags(&cube.geometry), [(0x10..0x16).collect()]);
    cube.geometry.surfaces[0].source_object = None;
    assert_eq!(body_tags(&cube.geometry), [HashSet::new()]);
}

/// A member that a result lists many times is read one time for it, and the
/// results that share a member have a common bound.
#[test]
fn shared_members_have_a_common_bound() {
    const TAGS: u32 = 1 << 12;
    let shared = |results: u32, listed: usize| {
        let mut report = report(&[(40, &[1])]);
        let tags = (1..=TAGS).collect::<Vec<_>>();
        report.members.get_mut(&101).expect("the member").tags = tags;
        report.results = (0..results)
            .map(|entity| ReportResult {
                id: entity + 1,
                entity: 40 + entity,
                members: vec![101; listed],
                sources: Vec::new(),
                tags: Vec::new(),
            })
            .collect();
        report
    };
    let whole = [(1..=TAGS).collect::<HashSet<_>>()];
    let (found, work) = work_charged(|| results(&[shared(2, 1 << 12)], &whole));
    assert_eq!(found, [Some(41)]);
    assert_eq!(work, u64::from(TAGS));

    // No result has the tag past the last one.
    let more = [(1..=TAGS + 1).collect::<HashSet<_>>()];
    let (found, work) = work_charged(|| results(&[shared(1 << 12, 1)], &more));
    assert_eq!(found, [None]);
    let items = usize::try_from(TAGS).expect("few tags") + (1 << 12);
    let limit = u64::try_from(items * MAX_TAG_READS_PER_LISTED_ITEM).expect("a small limit");
    assert!(work <= limit, "{work} tag reads");
}
