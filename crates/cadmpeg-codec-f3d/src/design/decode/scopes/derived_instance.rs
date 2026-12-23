// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::decode::{bounded_len, u64_from_index, DecodeContext, View};
use cadmpeg_core::CodecError;

use super::parameter_scope::ItemForm;
use crate::layout::{
    derived_instance_count_prefix as count_prefix, derived_instance_guid_trailer as guid_trailer,
    derived_instance_matrix as matrix_layout, derived_instance_prefix as prefix_layout,
    derived_instance_prefix_flagged as flagged_layout,
    derived_instance_reference as reference_layout, derived_instance_reference_pair as pair_layout,
    derived_instance_source_entry_prefix as entry_layout,
    derived_instance_suffix_prefix as suffix_layout, indexed_design_record_header as header_layout,
};
use crate::metastream::{next_indexed_record_offset, IndexedRecordOffsets};
use crate::records::feature::assembly_features::{
    DesignComponentOccurrence, DesignDerivedInstanceAuxiliaryPair, DesignDerivedInstanceCarrier,
    DesignDerivedInstanceConstruction, DesignDerivedInstancePlacement,
    DesignDerivedInstanceReference, DesignDerivedInstanceRelation, DesignDerivedInstanceSource,
    DesignDerivedInstanceSourcePlacement, DERIVED_INSTANCE_RELATION_TYPE_GUID,
    OCCURRENCE_PLACEMENT_TYPE_GUID,
};
use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use crate::records::mesh::{DesignGuidText, DesignRelaxedGuidText};

const SCOPE_TYPE_GUID: &str = "66E375EA-40F1-4115-8D83-0F23DD30593E";

enum ReadError {
    Form,
    Codec(CodecError),
}

impl From<CodecError> for ReadError {
    fn from(error: CodecError) -> Self {
        Self::Codec(error)
    }
}

type ReadResult<T> = Result<T, ReadError>;

pub(super) fn construction(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    scope: &DesignParameterScope,
    occurrences: &[DesignComponentOccurrence],
) -> Result<Option<DesignDerivedInstanceConstruction>, CodecError> {
    if scope.kind() != DesignFeatureKind::DerivedInstance {
        return Ok(None);
    }
    match read_construction(ctx, bytes, records, scope, occurrences) {
        Ok(value) => Ok(Some(value)),
        Err(ReadError::Form) => Ok(None),
        Err(ReadError::Codec(error)) => Err(error),
    }
}

fn read_construction(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    scope: &DesignParameterScope,
    occurrences: &[DesignComponentOccurrence],
) -> ReadResult<DesignDerivedInstanceConstruction> {
    let origin = usize::try_from(scope.byte_offset()).map_err(|_| ReadError::Form)?;
    let end = usize::try_from(scope.paired_byte_offset()).map_err(|_| ReadError::Form)?;
    let reference_at = usize::try_from(
        scope
            .reference_count_offset()
            .checked_sub(scope.byte_offset())
            .ok_or(ReadError::Form)?,
    )
    .map_err(|_| ReadError::Form)?;
    let frame = bytes.get(origin..end).ok_or(ReadError::Form)?;
    let prefix = frame.get(..reference_at).ok_or(ReadError::Form)?;
    let mut at = prologue_start(prefix)?;
    let reference = read_reference(ctx, prefix, &mut at)?;
    let count = read_count(prefix, &mut at, entry_layout::LEN)?;
    let mut placements = members(
        ctx,
        count,
        DesignDerivedInstanceSourcePlacement {
            reference: DesignDerivedInstanceReference::plain(0),
            placement: DesignDerivedInstancePlacement::Identity { flag_offset: 0 },
        },
        "F3D derived source placements",
    )?;
    for entry in &mut placements {
        entry.reference = read_reference(ctx, prefix, &mut at)?;
        entry.placement = read_placement(prefix, origin, &mut at)?;
    }
    let count = read_count(prefix, &mut at, pair_layout::LEN)?;
    let mut auxiliary_pairs = members(
        ctx,
        count,
        DesignDerivedInstanceAuxiliaryPair {
            auxiliary: DesignDerivedInstanceReference::plain(0),
            relation: DesignDerivedInstanceReference::plain(0),
        },
        "F3D derived auxiliary pairs",
    )?;
    for pair in &mut auxiliary_pairs {
        pair.auxiliary = read_reference(ctx, prefix, &mut at)?;
        pair.relation = read_reference(ctx, prefix, &mut at)?;
    }
    let count = read_count(prefix, &mut at, reference_layout::LEN)?;
    if count != auxiliary_pairs.len() {
        return Err(ReadError::Form);
    }
    let mut repeated_references = members(
        ctx,
        count,
        DesignDerivedInstanceReference::plain(0),
        "F3D derived repeated relations",
    )?;
    for entry in &mut repeated_references {
        *entry = read_reference(ctx, prefix, &mut at)?;
    }
    let mut pair_targets = members(ctx, count, 0u64, "F3D derived auxiliary membership")?;
    let mut repeat_targets = members(ctx, count, 0u64, "F3D derived repeated membership")?;
    for ((pair_target, repeat_target), (pair, repeat)) in pair_targets
        .iter_mut()
        .zip(&mut repeat_targets)
        .zip(auxiliary_pairs.iter().zip(&repeated_references))
    {
        *pair_target = pair.relation.target;
        *repeat_target = repeat.target;
    }
    pair_targets.sort_unstable();
    repeat_targets.sort_unstable();
    if pair_targets != repeat_targets {
        return Err(ReadError::Form);
    }
    if take(prefix, &mut at, suffix_layout::PRIMARY_RELATION_REFERENCE)? != [0; 4] {
        return Err(ReadError::Form);
    }
    let primary_reference = read_reference(ctx, prefix, &mut at)?;
    if take(prefix, &mut at, 1)? != [suffix_layout::CONTEXT_MARKER_VALUE] {
        return Err(ReadError::Form);
    }
    let context_placement = read_placement(prefix, origin, &mut at)?;
    let guid_at = at;
    let (guid, guid_end) =
        crate::bytes::lp_utf16_bounded(prefix, guid_at + guid_trailer::GUID, 36..=36)
            .ok_or(ReadError::Form)?;
    ctx.retain_bytes(u64_from_index(guid.len()), "F3D derived trailer GUID")?;
    let trailer_guid = DesignRelaxedGuidText::try_from(guid).map_err(|_| ReadError::Form)?;
    if guid_at.checked_add(guid_trailer::LEN) != Some(prefix.len())
        || prefix.get(guid_end..) != Some(&[0; 3])
    {
        return Err(ReadError::Form);
    }
    let mut at = reference_at;
    let count = read_count(frame, &mut at, reference_layout::LEN)?;
    if count != scope.reference_members().len() {
        return Err(ReadError::Form);
    }
    let mut sources = members(
        ctx,
        count,
        DesignDerivedInstanceSource {
            reference: DesignDerivedInstanceReference::plain(0),
            relation: None,
        },
        "F3D derived source references",
    )?;
    let mut targets = members(ctx, count, 0u64, "F3D derived reference membership")?;
    for ((source, target), expected) in sources
        .iter_mut()
        .zip(&mut targets)
        .zip(scope.reference_members().values())
    {
        source.reference = read_reference(ctx, frame, &mut at)?;
        if source.reference.target != u64::from(*expected) {
            return Err(ReadError::Form);
        }
        *target = source.reference.target;
        if source
            .reference
            .matches_type(DERIVED_INSTANCE_RELATION_TYPE_GUID)
        {
            source.relation = read_relation(ctx, bytes, records, scope, *expected, occurrences)?;
        }
    }
    targets.sort_unstable();
    targets.dedup();
    if targets.binary_search(&primary_reference.target).is_err()
        || placements
            .iter()
            .any(|entry| targets.binary_search(&entry.reference.target).is_err())
        || auxiliary_pairs
            .iter()
            .any(|pair| targets.binary_search(&pair.relation.target).is_err())
        || repeated_references
            .iter()
            .any(|reference| targets.binary_search(&reference.target).is_err())
    {
        return Err(ReadError::Form);
    }
    Ok(DesignDerivedInstanceConstruction {
        reference,
        placements,
        auxiliary_pairs,
        repeated_references,
        primary_reference,
        context_placement,
        trailer_guid,
        sources,
    })
}

/// The offset of the marked prologue reference of a counted prefix: after ten
/// zero bytes, or after nine zero bytes, the extension flag and four zero bytes.
fn prologue_start(prefix: &[u8]) -> ReadResult<usize> {
    let zeros = prefix
        .get(header_layout::LEN..flagged_layout::EXTENSION_FLAG)
        .ok_or(ReadError::Form)?;
    if zeros.iter().any(|byte| *byte != 0) {
        return Err(ReadError::Form);
    }
    match prefix.get(flagged_layout::EXTENSION_FLAG) {
        Some(0) => Ok(prefix_layout::REFERENCE_MARKER),
        Some(1)
            if prefix.get(flagged_layout::EXTENSION_FLAG + 1..flagged_layout::REFERENCE_MARKER)
                == Some(&[0; 4]) =>
        {
            Ok(flagged_layout::REFERENCE_MARKER)
        }
        _ => Err(ReadError::Form),
    }
}

fn members<T: Clone>(
    ctx: &DecodeContext<'_>,
    count: usize,
    placeholder: T,
    operation: &'static str,
) -> Result<Vec<T>, CodecError> {
    ctx.retain_bytes(
        u64_from_index(count)
            .checked_mul(u64_from_index(std::mem::size_of::<T>()))
            .ok_or_else(|| CodecError::malformed("F3D derived member storage overflows"))?,
        operation,
    )?;
    ctx.alloc_filled(count, placeholder, operation)
}

fn take<'a>(bytes: &'a [u8], at: &mut usize, count: usize) -> ReadResult<&'a [u8]> {
    let end = at.checked_add(count).ok_or(ReadError::Form)?;
    let value = bytes.get(*at..end).ok_or(ReadError::Form)?;
    *at = end;
    Ok(value)
}

fn read_count(bytes: &[u8], at: &mut usize, minimum: usize) -> ReadResult<usize> {
    let count = View::u32_le_at(bytes, *at).ok_or(ReadError::Form)?;
    take(bytes, at, count_prefix::LEN)?;
    bounded_len(
        u64::from(count),
        minimum,
        bytes.len().checked_sub(*at).ok_or(ReadError::Form)?,
    )
    .ok_or(ReadError::Form)
}

fn read_reference(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    at: &mut usize,
) -> ReadResult<DesignDerivedInstanceReference> {
    let reference = take_local_reference(bytes, at).ok_or(ReadError::Form)?;
    owned_reference(ctx, reference)
}

/// The target and the inline type GUID of a marked local reference.
type LocalReference<'a> = (u64, Option<&'a str>);

fn take_local_reference<'a>(bytes: &'a [u8], at: &mut usize) -> Option<LocalReference<'a>> {
    let mut end = *at;
    let reference = crate::bytes::take_reference(bytes, &mut end)?.into_local()?;
    *at = end;
    Some(reference)
}

fn owned_reference(
    ctx: &DecodeContext<'_>,
    (target, type_guid): LocalReference<'_>,
) -> ReadResult<DesignDerivedInstanceReference> {
    let type_guid = match type_guid {
        None => None,
        Some(guid) => {
            ctx.retain_bytes(
                u64_from_index(guid.len()),
                "F3D derived reference type GUID",
            )?;
            let mut owned = ctx.alloc_filled(guid.len(), 0u8, "F3D derived reference type GUID")?;
            owned.copy_from_slice(guid.as_bytes());
            let text = String::from_utf8(owned).map_err(|_| ReadError::Form)?;
            Some(DesignGuidText::try_from(text).map_err(|_| ReadError::Form)?)
        }
    };
    Ok(DesignDerivedInstanceReference { target, type_guid })
}

fn read_placement(
    bytes: &[u8],
    origin: usize,
    at: &mut usize,
) -> ReadResult<DesignDerivedInstancePlacement> {
    let flag_offset = u64_from_index(origin.checked_add(*at).ok_or(ReadError::Form)?);
    let flag = take(bytes, at, 1)?;
    match flag {
        [1] => Ok(DesignDerivedInstancePlacement::Identity { flag_offset }),
        [0] => {
            let offset = u64_from_index(origin.checked_add(*at).ok_or(ReadError::Form)?);
            let scalars = crate::bytes::f64s_at::<16>(bytes, *at).ok_or(ReadError::Form)?;
            take(bytes, at, matrix_layout::LEN)?;
            let mut value = [[cadmpeg_ir::scalar::FiniteReal::ZERO; 4]; 4];
            for (target, scalar) in value.iter_mut().flatten().zip(scalars) {
                *target = cadmpeg_ir::scalar::FiniteReal::try_from(scalar)
                    .map_err(|_| ReadError::Form)?;
            }
            Ok(DesignDerivedInstancePlacement::Matrix { value, offset })
        }
        _ => Err(ReadError::Form),
    }
}

fn read_relation(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    scope: &DesignParameterScope,
    record_index: u32,
    occurrences: &[DesignComponentOccurrence],
) -> ReadResult<Option<DesignDerivedInstanceRelation>> {
    let mut found = None;
    for origin in records.offsets(record_index) {
        let Some(end) = origin
            .checked_add(1)
            .and_then(|at| next_indexed_record_offset(bytes, at))
        else {
            continue;
        };
        let Some(frame) = bytes.get(*origin..end) else {
            continue;
        };
        match relation_frame(ctx, frame, scope.record_index, SCOPE_TYPE_GUID) {
            Ok(value) => {
                if found.is_some() {
                    return Ok(None);
                }
                found = Some(value);
            }
            Err(ReadError::Form) => {}
            Err(error) => return Err(error),
        }
    }
    let Some(mut relation) = found else {
        return Ok(None);
    };
    if !relation
        .carrier_reference
        .matches_type(OCCURRENCE_PLACEMENT_TYPE_GUID)
    {
        return Ok(Some(relation));
    }
    let Some(stream) = crate::ids::native_stream(&scope.id) else {
        return Ok(Some(relation));
    };
    let mut candidates = occurrences.iter().filter(|candidate| {
        crate::ids::native_stream(&candidate.id) == Some(stream)
            && u64::from(candidate.record_index) == relation.carrier_reference.target
    });
    let Some(carrier) = candidates.next() else {
        return Ok(Some(relation));
    };
    if candidates.next().is_some() {
        return Ok(Some(relation));
    }
    ctx.retain_bytes(
        u64_from_index(carrier.component_guid.as_str().len())
            .checked_add(u64_from_index(carrier.occurrence_guid.as_str().len()))
            .ok_or_else(|| {
                CodecError::malformed("F3D derived carrier identity storage overflows")
            })?,
        "F3D derived carrier identities",
    )?;
    relation.carrier = Some(DesignDerivedInstanceCarrier {
        component_record_index: carrier.component_record_index,
        component_guid: carrier.component_guid.clone(),
        occurrence_guid: carrier.occurrence_guid.clone(),
        transform: carrier.transform().map_or(
            crate::records::sketch_placement::SketchPlacementMatrix::IDENTITY,
            |matrix| matrix.value,
        ),
    });
    Ok(Some(relation))
}

fn relation_frame(
    ctx: &DecodeContext<'_>,
    frame: &[u8],
    scope_record_index: u32,
    owner_type: &str,
) -> ReadResult<DesignDerivedInstanceRelation> {
    let relation = relation_members(ctx, frame)?;
    if relation.scope_reference.target != u64::from(scope_record_index)
        || !relation.scope_reference.matches_type(owner_type)
    {
        return Err(ReadError::Form);
    }
    Ok(relation)
}

/// The placement-carrier reference of the occurrence relation that `frame`
/// holds in the form `form`, whichever timeline item its scope
/// reference names.
pub(in crate::design::decode) fn relation_carrier(
    frame: &[u8],
    form: ItemForm,
) -> Option<LocalReference<'_>> {
    let lengths: &[usize] = match form {
        ItemForm::Marked => &[crate::layout::component_insert_relation_child_393_58::LEN],
        ItemForm::Slotted => &[crate::layout::component_insert_relation_345_57::LEN],
        ItemForm::Unslotted => &[
            crate::layout::component_insert_relation_345_57::LEN,
            crate::layout::component_insert_typed_relation_177::LEN,
        ],
    };
    if !lengths.contains(&frame.len()) {
        return None;
    }
    let references = relation_references(frame)?;
    references
        .iter()
        .all(|(_, guid)| guid.is_none_or(crate::bytes::is_guid_hyphenated))
        .then_some(references[0])
}

fn relation_members(
    ctx: &DecodeContext<'_>,
    frame: &[u8],
) -> ReadResult<DesignDerivedInstanceRelation> {
    let [carrier, middle, scope] = relation_references(frame).ok_or(ReadError::Form)?;
    Ok(DesignDerivedInstanceRelation {
        carrier_reference: owned_reference(ctx, carrier)?,
        middle_reference: owned_reference(ctx, middle)?,
        scope_reference: owned_reference(ctx, scope)?,
        carrier: None,
    })
}

/// The carrier, the middle and the scope reference of the occurrence relation
/// that fills `frame`.
fn relation_references(frame: &[u8]) -> Option<[LocalReference<'_>; 3]> {
    if frame.get(header_layout::LEN..prefix_layout::REFERENCE_MARKER)? != [0; 10] {
        return None;
    }
    let mut at = prefix_layout::REFERENCE_MARKER;
    let carrier = take_local_reference(frame, &mut at)?;
    let separator: &[u8] = match frame.get(at)? {
        0 => &[0; 2],
        _ => &[1, 0, 0],
    };
    at = after(frame, at, separator)?;
    let middle = take_local_reference(frame, &mut at)?;
    at = after(frame, at, &[0])?;
    let scope = take_local_reference(frame, &mut at)?;
    (at == frame.len()).then_some([carrier, middle, scope])
}

/// The offset after `expected` at `at` of `frame`.
fn after(frame: &[u8], at: usize, expected: &[u8]) -> Option<usize> {
    let end = at.checked_add(expected.len())?;
    (frame.get(at..end)? == expected).then_some(end)
}

/// The plain relation of a creation step, with whether its carrier reference
/// is followed by the flagged separator `01 00 00` of the 58-byte form.
pub(in crate::design::decode) fn group_relation(
    ctx: &DecodeContext<'_>,
    frame: &[u8],
    group_record_index: u32,
    group_type: &str,
) -> Result<Option<(DesignDerivedInstanceRelation, bool)>, CodecError> {
    match relation_frame(ctx, frame, group_record_index, group_type) {
        Ok(relation)
            if relation.carrier_reference.type_guid.is_none()
                && relation.middle_reference.type_guid.is_none()
                && relation.scope_reference.type_guid.is_none() =>
        {
            let flagged =
                frame.get(prefix_layout::REFERENCE_MARKER + reference_layout::LEN) == Some(&1);
            Ok(Some((relation, flagged)))
        }
        Ok(_) => Ok(None),
        Err(ReadError::Form) => Ok(None),
        Err(ReadError::Codec(error)) => Err(error),
    }
}
