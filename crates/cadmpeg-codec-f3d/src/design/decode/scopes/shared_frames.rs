// SPDX-License-Identifier: Apache-2.0
//! Small record-reference, transform, fixed-scalar and operation-code readers shared by several
//! scope families.

use crate::bytes::lp_ascii_filtered_view;
use crate::bytes::matrix_rows_at;
use crate::bytes::take_reference;
use crate::design::decode::text::fixed_relaxed_guid_text;
use crate::layout::typed_fixed_extrude_scalar_frame as typed_extrude_scalar;
use crate::metastream::IndexedRecordOffsets;
use crate::records::feature::extrude::DesignExtrudeOperation;
use crate::records::identity::Located;
use cadmpeg_core::decode::u64_from_index;
use cadmpeg_core::decode::View;
use cadmpeg_core::CodecError;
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

/// The start and the paired header of the one record `record_index` that has
/// `class_tag`, spans `frame_length` bytes and ends at a header with
/// `paired_class_tag`.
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
) -> Option<crate::records::sketch_placement::SketchPlacementMatrix> {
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

/// The type GUIDs of the scopes that own a typed fixed scalar frame: `Extrude`,
/// `Shell`, `SurfaceStitch`, `OffsetFaces`, `Sweep` and `Pipe`.
const TYPED_SCALAR_OWNER_TYPES: [&str; 6] = [
    "DD405BC2-D673-44F0-8833-5CB2A1C186C7",
    "E8063467-BC05-4688-8196-AECB90F0EFEE",
    "16722593-7399-4963-9EB3-656FE1949577",
    "D087EFE5-2D28-42E6-BB45-61739E7D0204",
    "FCBB1707-4450-46B3-9E65-0F61682EA8CA",
    crate::records::feature::path_features::pipe::PIPE_GUID,
];

pub(in crate::design) fn exact_fixed_scalar(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    record_index: u32,
) -> Option<FixedScalarFrame> {
    let mut candidates = records.frames(record_index).filter_map(|(start, end)| {
        let frame_length = end.checked_sub(start)?;
        if frame_length == typed_extrude_scalar::LEN {
            let owner = crate::bytes::typed_local_reference(
                bytes,
                start.checked_add(typed_extrude_scalar::OWNER_REFERENCE)?,
            )?;
            let parameter = crate::bytes::typed_local_reference(
                bytes,
                start.checked_add(typed_extrude_scalar::PARAMETER_REFERENCE)?,
            )?;
            let repeated_owner = crate::bytes::typed_local_reference(
                bytes,
                start.checked_add(typed_extrude_scalar::REPEATED_OWNER_REFERENCE)?,
            )?;
            let presentation = crate::bytes::typed_local_reference(
                bytes,
                start.checked_add(typed_extrude_scalar::PRESENTATION_REFERENCE)?,
            )?;
            let trailing_owner = crate::bytes::typed_local_reference(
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

/// Width of a field that the writer of a set leaves unset.
pub(super) const UNSET_LEN: usize = 4;

/// A nullable reference of a treatment set frame.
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

/// Reads the members of a treatment set frame in stored order.
pub(super) struct Members<'a>(pub(super) View<'a>);

impl Members<'_> {
    pub(super) fn zeros(&mut self, len: usize) -> Option<()> {
        zeros(&mut self.0, len)
    }

    /// A byte that is zero or one.
    pub(super) fn flag(&mut self) -> Option<bool> {
        match self.0.u8()? {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        }
    }

    /// A marked reference, or the zero byte of an absent one.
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
        let stored = self.0.u32_le()?;
        let count = self
            .0
            .counted(u64::from(stored), MARKED_REFERENCE_LEN)?
            .get();
        (0..count).map(|_| self.reference()?.record()).collect()
    }

    /// Passes a field that the writer leaves unset.
    pub(super) fn unset(&mut self) -> Option<()> {
        self.0.take(UNSET_LEN).map(|_| ())
    }
}

pub(in crate::design) fn extrude_operation_at(
    bytes: &[u8],
    offset: usize,
) -> Option<DesignExtrudeOperation> {
    match View::u32_le_at(bytes, offset)? {
        1 => Some(DesignExtrudeOperation::Join),
        2 => Some(DesignExtrudeOperation::Cut),
        3 => Some(DesignExtrudeOperation::Intersect),
        4 => Some(DesignExtrudeOperation::NewBody),
        _ => None,
    }
}

/// The boolean that the byte at `at` stores as 0 or 1.
pub(super) fn located_flag(bytes: &[u8], at: usize) -> Option<Located<bool>> {
    Some(Located {
        value: super::prologue_fields::flag_byte_at(bytes, at)?,
        offset: u64_from_index(at),
    })
}

/// Take `count` bytes that are all zero.
pub(in crate::design::decode) fn zeros(view: &mut View<'_>, count: usize) -> Option<()> {
    view.take(count)?
        .iter()
        .all(|byte| *byte == 0)
        .then_some(())
}

/// Byte length of a marked record reference.
pub(in crate::design::decode) const MARKED_REFERENCE_LEN: usize = 11;

/// Read `count` distinct marked record references and advance `cursor` past
/// them.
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

/// Read the occurrence and identity GUID texts of an identity record. The
/// occurrence text ends where the identity text starts.
pub(super) fn identity_guid_pair(
    bytes: &[u8],
    start: usize,
    occurrence: usize,
    identity: usize,
) -> Result<
    Option<(
        crate::records::mesh::DesignRelaxedGuidText,
        crate::records::mesh::DesignRelaxedGuidText,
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

    /// A typed fixed scalar frame for record 30 whose owner scope is record 10
    /// of type `owner_type`.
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

    #[test]
    fn offset_faces_typed_distance_keeps_signed_value() {
        for owner in [
            b"D087EFE5-2D28-42E6-BB45-61739E7D0204",
            b"D087EFE5-2D28-42e6-BB45-61739E7D0204",
        ] {
            let bytes = typed_scalar(owner);
            let records = crate::design::test_support::indexed_record_offsets_for_test(&bytes);
            let scalar = exact_fixed_scalar(&bytes, &records, 30).unwrap();
            assert_eq!(scalar.owner_record_index, Some(10));
            assert_eq!(scalar.value.get(), -2.5);
        }
    }

    #[test]
    fn typed_fixed_scalar_keeps_its_owner_ordinal_and_value() {
        let mut bytes = typed_scalar(EXTRUDE_TYPE);
        let records = crate::design::test_support::indexed_record_offsets_for_test(&bytes);
        let scalar = exact_fixed_scalar(&bytes, &records, 30).expect("typed fixed scalar");
        assert_eq!(scalar.owner_record_index, Some(10));
        assert_eq!(scalar.ordinal, 1);
        assert_eq!(scalar.value.get(), -2.5);
        assert_eq!(scalar.value_offset, 80);

        let parameter_target = typed_extrude_scalar::PARAMETER_REFERENCE + 1;
        let presentation_target = typed_extrude_scalar::PRESENTATION_REFERENCE + 1;
        bytes[parameter_target..parameter_target + 8].copy_from_slice(&32u64.to_le_bytes());
        bytes[presentation_target..presentation_target + 8].copy_from_slice(&31u64.to_le_bytes());
        assert_eq!(exact_fixed_scalar(&bytes, &records, 30), Some(scalar));

        bytes[presentation_target..presentation_target + 8].copy_from_slice(&32u64.to_le_bytes());
        assert!(exact_fixed_scalar(&bytes, &records, 30).is_none());

        bytes[presentation_target..presentation_target + 8].copy_from_slice(&31u64.to_le_bytes());
        for offset in [24, 147, 252] {
            bytes[offset + 13..offset + 49]
                .copy_from_slice(b"E8063467-BC05-4688-8196-AECB90F0EFEE");
        }
        assert_eq!(exact_fixed_scalar(&bytes, &records, 30), Some(scalar));

        bytes[265] = b'0';
        let records = crate::design::test_support::indexed_record_offsets_for_test(&bytes);
        assert!(exact_fixed_scalar(&bytes, &records, 30).is_none());
    }
}
