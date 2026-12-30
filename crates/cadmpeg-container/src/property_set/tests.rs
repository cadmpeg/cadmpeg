// SPDX-License-Identifier: Apache-2.0
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, View};
use cadmpeg_core::CodecError;

use super::frame::{Dictionary, NamePadding, PropertyEntry, PropertySetStream, Section};
use super::value::{code_page, reads_code_page, StoredText, Value, ValueHeader, CODE_PAGE_UTF16};
use super::{Fault, SUMMARY_INFORMATION, USER_DEFINED_PROPERTIES};

fn section(values: &[(u32, &[u8])]) -> Vec<u8> {
    let mut offset = 8 + 8 * values.len();
    let mut list = Vec::new();
    let mut body = Vec::new();
    for (id, value) in values {
        list.extend_from_slice(&id.to_le_bytes());
        list.extend_from_slice(&u32::try_from(offset).unwrap().to_le_bytes());
        body.extend_from_slice(value);
        offset += value.len();
    }
    let mut out = u32::try_from(offset).unwrap().to_le_bytes().to_vec();
    out.extend_from_slice(&u32::try_from(values.len()).unwrap().to_le_bytes());
    out.append(&mut list);
    out.append(&mut body);
    out
}

fn stream(sections: &[([u8; 16], &[u8])]) -> Vec<u8> {
    let mut out = vec![0xfe, 0xff, 1, 0, 0x06, 0, 2, 0];
    out.extend_from_slice(&[7; 16]);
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

fn put(bytes: &mut [u8], offset: usize, value: u32) {
    bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
}

fn value<'a>(
    slot: &'a mut Vec<u8>,
    type_code: u16,
    body: &[u8],
    page: u16,
) -> Result<(Value<'a>, &'a [u8]), Fault> {
    slot.clear();
    slot.extend_from_slice(&type_code.to_le_bytes());
    slot.extend_from_slice(&[0, 0]);
    slot.extend_from_slice(body);
    let mut cursor = View::over_retained(slot);
    let header = ValueHeader::read_padded(&mut cursor)?;
    assert_eq!(header.type_code, type_code);
    let value = Value::read(&mut cursor, type_code, page)?;
    Ok((value, cursor.unread()))
}

fn text(bytes: &[u8], code_page: u16) -> Result<String, Fault> {
    StoredText {
        view: View::over_retained(bytes),
        code_page,
    }
    .decode()
}

#[test]
fn a_stream_states_its_header_and_its_sections() {
    let first = section(&[(1, &[2, 0, 0, 0, 0xb0, 4, 0, 0])]);
    let second = section(&[]);
    let bytes = stream(&[
        (SUMMARY_INFORMATION, &first),
        (USER_DEFINED_PROPERTIES, &second),
    ]);
    let view = View::over_retained(&bytes);
    let stream = PropertySetStream::read(view).unwrap();
    assert_eq!(
        (stream.version, stream.system_identifier, stream.clsid),
        (1, 0x0002_0006, [7; 16])
    );
    assert_eq!((stream.section_count(), stream.list_end()), (2, 68));
    let entries: Vec<_> = stream.sections().collect();
    assert_eq!(entries[0].fmtid, SUMMARY_INFORMATION);
    assert_eq!(entries[1].fmtid, USER_DEFINED_PROPERTIES);
    assert_eq!(entries[1].offset, 68 + first.len());
    let section = Section::read(view, entries[0].offset).unwrap();
    assert_eq!(section.view.window(), first);
    assert_eq!((section.property_count(), section.list_end()), (1, 16));
    let properties: Vec<_> = section.properties().collect();
    assert_eq!(properties, [PropertyEntry { id: 1, offset: 16 }]);
    assert_eq!(code_page(section.value_at(16).unwrap()), Ok(Some(1200)));
    assert_eq!(
        Section::read(view, entries[1].offset).map(|section| section.property_count()),
        Ok(0)
    );
}

#[test]
fn a_stream_that_its_header_does_not_bound_is_a_fault() {
    let body = section(&[(2, &[3, 0, 0, 0, 5, 0, 0, 0])]);
    let good = stream(&[(SUMMARY_INFORMATION, &body)]);
    let read = |bytes: &[u8]| {
        let view = View::over_retained(bytes);
        PropertySetStream::read(view)
            .and_then(|_| Section::read(view, 48))
            .map(|_| ())
    };
    assert_eq!(read(&good), Ok(()));
    assert!(matches!(read(&good[..27]), Err(Fault::Header(_))));
    let mut bytes = good.clone();
    put(&mut bytes, 0, 0);
    assert_eq!(read(&bytes), Err(Fault::ByteOrder));
    let mut bytes = good.clone();
    put(&mut bytes, 24, 3);
    assert!(matches!(read(&bytes), Err(Fault::SectionList(_))));
    let mut bytes = good.clone();
    put(&mut bytes, 48, u32::MAX);
    assert_eq!(read(&bytes), Err(Fault::Section));
    let mut bytes = good;
    put(&mut bytes, 52, 3);
    assert!(matches!(read(&bytes), Err(Fault::PropertyList(_))));
}

#[test]
fn a_value_ends_where_the_next_one_starts() {
    let int = [3, 0, 0, 0, 5, 0, 0, 0];
    let mut bytes = section(&[(9, &int), (4, &[0; 4]), (7, &int)]);
    let ranges = |bytes: &[u8]| -> Result<_, CodecError> {
        let arena = DecodeArena::new();
        let (ctx, root) = DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::service())?;
        let slots = Section::read(root, 0)?.slots(&ctx)?;
        let ranges: Vec<_> = slots
            .iter()
            .map(|slot| (slot.id, slot.view.start(), slot.view.end()))
            .collect();
        Ok((ranges, slots.in_order))
    };
    let expected = vec![(9, 32, 40), (4, 40, 44), (7, 44, 52)];
    assert_eq!(ranges(&bytes).unwrap(), (expected.clone(), true));

    let (first, second) = (bytes[8..16].to_vec(), bytes[16..24].to_vec());
    bytes[8..16].copy_from_slice(&second);
    bytes[16..24].copy_from_slice(&first);
    assert_eq!(ranges(&bytes).unwrap(), (expected, false));

    for offset in [28, 42, 44, 52] {
        put(&mut bytes, 12, offset);
        let error = ranges(&bytes).unwrap_err().to_string();
        assert!(error.contains("has an invalid offset"), "{offset}: {error}");
    }
}

#[test]
fn slots_preserve_empty_and_single_entries_and_counts_reject_overflow() {
    let read_slots = |bytes: &[u8]| -> Result<_, CodecError> {
        let arena = DecodeArena::new();
        let (ctx, root) = DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::service())?;
        let sec = Section::read(root, 0)?;
        let slots = sec.slots(&ctx)?;
        let collected: Vec<_> = slots
            .iter()
            .map(|slot| (slot.id, slot.view.window().to_vec()))
            .collect();
        assert_eq!(collected.len(), sec.property_count());
        Ok((collected, slots.in_order))
    };

    assert_eq!(read_slots(&section(&[])).unwrap(), (Vec::new(), true));
    assert_eq!(
        read_slots(&section(&[(5, &[1, 2, 3, 4])])).unwrap(),
        (vec![(5, vec![1, 2, 3, 4])], true)
    );

    let mut header = stream(&[]);
    put(&mut header, 24, u32::MAX);
    assert!(matches!(
        PropertySetStream::read(View::over_retained(&header)),
        Err(Fault::SectionList(_))
    ));

    let mut sec = section(&[]);
    put(&mut sec, 4, u32::MAX);
    assert!(matches!(
        Section::read(View::over_retained(&sec), 0),
        Err(Fault::PropertyList(_))
    ));
}

fn dictionary(entries: &[(u32, u32, &[u8])]) -> Vec<u8> {
    let mut bytes = u32::try_from(entries.len()).unwrap().to_le_bytes().to_vec();
    for (id, units, name) in entries {
        bytes.extend_from_slice(&id.to_le_bytes());
        bytes.extend_from_slice(&units.to_le_bytes());
        bytes.extend_from_slice(name);
    }
    bytes
}

fn names(bytes: &[u8], page: u16, padding: NamePadding) -> Vec<Result<(u32, String), Fault>> {
    Dictionary::read(View::over_retained(bytes), page, padding)
        .unwrap()
        .map(|entry| entry.and_then(|(id, name)| Ok((id, name.decode()?))))
        .collect()
}

#[test]
fn a_dictionary_names_its_properties() {
    let wide = dictionary(&[(2, 4, b"a\0b\0c\0\0\0"), (3, 3, b"d\0e\0\0\0\0\0")]);
    let expected = [Ok((2, "abc".to_owned())), Ok((3, "de".to_owned()))];
    assert_eq!(names(&wide, CODE_PAGE_UTF16, NamePadding::Zero), expected);
    let packed = dictionary(&[(2, 4, b"abc\0"), (3, 3, b"de\0")]);
    assert_eq!(names(&packed, 1252, NamePadding::Packed), expected);
}

#[test]
fn the_padding_of_a_name_is_zero_unless_any_byte_is_allowed() {
    let bytes = dictionary(&[(2, 3, b"a\0b\0\0\0\x01\0"), (3, 2, b"c\0\0\0")]);
    assert_eq!(
        names(&bytes, CODE_PAGE_UTF16, NamePadding::Zero),
        [Err(Fault::Padding)]
    );
    assert_eq!(
        names(&bytes, CODE_PAGE_UTF16, NamePadding::Any),
        [Ok((2, "ab".to_owned())), Ok((3, "c".to_owned()))]
    );
}

#[test]
fn a_dictionary_ends_with_the_first_entry_that_is_cut() {
    let bytes = dictionary(&[(2, 2, b"a\0"), (3, 90, b"b\0"), (4, 2, b"c\0")]);
    let read = names(&bytes, 1252, NamePadding::Packed);
    assert_eq!(read.len(), 2);
    assert_eq!(read[0], Ok((2, "a".to_owned())));
    assert!(matches!(
        read[1],
        Err(Fault::Truncated {
            field: "dictionary name",
            ..
        })
    ));
    let count = Dictionary::read(
        View::over_retained(&[9, 0, 0, 0, 1, 1]),
        1252,
        NamePadding::Zero,
    );
    assert!(matches!(count, Err(Fault::Dictionary(_))));
}

#[test]
fn a_number_has_the_width_and_the_sign_of_its_type() {
    let ones = [0xff; 8];
    let mut slot = Vec::new();
    for type_code in [0x02, 0x03, 0x0a, 0x16, 0x06, 0x14, 0x10] {
        let (value, rest) = value(&mut slot, type_code, &ones, 1252).unwrap();
        let left = match type_code {
            0x10 => 7,
            0x02 => 6,
            0x06 | 0x14 => 0,
            _ => 4,
        };
        assert!(matches!(value, Value::Signed(-1)), "{type_code:#x}");
        assert_eq!(rest.len(), left, "{type_code:#x}");
    }
    let (value_bool, rest) = value(&mut slot, 0x0b, &ones, 1252).unwrap();
    assert!(matches!(value_bool, Value::Bool(-1)));
    assert_eq!(rest.len(), 6);
    for (type_code, expected, left) in [
        (0x11, 255_u64, 7),
        (0x12, 65_535, 6),
        (0x13, 4_294_967_295, 4),
        (0x17, 4_294_967_295, 4),
        (0x15, u64::MAX, 0),
    ] {
        let (value, rest) = value(&mut slot, type_code, &ones, 1252).unwrap();
        assert!(
            matches!(value, Value::Unsigned(got) if got == expected),
            "{type_code:#x}"
        );
        assert_eq!(rest.len(), left, "{type_code:#x}");
    }
    let (filetime, rest) = value(&mut slot, 0x40, &ones, 1252).unwrap();
    assert!(matches!(filetime, Value::Filetime(u64::MAX)));
    assert!(rest.is_empty());
    for type_code in [0x00, 0x01] {
        let (empty, rest) = value(&mut slot, type_code, &ones, 1252).unwrap();
        assert!(matches!(empty, Value::Empty), "{type_code:#x}");
        assert_eq!(rest.len(), 8, "{type_code:#x}");
    }
    let (unknown, rest) = value(&mut slot, 0x7f, &ones, 1252).unwrap();
    assert!(matches!(unknown, Value::Unknown));
    assert!(rest.is_empty());
    for (type_code, body) in [
        (0x04, 1.5_f32.to_le_bytes().to_vec()),
        (0x05, 1.5_f64.to_le_bytes().to_vec()),
        (0x07, 1.5_f64.to_le_bytes().to_vec()),
    ] {
        let (value, rest) = value(&mut slot, type_code, &body, 1252).unwrap();
        assert!(matches!(value, Value::Float(1.5)) && rest.is_empty());
    }
}

#[test]
fn text_states_its_size_in_bytes_and_unicode_text_in_code_units() {
    let mut slot = Vec::new();
    for (type_code, size, body, page) in [
        (0x1e, 3_u32, &b"ab\0\0"[..], 1252),
        (0x08, 3, b"ab\0\0", 65001),
        (0x1e, 6, b"a\0b\0\0\0\0\0", CODE_PAGE_UTF16),
        (0x1f, 3, b"a\0b\0\0\0\0\0", 1252),
    ] {
        let mut stored = size.to_le_bytes().to_vec();
        stored.extend_from_slice(body);
        let (value, rest) = value(&mut slot, type_code, &stored, page).unwrap();
        let Value::Text(text) = value else {
            panic!("{type_code:#x} is text");
        };
        assert_eq!(text.decode(), Ok("ab".to_owned()), "{type_code:#x}");
        assert!(rest.len() < 4 && rest.iter().all(|byte| *byte == 0));
    }
}

#[test]
fn text_decodes_in_its_code_page() {
    assert_eq!(text(&[0x80, 0], 1252), Ok("€".to_owned()));
    assert_eq!(text(&[0x93, 0xfa, 0], 932), Ok("日".to_owned()));
    assert_eq!(text("日\0".as_bytes(), 65001), Ok("日".to_owned()));
    assert_eq!(text(&[b'A', 0, 0, 0], CODE_PAGE_UTF16), Ok("A".to_owned()));
    for page in [1252, 65001, CODE_PAGE_UTF16] {
        assert_eq!(text(&[], page), Ok(String::new()));
    }
    assert_eq!(text(b"\xef\xbb\xbf\0", 1252), Ok("ï»¿".to_owned()));
    assert_eq!(
        text(&[0xff, 0xfe, 0, 0], CODE_PAGE_UTF16),
        Ok("\u{feff}".to_owned())
    );
    assert_eq!(text(b"ab", 1252), Err(Fault::Unterminated));
    assert_eq!(
        text(&[b'a', 0, b'b', 0], CODE_PAGE_UTF16),
        Err(Fault::Unterminated)
    );
    assert_eq!(
        text(&[b'a', 0, 0], CODE_PAGE_UTF16),
        Err(Fault::Encoding(CODE_PAGE_UTF16))
    );
    assert_eq!(
        text(&[0, 0xdc, 0, 0], CODE_PAGE_UTF16),
        Err(Fault::Encoding(CODE_PAGE_UTF16))
    );
    assert_eq!(text(&[0xff, 0], 65001), Err(Fault::Encoding(65001)));
    assert!(!reads_code_page(65000));
    assert!(matches!(
        text(&[0], 65000).map_err(CodecError::from),
        Err(CodecError::NotImplemented(detail)) if detail.contains("65000")
    ));
}

#[test]
fn a_blob_and_clipboard_data_are_the_bytes_after_their_size() {
    let mut slot = Vec::new();
    let body = [5, 0, 0, 0, 0xff, 0xff, 0xff, 0xff, 9, 0, 0, 0];
    let (blob, rest) = value(&mut slot, 0x41, &body, 1252).unwrap();
    assert!(matches!(blob, Value::Binary(data) if data.window() == &body[4..9]));
    assert_eq!(rest.len(), 3);
    let (clip, _) = value(&mut slot, 0x47, &body, 1252).unwrap();
    assert!(
        matches!(clip, Value::Clipboard { format: u32::MAX, data } if data.window() == [9]),
        "{clip:?}"
    );
    assert!(matches!(
        value(&mut slot, 0x47, &[3, 0, 0, 0, 1, 1, 1, 1], 1252),
        Err(Fault::Truncated {
            field: "clipboard format",
            ..
        })
    ));
}

fn vector(element: u16, body: &[u8]) -> Result<(u32, bool, Vec<u8>), Fault> {
    let mut slot = Vec::new();
    let (value, rest) = value(&mut slot, 0x1000 | element, body, 1252)?;
    let Value::Vector {
        len,
        code_page_text,
    } = value
    else {
        panic!("{element:#x} is an element type");
    };
    Ok((len, code_page_text, rest.to_vec()))
}

#[test]
fn a_vector_packs_numbers_and_pads_text_and_variants() {
    assert_eq!(
        vector(0x02, &[3, 0, 0, 0, 1, 0, 2, 0, 3, 0, 0, 0]),
        Ok((3, false, vec![0, 0]))
    );
    let text = b"\x02\0\0\0\x02\0\0\0a\0\0\0\x02\0\0\0b\0";
    assert_eq!(vector(0x1e, text), Ok((2, true, Vec::new())));
    let variants = b"\x02\0\0\0\x02\0\0\0\x07\0\0\0\x1e\0\0\0\x02\0\0\0b\0\0\0";
    assert_eq!(vector(0x0c, variants), Ok((2, true, Vec::new())));
    let mut nonzero = text.to_vec();
    nonzero[10] = 1;
    assert_eq!(vector(0x1e, &nonzero), Err(Fault::Padding));
    assert!(matches!(
        vector(0x02, &[9, 0, 0, 0, 1, 0]),
        Err(Fault::Truncated { .. })
    ));
}

#[test]
fn a_vector_without_element_bytes_ends_at_once() {
    for element in [0x00, 0x01, 0x7f] {
        assert_eq!(
            vector(element, &[0xff; 4]),
            Ok((u32::MAX, false, Vec::new()))
        );
    }
}

#[test]
fn a_code_page_is_a_two_byte_integer_with_zero_padding() {
    let page = |bytes: &[u8]| code_page(View::over_retained(bytes));
    assert_eq!(page(&[2, 0, 0, 0, 0xe9, 0xfd, 0, 0]), Ok(Some(65001)));
    assert_eq!(page(&[3, 0, 0, 0, 0xe9, 0xfd, 0, 0]), Ok(None));
    assert_eq!(page(&[2, 0, 1, 0, 0xe9, 0xfd, 0, 0]), Err(Fault::Padding));
    assert!(matches!(
        page(&[2, 0, 0, 0, 0xe9]),
        Err(Fault::Truncated {
            field: "code page",
            ..
        })
    ));
}
