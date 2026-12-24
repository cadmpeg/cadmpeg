// SPDX-License-Identifier: Apache-2.0
//! Sequential local-frame recovery when directory framing is unavailable.

use std::collections::BTreeMap;

use cadmpeg_core::decode::{u64_from_index, ByteRange, View};
use cadmpeg_core::CodecError;

use super::records::{zip64_extra, ExtraFault, LocalHeader};
use super::{ArchiveSnapshot, Declaration, EntryRecord, ZipCompression};

#[derive(Debug)]
pub(super) struct Recovery {
    pub(super) reason: String,
    pub(super) tail: Option<ByteRange>,
}

pub(super) fn recover(
    root: View<'_>,
    error: CodecError,
) -> Result<ArchiveSnapshot<'_>, CodecError> {
    // There is no directory to establish an embedded archive's base. Do not
    // search arbitrary payload bytes for a replacement namespace.
    if !root.window().starts_with(&LocalHeader::SIGNATURE) {
        return Err(error);
    }
    let reason = format!("local ZIP recovery: {error}");
    let mut walk = root;
    let mut entries = Vec::new();
    let mut by_name = BTreeMap::new();
    while let Some(entry) = read(&mut walk) {
        if by_name.contains_key(&entry.name) {
            return Err(CodecError::malformed("duplicate recovered ZIP entry name"));
        }
        by_name.insert(entry.name.clone(), entries.len());
        entries.push(entry);
    }
    let end = u64_from_index(root.window().len());
    let tail = (!walk.is_empty()).then_some(ByteRange {
        start: u64_from_index(walk.read_len()),
        end,
    });
    Ok(ArchiveSnapshot {
        root,
        // Uninterpreted tail bytes are partitioned as padding. No footer or
        // damaged central declaration is admitted by the recovery walk.
        central_start: end,
        entries,
        by_name,
        recovery: Some(Box::new(Recovery { reason, tail })),
    })
}

/// Reads the member at the cursor of `walk` and steps over it, or over the
/// rest of the archive where its frame is not readable.
fn read(walk: &mut View<'_>) -> Option<EntryRecord> {
    let bytes = walk.unread();
    let local = LocalHeader::read(bytes)?;
    let name = decode_name(bytes.get(local.name())?, local.flags & 0x800 != 0);
    let start = u64_from_index(walk.read_len());
    let mut record = EntryRecord {
        name,
        compression: ZipCompression::of(local.method),
        encrypted: local.flags & 1 != 0,
        crc32: local.crc32,
        compressed_size: u64::from(local.compressed),
        uncompressed_size: u64::from(local.expanded),
        header_start: start,
        data_start: None,
        central_start: start,
        declaration: Declaration::Local(ByteRange {
            start,
            end: start + u64_from_index(local.name().end),
        }),
        utf8_name: local.flags & 0x800 != 0,
        local_header_error: None,
        metadata_error: None,
        unreadable_range: None,
    };
    let frame = frame(walk.window(), bytes, &local, &mut record);
    if let Err(error) =
        frame.and_then(|length| walk.skip(length).ok_or("truncated ZIP local payload"))
    {
        record.data_start = None;
        record.local_header_error = Some(error);
        record.unreadable_range = Some(ByteRange {
            start,
            end: u64_from_index(walk.window().len()),
        });
        walk.seek_to_end();
    }
    Some(record)
}

/// Completes `record` from the frame of the member at the start of `bytes`,
/// the rest of `archive`, and gives the length of that frame.
fn frame(
    archive: &[u8],
    bytes: &[u8],
    local: &LocalHeader,
    record: &mut EntryRecord,
) -> Result<usize, &'static str> {
    let extra = bytes
        .get(local.extra())
        .ok_or("truncated ZIP local extra")?;
    let data_start = record.header_start + u64_from_index(local.len());
    record.declaration = Declaration::Local(ByteRange {
        start: record.header_start,
        end: data_start,
    });
    if local.has_wide_sizes() {
        zip64_sizes(extra, record)?;
    }
    if local.has_descriptor() && record.compressed_size == 0 {
        return Err("ZIP data descriptor has no local sizes");
    }
    // Encrypted stored bytes also include encryption framing.
    if record.compression == ZipCompression::Stored
        && (record.compressed_size < record.uncompressed_size
            || (!record.encrypted && record.compressed_size > record.uncompressed_size))
    {
        return Err("stored ZIP local sizes disagree");
    }
    let mut length = usize::try_from(record.compressed_size)
        .ok()
        .and_then(|payload| local.len().checked_add(payload))
        .filter(|length| *length <= bytes.len())
        .ok_or("truncated ZIP local payload")?;
    record.data_start = Some(data_start);
    if local.has_descriptor() {
        let end = u64_from_index(archive.len());
        let descriptor_end = super::parse_data_descriptor(archive, record, local, end)
            .map_err(|_| "invalid ZIP local data descriptor")?;
        length = usize::try_from(descriptor_end - record.header_start)
            .map_err(|_| "invalid ZIP local data descriptor")?;
    }
    Ok(length)
}

fn zip64_sizes(extra: &[u8], record: &mut EntryRecord) -> Result<(), &'static str> {
    let field = zip64_extra(extra)
        .map_err(|fault| match fault {
            ExtraFault::Truncated => "truncated ZIP local extra field",
            ExtraFault::Duplicate => "duplicate ZIP64 local extra",
        })?
        .ok_or("ZIP64 local sizes have no extra field")?;
    // APPNOTE 4.5.3 requires both sizes in a local ZIP64 extra field.
    // Central records instead omit fields whose ordinary value fits.
    for (target, at) in [
        (&mut record.uncompressed_size, 0),
        (&mut record.compressed_size, 8),
    ] {
        let size = View::u64_le_at(field, at).ok_or("truncated ZIP64 local size")?;
        if *target != u64::from(u32::MAX) && *target != size {
            return Err("ZIP64 local sizes disagree");
        }
        *target = size;
    }
    Ok(())
}

pub(crate) fn decode_name(bytes: &[u8], utf8: bool) -> String {
    // ZIP's legacy filename encoding is IBM code page 437. ASCII controls keep
    // their byte values, as in the directory parser.
    const HIGH: [char; 128] = [
        'Ç', 'ü', 'é', 'â', 'ä', 'à', 'å', 'ç', 'ê', 'ë', 'è', 'ï', 'î', 'ì', 'Ä', 'Å', 'É', 'æ',
        'Æ', 'ô', 'ö', 'ò', 'û', 'ù', 'ÿ', 'Ö', 'Ü', '¢', '£', '¥', '₧', 'ƒ', 'á', 'í', 'ó', 'ú',
        'ñ', 'Ñ', 'ª', 'º', '¿', '⌐', '¬', '½', '¼', '¡', '«', '»', '░', '▒', '▓', '│', '┤', '╡',
        '╢', '╖', '╕', '╣', '║', '╗', '╝', '╜', '╛', '┐', '└', '┴', '┬', '├', '─', '┼', '╞', '╟',
        '╚', '╔', '╩', '╦', '╠', '═', '╬', '╧', '╨', '╤', '╥', '╙', '╘', '╒', '╓', '╫', '╪', '┘',
        '┌', '█', '▄', '▌', '▐', '▀', 'α', 'ß', 'Γ', 'π', 'Σ', 'σ', 'µ', 'τ', 'Φ', 'Θ', 'Ω', 'δ',
        '∞', 'φ', 'ε', '∩', '≡', '±', '≥', '≤', '⌠', '⌡', '÷', '≈', '°', '∙', '·', '√', 'ⁿ', '²',
        '■', '\u{a0}',
    ];
    if utf8 {
        return String::from_utf8_lossy(bytes).into_owned();
    }
    let decode = |byte: u8| {
        if byte < 128 {
            char::from(byte)
        } else {
            HIGH[usize::from(byte - 128)]
        }
    };
    bytes.iter().map(|byte| decode(*byte)).collect()
}

#[cfg(test)]
mod tests;
