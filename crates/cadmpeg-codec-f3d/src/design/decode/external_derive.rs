// SPDX-License-Identifier: Apache-2.0
//! The `ExternalDerived` record that names the source document of a derive
//! operation ([spec §1.5](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/f3d.md#15-multi-document-archives-f3z)).

use crate::container::ContainerScan;
use crate::layout::{
    external_derive_element as element, external_derive_prefix as prefix,
    external_derive_result as result,
};
use cadmpeg_core::container::ContainerRole;
use cadmpeg_core::decode::View;
use cadmpeg_core::text::is_guid_hyphenated;
use cadmpeg_core::CodecError;
use cadmpeg_f3d_native::bytes::{lp_ascii_filtered_view, lp_utf16_bounded_view_no_control};
use cadmpeg_f3d_native::records::entity_header::{SegmentTypeData, DESIGN_MODULE_FUSION};

use super::meta::metadata_for_bulk_stream;

pub(crate) const EXTERNAL_DERIVE_TYPE: &str = "8ACBA2E5-5A4C-4438-8351-276DE96E6982";

/// A version of the derive record that has a reader.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ExternalDeriveVersion {
    Zero,
    One,
    Two,
    Three,
    Four,
}

impl ExternalDeriveVersion {
    fn new(version: u32) -> Option<Self> {
        match version {
            0 => Some(Self::Zero),
            1 => Some(Self::One),
            2 => Some(Self::Two),
            3 => Some(Self::Three),
            4 => Some(Self::Four),
            _ => None,
        }
    }

    pub(super) fn of(row: &SegmentTypeData) -> Option<Self> {
        let derive = row.module == DESIGN_MODULE_FUSION
            && row
                .type_guid
                .as_str()
                .eq_ignore_ascii_case(EXTERNAL_DERIVE_TYPE);
        derive.then(|| Self::new(row.version))?
    }
}

pub(super) const BODY_TYPE: &str = "D3937028-C20C-4E65-B010-94AD418A5C20";
pub(super) const SKETCH_TYPE: &str = "44A64366-4BD3-4B24-881A-F94C206E8F2D";
pub(super) const KIND: &str = "ExternalDerived";
const KIND_UNITS: u32 = 15;

const HEADER_LEN: usize = 11;
const ASSET_SEARCH: usize = 16;
const NAME_GAP: usize = 8;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DesignExternalDerive {
    pub(crate) record_index: u32,
    pub(crate) source_asset_guid: String,
    pub(crate) source_name: String,
    pub(crate) derived_name: String,
    pub(crate) scope_records: Vec<u64>,
    pub(crate) result_count: usize,
    pub(crate) source_targets: Vec<u64>,
    pub(crate) body_targets: Vec<u64>,
    pub(crate) sketch_targets: Vec<u64>,
}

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
            if ExternalDeriveVersion::of(design_type) != Some(ExternalDeriveVersion::Four) {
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

/// The offset after the indexed header of the derive record `record_index` in
/// `frame` and the zero bytes that follow it.
pub(super) fn after_header(frame: &[u8], record_index: u32) -> Option<usize> {
    let (tag, after_tag) = lp_ascii(frame, 0)?;
    if tag.len() != 3
        || !tag.bytes().all(|byte| byte.is_ascii_digit())
        || after_tag.checked_add(4)? != HEADER_LEN
        || View::u32_le_at(frame, after_tag)? != record_index
        || frame
            .get(HEADER_LEN..prefix::RESULT_MARKER)?
            .iter()
            .any(|byte| *byte != 0)
    {
        return None;
    }
    Some(prefix::RESULT_MARKER)
}

/// The result count of the derive record `record_index` in `frame`, and the
/// offset after its result run.
pub(super) fn results(frame: &[u8], record_index: u32) -> Option<(usize, usize)> {
    let marker = after_header(frame, record_index)?;
    if *frame.get(marker)? != prefix::RESULT_MARKER_VALUE {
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
    Some((count, at))
}

/// Reads the primary frame of a derive record, or `None` when it is not one.
pub(crate) fn parse_frame(frame: &[u8], record_index: u32) -> Option<DesignExternalDerive> {
    let (count, at) = results(frame, record_index)?;
    let asset_end = at.checked_add(ASSET_SEARCH)?;
    let (source_asset_guid, after_asset) = (at..asset_end).find_map(|start| {
        let (text, end) = lp_utf16(frame, start)?;
        is_guid_hyphenated(&text).then_some((text, end))
    })?;
    let (_, after_root) = external_element(frame, after_asset)?;
    if *frame.get(after_root)? != 0 {
        return None;
    }
    let (source_name, after_name) = name(frame, after_root.checked_add(1)?)?;
    let (_, mut at) = name(frame, after_name)?;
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
                if text == KIND {
                    derived_name =
                        name(frame, kind_end.checked_add(NAME_GAP)?).map(|(text, _)| text);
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

pub(super) fn external_element(frame: &[u8], at: usize) -> Option<((u64, u64, String), usize)> {
    if *frame.get(at)? != 1
        || *frame.get(at.checked_add(element::DOCUMENT_MARKER)?)? != 1
        || *frame.get(at.checked_add(element::SEPARATOR)?)? != 0
    {
        return None;
    }
    let target = View::u64_le_at(frame, at.checked_add(element::TARGET)?)?;
    let key = View::u64_le_at(frame, at.checked_add(element::DOCUMENT_KEY)?)?;
    let (type_guid, end) = lp_ascii(frame, at.checked_add(element::TYPE_GUID_LENGTH)?)?;
    (target != 0 && is_guid_hyphenated(type_guid) && end.checked_sub(at)? == element::LEN)
        .then(|| ((target, key, type_guid.to_owned()), end))
}

fn lp_ascii(frame: &[u8], at: usize) -> Option<(&str, usize)> {
    lp_ascii_filtered_view(frame, at, 0..=usize::MAX, |byte| {
        (0x20..0x7f).contains(byte)
    })
}

fn name(frame: &[u8], at: usize) -> Option<(String, usize)> {
    let (text, end) = lp_utf16_bounded_view_no_control(frame, at, 0..=frame.len())?;
    Some((text.to_owned_string(), end))
}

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
