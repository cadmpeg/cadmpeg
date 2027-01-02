// SPDX-License-Identifier: Apache-2.0
//! The VBA project of a scene (`ironcad.md` §1.8).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use std::collections::BTreeMap;

use cadmpeg_container::compound::CompoundSnapshot;
use cadmpeg_core::decode::{u64_from_index, DecodeContext, View};
use cadmpeg_core::text::{attribute_text_checked, NonBlankString};
use cadmpeg_core::CodecError;
use cadmpeg_ir::CadIr;

use crate::container::{self, Spare};
use crate::loss::IronCadLossCode;

const PRESENCE: &str = "Vba";
const DIRECTORY: &str = "apc/The VBA Project/_VBA_Project/VBA/dir";
const MODULE: &str = "apc/The VBA Project/_VBA_Project/VBA/ThisDocument";
const VERSION_HEADER: &str = "apc/The VBA Project/_VBA_Project/VBA/_VBA_PROJECT";
const PROJECT: &str = "apc/The VBA Project/_VBA_Project/PROJECT";
const MODULE_NAMES: &str = "apc/The VBA Project/_VBA_Project/PROJECTwm";
const HOST_DATA: &str = "apc/The VBA Project/VBA Project Data";
const HOST_ITEMS: &str = "apc/The VBA Project/Host Project Items";

/// The host streams that hold only `u32` records, with the value that each
/// record has in a project without a signature or a control.
const SWITCHES: [(&str, &[(u16, u32)]); 7] = [
    (
        "apc/The VBA Project/VBA Project Signature",
        &[(0x01cd, 0)],
    ),
    (
        "apc/The VBA Project/Host Project Item Names/Host Project Item List Data",
        &[(0x0136, 0), (0x0140, 2)],
    ),
    (
        "apc/The VBA Project/Host Project Item Names/Project_Data_CurVer",
        &[(0x012c, 1)],
    ),
    (
        "apc/The VBA Project/Host Project Item Names/ThisDocument/Project Item Data",
        &[(0x014a, 1)],
    ),
    (
        "apc/The VBA Project/Host Project Item Names/ThisDocument/Control List Data/Control List Data",
        &[(0x00d2, 0), (0x00dc, 0), (0x00e6, 0), (0x00f0, 1)],
    ),
    (
        "apc/The VBA Project/Host Project Item Names/ThisDocument/Control List Data/Control_Data_CurVer",
        &[(0x00c8, 1)],
    ),
    (
        "apc/The VBA Project/Host Project Item Names/ThisDocument/ReqControl List Data/ReqControl List Data",
        &[(0x0262, 0)],
    ),
];

const DOCUMENT_MODULE: &str = "ThisDocument";

const MODULE_SOURCE: &str = "Attribute VB_Name = \"ThisDocument\"\r\n\
    Attribute VB_Base = \"0{3DE05005-922D-11CF-AC2E-00A024581E5C}\"\r\n\
    Attribute VB_GlobalNameSpace = False\r\n\
    Attribute VB_Creatable = False\r\n\
    Attribute VB_PredeclaredId = True\r\n\
    Attribute VB_Exposed = True\r\n\
    Attribute VB_TemplateDerived = False\r\n\
    Attribute VB_Customizable = True\r\n";

const HOST_CLASS: &str = "{3DE03008-922D-11CF-AC2E-00A024581E5C}";
const DOCUMENT_BASE_CLASS: &str = "{3DE05005-922D-11CF-AC2E-00A024581E5C}";

/// The decompressed size of one MS-OVBA chunk.
const CHUNK: usize = 4096;

/// Whether `path` names a stream that [`project`] decodes or charges.
pub(crate) fn reads(path: &str) -> bool {
    [
        PRESENCE,
        DIRECTORY,
        MODULE,
        VERSION_HEADER,
        PROJECT,
        MODULE_NAMES,
        HOST_DATA,
        HOST_ITEMS,
    ]
    .into_iter()
    .chain(SWITCHES.map(|(name, _)| name))
    .any(|name| path.eq_ignore_ascii_case(name))
}

/// States the identity of the VBA project on the source of `ir`. A stream
/// that holds macro source, a signature, a control, a protection setting, or
/// any other content that §1.8 does not give stays undecoded.
pub(crate) fn project(
    ctx: &DecodeContext<'_>,
    snapshot: &CompoundSnapshot<'_>,
    ir: &mut CadIr,
    spare: &mut Spare,
) -> Result<(), CodecError> {
    let Some(source) = ir.source.as_mut() else {
        return Ok(());
    };
    let attributes = &mut source.attributes;
    container::spare_stream(ctx, snapshot, PRESENCE, spare, |stream| {
        Ok(presence(stream))
    })?;
    for (name, values) in SWITCHES {
        container::spare_stream(ctx, snapshot, name, spare, |stream| {
            Ok(switches(stream, values))
        })?;
    }
    container::spare_stream(ctx, snapshot, VERSION_HEADER, spare, |stream| {
        Ok(version_header(stream))
    })?;
    container::spare_stream(ctx, snapshot, MODULE_NAMES, spare, |stream| {
        Ok(module_names(stream))
    })?;
    let directory = container::spare_stream(ctx, snapshot, DIRECTORY, spare, |stream| {
        Ok(directory(stream).and_then(|read| {
            let version = format!("{}.{}", read.version.0, read.version.1);
            state(
                ctx,
                attributes,
                &[
                    ("vba_project_name", &read.name),
                    ("vba_project_version", &version),
                    ("vba_reference", &read.reference),
                ],
            )?;
            Ok(read)
        }))
    })?;
    container::spare_stream(ctx, snapshot, MODULE, spare, |stream| {
        Ok(match &directory {
            Some(directory) => module(stream, directory.source_offset),
            None => Err("the `dir` stream that locates its source is not decoded".to_owned()),
        })
    })?;
    container::spare_stream(ctx, snapshot, PROJECT, spare, |stream| {
        Ok(match &directory {
            Some(directory) => project_id(stream, &directory.name)
                .and_then(|id| state(ctx, attributes, &[("vba_project_id", id)])),
            None => Err("the `dir` stream that names the project is not decoded".to_owned()),
        })
    })?;
    let host = container::spare_stream(ctx, snapshot, HOST_DATA, spare, |stream| {
        Ok(document_path(ctx, stream)
            .and_then(|path| state(ctx, attributes, &[("vba_document_path", &path)])))
    })?;
    if host.is_some() {
        spare
            .losses
            .push(IronCadLossCode::PropertyUnread.note(format!(
                "stream `{HOST_DATA}`: the value of record 0x01cc is not read"
            )));
    }
    container::spare_stream(ctx, snapshot, HOST_ITEMS, spare, |stream| {
        Ok(host_items(stream))
    })?;
    Ok(())
}

fn state(
    ctx: &DecodeContext<'_>,
    attributes: &mut BTreeMap<NonBlankString, String>,
    values: &[(&'static str, &str)],
) -> Result<(), String> {
    let mut admitted = BTreeMap::new();
    for &(key, value) in values {
        let (Some(name), (Some(text), false)) =
            (NonBlankString::new(key), attribute_text_checked(value))
        else {
            return Err(format!(
                "the value of `{key}` is blank or holds a control character"
            ));
        };
        admitted.insert(name, text);
    }
    let bytes = admitted.iter().try_fold(0_u64, |total, (key, text)| {
        total
            .checked_add(u64_from_index(key.as_str().len()))?
            .checked_add(u64_from_index(text.len()))
    });
    let bytes = bytes.ok_or_else(|| "the byte length of its identity overflows".to_owned())?;
    ctx.admit_optional(bytes, 0, "admit IronCAD VBA project identity")
        .map_err(|limit| container::unheld(&limit, "its project identity"))?;
    attributes.append(&mut admitted);
    Ok(())
}

/// A sequence of records, each a `u16` identifier, a `u32` byte length, and
/// that many bytes.
struct Records<'a>(View<'a>);

impl<'a> Records<'a> {
    fn bytes(&mut self, id: u16) -> Result<&'a [u8], String> {
        let short = || format!("record {id:#06x} is absent or ends after the stream");
        let stored = self.0.u16_le().ok_or_else(short)?;
        if stored != id {
            return Err(format!(
                "record {stored:#06x} stands where {id:#06x} belongs"
            ));
        }
        let length = self.0.u32_le().ok_or_else(short)?;
        usize::try_from(length)
            .ok()
            .and_then(|length| self.0.take(length))
            .ok_or_else(short)
    }

    fn fixed(&mut self, id: u16, value: &[u8]) -> Result<(), String> {
        if self.bytes(id)? != value {
            return Err(format!("record {id:#06x} holds another value"));
        }
        Ok(())
    }

    fn u32(&mut self, id: u16) -> Result<u32, String> {
        let mut value = View::over_retained(self.bytes(id)?);
        value
            .u32_le()
            .filter(|_| value.is_empty())
            .ok_or_else(|| format!("record {id:#06x} is not one u32"))
    }

    /// Text stored in one record as ASCII and in the next as UTF-16LE.
    fn text_pair(&mut self, id: u16, wide: u16) -> Result<&'a str, String> {
        let text = ascii(self.bytes(id)?)?;
        if utf16(text) != self.bytes(wide)? {
            return Err(format!("records {id:#06x} and {wide:#06x} differ"));
        }
        Ok(text)
    }

    fn end(self) -> Result<(), String> {
        if self.0.is_empty() {
            Ok(())
        } else {
            Err("bytes follow the last record".to_owned())
        }
    }
}

fn ascii(bytes: &[u8]) -> Result<&str, String> {
    std::str::from_utf8(bytes)
        .ok()
        .filter(|text| text.is_ascii())
        .ok_or_else(|| "a text record is not ASCII".to_owned())
}

fn utf16(text: &str) -> Vec<u8> {
    text.encode_utf16().flat_map(u16::to_le_bytes).collect()
}

fn presence(stream: View<'_>) -> Result<(), String> {
    if stream.window() == 1_u32.to_le_bytes() {
        Ok(())
    } else {
        Err("the stream is not the word 1".to_owned())
    }
}

fn switches(stream: View<'_>, values: &[(u16, u32)]) -> Result<(), String> {
    let mut records = Records(stream);
    for (id, value) in values {
        records.fixed(*id, &value.to_le_bytes())?;
    }
    records.end()
}

/// Checks the `_VBA_PROJECT` header. MS-OVBA §2.3.4.1 has readers ignore the
/// compiler cache after it.
fn version_header(stream: View<'_>) -> Result<(), String> {
    let mut cursor = stream;
    let header = (cursor.u16_le(), cursor.u16_le(), cursor.u8());
    if matches!(header, (Some(0x61cc), Some(_), Some(0))) {
        Ok(())
    } else {
        Err("the header is not an MS-OVBA version header".to_owned())
    }
}

fn module_names(stream: View<'_>) -> Result<(), String> {
    let mut map = DOCUMENT_MODULE.as_bytes().to_vec();
    map.push(0);
    map.extend(utf16(DOCUMENT_MODULE));
    map.extend([0; 4]);
    if stream.window() == map {
        Ok(())
    } else {
        Err("the module name map does not hold the document module alone".to_owned())
    }
}

#[derive(Debug, PartialEq, Eq)]
struct Directory {
    name: String,
    version: (u32, u16),
    reference: String,
    source_offset: usize,
}

/// Reads the `dir` stream (MS-OVBA §2.3.4.2) of a project whose one module is
/// the document module.
fn directory(stream: View<'_>) -> Result<Directory, String> {
    let inflated = decompress(stream.window())?;
    let mut records = Records(View::over_retained(&inflated));
    records.fixed(0x01, &1_u32.to_le_bytes())?;
    records.fixed(0x02, &0x0409_u32.to_le_bytes())?;
    records.fixed(0x14, &0x0409_u32.to_le_bytes())?;
    records.fixed(0x03, &1252_u16.to_le_bytes())?;
    let name = ascii(records.bytes(0x04)?)?.to_owned();
    for empty in [0x05, 0x40, 0x06, 0x3d] {
        records.fixed(empty, &[])?;
    }
    records.fixed(0x07, &0_u32.to_le_bytes())?;
    records.fixed(0x08, &0_u32.to_le_bytes())?;
    // The length word of PROJECTVERSION is 4, and 6 bytes follow it.
    let major = records.u32(0x09)?;
    let minor = records
        .0
        .u16_le()
        .ok_or_else(|| "the project version ends after the stream".to_owned())?;
    records.fixed(0x0c, &[])?;
    records.fixed(0x3c, &[])?;
    if records.text_pair(0x16, 0x3e)? != "stdole" {
        return Err("the first reference is not `stdole`".to_owned());
    }
    let reference = registered_reference(records.bytes(0x0d)?)?;
    records.fixed(0x0f, &1_u16.to_le_bytes())?;
    cookie(&mut records, 0x13)?;
    for (id, wide) in [(0x19, 0x47), (0x1a, 0x32)] {
        if records.text_pair(id, wide)? != DOCUMENT_MODULE {
            return Err("the module is not the document module".to_owned());
        }
    }
    records.fixed(0x1c, &[])?;
    records.fixed(0x48, &[])?;
    let source_offset = usize::try_from(records.u32(0x31)?)
        .map_err(|_| "the source offset does not fit memory".to_owned())?;
    records.fixed(0x1e, &0_u32.to_le_bytes())?;
    cookie(&mut records, 0x2c)?;
    for marker in [0x22, 0x2b, 0x10] {
        records.fixed(marker, &[])?;
    }
    records.end()?;
    Ok(Directory {
        name,
        version: (major, minor),
        reference,
        source_offset,
    })
}

/// Reads a cookie, which MS-OVBA §2.3.4.2.3 has readers ignore.
fn cookie(records: &mut Records<'_>, id: u16) -> Result<(), String> {
    if records.bytes(id)?.len() == 2 {
        Ok(())
    } else {
        Err(format!("record {id:#06x} is not one u16"))
    }
}

fn registered_reference(body: &[u8]) -> Result<String, String> {
    let mut cursor = View::over_retained(body);
    let library = cursor
        .u32_le()
        .and_then(|length| usize::try_from(length).ok())
        .and_then(|length| cursor.take(length))
        .ok_or_else(|| "the library identifier ends after its record".to_owned())?;
    if cursor.unread() != [0; 6] {
        return Err("the reference record does not end with six zero bytes".to_owned());
    }
    ascii(library).map(str::to_owned)
}

fn module(stream: View<'_>, source_offset: usize) -> Result<(), String> {
    let source = stream
        .window()
        .get(source_offset..)
        .ok_or_else(|| "the source offset lies after the stream".to_owned())?;
    if decompress(source)? == MODULE_SOURCE.as_bytes() {
        Ok(())
    } else {
        Err("the module holds source other than the document module attributes".to_owned())
    }
}

/// Reads the `PROJECT` stream (MS-OVBA §2.3.1) of an unprotected project named
/// `name`, and gives its identifier.
fn project_id<'a>(stream: View<'a>, name: &str) -> Result<&'a str, String> {
    let mut lines = ascii(stream.window())?.split("\r\n");
    let id = quoted(lines.next(), "ID")?;
    let mut line = |wanted: &str| {
        if lines.next() == Some(wanted) {
            Ok(())
        } else {
            Err(format!("the line `{wanted}` is absent"))
        }
    };
    line("Document=ThisDocument/&H00000000")?;
    line(&format!("Name=\"{name}\""))?;
    line("HelpContextID=\"0\"")?;
    line("VersionCompatible32=\"393222000\"")?;
    // MS-OVBA §2.4.3.2 defines the project key as a byte sum modulo 2^8.
    let key = id.bytes().fold(0, u8::wrapping_add);
    for (setting, open) in [("CMG", &[0; 4][..]), ("DPB", &[0]), ("GC", &[0xff])] {
        let stored = quoted(lines.next(), setting)?;
        if decrypt(stored, key).as_deref() != Some(open) {
            return Err(format!(
                "`{setting}` protects the project or does not decrypt"
            ));
        }
    }
    let tail = [
        "",
        "[Host Extender Info]",
        "&H00000001={3832D640-CF90-11CF-8E43-00A0C911005A};VBE;&H00000000",
        "",
    ];
    if lines.eq(tail) {
        Ok(id)
    } else {
        Err("the stream does not end with the host extender section alone".to_owned())
    }
}

fn quoted<'a>(line: Option<&'a str>, key: &str) -> Result<&'a str, String> {
    line.and_then(|line| {
        line.strip_prefix(key)?
            .strip_prefix("=\"")?
            .strip_suffix('"')
    })
    .ok_or_else(|| format!("the `{key}` line is absent"))
}

/// Decrypts a protection setting (MS-OVBA §2.4.3.3) whose project key is `key`.
fn decrypt(stored: &str, key: u8) -> Option<Vec<u8>> {
    if !stored.len().is_multiple_of(2) || !stored.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let bytes = (0..stored.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(stored.get(at..at.checked_add(2)?)?, 16).ok())
        .collect::<Option<Vec<u8>>>()?;
    let (&[seed, version, stored_key], payload) = bytes.split_first_chunk()?;
    if seed ^ version != 2 || seed ^ stored_key != key {
        return None;
    }
    let mut plain_before = key;
    let mut stored_before = [version, stored_key];
    let mut plain = Vec::new();
    for &byte in payload {
        // wrapping-exception: MS-OVBA §2.4.3.3 adds the two key bytes modulo 2^8
        plain_before = byte ^ stored_before[0].wrapping_add(plain_before);
        stored_before = [stored_before[1], byte];
        plain.push(plain_before);
    }
    let ignored = usize::from((seed & 6) / 2);
    let mut data = View::over_retained(plain.get(ignored..)?);
    let length = usize::try_from(data.u32_le()?).ok()?;
    (length == data.remaining()).then(|| data.unread().to_vec())
}

fn document_path(ctx: &DecodeContext<'_>, stream: View<'_>) -> Result<String, String> {
    let mut records = Records(stream);
    records.fixed(0x0190, &1_u32.to_le_bytes())?;
    records.fixed(0x019a, &1_u32.to_le_bytes())?;
    let class_units = records.u32(0x01a4)?;
    let class = utf16_record(ctx, records.bytes(0x01ae)?, class_units)?;
    if class != HOST_CLASS {
        return Err("the host class is not the scene document class".to_owned());
    }
    let path_units = records.u32(0x01b8)?;
    let path = utf16_record(ctx, records.bytes(0x01c2)?, path_units)?;
    records.u32(0x01cc)?;
    records.end()?;
    Ok(path)
}

/// Validates `Host Project Items` for a project whose only host item is the
/// document module `ThisDocument`. Each record after `0x01f4` carries a 10-byte
/// prefix `(u16 tag, u32 1, u32 cookie)` whose cookie word is 16-byte aligned.
fn host_items(stream: View<'_>) -> Result<(), String> {
    let mut records = Records(stream);
    records.fixed(0x01f4, &1_u32.to_le_bytes())?;
    let module = utf16(DOCUMENT_MODULE);
    let base = utf16(DOCUMENT_BASE_CLASS);
    let host = utf16(HOST_CLASS);
    let expected: [(u16, u16, &[u8]); 7] = [
        (0x7b16, 0x0208, &module),
        (0x7b2a, 0x021c, &1_u32.to_le_bytes()),
        (0x7b35, 0x021e, &base),
        (0x7b37, 0x0220, &host),
        (0x7b39, 0x0222, &3_u16.to_le_bytes()),
        (0x7b3b, 0x0224, &0_u16.to_le_bytes()),
        (0x7b3d, 0x0226, &0_u32.to_le_bytes()),
    ];
    for (tag, id, value) in expected {
        let short = || format!("prefix before record {id:#06x} is absent or truncated");
        let stored_tag = records.0.u16_le().ok_or_else(short)?;
        let count = records.0.u32_le().ok_or_else(short)?;
        let cookie = records.0.u32_le().ok_or_else(short)?;
        if stored_tag != tag {
            return Err(format!(
                "prefix tag {stored_tag:#06x} stands where {tag:#06x} belongs"
            ));
        }
        if count != 1 {
            return Err(format!(
                "prefix count {count} before record {id:#06x} is not 1"
            ));
        }
        if !cookie.is_multiple_of(16) {
            return Err(format!(
                "prefix cookie {cookie:#x} before record {id:#06x} is not 16-byte aligned"
            ));
        }
        records.fixed(id, value)?;
    }
    records.end()
}

fn utf16_record(_ctx: &DecodeContext<'_>, bytes: &[u8], units: u32) -> Result<String, String> {
    let units = usize::try_from(units)
        .ok()
        .filter(|units| units.checked_mul(2) == Some(bytes.len()))
        .ok_or_else(|| "a UTF-16 record differs from its stated length".to_owned())?;
    cadmpeg_core::decode::utf16le_text(bytes, units, false).map_err(|error| error.to_string())
}

/// Decompresses a container (MS-OVBA §2.4.1) of one compressed chunk.
fn decompress(container: &[u8]) -> Result<Vec<u8>, String> {
    inflate_chunk(container)
        .ok_or_else(|| "the stream is not one compressed MS-OVBA chunk".to_owned())
}

fn inflate_chunk(container: &[u8]) -> Option<Vec<u8>> {
    let mut cursor = View::over_retained(container);
    if cursor.u8()? != 1 {
        return None;
    }
    let header = cursor.u16_le()?;
    if header >> 12 != 0b1011 || usize::from(header & 0x0fff).checked_add(1)? != cursor.remaining()
    {
        return None;
    }
    let mut out = Vec::new();
    while !cursor.is_empty() {
        let flags = cursor.u8()?;
        for bit in 0_u32..8 {
            if cursor.is_empty() {
                break;
            }
            if flags.checked_shr(bit)? & 1 == 0 {
                out.push(cursor.u8()?);
            } else {
                let token = usize::from(cursor.u16_le()?);
                let offset_bits =
                    usize::BITS.checked_sub(out.len().checked_sub(1)?.leading_zeros())?;
                let length_bits = 16_u32.checked_sub(offset_bits.max(4))?;
                let back = token.checked_shr(length_bits)?.checked_add(1)?;
                let start = out.len().checked_sub(back)?;
                let mask = 1_usize.checked_shl(length_bits)?.checked_sub(1)?;
                let length = (token & mask).checked_add(3)?;
                let next_len = out.len().checked_add(length)?;
                if next_len > CHUNK {
                    return None;
                }
                let end = start.checked_add(length)?;
                for at in start..end {
                    out.push(*out.get(at)?);
                }
            }
            if out.len() > CHUNK {
                return None;
            }
        }
    }
    Some(out)
}

#[cfg(test)]
pub(crate) mod tests;
