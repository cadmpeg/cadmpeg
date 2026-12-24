// SPDX-License-Identifier: Apache-2.0
use super::*;
use cadmpeg_container::property_set::{DOCUMENT_SUMMARY_INFORMATION, USER_DEFINED_PROPERTIES};
use cadmpeg_core::decode::{DecodeArena, DecodePolicy};

const ROOT: Root = Root {
    name: "Set",
    namespace: "urn:set",
};
pub(in crate::metadata) const UTF8: u16 = 65001;
const UTF16: u16 = 1200;
const VT_I2: u16 = 2;
const VT_I4: u16 = 3;
pub(in crate::metadata) const VT_BOOL: u16 = 11;
const VT_LPSTR: u16 = 30;

fn padded(mut bytes: Vec<u8>) -> Vec<u8> {
    while !bytes.len().is_multiple_of(4) {
        bytes.push(0);
    }
    bytes
}

/// A typed value of the variant type `kind`.
pub(in crate::metadata) fn typed_value(kind: u16, payload: &[u8]) -> Vec<u8> {
    let mut value = kind.to_le_bytes().to_vec();
    value.extend([0, 0]);
    value.extend(payload);
    padded(value)
}

pub(in crate::metadata) fn i4_value(value: i32) -> Vec<u8> {
    typed_value(VT_I4, &value.to_le_bytes())
}

/// The character count of `text` with its terminator, and its bytes.
fn counted_text(text: &str, codepage: u16) -> (u32, Vec<u8>) {
    if codepage == UTF16 {
        let units = text.encode_utf16().chain([0]).collect::<Vec<_>>();
        let count = u32::try_from(units.len()).unwrap();
        (
            count,
            units.into_iter().flat_map(u16::to_le_bytes).collect(),
        )
    } else {
        let mut bytes = text.as_bytes().to_vec();
        bytes.push(0);
        (u32::try_from(bytes.len()).unwrap(), bytes)
    }
}

pub(in crate::metadata) fn text_value(text: &str, codepage: u16) -> Vec<u8> {
    let (_, bytes) = counted_text(text, codepage);
    let mut payload = u32::try_from(bytes.len()).unwrap().to_le_bytes().to_vec();
    payload.extend(bytes);
    typed_value(VT_LPSTR, &payload)
}

/// A property set of `values` and the dictionary `aliases`, which is its last
/// record.
fn property_set(codepage: u16, values: &[(u32, Vec<u8>)], aliases: &[(u32, &str)]) -> Vec<u8> {
    let mut dictionary = u32::try_from(aliases.len()).unwrap().to_le_bytes().to_vec();
    for (pid, name) in aliases {
        let (count, bytes) = counted_text(name, codepage);
        dictionary.extend(pid.to_le_bytes());
        dictionary.extend(count.to_le_bytes());
        dictionary.extend(bytes);
        if codepage == UTF16 {
            dictionary = padded(dictionary);
        }
    }
    let mut records = vec![(1, typed_value(VT_I2, &codepage.to_le_bytes()))];
    records.extend_from_slice(values);
    records.push((0, padded(dictionary)));
    let mut set = vec![0; 8 + records.len() * 8];
    set[4..8].copy_from_slice(&u32::try_from(records.len()).unwrap().to_le_bytes());
    for (index, (pid, body)) in records.iter().enumerate() {
        let start = u32::try_from(set.len()).unwrap();
        let entry = 8 + index * 8;
        set[entry..entry + 4].copy_from_slice(&pid.to_le_bytes());
        set[entry + 4..entry + 8].copy_from_slice(&start.to_le_bytes());
        set.extend(body);
    }
    let size = u32::try_from(set.len()).unwrap();
    set[..4].copy_from_slice(&size.to_le_bytes());
    set
}

/// A property set stream of `sets`.
fn stream(version: u16, sets: &[([u8; 16], Vec<u8>)]) -> Vec<u8> {
    let mut out = vec![0; 28 + sets.len() * 20];
    out[..2].copy_from_slice(&0xfffeu16.to_le_bytes());
    out[2..4].copy_from_slice(&version.to_le_bytes());
    out[24..28].copy_from_slice(&u32::try_from(sets.len()).unwrap().to_le_bytes());
    for (index, (fmtid, set)) in sets.iter().enumerate() {
        let start = u32::try_from(out.len()).unwrap();
        let descriptor = 28 + index * 20;
        out[descriptor..descriptor + 16].copy_from_slice(fmtid);
        out[descriptor + 16..descriptor + 20].copy_from_slice(&start.to_le_bytes());
        out.extend(set);
    }
    out
}

/// A stream of one property set, which holds user properties.
pub(in crate::metadata) fn user_stream(
    codepage: u16,
    values: &[(u32, Vec<u8>)],
    aliases: &[(u32, &str)],
) -> Vec<u8> {
    stream(
        1,
        &[(
            USER_DEFINED_PROPERTIES,
            property_set(codepage, values, aliases),
        )],
    )
}

/// A stream of a summary set and a set of user properties.
pub(in crate::metadata) fn summary_and_user_stream(
    values: &[(u32, Vec<u8>)],
    aliases: &[(u32, &str)],
) -> Vec<u8> {
    let aliases = std::iter::once((0, ""))
        .chain(aliases.iter().copied())
        .collect::<Vec<_>>();
    stream(
        0,
        &[
            (
                DOCUMENT_SUMMARY_INFORMATION,
                property_set(UTF8, &[], &[(0, "")]),
            ),
            (
                USER_DEFINED_PROPERTIES,
                property_set(UTF8, values, &aliases),
            ),
        ],
    )
}

fn read_stream(bytes: &[u8]) -> Result<Table, CodecError> {
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::service())?;
    oleps::table(&ctx, bytes)
}

/// The scalars that the records of `pid` store.
fn scalars(table: &Table, pid: u32) -> Vec<&AttributeValue> {
    table
        .values
        .iter()
        .filter(|value| value.pid == pid)
        .map(|value| match &value.stored {
            Stored::Scalar { value, .. } => value,
            _ => panic!("a scalar"),
        })
        .collect()
}

#[test]
fn legacy_utf8_and_utf16_preserve_saved_aliases_and_blank_values() {
    for cp in [UTF8, UTF16] {
        let source = user_stream(
            cp,
            &[(2, text_value("", cp)), (3, i4_value(-37))],
            &[(0, ""), (2, "日期"), (2, "Date"), (3, "Count")],
        );
        let table = read_stream(&source).unwrap();
        assert_eq!(table.aliases.len(), 3);
        assert_eq!(scalars(&table, 2), [&AttributeValue::String(String::new())]);
        assert_eq!(scalars(&table, 3), [&AttributeValue::Integer(-37)]);
    }
}

#[test]
fn legacy_rejects_bad_directory_bounds_alignment_order_and_overlap() {
    let source = user_stream(UTF8, &[(2, i4_value(7))], &[(2, "Alias")]);
    for (at, value) in [(52, u32::MAX), (60, 1), (60, 49), (68, 32)] {
        let mut bad = source.clone();
        bad[at..at + 4].copy_from_slice(&value.to_le_bytes());
        assert!(read_stream(&bad).is_err(), "{at}:{value}");
    }
}

#[test]
fn legacy_rejects_scalar_tail_bytes_and_missing_string_terminators() {
    let mut scalar = i4_value(7);
    scalar.extend([1, 0, 0, 0]);
    assert!(read_stream(&user_stream(UTF8, &[(2, scalar)], &[(2, "Alias")])).is_err());
    let mut value = text_value("abc", UTF8);
    *value.last_mut().unwrap() = 1;
    assert!(read_stream(&user_stream(UTF8, &[(2, value)], &[(2, "Alias")])).is_err());
}

#[test]
fn legacy_preserves_repeated_value_pids_for_sticky_projection_refusal() {
    let mut table = read_stream(&user_stream(
        UTF8,
        &[(2, i4_value(7)), (2, i4_value(7))],
        &[(2, "Alias")],
    ))
    .unwrap();
    assert_eq!(scalars(&table, 2).len(), 2);
    assert!(matches!(
        table.selections().collect::<Vec<_>>().as_slice(),
        [("Alias", Selection::SeveralValues(2))]
    ));
}

#[test]
fn legacy_does_not_guess_an_unsupported_codepage() {
    assert!(matches!(
        read_stream(&user_stream(65000, &[(2, i4_value(7))], &[(2, "Alias")])),
        Err(CodecError::NotImplemented(_))
    ));
}

#[test]
fn legacy_text_decodes_in_the_declared_codepage() {
    for (codepage, value, text) in [
        (1252, b"\x1e\0\0\0\x02\0\0\0\xe9\0\0\0", "é"),
        (932, b"\x1e\0\0\0\x03\0\0\0\x93\xfa\0\0", "日"),
        (1252, b"\x1f\0\0\0\x02\0\0\0\xe5\x65\0\0", "日"),
    ] {
        let source = user_stream(codepage, &[(2, value.to_vec())], &[(2, "Alias")]);
        let table = read_stream(&source).unwrap();
        assert_eq!(scalars(&table, 2), [&AttributeValue::String(text.into())]);
        assert_eq!(table.aliases[0].name, "Alias");
    }
}

#[test]
fn a_legacy_string_of_size_zero_is_empty_text() {
    for (codepage, kind) in [(UTF8, 0x1e), (UTF16, 0x1e), (1252, 0x1f)] {
        let value = vec![kind, 0, 0, 0, 0, 0, 0, 0];
        let table = read_stream(&user_stream(codepage, &[(2, value)], &[(2, "Alias")])).unwrap();
        assert_eq!(scalars(&table, 2), [&AttributeValue::String(String::new())]);
    }
}

#[test]
fn repeated_empty_administrative_dictionaries_are_not_one_owner() {
    assert!(read_stream(&user_stream(UTF8, &[(0, vec![0; 4])], &[])).is_err());
}

#[test]
fn a_formula_companion_and_an_equation_flag_mark_the_saved_result() {
    let mut stream = read_stream(&user_stream(
        UTF8,
        &[
            (2, i4_value(7)),
            (3, i4_value(9)),
            (0x0100_0003, text_value("formula", UTF8)),
        ],
        &[(2, "Literal"), (3, "Result")],
    ))
    .unwrap();
    let source = xml(
        r#"<property pid="2" name="Literal" IsEquation="False"><v:i4>7</v:i4></property><property pid="3" name="Result" IsEquation="True"><v:i4>9</v:i4><FPVals><v:i4>8</v:i4></FPVals></property>"#,
    );
    let arena = DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(source.as_bytes(), &arena, &DecodePolicy::service())
            .unwrap();
    let mut document = xml::table(&ctx, source.as_bytes(), &ROOT).unwrap();
    for table in [&mut stream, &mut document] {
        let read = table
            .selections()
            .map(|(name, selection)| match selection {
                Selection::Property(property) => {
                    (name.to_owned(), property.value.cloned(), property.formula)
                }
                _ => panic!("a property"),
            })
            .collect::<Vec<_>>();
        assert_eq!(
            read,
            [
                (
                    "Literal".to_owned(),
                    Some(AttributeValue::Integer(7)),
                    false
                ),
                ("Result".to_owned(), Some(AttributeValue::Integer(9)), true),
            ]
        );
    }
}

fn xml(records: &str) -> String {
    format!(
        r#"<s:Set xmlns:s="urn:set" xmlns:v="http://schemas.openxmlformats.org/officeDocument/2006/docPropsVTypes"><propertySection fmtid="{{{USER_DEFINED_FMTID}}}">{records}</propertySection></s:Set>"#
    )
}

#[test]
fn property_xml_respects_retained_byte_limits() {
    let source = xml(r#"<property pid="2" name="Alias"><v:lpstr>value</v:lpstr></property>"#);
    let arena = DecodeArena::new();
    let mut policy = DecodePolicy::service();
    policy.limits.max_retained_bytes = 1;
    let ctx = DecodeContext::new(&arena, &policy, cadmpeg_core::decode::DecodeDepth::Design);
    assert!(matches!(
        xml::table(&ctx, source.as_bytes(), &ROOT),
        Err(CodecError::ResourceLimit(_))
    ));
}

#[test]
fn saved_utf16_text_is_admitted_before_allocating_the_decoded_string() {
    let source = xml(r#"<property pid="2" name="Alias"><v:lpstr>scalar</v:lpstr></property>"#);
    let mut encoded = vec![255, 254];
    encoded.extend(source.encode_utf16().flat_map(u16::to_le_bytes));
    let arena = DecodeArena::new();
    let mut policy = DecodePolicy::service();
    policy.limits.max_retained_bytes = 1;
    let ctx = DecodeContext::new(&arena, &policy, cadmpeg_core::decode::DecodeDepth::Design);
    assert!(matches!(
        xml::table(&ctx, &encoded, &ROOT),
        Err(CodecError::ResourceLimit(_))
    ));
    assert!(matches!(
        oleps::table(
            &ctx,
            &user_stream(UTF16, &[(2, text_value("scalar", UTF16))], &[(2, "Alias")])
        ),
        Err(CodecError::ResourceLimit(_))
    ));
}
