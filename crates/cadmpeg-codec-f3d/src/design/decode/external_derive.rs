// SPDX-License-Identifier: Apache-2.0
//! The `ExternalDerived` record that names the source document of a derive
//! operation ([spec §1.5](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/f3d.md#15-multi-document-archives-f3z)).

use crate::container::ContainerScan;
use crate::layout::{
    external_derive_element as element, external_derive_prefix as prefix,
    external_derive_result as result,
};
use crate::records::entity_header::DESIGN_MODULE_FUSION;
use cadmpeg_core::container::ContainerRole;
use cadmpeg_core::decode::View;
use cadmpeg_core::CodecError;

use super::meta::metadata_for_bulk_stream;

/// Type GUID of the record that holds a derive operation.
pub(crate) const EXTERNAL_DERIVE_TYPE: &str = "8ACBA2E5-5A4C-4438-8351-276DE96E6982";
/// Record version of the derive record.
const EXTERNAL_DERIVE_VERSION: u32 = 4;
/// Type GUID of a source body element.
const BODY_TYPE: &str = "D3937028-C20C-4E65-B010-94AD418A5C20";
/// Type GUID of a source sketch element.
const SKETCH_TYPE: &str = "44A64366-4BD3-4B24-881A-F94C206E8F2D";
/// Kind string that distinguishes a derive record from the other records of
/// its type.
pub(crate) const EXTERNAL_DERIVE_KIND: &str = "ExternalDerived";
/// UTF-16 code units of [`EXTERNAL_DERIVE_KIND`].
const KIND_UNITS: u32 = 15;

/// Bytes of the indexed header: the three-digit LP-ASCII class tag and the u32
/// record index.
const HEADER_LEN: usize = 11;
/// Largest distance from the end of the result run to the source asset GUID.
const ASSET_SEARCH: usize = 16;
/// Characters of a GUID text.
const GUID_CHARS: usize = 36;
/// Bytes between the kind string and the derived name.
const NAME_GAP: usize = 8;

/// One derive operation recorded in a Design stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DesignExternalDerive {
    /// Record index of the derive record.
    pub(crate) record_index: u32,
    /// GUID of the source document's Design asset.
    pub(crate) source_asset_guid: String,
    /// Display name of the source document.
    pub(crate) source_name: String,
    /// Display name of the derive operation.
    pub(crate) derived_name: String,
    /// Records the derive record names between the source name and its first
    /// source element, in order. They include the derived-base scope.
    pub(crate) scope_records: Vec<u64>,
    /// Number of host result entities the record lists.
    pub(crate) result_count: usize,
    /// Record indices, in the source document, of the source elements the
    /// record lists, in order.
    pub(crate) source_targets: Vec<u64>,
    /// Record indices, in the source document, of the source elements that
    /// are bodies, in order.
    pub(crate) body_targets: Vec<u64>,
    /// Record indices, in the source document, of the source elements that
    /// are sketches, in order.
    pub(crate) sketch_targets: Vec<u64>,
}

/// Decodes every derive record of every Design stream in `scan`.
pub(crate) fn decode_external_derives(
    scan: &ContainerScan,
) -> Result<Vec<DesignExternalDerive>, CodecError> {
    let mut derives = Vec::new();
    for entry in scan
        .entries
        .iter()
        .filter(|entry| scan.is_design_stream(entry, ContainerRole::Bulkstream))
    {
        let Some(meta) = metadata_for_bulk_stream(scan, &entry.name)? else {
            continue;
        };
        let Some(frames) = super::meta::scan_cached_primary_frames(scan, &entry.name)? else {
            continue;
        };
        let Some(view) = scan.entry_view(&entry.name) else {
            continue;
        };
        for frame in frames.iter() {
            let Some(design_type) = meta.types.get(frame.type_ordinal) else {
                continue;
            };
            if design_type.version != EXTERNAL_DERIVE_VERSION
                || design_type.module != DESIGN_MODULE_FUSION
                || !design_type
                    .type_guid
                    .as_str()
                    .eq_ignore_ascii_case(EXTERNAL_DERIVE_TYPE)
            {
                continue;
            }
            let Ok(record_index) = u32::try_from(frame.entity_id) else {
                continue;
            };
            let Some(bytes) = view.child(frame.start, frame.member_end) else {
                continue;
            };
            if let Some(derive) = parse_frame(bytes.window(), record_index) {
                derives.push(derive);
            }
        }
    }
    Ok(derives)
}

/// Reads the primary frame of a derive record, or `None` when it is not one.
pub(crate) fn parse_frame(frame: &[u8], record_index: u32) -> Option<DesignExternalDerive> {
    let (tag, after_tag) = lp_ascii(frame, 0)?;
    if tag.len() != 3
        || !tag.bytes().all(|byte| byte.is_ascii_digit())
        || after_tag.checked_add(4)? != HEADER_LEN
        || View::u32_le_at(frame, after_tag)? != record_index
        || frame
            .get(HEADER_LEN..prefix::RESULT_MARKER)?
            .iter()
            .any(|byte| *byte != 0)
        || *frame.get(prefix::RESULT_MARKER)? != prefix::RESULT_MARKER_VALUE
    {
        return None;
    }
    let count = usize::try_from(View::u32_le_at(frame, prefix::RESULT_COUNT)?).ok()?;
    let mut at = prefix::LEN;
    for _ in 0..count {
        let end = at.checked_add(result::LEN)?;
        let slot = frame.get(at..end)?;
        if slot.get(result::MARKER) != Some(&1) || slot.get(result::ZERO..result::FLAG)? != [0, 0] {
            return None;
        }
        if View::u64_le_at(frame, at.checked_add(result::TARGET)?)? == 0 {
            return None;
        }
        at = end;
    }
    let asset_end = at.checked_add(ASSET_SEARCH)?;
    let (source_asset_guid, after_asset) = (at..asset_end).find_map(|start| {
        let (text, end) = lp_utf16(frame, start)?;
        guid_text(&text).then_some((text, end))
    })?;
    let (_, after_root) = external_element(frame, after_asset)?;
    if *frame.get(after_root)? != 0 {
        return None;
    }
    let (source_name, after_name) = lp_utf16(frame, after_root.checked_add(1)?)?;
    let (_, mut at) = lp_utf16(frame, after_name)?;
    let mut scope_records = Vec::new();
    let mut source_targets = Vec::new();
    let mut body_targets = Vec::new();
    let mut sketch_targets = Vec::new();
    let mut derived_name = None;
    while at < frame.len() {
        if source_targets.is_empty() {
            if let Some(target) = plain_reference(frame, at) {
                scope_records.push(target);
                at = at.checked_add(11)?;
                continue;
            }
        }
        if let Some(((target, _, type_guid), _)) = external_element(frame, at) {
            source_targets.push(target);
            if type_guid.eq_ignore_ascii_case(BODY_TYPE) {
                body_targets.push(target);
            } else if type_guid.eq_ignore_ascii_case(SKETCH_TYPE) {
                sketch_targets.push(target);
            }
            at = at.checked_add(element::LEN)?;
            continue;
        }
        if derived_name.is_none() && View::u32_le_at(frame, at) == Some(KIND_UNITS) {
            if let Some((text, kind_end)) = lp_utf16(frame, at) {
                if text == EXTERNAL_DERIVE_KIND {
                    derived_name =
                        lp_utf16(frame, kind_end.checked_add(NAME_GAP)?).map(|(name, _)| name);
                }
            }
        }
        at = at.checked_add(1)?;
    }
    Some(DesignExternalDerive {
        record_index,
        source_asset_guid,
        source_name,
        derived_name: derived_name?,
        scope_records,
        result_count: count,
        source_targets,
        body_targets,
        sketch_targets,
    })
}

/// A plain eleven-byte local reference at `at`: marker one, a nonzero u64
/// target below `u32::MAX`, and two zero bytes.
fn plain_reference(frame: &[u8], at: usize) -> Option<u64> {
    if *frame.get(at)? != 1 || frame.get(at.checked_add(9)?..at.checked_add(11)?)? != [0, 0] {
        return None;
    }
    let target = View::u64_le_at(frame, at.checked_add(1)?)?;
    (target != 0 && target < u64::from(u32::MAX)).then_some(target)
}

/// A cross-document typed reference element at `at`: marker one, u64 target,
/// marker one, u64 document key, a zero byte, and an LP-ASCII type GUID.
fn external_element(frame: &[u8], at: usize) -> Option<((u64, u64, String), usize)> {
    if *frame.get(at)? != 1
        || *frame.get(at.checked_add(element::DOCUMENT_MARKER)?)? != 1
        || *frame.get(at.checked_add(element::SEPARATOR)?)? != 0
    {
        return None;
    }
    let target = View::u64_le_at(frame, at.checked_add(element::TARGET)?)?;
    let key = View::u64_le_at(frame, at.checked_add(element::DOCUMENT_KEY)?)?;
    let (type_guid, end) = lp_ascii(frame, at.checked_add(element::TYPE_GUID_LENGTH)?)?;
    (target != 0 && guid_text(type_guid) && end.checked_sub(at)? == element::LEN)
        .then(|| ((target, key, type_guid.to_owned()), end))
}

fn guid_text(text: &str) -> bool {
    text.len() == GUID_CHARS
        && text.bytes().enumerate().all(|(position, byte)| {
            if matches!(position, 8 | 13 | 18 | 23) {
                byte == b'-'
            } else {
                byte.is_ascii_hexdigit()
            }
        })
}

/// A u32-length-prefixed printable ASCII string at `at`, and the offset after it.
fn lp_ascii(frame: &[u8], at: usize) -> Option<(&str, usize)> {
    let length = usize::try_from(View::u32_le_at(frame, at)?).ok()?;
    let start = at.checked_add(4)?;
    let end = start.checked_add(length)?;
    let text = std::str::from_utf8(frame.get(start..end)?).ok()?;
    text.bytes()
        .all(|byte| (0x20..0x7f).contains(&byte))
        .then_some((text, end))
}

/// A u32-count-prefixed printable ASCII UTF-16LE string at `at`, and the
/// offset after it.
fn lp_utf16(frame: &[u8], at: usize) -> Option<(String, usize)> {
    let units = usize::try_from(View::u32_le_at(frame, at)?).ok()?;
    let start = at.checked_add(4)?;
    let end = start.checked_add(units.checked_mul(2)?)?;
    let mut text = String::new();
    for pair in frame.get(start..end)?.chunks_exact(2) {
        let [low, high] = pair else {
            return None;
        };
        if *high != 0 || !(0x20..0x7f).contains(low) {
            return None;
        }
        text.push(char::from(*low));
    }
    Some((text, end))
}

#[cfg(test)]
mod tests;
