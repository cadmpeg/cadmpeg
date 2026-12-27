// SPDX-License-Identifier: Apache-2.0
//! Length-prefixed string readers and GUID predicates shared by the record
//! decoders.
//!
//! Each reader takes a u32 length prefix and returns the decoded string with
//! the offset past its payload. The length bounds and charset policy differ
//! between record streams and are load-bearing: they decide which byte windows
//! parse as strings during heuristic scans. Callers pass their exact policy
//! through the `bounds` and `allowed` parameters rather than sharing one
//! unified policy.

use cadmpeg_core::text::is_guid_hyphenated;
use std::ops::RangeInclusive;

use crate::records::feature::assembly_features::PLAIN_LOCAL_REFERENCE_LEN;
use crate::records::identity::Located;
use cadmpeg_core::decode::{u64_from_index, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::scalar::FiniteReal;

pub mod property_block;
pub mod reference_fields;
#[cfg(test)]
pub(crate) mod test_support;
pub mod utf16;
use utf16::Utf16View;

pub const MIN_PROPERTY_LEN: usize = 9;

/// Whether `range` lies in `bytes` and holds zero bytes alone.
pub fn zeros_in(bytes: &[u8], range: std::ops::Range<usize>) -> bool {
    bytes
        .get(range)
        .is_some_and(|run| run.iter().all(|byte| *byte == 0))
}

pub fn lp_u32_bytes_at(bytes: &[u8], offset: usize) -> Option<(&[u8], usize)> {
    let length = usize::try_from(View::u32_le_at(bytes, offset)?).ok()?;
    let start = offset.checked_add(4)?;
    let end = start.checked_add(length)?;
    Some((bytes.get(start..end)?, end))
}

fn take_lp_u32_bytes<'a>(bytes: &'a [u8], position: &mut usize) -> Option<&'a [u8]> {
    let mut view = View::over_retained(bytes);
    view.seek(*position)?;
    let length = usize::try_from(view.u32_le()?).ok()?;
    let value = view.take(length)?;
    *position = view.position();
    Some(value)
}

/// Read a fixed little-endian `f64` lane into stack storage.
pub fn f64s_at<const N: usize>(bytes: &[u8], offset: usize) -> Option<[f64; N]> {
    let mut view = View::over_retained(bytes);
    view.seek(offset)?;
    let mut values = [0.0; N];
    for value in &mut values {
        *value = view.f64_le()?;
    }
    Some(values)
}

/// Read sixteen little-endian `f64` values at `offset` as a row-major matrix.
pub fn matrix_rows_at(bytes: &[u8], offset: usize) -> Option<[[f64; 4]; 4]> {
    let mut view = View::over_retained(bytes);
    view.seek(offset)?;
    take_matrix_rows(&mut view)
}

/// Take sixteen little-endian `f64` values as a row-major matrix.
pub fn take_matrix_rows(view: &mut View<'_>) -> Option<[[f64; 4]; 4]> {
    let mut rows = [[0.0; 4]; 4];
    for cell in rows.iter_mut().flatten() {
        *cell = view.f64_le()?;
    }
    Some(rows)
}

/// Read `N` consecutive little-endian `f64` values at `offset`, or `None`
/// when one is not finite.
pub fn finite_reals_at<const N: usize>(bytes: &[u8], offset: usize) -> Option<[FiniteReal; N]> {
    let mut admitted = [FiniteReal::ZERO; N];
    for (slot, value) in admitted.iter_mut().zip(f64s_at::<N>(bytes, offset)?) {
        *slot = FiniteReal::new(value)?;
    }
    Some(admitted)
}

pub fn lp_ascii_strict(
    bytes: &[u8],
    at: usize,
    bounds: RangeInclusive<usize>,
) -> Option<(&str, usize)> {
    let length = usize::try_from(View::u32_le_at(bytes, at)?).ok()?;
    if !bounds.contains(&length) {
        return None;
    }
    let (raw, end) = lp_u32_bytes_at(bytes, at)?;
    Some((std::str::from_utf8(raw).ok()?, end))
}

pub fn lp_ascii_filtered_view(
    bytes: &[u8],
    at: usize,
    bounds: RangeInclusive<usize>,
    allowed: fn(&u8) -> bool,
) -> Option<(&str, usize)> {
    let length = usize::try_from(View::u32_le_at(bytes, at)?).ok()?;
    if !bounds.contains(&length) {
        return None;
    }
    let start = at.checked_add(4)?;
    let end = start.checked_add(length)?;
    let raw = bytes.get(start..end)?;
    if !raw.iter().all(allowed) {
        return None;
    }
    Some((std::str::from_utf8(raw).ok()?, end))
}

/// Read the byte span of a bounded counted UTF-16 field.
fn lp_utf16_raw(bytes: &[u8], at: usize, bounds: RangeInclusive<usize>) -> Option<(&[u8], usize)> {
    let count = usize::try_from(View::u32_le_at(bytes, at)?).ok()?;
    if !bounds.contains(&count) {
        return None;
    }
    let start = at.checked_add(4)?;
    let end = start.checked_add(count.checked_mul(2)?)?;
    Some((bytes.get(start..end)?, end))
}

/// Read validated UTF-16 text without allocating a decoded copy.
pub fn lp_utf16_bounded_view(
    bytes: &[u8],
    at: usize,
    bounds: RangeInclusive<usize>,
) -> Option<(Utf16View<'_>, usize)> {
    let (raw, end) = lp_utf16_raw(bytes, at, bounds)?;
    Some((Utf16View::new(raw)?, end))
}

/// Read validated non-control UTF-16 text without allocating a decoded copy.
pub fn lp_utf16_bounded_view_no_control(
    bytes: &[u8],
    at: usize,
    bounds: RangeInclusive<usize>,
) -> Option<(Utf16View<'_>, usize)> {
    let (raw, end) = lp_utf16_raw(bytes, at, bounds)?;
    Some((Utf16View::new_no_control(raw)?, end))
}

/// Decode a counted UTF-16 field into an owned string.
pub fn lp_utf16_bounded(
    bytes: &[u8],
    at: usize,
    bounds: RangeInclusive<usize>,
) -> Option<(String, usize)> {
    let (text, end) = lp_utf16_bounded_view(bytes, at, bounds)?;
    Some((text.to_owned_string(), end))
}

pub fn take_lp_utf8(bytes: &[u8], at: &mut usize) -> Option<String> {
    String::from_utf8(take_lp_u32_bytes(bytes, at)?.to_vec()).ok()
}

pub fn skip_lp_u32_bytes(bytes: &[u8], at: &mut usize) -> Option<()> {
    take_lp_u32_bytes(bytes, at).map(|_| ())
}

/// One reference member of a Fusion segment record
/// ([spec §3.1](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/f3d.md#31-design-metadata)
/// "**References.**").
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reference<G, L> {
    Null,
    Local {
        target: u64,
        inline_type_guid: Option<G>,
    },
    CrossSegment {
        target: u64,
        inline_type_guid: Option<G>,
        segment: u32,
        asset_guid: Option<L>,
    },
    CrossDocument {
        target: u64,
        inline_type_guid: Option<G>,
        segment: u32,
        asset_guid: L,
        target_type_guid: Option<G>,
        link_name: L,
        version: Option<(L, L)>,
    },
}

impl<G: AsRef<str>, L> Reference<G, L> {
    pub fn local(&self) -> Option<(u64, Option<&str>)> {
        match self {
            Self::Local {
                target,
                inline_type_guid,
            } => Some((*target, inline_type_guid.as_ref().map(AsRef::as_ref))),
            _ => None,
        }
    }

    pub fn into_local(self) -> Option<(u64, Option<G>)> {
        match self {
            Self::Local {
                target,
                inline_type_guid,
            } => Some((target, inline_type_guid)),
            _ => None,
        }
    }

    pub fn target(&self) -> Option<u64> {
        match self {
            Self::Null => None,
            Self::Local { target, .. }
            | Self::CrossSegment { target, .. }
            | Self::CrossDocument { target, .. } => Some(*target),
        }
    }

    pub fn document_type(&self) -> Option<&str> {
        match self {
            Self::CrossDocument {
                inline_type_guid,
                target_type_guid,
                ..
            } => match (inline_type_guid.as_ref(), target_type_guid.as_ref()) {
                (Some(inline), Some(external))
                    if !inline.as_ref().eq_ignore_ascii_case(external.as_ref()) =>
                {
                    None
                }
                (Some(inline), _) => Some(inline.as_ref()),
                (_, Some(external)) => Some(external.as_ref()),
                _ => None,
            },
            _ => None,
        }
    }
}

impl Reference<String, String> {
    pub fn link_name(&self) -> Option<&str> {
        match self {
            Self::CrossDocument { link_name, .. } => Some(link_name),
            _ => None,
        }
    }
}

pub fn take_owned_reference(bytes: &[u8], at: &mut usize) -> Option<Reference<String, String>> {
    let reference = take_reference(bytes, at)?;
    Some(reference.into_owned())
}

impl Reference<&str, Utf16View<'_>> {
    pub fn into_owned(self) -> Reference<String, String> {
        let copy_guid = |guid: Option<&str>| guid.map(str::to_owned);
        match self {
            Reference::Null => Reference::Null,
            Reference::Local {
                target,
                inline_type_guid,
            } => Reference::Local {
                target,
                inline_type_guid: copy_guid(inline_type_guid),
            },
            Reference::CrossSegment {
                target,
                inline_type_guid,
                segment,
                asset_guid,
            } => Reference::CrossSegment {
                target,
                inline_type_guid: copy_guid(inline_type_guid),
                segment,
                asset_guid: asset_guid.map(|guid| guid.to_string()),
            },
            Reference::CrossDocument {
                target,
                inline_type_guid,
                segment,
                asset_guid,
                target_type_guid,
                link_name,
                version,
            } => Reference::CrossDocument {
                target,
                inline_type_guid: copy_guid(inline_type_guid),
                segment,
                asset_guid: asset_guid.to_string(),
                target_type_guid: target_type_guid.map(str::to_owned),
                link_name: link_name.to_string(),
                version: version.map(|(key, urn)| (key.to_string(), urn.to_string())),
            },
        }
    }
}

/// Take one reference, advancing `at` past every byte it owns.
///
/// The width is not fixed: a null reference is one byte, a same-segment
/// reference eleven, an inline-typed same-segment reference 51, a cross-segment
/// reference fifteen, and a cross-document reference carries an asset GUID, a
/// type GUID, a link name, and an optional version tail. Any arithmetic that
/// assumes one width desynchronizes on the first nonstandard reference.
pub fn take_reference<'a>(
    bytes: &'a [u8],
    at: &mut usize,
) -> Option<Reference<&'a str, Utf16View<'a>>> {
    let mut cursor = *at;
    let reference = take_reference_lossless(bytes, &mut cursor)?;
    if matches!(&reference, Reference::CrossDocument { inline_type_guid: Some(inline), target_type_guid: Some(external), .. } if !inline.eq_ignore_ascii_case(external))
    {
        return None;
    }
    *at = cursor;
    Some(reference)
}

pub fn take_reference_lossless<'a>(
    bytes: &'a [u8],
    at: &mut usize,
) -> Option<Reference<&'a str, Utf16View<'a>>> {
    let read = reference_fields::read_reference_fields(bytes, *at);
    let reference = read.reference?;
    *at = read.end;
    Some(reference)
}

pub const TYPED_LOCAL_REFERENCE_LEN: usize = 51;

/// The u32 target and type GUID of the typed local reference that occupies
/// exactly `bytes[at..at + 51]`: `01`, u64 target, LP-ASCII 36 type GUID,
/// `00 00`.
pub fn typed_local_reference(bytes: &[u8], at: usize) -> Option<(u32, &str)> {
    let mut cursor = at;
    let reference = take_reference(bytes, &mut cursor)?;
    let (target, guid) = reference.into_local()?;
    let guid = guid?;
    (cursor == at.checked_add(TYPED_LOCAL_REFERENCE_LEN)?)
        .then(|| u32::try_from(target).ok().map(|target| (target, guid)))
        .flatten()
}

/// The u32 target of the typed local reference that occupies exactly
/// `bytes[at..at + 51]`: `01`, u64 target, LP-ASCII 36 type GUID, `00 00`.
pub fn typed_local_reference_target(bytes: &[u8], at: usize) -> Option<u32> {
    typed_local_reference(bytes, at).map(|(target, _)| target)
}

pub fn local_reference_target(bytes: &[u8], at: usize, typed: bool) -> Option<u32> {
    if typed {
        typed_local_reference_target(bytes, at)
    } else if bytes.get(at) == Some(&1) && bytes.get(at + 5..at + 11) == Some(&[0u8; 6][..]) {
        View::u32_le_at(bytes, at + 1)
    } else {
        None
    }
}

const COUNT_LEN: usize = 4;

pub const fn local_reference_len(typed: bool) -> usize {
    if typed {
        TYPED_LOCAL_REFERENCE_LEN
    } else {
        PLAIN_LOCAL_REFERENCE_LEN
    }
}

/// The entries of a counted run of local references of one spelling.
pub fn reference_run<'a>(view: &mut View<'a>, typed: bool) -> Option<&'a [u8]> {
    let width = local_reference_len(typed);
    let stored = view.u32_le()?;
    let count = view.counted(u64::from(stored), width)?.get();
    let run = view.take(count.checked_mul(width)?)?;
    run.chunks_exact(width)
        .all(|entry| local_reference_target(entry, 0, typed).is_some())
        .then_some(run)
}

/// The records that a [`reference_run`] names, and where it stores their indices.
pub fn located_references(view: &mut View<'_>, typed: bool) -> Option<Vec<Located<u32>>> {
    let first = view.position().checked_add(COUNT_LEN)?;
    let width = local_reference_len(typed);
    reference_run(view, typed)?
        .chunks_exact(width)
        .enumerate()
        .map(|(ordinal, entry)| {
            Some(Located {
                value: local_reference_target(entry, 0, typed)?,
                offset: u64_from_index(first + ordinal * width + 1),
            })
        })
        .collect()
}

/// The [`located_references`] whose count is at `at`, and the position after them.
pub fn located_references_at(
    bytes: &[u8],
    at: usize,
    typed: bool,
) -> Option<(Vec<Located<u32>>, usize)> {
    let mut view = View::over_retained(bytes);
    view.seek(at)?;
    let references = located_references(&mut view, typed)?;
    Some((references, view.position()))
}

/// The records that a run of marked references names.
pub fn marked_references(view: &mut View<'_>) -> Option<Vec<u32>> {
    reference_run(view, false)?
        .chunks_exact(PLAIN_LOCAL_REFERENCE_LEN)
        .map(|entry| local_reference_target(entry, 0, false))
        .collect()
}

/// Pass the prologue of a record without properties: nine zero bytes, and a
/// presence byte that is `0`, or `1` before a zero property count.
pub fn skip_empty_prologue(view: &mut View<'_>) -> Option<()> {
    let zeros = |bytes: &[u8]| bytes.iter().all(|byte| *byte == 0).then_some(());
    zeros(view.take(9)?)?;
    match view.u8()? {
        0 => Some(()),
        1 => zeros(view.take(COUNT_LEN)?),
        _ => None,
    }
}

/// The position after the empty prologue of the record at `start`.
pub fn empty_prologue_end(bytes: &[u8], start: usize) -> Option<usize> {
    let mut view = View::over_retained(bytes);
    view.seek(start.checked_add(crate::layout::indexed_design_record_header::LEN)?)?;
    skip_empty_prologue(&mut view)?;
    Some(view.position())
}

pub fn is_guid_relaxed(value: &str) -> bool {
    matches!(value.len(), 36..=38)
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
}

/// Whether the first 36 bytes of `value` form a hyphenated hexadecimal GUID.
pub fn is_guid_prefix(value: &str) -> bool {
    value.get(..36).is_some_and(is_guid_hyphenated)
}

pub fn lp_utf16_bytes(value: &str) -> Result<Vec<u8>, CodecError> {
    let units: Vec<u8> = value.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let count = u32::try_from(units.len() / 2)
        .map_err(|_| CodecError::malformed("f3d UTF-16 code-unit count exceeds u32"))?;
    let mut out = count.to_le_bytes().to_vec();
    out.extend(units);
    Ok(out)
}

pub fn zero_fill_to(bytes: &mut Vec<u8>, length: usize) {
    if let Some(additional) = length.checked_sub(bytes.len()) {
        for _ in 0..additional {
            bytes.push(0);
        }
    } else {
        bytes.truncate(length);
    }
}
