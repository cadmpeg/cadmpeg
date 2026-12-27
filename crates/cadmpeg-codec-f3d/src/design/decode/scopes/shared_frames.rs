// SPDX-License-Identifier: Apache-2.0
//! Small record-reference, transform, fixed-scalar and operation-code readers shared by several
//! scope families.

use super::sheet_metal_rule::typed;
use crate::design::decode::meta::StreamTypes;
use crate::design::decode::text::fixed_relaxed_guid_text;
use crate::design::{design_feature_family, DesignFeatureFamily};
use crate::layout::indexed_design_record_header as indexed_header;
use crate::layout::typed_fixed_extrude_scalar_frame as typed_extrude_scalar;
use crate::metastream::IndexedRecordOffsets;
use cadmpeg_core::decode::u64_from_index;
use cadmpeg_core::decode::View;
use cadmpeg_core::CodecError;
use cadmpeg_f3d_native::bytes::lp_ascii_filtered_view;
use cadmpeg_f3d_native::bytes::matrix_rows_at;
use cadmpeg_f3d_native::bytes::zeros_in;
use cadmpeg_f3d_native::bytes::{
    local_reference_target, take_reference, TYPED_LOCAL_REFERENCE_LEN,
};
use cadmpeg_f3d_native::records::feature::extrude::DesignExtrudeOperation;
use cadmpeg_f3d_native::records::feature::scope::{
    DesignFeatureKind, DesignParameterScope, DesignScopePayloadMut,
};
use cadmpeg_f3d_native::records::identity::Located;
use cadmpeg_ir::scalar::FiniteReal;

pub(in crate::design::decode) fn exact_indexed_header_at(
    bytes: &[u8],
    start: usize,
    record_index: u32,
) -> Option<String> {
    let (class_tag, after_tag) = lp_ascii_filtered_view(bytes, start, 3..=3, u8::is_ascii_digit)?;
    (View::u32_le_at(bytes, after_tag)? == record_index).then(|| class_tag.to_owned())
}

pub(super) fn exact_same_segment_record_reference(bytes: &[u8], at: usize) -> Option<(u32, u64)> {
    let mut cursor = at;
    let reference = take_reference(bytes, &mut cursor)?;
    let target = u32::try_from(reference.local()?.0).ok()?;
    (cursor == at.checked_add(11)?).then_some((target, u64::try_from(at.checked_add(1)?).ok()?))
}

pub(super) fn exact_record_frame(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    record_index: u32,
    [class_tag, paired_class_tag]: [&str; 2],
    frame_length: usize,
) -> Option<(usize, usize)> {
    let mut candidates = records.frames(record_index).filter(|(start, paired_at)| {
        Some(*paired_at) == start.checked_add(frame_length)
            && exact_indexed_header_at(bytes, *start, record_index).as_deref() == Some(class_tag)
            && exact_indexed_header_at(bytes, *paired_at, record_index).as_deref()
                == Some(paired_class_tag)
    });
    let candidate = candidates.next()?;
    candidates.next().is_none().then_some(candidate)
}

pub(in crate::design::decode) fn rigid_transform_at(
    bytes: &[u8],
    at: usize,
) -> Option<cadmpeg_f3d_native::records::sketch_placement::SketchPlacementMatrix> {
    matrix_rows_at(bytes, at)?.try_into().ok()
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::design) struct FixedScalarFrame<T = FiniteReal> {
    pub(in crate::design) start: u64,
    pub(in crate::design) end: u64,
    pub(in crate::design) owner_record_index: Option<u32>,
    pub(in crate::design) ordinal: u8,
    pub(in crate::design) value: T,
    pub(in crate::design) value_offset: u64,
}

/// `Shell`, `SurfaceStitch`, `OffsetFaces`, `Sweep` and `Pipe`.
const TYPED_SCALAR_OWNER_TYPES: [&str; 6] = [
    "DD405BC2-D673-44F0-8833-5CB2A1C186C7",
    "E8063467-BC05-4688-8196-AECB90F0EFEE",
    "16722593-7399-4963-9EB3-656FE1949577",
    "D087EFE5-2D28-42E6-BB45-61739E7D0204",
    "FCBB1707-4450-46B3-9E65-0F61682EA8CA",
    cadmpeg_f3d_native::records::feature::path_features::pipe::PIPE_GUID,
];

pub(in crate::design) fn exact_fixed_scalar(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    record_index: u32,
) -> Option<FixedScalarFrame> {
    let mut candidates = records.frames(record_index).filter_map(|(start, end)| {
        let frame_length = end.checked_sub(start)?;
        if frame_length == typed_extrude_scalar::LEN {
            let owner = cadmpeg_f3d_native::bytes::typed_local_reference(
                bytes,
                start.checked_add(typed_extrude_scalar::OWNER_REFERENCE)?,
            )?;
            let parameter = cadmpeg_f3d_native::bytes::typed_local_reference(
                bytes,
                start.checked_add(typed_extrude_scalar::PARAMETER_REFERENCE)?,
            )?;
            let repeated_owner = cadmpeg_f3d_native::bytes::typed_local_reference(
                bytes,
                start.checked_add(typed_extrude_scalar::REPEATED_OWNER_REFERENCE)?,
            )?;
            let presentation = cadmpeg_f3d_native::bytes::typed_local_reference(
                bytes,
                start.checked_add(typed_extrude_scalar::PRESENTATION_REFERENCE)?,
            )?;
            let trailing_owner = cadmpeg_f3d_native::bytes::typed_local_reference(
                bytes,
                start.checked_add(typed_extrude_scalar::TRAILING_OWNER_REFERENCE)?,
            )?;
            let mut companion_indices = [parameter.0, presentation.0];
            companion_indices.sort_unstable();
            if bytes.get(start + 11..start + 19) != Some(&[0; 8])
                || bytes.get(start + 19..start + 24) != Some(&[1, 1, 0, 0, 0])
                || !TYPED_SCALAR_OWNER_TYPES
                    .iter()
                    .any(|guid| guid.eq_ignore_ascii_case(owner.1))
                || repeated_owner != owner
                || trailing_owner != owner
                || companion_indices != [record_index.checked_add(1)?, record_index.checked_add(2)?]
                || parameter.1 != "7A6A3D31-BE74-4E19-9115-20642944C2E4"
                || !matches!(
                    presentation.1,
                    "6CCF41D5-40BE-48ED-A834-18F3EAED6C57" | "8C780195-72C0-4A56-A911-E43AB14357F2"
                )
                || bytes.get(
                    start + typed_extrude_scalar::ZERO_RUN..start + typed_extrude_scalar::VALUE,
                ) != Some(&[0; 4])
            {
                return None;
            }
            let value_offset = start.checked_add(typed_extrude_scalar::VALUE)?;
            return Some(FixedScalarFrame {
                start: u64::try_from(start).ok()?,
                end: u64::try_from(end).ok()?,
                owner_record_index: Some(owner.0),
                ordinal: *bytes.get(start.checked_add(typed_extrude_scalar::ORDINAL)?)?,
                value: FiniteReal::new(View::f64_le_at(bytes, value_offset)?)?,
                value_offset: u64::try_from(value_offset).ok()?,
            });
        }
        matches!(frame_length, 100 | 103 | 104 | 105).then_some(())?;
        if frame_length == 100 || frame_length == 103 {
            let (_, after_tag) = lp_ascii_filtered_view(bytes, start, 3..=3, u8::is_ascii_digit)?;
            if after_tag != start + 7
                || bytes.get(start + 11..start + 19) != Some(&[0; 8])
                || bytes.get(start + 19..start + 24) != Some(&[1, 1, 0, 0, 0])
                || bytes.get(start + 29..start + 35) != Some(&[0; 6])
                || bytes.get(start + 36..start + 40) != Some(&[0; 4])
            {
                return None;
            }
            if frame_length == 103
                && (marked_record_reference(bytes, start + 24).is_none()
                    || marked_record_reference(bytes, start + 48).is_none()
                    || marked_record_reference(bytes, start + 67)
                        != View::u32_le_at(bytes, start + 25)
                    || !matches!(bytes.get(start + 78..start + 80), Some([0, 0] | [1, 0 | 1]))
                    || marked_record_reference(bytes, start + 80).is_none()
                    || bytes.get(start + 85..start + 92) != Some(&[0; 7])
                    || marked_record_reference(bytes, start + 92)
                        != View::u32_le_at(bytes, start + 25))
            {
                return None;
            }
        }
        let value = FiniteReal::new(View::f64_le_at(bytes, start + 40)?)?;
        Some(FixedScalarFrame {
            start: u64::try_from(start).ok()?,
            end: u64::try_from(end).ok()?,
            owner_record_index: (bytes.get(start + 24) == Some(&1))
                .then(|| View::u32_le_at(bytes, start + 25))
                .flatten(),
            ordinal: *bytes.get(start + 35)?,
            value,
            value_offset: u64::try_from(start + 40).ok()?,
        })
    });
    let candidate = candidates.next()?;
    candidates.next().is_none().then_some(candidate)
}

pub(in crate::design::decode) fn marked_reference(bytes: &[u8], at: usize) -> Option<u32> {
    (bytes.get(at) == Some(&1)).then(|| View::u32_le_at(bytes, at + 1))?
}

pub(in crate::design::decode) fn marked_record_reference(bytes: &[u8], at: usize) -> Option<u32> {
    if bytes.get(at) != Some(&1) || bytes.get(at + 5..at + 11)? != [0; 6] {
        return None;
    }
    View::u32_le_at(bytes, at + 1)
}

const COUNT_LEN: usize = 4;
pub(super) const UNSET_LEN: usize = 4;

#[derive(Clone, Copy)]
pub(super) enum Nullable {
    Absent,
    Record(u32),
}

impl Nullable {
    pub(super) fn record(self) -> Option<u32> {
        match self {
            Self::Absent => None,
            Self::Record(record) => Some(record),
        }
    }
}

pub(super) struct Members<'a>(pub(super) View<'a>);

impl Members<'_> {
    pub(super) fn zeros(&mut self, len: usize) -> Option<()> {
        zeros(&mut self.0, len)
    }

    pub(super) fn flag(&mut self) -> Option<bool> {
        match self.0.u8()? {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        }
    }

    pub(super) fn reference(&mut self) -> Option<Nullable> {
        match self.0.u8()? {
            0 => return Some(Nullable::Absent),
            1 => {}
            _ => return None,
        }
        let target = self.0.u32_le()?;
        self.zeros(MARKED_REFERENCE_LEN - 5)?;
        Some(Nullable::Record(target))
    }

    pub(super) fn run(&mut self) -> Option<Vec<u32>> {
        marked_references(&mut self.0)
    }

    pub(super) fn unset(&mut self) -> Option<()> {
        self.0.take(UNSET_LEN).map(|_| ())
    }
}

pub(in crate::design) fn extrude_operation_at(
    bytes: &[u8],
    offset: usize,
) -> Option<DesignExtrudeOperation> {
    DesignExtrudeOperation::from_code(View::u32_le_at(bytes, offset)?)
}

pub(super) fn located_flag(bytes: &[u8], at: usize) -> Option<Located<bool>> {
    Some(Located {
        value: super::prologue_fields::flag_byte_at(bytes, at)?,
        offset: u64_from_index(at),
    })
}

pub(in crate::design::decode) fn zeros(view: &mut View<'_>, count: usize) -> Option<()> {
    zeros_in(view.take(count)?, 0..count).then_some(())
}

/// The end of the run of `len` zero bytes at `at`.
pub(in crate::design::decode) fn zero_run_end(
    bytes: &[u8],
    at: usize,
    len: usize,
) -> Option<usize> {
    let end = at.checked_add(len)?;
    zeros_in(bytes, at..end).then_some(end)
}

pub(in crate::design::decode) fn local_reference_len(typed: bool) -> usize {
    if typed {
        TYPED_LOCAL_REFERENCE_LEN
    } else {
        MARKED_REFERENCE_LEN
    }
}

/// The entries of a counted run of local references of one spelling.
pub(super) fn reference_run<'a>(view: &mut View<'a>, typed: bool) -> Option<&'a [u8]> {
    let width = local_reference_len(typed);
    let stored = view.u32_le()?;
    let count = view.counted(u64::from(stored), width)?.get();
    let run = view.take(count.checked_mul(width)?)?;
    run.chunks_exact(width)
        .all(|entry| local_reference_target(entry, 0, typed).is_some())
        .then_some(run)
}

/// The records that a [`reference_run`] names, and where it stores their indices.
pub(in crate::design::decode) fn located_references(
    view: &mut View<'_>,
    typed: bool,
) -> Option<Vec<Located<u32>>> {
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

/// The records that a run of marked references names.
pub(in crate::design::decode) fn marked_references(view: &mut View<'_>) -> Option<Vec<u32>> {
    reference_run(view, false)?
        .chunks_exact(MARKED_REFERENCE_LEN)
        .map(|entry| marked_record_reference(entry, 0))
        .collect()
}

/// Pass the prologue of a record without properties: nine zero bytes, and a
/// presence byte that is `0`, or `1` before a zero property count.
pub(in crate::design::decode) fn skip_empty_prologue(view: &mut View<'_>) -> Option<()> {
    zeros(view, 9)?;
    match view.u8()? {
        0 => Some(()),
        1 => zeros(view, COUNT_LEN),
        _ => None,
    }
}

/// The position after the empty prologue of the record at `start`.
pub(in crate::design::decode) fn empty_prologue_end(bytes: &[u8], start: usize) -> Option<usize> {
    let mut view = View::over_retained(bytes);
    view.seek(start.checked_add(indexed_header::LEN)?)?;
    skip_empty_prologue(&mut view)?;
    Some(view.position())
}

/// The frame of a `Chamfer` or `Fillet` scope of `family`, and the position
/// after its prologue.
pub(super) fn treatment_scope_prologue<'a>(
    bytes: &'a [u8],
    scope: &DesignParameterScope,
    family: DesignFeatureFamily,
) -> Option<(&'a [u8], usize)> {
    if design_feature_family(&scope.kind()) != Some(family) {
        return None;
    }
    let start = usize::try_from(scope.byte_offset()).ok()?;
    let end = start.checked_add(usize::try_from(scope.frame_length()).ok()?)?;
    let frame = bytes.get(start..end)?;
    Some((frame, empty_prologue_end(frame, 0)?))
}

/// Read the operation of each scope of `kind` whose record has the type `guid`
/// in `version`, and write it to the payload slot that `slot` selects.
pub(super) fn bind_typed_scope<T>(
    scopes: &mut [DesignParameterScope],
    types: &StreamTypes<'_>,
    (kind, guid, version): (DesignFeatureKind, &str, u32),
    read: impl Fn(&DesignParameterScope) -> Option<T>,
    slot: impl for<'a> Fn(DesignScopePayloadMut<'a>) -> Option<&'a mut Option<T>>,
) {
    for scope in scopes
        .iter_mut()
        .filter(|scope| scope.kind() == kind && typed(types, scope.record_index, guid, version))
    {
        let value = read(scope);
        if let Some(slot) = slot(scope.payload_mut()) {
            *slot = value;
        }
    }
}

pub(in crate::design::decode) const MARKED_REFERENCE_LEN: usize = 11;

pub(super) fn distinct_marked_references(
    frame: &[u8],
    cursor: &mut usize,
    count: u32,
) -> Option<Vec<u32>> {
    let count = usize::try_from(count).ok()?;
    if count > frame.len() / MARKED_REFERENCE_LEN {
        return None;
    }
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for _ in 0..count {
        let value = marked_record_reference(frame, *cursor)?;
        if !seen.insert(value) {
            return None;
        }
        out.push(value);
        *cursor += MARKED_REFERENCE_LEN;
    }
    Some(out)
}

pub(super) fn identity_guid_pair(
    bytes: &[u8],
    start: usize,
    occurrence: usize,
    identity: usize,
) -> Result<
    Option<(
        cadmpeg_f3d_native::records::mesh::DesignRelaxedGuidText,
        cadmpeg_f3d_native::records::mesh::DesignRelaxedGuidText,
        u64,
        u64,
    )>,
    CodecError,
> {
    (|| {
        let occurrence_at = start.checked_add(occurrence)?;
        let identity_at = start.checked_add(identity)?;
        let (occurrence_guid, occurrence_end) = match fixed_relaxed_guid_text(bytes, occurrence_at)
        {
            Ok(Some(value)) => value,
            Ok(None) => return None,
            Err(error) => return Some(Err(error)),
        };
        let (identity_guid, identity_end) = match fixed_relaxed_guid_text(bytes, identity_at) {
            Ok(Some(value)) => value,
            Ok(None) => return None,
            Err(error) => return Some(Err(error)),
        };
        if occurrence_end != identity_at || identity_end != identity_at.checked_add(76)? {
            return None;
        }
        Some(Ok((
            occurrence_guid,
            identity_guid,
            u64::try_from(occurrence_at.checked_add(4)?).ok()?,
            u64::try_from(identity_at.checked_add(4)?).ok()?,
        )))
    })()
    .transpose()
}

#[cfg(test)]
mod tests {
    use super::exact_fixed_scalar;
    use super::typed_extrude_scalar;

    const EXTRUDE_TYPE: &[u8; 36] = b"DD405BC2-D673-44F0-8833-5CB2A1C186C7";
    const SHELL_TYPE: &[u8; 36] = b"E8063467-BC05-4688-8196-AECB90F0EFEE";
    const SWEEP_TYPE: &[u8; 36] = b"FCBB1707-4450-46B3-9E65-0F61682EA8CA";
    const PIPE_TYPE: &[u8; 36] = b"73615646-8752-4EE6-AD02-0B90804B7CD7";
    const STITCH_TYPE: &[u8; 36] = b"16722593-7399-4963-9EB3-656FE1949577";

    fn typed_scalar(owner_type: &[u8; 36]) -> Vec<u8> {
        let mut bytes = vec![0; typed_extrude_scalar::LEN];
        bytes[0..4].copy_from_slice(&3u32.to_le_bytes());
        bytes[4..7].copy_from_slice(b"326");
        bytes[7..11].copy_from_slice(&30u32.to_le_bytes());
        bytes[19..24].copy_from_slice(&[1, 1, 0, 0, 0]);
        let mut reference = |offset: usize, target: u64, guid: &[u8; 36]| {
            bytes[offset] = 1;
            bytes[offset + 1..offset + 9].copy_from_slice(&target.to_le_bytes());
            bytes[offset + 9..offset + 13].copy_from_slice(&36u32.to_le_bytes());
            bytes[offset + 13..offset + 49].copy_from_slice(guid);
        };
        reference(24, 10, owner_type);
        reference(88, 31, b"7A6A3D31-BE74-4E19-9115-20642944C2E4");
        reference(147, 10, owner_type);
        reference(200, 32, b"6CCF41D5-40BE-48ED-A834-18F3EAED6C57");
        reference(252, 10, owner_type);
        bytes[75] = 1;
        bytes[80..88].copy_from_slice(&(-2.5f64).to_le_bytes());
        bytes.extend_from_slice(&3u32.to_le_bytes());
        bytes.extend_from_slice(b"260");
        bytes.extend_from_slice(&30u32.to_le_bytes());
        bytes
    }

    #[test]
    fn a_typed_fixed_scalar_belongs_to_a_scope_of_a_listed_type() {
        for owner in [EXTRUDE_TYPE, SHELL_TYPE, STITCH_TYPE, SWEEP_TYPE, PIPE_TYPE] {
            let bytes = typed_scalar(owner);
            let records = crate::design::test_support::indexed_record_offsets_for_test(&bytes);
            let scalar = exact_fixed_scalar(&bytes, &records, 30).expect("typed fixed scalar");
            assert_eq!(scalar.owner_record_index, Some(10));
            assert_eq!(scalar.value.get(), -2.5);
        }
        let bytes = typed_scalar(b"00000000-0000-0000-0000-000000000000");
        let records = crate::design::test_support::indexed_record_offsets_for_test(&bytes);
        assert!(exact_fixed_scalar(&bytes, &records, 30).is_none());
    }
}
