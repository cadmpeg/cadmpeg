// SPDX-License-Identifier: Apache-2.0
use crate::test_support::decode;

#[test]
fn family_replacement_entries_keep_occurrences_with_an_assumption_note() {
    use crate::test_support::{
        family_document, family_info, member_table_with_replacements, MemberSpec, OccurrenceSpec,
        RecordSpec, SiteSpec,
    };

    let records = [RecordSpec {
        name: "alpha",
        excluded: &[21],
        listed: &[20, 21],
        word: 3,
    }];
    let table = member_table_with_replacements(&records, &[[20, 51, 52]]);
    let members = [MemberSpec {
        name: "alpha",
        listed: &[20, 21],
        occurrences: [20, 21]
            .into_iter()
            .map(|id| OccurrenceSpec::at_identity(id, 10))
            .collect(),
    }];
    let result = decode(family_document(
        family_info("alpha"),
        Some(table),
        &members,
        &[SiteSpec {
            id: 10,
            links: Some(["C:\\x\\a.par", "a.par"]),
            long: [None; 2],
        }],
    ));
    let losses = &result.report().losses;
    assert!(!losses
        .iter()
        .any(|loss| loss.code.local_code() == "family.member-unread"));
    assert_eq!(
        losses
            .iter()
            .filter(|loss| loss.code.local_code() == "family.replacement-assumed")
            .count(),
        1
    );
    let occurrences = &result.ir().model.occurrences;
    assert_eq!(occurrences.len(), 2);
    let suppressed: Vec<_> = occurrences
        .iter()
        .map(|occurrence| occurrence.suppressed)
        .collect();
    assert_eq!(suppressed, [None, Some(true)]);
}

#[test]
fn family_bodies_and_their_display_state_come_from_the_member_storage() {
    use crate::test_support::{
        body_entry, family_document_with_streams, family_info, role_partition_with_identifier,
        MemberSpec,
    };

    let partition =
        role_partition_with_identifier("MONIKER/BODY_ID_ATTRIB", "SE 7.0.0.1 Type96", Some(8.0));
    let members = [MemberSpec {
        name: "alpha",
        listed: &[],
        occurrences: Vec::new(),
    }];
    let result = decode(family_document_with_streams(
        family_info("alpha"),
        None,
        &members,
        &[],
        vec![
            ("alpha/PARASOLID/STREAM0.P_B".to_owned(), partition),
            (
                "alpha/PartsLiteData".to_owned(),
                body_entry(0x0030_0003, 2, 8, "Body_B"),
            ),
        ],
    ));
    let bodies = &result.ir().geometry.bodies;
    assert_eq!(bodies.len(), 1);
    assert_eq!(bodies[0].visible, Some(false));
}
