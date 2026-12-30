// SPDX-License-Identifier: Apache-2.0
//! Container opening and detection for ISO 16739 IFC (`.ifc`, `.ifczip`).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::path::Path;

use cadmpeg_container::{ArchiveSnapshot, MemberPath};
use cadmpeg_core::container::ContainerRole;
use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::Confidence;

use crate::dialect;

/// Result of classifying a Part 21 prefix's `FILE_SCHEMA` declaration.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ExchangeSchemaKind {
    /// Declares an `IFC*` schema identifier.
    Ifc,
    /// Declares a non-IFC schema identifier (such as a STEP AP schema).
    NonIfc,
    /// `FILE_SCHEMA` is absent, truncated, or unparseable in the inspected window.
    Unknown,
}

/// An opened IFC clear-text exchange and its physical packaging.
pub(crate) struct OpenedIfc<'a> {
    pub(crate) text: View<'a>,
    pub(crate) package: Package<'a>,
}

/// Physical packaging of an opened IFC document.
pub(crate) enum Package<'a> {
    Bare,
    Zip(ZipPackage<'a>),
}

/// Opened `.ifczip` archive and its selected root `.ifc` member.
pub(crate) struct ZipPackage<'a> {
    pub(crate) archive: ArchiveSnapshot<'a>,
    pub(crate) root_name: String,
    pub(crate) data_start: u64,
}

/// Detects whether `prefix` begins an IFC Part 21 stream, an `ifcXML`
/// document, or an `.ifczip` package.
pub(crate) fn detect(ctx: &DecodeContext<'_>, prefix: View<'_>) -> Result<Confidence, CodecError> {
    let bytes = prefix.window();
    if is_ifc_exchange(bytes) {
        return Ok(Confidence::High);
    }
    if is_ifcxml(bytes) {
        return Ok(Confidence::Medium);
    }
    if ArchiveSnapshot::footer_lists(ctx, bytes, names_root)? {
        return Ok(Confidence::Medium);
    }
    Ok(if ArchiveSnapshot::starts_with_member(bytes) {
        Confidence::Low
    } else {
        Confidence::No
    })
}

/// Whether a ZIP central directory names an IFC root member.
pub(crate) fn is_package(members: &[&str]) -> bool {
    members.iter().any(|name| names_root(name))
}

/// Whether a ZIP member name matches `.ifc` or `.ifcxml`.
pub(crate) fn names_root(name: &str) -> bool {
    has_ifc_extension(name) || has_ifcxml_extension(name)
}

/// Whether a ZIP member holds an IFC SPF exchange or an `ifcXML` document.
pub(crate) fn is_package_member(name: &str, start: Option<&[u8]>) -> bool {
    match start {
        Some(bytes) => {
            is_ifc_exchange(bytes)
                || is_ifcxml(bytes)
                || (has_ifc_extension(name)
                    && starts_with_part21_magic(bytes)
                    && exchange_schema_kind(bytes) != ExchangeSchemaKind::NonIfc)
        }
        None => names_root(name),
    }
}

/// Opens a bare `.ifc` stream or `.ifczip` package, refusing `ifcXML`.
pub(crate) fn open<'a>(
    ctx: &DecodeContext<'a>,
    source: View<'a>,
) -> Result<OpenedIfc<'a>, CodecError> {
    let bytes = source.window();
    if ArchiveSnapshot::is_archive(bytes, starts_with_part21_magic) {
        return open_zip(ctx, source);
    }
    if is_ifcxml(bytes) {
        return Err(dialect::refuse_ifcxml(
            "ifcXML encoding is not decoded; provide an ISO 10303-21 Part 21 .ifc file",
        ));
    }
    if !starts_with_part21_magic(bytes) {
        return Err(CodecError::WrongFormat(
            "missing ISO-10303-21 header magic for IFC".into(),
        ));
    }
    if exchange_schema_kind(bytes) == ExchangeSchemaKind::NonIfc {
        return Err(CodecError::WrongFormat(
            "Part 21 FILE_SCHEMA does not name an IFC schema".into(),
        ));
    }
    Ok(OpenedIfc {
        text: source,
        package: Package::Bare,
    })
}

fn open_zip<'a>(ctx: &DecodeContext<'a>, source: View<'a>) -> Result<OpenedIfc<'a>, CodecError> {
    let archive = ArchiveSnapshot::new(ctx, source)?;
    for entry in archive.entries() {
        if MemberPath::of(&entry.name) == MemberPath::Unsafe {
            return Err(CodecError::malformed(format_args!(
                "unsafe IFC ZIP entry path {:?}",
                entry.name
            )));
        }
    }
    let mut spf_roots = Vec::new();
    let mut xml_roots = Vec::new();
    for entry in archive.entries() {
        if entry.name.ends_with('/') {
            continue;
        }
        let start = archive.member_start(ctx, entry)?;
        let start_bytes = start.as_deref();
        if let Some(bytes) = start_bytes {
            if is_ifc_exchange(bytes)
                || (has_ifc_extension(&entry.name)
                    && starts_with_part21_magic(bytes)
                    && exchange_schema_kind(bytes) != ExchangeSchemaKind::NonIfc)
            {
                spf_roots.push(entry.name.clone());
            } else if is_ifcxml(bytes) {
                xml_roots.push(entry.name.clone());
            }
        } else if has_ifc_extension(&entry.name) {
            spf_roots.push(entry.name.clone());
        } else if has_ifcxml_extension(&entry.name) {
            xml_roots.push(entry.name.clone());
        }
    }
    let root_name = match sole_root(spf_roots)? {
        Some(name) => name,
        None if !xml_roots.is_empty() => {
            return Err(dialect::refuse_ifcxml(
                "IFCZIP archive holds an ifcXML member without a Part 21 .ifc member",
            ));
        }
        None => {
            return Err(CodecError::WrongFormat(
                "IFCZIP archive contains no IFC Part 21 member".into(),
            ));
        }
    };
    let text = archive.open(ctx, &root_name)?;
    if is_ifcxml(text.window()) {
        return Err(dialect::refuse_ifcxml(
            "IFCZIP root member uses ifcXML encoding",
        ));
    }
    if !starts_with_part21_magic(text.window()) {
        return Err(CodecError::WrongFormat(
            "IFCZIP root member is missing ISO-10303-21 header magic".into(),
        ));
    }
    if exchange_schema_kind(text.window()) == ExchangeSchemaKind::NonIfc {
        return Err(CodecError::WrongFormat(
            "IFCZIP root member FILE_SCHEMA does not name an IFC schema".into(),
        ));
    }
    let data_start = archive
        .entry(&root_name)
        .and_then(|entry| entry.data_start)
        .ok_or_else(|| CodecError::malformed("IFCZIP root has no readable local frame"))?;
    Ok(OpenedIfc {
        text,
        package: Package::Zip(ZipPackage {
            archive,
            root_name,
            data_start,
        }),
    })
}

fn sole_root(mut names: Vec<String>) -> Result<Option<String>, CodecError> {
    const LISTED: usize = 16;
    let count = names.len();
    if count > 1 {
        names.truncate(LISTED);
        return Err(CodecError::NotImplemented(format!(
            "IFCZIP package with {count} root exchanges; it needs one: {names:?}"
        )));
    }
    Ok(names.pop())
}

/// Classifies a member inside an `.ifczip` archive.
pub(crate) fn classify_entry(name: &str, root_name: &str) -> ContainerRole {
    match name {
        _ if name == root_name => ContainerRole::RootExchange,
        _ if name.ends_with('/') => ContainerRole::Directory,
        _ if has_ifc_extension(name) || has_ifcxml_extension(name) => {
            ContainerRole::SubsidiaryExchange
        }
        _ if extension_is(name, "zip") => ContainerRole::NestedArchive,
        _ => ContainerRole::Ancillary,
    }
}

/// Returns true when `bytes` is a Part 21 clear-text stream declaring an `IFC*` schema.
pub(crate) fn is_ifc_exchange(bytes: &[u8]) -> bool {
    exchange_schema_kind(bytes) == ExchangeSchemaKind::Ifc
}

/// Inspects the Part 21 `HEADER` section in `bytes` to classify `FILE_SCHEMA`.
pub(crate) fn exchange_schema_kind(bytes: &[u8]) -> ExchangeSchemaKind {
    let Some(mut at) = skip_part21_magic(bytes) else {
        return ExchangeSchemaKind::Unknown;
    };
    if !consume_keyword(bytes, &mut at, b"HEADER") {
        return ExchangeSchemaKind::Unknown;
    }
    if !consume_byte(bytes, &mut at, b';') {
        return ExchangeSchemaKind::Unknown;
    }
    loop {
        if !skip_trivia(bytes, &mut at) {
            return ExchangeSchemaKind::Unknown;
        }
        let Some(name) = read_ident(bytes, &mut at) else {
            return ExchangeSchemaKind::Unknown;
        };
        if name.eq_ignore_ascii_case(b"ENDSEC") {
            return ExchangeSchemaKind::Unknown;
        }
        if name.eq_ignore_ascii_case(b"FILE_SCHEMA") {
            return classify_file_schema_args(bytes, at);
        }
        if !skip_to_semicolon(bytes, &mut at) {
            return ExchangeSchemaKind::Unknown;
        }
    }
}

fn classify_file_schema_args(bytes: &[u8], mut at: usize) -> ExchangeSchemaKind {
    if !consume_byte(bytes, &mut at, b'(') || !consume_byte(bytes, &mut at, b'(') {
        return ExchangeSchemaKind::Unknown;
    }
    if !skip_trivia(bytes, &mut at) || bytes.get(at) != Some(&b'\'') {
        return ExchangeSchemaKind::Unknown;
    }
    let Some(start) = at.checked_add(1) else {
        return ExchangeSchemaKind::Unknown;
    };
    at = start;
    while let Some(&byte) = bytes.get(at) {
        if byte == b'\'' {
            if at.checked_add(1).and_then(|next| bytes.get(next)) == Some(&b'\'') {
                let Some(next) = at.checked_add(2) else {
                    return ExchangeSchemaKind::Unknown;
                };
                at = next;
                continue;
            }
            let Some(raw_schema) = bytes.get(start..at) else {
                return ExchangeSchemaKind::Unknown;
            };
            let Ok(schema) = std::str::from_utf8(raw_schema) else {
                return ExchangeSchemaKind::NonIfc;
            };
            return if dialect::is_ifc_schema_identifier(schema) {
                ExchangeSchemaKind::Ifc
            } else {
                ExchangeSchemaKind::NonIfc
            };
        }
        let Some(next) = at.checked_add(1) else {
            return ExchangeSchemaKind::Unknown;
        };
        at = next;
    }
    ExchangeSchemaKind::Unknown
}

/// Whether `bytes` opens with the ISO 10303-21 clear-text magic.
pub(crate) fn starts_with_part21_magic(bytes: &[u8]) -> bool {
    skip_part21_magic(bytes).is_some()
}

fn skip_part21_magic(bytes: &[u8]) -> Option<usize> {
    let mut at: usize = 0;
    if !skip_trivia(bytes, &mut at) {
        return None;
    }
    for &expected in b"ISO-10303-21;" {
        while bytes.get(at).is_some_and(u8::is_ascii_control) {
            at = at.checked_add(1)?;
        }
        if !bytes
            .get(at)
            .is_some_and(|byte| byte.eq_ignore_ascii_case(&expected))
        {
            return None;
        }
        at = at.checked_add(1)?;
    }
    Some(at)
}

fn advance(at: &mut usize, step: usize) -> bool {
    let Some(next) = (*at).checked_add(step) else {
        return false;
    };
    *at = next;
    true
}

fn skip_trivia(bytes: &[u8], at: &mut usize) -> bool {
    loop {
        while bytes
            .get(*at)
            .is_some_and(|byte| byte.is_ascii_control() || *byte == b' ')
        {
            if !advance(at, 1) {
                return false;
            }
        }
        let Some(rest) = bytes.get(*at..) else {
            return false;
        };
        if let Some(after_open) = rest.strip_prefix(b"/*") {
            let Some(rel) = after_open.windows(2).position(|window| window == b"*/") else {
                return false;
            };
            let Some(step) = rel.checked_add(4) else {
                return false;
            };
            if !advance(at, step) {
                return false;
            }
            continue;
        }
        if rest.starts_with(b"\\N\\") || rest.starts_with(b"\\F\\") {
            if !advance(at, 3) {
                return false;
            }
            continue;
        }
        return *at < bytes.len();
    }
}

fn consume_byte(bytes: &[u8], at: &mut usize, expected: u8) -> bool {
    if !skip_trivia(bytes, at) {
        return false;
    }
    bytes.get(*at) == Some(&expected) && advance(at, 1)
}

fn consume_keyword(bytes: &[u8], at: &mut usize, keyword: &[u8]) -> bool {
    let Some(ident) = read_ident(bytes, at) else {
        return false;
    };
    ident.eq_ignore_ascii_case(keyword)
}

fn read_ident<'a>(bytes: &'a [u8], at: &mut usize) -> Option<&'a [u8]> {
    if !skip_trivia(bytes, at) {
        return None;
    }
    let start = *at;
    while bytes
        .get(*at)
        .is_some_and(|byte| byte.is_ascii_alphanumeric() || *byte == b'_' || *byte == b'-')
    {
        if !advance(at, 1) {
            return None;
        }
    }
    (*at > start).then(|| bytes.get(start..*at)).flatten()
}

fn skip_to_semicolon(bytes: &[u8], at: &mut usize) -> bool {
    while *at < bytes.len() {
        if !skip_trivia(bytes, at) {
            return false;
        }
        let Some(&byte) = bytes.get(*at) else {
            return false;
        };
        match byte {
            b';' => {
                return advance(at, 1);
            }
            b'\'' => {
                if !advance(at, 1) {
                    return false;
                }
                while let Some(&inner) = bytes.get(*at) {
                    if inner == b'\'' {
                        if !advance(at, 1) {
                            return false;
                        }
                        if bytes.get(*at) == Some(&b'\'') {
                            if !advance(at, 1) {
                                return false;
                            }
                            continue;
                        }
                        break;
                    }
                    if !advance(at, 1) {
                        return false;
                    }
                }
            }
            _ => {
                if !advance(at, 1) {
                    return false;
                }
            }
        }
    }
    false
}

/// Whether `bytes` begins an ISO 16739 `ifcXML` document.
pub(crate) fn is_ifcxml(bytes: &[u8]) -> bool {
    let Some((local_name, attributes)) = xml_root(bytes) else {
        return false;
    };
    if local_name.eq_ignore_ascii_case(b"ifcXML") {
        return true;
    }
    local_name == b"uos"
        && IFCXML_NAMESPACES
            .iter()
            .any(|ns| has_namespace_value(attributes, ns))
}

const IFCXML_NAMESPACES: [&[u8]; 3] = [
    b"http://www.iai-tech.org/ifcXML/IFC2x3/FINAL",
    b"http://www.buildingsmart-tech.org/ifcXML/IFC4/Add2",
    b"https://standards.buildingsmart.org/IFC/RELEASE/IFC4_3",
];

fn xml_root(bytes: &[u8]) -> Option<(&[u8], &[u8])> {
    let bytes = &bytes[..bytes.len().min(4096)];
    let mut cursor = if bytes.starts_with(b"\xef\xbb\xbf") {
        3
    } else {
        0
    };
    loop {
        while bytes.get(cursor).is_some_and(u8::is_ascii_whitespace) {
            cursor = cursor.checked_add(1)?;
        }
        let rest = bytes.get(cursor..)?;
        if !rest.starts_with(b"<") {
            return None;
        }
        if let Some(body) = rest.strip_prefix(b"<?") {
            let rel = body.windows(2).position(|w| w == b"?>")?;
            let step = rel.checked_add(4)?;
            cursor = cursor.checked_add(step)?;
            continue;
        }
        if let Some(body) = rest.strip_prefix(b"<!--") {
            let rel = body.windows(3).position(|w| w == b"-->")?;
            let step = rel.checked_add(7)?;
            cursor = cursor.checked_add(step)?;
            continue;
        }
        if let Some(body) = rest.strip_prefix(b"<!") {
            let rel = body.iter().position(|b| *b == b'>')?;
            let step = rel.checked_add(3)?;
            cursor = cursor.checked_add(step)?;
            continue;
        }
        break;
    }
    let name_start = cursor.checked_add(1)?;
    let tag_end = find_xml_tag_end(bytes, name_start)?;
    let mut name_end = name_start;
    while bytes
        .get(name_end)
        .is_some_and(|b| !b.is_ascii_whitespace() && *b != b'/' && *b != b'>')
    {
        name_end = name_end.checked_add(1)?;
    }
    if name_end == name_start {
        return None;
    }
    let name = bytes.get(name_start..name_end)?;
    let local = match name.iter().rposition(|b| *b == b':') {
        Some(sep) => name.get(sep.checked_add(1)?..)?,
        None => name,
    };
    Some((local, bytes.get(name_end..tag_end)?))
}

fn find_xml_tag_end(bytes: &[u8], mut cursor: usize) -> Option<usize> {
    let mut quote = None;
    while let Some(&byte) = bytes.get(cursor) {
        match quote {
            Some(delim) if byte == delim => quote = None,
            Some(_) => {}
            None if byte == b'\'' || byte == b'"' => quote = Some(byte),
            None if byte == b'>' => return Some(cursor),
            None => {}
        }
        cursor = cursor.checked_add(1)?;
    }
    None
}

fn has_namespace_value(attributes: &[u8], expected_prefix: &[u8]) -> bool {
    let mut cursor = 0;
    while cursor < attributes.len() {
        while attributes.get(cursor).is_some_and(u8::is_ascii_whitespace) {
            if !advance(&mut cursor, 1) {
                return false;
            }
        }
        if attributes.get(cursor).is_none_or(|b| *b == b'/') {
            break;
        }
        let name_start = cursor;
        while attributes
            .get(cursor)
            .is_some_and(|b| !b.is_ascii_whitespace() && *b != b'=' && *b != b'/')
        {
            if !advance(&mut cursor, 1) {
                return false;
            }
        }
        let Some(name) = attributes.get(name_start..cursor) else {
            return false;
        };
        while attributes.get(cursor).is_some_and(u8::is_ascii_whitespace) {
            if !advance(&mut cursor, 1) {
                return false;
            }
        }
        if attributes.get(cursor) != Some(&b'=') {
            return false;
        }
        if !advance(&mut cursor, 1) {
            return false;
        }
        while attributes.get(cursor).is_some_and(u8::is_ascii_whitespace) {
            if !advance(&mut cursor, 1) {
                return false;
            }
        }
        let Some(&delim) = attributes.get(cursor) else {
            return false;
        };
        if delim != b'\'' && delim != b'"' {
            return false;
        }
        if !advance(&mut cursor, 1) {
            return false;
        }
        let value_start = cursor;
        while attributes.get(cursor).is_some_and(|b| *b != delim) {
            if !advance(&mut cursor, 1) {
                return false;
            }
        }
        let Some(value) = attributes.get(value_start..cursor) else {
            return false;
        };
        let Some(next) = cursor.checked_add(1) else {
            return false;
        };
        cursor = next;
        if (name == b"xmlns" || name.starts_with(b"xmlns:")) && value.starts_with(expected_prefix) {
            return true;
        }
    }
    false
}

fn has_ifc_extension(name: &str) -> bool {
    extension_is(name, "ifc")
}

fn has_ifcxml_extension(name: &str) -> bool {
    extension_is(name, "ifcxml")
}

fn extension_is(name: &str, expected: &str) -> bool {
    Path::new(name)
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case(expected))
}
