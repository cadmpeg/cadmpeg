// SPDX-License-Identifier: Apache-2.0

use crate::bytes::lp_utf16_bounded;
use crate::bytes::typed_local_reference;
use cadmpeg_core::decode::u64_from_index;

use super::shared_frames::rigid_transform_at;
use crate::bytes::lp_ascii_filtered_view;
use crate::metastream::next_indexed_record_offset;
use crate::metastream::IndexedRecordOffsets;

use crate::design::decode::text::relaxed_guid_end;
use crate::design::decode::text::{fixed_guid_end, fixed_utf16_ascii_eq};
use crate::ids::native_stream;
use crate::layout::component_insert_carrier_334_prefix as component_carrier_334;
use crate::layout::component_insert_identity_scope_272_prefix as identity_insert;
use crate::layout::component_insert_identity_scope_compact as component_identity_scope;
use crate::layout::component_insert_identity_scope_shifted_prefix as component_identity_shifted;
use crate::layout::component_insert_matrix_scope_400_prefix as matrix_insert;
use crate::layout::component_insert_matrix_scope_414_264_prefix as component_matrix_414;
use crate::layout::component_insert_relation_345_57 as component_insert_relation_345;
use crate::layout::component_insert_relation_child_393_58 as component_insert_relation_child_393;
use crate::layout::component_insert_scope_283_262_257 as component_scope_283_257;
use crate::layout::component_insert_scope_283_262_385 as component_scope_283_385;
use crate::layout::component_insert_typed_matrix_scope_584_prefix as typed_insert;
use crate::layout::component_insert_typed_relation_177 as typed_relation;
use crate::records::feature::assembly_features;
use crate::records::feature::assembly_features::DesignComponentInsertConstruction;
use crate::records::feature::assembly_features::DesignComponentOccurrence;
use crate::records::feature::assembly_features::DesignCopyPasteComponentOperation;
use crate::records::feature::patterns;
use crate::records::feature::patterns::DesignRectangularPatternInstances;
use crate::records::feature::scope;
use crate::records::feature::scope::DesignParameterScope;
use cadmpeg_core::decode::View;
use cadmpeg_core::CodecError;
use cadmpeg_ir::report::loss::LossNote;

use crate::loss::F3dLossCode;

pub(super) fn exact_component_insert_construction(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    scope: &DesignParameterScope,
) -> Result<Option<DesignComponentInsertConstruction>, CodecError> {
    scope
        .canonical_name_frame_length()
        .and_then(|frame_length| {
            component_insert_construction_as(bytes, records, scope, frame_length, false)
        })
        .transpose()
}

/// The construction of a `Component Insert` scope: its exact reading, or else
/// its reading as a frame of the generation map, which charges
/// `feature.component-insert-frame-form-assumed` with the assumption that it
/// makes.
pub(super) fn component_insert_construction(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    scope: &DesignParameterScope,
    losses: &mut Vec<LossNote>,
) -> Result<Option<DesignComponentInsertConstruction>, CodecError> {
    if let Some(construction) = exact_component_insert_construction(bytes, records, scope)? {
        return Ok(Some(construction));
    }
    let Some((construction, reading)) =
        tail_form_component_insert_construction(bytes, records, scope)?
    else {
        return Ok(None);
    };
    let frame_length = scope.canonical_name_frame_length().unwrap_or_default();
    let lengths = |forms: &[u64]| {
        forms
            .iter()
            .map(u64::to_string)
            .collect::<Vec<_>>()
            .join("- and ")
    };
    let message = match reading {
        FrameFormReading::Tail { read, candidates } => format!(
            "{}: the {frame_length}-byte Component Insert frame is read as the {}-byte frame{}; the frames of the map with the same prologue and a scope tail of its relation generation are the {}-byte frame{}; its scope tail is assumed not to change the insert (DR-4360).",
            scope.id,
            lengths(&read),
            if read.len() > 1 { "s" } else { "" },
            lengths(&candidates),
            if candidates.len() > 1 { "s" } else { "" },
        ),
        FrameFormReading::TypedPrologue { marked, identity } => format!(
            "{}: the {frame_length}-byte typed Component Insert frame is read as the {}-byte typed frame; its {} is assumed to keep the fields of that frame (DR-4360A).",
            scope.id,
            assembly_features::TYPED_COMPONENT_INSERT_FRAME_LENGTH,
            match (marked, identity) {
                (true, true) => "marked head and identity placement",
                (true, false) => "marked head",
                (false, _) => "identity placement",
            },
        ),
    };
    losses.push(F3dLossCode::FeatureComponentInsertFrameFormAssumed.note(message));
    Ok(Some(construction))
}

/// What a `Component Insert` scope outside the generation map is read as.
#[derive(Debug, PartialEq, Eq)]
enum FrameFormReading {
    /// The mapped frames with the same prologue and a scope tail of the same
    /// relation generation (`candidates`), of which the frames `read` decode
    /// to the construction.
    Tail {
        read: Vec<u64>,
        candidates: Vec<u64>,
    },
    /// The typed frame, whose prologue has the marked head, the identity
    /// placement, or both.
    TypedPrologue { marked: bool, identity: bool },
}

/// The construction of a `Component Insert` scope whose prologue and scope
/// tail form no frame of the generation map, and what it is read as.
///
/// The 76-, 77- and 87-byte tails name the 57-byte relation, and the 78- and
/// 88-byte tails the 58-byte relation. The scope is read as each mapped frame
/// with the same prologue and a tail of its relation generation, and has a
/// construction when every such frame that decodes gives the same one. A
/// typed prologue with the 196-byte typed tail is read as the typed frame.
fn tail_form_component_insert_construction(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    scope: &DesignParameterScope,
) -> Result<Option<(DesignComponentInsertConstruction, FrameFormReading)>, CodecError> {
    let Some((head_length, prologue, tail)) = unmapped_component_insert_frame(bytes, scope) else {
        return Ok(None);
    };
    if prologue.typed {
        let form = assembly_features::TYPED_COMPONENT_INSERT_FRAME_LENGTH;
        let reading = FrameFormReading::TypedPrologue {
            marked: prologue.head == InsertPrologueHead::Marked,
            identity: !prologue.matrix,
        };
        return Ok(
            component_insert_construction_as(bytes, records, scope, form, true)
                .transpose()?
                .map(|construction| (construction, reading)),
        );
    }
    let generation: &[u64] =
        if assembly_features::INSERT_TAILS_WITH_57_BYTE_RELATION.contains(&tail) {
            &assembly_features::INSERT_TAILS_WITH_57_BYTE_RELATION
        } else {
            &assembly_features::INSERT_TAILS_WITH_58_BYTE_RELATION
        };
    let mut decoded = Vec::new();
    let mut candidates = Vec::new();
    for &mapped_tail in prologue.mapped_tails() {
        if !generation.contains(&mapped_tail) {
            continue;
        }
        let Some(form) = head_length.checked_add(mapped_tail) else {
            continue;
        };
        candidates.push(form);
        if let Some(construction) =
            component_insert_construction_as(bytes, records, scope, form, false).transpose()?
        {
            decoded.push((construction, form));
        }
    }
    Ok(agreeing_construction(decoded)
        .map(|(construction, read)| (construction, FrameFormReading::Tail { read, candidates })))
}

/// The construction that every decoded frame gives, with the lengths of
/// those frames; none when no frame decodes or two frames disagree.
fn agreeing_construction(
    decoded: Vec<(DesignComponentInsertConstruction, u64)>,
) -> Option<(DesignComponentInsertConstruction, Vec<u64>)> {
    let mut decoded = decoded.into_iter();
    let (construction, form) = decoded.next()?;
    let mut forms = vec![form];
    for (other, form) in decoded {
        if other != construction {
            return None;
        }
        forms.push(form);
    }
    Some((construction, forms))
}

/// Nine zero bytes and `01 00 00 00 00` before the occurrence identity.
const MARKED_HEAD: [u8; 14] = [0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0];
/// The four zero bytes after `01 00 00 00 00` that move each later field.
const PROLOGUE_SHIFT: usize = 4;

/// The frame length without its scope tail, the prologue and the scope-tail
/// length of an unlabeled `Component Insert` scope whose prologue reads from
/// its bytes and whose tail length the fixed scope tails allow, when the
/// generation map lists no frame of that prologue with that tail.
fn unmapped_component_insert_frame(
    bytes: &[u8],
    scope: &DesignParameterScope,
) -> Option<(u64, InsertPrologue, u64)> {
    if scope.kind() != scope::DesignFeatureKind::ComponentInsert
        || scope.reference_members().len() != 1
        || scope.label.is_some()
    {
        return None;
    }
    let tail = scope
        .paired_byte_offset()
        .checked_sub(scope.feature_ordinal_offset())?;
    let head_length = scope.canonical_name_frame_length()?.checked_sub(tail)?;
    let prologue = InsertPrologue::read(bytes, scope)?;
    let allowed = if prologue.typed {
        tail == assembly_features::TYPED_INSERT_SCOPE_TAIL
    } else {
        assembly_features::INSERT_TAILS_WITH_57_BYTE_RELATION.contains(&tail)
            || assembly_features::INSERT_TAILS_WITH_58_BYTE_RELATION.contains(&tail)
    };
    // The native validator judges a construction by the frames that
    // `component_insert_read_frame_lengths` names, so the scope is read as
    // another frame only where that function names one.
    (allowed
        && !prologue.mapped_tails().contains(&tail)
        && assembly_features::component_insert_read_frame_lengths(scope).len() > 1)
        .then_some((head_length, prologue, tail))
}

/// The fields before the null component GUID that select a `Component
/// Insert` scope form, read from the scope bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct InsertPrologue {
    head: InsertPrologueHead,
    typed: bool,
    matrix: bool,
}

/// The bytes between the primary header and the occurrence identity.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum InsertPrologueHead {
    /// Ten zero bytes; the identity is at offset 21.
    TenZero,
    /// Fourteen zero bytes; the identity is at offset 25.
    FourteenZero,
    /// Nine zero bytes and `01 00 00 00 00`; the identity is at offset 25.
    Marked,
    /// Nine zero bytes, `01 00 00 00 00` and four zero bytes; the identity is
    /// at offset 29.
    MarkedShifted,
}

impl InsertPrologue {
    fn read(bytes: &[u8], scope: &DesignParameterScope) -> Option<Self> {
        let start = usize::try_from(scope.byte_offset()).ok()?;
        let relation_record_index = *scope.reference_members().values().next()?;
        let table_at = usize::try_from(scope.reference_count_offset()).ok()?;
        let head_at = start + identity_insert::ZERO_PREFIX;
        let (head, identity_at, relation_at) = if bytes
            .get(head_at..start + identity_insert::OCCURRENCE_IDENTITY)?
            == [0; 14]
            && bytes.get(start + identity_insert::RELATION_REFERENCE) == Some(&1)
        {
            (
                InsertPrologueHead::FourteenZero,
                identity_insert::OCCURRENCE_IDENTITY,
                identity_insert::RELATION_REFERENCE,
            )
        } else if bytes.get(head_at..start + component_identity_shifted::OCCURRENCE_IDENTITY)?
            == [0; 10]
        {
            (
                InsertPrologueHead::TenZero,
                component_identity_shifted::OCCURRENCE_IDENTITY,
                component_identity_shifted::RELATION_MARKER,
            )
        } else if bytes.get(head_at..start + component_identity_scope::OCCURRENCE_IDENTITY)?
            == MARKED_HEAD
        {
            let shifted_identity = component_identity_scope::OCCURRENCE_IDENTITY + PROLOGUE_SHIFT;
            let shifted_relation = matrix_insert::RELATION_REFERENCE + PROLOGUE_SHIFT;
            if bytes.get(
                start + component_identity_scope::OCCURRENCE_IDENTITY..start + shifted_identity,
            )? == [0; PROLOGUE_SHIFT]
                && bytes.get(start + shifted_relation - 4..start + shifted_relation)? == [0; 4]
                && bytes.get(start + shifted_relation) == Some(&1)
            {
                (
                    InsertPrologueHead::MarkedShifted,
                    shifted_identity,
                    shifted_relation,
                )
            } else {
                (
                    InsertPrologueHead::Marked,
                    component_identity_scope::OCCURRENCE_IDENTITY,
                    matrix_insert::RELATION_REFERENCE,
                )
            }
        } else {
            return None;
        };
        let relation_at = start + relation_at;
        if bytes.get(start + identity_at + 8..relation_at)? != [0; 4] {
            return None;
        }
        let typed = bytes.get(relation_at + 5..relation_at + 11)? != [0; 6];
        let flags_at = if typed {
            let (target, type_guid) = typed_local_reference(bytes, relation_at)?;
            if target != relation_record_index
                || !type_guid
                    .eq_ignore_ascii_case(assembly_features::DERIVED_INSTANCE_RELATION_TYPE_GUID)
            {
                return None;
            }
            relation_at + crate::bytes::TYPED_LOCAL_REFERENCE_LEN
        } else {
            if bytes.get(relation_at) != Some(&1)
                || View::u32_le_at(bytes, relation_at + 1)? != relation_record_index
            {
                return None;
            }
            relation_at + 11
        };
        let (matrix, null_guid_at) = match bytes.get(flags_at..flags_at + 2)? {
            [1, 1] => (false, flags_at + 2),
            [1, 0] => {
                rigid_transform_at(bytes, flags_at + 2)?;
                (true, flags_at + 2 + 128)
            }
            _ => return None,
        };
        let after_null_guid =
            fixed_utf16_ascii_eq(bytes, null_guid_at, NULL_COMPONENT_INSERT_GUID)?;
        (after_null_guid.checked_add(3)? == table_at
            && bytes.get(after_null_guid..table_at)? == [0; 3])
            .then_some(Self {
                head,
                typed,
                matrix,
            })
    }

    /// The scope-tail lengths of the frames that the generation map lists
    /// with this prologue.
    fn mapped_tails(self) -> &'static [u64] {
        use InsertPrologueHead::{FourteenZero, Marked, MarkedShifted, TenZero};
        match (self.typed, self.head, self.matrix) {
            (true, TenZero, true) => &[assembly_features::TYPED_INSERT_SCOPE_TAIL],
            (true, _, _) => &[],
            (false, TenZero, true) => &[77, 87],
            (false, TenZero, false) => &[76, 77, 87],
            (false, Marked, true) => &[77, 87],
            (false, Marked, false) => &[77],
            (false, FourteenZero, true) => &[87, 88],
            (false, FourteenZero, false) => &[77, 87, 88],
            (false, MarkedShifted, true) => &[77, 88],
            (false, MarkedShifted, false) => &[87, 88],
        }
    }
}

/// The construction of `scope` read as the `frame_length`-byte form of the
/// generation map. `typed_prologues` also admits the marked head and the
/// identity placement in the typed form.
fn component_insert_construction_as(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    scope: &DesignParameterScope,
    frame_length: u64,
    typed_prologues: bool,
) -> Option<Result<DesignComponentInsertConstruction, CodecError>> {
    (|| {
        let start = usize::try_from(scope.byte_offset()).ok()?;
        let relation_record_index = *scope.reference_members().values().next()?;
        if scope.kind() != scope::DesignFeatureKind::ComponentInsert
            || scope.reference_members().len() != 1
        {
            return None;
        }
        let mut carrier_form = InsertCarrierForm::Standard;
        let (transform, transform_at, occurrence_identity) =
            match (frame_length, scope.paired_class_tag.as_str()) {
                (399, _)
                    if bytes.get(start + 11..start + 20)? == [0; 9]
                        && bytes.get(start + 20..start + 25)? == [1, 0, 0, 0, 0]
                        && bytes.get(start + 33..start + 37)? == [0; 4]
                        && bytes.get(start + 37) == Some(&1)
                        && View::u32_le_at(bytes, start + 38)? == relation_record_index
                        && bytes.get(start + 42..start + 50)? == [0, 0, 0, 0, 0, 0, 1, 0] =>
                {
                    let transform_at = start + 50;
                    (
                        rigid_transform_at(bytes, transform_at)?,
                        Some(transform_at),
                        View::u64_le_at(bytes, start + 25)?,
                    )
                }
                (frame @ (393 | 399), _) => {
                    carrier_form = InsertCarrierForm::LegacyTypedPlacement;
                    let (transform, transform_at, occurrence_identity) = exact_matrix_insert_scope(
                        bytes,
                        start,
                        relation_record_index,
                        frame == 393,
                    )?;
                    (transform, Some(transform_at), occurrence_identity)
                }
                (381, _)
                    if bytes.get(start + 11..start + 20)? == [0; 9]
                        && bytes.get(start + 20..start + 25)? == [1, 0, 0, 0, 0]
                        && bytes.get(start + 33..start + 37)? == [0; 4]
                        && bytes.get(start + 37) == Some(&1)
                        && View::u32_le_at(bytes, start + 38)? == relation_record_index
                        && bytes.get(start + 42..start + 49)? == [0, 0, 0, 0, 0, 0, 1] =>
                {
                    let transform_at = start + 49;
                    (
                        rigid_transform_at(bytes, transform_at)?,
                        Some(transform_at),
                        View::u64_le_at(bytes, start + 25)?,
                    )
                }
                (395, _)
                    if bytes.get(start + 11..start + 21)? == [0; 10]
                        && bytes.get(start + 29..start + 33)? == [0; 4]
                        && bytes.get(start + 33) == Some(&1)
                        && View::u32_le_at(bytes, start + 34)? == relation_record_index
                        && bytes.get(start + 38..start + 46)? == [0, 0, 0, 0, 0, 0, 1, 0] =>
                {
                    let transform_at = start + 46;
                    (
                        rigid_transform_at(bytes, transform_at)?,
                        Some(transform_at),
                        View::u64_le_at(bytes, start + 21)?,
                    )
                }
                (400, _) => {
                    let (transform, transform_at, occurrence_identity) =
                        exact_matrix_insert_scope(bytes, start, relation_record_index, false)?;
                    (transform, Some(transform_at), occurrence_identity)
                }
                (404, _)
                    if bytes.get(start + 11..start + 20)? == [0; 9]
                        && bytes.get(start + 20..start + 25)? == [1, 0, 0, 0, 0]
                        && bytes.get(start + 25..start + 29)? == [0; 4]
                        && bytes.get(start + 37..start + 41)? == [0; 4]
                        && bytes.get(start + 41) == Some(&1)
                        && View::u32_le_at(bytes, start + 42)? == relation_record_index
                        && bytes.get(start + 46..start + 52)? == [0; 6]
                        && bytes.get(start + 52..start + 54)? == [1, 0] =>
                {
                    let transform_at = start + 54;
                    (
                        rigid_transform_at(bytes, transform_at)?,
                        Some(transform_at),
                        View::u64_le_at(bytes, start + 29)?,
                    )
                }
                (271 | 272 | 275 | 276, _) => {
                    if matches!(frame_length, 271 | 275) {
                        carrier_form = InsertCarrierForm::LegacyTypedPlacement;
                    }
                    (
                        crate::records::sketch_placement::SketchPlacementMatrix::IDENTITY,
                        None,
                        exact_identity_insert_scope(
                            bytes,
                            start,
                            relation_record_index,
                            matches!(frame_length, 275 | 276),
                        )?,
                    )
                }
                (261, "263") if scope.class_tag.as_str() == "296" => (
                    crate::records::sketch_placement::SketchPlacementMatrix::IDENTITY,
                    None,
                    exact_component_insert_identity_scope(bytes, start, relation_record_index)?,
                ),
                (261, "261") if scope.class_tag.as_str() == "410" => (
                    crate::records::sketch_placement::SketchPlacementMatrix::IDENTITY,
                    None,
                    exact_component_insert_identity_scope(bytes, start, relation_record_index)?,
                ),
                (261, "258") if scope.class_tag.as_str() == "426" => (
                    crate::records::sketch_placement::SketchPlacementMatrix::IDENTITY,
                    None,
                    exact_component_insert_identity_scope(bytes, start, relation_record_index)?,
                ),
                (261, "266") if scope.class_tag.as_str() == "434" => (
                    crate::records::sketch_placement::SketchPlacementMatrix::IDENTITY,
                    None,
                    exact_component_insert_identity_scope(bytes, start, relation_record_index)?,
                ),
                (261, "264") if scope.class_tag.as_str() == "414" => (
                    crate::records::sketch_placement::SketchPlacementMatrix::IDENTITY,
                    None,
                    exact_component_insert_identity_scope(bytes, start, relation_record_index)?,
                ),
                (257 | 267, "264") if scope.class_tag.as_str() == "414" => (
                    crate::records::sketch_placement::SketchPlacementMatrix::IDENTITY,
                    None,
                    exact_component_insert_identity_scope_shifted(
                        bytes,
                        start,
                        relation_record_index,
                    )?,
                ),
                (389, "264") if scope.class_tag.as_str() == "414" => {
                    exact_component_insert_scope_414_264_389(bytes, start, relation_record_index)?
                }
                (257, "262") if scope.class_tag.as_str() == "283" => {
                    exact_component_insert_scope_283_262_257(bytes, scope, relation_record_index)?
                }
                (385, "262") if scope.class_tag.as_str() == "283" => {
                    exact_component_insert_scope_283_262_385(bytes, scope, relation_record_index)?
                }
                (261, _)
                    if assembly_features::legacy_identity_insert_class(
                        scope.class_tag.as_str(),
                    ) =>
                {
                    carrier_form = InsertCarrierForm::LegacyTypedPlacement;
                    (
                        crate::records::sketch_placement::SketchPlacementMatrix::IDENTITY,
                        None,
                        exact_identity_insert_scope(bytes, start, relation_record_index, false)?,
                    )
                }
                (assembly_features::TYPED_COMPONENT_INSERT_FRAME_LENGTH, _) => {
                    carrier_form = InsertCarrierForm::TypedRepeatedTarget;
                    exact_typed_insert_scope(bytes, start, relation_record_index, typed_prologues)?
                }
                _ => return None,
            };
        let relation_at = records.first_at_or_after(0, relation_record_index)?;
        let mut occurrence_key = None;
        let (carrier_record_index, placements) = if carrier_form
            == InsertCarrierForm::TypedRepeatedTarget
        {
            let carrier_record_index =
                typed_component_insert_relation(bytes, relation_at, start, scope.record_index)?;
            let carrier_at =
                unique_indexed_record_before(records, carrier_record_index, relation_at)?;
            let (role, role_offset, carrier_placement) =
                match crate::xref::repeated_target_component_insert_carrier(
                    bytes,
                    carrier_at,
                    relation_at,
                    carrier_record_index,
                ) {
                    Ok(Some(value)) => value,
                    Ok(None) => return None,
                    Err(error) => return Some(Err(error)),
                };
            if transform_at.is_none() && carrier_placement.is_some() {
                return None;
            }
            // The carrier states the current placement of the occurrence and
            // the scope its insertion frame. A carrier that stores another
            // matrix keeps it; only an equal matrix is the repeated location.
            let carrier_transform_offset = carrier_placement
                .filter(|(_, matrix)| *matrix == <[[f64; 4]; 4]>::from(transform))
                .map(|(offset, _)| offset);
            (
                carrier_record_index,
                vec![(role, role_offset, carrier_transform_offset)],
            )
        } else if matches!(frame_length, 272 | 276 | 400 | 404) {
            let carrier_record_index =
                standard_relation_carrier(bytes, relation_at, scope, frame_length)?;
            let mut placements = Vec::new();
            if frame_length != 404 {
                let carrier_at =
                    unique_indexed_record_before(records, carrier_record_index, relation_at)?;
                let identity = (frame_length != 400)
                    .then(|| {
                        crate::xref::identity_component_insert_carrier(
                            bytes,
                            carrier_at,
                            relation_at,
                            carrier_record_index,
                        )
                    })
                    .flatten();
                if let Some((role, offset)) = identity {
                    placements.push((role, offset, None));
                } else {
                    let carrier = crate::xref::attributed_component_insert_carrier(
                        bytes,
                        carrier_at,
                        relation_at,
                        carrier_record_index,
                    )?;
                    let carrier_transform = match carrier.transform_offset {
                        Some(at) => Some(rigid_transform_at(bytes, at)?),
                        None => None,
                    };
                    if carrier_transform == transform_at.map(|_| transform) {
                        placements.push((
                            carrier.role,
                            carrier.role_offset,
                            carrier.transform_offset,
                        ));
                    } else if frame_length == 400
                        && carrier_transform.is_some()
                        && transform_at.is_some_and(|at| {
                            // The carrier also stores the insertion matrix ahead of
                            // its own: the scope's matrix is where the occurrence was
                            // inserted, the carrier's is where it stands now.
                            bytes.get(at..at + 128).is_some_and(|insertion| {
                                carrier.transform_offset.is_some_and(|tail| {
                                    bytes.get(carrier_at..tail).is_some_and(|leading| {
                                        leading.windows(128).any(|window| window == insertion)
                                    })
                                })
                            })
                        })
                    {
                        // The relation names this carrier and the scope both ways; the
                        // carrier keeps a different matrix: the occurrence moved after
                        // its insertion, and the carrier's matrix is the current one.
                        placements.push((carrier.role, carrier.role_offset, None));
                    } else {
                        return None;
                    }
                    occurrence_key = Some(carrier.occurrence_key);
                }
            }
            if frame_length == 404 {
                let carrier =
                    unique_indexed_record_before(records, carrier_record_index, relation_at)
                        .and_then(|carrier_at| {
                            crate::xref::attributed_component_insert_carrier(
                                bytes,
                                carrier_at,
                                relation_at,
                                carrier_record_index,
                            )
                        })
                        .filter(|carrier| {
                            carrier
                                .transform_offset
                                .and_then(|at| rigid_transform_at(bytes, at))
                                == Some(transform)
                        });
                if let Some(carrier) = carrier {
                    placements.push((carrier.role, carrier.role_offset, carrier.transform_offset));
                    occurrence_key = Some(carrier.occurrence_key);
                }
            }
            if placements.is_empty() {
                for &carrier_at in records
                    .offsets(carrier_record_index)
                    .iter()
                    .filter(|at| frame_length == 404 && **at < relation_at)
                {
                    let mut transforms = None;
                    for at in carrier_at + 11..relation_at {
                        let Some(after_role) = fixed_guid_end(bytes, at) else {
                            continue;
                        };
                        if bytes.get(after_role..after_role + 12)
                            != Some(&[0, 1, 6, 0, 0, 0, 0, 0, 0, 0, 0, 0])
                        {
                            continue;
                        }
                        let transforms = transforms.get_or_insert_with(|| {
                            (carrier_at + 11..relation_at)
                                .filter(|&found| {
                                    rigid_transform_at(bytes, found) == Some(transform)
                                })
                                .collect::<Vec<_>>()
                        });
                        for &transform_at in transforms.iter().take_while(|&&found| found < at) {
                            let role = lp_utf16_bounded(bytes, at, 36..=36)?.0;
                            placements.push((role, at + 4, Some(transform_at)));
                        }
                    }
                }
            }
            (carrier_record_index, placements)
        } else if carrier_form == InsertCarrierForm::Standard
            && scope.class_tag.as_str() == "426"
            && scope.paired_class_tag.as_str() == "258"
        {
            let (carrier_record_index, role, role_offset) =
                exact_component_insert_class_426_relation(
                    bytes,
                    records,
                    relation_at,
                    start,
                    relation_record_index,
                    scope.record_index,
                )?;
            let role = role.to_string();
            (
                carrier_record_index,
                [(role, role_offset, None)].into_iter().collect::<Vec<_>>(),
            )
        } else {
            let carrier_record_index =
                standard_relation_carrier(bytes, relation_at, scope, frame_length)?;
            let carrier_at =
                unique_indexed_record_before(records, carrier_record_index, relation_at)?;
            if !matches!(frame_length, 271 | 275)
                && scope.class_tag.as_str() == "283"
                && scope.paired_class_tag.as_str() == "262"
            {
                let (role, role_offset) = exact_component_insert_carrier_334(
                    bytes,
                    carrier_at,
                    relation_at,
                    carrier_record_index,
                )?;
                (
                    carrier_record_index,
                    [(role, role_offset, None)].into_iter().collect::<Vec<_>>(),
                )
            } else if carrier_form == InsertCarrierForm::LegacyTypedPlacement {
                let (role, role_offset, carrier_transform_offset) =
                    crate::xref::legacy_typed_component_insert_carrier(
                        bytes,
                        carrier_at,
                        relation_at,
                        carrier_record_index,
                        transform.into(),
                    )?;
                (
                    carrier_record_index,
                    vec![(role, role_offset, carrier_transform_offset)],
                )
            } else if scope.class_tag.as_str() == "296" && scope.paired_class_tag.as_str() == "263"
            {
                let (role, role_offset) = crate::xref::grouped_component_insert_identity(
                    bytes,
                    carrier_at,
                    relation_at,
                    carrier_record_index,
                )?;
                let role = role.to_string();
                (
                    carrier_record_index,
                    [(role, role_offset, None)].into_iter().collect::<Vec<_>>(),
                )
            } else if scope.class_tag.as_str() == "410" && scope.paired_class_tag.as_str() == "261"
            {
                let (role, role_offset) = crate::xref::grouped_component_insert_identity_class380(
                    bytes,
                    carrier_at,
                    relation_at,
                    carrier_record_index,
                )?;
                let role = role.to_string();
                (
                    carrier_record_index,
                    [(role, role_offset, None)].into_iter().collect::<Vec<_>>(),
                )
            } else if scope.class_tag.as_str() == "434" && scope.paired_class_tag.as_str() == "266"
            {
                let (role, role_offset) = crate::xref::grouped_component_insert_identity_class341(
                    bytes,
                    carrier_at,
                    relation_at,
                    carrier_record_index,
                )?;
                let role = role.to_string();
                (
                    carrier_record_index,
                    [(role, role_offset, None)].into_iter().collect::<Vec<_>>(),
                )
            } else if scope.class_tag.as_str() == "414" && scope.paired_class_tag.as_str() == "264"
            {
                let (role, role_offset, carrier_transform_offset) =
                    match crate::xref::repeated_target_component_insert(
                        bytes,
                        carrier_at,
                        relation_at,
                        carrier_record_index,
                        transform.into(),
                    ) {
                        Ok(Some(value)) => value,
                        Ok(None) => return None,
                        Err(error) => return Some(Err(error)),
                    };
                (
                    carrier_record_index,
                    [(role, role_offset, carrier_transform_offset)]
                        .into_iter()
                        .collect::<Vec<_>>(),
                )
            } else {
                let mut placements = Vec::new();
                for at in carrier_at + 11..relation_at {
                    let Some(after_role) = relaxed_guid_end(bytes, at) else {
                        continue;
                    };
                    if bytes.get(after_role..after_role + 2) != Some(&[0, 0]) {
                        continue;
                    }
                    let transform_at = after_role.checked_add(2)?;
                    if rigid_transform_at(bytes, transform_at) == Some(transform) {
                        let role = lp_utf16_bounded(bytes, at, 36..=38)?.0;

                        placements.push((role, at + 4, Some(transform_at)));
                    }
                }
                if frame_length == 381 {
                    let legacy = legacy_component_insert_placements(
                        bytes,
                        carrier_at,
                        relation_at,
                        carrier_record_index,
                        transform,
                    );

                    placements.extend(legacy);
                }
                (carrier_record_index, placements)
            }
        };
        if placements.len() != 1 {
            return None;
        }
        let (neutron_role, neutron_role_offset, carrier_transform_offset) =
            placements.into_iter().next()?;
        Some(Ok(DesignComponentInsertConstruction {
            relation_record_index,
            carrier_record_index,
            occurrence_identity: Some(occurrence_identity),
            neutron_role,
            neutron_role_offset: u64::try_from(neutron_role_offset).ok()?,
            occurrence_key,
            placement: match (transform_at, carrier_transform_offset) {
                (Some(offset), carrier_offset) => {
                    Some(assembly_features::DesignComponentInsertMatrix {
                        scope: crate::records::identity::Located {
                            value: transform,
                            offset: u64::try_from(offset).ok()?,
                        },
                        carrier_offset: carrier_offset.map(u64::try_from).transpose().ok()?,
                    })
                }
                (None, None) => None,
                (None, Some(_)) => return None,
            },
        }))
    })()
}

/// The carrier grammar that a Component Insert scope form names through its
/// relation record.
#[derive(Clone, Copy, PartialEq, Eq)]
enum InsertCarrierForm {
    /// The carrier is selected by the scope form and class pair.
    Standard,
    /// A 57-byte relation names a legacy typed occurrence placement.
    LegacyTypedPlacement,
    /// A typed 177-byte relation names a repeated-target occurrence placement.
    TypedRepeatedTarget,
}

/// The typed-reference Component Insert scope: the occurrence identity, the
/// typed relation reference, and the row-major scope transform.
///
/// With `prologue_variants`, the prologue can also store nine zero bytes and
/// `01 00 00 00 00` before the identity, which moves every later field four
/// bytes later, and identity bytes `01 01` instead of the matrix, which moves
/// the null GUID to the transform offset.
fn exact_typed_insert_scope(
    bytes: &[u8],
    start: usize,
    relation_record_index: u32,
    prologue_variants: bool,
) -> Option<(
    crate::records::sketch_placement::SketchPlacementMatrix,
    Option<usize>,
    u64,
)> {
    let head = bytes
        .get(start + typed_insert::ZERO_PREFIX..start + typed_insert::OCCURRENCE_IDENTITY + 4)?;
    let delta = if head[..10] == [0; 10] {
        0
    } else if prologue_variants && head[..9] == [0; 9] && head[9..] == [1, 0, 0, 0, 0] {
        4
    } else {
        return None;
    };
    let at = start + delta;
    let markers = bytes.get(at + typed_insert::MATRIX_MARKERS..at + typed_insert::TRANSFORM)?;
    let (transform_at, null_guid_at, end) = match markers {
        [1, 0] => (
            Some(at + typed_insert::TRANSFORM),
            at + typed_insert::NULL_GUID,
            at + typed_insert::LEN,
        ),
        [1, 1] if prologue_variants => (
            None,
            at + typed_insert::TRANSFORM,
            at + typed_insert::LEN - 128,
        ),
        _ => return None,
    };
    if bytes.get(at + typed_insert::ZERO_AFTER_IDENTITY..at + typed_insert::RELATION_REFERENCE)?
        != [0; 4]
        || typed_local_reference(bytes, at + typed_insert::RELATION_REFERENCE).is_none_or(
            |(target, type_guid)| {
                target != relation_record_index
                    || !type_guid.eq_ignore_ascii_case(
                        assembly_features::DERIVED_INSTANCE_RELATION_TYPE_GUID,
                    )
            },
        )
        || fixed_utf16_ascii_eq(bytes, null_guid_at, NULL_COMPONENT_INSERT_GUID)? != end
    {
        return None;
    }
    let transform = match transform_at {
        Some(transform_at) => rigid_transform_at(bytes, transform_at)?,
        None => crate::records::sketch_placement::SketchPlacementMatrix::IDENTITY,
    };
    Some((
        transform,
        transform_at,
        View::u64_le_at(bytes, at + typed_insert::OCCURRENCE_IDENTITY)?,
    ))
}

/// The carrier record index of the typed 177-byte Component Insert relation
/// whose third reference names `scope_record_index` with the Component Insert
/// family type.
fn typed_component_insert_relation(
    bytes: &[u8],
    relation_at: usize,
    scope_at: usize,
    scope_record_index: u32,
) -> Option<u32> {
    if relation_at >= scope_at
        || next_indexed_record_offset(bytes, relation_at + 1)? != relation_at + typed_relation::LEN
        || bytes.get(
            relation_at + typed_relation::ZERO_PREFIX
                ..relation_at + typed_relation::CARRIER_REFERENCE,
        )? != [0; 10]
        || bytes.get(
            relation_at + typed_relation::ZERO_AFTER_CARRIER
                ..relation_at + typed_relation::COMPANION_REFERENCE,
        )? != [0; 2]
        || bytes.get(relation_at + typed_relation::ZERO_AFTER_COMPANION)
            != Some(&typed_relation::ZERO_AFTER_COMPANION_VALUE)
    {
        return None;
    }
    typed_local_reference(bytes, relation_at + typed_relation::COMPANION_REFERENCE)?;
    let (scope_target, scope_type) =
        typed_local_reference(bytes, relation_at + typed_relation::SCOPE_REFERENCE)?;
    if scope_target != scope_record_index
        || super::parameter_scope::family::from_type_guid(scope_type)
            != Some(scope::DesignFeatureKind::ComponentInsert)
    {
        return None;
    }
    let (carrier, carrier_type) =
        typed_local_reference(bytes, relation_at + typed_relation::CARRIER_REFERENCE)?;
    carrier_type
        .eq_ignore_ascii_case(assembly_features::OCCURRENCE_PLACEMENT_TYPE_GUID)
        .then_some(carrier)
}

fn exact_component_insert_class_426_relation<'a>(
    bytes: &'a [u8],
    records: &IndexedRecordOffsets,
    relation_at: usize,
    scope_at: usize,
    relation_record_index: u32,
    scope_record_index: u32,
) -> Option<(u32, crate::bytes::utf16::Utf16View<'a>, usize)> {
    let relation_end = relation_at + component_insert_relation_345::LEN;
    let (relation_class, relation_after_tag) =
        lp_ascii_filtered_view(bytes, relation_at, 3..=3, u8::is_ascii_digit)?;
    if relation_class != "345"
        || relation_after_tag != relation_at + 7
        || View::u32_le_at(bytes, relation_after_tag)? != relation_record_index
        || relation_at >= scope_at
        || next_indexed_record_offset(bytes, relation_at + 1)? != relation_end
        || bytes.get(
            relation_at + component_insert_relation_345::INDEXED_HEADER + 11
                ..relation_at + component_insert_relation_345::FIRST_MARKER,
        )? != [0; 10]
        || bytes.get(relation_at + component_insert_relation_345::FIRST_MARKER)
            != Some(&component_insert_relation_345::FIRST_MARKER_VALUE)
        || bytes.get(
            relation_at + component_insert_relation_345::FIRST_CARRIER_RECORD_INDEX + 4
                ..relation_at + component_insert_relation_345::SECOND_MARKER,
        )? != [0; 8]
        || bytes.get(relation_at + component_insert_relation_345::SECOND_MARKER)
            != Some(&component_insert_relation_345::SECOND_MARKER_VALUE)
        || bytes.get(
            relation_at + component_insert_relation_345::SECOND_CHILD_RECORD_INDEX + 4
                ..relation_at + component_insert_relation_345::SCOPE_MARKER,
        )? != [0; 7]
        || bytes.get(relation_at + component_insert_relation_345::SCOPE_MARKER)
            != Some(&component_insert_relation_345::SCOPE_MARKER_VALUE)
        || View::u32_le_at(
            bytes,
            relation_at + component_insert_relation_345::SCOPE_RECORD_INDEX,
        )? != scope_record_index
        || bytes.get(
            relation_at + component_insert_relation_345::SCOPE_RECORD_INDEX + 4..relation_end,
        )? != [0; 6]
    {
        return None;
    }

    let paired_at = relation_end;
    let (paired_class, paired_after_tag) =
        lp_ascii_filtered_view(bytes, paired_at, 3..=3, u8::is_ascii_digit)?;
    if paired_class != "258"
        || paired_after_tag != paired_at + 7
        || View::u32_le_at(bytes, paired_after_tag)? != relation_record_index
    {
        return None;
    }

    let carrier_record_index = View::u32_le_at(
        bytes,
        relation_at + component_insert_relation_345::FIRST_CARRIER_RECORD_INDEX,
    )?;
    let child_record_index = View::u32_le_at(
        bytes,
        relation_at + component_insert_relation_345::SECOND_CHILD_RECORD_INDEX,
    )?;
    let child_at = records.first_at_or_after(paired_at + 11, child_record_index)?;
    let child_end = child_at + component_insert_relation_child_393::LEN;
    let (child_class, child_after_tag) =
        lp_ascii_filtered_view(bytes, child_at, 3..=3, u8::is_ascii_digit)?;
    if child_class != "393"
        || child_after_tag != child_at + 7
        || View::u32_le_at(bytes, child_after_tag)? != child_record_index
        || next_indexed_record_offset(bytes, paired_at + 1)? != child_at
        || next_indexed_record_offset(bytes, child_at + 1)? != child_end
        || child_end != scope_at
        || bytes
            .get(child_at + 11..child_at + component_insert_relation_child_393::RELATION_MARKER)?
            != [0; 20]
        || bytes.get(child_at + component_insert_relation_child_393::RELATION_MARKER)
            != Some(&component_insert_relation_child_393::RELATION_MARKER_VALUE)
        || View::u32_le_at(
            bytes,
            child_at + component_insert_relation_child_393::RELATION_RECORD_INDEX,
        )? != relation_record_index
        || bytes.get(
            child_at + component_insert_relation_child_393::RELATION_RECORD_INDEX + 4
                ..child_at + component_insert_relation_child_393::OPAQUE_TOKEN,
        )? != [0; 6]
        || View::u64_le_at(
            bytes,
            child_at + component_insert_relation_child_393::OPAQUE_TOKEN,
        )
        .is_none()
        || bytes.get(child_at + component_insert_relation_child_393::OPAQUE_TOKEN + 8..child_end)?
            != [0; 8]
    {
        return None;
    }

    let carrier_at = unique_indexed_record_before(records, carrier_record_index, relation_at)?;
    let (role, role_offset) = crate::xref::grouped_component_insert_identity_class369(
        bytes,
        carrier_at,
        relation_at,
        carrier_record_index,
    )?;
    Some((carrier_record_index, role, role_offset))
}

fn exact_component_insert_carrier_334(
    bytes: &[u8],
    carrier_at: usize,
    relation_at: usize,
    carrier_record_index: u32,
) -> Option<(String, usize)> {
    let parsed = (|| {
        let (class_tag, after_tag) =
            lp_ascii_filtered_view(bytes, carrier_at, 3..=3, u8::is_ascii_digit)?;
        if class_tag != "334"
            || after_tag != carrier_at + 7
            || View::u32_le_at(bytes, after_tag)? != carrier_record_index
        {
            return None;
        }
        fixed_guid_end(
            bytes,
            carrier_at + component_carrier_334::COMPONENT_IDENTITY,
        )?;

        let role_start = carrier_at + component_carrier_334::NEUTRON_ROLE;
        Some(role_start)
    })();
    let role_start = parsed?;
    let (role, role_end) = direct_utf16_role_until_tail(bytes, role_start, relation_at)?;
    (|| {
        if !crate::bytes::is_guid_prefix(&role)
            || role.as_bytes().get(36) != Some(&b'_')
            || !role.get(37..)?.starts_with("urn:")
            || bytes.get(role_end)? != &0
            || bytes.get(role_end + 1)? == &0
            || bytes.get(role_end + 2..role_end + 6)? != [0; 4]
            || View::u32_le_at(bytes, role_end + 6)? == 0
        {
            return None;
        }
        fixed_guid_end(bytes, role_end + COMPONENT_CARRIER_ROLE_TAIL_BYTES)?;
        Some((role, role_start))
    })()
}

const COMPONENT_CARRIER_ROLE_TAIL_BYTES: usize = 10;

fn direct_utf16_role_until_tail(
    bytes: &[u8],
    start: usize,
    limit: usize,
) -> Option<(String, usize)> {
    let end = (|| {
        let mut at = start;
        while at.checked_add(COMPONENT_CARRIER_ROLE_TAIL_BYTES)? <= limit {
            if bytes.get(at)? == &0
                && bytes.get(at + 2..at + 6)? == [0; 4]
                && View::u32_le_at(bytes, at + 6).is_some_and(|value| value != 0)
            {
                return Some(at);
            }
            let code_unit = View::u16_le_at(bytes, at)?;
            let byte = u8::try_from(code_unit).ok()?;
            if !byte.is_ascii_graphic() {
                return None;
            }
            at = at.checked_add(2)?;
        }
        None
    })();
    let end = end?;

    let mut role = String::new();
    for at in (start..end).step_by(2) {
        let unit = View::u16_le_at(bytes, at)?;
        let byte = u8::try_from(unit).ok()?;
        role.push(char::from(byte));
    }
    Some((role, end))
}

fn exact_component_insert_scope_283_262_257(
    bytes: &[u8],
    scope: &DesignParameterScope,
    relation_record_index: u32,
) -> Option<(
    crate::records::sketch_placement::SketchPlacementMatrix,
    Option<usize>,
    u64,
)> {
    let start = usize::try_from(scope.byte_offset()).ok()?;
    let previous_history_at =
        usize::try_from(scope.feature_ordinal_offset().checked_add(u64_from_index(
            component_scope_283_257::PREVIOUS_HISTORY_STATE_ID
                - component_scope_283_257::FEATURE_ORDINAL,
        ))?)
        .ok()?;
    let identity =
        exact_component_insert_identity_scope_shifted(bytes, start, relation_record_index)?;
    if View::u32_le_at(bytes, start + component_scope_283_257::REFERENCE_COUNT)? != 1
        || bytes.get(start + component_scope_283_257::REFERENCE_MARKER) != Some(&1)
        || View::u32_le_at(
            bytes,
            start + component_scope_283_257::REFERENCE_RECORD_INDEX,
        )? != relation_record_index
        || bytes.get(start + 134..start + 140)? != [0; 6]
        || View::u32_le_at(bytes, previous_history_at)? != u32::MAX
    {
        return None;
    }
    Some((
        crate::records::sketch_placement::SketchPlacementMatrix::IDENTITY,
        None,
        identity,
    ))
}

fn exact_component_insert_scope_283_262_385(
    bytes: &[u8],
    scope: &DesignParameterScope,
    relation_record_index: u32,
) -> Option<(
    crate::records::sketch_placement::SketchPlacementMatrix,
    Option<usize>,
    u64,
)> {
    let start = usize::try_from(scope.byte_offset()).ok()?;
    let previous_history_at =
        usize::try_from(scope.feature_ordinal_offset().checked_add(u64_from_index(
            component_scope_283_385::PREVIOUS_HISTORY_STATE_ID
                - component_scope_283_385::FEATURE_ORDINAL,
        ))?)
        .ok()?;
    let placement = exact_legacy_matrix_insert_prefix(bytes, start, relation_record_index)?;
    if View::u32_le_at(bytes, start + component_scope_283_385::REFERENCE_COUNT)? != 1
        || bytes.get(start + component_scope_283_385::REFERENCE_MARKER) != Some(&1)
        || View::u32_le_at(
            bytes,
            start + component_scope_283_385::REFERENCE_RECORD_INDEX,
        )? != relation_record_index
        || bytes.get(start + 262..start + 268)? != [0; 6]
        || View::u32_le_at(bytes, previous_history_at)? != u32::MAX
    {
        return None;
    }
    Some(placement)
}

fn exact_legacy_matrix_insert_prefix(
    bytes: &[u8],
    start: usize,
    relation_record_index: u32,
) -> Option<(
    crate::records::sketch_placement::SketchPlacementMatrix,
    Option<usize>,
    u64,
)> {
    if bytes.get(start + 11..start + 21)? != [0; 10]
        || bytes.get(start + 29..start + 33)? != [0; 4]
        || bytes.get(
            start + component_scope_283_385::TRANSFORM_MARKERS
                ..start + component_scope_283_385::TRANSFORM,
        )? != [1, 0]
        || bytes.get(start + 38..start + 44)? != [0; 6]
        || bytes.get(
            start + component_scope_283_385::RELATION_MARKER
                ..start + component_scope_283_385::RELATION_MARKER + 1,
        )? != [1]
        || View::u32_le_at(
            bytes,
            start + component_scope_283_385::RELATION_RECORD_INDEX,
        )? != relation_record_index
    {
        return None;
    }
    let transform_at = start + component_scope_283_385::TRANSFORM;
    let transform = rigid_transform_at(bytes, transform_at)?;
    let after_null_guid = fixed_utf16_ascii_eq(
        bytes,
        start + component_scope_283_385::NULL_GUID_CODE_UNIT_COUNT,
        NULL_COMPONENT_INSERT_GUID,
    )?;
    if after_null_guid != start + component_scope_283_385::REFERENCE_COUNT - 3 {
        return None;
    }
    Some((
        transform,
        Some(transform_at),
        View::u64_le_at(bytes, start + component_scope_283_385::OCCURRENCE_IDENTITY)?,
    ))
}

const NULL_COMPONENT_INSERT_GUID: &str = "00000000-0000-0000-0000-000000000000";

pub(super) fn unresolved_component_insert_placement(
    bytes: &[u8],
    scope: &DesignParameterScope,
) -> Option<assembly_features::DesignComponentInsertPlacement> {
    if scope.kind() != scope::DesignFeatureKind::ComponentInsert
        || scope.reference_members().len() != 1
    {
        return None;
    }
    let start = usize::try_from(scope.byte_offset()).ok()?;
    let end = usize::try_from(scope.paired_byte_offset()).ok()?;
    let bytes = bytes.get(..end)?;
    let relation = *scope.reference_members().values().next()?;
    let (occurrence_identity, matrix) = match scope.canonical_name_frame_length()? {
        256 | 257 | 267 => (
            exact_component_insert_identity_scope_shifted(bytes, start, relation)?,
            None,
        ),
        261 => (
            exact_component_insert_identity_scope(bytes, start, relation)
                .or_else(|| exact_identity_insert_scope(bytes, start, relation, false))?,
            None,
        ),
        frame @ (385 | 389 | 399) => {
            let (value, offset, identity) = if frame == 385 {
                exact_legacy_matrix_insert_prefix(bytes, start, relation)?
            } else {
                exact_component_insert_scope_414_264_389(bytes, start, relation)?
            };
            (
                identity,
                Some(crate::records::identity::Located {
                    value,
                    offset: u64::try_from(offset?).ok()?,
                }),
            )
        }
        271 | 272 => (
            exact_identity_insert_scope(bytes, start, relation, false)?,
            None,
        ),
        275 | 276 => (
            exact_identity_insert_scope(bytes, start, relation, true)?,
            None,
        ),
        400 | 404 => {
            let shifted = scope.canonical_name_frame_length()? == 404;
            let (value, offset, identity) =
                exact_matrix_insert_scope(bytes, start, relation, shifted)?;
            (
                identity,
                Some(crate::records::identity::Located {
                    value,
                    offset: u64::try_from(offset).ok()?,
                }),
            )
        }
        _ => return None,
    };
    Some(assembly_features::DesignComponentInsertPlacement {
        occurrence_identity,
        matrix,
        carrier_record_index: None,
    })
}

/// The carrier record that the relation of an unbound `Component Insert`
/// scope names, when that relation is the exact standard relation of the
/// scope's frame.
pub(super) fn unresolved_component_insert_carrier(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    scope: &DesignParameterScope,
) -> Option<u32> {
    let relation_record_index = *scope.reference_members().values().next()?;
    let relation_at = records.first_at_or_after(0, relation_record_index)?;
    standard_relation_carrier(
        bytes,
        relation_at,
        scope,
        scope.canonical_name_frame_length()?,
    )
}

/// The carrier that a standard `Component Insert` relation names by its first
/// marked reference. The relation precedes the scope and names it by its last
/// marked reference. The 272-, 276-, 400- and 404-byte frames have the 58-byte
/// relation; every other frame has the 57-byte relation.
fn standard_relation_carrier(
    bytes: &[u8],
    relation_at: usize,
    scope: &DesignParameterScope,
    frame_length: u64,
) -> Option<u32> {
    let start = usize::try_from(scope.byte_offset()).ok()?;
    let wide = matches!(frame_length, 272 | 276 | 400 | 404);
    let (length, middle, scope_marker) = if wide { (58, 35, 47) } else { (57, 34, 46) };
    let middle_prefix: &[u8] = if wide {
        &[0, 0, 0, 0, 0, 0, 1, 0, 0]
    } else {
        &[0; 8]
    };
    if relation_at >= start
        || next_indexed_record_offset(bytes, relation_at + 1)? != relation_at + length
        || bytes.get(relation_at + 11..relation_at + 21)? != [0; 10]
        || bytes.get(relation_at + 21) != Some(&1)
        || bytes.get(relation_at + 26..relation_at + middle)? != middle_prefix
        || bytes.get(relation_at + middle) != Some(&1)
        || bytes.get(relation_at + middle + 5..relation_at + scope_marker)? != [0; 7]
        || bytes.get(relation_at + scope_marker) != Some(&1)
        || View::u32_le_at(bytes, relation_at + scope_marker + 1)? != scope.record_index
        || bytes.get(relation_at + scope_marker + 5..relation_at + length)? != [0; 6]
    {
        return None;
    }
    View::u32_le_at(bytes, relation_at + 22)
}

fn exact_matrix_insert_scope(
    bytes: &[u8],
    start: usize,
    relation_record_index: u32,
    shifted: bool,
) -> Option<(
    crate::records::sketch_placement::SketchPlacementMatrix,
    usize,
    u64,
)> {
    let delta = if shifted { 4 } else { 0 };
    let prefix: &[u8] = if shifted {
        &[0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0]
    } else {
        &[0; 14]
    };
    if bytes.get(
        start + matrix_insert::ZERO_PREFIX..start + matrix_insert::OCCURRENCE_IDENTITY + delta,
    )? != prefix
    {
        return None;
    }
    let start = start + delta;
    let transform_at = start + matrix_insert::TRANSFORM;
    if bytes.get(
        start + matrix_insert::ZERO_AFTER_IDENTITY..start + matrix_insert::RELATION_REFERENCE,
    )? != [0; 4]
        || bytes.get(start + matrix_insert::RELATION_REFERENCE) != Some(&1)
        || View::u32_le_at(bytes, start + matrix_insert::RELATION_REFERENCE + 1)?
            != relation_record_index
        || bytes.get(
            start + matrix_insert::ZERO_AFTER_RELATION..start + matrix_insert::MATRIX_MARKERS,
        )? != [0; 6]
        || bytes.get(start + matrix_insert::MATRIX_MARKERS..start + matrix_insert::TRANSFORM)?
            != [1, 0]
        || fixed_utf16_ascii_eq(
            bytes,
            start + matrix_insert::NULL_GUID,
            "00000000-0000-0000-0000-000000000000",
        )? != start + matrix_insert::LEN
    {
        return None;
    }
    Some((
        rigid_transform_at(bytes, transform_at)?,
        transform_at,
        View::u64_le_at(bytes, start + matrix_insert::OCCURRENCE_IDENTITY)?,
    ))
}

fn exact_identity_insert_scope(
    bytes: &[u8],
    start: usize,
    relation_record_index: u32,
    shifted: bool,
) -> Option<u64> {
    let delta = if shifted { 4 } else { 0 };
    let prefix = if shifted {
        &[0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0][..]
    } else {
        &[0; 14][..]
    };
    if bytes.get(
        start + identity_insert::ZERO_PREFIX..start + identity_insert::OCCURRENCE_IDENTITY + delta,
    )? != prefix
    {
        return None;
    }
    let at = start + delta;
    if bytes
        .get(at + identity_insert::ZERO_AFTER_IDENTITY..at + identity_insert::RELATION_REFERENCE)?
        != [0; 4]
        || bytes.get(at + identity_insert::RELATION_REFERENCE) != Some(&1)
        || View::u32_le_at(bytes, at + identity_insert::RELATION_REFERENCE + 1)?
            != relation_record_index
        || bytes.get(
            at + identity_insert::ZERO_AFTER_RELATION..at + identity_insert::IDENTITY_MARKERS,
        )? != [0; 6]
        || bytes.get(at + identity_insert::IDENTITY_MARKERS..at + identity_insert::NULL_GUID)?
            != [1, 1]
        || fixed_utf16_ascii_eq(
            bytes,
            at + identity_insert::NULL_GUID,
            "00000000-0000-0000-0000-000000000000",
        )? != at + identity_insert::LEN
    {
        return None;
    }
    View::u64_le_at(bytes, at + identity_insert::OCCURRENCE_IDENTITY)
}

fn exact_component_insert_identity_scope(
    bytes: &[u8],
    start: usize,
    relation_record_index: u32,
) -> Option<u64> {
    const NULL_GUID: &str = "00000000-0000-0000-0000-000000000000";
    if bytes.get(start + 11..start + 20)? != [0; 9]
        || bytes.get(start + 20..start + 25)? != [1, 0, 0, 0, 0]
        || bytes.get(start + 33..start + 37)? != [0; 4]
        || bytes.get(start + 37) != Some(&1)
        || View::u32_le_at(
            bytes,
            start + component_identity_scope::RELATION_RECORD_INDEX,
        )? != relation_record_index
        || bytes.get(start + 42..start + 48)? != [0; 6]
        || bytes.get(
            start + component_identity_scope::IDENTITY_MARKERS
                ..start + component_identity_scope::IDENTITY_MARKERS + 2,
        )? != [1, 1]
        || View::u32_le_at(
            bytes,
            start + component_identity_scope::OPAQUE_CODE_UNIT_COUNT,
        )? != 36
    {
        return None;
    }
    let after_opaque_guid = fixed_utf16_ascii_eq(
        bytes,
        start + component_identity_scope::OPAQUE_CODE_UNIT_COUNT,
        NULL_GUID,
    )?;
    if after_opaque_guid != start + component_identity_scope::OPAQUE_UTF16_PAYLOAD + 72 {
        return None;
    }
    View::u64_le_at(bytes, start + component_identity_scope::OCCURRENCE_IDENTITY)
}

fn exact_component_insert_identity_scope_shifted(
    bytes: &[u8],
    start: usize,
    relation_record_index: u32,
) -> Option<u64> {
    if bytes.get(start + 11..start + 21)? != [0; 10]
        || bytes.get(start + 29..start + 33)? != [0; 4]
        || bytes.get(start + component_identity_shifted::RELATION_MARKER) != Some(&1)
        || View::u32_le_at(
            bytes,
            start + component_identity_shifted::RELATION_RECORD_INDEX,
        )? != relation_record_index
        || bytes.get(start + 38..start + 44)? != [0; 6]
        || bytes.get(
            start + component_identity_shifted::IDENTITY_MARKERS
                ..start + component_identity_shifted::IDENTITY_MARKERS + 2,
        )? != [1, 1]
    {
        return None;
    }
    let after_null_guid = fixed_utf16_ascii_eq(
        bytes,
        start + component_identity_shifted::NULL_GUID_CODE_UNIT_COUNT,
        NULL_COMPONENT_INSERT_GUID,
    )?;
    if after_null_guid != start + component_identity_shifted::LEN {
        return None;
    }
    View::u64_le_at(
        bytes,
        start + component_identity_shifted::OCCURRENCE_IDENTITY,
    )
}

fn exact_component_insert_scope_414_264_389(
    bytes: &[u8],
    start: usize,
    relation_record_index: u32,
) -> Option<(
    crate::records::sketch_placement::SketchPlacementMatrix,
    Option<usize>,
    u64,
)> {
    if bytes.get(start + 11..start + 20)? != [0; 9]
        || bytes.get(start + 20..start + 25)? != [1, 0, 0, 0, 0]
        || bytes.get(start + 33..start + 37)? != [0; 4]
        || bytes.get(start + component_matrix_414::RELATION_MARKER) != Some(&1)
        || View::u32_le_at(bytes, start + component_matrix_414::RELATION_RECORD_INDEX)?
            != relation_record_index
        || bytes.get(start + 42..start + 48)? != [0; 6]
        || bytes.get(
            start + component_matrix_414::MATRIX_MARKERS
                ..start + component_matrix_414::MATRIX_MARKERS + 2,
        )? != [1, 0]
    {
        return None;
    }
    let transform_at = start + component_matrix_414::TRANSFORM;
    let transform = rigid_transform_at(bytes, transform_at)?;
    let after_null_guid = fixed_utf16_ascii_eq(
        bytes,
        start + component_matrix_414::NULL_GUID_CODE_UNIT_COUNT,
        NULL_COMPONENT_INSERT_GUID,
    )?;
    if after_null_guid != start + component_matrix_414::LEN {
        return None;
    }
    Some((
        transform,
        Some(transform_at),
        View::u64_le_at(bytes, start + component_matrix_414::OCCURRENCE_IDENTITY)?,
    ))
}

fn legacy_component_insert_placements(
    bytes: &[u8],
    carrier_at: usize,
    relation_at: usize,
    carrier_record_index: u32,
    transform: crate::records::sketch_placement::SketchPlacementMatrix,
) -> Vec<(String, usize, Option<usize>)> {
    let Some((class_tag, after_tag)) =
        lp_ascii_filtered_view(bytes, carrier_at, 3..=3, u8::is_ascii_digit)
    else {
        return Vec::new();
    };
    if class_tag != "288"
        || after_tag != carrier_at + 7
        || View::u32_le_at(bytes, after_tag) != Some(carrier_record_index)
    {
        return Vec::new();
    }
    let mut placements = Vec::new();
    for first_at in carrier_at + 11..relation_at {
        let Some(role_at) = fixed_guid_end(bytes, first_at) else {
            continue;
        };
        let Some(after_role) = fixed_guid_end(bytes, role_at) else {
            continue;
        };
        if bytes.get(after_role..after_role + 14)
            != Some(&[1, 2, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0])
        {
            continue;
        }
        let Some(after_asset_guid) = fixed_guid_end(bytes, after_role + 14) else {
            continue;
        };
        let Some((asset_identity, after_asset_identity)) =
            lp_utf16_bounded(bytes, after_asset_guid + 1, 37..=256)
        else {
            continue;
        };
        if !asset_identity
            .split_once('_')
            .is_some_and(|(guid, locator)| {
                crate::bytes::is_guid_relaxed(guid) && locator.starts_with("urn:")
            })
            || bytes.get(after_asset_guid) != Some(&0)
            || bytes.get(after_asset_identity) != Some(&0)
        {
            continue;
        }
        let carrier_transform_at = after_asset_identity + 1;
        let after_transform = carrier_transform_at + 16 * 8;
        let Some((repeated_identity, after_repeated_identity)) =
            lp_utf16_bounded(bytes, after_transform + 4, 37..=256)
        else {
            continue;
        };
        if rigid_transform_at(bytes, carrier_transform_at) == Some(transform)
            && repeated_identity == asset_identity
            && bytes.get(after_transform..after_transform + 4) == Some(&[0; 4])
            && bytes.get(after_repeated_identity..relation_at)
                == Some(&[0, 1, 3, 0, 0, 0, 0, 0, 0, 0, 0, 0])
        {
            let Some((role, _)) = lp_utf16_bounded(bytes, role_at, 36..=36) else {
                continue;
            };
            placements.push((role, role_at + 4, Some(carrier_transform_at)));
        }
    }
    placements
}

pub(super) fn exact_copy_paste_component_operation(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    scope: &DesignParameterScope,
    occurrences: &[DesignComponentOccurrence],
) -> Result<Option<DesignCopyPasteComponentOperation>, CodecError> {
    if !matches!(
        scope.kind(),
        scope::DesignFeatureKind::DerivedInstance | scope::DesignFeatureKind::CopyPaste
    ) {
        return Ok(None);
    }
    let parsed = (|| {
        let stream = native_stream(&scope.id)?;
        let start = usize::try_from(scope.byte_offset()).ok()?;
        let relation_record_index = *scope.reference_members().values().next()?;
        // The compact frame omits one four-byte prologue field, so both placements
        // and every marked reference before them move four bytes earlier.
        let source_at = match (scope.source_kind_name(), scope.frame_length()) {
            ("CopyPaste", 529) => 38,
            ("CopyPaste", 525) => 34,
            _ => return None,
        };
        if scope.reference_members().len() != 1 {
            return None;
        }
        let source_transform_offset = start.checked_add(source_at)?;
        let copied_transform_offset = source_transform_offset.checked_add(156)?;
        let source_transform = rigid_transform_at(bytes, source_transform_offset)?;
        let copied_transform = rigid_transform_at(bytes, copied_transform_offset)?;
        let relation_at = records.first_at_or_after(0, relation_record_index)?;
        if relation_at >= start
            || next_indexed_record_offset(bytes, relation_at + 1)? != relation_at + 57
            || bytes.get(relation_at + 11..relation_at + 21)? != [0; 10]
            || bytes.get(relation_at + 21) != Some(&1)
            || bytes.get(relation_at + 26..relation_at + 34)? != [0; 8]
            || bytes.get(relation_at + 34) != Some(&1)
            || bytes.get(relation_at + 39..relation_at + 46)? != [0; 7]
            || bytes.get(relation_at + 46) != Some(&1)
            || View::u32_le_at(bytes, relation_at + 47)? != scope.record_index
            || bytes.get(relation_at + 51..relation_at + 57)? != [0; 6]
        {
            return None;
        }
        let copied_occurrence_record_index = View::u32_le_at(bytes, relation_at + 22)?;
        let mut copied_candidates = occurrences.iter().filter(|occurrence| {
            native_stream(&occurrence.id) == Some(stream)
                && occurrence.record_index == copied_occurrence_record_index
                && occurrence.byte_offset() < u64_from_index(relation_at)
                && occurrence.transform().map(|frame| frame.value) == Some(copied_transform)
        });
        let copied = copied_candidates.next()?;
        if copied_candidates.next().is_some() {
            return None;
        }
        let mut source_candidates = occurrences.iter().filter(|occurrence| {
            native_stream(&occurrence.id) == Some(stream)
                && occurrence.byte_offset() < copied.byte_offset()
                && occurrence
                    .component_guid
                    .as_str()
                    .eq_ignore_ascii_case(copied.component_guid.as_str())
                && occurrence.transform().is_none()
        });
        let source = source_candidates.next()?;
        if source_candidates.next().is_some() {
            return None;
        }
        Some(Ok(DesignCopyPasteComponentOperation {
            relation_record_index,
            source_occurrence_record_index: source.record_index,
            copied_occurrence_record_index,
            component_guid: copied.component_guid.clone(),
            source_occurrence_guid: source.occurrence_guid.clone(),
            copied_occurrence_guid: copied.occurrence_guid.clone(),
            source_transform,
            source_transform_offset: u64_from_index(source_transform_offset),
            copied_transform,
            copied_transform_offset: u64_from_index(copied_transform_offset),
        }))
    })();
    parsed.transpose()
}

pub(super) fn bind_component_pattern_occurrences(
    scope: &mut DesignParameterScope,
    occurrences: &[DesignComponentOccurrence],
) -> Result<(), CodecError> {
    let Some(stream) = native_stream(&scope.id) else {
        return Ok(());
    };
    let byte_offset = scope.byte_offset();
    let Some(instances) = scope
        .rectangular_pattern_construction()
        .and_then(|construction| construction.instances())
    else {
        return Ok(());
    };
    let mut component_guid = None;
    for (ordinal, frame) in instances.frames().enumerate().skip(1) {
        let expected_ordinal = u32::try_from(ordinal)
            .ok()
            .and_then(|value| value.checked_add(1))
            .ok_or_else(|| CodecError::malformed("F3D pattern occurrence ordinal exceeds u32"))?;
        let Some(candidate) =
            unique_pattern_occurrence(stream, frame, expected_ordinal, occurrences)
        else {
            return Ok(());
        };
        if let Some(first_guid) = component_guid {
            if !candidate
                .component_guid
                .as_str()
                .eq_ignore_ascii_case(first_guid)
            {
                return Ok(());
            }
        } else {
            component_guid = Some(candidate.component_guid.as_str());
        }
    }
    let Some(component_guid) = component_guid else {
        return Ok(());
    };
    let mut seed_candidates = occurrences.iter().filter(|occurrence| {
        native_stream(&occurrence.id) == Some(stream)
            && occurrence.byte_offset() < byte_offset
            && occurrence
                .component_guid
                .as_str()
                .eq_ignore_ascii_case(component_guid)
            && matches!(
                occurrence.placement(),
                assembly_features::DesignComponentOccurrencePlacement::Base
            )
    });
    let Some(seed) = seed_candidates.next() else {
        return Ok(());
    };
    if seed_candidates.next().is_some() {
        return Ok(());
    }
    let Some(seed_frame) = instances.frames().next().copied() else {
        return Ok(());
    };
    let mut generated = Vec::new();
    for (ordinal, frame) in instances.frames().enumerate().skip(1) {
        let expected_ordinal = u32::try_from(ordinal)
            .ok()
            .and_then(|value| value.checked_add(1))
            .ok_or_else(|| CodecError::malformed("F3D pattern occurrence ordinal exceeds u32"))?;
        let candidate = unique_pattern_occurrence(stream, frame, expected_ordinal, occurrences)
            .ok_or_else(|| {
                CodecError::malformed("F3D pattern occurrence changed during binding")
            })?;
        generated.push(patterns::DesignPatternComponentInstance {
            instance: *frame,
            occurrence_guid: candidate.occurrence_guid.clone(),
        });
    }
    let bound = DesignRectangularPatternInstances::Components {
        component_guid: seed.component_guid.clone(),
        seed: patterns::DesignPatternComponentInstance {
            instance: seed_frame,
            occurrence_guid: seed.occurrence_guid.clone(),
        },
        generated,
    };
    if let Some(construction) = scope.rectangular_pattern_construction_mut() {
        construction
            .try_set_instances(Some(bound))
            .map_err(CodecError::malformed)?;
    }
    Ok(())
}

fn unique_pattern_occurrence<'a>(
    stream: &str,
    frame: &patterns::DesignPatternInstance,
    ordinal: u32,
    occurrences: &'a [DesignComponentOccurrence],
) -> Option<&'a DesignComponentOccurrence> {
    let mut candidates = occurrences.iter().filter(|occurrence| {
        native_stream(&occurrence.id) == Some(stream)
            && occurrence.transform().map(|frame| frame.offset) == Some(frame.transform.offset)
            && occurrence.occurrence_ordinal() == ordinal
    });
    let candidate = candidates.next();
    if candidates.next().is_some() {
        None
    } else {
        candidate
    }
}

fn unique_indexed_record_before(
    records: &IndexedRecordOffsets,
    record_index: u32,
    end: usize,
) -> Option<usize> {
    let offsets = records.offsets(record_index);
    let [at] = &offsets[..offsets.partition_point(|offset| *offset < end)] else {
        return None;
    };
    Some(*at)
}

#[cfg(test)]
mod tests;
