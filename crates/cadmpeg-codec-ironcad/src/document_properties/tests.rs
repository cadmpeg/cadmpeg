// SPDX-License-Identifier: Apache-2.0
use std::collections::BTreeMap;

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, View};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::SourceMeta;

use super::{project, OVER_BUDGET, UNREAD_NOTES};
use super::{
    read, Properties, DOCUMENT_SUMMARY, PID_CODE_PAGE, PID_DICTIONARY, PID_LAST_AUTHOR, PID_LOCALE,
    SUMMARY, USER_DEFINED, VT_FILETIME, VT_I2, VT_LPWSTR, VT_UI4,
};
use super::{DOCUMENT_SUMMARY_INFORMATION, SUMMARY_INFORMATION};
use crate::container::Spare;
use crate::test_support::corpus;

enum Stored {
    I2(i16),
    Ui4(u32),
    Text(&'static str),
    FileTime(u64),
    Other(u16, u32),
    Dictionary(Vec<(u32, &'static str)>),
}

fn utf16(text: &str) -> Vec<u8> {
    let mut bytes: Vec<u8> = text
        .encode_utf16()
        .chain([0])
        .flat_map(u16::to_le_bytes)
        .collect();
    let count = u32::try_from(text.encode_utf16().count() + 1).unwrap();
    let mut out = count.to_le_bytes().to_vec();
    out.append(&mut bytes);
    out
}

fn encode(value: &Stored) -> Vec<u8> {
    let typed = |kind: u16, data: &[u8]| {
        let mut out = kind.to_le_bytes().to_vec();
        out.extend_from_slice(&[0, 0]);
        out.extend_from_slice(data);
        while !out.len().is_multiple_of(4) {
            out.push(0);
        }
        out
    };
    match value {
        Stored::I2(value) => typed(VT_I2, &value.to_le_bytes()),
        Stored::Ui4(value) => typed(VT_UI4, &value.to_le_bytes()),
        Stored::Text(text) => typed(VT_LPWSTR, &utf16(text)),
        Stored::FileTime(ticks) => typed(VT_FILETIME, &ticks.to_le_bytes()),
        Stored::Other(kind, data) => typed(*kind, &data.to_le_bytes()),
        Stored::Dictionary(entries) => {
            let mut out = u32::try_from(entries.len()).unwrap().to_le_bytes().to_vec();
            for (id, name) in entries {
                out.extend_from_slice(&id.to_le_bytes());
                out.extend_from_slice(&utf16(name));
                while !out.len().is_multiple_of(4) {
                    out.push(0);
                }
            }
            out
        }
    }
}

fn section(properties: &[(u32, Stored)]) -> Vec<u8> {
    let table = 8 + 8 * properties.len();
    let mut values = Vec::new();
    let mut entries = Vec::new();
    for (id, value) in properties {
        entries.extend_from_slice(&id.to_le_bytes());
        entries.extend_from_slice(&u32::try_from(table + values.len()).unwrap().to_le_bytes());
        values.extend_from_slice(&encode(value));
    }
    let mut out = u32::try_from(table + values.len())
        .unwrap()
        .to_le_bytes()
        .to_vec();
    out.extend_from_slice(&u32::try_from(properties.len()).unwrap().to_le_bytes());
    out.append(&mut entries);
    out.append(&mut values);
    out
}

fn stream(sections: &[([u8; 16], Vec<u8>)]) -> Vec<u8> {
    let mut out = vec![0xfe, 0xff, 0, 0, 0x0a, 0, 2, 0];
    out.extend_from_slice(&[0; 16]);
    out.extend_from_slice(&u32::try_from(sections.len()).unwrap().to_le_bytes());
    let mut offset = 28 + 20 * sections.len();
    for (fmtid, body) in sections {
        out.extend_from_slice(fmtid);
        out.extend_from_slice(&u32::try_from(offset).unwrap().to_le_bytes());
        offset += body.len();
    }
    for (_, body) in sections {
        out.extend_from_slice(body);
    }
    out
}

/// The three property sets that §1.4 gives.
const SETS: [[u8; 16]; 3] = [SUMMARY, DOCUMENT_SUMMARY, USER_DEFINED];

fn parsed(bytes: &[u8]) -> Result<Properties, &'static str> {
    read(View::over_retained(bytes), &SETS, u64::MAX)
}

fn summary(extra: Vec<(u32, Stored)>) -> Vec<u8> {
    let mut properties = vec![
        (PID_CODE_PAGE, Stored::I2(1200)),
        (PID_LOCALE, Stored::Ui4(1053)),
    ];
    properties.extend(extra);
    stream(&[(SUMMARY, section(&properties))])
}

fn user_defined(extra: Vec<(u32, Stored)>, names: Vec<(u32, &'static str)>) -> Vec<u8> {
    let mut properties = vec![
        (PID_DICTIONARY, Stored::Dictionary(names)),
        (PID_CODE_PAGE, Stored::I2(1200)),
        (PID_LOCALE, Stored::Ui4(1053)),
    ];
    properties.extend(extra);
    stream(&[
        (
            DOCUMENT_SUMMARY,
            section(&[
                (PID_CODE_PAGE, Stored::I2(1200)),
                (PID_LOCALE, Stored::Ui4(1053)),
            ]),
        ),
        (USER_DEFINED, section(&properties)),
    ])
}

#[test]
fn a_filetime_keeps_its_full_stored_range() {
    let names = vec![(2, "Created Date")];
    let properties = parsed(&user_defined(vec![(2, Stored::FileTime(u64::MAX))], names)).unwrap();
    assert_eq!(
        properties.attributes[0],
        ("created_filetime", u64::MAX.to_string())
    );
}

#[test]
fn a_dictionary_name_matches_without_regard_to_ascii_case() {
    let properties = parsed(&user_defined(
        vec![(2, Stored::Text("part.ics"))],
        vec![(2, "FILE NAME")],
    ))
    .unwrap();
    assert_eq!(
        properties.attributes[0],
        ("file_name", "part.ics".to_owned())
    );
    assert!(properties.unread.is_empty());
}

#[test]
fn a_stream_shorter_than_the_header_does_not_read() {
    assert_eq!(
        parsed(&summary(Vec::new())[..27]),
        Err("the stream is shorter than the 28-byte property-set header")
    );
}

#[test]
fn a_section_without_code_page_1200_states_its_strings() {
    let bytes = stream(&[(
        SUMMARY,
        section(&[
            (PID_CODE_PAGE, Stored::I2(1252)),
            (PID_LAST_AUTHOR, Stored::Text("someone")),
            (PID_LOCALE, Stored::Ui4(1053)),
        ]),
    )]);
    let properties = parsed(&bytes).unwrap();
    assert_eq!(
        properties.attributes,
        [
            ("last_author", "someone".to_owned()),
            ("locale", "1053".to_owned())
        ]
    );
    assert!(properties.unread.is_empty());
    let bytes = stream(&[(SUMMARY, section(&[(PID_LOCALE, Stored::Ui4(1053))]))]);
    let properties = parsed(&bytes).unwrap();
    assert_eq!(properties.attributes, [("locale", "1053".to_owned())]);
    assert!(properties.unread.is_empty());
}

#[test]
fn a_string_count_of_zero_is_a_blank_string() {
    let properties = parsed(&summary(vec![(
        PID_LAST_AUTHOR,
        Stored::Other(VT_LPWSTR, 0),
    )]))
    .unwrap();
    assert_eq!(
        properties.attributes,
        [
            ("last_author", String::new()),
            ("locale", "1053".to_owned()),
        ]
    );
    assert!(properties.unread.is_empty());
}

#[test]
fn a_string_that_is_not_utf16_is_unread() {
    let mut bytes = summary(vec![(PID_LAST_AUTHOR, Stored::Text("ab"))]);
    let end = bytes.len();
    bytes[end - 8..end - 6].copy_from_slice(&0xdc00_u16.to_le_bytes());
    let properties = parsed(&bytes).unwrap();
    assert_eq!(properties.attributes, [("locale", "1053".to_owned())]);
    assert_eq!(
        properties.unread,
        [
            "summary-information property 0x8 of type 0x001f is not read: a string is not valid \
          UTF-16",
        ]
    );
}

#[test]
fn every_corpus_scene_states_each_listed_property_and_nothing_unread() {
    for name in [
        "Assembly_moved.ics",
        "Assembly_nested.ics",
        "Assembly_nested_moved.ics",
        "Block_ACIS_100x50x20.ics",
        "Block_Parasolid_100x50x20.ics",
        "Block_inch.ics",
        "Block_moved.ics",
        "Block_rotated.ics",
        "Box_50x40x25.ics",
        "Cylinder_50x50.ics",
        "Ironcad_2025_simple_test_parts.ics",
    ] {
        let bytes = corpus(name);
        let arena = DecodeArena::new();
        let policy = DecodePolicy::default();
        let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).unwrap();
        let snapshot = crate::container::open(&ctx, root).unwrap();
        let mut keys = Vec::new();
        for (path, sets) in [
            (SUMMARY_INFORMATION, &[SUMMARY][..]),
            (
                DOCUMENT_SUMMARY_INFORMATION,
                &[DOCUMENT_SUMMARY, USER_DEFINED][..],
            ),
        ] {
            let entry = snapshot.stream(path).expect("the property-set stream");
            let stream = snapshot.open_part(&ctx, entry).unwrap();
            let properties = read(stream, sets, u64::MAX).unwrap();
            assert_eq!(properties.unread_more, 0, "{name}");
            assert!(
                properties.unread.is_empty(),
                "{name}: {:?}",
                properties.unread
            );
            for (key, _) in properties.attributes {
                keys.push(key);
            }
        }
        keys.sort_unstable();
        keys.dedup();
        assert_eq!(
            keys,
            [
                "created_filetime",
                "document_version",
                "file_name",
                "file_path",
                "last_author",
                "last_saved_filetime",
                "last_saved_in",
                "locale",
                "shape_version",
                "tree_shape_version",
            ],
            "{name}"
        );
    }
}

fn projected(
    policy: &DecodePolicy,
    spend: impl FnOnce(&DecodeContext<'_>),
) -> (BTreeMap<NonBlankString, String>, Vec<String>) {
    let bytes = corpus("Box_50x40x25.ics");
    let arena = DecodeArena::new();
    let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, policy).unwrap();
    let snapshot = crate::container::open(&ctx, root).unwrap();
    spend(&ctx);
    let mut ir = cadmpeg_ir::CadIr::empty();
    ir.source = Some(SourceMeta::classified(
        crate::dialect::layers(),
        BTreeMap::new(),
    ));
    let mut spare = Spare::default();
    project(&ctx, &snapshot, &mut ir, &mut spare).unwrap();
    assert!(spare.given_up.is_empty());
    (
        ir.source.unwrap().attributes,
        spare.losses.into_iter().map(|loss| loss.message).collect(),
    )
}

fn smallest_budget() -> u64 {
    let fits = |left| {
        projected(&DecodePolicy::default(), leave_bytes(left))
            .0
            .len()
            == 10
    };
    let (mut low, mut high) = (0, 1 << 20);
    assert!(fits(high) && !fits(low));
    while high - low > 1 {
        let middle = low + (high - low) / 2;
        if fits(middle) {
            high = middle;
        } else {
            low = middle;
        }
    }
    high
}

fn leave_bytes(left: u64) -> impl FnOnce(&DecodeContext<'_>) {
    move |ctx| {
        let available = ctx.retained_bytes_available();
        ctx.retain_bytes(available - left, "spend the session budget")
            .unwrap();
    }
}

#[test]
fn properties_that_the_retained_byte_budget_cannot_hold_stay_pending() {
    let (attributes, notes) =
        projected(&DecodePolicy::default(), leave_bytes(smallest_budget() - 1));
    assert!(attributes.len() < 10);
    let [note] = notes.as_slice() else {
        panic!("one pending note: {notes:?}");
    };
    assert!(note.starts_with(&format!("stream `{DOCUMENT_SUMMARY_INFORMATION}`")));
    assert!(
        note.ends_with("the retained_bytes budget left by the scene cannot hold its properties")
    );
}

#[test]
fn properties_that_the_retained_byte_budget_just_holds_project() {
    let (attributes, notes) = projected(&DecodePolicy::default(), leave_bytes(smallest_budget()));
    assert_eq!(attributes.len(), 10);
    assert!(notes.is_empty(), "{notes:?}");
}

#[test]
fn a_spent_entity_budget_leaves_the_properties_projected() {
    let mut policy = DecodePolicy::default();
    policy.limits.max_entities = 4096;
    let (attributes, notes) = projected(&policy, |ctx| {
        while ctx.admit_optional(0, 1, "spend the entity budget").is_ok() {}
    });
    assert_eq!(attributes.len(), 10);
    assert!(notes.is_empty(), "{notes:?}");
}

fn unlisted(count: u32) -> Properties {
    let extra = (2..2 + count).map(|id| (id, Stored::Ui4(id))).collect();
    let names = (2..2 + count).map(|id| (id, "Material")).collect();
    parsed(&user_defined(extra, names)).unwrap()
}

#[test]
fn a_stream_names_up_to_the_cap_of_unread_parts() {
    let cap = u32::try_from(UNREAD_NOTES).unwrap();
    let below = unlisted(cap - 1);
    assert_eq!(
        (below.unread.len(), below.unread_more),
        (UNREAD_NOTES - 1, 0)
    );
    let at = unlisted(cap);
    assert_eq!((at.unread.len(), at.unread_more), (UNREAD_NOTES, 0));
    let over = unlisted(cap + 1);
    assert_eq!((over.unread.len(), over.unread_more), (UNREAD_NOTES, 1));
    assert_eq!(over.unread, at.unread);
}

fn parsed_within(bytes: &[u8], available: u64) -> Result<Properties, &'static str> {
    read(View::over_retained(bytes), &SETS, available)
}

#[test]
fn a_string_that_just_fits_the_budget_is_stated() {
    let bytes = summary(vec![(PID_LAST_AUTHOR, Stored::Text("someone"))]);
    let properties = parsed_within(&bytes, 16).unwrap();
    assert_eq!(
        properties.attributes[0],
        ("last_author", "someone".to_owned())
    );
}

#[test]
fn a_string_one_byte_over_the_budget_refuses_the_stream() {
    let bytes = summary(vec![(PID_LAST_AUTHOR, Stored::Text("someone"))]);
    assert_eq!(parsed_within(&bytes, 15), Err(OVER_BUDGET));
}

#[test]
fn the_dictionary_names_take_from_the_budget() {
    let bytes = user_defined(vec![(2, Stored::Text("a"))], vec![(2, "File Name")]);
    let properties = parsed_within(&bytes, 24).unwrap();
    assert_eq!(properties.attributes[0], ("file_name", "a".to_owned()));
    assert_eq!(parsed_within(&bytes, 23), Err(OVER_BUDGET));
}

#[test]
fn drawing_profile_reads_standard_summary_and_user_properties() {
    let bytes = summary(vec![
        (2, Stored::Text("Drawing Title")),
        (4, Stored::Text("Drawing Author")),
        (18, Stored::Text("IRONCAD 2025")),
    ]);
    let properties =
        super::read_drawing(View::over_retained(&bytes), &[SUMMARY], u64::MAX).unwrap();
    assert!(properties.unread.is_empty(), "{:?}", properties.unread);
    assert!(properties
        .attributes
        .contains(&("title", "Drawing Title".to_owned())));
    assert!(properties
        .attributes
        .contains(&("author", "Drawing Author".to_owned())));
    assert!(properties
        .attributes
        .contains(&("application", "IRONCAD 2025".to_owned())));
}
