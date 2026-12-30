// SPDX-License-Identifier: Apache-2.0
//! The STEP encoding that the leading bytes of a file declare: a Part 21
//! exchange, a Part 26 HDF5 file, a Part 28 XML document, or an AP242 XML
//! model.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

#[inline]
fn advance(cursor: &mut usize, delta: usize) -> bool {
    let Some(next) = cursor.checked_add(delta) else {
        return false;
    };
    *cursor = next;
    true
}

#[inline]
fn slice_from(bytes: &[u8], at: usize, len: usize) -> Option<&[u8]> {
    bytes.get(at..at.checked_add(len)?)
}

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
    let mut at = 0_usize;
    if !skip_part21_trivia(bytes, &mut at) {
        return Part21SchemaKind::Unknown;
    }
    for &expected in b"ISO-10303-21;" {
        while bytes.get(at).is_some_and(u8::is_ascii_control) {
            if !advance(&mut at, 1_usize) {
                return Part21SchemaKind::Unknown;
            }
        }
        if !bytes
            .get(at)
            .is_some_and(|byte| byte.eq_ignore_ascii_case(&expected))
        {
            return Part21SchemaKind::Unknown;
        }
        if !advance(&mut at, 1_usize) {
            return Part21SchemaKind::Unknown;
        }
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
            if !advance(&mut at, 1_usize) {
                return Part21SchemaKind::Unknown;
            }
            let start = at;
            while let Some(&byte) = bytes.get(at) {
                if byte == b'\'' {
                    if at.checked_add(1_usize).and_then(|n| bytes.get(n)) == Some(&b'\'') {
                        if !advance(&mut at, 2_usize) {
                            return Part21SchemaKind::Unknown;
                        }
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
                if !advance(&mut at, 1_usize) {
                    return Part21SchemaKind::Unknown;
                }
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
            if !advance(at, 1_usize) {
                return false;
            }
        }
        if slice_from(bytes, *at, 2_usize) == Some(b"/*") {
            if !advance(at, 2_usize) {
                return false;
            }
            let Some(rel) = bytes
                .get(*at..)
                .and_then(|rest| rest.windows(2).position(|window| window == b"*/"))
            else {
                return false;
            };
            let Some(skip) = rel.checked_add(2_usize) else {
                return false;
            };
            if !advance(at, skip) {
                return false;
            }
            continue;
        }
        if slice_from(bytes, *at, 3_usize)
            .is_some_and(|prefix| prefix == b"\\N\\" || prefix == b"\\F\\")
        {
            if !advance(at, 3_usize) {
                return false;
            }
            continue;
        }
        return *at < bytes.len();
    }
}

fn consume_part21_byte(bytes: &[u8], at: &mut usize, expected: u8) -> bool {
    if skip_part21_trivia(bytes, at) && bytes.get(*at) == Some(&expected) {
        advance(at, 1_usize)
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
        if !advance(at, 1_usize) {
            return None;
        }
    }
    (*at > start).then_some(bytes.get(start..*at)?)
}

fn skip_part21_statement(bytes: &[u8], at: &mut usize) -> bool {
    while *at < bytes.len() {
        if !skip_part21_trivia(bytes, at) {
            return false;
        }
        match bytes[*at] {
            b';' => return advance(at, 1_usize),
            b'\'' => {
                if !advance(at, 1_usize) {
                    return false;
                }
                while *at < bytes.len() {
                    if bytes[*at] == b'\'' {
                        if !advance(at, 1_usize) {
                            return false;
                        }
                        if bytes.get(*at) == Some(&b'\'') {
                            if !advance(at, 1_usize) {
                                return false;
                            }
                            continue;
                        }
                        break;
                    }
                    if !advance(at, 1_usize) {
                        return false;
                    }
                }
            }
            _ => {
                if !advance(at, 1_usize) {
                    return false;
                }
            }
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
        && matches!(slice_from(bytes, prefix_end, 2_usize), Some(b"/*" | b"!*"))
        && starts_with_exchange_magic(&bytes[prefix_end..], b"STEP;", true))
    .then_some(prefix_end)
}

fn starts_with_exchange_magic(bytes: &[u8], magic: &[u8], draft: bool) -> bool {
    let mut at = 0_usize;
    loop {
        while bytes
            .get(at)
            .is_some_and(|byte| byte.is_ascii_control() || *byte == b' ')
        {
            if !advance(&mut at, 1_usize) {
                return false;
            }
        }
        let pair = slice_from(bytes, at, 2_usize);
        if pair == Some(b"/*") || (draft && pair == Some(b"!*")) {
            let close = if bytes[at] == b'/' { b"*/" } else { b"*!" };
            if !advance(&mut at, 2_usize) {
                return false;
            }
            let Some(relative_end) = bytes
                .get(at..)
                .and_then(|rest| rest.windows(2).position(|window| window == close))
            else {
                return false;
            };
            let Some(skip) = relative_end.checked_add(2_usize) else {
                return false;
            };
            if !advance(&mut at, skip) {
                return false;
            }
            continue;
        }
        if slice_from(bytes, at, 3_usize)
            .is_some_and(|prefix| prefix == b"\\N\\" || prefix == b"\\F\\")
        {
            if !advance(&mut at, 3_usize) {
                return false;
            }
            continue;
        }
        break;
    }
    for &expected_byte in magic {
        while bytes.get(at).is_some_and(u8::is_ascii_control) {
            if !advance(&mut at, 1_usize) {
                return false;
            }
        }
        if !bytes
            .get(at)
            .is_some_and(|byte| byte.eq_ignore_ascii_case(&expected_byte))
        {
            return false;
        }
        if !advance(&mut at, 1_usize) {
            return false;
        }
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
        .and_then(|separator| name.get(separator.checked_add(1_usize)?..))
        .unwrap_or(name);
    Some((local_name, attributes))
}

fn xml_root_start_tag(bytes: &[u8]) -> Option<(&[u8], &[u8])> {
    let mut cursor = if bytes.starts_with(b"\xef\xbb\xbf") {
        3_usize
    } else {
        0_usize
    };
    loop {
        while bytes.get(cursor).is_some_and(u8::is_ascii_whitespace) {
            cursor = cursor.checked_add(1_usize)?;
        }
        if bytes.get(cursor) != Some(&b'<') {
            return None;
        }
        let next = cursor.checked_add(1_usize)?;
        if bytes.get(next) == Some(&b'?') {
            let body = cursor.checked_add(2_usize)?;
            let rel = bytes
                .get(body..)?
                .windows(2)
                .position(|window| window == b"?>")?;
            cursor = body.checked_add(rel)?.checked_add(2_usize)?;
            continue;
        }
        if slice_from(bytes, next, 3_usize) == Some(b"!--") {
            let body = cursor.checked_add(4_usize)?;
            let rel = bytes
                .get(body..)?
                .windows(3)
                .position(|window| window == b"-->")?;
            cursor = body.checked_add(rel)?.checked_add(3_usize)?;
            continue;
        }
        if bytes.get(next) == Some(&b'!') {
            let body = cursor.checked_add(2_usize)?;
            let rel = bytes.get(body..)?.iter().position(|byte| *byte == b'>')?;
            cursor = body.checked_add(rel)?.checked_add(1_usize)?;
            continue;
        }
        break;
    }

    let name_start = cursor.checked_add(1_usize)?;
    let tag_end = find_xml_tag_end(bytes, name_start)?;
    let mut name_end = name_start;
    while bytes
        .get(name_end)
        .is_some_and(|byte| !byte.is_ascii_whitespace() && *byte != b'/' && *byte != b'>')
    {
        name_end = name_end.checked_add(1_usize)?;
    }
    if name_end == name_start {
        return None;
    }
    Some((
        bytes.get(name_start..name_end)?,
        bytes.get(name_end..tag_end)?,
    ))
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
        cursor = cursor.checked_add(1_usize)?;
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
    let mut cursor = 0_usize;
    while cursor < attributes.len() {
        while attributes.get(cursor).is_some_and(u8::is_ascii_whitespace) {
            cursor = cursor.checked_add(1_usize)?;
        }
        if attributes.get(cursor).is_none_or(|byte| *byte == b'/') {
            break;
        }
        let name_start = cursor;
        while attributes
            .get(cursor)
            .is_some_and(|byte| !byte.is_ascii_whitespace() && *byte != b'=' && *byte != b'/')
        {
            cursor = cursor.checked_add(1_usize)?;
        }
        let name = attributes.get(name_start..cursor)?;
        while attributes.get(cursor).is_some_and(u8::is_ascii_whitespace) {
            cursor = cursor.checked_add(1_usize)?;
        }
        if attributes.get(cursor) != Some(&b'=') {
            return None;
        }
        cursor = cursor.checked_add(1_usize)?;
        while attributes.get(cursor).is_some_and(u8::is_ascii_whitespace) {
            cursor = cursor.checked_add(1_usize)?;
        }
        let delimiter = *attributes.get(cursor)?;
        if delimiter != b'\'' && delimiter != b'"' {
            return None;
        }
        cursor = cursor.checked_add(1_usize)?;
        let value_start = cursor;
        while attributes
            .get(cursor)
            .is_some_and(|byte| *byte != delimiter)
        {
            cursor = cursor.checked_add(1_usize)?;
        }
        let value = attributes.get(value_start..cursor)?;
        cursor = cursor.checked_add(1_usize)?;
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
