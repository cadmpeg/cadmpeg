// SPDX-License-Identifier: Apache-2.0
//! The STEP encoding that the leading bytes of a file declare: a Part 21
//! exchange, a Part 26 HDF5 file, a Part 28 XML document, or an AP242 XML
//! model.

pub(crate) fn starts_with_step_magic(bytes: &[u8]) -> bool {
    starts_with_exchange_magic(bytes, b"ISO-10303-21;", false)
        || draft_exchange_offset(bytes).is_some()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Part21SchemaKind {
    Ifc,
    NonIfc,
    Unknown,
}

/// Returns whether a Part 21 prefix declares an `IFC*` schema in `FILE_SCHEMA`.
pub(crate) fn has_ifc_file_schema(bytes: &[u8]) -> bool {
    part21_schema_kind(bytes) == Part21SchemaKind::Ifc
}

/// Classifies the first `FILE_SCHEMA` string of a Part 21 prefix as IFC vs non-IFC.
pub(crate) fn part21_schema_kind(bytes: &[u8]) -> Part21SchemaKind {
    let mut at = 0;
    if !skip_part21_trivia(bytes, &mut at) {
        return Part21SchemaKind::Unknown;
    }
    for &expected in b"ISO-10303-21;" {
        while bytes.get(at).is_some_and(u8::is_ascii_control) {
            at += 1;
        }
        if !bytes
            .get(at)
            .is_some_and(|byte| byte.eq_ignore_ascii_case(&expected))
        {
            return Part21SchemaKind::Unknown;
        }
        at += 1;
    }
    let Some(header_kw) = read_part21_ident(bytes, &mut at) else {
        return Part21SchemaKind::Unknown;
    };
    if !header_kw.eq_ignore_ascii_case(b"HEADER") || !consume_part21_byte(bytes, &mut at, b';') {
        return Part21SchemaKind::Unknown;
    }
    loop {
        let Some(name) = read_part21_ident(bytes, &mut at) else {
            return Part21SchemaKind::Unknown;
        };
        if name.eq_ignore_ascii_case(b"ENDSEC") {
            return Part21SchemaKind::Unknown;
        }
        if name.eq_ignore_ascii_case(b"FILE_SCHEMA") {
            if !consume_part21_byte(bytes, &mut at, b'(')
                || !consume_part21_byte(bytes, &mut at, b'(')
                || !skip_part21_trivia(bytes, &mut at)
                || bytes.get(at) != Some(&b'\'')
            {
                return Part21SchemaKind::Unknown;
            }
            at += 1;
            let start = at;
            while let Some(&byte) = bytes.get(at) {
                if byte == b'\'' {
                    if bytes.get(at + 1) == Some(&b'\'') {
                        at += 2;
                        continue;
                    }
                    let stem = &bytes[start..at];
                    let stem = stem
                        .iter()
                        .position(|b| *b == b'{')
                        .map_or(stem, |idx| &stem[..idx]);
                    let trimmed = stem.trim_ascii();
                    let is_ifc = trimmed.len() >= 4
                        && trimmed[..3].eq_ignore_ascii_case(b"IFC")
                        && (trimmed[3].is_ascii_digit() || trimmed[3] == b'_');
                    return if is_ifc {
                        Part21SchemaKind::Ifc
                    } else {
                        Part21SchemaKind::NonIfc
                    };
                }
                at += 1;
            }
            return Part21SchemaKind::Unknown;
        }
        if !skip_part21_statement(bytes, &mut at) {
            return Part21SchemaKind::Unknown;
        }
    }
}

fn skip_part21_trivia(bytes: &[u8], at: &mut usize) -> bool {
    loop {
        while bytes
            .get(*at)
            .is_some_and(|byte| byte.is_ascii_control() || *byte == b' ')
        {
            *at += 1;
        }
        if bytes.get(*at..*at + 2) == Some(b"/*") {
            *at += 2;
            let Some(rel) = bytes[*at..].windows(2).position(|window| window == b"*/") else {
                return false;
            };
            *at += rel + 2;
            continue;
        }
        if bytes
            .get(*at..*at + 3)
            .is_some_and(|prefix| prefix == b"\\N\\" || prefix == b"\\F\\")
        {
            *at += 3;
            continue;
        }
        return *at < bytes.len();
    }
}

fn consume_part21_byte(bytes: &[u8], at: &mut usize, expected: u8) -> bool {
    if skip_part21_trivia(bytes, at) && bytes.get(*at) == Some(&expected) {
        *at += 1;
        true
    } else {
        false
    }
}

fn read_part21_ident<'a>(bytes: &'a [u8], at: &mut usize) -> Option<&'a [u8]> {
    if !skip_part21_trivia(bytes, at) {
        return None;
    }
    let start = *at;
    while bytes
        .get(*at)
        .is_some_and(|byte| byte.is_ascii_alphanumeric() || *byte == b'_' || *byte == b'-')
    {
        *at += 1;
    }
    (*at > start).then_some(&bytes[start..*at])
}

fn skip_part21_statement(bytes: &[u8], at: &mut usize) -> bool {
    while *at < bytes.len() {
        if !skip_part21_trivia(bytes, at) {
            return false;
        }
        match bytes[*at] {
            b';' => {
                *at += 1;
                return true;
            }
            b'\'' => {
                *at += 1;
                while *at < bytes.len() {
                    if bytes[*at] == b'\'' {
                        *at += 1;
                        if bytes.get(*at) == Some(&b'\'') {
                            *at += 1;
                            continue;
                        }
                        break;
                    }
                    *at += 1;
                }
            }
            _ => *at += 1,
        }
    }
    false
}

pub(crate) fn draft_exchange_offset(bytes: &[u8]) -> Option<usize> {
    if starts_with_exchange_magic(bytes, b"STEP;", true) {
        return Some(0);
    }
    let prefix_end = bytes
        .iter()
        .take_while(|byte| byte.is_ascii_alphanumeric() || **byte == b'_')
        .count();
    (bytes.first().is_some_and(u8::is_ascii_alphabetic)
        && matches!(bytes.get(prefix_end..prefix_end + 2), Some(b"/*" | b"!*"))
        && starts_with_exchange_magic(&bytes[prefix_end..], b"STEP;", true))
    .then_some(prefix_end)
}

fn starts_with_exchange_magic(bytes: &[u8], magic: &[u8], draft: bool) -> bool {
    let mut at = 0;
    loop {
        while bytes
            .get(at)
            .is_some_and(|byte| byte.is_ascii_control() || *byte == b' ')
        {
            at += 1;
        }
        if bytes.get(at..at + 2) == Some(b"/*") || (draft && bytes.get(at..at + 2) == Some(b"!*")) {
            let close = if bytes[at] == b'/' { b"*/" } else { b"*!" };
            at += 2;
            let Some(relative_end) = bytes[at..].windows(2).position(|window| window == close)
            else {
                return false;
            };
            at += relative_end + 2;
            continue;
        }
        if bytes
            .get(at..at + 3)
            .is_some_and(|prefix| prefix == b"\\N\\" || prefix == b"\\F\\")
        {
            at += 3;
            continue;
        }
        break;
    }
    for &expected_byte in magic {
        while bytes.get(at).is_some_and(u8::is_ascii_control) {
            at += 1;
        }
        if !bytes
            .get(at)
            .is_some_and(|byte| byte.eq_ignore_ascii_case(&expected_byte))
        {
            return false;
        }
        at += 1;
    }
    true
}

pub(crate) fn is_part26_hdf5(bytes: &[u8]) -> bool {
    const SIGNATURE: &[u8] = b"\x89HDF\r\n\x1a\n";
    if bytes.starts_with(SIGNATURE) {
        return true;
    }

    let mut offset = 512;
    while offset < bytes.len() {
        if bytes[offset..].starts_with(SIGNATURE) {
            return true;
        }
        let Some(next) = offset.checked_mul(2) else {
            break;
        };
        offset = next;
    }
    false
}

pub(crate) fn is_part28_xml(bytes: &[u8]) -> bool {
    let Some((local_name, attributes)) = xml_root(bytes) else {
        return false;
    };
    if local_name.eq_ignore_ascii_case(b"iso_10303_28")
        || ascii_starts_with(local_name, b"iso_10303_28_")
    {
        return true;
    }

    PART28_COMMON_NAMESPACES
        .iter()
        .any(|namespace| has_namespace_value(attributes, namespace))
}

const PART28_COMMON_NAMESPACES: [&[u8]; 3] = [
    b"urn:oid:1.0.10303.28.2.1.1",
    b"urn:iso:std:iso:10303:-28:ed-2:tech:XMLschema:common",
    b"urn:iso.org:standard:10303:part(28):version(2):xmlschema:common",
];

fn ascii_starts_with(value: &[u8], prefix: &[u8]) -> bool {
    value.len() >= prefix.len()
        && value[..prefix.len()]
            .iter()
            .zip(prefix)
            .all(|(value, prefix)| value.eq_ignore_ascii_case(prefix))
}

fn xml_root(bytes: &[u8]) -> Option<(&[u8], &[u8])> {
    let bytes = &bytes[..bytes.len().min(4096)];
    let (name, attributes) = xml_root_start_tag(bytes)?;
    let local_name = name
        .iter()
        .rposition(|byte| *byte == b':')
        .map_or(name, |separator| &name[separator + 1..]);
    Some((local_name, attributes))
}

fn xml_root_start_tag(bytes: &[u8]) -> Option<(&[u8], &[u8])> {
    let mut cursor = if bytes.starts_with(b"\xef\xbb\xbf") {
        3
    } else {
        0
    };
    loop {
        while bytes.get(cursor).is_some_and(u8::is_ascii_whitespace) {
            cursor += 1;
        }
        if bytes.get(cursor) != Some(&b'<') {
            return None;
        }
        if bytes.get(cursor + 1) == Some(&b'?') {
            let end = bytes
                .get(cursor + 2..)?
                .windows(2)
                .position(|window| window == b"?>")?
                + cursor
                + 2;
            cursor = end + 2;
            continue;
        }
        if bytes.get(cursor + 1..cursor + 4) == Some(b"!--") {
            let end = bytes
                .get(cursor + 4..)?
                .windows(3)
                .position(|window| window == b"-->")?
                + cursor
                + 4;
            cursor = end + 3;
            continue;
        }
        if bytes.get(cursor + 1) == Some(&b'!') {
            let end = bytes
                .get(cursor + 2..)?
                .iter()
                .position(|byte| *byte == b'>')?
                + cursor
                + 2;
            cursor = end + 1;
            continue;
        }
        break;
    }

    let tag_end = find_xml_tag_end(bytes, cursor + 1)?;
    let mut name_end = cursor + 1;
    while bytes
        .get(name_end)
        .is_some_and(|byte| !byte.is_ascii_whitespace() && *byte != b'/' && *byte != b'>')
    {
        name_end += 1;
    }
    if name_end == cursor + 1 {
        return None;
    }
    Some((&bytes[cursor + 1..name_end], &bytes[name_end..tag_end]))
}

fn find_xml_tag_end(bytes: &[u8], mut cursor: usize) -> Option<usize> {
    let mut quote = None;
    while let Some(byte) = bytes.get(cursor).copied() {
        match quote {
            Some(delimiter) if byte == delimiter => quote = None,
            Some(_) => {}
            None if byte == b'\'' || byte == b'"' => quote = Some(byte),
            None if byte == b'>' => return Some(cursor),
            None => {}
        }
        cursor += 1;
    }
    None
}

fn has_namespace_value(attributes: &[u8], expected: &[u8]) -> bool {
    xml_attribute_value(attributes, |name, value| {
        (name == b"xmlns" || name.starts_with(b"xmlns:")) && value == expected
    })
    .is_some()
}

fn xml_attribute_value(
    attributes: &[u8],
    mut matches: impl FnMut(&[u8], &[u8]) -> bool,
) -> Option<&[u8]> {
    let mut cursor = 0;
    while cursor < attributes.len() {
        while attributes.get(cursor).is_some_and(u8::is_ascii_whitespace) {
            cursor += 1;
        }
        if attributes.get(cursor).is_none_or(|byte| *byte == b'/') {
            break;
        }
        let name_start = cursor;
        while attributes
            .get(cursor)
            .is_some_and(|byte| !byte.is_ascii_whitespace() && *byte != b'=' && *byte != b'/')
        {
            cursor += 1;
        }
        let name = &attributes[name_start..cursor];
        while attributes.get(cursor).is_some_and(u8::is_ascii_whitespace) {
            cursor += 1;
        }
        if attributes.get(cursor) != Some(&b'=') {
            return None;
        }
        cursor += 1;
        while attributes.get(cursor).is_some_and(u8::is_ascii_whitespace) {
            cursor += 1;
        }
        let delimiter = *attributes.get(cursor)?;
        if delimiter != b'\'' && delimiter != b'"' {
            return None;
        }
        cursor += 1;
        let value_start = cursor;
        while attributes
            .get(cursor)
            .is_some_and(|byte| *byte != delimiter)
        {
            cursor += 1;
        }
        let value = &attributes[value_start..cursor];
        cursor += 1;
        if matches(name, value) {
            return Some(value);
        }
    }
    None
}

pub(crate) fn is_ap242_xml(bytes: &[u8]) -> bool {
    is_ap242_bo_model_xml(bytes) || is_ap242_domain_model_xml(bytes)
}

pub(crate) fn is_ap242_bo_model_xml(bytes: &[u8]) -> bool {
    is_uos_of(bytes, &BO_MODEL_SCHEMAS)
}

pub(crate) fn is_ap242_domain_model_xml(bytes: &[u8]) -> bool {
    is_uos_of(bytes, &DOMAIN_MODEL_SCHEMAS)
}

pub(crate) fn matched_ap242_xml_schema(bytes: &[u8]) -> Option<(&'static [u8], &'static str)> {
    let (local_name, attributes) = xml_root(bytes)?;
    if local_name != b"Uos" {
        return None;
    }
    BO_MODEL_SCHEMAS
        .iter()
        .chain(DOMAIN_MODEL_SCHEMAS.iter())
        .copied()
        .find(|(namespace, _)| has_namespace_value(attributes, namespace))
}

fn is_uos_of(bytes: &[u8], namespaces: &[(&[u8], &str)]) -> bool {
    let Some((local_name, attributes)) = xml_root(bytes) else {
        return false;
    };
    // BM-03: the published namespace must be bound on the Uos document
    // element. Text, comments, schemaLocation values, and local names do not
    // identify the alternate encoding.
    local_name == b"Uos"
        && namespaces
            .iter()
            .any(|(namespace, _)| has_namespace_value(attributes, namespace))
}

pub(crate) const BO_MODEL_ED1_NS: &str =
    "http://standards.iso.org/iso/ts/10303/-3001/-ed-1/tech/xml-schema/bo_model";
pub(crate) const BO_MODEL_ED2_NS: &str =
    "http://standards.iso.org/iso/ts/10303/-3001/-ed-2/tech/xml-schema/bo_model";
pub(crate) const DOMAIN_MODEL_ED1_NS: &str =
    "http://standards.iso.org/iso/ts/10303/-4442/-ed-1/tech/xml-schema/domain_model";
pub(crate) const DOMAIN_MODEL_ED3_NS: &str =
    "http://standards.iso.org/iso/ts/10303/-4442/ed-3/tech/xml-schema/domain_model";
pub(crate) const DOMAIN_MODEL_ED4_NS: &str =
    "https://standards.iso.org/iso/ts/10303/-4442/ed-4/tech/xml-schema/domain_model";
pub(crate) const DOMAIN_MODEL_ED5_NS: &str =
    "https://standards.iso.org/iso/ts/10303/-4442/ed-5/tech/xml-schema/domain_model";

const BO_MODEL_SCHEMAS: [(&[u8], &str); 2] = [
    (BO_MODEL_ED1_NS.as_bytes(), "10303-3001-ed-1"),
    (BO_MODEL_ED2_NS.as_bytes(), "10303-3001-ed-2"),
];

/// The target namespaces of the published ISO/TS 10303-4442 schemas. Edition 2
/// keeps the namespace of edition 1.
const DOMAIN_MODEL_SCHEMAS: [(&[u8], &str); 4] = [
    (DOMAIN_MODEL_ED1_NS.as_bytes(), "10303-4442-ed-1"),
    (DOMAIN_MODEL_ED3_NS.as_bytes(), "10303-4442-ed-3"),
    (DOMAIN_MODEL_ED4_NS.as_bytes(), "10303-4442-ed-4"),
    (DOMAIN_MODEL_ED5_NS.as_bytes(), "10303-4442-ed-5"),
];
