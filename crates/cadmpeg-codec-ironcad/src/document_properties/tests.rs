// SPDX-License-Identifier: Apache-2.0
use std::collections::BTreeMap;

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, View};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::document::SourceMeta;

use super::{
    capped, project, select, shown, NOTE_NAME_CHARS, OVER_BUDGET, UNREAD_NOTES, USER_PROPERTIES,
};
use super::{
    read, Properties, DOCUMENT_SUMMARY, PID_CODE_PAGE, PID_DICTIONARY, PID_LAST_AUTHOR, PID_LOCALE,
    SUMMARY, USER_DEFINED, VT_FILETIME, VT_I2, VT_LPWSTR, VT_UI4,
};
use super::{DOCUMENT_SUMMARY_INFORMATION, SUMMARY_INFORMATION};
use crate::loss::IronCadLossCode;
use crate::test_support::corpus;

/// One stored property of a synthetic section.
enum Stored {
    I2(i16),
    Ui4(u32),
    Text(&'static str),
    FileTime(u64),
    /// A value of another type, with its first four bytes.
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

fn put_u32(bytes: &mut [u8], offset: usize, value: u32) {
    bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
}

fn get_u32(bytes: &[u8], offset: usize) -> usize {
    usize::try_from(u32::from_le_bytes(
        bytes[offset..offset + 4].try_into().unwrap(),
    ))
    .unwrap()
}

/// The offset of the second section of a stream of two sections.
fn second_section(bytes: &[u8]) -> usize {
    get_u32(bytes, 64)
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
fn a_summary_set_states_its_last_author_and_locale() {
    let properties = parsed(&summary(vec![(PID_LAST_AUTHOR, Stored::Text("someone"))])).unwrap();
    assert_eq!(
        properties.attributes,
        [
            ("last_author", "someone".to_owned()),
            ("locale", "1053".to_owned())
        ]
    );
    assert!(properties.unread.is_empty());
}

#[test]
fn a_user_defined_set_states_each_listed_property_by_its_dictionary_name() {
    let names = vec![
        (2, "Created Date"),
        (3, "DocumentVersion"),
        (4, "File Name"),
        (5, "File Name With Full Path"),
        (6, "Last Saved Date"),
        (7, "Last Saved In"),
        (8, "ShapeVersion"),
        (9, "TreeShapeVersion"),
    ];
    let properties = parsed(&user_defined(
        vec![
            (2, Stored::FileTime(134_401_041_290_000_000)),
            (3, Stored::Text("30")),
            (4, Stored::Text("part.ics")),
            (5, Stored::Text("D:\\part.ics")),
            (6, Stored::FileTime(134_401_054_570_000_000)),
            (7, Stored::Text("release")),
            (8, Stored::Text("621")),
            (9, Stored::Text("-31")),
        ],
        names,
    ))
    .unwrap();
    assert_eq!(
        properties.attributes,
        [
            ("created_filetime", "134401041290000000".to_owned()),
            ("document_version", "30".to_owned()),
            ("file_name", "part.ics".to_owned()),
            ("file_path", "D:\\part.ics".to_owned()),
            ("last_saved_filetime", "134401054570000000".to_owned()),
            ("last_saved_in", "release".to_owned()),
            ("shape_version", "621".to_owned()),
            ("tree_shape_version", "-31".to_owned()),
            ("locale", "1053".to_owned()),
        ]
    );
    assert!(properties.unread.is_empty());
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
fn an_unlisted_summary_property_is_unread() {
    let properties = parsed(&summary(vec![(2, Stored::Text("title"))])).unwrap();
    assert_eq!(
        properties.unread,
        ["summary-information property 0x2 of type 0x001f is not read"]
    );
}

#[test]
fn a_listed_property_of_another_type_is_unread() {
    let properties = parsed(&summary(vec![(PID_LAST_AUTHOR, Stored::Ui4(7))])).unwrap();
    assert!(properties
        .attributes
        .iter()
        .all(|(key, _)| *key != "last_author"));
    assert_eq!(
        properties.unread,
        ["summary-information property 0x8 of type 0x0013 is not read"]
    );
}

#[test]
fn property_8_of_another_set_is_not_the_last_author() {
    let bytes = stream(&[(
        DOCUMENT_SUMMARY,
        section(&[
            (PID_CODE_PAGE, Stored::I2(1200)),
            (PID_LAST_AUTHOR, Stored::Text("someone")),
        ]),
    )]);
    let properties = parsed(&bytes).unwrap();
    assert!(properties.attributes.is_empty());
    assert_eq!(
        properties.unread,
        ["document-summary property 0x8 of type 0x001f is not read"]
    );
}

#[test]
fn an_unlisted_user_defined_name_is_unread_by_its_name() {
    let properties = parsed(&user_defined(
        vec![(2, Stored::Text("x"))],
        vec![(2, "Material")],
    ))
    .unwrap();
    assert_eq!(
        properties.unread,
        ["user-defined property `Material` of type 0x001f is not read"]
    );
}

#[test]
fn an_unlisted_value_that_does_not_read_leaves_the_listed_values_stated() {
    let properties = parsed(&user_defined(
        vec![
            (2, Stored::Other(VT_LPWSTR, u32::MAX)),
            (3, Stored::Text("part.ics")),
        ],
        vec![(2, "Material"), (3, "File Name")],
    ))
    .unwrap();
    assert_eq!(
        properties.attributes[0],
        ("file_name", "part.ics".to_owned())
    );
    assert_eq!(
        properties.unread,
        ["user-defined property `Material` of type 0x001f is not read"]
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
fn a_second_property_of_a_listed_name_is_unread() {
    let properties = parsed(&user_defined(
        vec![(2, Stored::Text("a.ics")), (3, Stored::Text("b.ics"))],
        vec![(2, "File Name"), (3, "file name")],
    ))
    .unwrap();
    assert_eq!(properties.attributes[0], ("file_name", "a.ics".to_owned()));
    assert_eq!(
        properties.unread,
        [
            "user-defined property `file name` of type 0x001f, whose name an earlier property \
             of the section has, is not read"
        ]
    );
}

#[test]
fn a_property_that_the_dictionary_names_twice_is_unread() {
    let properties = parsed(&user_defined(
        vec![(2, Stored::Text("a.ics"))],
        vec![(2, "File Name"), (2, "Material")],
    ))
    .unwrap();
    assert_eq!(properties.attributes, [("locale", "1053".to_owned())]);
    assert_eq!(
        properties.unread,
        [
            "user-defined property 0x2 of type 0x001f, which the dictionary names more than \
             once, is not read"
        ]
    );
}

#[test]
fn repeated_property_identifiers_are_unread() {
    let properties = parsed(&user_defined(
        vec![(2, Stored::Text("a.ics")), (2, Stored::Text("b.ics"))],
        vec![(2, "File Name")],
    ))
    .unwrap();
    assert_eq!(properties.attributes[0], ("file_name", "a.ics".to_owned()));
    assert_eq!(
        properties.unread,
        [
            "the user-defined section repeats a property identifier in 1 later entries, which are \
          not read"
        ]
    );
}

#[test]
fn a_user_defined_property_without_a_dictionary_name_is_unread() {
    let properties = parsed(&user_defined(vec![(2, Stored::Text("x"))], Vec::new())).unwrap();
    assert_eq!(
        properties.unread,
        ["user-defined property 0x2 of type 0x001f is not read"]
    );
}

#[test]
fn a_value_of_an_unread_type_is_unread() {
    let names = vec![(2, "Created Date")];
    let properties = parsed(&user_defined(vec![(2, Stored::Other(0x0003, 5))], names)).unwrap();
    assert_eq!(
        properties.unread,
        ["user-defined property `Created Date` of type 0x0003 is not read"]
    );
}

#[test]
fn an_unregistered_section_is_unread() {
    let bytes = stream(&[(
        [7; 16],
        section(&[(PID_CODE_PAGE, Stored::I2(1200)), (2, Stored::Ui4(1))]),
    )]);
    let properties = parsed(&bytes).unwrap();
    assert_eq!(
        properties.unread,
        ["the section of format identifier 07070707-0707-0707-0707-070707070707 is not read"]
    );
}

#[test]
fn a_repeated_set_is_unread() {
    let first = section(&[
        (PID_CODE_PAGE, Stored::I2(1200)),
        (PID_LAST_AUTHOR, Stored::Text("a")),
    ]);
    let second = section(&[
        (PID_CODE_PAGE, Stored::I2(1200)),
        (PID_LAST_AUTHOR, Stored::Text("b")),
    ]);
    let properties = parsed(&stream(&[(SUMMARY, first), (SUMMARY, second)])).unwrap();
    assert_eq!(properties.attributes, [("last_author", "a".to_owned())]);
    assert_eq!(
        properties.unread,
        ["a repeated summary-information section is not read"]
    );
}

#[test]
fn a_locale_that_differs_from_the_first_is_unread() {
    let bytes = stream(&[
        (
            SUMMARY,
            section(&[
                (PID_CODE_PAGE, Stored::I2(1200)),
                (PID_LOCALE, Stored::Ui4(1053)),
            ]),
        ),
        (
            DOCUMENT_SUMMARY,
            section(&[
                (PID_CODE_PAGE, Stored::I2(1200)),
                (PID_LOCALE, Stored::Ui4(1033)),
            ]),
        ),
    ]);
    let properties = parsed(&bytes).unwrap();
    assert_eq!(properties.attributes, [("locale", "1053".to_owned())]);
    assert_eq!(
        properties.unread,
        ["a locale that differs from the first stated locale is not read"]
    );
}

#[test]
fn a_locale_of_another_type_is_unread() {
    let bytes = stream(&[(
        SUMMARY,
        section(&[
            (PID_CODE_PAGE, Stored::I2(1200)),
            (PID_LOCALE, Stored::Text("x")),
        ]),
    )]);
    let properties = parsed(&bytes).unwrap();
    assert!(properties.attributes.is_empty());
    assert_eq!(
        properties.unread,
        ["the locale property of type 0x001f is not read"]
    );
}

#[test]
fn a_stream_shorter_than_the_header_does_not_read() {
    assert_eq!(
        parsed(&summary(Vec::new())[..27]),
        Err("the stream is shorter than the 28-byte property-set header")
    );
}

#[test]
fn another_byte_order_does_not_read() {
    let mut bytes = summary(Vec::new());
    bytes[0] = 0xff;
    assert_eq!(parsed(&bytes), Err("the byte-order mark is not FFFE"));
}

#[test]
fn a_section_list_outside_the_stream_does_not_read() {
    let mut bytes = summary(Vec::new());
    bytes[24..28].copy_from_slice(&1000_u32.to_le_bytes());
    assert_eq!(
        parsed(&bytes),
        Err("the section list lies outside the stream")
    );
}

/// The one unread clause of `bytes`, which states no attribute.
fn only_unread(bytes: &[u8]) -> String {
    let properties = parsed(bytes).unwrap();
    assert!(properties.attributes.is_empty());
    let [clause] = <[String; 1]>::try_from(properties.unread).unwrap();
    clause
}

#[test]
fn a_section_outside_the_stream_is_unread() {
    let mut bytes = summary(Vec::new());
    bytes[48..52].copy_from_slice(&4000_u32.to_le_bytes());
    assert_eq!(
        only_unread(&bytes),
        "a summary-information section does not read (the section lies outside the stream); \
         its properties are not read"
    );
}

#[test]
fn a_section_offset_outside_the_stream_is_unread() {
    let mut bytes = summary(Vec::new());
    bytes[44..48].copy_from_slice(&4000_u32.to_le_bytes());
    assert_eq!(
        only_unread(&bytes),
        "a summary-information section does not read (a field lies outside the stream or its \
         section); its properties are not read"
    );
}

#[test]
fn a_property_list_outside_its_section_is_unread() {
    let mut bytes = summary(Vec::new());
    bytes[52..56].copy_from_slice(&1000_u32.to_le_bytes());
    assert_eq!(
        only_unread(&bytes),
        "a summary-information section does not read (the property list lies outside its \
         section); its properties are not read"
    );
}

#[test]
fn a_code_page_outside_its_section_is_unread() {
    let mut bytes = summary(vec![(PID_LAST_AUTHOR, Stored::Text("someone"))]);
    put_u32(&mut bytes, 60, 4000);
    let properties = parsed(&bytes).unwrap();
    assert_eq!(
        properties.attributes,
        [
            ("last_author", "someone".to_owned()),
            ("locale", "1053".to_owned())
        ]
    );
    assert_eq!(
        properties.unread,
        [
            "the code page of the summary-information section is not read: a field lies outside \
          the stream or its section"
        ]
    );
}

#[test]
fn a_property_value_outside_its_section_is_unread() {
    let mut bytes = summary(vec![(PID_LAST_AUTHOR, Stored::Text("someone"))]);
    bytes[76..80].copy_from_slice(&4000_u32.to_le_bytes());
    let properties = parsed(&bytes).unwrap();
    assert_eq!(properties.attributes, [("locale", "1053".to_owned())]);
    assert_eq!(
        properties.unread,
        [
            "summary-information property 0x8 is not read: a field lies outside the stream or its \
          section"
        ]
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
fn the_dictionary_of_a_section_without_code_page_1200_is_unread() {
    let bytes = stream(&[(
        USER_DEFINED,
        section(&[
            (PID_DICTIONARY, Stored::Dictionary(vec![(2, "File Name")])),
            (PID_CODE_PAGE, Stored::I2(1252)),
            (2, Stored::Text("part.ics")),
        ]),
    )]);
    let properties = parsed(&bytes).unwrap();
    assert!(properties.attributes.is_empty());
    assert_eq!(
        properties.unread,
        [
            "the dictionary of the user-defined section, which does not state code page 1200, \
             is not read",
            "user-defined property 0x2 of type 0x001f is not read"
        ]
    );
}

/// The unread clauses of a summary set whose last author is stored as
/// `value`, after checking that only its locale is stated.
fn last_author_unread(value: Stored) -> Vec<String> {
    let properties = parsed(&summary(vec![(PID_LAST_AUTHOR, value)])).unwrap();
    assert_eq!(properties.attributes, [("locale", "1053".to_owned())]);
    properties.unread
}

#[test]
fn a_string_without_a_terminating_nul_is_unread() {
    let mut bytes = summary(vec![(PID_LAST_AUTHOR, Stored::Text("ab"))]);
    let end = bytes.len();
    bytes[end - 4..end - 2].copy_from_slice(&u16::from(b'c').to_le_bytes());
    let properties = parsed(&bytes).unwrap();
    assert_eq!(properties.attributes, [("locale", "1053".to_owned())]);
    assert_eq!(
        properties.unread,
        [
            "summary-information property 0x8 of type 0x001f is not read: a string does not end \
          with a NUL code unit"
        ]
    );
}

#[test]
fn an_empty_string_count_is_unread() {
    assert_eq!(
        last_author_unread(Stored::Other(VT_LPWSTR, 0)),
        [
            "summary-information property 0x8 of type 0x001f is not read: a string does not end \
          with a NUL code unit"
        ]
    );
}

#[test]
fn a_string_count_past_its_section_is_unread() {
    assert_eq!(
        last_author_unread(Stored::Other(VT_LPWSTR, 1000)),
        [
            "summary-information property 0x8 of type 0x001f is not read: a field lies outside \
          the stream or its section"
        ]
    );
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
          UTF-16"
        ]
    );
}

#[test]
fn a_truncated_filetime_is_unread() {
    let properties = parsed(&user_defined(
        vec![(2, Stored::Other(VT_FILETIME, 5))],
        vec![(2, "Created Date")],
    ))
    .unwrap();
    assert_eq!(properties.attributes, [("locale", "1053".to_owned())]);
    assert_eq!(
        properties.unread,
        ["user-defined property `Created Date` of type 0x0040 is not read: a field lies outside \
          the stream or its section"]
    );
}

#[test]
fn a_dictionary_count_outside_its_section_is_unread() {
    let mut bytes = user_defined(Vec::new(), vec![(2, "Created Date")]);
    let section = usize::try_from(u32::from_le_bytes(bytes[64..68].try_into().unwrap())).unwrap();
    let entry = section + 8;
    assert_eq!(
        u32::from_le_bytes(bytes[entry..entry + 4].try_into().unwrap()),
        PID_DICTIONARY
    );
    let dictionary = section
        + usize::try_from(u32::from_le_bytes(
            bytes[entry + 4..entry + 8].try_into().unwrap(),
        ))
        .unwrap();
    bytes[dictionary..dictionary + 4].copy_from_slice(&1000_u32.to_le_bytes());
    let properties = parsed(&bytes).unwrap();
    assert_eq!(properties.attributes, [("locale", "1053".to_owned())]);
    assert_eq!(
        properties.unread,
        ["the dictionary of the user-defined section is not read from the first entry that does \
          not read: the dictionary lies outside its section"]
    );
}

#[test]
fn a_set_in_the_other_stream_is_unread() {
    let bytes = stream(&[(
        USER_DEFINED,
        section(&[
            (PID_CODE_PAGE, Stored::I2(1200)),
            (PID_LOCALE, Stored::Ui4(1053)),
        ]),
    )]);
    let properties = read(View::over_retained(&bytes), &[SUMMARY], u64::MAX).unwrap();
    assert!(properties.attributes.is_empty());
    assert_eq!(
        properties.unread,
        ["a user-defined section in this stream is not read"]
    );
}

#[test]
fn a_summary_dictionary_that_does_not_read_leaves_the_last_author() {
    let mut bytes = stream(&[(
        SUMMARY,
        section(&[
            (PID_DICTIONARY, Stored::Dictionary(vec![(9, "x")])),
            (PID_CODE_PAGE, Stored::I2(1200)),
            (PID_LAST_AUTHOR, Stored::Text("someone")),
            (PID_LOCALE, Stored::Ui4(1053)),
        ]),
    )]);
    let dictionary = 48 + get_u32(&bytes, 48 + 12);
    put_u32(&mut bytes, dictionary, 1000);
    let properties = parsed(&bytes).unwrap();
    assert_eq!(
        properties.attributes,
        [
            ("last_author", "someone".to_owned()),
            ("locale", "1053".to_owned())
        ]
    );
    assert_eq!(
        properties.unread,
        [
            "the dictionary of the summary-information section is not read from the first entry \
          that does not read: the dictionary lies outside its section"
        ]
    );
}

#[test]
fn the_dictionary_names_before_an_entry_that_does_not_read_are_kept() {
    let mut bytes = user_defined(
        vec![(2, Stored::Text("a.ics")), (3, Stored::Text("b"))],
        vec![(2, "File Name"), (3, "y")],
    );
    let entry: [u8; 12] = [3, 0, 0, 0, 2, 0, 0, 0, b'y', 0, 0, 0];
    let at = bytes
        .windows(12)
        .position(|window| window == entry)
        .expect("the second dictionary entry");
    put_u32(&mut bytes, at + 4, 0);
    let properties = parsed(&bytes).unwrap();
    assert_eq!(
        properties.attributes,
        [
            ("file_name", "a.ics".to_owned()),
            ("locale", "1053".to_owned())
        ]
    );
    assert_eq!(
        properties.unread,
        [
            "the dictionary of the user-defined section is not read from the first entry that \
             does not read: a string does not end with a NUL code unit",
            "user-defined property 0x3 of type 0x001f is not read"
        ]
    );
}

#[test]
fn a_locale_value_outside_its_section_is_unread() {
    let mut bytes = stream(&[(
        SUMMARY,
        section(&[
            (PID_CODE_PAGE, Stored::I2(1200)),
            (PID_LOCALE, Stored::Ui4(1053)),
        ]),
    )]);
    bytes.truncate(bytes.len() - 4);
    let size = get_u32(&bytes, 48);
    put_u32(&mut bytes, 48, u32::try_from(size - 4).unwrap());
    let properties = parsed(&bytes).unwrap();
    assert!(properties.attributes.is_empty());
    assert_eq!(
        properties.unread,
        ["the locale property is not read: a field lies outside the stream or its section"]
    );
}

#[test]
fn a_first_property_of_a_listed_name_whose_value_does_not_read_keeps_the_name() {
    let properties = parsed(&user_defined(
        vec![(2, Stored::Other(VT_LPWSTR, 0)), (3, Stored::Text("a.ics"))],
        vec![(2, "File Name"), (3, "File Name")],
    ))
    .unwrap();
    assert_eq!(properties.attributes, [("locale", "1053".to_owned())]);
    assert_eq!(
        properties.unread,
        [
            "user-defined property `File Name` of type 0x001f is not read: a string does not end \
             with a NUL code unit",
            "user-defined property `File Name` of type 0x001f, whose name an earlier property \
             of the section has, is not read"
        ]
    );
}

#[test]
fn a_repeated_identifier_keeps_the_first_entry_whose_type_reads() {
    let mut bytes = user_defined(
        vec![(2, Stored::Text("a.ics")), (2, Stored::Text("b.ics"))],
        vec![(2, "File Name")],
    );
    let first_entry = second_section(&bytes) + 8 + 3 * 8;
    assert_eq!(get_u32(&bytes, first_entry), 2);
    put_u32(&mut bytes, first_entry + 4, 4000);
    let properties = parsed(&bytes).unwrap();
    assert_eq!(properties.attributes[0], ("file_name", "b.ics".to_owned()));
    assert_eq!(
        properties.unread,
        [
            "the user-defined section repeats a property identifier in 1 later entries, which are \
          not read"
        ]
    );
}

#[test]
fn a_set_whose_first_section_does_not_read_reads_the_next() {
    let first = section(&[
        (PID_CODE_PAGE, Stored::I2(1200)),
        (PID_LAST_AUTHOR, Stored::Text("a")),
    ]);
    let second = section(&[
        (PID_CODE_PAGE, Stored::I2(1200)),
        (PID_LAST_AUTHOR, Stored::Text("b")),
    ]);
    let mut bytes = stream(&[(SUMMARY, first), (SUMMARY, second)]);
    let first = get_u32(&bytes, 44);
    put_u32(&mut bytes, first + 4, 1000);
    let properties = parsed(&bytes).unwrap();
    assert_eq!(properties.attributes, [("last_author", "b".to_owned())]);
    assert_eq!(
        properties.unread,
        [
            "a summary-information section does not read (the property list lies outside its \
          section); its properties are not read"
        ]
    );
}

#[test]
fn a_summary_property_that_the_dictionary_names_twice_is_unread() {
    let bytes = stream(&[(
        SUMMARY,
        section(&[
            (PID_DICTIONARY, Stored::Dictionary(vec![(8, "a"), (8, "b")])),
            (PID_CODE_PAGE, Stored::I2(1200)),
            (PID_LAST_AUTHOR, Stored::Text("x")),
        ]),
    )]);
    let properties = parsed(&bytes).unwrap();
    assert!(properties.attributes.is_empty());
    assert_eq!(
        properties.unread,
        ["summary-information property 0x8 of type 0x001f, which the dictionary names more than \
          once, is not read"]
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

#[test]
fn every_attribute_key_is_nonblank() {
    for key in USER_PROPERTIES
        .iter()
        .map(|(_, _, key)| *key)
        .chain(["last_author", "locale"])
    {
        assert!(NonBlankString::new(key).is_some(), "{key}");
    }
}

fn attribute(key: &str, value: &str) -> (NonBlankString, String) {
    (NonBlankString::new(key).unwrap(), value.to_owned())
}

/// The attributes and the note messages that `select` gives for `stated`
/// after `earlier`.
fn selected(
    stated: Vec<(&'static str, &str)>,
    earlier: &[(&str, &str)],
) -> (Vec<(NonBlankString, String)>, Vec<String>) {
    let properties = Properties {
        attributes: stated
            .into_iter()
            .map(|(key, value)| (key, value.to_owned()))
            .collect(),
        ..Properties::default()
    };
    let earlier: BTreeMap<_, _> = earlier
        .iter()
        .map(|(key, value)| attribute(key, value))
        .collect();
    let (admitted, notes) = select(DOCUMENT_SUMMARY_INFORMATION, properties, &earlier);
    let unread = IronCadLossCode::PropertyUnread.note("").code;
    assert!(notes.iter().all(|note| note.code == unread));
    (
        admitted.into_iter().collect(),
        notes.into_iter().map(|note| note.message).collect(),
    )
}

#[test]
fn a_value_that_an_earlier_stream_states_alike_is_stated_once() {
    let (admitted, notes) = selected(vec![("locale", "1053")], &[("locale", "1053")]);
    assert!(admitted.is_empty());
    assert!(notes.is_empty());
}

#[test]
fn a_value_that_differs_from_an_earlier_stream_is_unread() {
    let (admitted, notes) = selected(vec![("locale", "1033")], &[("locale", "1053")]);
    assert!(admitted.is_empty());
    assert_eq!(
        notes,
        [format!(
            "stream `{DOCUMENT_SUMMARY_INFORMATION}`: the value of `locale` that differs from \
             the first stated value is not read"
        )]
    );
}

#[test]
fn a_second_value_for_one_key_of_a_stream_is_unread() {
    let (admitted, notes) = selected(vec![("file_name", "a"), ("file_name", "b")], &[]);
    assert_eq!(admitted, [attribute("file_name", "a")]);
    assert_eq!(notes.len(), 1);
}

#[test]
fn a_repeated_equal_value_of_a_stream_is_stated_once() {
    let (admitted, notes) = selected(vec![("file_name", "a"), ("file_name", "a")], &[]);
    assert_eq!(admitted, [attribute("file_name", "a")]);
    assert!(notes.is_empty());
}

#[test]
fn control_characters_are_left_out_of_a_value() {
    let (admitted, notes) = selected(vec![("file_name", "a\u{1}b")], &[]);
    assert_eq!(admitted, [attribute("file_name", "ab")]);
    assert_eq!(
        notes,
        [format!(
            "stream `{DOCUMENT_SUMMARY_INFORMATION}`: the control characters in the value of \
             `file_name` are not read"
        )]
    );
}

#[test]
fn a_blank_value_is_unread() {
    let (admitted, notes) = selected(vec![("file_name", " ")], &[]);
    assert!(admitted.is_empty());
    assert_eq!(
        notes,
        [format!(
            "stream `{DOCUMENT_SUMMARY_INFORMATION}`: the blank value of `file_name` is not read"
        )]
    );
}

/// The source attributes and the note messages that `project` states for the
/// corpus box scene under `policy`, after `spend` has taken from the session
/// budget.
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
    let mut losses = Vec::new();
    project(&ctx, &snapshot, &mut ir, &mut losses).unwrap();
    (
        ir.source.unwrap().attributes,
        losses.into_iter().map(|loss| loss.message).collect(),
    )
}

/// The fewest retained bytes that let the corpus box scene state all ten
/// attributes.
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

/// Spends the retained-byte budget down to `left` bytes.
fn leave_bytes(left: u64) -> impl FnOnce(&DecodeContext<'_>) {
    move |ctx| {
        let available = ctx.retained_bytes_available();
        ctx.retain_bytes(available - left, "spend the session budget")
            .unwrap();
    }
}

#[test]
fn the_corpus_properties_project_as_source_attributes() {
    let (attributes, notes) = projected(&DecodePolicy::default(), |_| {});
    assert_eq!(attributes.len(), 10);
    assert!(notes.is_empty(), "{notes:?}");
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

/// A user-defined set of `count` properties of an unlisted name.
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

/// The messages that `capped` gives for `count` notes and `more` counted
/// parts.
fn capped_messages(count: usize, more: usize) -> Vec<String> {
    let notes = (0..count)
        .map(|index| IronCadLossCode::PropertyUnread.note(format!("part {index}")))
        .collect();
    capped(DOCUMENT_SUMMARY_INFORMATION, notes, more)
        .into_iter()
        .map(|note| note.message)
        .collect()
}

fn count_note(more: usize) -> String {
    format!("stream `{DOCUMENT_SUMMARY_INFORMATION}`: parts not read beyond these notes: {more}")
}

#[test]
fn notes_below_and_at_the_cap_get_no_count_note() {
    let below = capped_messages(UNREAD_NOTES - 1, 0);
    assert_eq!(below.len(), UNREAD_NOTES - 1);
    let at = capped_messages(UNREAD_NOTES, 0);
    assert_eq!(at.len(), UNREAD_NOTES);
    assert_eq!(at.last().unwrap(), &format!("part {}", UNREAD_NOTES - 1));
}

#[test]
fn notes_beyond_the_cap_end_with_one_count_note() {
    let over = capped_messages(UNREAD_NOTES + 1, 0);
    assert_eq!(over.len(), UNREAD_NOTES + 1);
    assert_eq!(over.last().unwrap(), &count_note(1));
    let counted = capped_messages(UNREAD_NOTES + 2, 3);
    assert_eq!(counted.len(), UNREAD_NOTES + 1);
    assert_eq!(counted.last().unwrap(), &count_note(5));
}

#[test]
fn a_property_name_in_a_note_is_cut_after_its_shown_characters() {
    let at: String = "n".repeat(NOTE_NAME_CHARS);
    assert_eq!(shown(&at), at);
    let over = format!("{at}é");
    assert_eq!(shown(&over), format!("{at}..."));
}

/// The properties of `bytes` when its strings may take `available` bytes.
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
fn a_code_page_or_locale_string_is_not_decoded() {
    let bytes = stream(&[(
        SUMMARY,
        section(&[
            (PID_CODE_PAGE, Stored::Text("1200")),
            (PID_LOCALE, Stored::Text("1053")),
        ]),
    )]);
    let properties = parsed_within(&bytes, 0).unwrap();
    assert!(properties.attributes.is_empty());
    assert_eq!(
        properties.unread,
        [
            "the code page of the summary-information section has another type and is not read",
            "the locale property of type 0x001f is not read"
        ]
    );
}
