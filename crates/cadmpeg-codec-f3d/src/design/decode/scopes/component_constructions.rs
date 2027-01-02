// SPDX-License-Identifier: Apache-2.0
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::u64_from_index;
use cadmpeg_f3d_native::bytes::empty_prologue_end;
use cadmpeg_f3d_native::bytes::lp_utf16_bounded;
use cadmpeg_f3d_native::bytes::typed_local_reference;

use super::derived_instance::{relations, Relation};
use super::occurrence_transfer::scope_prefix;
use super::shared_frames::{marked_record_reference, rigid_transform_at};
use crate::metastream::next_indexed_record_offset;
use crate::metastream::IndexedRecordOffsets;
use cadmpeg_f3d_native::bytes::lp_ascii_filtered_view;

use crate::design::decode::text::relaxed_guid_end;
use crate::design::decode::text::{fixed_guid_end, fixed_utf16_ascii_eq};
use crate::layout::component_insert_carrier_334_prefix as component_carrier_334;
use crate::layout::component_insert_identity_scope_272_prefix as identity_insert;
use crate::layout::component_insert_identity_scope_compact as component_identity_scope;
use crate::layout::component_insert_identity_scope_shifted_prefix as component_identity_shifted;
use crate::layout::component_insert_matrix_scope_400_prefix as matrix_insert;
use crate::layout::component_insert_matrix_scope_404_prefix as shifted_matrix_insert;
use crate::layout::component_insert_matrix_scope_414_264_prefix as component_matrix_414;
use crate::layout::component_insert_relation_345_57 as component_insert_relation_345;
use crate::layout::component_insert_relation_child_393_58 as component_insert_relation_child_393;
use crate::layout::component_insert_scope_283_262_257 as component_scope_283_257;
use crate::layout::component_insert_scope_283_262_385 as component_scope_283_385;
use crate::layout::component_insert_typed_matrix_scope_584_prefix as typed_insert;
use crate::layout::component_insert_typed_relation_177 as typed_relation;
use crate::layout::derived_instance_relation_58 as marked_relation;
use crate::layout::named_parameter_scope_tail as marked_tail;
use cadmpeg_core::decode::exactly_one;
use cadmpeg_core::decode::View;
use cadmpeg_core::CodecError;
use cadmpeg_f3d_native::ids::native_stream;
use cadmpeg_f3d_native::records::feature::assembly_features;
use cadmpeg_f3d_native::records::feature::assembly_features::DesignComponentInsertConstruction;
use cadmpeg_f3d_native::records::feature::assembly_features::DesignComponentOccurrence;
use cadmpeg_f3d_native::records::feature::assembly_features::DesignCopyPasteComponentOperation;
use cadmpeg_f3d_native::records::feature::assembly_features::{
    InsertPrologueForm, InsertPrologueHead, InsertTailForm,
};
use cadmpeg_f3d_native::records::feature::patterns;
use cadmpeg_f3d_native::records::feature::patterns::DesignRectangularPatternInstances;
use cadmpeg_f3d_native::records::feature::scope;
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
use cadmpeg_f3d_native::records::sketch_placement::SketchPlacementMatrix;
use cadmpeg_ir::report::loss::LossNote;

use crate::loss::F3dLossCode;

pub(crate) fn exact_component_insert_construction(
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

pub(super) fn component_insert_construction(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    scope: &DesignParameterScope,
    losses: &mut Vec<LossNote>,
) -> Result<Option<DesignComponentInsertConstruction>, CodecError> {
    if let Some(construction) = exact_component_insert_construction(bytes, records, scope)? {
        return Ok(Some(construction));
    }
    let Some((construction, form)) =
        tail_form_component_insert_construction(bytes, records, scope)?
    else {
        return Ok(None);
    };
    let message = if form.prologue.typed {
        format!(
            "{}: the {}-byte typed Component Insert frame is read as the {}-byte typed frame; its {} assumed to keep the fields of that frame (DR-4360A).",
            scope.id,
            form.frame_length,
            form.read_as,
            match (form.prologue.head, form.prologue.matrix) {
                (InsertPrologueHead::Marked, false) => "marked head and identity placement are",
                (InsertPrologueHead::Marked, true) => "marked head is",
                _ => "identity placement is",
            },
        )
    } else {
        format!(
            "{}: the {}-byte Component Insert frame is read as the {}-byte frame with the same prologue; its {}-byte scope tail is assumed not to change the insert (DR-4360).",
            scope.id, form.frame_length, form.read_as, form.tail,
        )
    };
    losses.push(F3dLossCode::FeatureComponentInsertFrameFormAssumed.note(message));
    Ok(Some(construction))
}

pub(crate) fn tail_form_component_insert_construction(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    scope: &DesignParameterScope,
) -> Result<Option<(DesignComponentInsertConstruction, &'static InsertTailForm)>, CodecError> {
    if scope.kind() != scope::DesignFeatureKind::ComponentInsert {
        return Ok(None);
    }
    let Some(form) = assembly_features::component_insert_tail_form(scope) else {
        return Ok(None);
    };
    if read_insert_prologue(bytes, scope) != Some(form.prologue) {
        return Ok(None);
    }
    Ok(
        component_insert_construction_as(bytes, records, scope, form.read_as, form.prologue.typed)
            .transpose()?
            .filter(|construction| form.admits(scope, construction))
            .map(|construction| (construction, form)),
    )
}

const IDENTITY_LEN: usize =
    identity_insert::ZERO_AFTER_IDENTITY - identity_insert::OCCURRENCE_IDENTITY;
const ZERO_WORD_LEN: usize =
    identity_insert::RELATION_REFERENCE - identity_insert::ZERO_AFTER_IDENTITY;
const RELATION_ZERO_TAIL_AT: usize =
    identity_insert::ZERO_AFTER_RELATION - identity_insert::RELATION_REFERENCE;
const RELATION_TARGET_AT: usize =
    component_identity_shifted::RELATION_RECORD_INDEX - component_identity_shifted::RELATION_MARKER;
const PLACEMENT_MARKERS_LEN: usize = identity_insert::NULL_GUID - identity_insert::IDENTITY_MARKERS;
const TRANSFORM_LEN: usize = matrix_insert::NULL_GUID - matrix_insert::TRANSFORM;
const ZEROS_BEFORE_TABLE: usize =
    component_scope_283_385::REFERENCE_COUNT - component_scope_283_385::ZERO_AFTER_NULL_GUID;

/// The fields that a `Component Insert` scope stores before its reference table.
struct InsertPrologue {
    end: usize,
    identity_at: usize,
    typed: bool,
    matrix: Option<(SketchPlacementMatrix, usize)>,
}

/// The prologue of a `Component Insert` scope. A zero word can stand before
/// the occurrence identity; the offset of the reference table decides.
fn insert_prologue(bytes: &[u8], scope: &DesignParameterScope) -> Option<InsertPrologue> {
    let bytes = bytes.get(..usize::try_from(scope.paired_byte_offset()).ok()?)?;
    let end = empty_prologue_end(bytes, usize::try_from(scope.byte_offset()).ok()?)?;
    let after_zero_word = if View::u32_le_at(bytes, end)? == 0 {
        end.checked_add(ZERO_WORD_LEN)
    } else {
        None
    };
    [Some(end), after_zero_word]
        .into_iter()
        .flatten()
        .find_map(|identity_at| {
            let (typed, matrix) = insert_fields(bytes, scope, identity_at)?;
            Some(InsertPrologue {
                end,
                identity_at,
                typed,
                matrix,
            })
        })
}

/// Whether the relation reference after the identity at `identity_at` is
/// typed, and the stored matrix with its offset.
fn insert_fields(
    bytes: &[u8],
    scope: &DesignParameterScope,
    identity_at: usize,
) -> Option<(bool, Option<(SketchPlacementMatrix, usize)>)> {
    let relation_record_index = *scope.reference_members().values().next()?;
    let table_at = usize::try_from(scope.reference_count_offset()).ok()?;
    let zeros_at = identity_at.checked_add(IDENTITY_LEN)?;
    let relation_at = zeros_at.checked_add(ZERO_WORD_LEN)?;
    let rel = |offset: usize| relation_at.checked_add(offset);
    if bytes.get(zeros_at..relation_at)? != [0; ZERO_WORD_LEN] {
        return None;
    }
    let typed = bytes.get(
        rel(RELATION_ZERO_TAIL_AT)?..rel(cadmpeg_f3d_native::bytes::PLAIN_LOCAL_REFERENCE_LEN)?,
    )? != [0; 6];
    let flags_at = if typed {
        let (target, type_guid) = typed_local_reference(bytes, relation_at)?;
        if target != relation_record_index
            || !type_guid
                .eq_ignore_ascii_case(assembly_features::DERIVED_INSTANCE_RELATION_TYPE_GUID)
        {
            return None;
        }
        rel(cadmpeg_f3d_native::bytes::TYPED_LOCAL_REFERENCE_LEN)?
    } else {
        if bytes.get(relation_at) != Some(&1)
            || View::u32_le_at(bytes, rel(RELATION_TARGET_AT)?)? != relation_record_index
        {
            return None;
        }
        rel(cadmpeg_f3d_native::bytes::PLAIN_LOCAL_REFERENCE_LEN)?
    };
    let transform_at = flags_at.checked_add(PLACEMENT_MARKERS_LEN)?;
    let (matrix, null_guid_at) = match bytes.get(flags_at..transform_at)? {
        [1, 1] => (None, transform_at),
        [1, 0] => (
            Some((rigid_transform_at(bytes, transform_at)?, transform_at)),
            transform_at.checked_add(TRANSFORM_LEN)?,
        ),
        _ => return None,
    };
    let after_null_guid = fixed_utf16_ascii_eq(bytes, null_guid_at, NULL_COMPONENT_INSERT_GUID)?;
    (after_null_guid.checked_add(ZEROS_BEFORE_TABLE)? == table_at
        && bytes.get(after_null_guid..table_at)? == [0; ZEROS_BEFORE_TABLE])
        .then_some((typed, matrix))
}

fn read_insert_prologue(bytes: &[u8], scope: &DesignParameterScope) -> Option<InsertPrologueForm> {
    let start = usize::try_from(scope.byte_offset()).ok()?;
    let prologue = insert_prologue(bytes, scope)?;
    let head = match prologue.identity_at.checked_sub(start)? {
        component_identity_shifted::OCCURRENCE_IDENTITY => InsertPrologueHead::TenZero,
        shifted_matrix_insert::OCCURRENCE_IDENTITY => InsertPrologueHead::MarkedShifted,
        _ if prologue.identity_at == prologue.end => InsertPrologueHead::Marked,
        _ => return None,
    };
    Some(InsertPrologueForm {
        head,
        typed: prologue.typed,
        matrix: prologue.matrix.is_some(),
    })
}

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
        let at = |offset: usize| start.checked_add(offset);
        let slice_at = |from: usize, to: usize| bytes.get(at(from)?..at(to)?);
        let byte_at = |offset: usize| bytes.get(at(offset)?);
        let u32_at = |offset: usize| View::u32_le_at(bytes, at(offset)?);
        let u64_at = |offset: usize| View::u64_le_at(bytes, at(offset)?);
        let prologue_end = empty_prologue_end(bytes, start);
        let mut carrier_form = InsertCarrierForm::Standard;
        let (transform, transform_at, occurrence_identity) =
            match (frame_length, scope.paired_class_tag.as_str()) {
                (399, _)
                    if prologue_end == at(component_identity_scope::OCCURRENCE_IDENTITY)
                        && slice_at(33, 37)? == [0; 4]
                        && byte_at(37) == Some(&1)
                        && u32_at(38)? == relation_record_index
                        && slice_at(42, 50)? == [0, 0, 0, 0, 0, 0, 1, 0] =>
                {
                    let transform_at = at(50)?;
                    (
                        rigid_transform_at(bytes, transform_at)?,
                        Some(transform_at),
                        u64_at(25)?,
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
                    if prologue_end == at(component_identity_scope::OCCURRENCE_IDENTITY)
                        && slice_at(33, 37)? == [0; 4]
                        && byte_at(37) == Some(&1)
                        && u32_at(38)? == relation_record_index
                        && slice_at(42, 49)? == [0, 0, 0, 0, 0, 0, 1] =>
                {
                    let transform_at = at(49)?;
                    (
                        rigid_transform_at(bytes, transform_at)?,
                        Some(transform_at),
                        u64_at(25)?,
                    )
                }
                (395, _)
                    if prologue_end == at(component_identity_shifted::OCCURRENCE_IDENTITY)
                        && slice_at(29, 33)? == [0; 4]
                        && byte_at(33) == Some(&1)
                        && u32_at(34)? == relation_record_index
                        && slice_at(38, 46)? == [0, 0, 0, 0, 0, 0, 1, 0] =>
                {
                    let transform_at = at(46)?;
                    (
                        rigid_transform_at(bytes, transform_at)?,
                        Some(transform_at),
                        u64_at(21)?,
                    )
                }
                (400, _) => {
                    let (transform, transform_at, occurrence_identity) =
                        exact_matrix_insert_scope(bytes, start, relation_record_index, false)?;
                    (transform, Some(transform_at), occurrence_identity)
                }
                (404, _)
                    if prologue_end == at(component_identity_scope::OCCURRENCE_IDENTITY)
                        && slice_at(25, 29)? == [0; 4]
                        && slice_at(37, 41)? == [0; 4]
                        && byte_at(41) == Some(&1)
                        && u32_at(42)? == relation_record_index
                        && slice_at(46, 52)? == [0; 6]
                        && slice_at(52, 54)? == [1, 0] =>
                {
                    let transform_at = at(54)?;
                    (
                        rigid_transform_at(bytes, transform_at)?,
                        Some(transform_at),
                        u64_at(29)?,
                    )
                }
                (271, _) if prologue_end == at(component_identity_scope::OCCURRENCE_IDENTITY) => (
                    SketchPlacementMatrix::IDENTITY,
                    None,
                    exact_component_insert_identity_scope(bytes, start, relation_record_index)?,
                ),
                (271 | 272 | 275 | 276, _) => {
                    if matches!(frame_length, 271 | 275) {
                        carrier_form = InsertCarrierForm::LegacyTypedPlacement;
                    }
                    (
                        SketchPlacementMatrix::IDENTITY,
                        None,
                        exact_identity_insert_scope(
                            bytes,
                            start,
                            relation_record_index,
                            matches!(frame_length, 275 | 276),
                        )?,
                    )
                }
                (257 | 267, "264") if scope.class_tag.as_str() == "414" => (
                    SketchPlacementMatrix::IDENTITY,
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
                    let identity = exact_component_insert_identity_scope_shifted(
                        bytes,
                        start,
                        relation_record_index,
                    )?;
                    component_insert_scope_283_262_tail(
                        bytes,
                        scope,
                        at(component_scope_283_257::REFERENCE_COUNT)?,
                        relation_record_index,
                    )?;
                    (SketchPlacementMatrix::IDENTITY, None, identity)
                }
                (385, "262") if scope.class_tag.as_str() == "283" => {
                    component_insert_scope_283_262_tail(
                        bytes,
                        scope,
                        at(component_scope_283_385::REFERENCE_COUNT)?,
                        relation_record_index,
                    )?;
                    exact_legacy_matrix_insert_prefix(bytes, start, relation_record_index)?
                }
                (261, _)
                    if assembly_features::legacy_identity_insert_class(
                        scope.class_tag.as_str(),
                    ) =>
                {
                    carrier_form = InsertCarrierForm::LegacyTypedPlacement;
                    (
                        SketchPlacementMatrix::IDENTITY,
                        None,
                        exact_identity_insert_scope(bytes, start, relation_record_index, false)?,
                    )
                }
                (261, _) => (
                    SketchPlacementMatrix::IDENTITY,
                    None,
                    exact_component_insert_identity_scope(bytes, start, relation_record_index)?,
                ),
                (assembly_features::TYPED_COMPONENT_INSERT_FRAME_LENGTH, _) => {
                    carrier_form = InsertCarrierForm::TypedRepeatedTarget;
                    exact_typed_insert_scope(bytes, start, relation_record_index, typed_prologues)?
                }
                _ => return None,
            };
        let relation = insert_relation(bytes, records, scope)?;
        let relation_at = relation.at;
        let length = if carrier_form == InsertCarrierForm::TypedRepeatedTarget {
            typed_relation::LEN
        } else {
            relation_length(frame_length)
        };
        if relation.paired != relation_at.checked_add(length)? {
            return None;
        }
        let carrier_record_index = u32::try_from(relation.step.carrier.0).ok()?;
        let stores_at = |at: usize| {
            rigid_transform_at(bytes, at).is_some_and(|stored| stored.agrees_with(transform))
        };
        let mut occurrence_key = None;
        let mut carrier_moved = false;
        let placements = if carrier_form == InsertCarrierForm::TypedRepeatedTarget {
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
            let carrier_transform_offset = carrier_placement
                .filter(|(_, matrix)| {
                    SketchPlacementMatrix::try_from(*matrix)
                        .is_ok_and(|stored| stored.agrees_with(transform))
                })
                .map(|(offset, _)| offset);
            vec![(role, role_offset, carrier_transform_offset)]
        } else if matches!(frame_length, 272 | 276 | 400 | 404) {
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
                    let same_placement = match (carrier_transform, transform_at) {
                        (Some(stored), Some(_)) => stored.agrees_with(transform),
                        (stored, at) => stored.is_none() && at.is_none(),
                    };
                    if same_placement {
                        placements.push((
                            carrier.role,
                            carrier.role_offset,
                            carrier.transform_offset,
                        ));
                    } else if frame_length == 400
                        && carrier_transform.is_some()
                        && transform_at.is_some()
                        && carrier.transform_offset.is_some_and(|tail| {
                            tail.checked_sub(128)
                                .is_some_and(|last| (carrier_at..=last).any(&stores_at))
                        })
                    {
                        placements.push((carrier.role, carrier.role_offset, None));
                        carrier_moved = true;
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
                        .filter(|carrier| carrier.transform_offset.is_some_and(stores_at));
                if let Some(carrier) = carrier {
                    placements.push((carrier.role, carrier.role_offset, carrier.transform_offset));
                    occurrence_key = Some(carrier.occurrence_key);
                }
            }
            if placements.is_empty() {
                'carriers: for &carrier_at in records
                    .offsets(carrier_record_index)
                    .iter()
                    .filter(|at| frame_length == 404 && **at < relation_at)
                {
                    let carrier_body_at = carrier_at.checked_add(11)?;
                    for at in carrier_body_at..relation_at {
                        let Some(after_role) = fixed_guid_end(bytes, at) else {
                            continue;
                        };
                        if bytes.get(after_role..after_role.checked_add(12)?)
                            != Some(&[0, 1, 6, 0, 0, 0, 0, 0, 0, 0, 0, 0])
                        {
                            continue;
                        }
                        for transform_at in carrier_body_at..at {
                            if stores_at(transform_at) {
                                let role = lp_utf16_bounded(bytes, at, 36..=36)?.0;
                                placements.push((role, at.checked_add(4)?, Some(transform_at)));
                                if placements.len() > 1 {
                                    break 'carriers;
                                }
                            }
                        }
                    }
                }
            }
            placements
        } else if carrier_form == InsertCarrierForm::Standard
            && scope.class_tag.as_str() == "426"
            && scope.paired_class_tag.as_str() == "258"
        {
            let (role, role_offset) =
                exact_component_insert_class_426_relation(bytes, records, &relation, scope)?;
            let role = role.to_string();
            vec![(role, role_offset, None)]
        } else {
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
                vec![(role, role_offset, None)]
            } else if carrier_form == InsertCarrierForm::LegacyTypedPlacement {
                let (role, role_offset, carrier_transform_offset) =
                    crate::xref::legacy_typed_component_insert_carrier(
                        bytes,
                        carrier_at,
                        relation_at,
                        carrier_record_index,
                        transform,
                    )?;
                vec![(role, role_offset, carrier_transform_offset)]
            } else if let Some(identity) = crate::xref::grouped_component_insert_identity(
                bytes,
                carrier_at,
                relation_at,
                carrier_record_index,
            ) {
                vec![(identity.role.to_string(), identity.role_offset, None)]
            } else if scope.class_tag.as_str() == "414" && scope.paired_class_tag.as_str() == "264"
            {
                let (role, role_offset, carrier_transform_offset) =
                    match crate::xref::repeated_target_component_insert(
                        bytes,
                        carrier_at,
                        relation_at,
                        carrier_record_index,
                        transform,
                    ) {
                        Ok(Some(value)) => value,
                        Ok(None) => return None,
                        Err(error) => return Some(Err(error)),
                    };
                vec![(role, role_offset, carrier_transform_offset)]
            } else {
                let mut placements = Vec::new();
                for at in carrier_at.checked_add(11)?..relation_at {
                    let Some(after_role) = relaxed_guid_end(bytes, at) else {
                        continue;
                    };
                    if bytes.get(after_role..after_role.checked_add(2)?) != Some(&[0, 0]) {
                        continue;
                    }
                    let transform_at = after_role.checked_add(2)?;
                    if stores_at(transform_at) {
                        let role = lp_utf16_bounded(bytes, at, 36..=38)?.0;

                        placements.push((role, at.checked_add(4)?, Some(transform_at)));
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
                placements
            }
        };
        if placements.len() != 1 {
            return None;
        }
        let (neutron_role, neutron_role_offset, carrier_transform_offset) =
            placements.into_iter().next()?;
        let key_yields = occurrence_key.is_none();
        if key_yields {
            occurrence_key =
                match carrier_occurrence_key(bytes, records, carrier_record_index, relation_at) {
                    Ok(key) => key,
                    Err(error) => return Some(Err(error)),
                };
        }
        let key_yields = key_yields && occurrence_key.is_some();
        Some(Ok(DesignComponentInsertConstruction {
            relation_record_index,
            carrier_record_index,
            occurrence_identity: Some(occurrence_identity),
            neutron_role,
            neutron_role_offset: u64::try_from(neutron_role_offset).ok()?,
            occurrence_key,
            carrier_moved,
            key_yields,
            placement: match (transform_at, carrier_transform_offset) {
                (Some(offset), carrier_offset) => {
                    Some(assembly_features::DesignComponentInsertMatrix {
                        scope: cadmpeg_f3d_native::records::identity::Located {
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

#[derive(Clone, Copy, PartialEq, Eq)]
enum InsertCarrierForm {
    Standard,
    /// A 57-byte relation names a legacy typed occurrence placement.
    LegacyTypedPlacement,
    /// A typed 177-byte relation names a repeated-target occurrence placement.
    TypedRepeatedTarget,
}

/// The typed-reference Component Insert scope: the occurrence identity, the
/// typed relation reference, and the row-major scope transform.
///
/// With `prologue_variants`, the prologue can also store a zero property count
/// before the identity, which moves every later field four bytes later, and identity bytes `01 01` instead of the matrix, which moves
/// the null GUID to the transform offset.
fn exact_typed_insert_scope(
    bytes: &[u8],
    start: usize,
    relation_record_index: u32,
    prologue_variants: bool,
) -> Option<(SketchPlacementMatrix, Option<usize>, u64)> {
    let delta = empty_prologue_end(bytes, start)?
        .checked_sub(start.checked_add(typed_insert::OCCURRENCE_IDENTITY)?)?;
    if delta != 0 && !prologue_variants {
        return None;
    }
    let at = start.checked_add(delta)?;
    let field = |offset: usize| at.checked_add(offset);
    let markers =
        bytes.get(field(typed_insert::MATRIX_MARKERS)?..field(typed_insert::TRANSFORM)?)?;
    let (transform_at, null_guid_at, end) = match markers {
        [1, 0] => (
            Some(field(typed_insert::TRANSFORM)?),
            field(typed_insert::NULL_GUID)?,
            field(typed_insert::LEN)?,
        ),
        [1, 1] if prologue_variants => (
            None,
            field(typed_insert::TRANSFORM)?,
            field(typed_insert::LEN - TRANSFORM_LEN)?,
        ),
        _ => return None,
    };
    if bytes
        .get(field(typed_insert::ZERO_AFTER_IDENTITY)?..field(typed_insert::RELATION_REFERENCE)?)?
        != [0; 4]
        || typed_local_reference(bytes, field(typed_insert::RELATION_REFERENCE)?).is_none_or(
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
        None => SketchPlacementMatrix::IDENTITY,
    };
    Some((
        transform,
        transform_at,
        View::u64_le_at(bytes, field(typed_insert::OCCURRENCE_IDENTITY)?)?,
    ))
}

fn exact_component_insert_class_426_relation<'a>(
    bytes: &'a [u8],
    records: &IndexedRecordOffsets,
    relation: &Relation<'_>,
    scope: &DesignParameterScope,
) -> Option<(cadmpeg_f3d_native::bytes::utf16::Utf16View<'a>, usize)> {
    let scope_at = usize::try_from(scope.byte_offset()).ok()?;
    let (relation_at, paired_at) = (relation.at, relation.paired);
    let relation_record_index = *scope.reference_members().values().next()?;
    let carrier_record_index = u32::try_from(relation.step.carrier.0).ok()?;
    let child_record_index = u32::try_from(relation.step.middle.0).ok()?;
    let class = |at: usize| {
        lp_ascii_filtered_view(bytes, at, 3..=3, u8::is_ascii_digit).map(|(class, _)| class)
    };
    if class(relation_at)? != "345" || class(paired_at)? != "258" {
        return None;
    }

    let child_at = records.first_at_or_after(paired_at.checked_add(11)?, child_record_index)?;
    let child = |offset: usize| child_at.checked_add(offset);
    let child_end = child(component_insert_relation_child_393::LEN)?;
    let (child_class, child_after_tag) =
        lp_ascii_filtered_view(bytes, child_at, 3..=3, u8::is_ascii_digit)?;
    if child_class != "393"
        || child_after_tag != child(7)?
        || View::u32_le_at(bytes, child_after_tag)? != child_record_index
        || next_indexed_record_offset(bytes, paired_at.checked_add(1)?)? != child_at
        || next_indexed_record_offset(bytes, child_at.checked_add(1)?)? != child_end
        || child_end != scope_at
        || bytes.get(child(11)?..child(component_insert_relation_child_393::RELATION_MARKER)?)?
            != [0; 20]
        || bytes.get(child(component_insert_relation_child_393::RELATION_MARKER)?)
            != Some(&component_insert_relation_child_393::RELATION_MARKER_VALUE)
        || View::u32_le_at(
            bytes,
            child(component_insert_relation_child_393::RELATION_RECORD_INDEX)?,
        )? != relation_record_index
        || bytes.get(
            child(component_insert_relation_child_393::RELATION_RECORD_INDEX + 4)?
                ..child(component_insert_relation_child_393::OPAQUE_TOKEN)?,
        )? != [0; 6]
        || View::u64_le_at(
            bytes,
            child(component_insert_relation_child_393::OPAQUE_TOKEN)?,
        )
        .is_none()
        || bytes.get(child(component_insert_relation_child_393::OPAQUE_TOKEN + 8)?..child_end)?
            != [0; 8]
    {
        return None;
    }

    let carrier_at = unique_indexed_record_before(records, carrier_record_index, relation_at)?;
    let identity = crate::xref::grouped_component_insert_identity(
        bytes,
        carrier_at,
        relation_at,
        carrier_record_index,
    )?;
    Some((identity.role, identity.role_offset))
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
            || after_tag != carrier_at.checked_add(7)?
            || View::u32_le_at(bytes, after_tag)? != carrier_record_index
        {
            return None;
        }
        fixed_guid_end(
            bytes,
            carrier_at.checked_add(component_carrier_334::COMPONENT_IDENTITY)?,
        )?;

        let role_start = carrier_at.checked_add(component_carrier_334::NEUTRON_ROLE)?;
        Some(role_start)
    })();
    let role_start = parsed?;
    let (role, role_end) = direct_utf16_role_until_tail(bytes, role_start, relation_at)?;
    (|| {
        let role_off = |offset: usize| role_end.checked_add(offset);
        if !cadmpeg_f3d_native::bytes::is_guid_prefix(&role)
            || role.as_bytes().get(36) != Some(&b'_')
            || !role.get(37..)?.starts_with("urn:")
            || bytes.get(role_end)? != &0
            || bytes.get(role_off(1)?)? == &0
            || bytes.get(role_off(2)?..role_off(6)?)? != [0; 4]
            || View::u32_le_at(bytes, role_off(6)?)? == 0
        {
            return None;
        }
        fixed_guid_end(bytes, role_off(COMPONENT_CARRIER_ROLE_TAIL_BYTES)?)?;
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
                && bytes.get(at.checked_add(2)?..at.checked_add(6)?)? == [0; 4]
                && View::u32_le_at(bytes, at.checked_add(6)?).is_some_and(|value| value != 0)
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

/// Check the reference table at `reference_count_at` and the absent previous
/// history state of a class-283 / class-262 scope.
fn component_insert_scope_283_262_tail(
    bytes: &[u8],
    scope: &DesignParameterScope,
    reference_count_at: usize,
    relation_record_index: u32,
) -> Option<()> {
    use component_scope_283_257 as layout;

    let marker_at =
        reference_count_at.checked_add(layout::REFERENCE_MARKER - layout::REFERENCE_COUNT)?;
    let previous_history_at = usize::try_from(scope.feature_ordinal_offset())
        .ok()?
        .checked_add(layout::PREVIOUS_HISTORY_STATE_ID - layout::FEATURE_ORDINAL)?;
    (View::u32_le_at(bytes, reference_count_at)? == 1
        && marked_record_reference(bytes, marker_at)? == relation_record_index
        && View::u32_le_at(bytes, previous_history_at)? == u32::MAX)
        .then_some(())
}

fn exact_legacy_matrix_insert_prefix(
    bytes: &[u8],
    start: usize,
    relation_record_index: u32,
) -> Option<(SketchPlacementMatrix, Option<usize>, u64)> {
    let at = |offset: usize| start.checked_add(offset);
    if empty_prologue_end(bytes, start)? != at(component_identity_shifted::OCCURRENCE_IDENTITY)?
        || bytes.get(at(29)?..at(33)?)? != [0; 4]
        || bytes.get(
            at(component_scope_283_385::TRANSFORM_MARKERS)?
                ..at(component_scope_283_385::TRANSFORM)?,
        )? != [1, 0]
        || bytes.get(at(38)?..at(44)?)? != [0; 6]
        || bytes.get(
            at(component_scope_283_385::RELATION_MARKER)?
                ..at(component_scope_283_385::RELATION_MARKER + 1)?,
        )? != [1]
        || View::u32_le_at(bytes, at(component_scope_283_385::RELATION_RECORD_INDEX)?)?
            != relation_record_index
    {
        return None;
    }
    let transform_at = at(component_scope_283_385::TRANSFORM)?;
    let transform = rigid_transform_at(bytes, transform_at)?;
    let after_null_guid = fixed_utf16_ascii_eq(
        bytes,
        at(component_scope_283_385::NULL_GUID_CODE_UNIT_COUNT)?,
        NULL_COMPONENT_INSERT_GUID,
    )?;
    if after_null_guid != at(component_scope_283_385::REFERENCE_COUNT - 3)? {
        return None;
    }
    Some((
        transform,
        Some(transform_at),
        View::u64_le_at(bytes, at(component_scope_283_385::OCCURRENCE_IDENTITY)?)?,
    ))
}

const NULL_COMPONENT_INSERT_GUID: &str = "00000000-0000-0000-0000-000000000000";

/// The occurrence identity and the insertion matrix that the prologue of an
/// insert states, whatever its scope tail is.
pub(crate) fn unresolved_component_insert_placement(
    bytes: &[u8],
    scope: &DesignParameterScope,
) -> Option<assembly_features::DesignComponentInsertPlacement> {
    if scope.kind() != scope::DesignFeatureKind::ComponentInsert
        || scope.reference_members().len() != 1
    {
        return None;
    }
    let prologue = insert_prologue(bytes, scope)?;
    Some(assembly_features::DesignComponentInsertPlacement {
        occurrence_identity: View::u64_le_at(bytes, prologue.identity_at)?,
        matrix: prologue.matrix.map(|(value, offset)| {
            cadmpeg_f3d_native::records::identity::Located {
                value,
                offset: u64_from_index(offset),
            }
        }),
        carrier_record_index: None,
        occurrence_key: None,
    })
}

type StoredOccurrenceKey = cadmpeg_f3d_native::records::identity::Located<
    cadmpeg_f3d_native::records::mesh::DesignRelaxedGuidText,
>;

fn carrier_occurrence_key(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    carrier_record_index: u32,
    relation_at: usize,
) -> Result<Option<StoredOccurrenceKey>, CodecError> {
    let Some(at) = unique_indexed_record_before(records, carrier_record_index, relation_at) else {
        return Ok(None);
    };
    let Some(body) = at
        .checked_add(1)
        .and_then(|after| next_indexed_record_offset(bytes, after))
        .and_then(|end| bytes.get(at..end))
    else {
        return Ok(None);
    };
    Ok(
        crate::xref::placement_occurrence_key(body)?.and_then(|key| {
            at.checked_add(key.offset)
                .map(|offset| StoredOccurrenceKey {
                    value: key.value,
                    offset: cadmpeg_core::decode::u64_from_index(offset),
                })
        }),
    )
}

/// The loss for a carrier whose second GUID is assumed to be the occurrence key.
pub(crate) fn assumed_occurrence_key(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    scope: &DesignParameterScope,
) -> Result<Option<LossNote>, CodecError> {
    let stored = scope
        .component_insert_construction()
        .map(|insert| (Some(insert.carrier_record_index), &insert.occurrence_key))
        .or_else(|| {
            scope
                .component_insert_placement()
                .map(|insert| (insert.carrier_record_index, &insert.occurrence_key))
        });
    let Some((Some(carrier), Some(key))) = stored else {
        return Ok(None);
    };
    let Some(body) = usize::try_from(key.offset).ok().and_then(|key_at| {
        let at = records
            .offsets(carrier)
            .iter()
            .copied()
            .filter(|at| *at < key_at)
            .max()?;
        bytes.get(at..next_indexed_record_offset(bytes, at.checked_add(1)?)?)
    }) else {
        return Ok(None);
    };
    Ok(crate::xref::assumes_occurrence_key(body)?.then(|| {
        F3dLossCode::FeatureComponentInsertKeyAssumed.note(format!(
            "{}: the second GUID of carrier record {carrier} is assumed to be the occurrence key of the insert (DR-550).",
            scope.id
        ))
    }))
}

/// The carrier that the relation of an insert names, and its occurrence key. A
/// stream can store relations of several lengths that name the scope; those of
/// the length that the scope selects name one carrier.
pub(crate) fn unresolved_component_insert_carrier(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    scope: &DesignParameterScope,
) -> Result<Option<(u32, Option<StoredOccurrenceKey>)>, CodecError> {
    let Some(relation) = insert_prologue(bytes, scope)
        .and_then(|prologue| named_relation_length(scope, prologue.typed))
        .zip(insert_relations(bytes, records, scope))
        .and_then(|(length, stored)| {
            let mut named =
                stored.filter(|relation| relation.at.checked_add(length) == Some(relation.paired));
            let first = named.next()?;
            named.try_fold(first, |kept, next| {
                (next.step.carrier.0 == kept.step.carrier.0).then_some(next)
            })
        })
    else {
        return Ok(None);
    };
    let Ok(carrier) = u32::try_from(relation.step.carrier.0) else {
        return Ok(None);
    };
    let key = carrier_occurrence_key(bytes, records, carrier, relation.at)?;
    Ok(Some((carrier, key)))
}

/// Whether the relation of the insert `scope` states its item as neither
/// suppressed nor rolled back.
pub(super) fn component_insert_is_active(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    scope: &DesignParameterScope,
) -> bool {
    let Some(index) = scope.reference_members().values().next() else {
        return false;
    };
    exactly_one(relations(bytes, records, *index, bytes.len(), |step| {
        step.scope.0 == u64::from(scope.record_index)
    }))
    .is_some_and(|relation| relation.step.is_settled())
}

/// The bytes of the relation that a `Component Insert` frame of `frame_length`
/// bytes with plain references has.
fn relation_length(frame_length: u64) -> usize {
    match frame_length {
        272 | 276 | 400 | 404 => marked_relation::LEN,
        _ => component_insert_relation_345::LEN,
    }
}

/// The bytes of the relation that an insert names, whatever its frame is: the
/// typed relation for a `typed` relation reference, else the relation with the
/// scope-member byte when the scope tail has that byte.
fn named_relation_length(scope: &DesignParameterScope, typed: bool) -> Option<usize> {
    const MARKED_TAIL: u64 = u64_from_index(marked_tail::LEN);
    const MARKED_TAIL_WITH_REFERENCE: u64 =
        u64_from_index(marked_tail::LEN + cadmpeg_f3d_native::bytes::PLAIN_LOCAL_REFERENCE_LEN - 1);
    if typed {
        return Some(typed_relation::LEN);
    }
    let label_units = scope
        .label
        .as_ref()
        .map_or(0, |label| label.value.encode_utf16().count());
    let tail = scope
        .paired_byte_offset()
        .checked_sub(scope.feature_ordinal_offset())?
        .checked_sub(u64_from_index(label_units).checked_mul(2)?)?;
    Some(match tail {
        MARKED_TAIL | MARKED_TAIL_WITH_REFERENCE => marked_relation::LEN,
        _ => component_insert_relation_345::LEN,
    })
}

/// The one relation of a `Component Insert`.
fn insert_relation<'a>(
    bytes: &'a [u8],
    records: &'a IndexedRecordOffsets,
    scope: &'a DesignParameterScope,
) -> Option<Relation<'a>> {
    exactly_one(insert_relations(bytes, records, scope)?)
}

/// The relations that precede a `Component Insert` and name it.
fn insert_relations<'a>(
    bytes: &'a [u8],
    records: &'a IndexedRecordOffsets,
    scope: &'a DesignParameterScope,
) -> Option<impl Iterator<Item = Relation<'a>> + 'a> {
    Some(relations(
        bytes,
        records,
        *scope.reference_members().values().next()?,
        usize::try_from(scope.byte_offset()).ok()?,
        move |step| {
            let (target, type_guid) = step.scope;
            target == u64::from(scope.record_index)
                && type_guid.is_none_or(|guid| {
                    super::parameter_scope::family::from_type_guid(guid)
                        == Some(scope::DesignFeatureKind::ComponentInsert)
                })
                && step.names_placement()
        },
    ))
}

/// `start` moved by the length of the property count when `shifted`, if the
/// prologue has the form that `shifted` selects and a zero word follows it.
fn insert_fields_start(bytes: &[u8], start: usize, shifted: bool) -> Option<usize> {
    let prologue_end = empty_prologue_end(bytes, start)?;
    let shift = if shifted {
        assembly_features::MARKED_HEAD_SHIFT
    } else {
        0
    };
    let base = start.checked_add(shift)?;
    (prologue_end == base.checked_add(component_identity_shifted::OCCURRENCE_IDENTITY)?
        && View::u32_le_at(bytes, prologue_end)? == 0)
        .then_some(base)
}

fn exact_matrix_insert_scope(
    bytes: &[u8],
    start: usize,
    relation_record_index: u32,
    shifted: bool,
) -> Option<(SketchPlacementMatrix, usize, u64)> {
    let start = insert_fields_start(bytes, start, shifted)?;
    let at = |offset: usize| start.checked_add(offset);
    let transform_at = at(matrix_insert::TRANSFORM)?;
    if bytes.get(at(matrix_insert::ZERO_AFTER_IDENTITY)?..at(matrix_insert::RELATION_REFERENCE)?)?
        != [0; 4]
        || bytes.get(at(matrix_insert::RELATION_REFERENCE)?) != Some(&1)
        || View::u32_le_at(bytes, at(matrix_insert::RELATION_REFERENCE + 1)?)?
            != relation_record_index
        || bytes.get(at(matrix_insert::ZERO_AFTER_RELATION)?..at(matrix_insert::MATRIX_MARKERS)?)?
            != [0; 6]
        || bytes.get(at(matrix_insert::MATRIX_MARKERS)?..at(matrix_insert::TRANSFORM)?)? != [1, 0]
        || fixed_utf16_ascii_eq(
            bytes,
            at(matrix_insert::NULL_GUID)?,
            "00000000-0000-0000-0000-000000000000",
        )? != at(matrix_insert::LEN)?
    {
        return None;
    }
    Some((
        rigid_transform_at(bytes, transform_at)?,
        transform_at,
        View::u64_le_at(bytes, at(matrix_insert::OCCURRENCE_IDENTITY)?)?,
    ))
}

fn exact_identity_insert_scope(
    bytes: &[u8],
    start: usize,
    relation_record_index: u32,
    shifted: bool,
) -> Option<u64> {
    let at = insert_fields_start(bytes, start, shifted)?;
    let field = |offset: usize| at.checked_add(offset);
    if bytes.get(
        field(identity_insert::ZERO_AFTER_IDENTITY)?..field(identity_insert::RELATION_REFERENCE)?,
    )? != [0; 4]
        || bytes.get(field(identity_insert::RELATION_REFERENCE)?) != Some(&1)
        || View::u32_le_at(bytes, field(identity_insert::RELATION_REFERENCE + 1)?)?
            != relation_record_index
        || bytes.get(
            field(identity_insert::ZERO_AFTER_RELATION)?..field(identity_insert::IDENTITY_MARKERS)?,
        )? != [0; 6]
        || bytes
            .get(field(identity_insert::IDENTITY_MARKERS)?..field(identity_insert::NULL_GUID)?)?
            != [1, 1]
        || fixed_utf16_ascii_eq(
            bytes,
            field(identity_insert::NULL_GUID)?,
            "00000000-0000-0000-0000-000000000000",
        )? != field(identity_insert::LEN)?
    {
        return None;
    }
    View::u64_le_at(bytes, field(identity_insert::OCCURRENCE_IDENTITY)?)
}

fn exact_component_insert_identity_scope(
    bytes: &[u8],
    start: usize,
    relation_record_index: u32,
) -> Option<u64> {
    const NULL_GUID: &str = "00000000-0000-0000-0000-000000000000";
    let at = |offset: usize| start.checked_add(offset);
    if empty_prologue_end(bytes, start)? != at(component_identity_scope::OCCURRENCE_IDENTITY)?
        || bytes.get(at(33)?..at(37)?)? != [0; 4]
        || bytes.get(at(37)?) != Some(&1)
        || View::u32_le_at(bytes, at(component_identity_scope::RELATION_RECORD_INDEX)?)?
            != relation_record_index
        || bytes.get(at(42)?..at(48)?)? != [0; 6]
        || bytes.get(
            at(component_identity_scope::IDENTITY_MARKERS)?
                ..at(component_identity_scope::IDENTITY_MARKERS + 2)?,
        )? != [1, 1]
        || View::u32_le_at(bytes, at(component_identity_scope::OPAQUE_CODE_UNIT_COUNT)?)? != 36
    {
        return None;
    }
    let after_opaque_guid = fixed_utf16_ascii_eq(
        bytes,
        at(component_identity_scope::OPAQUE_CODE_UNIT_COUNT)?,
        NULL_GUID,
    )?;
    if after_opaque_guid != at(component_identity_scope::OPAQUE_UTF16_PAYLOAD + 72)? {
        return None;
    }
    View::u64_le_at(bytes, at(component_identity_scope::OCCURRENCE_IDENTITY)?)
}

fn exact_component_insert_identity_scope_shifted(
    bytes: &[u8],
    start: usize,
    relation_record_index: u32,
) -> Option<u64> {
    let at = |offset: usize| start.checked_add(offset);
    if empty_prologue_end(bytes, start)? != at(component_identity_shifted::OCCURRENCE_IDENTITY)?
        || bytes.get(at(29)?..at(33)?)? != [0; 4]
        || bytes.get(at(component_identity_shifted::RELATION_MARKER)?) != Some(&1)
        || View::u32_le_at(
            bytes,
            at(component_identity_shifted::RELATION_RECORD_INDEX)?,
        )? != relation_record_index
        || bytes.get(at(38)?..at(44)?)? != [0; 6]
        || bytes.get(
            at(component_identity_shifted::IDENTITY_MARKERS)?
                ..at(component_identity_shifted::IDENTITY_MARKERS + 2)?,
        )? != [1, 1]
    {
        return None;
    }
    let after_null_guid = fixed_utf16_ascii_eq(
        bytes,
        at(component_identity_shifted::NULL_GUID_CODE_UNIT_COUNT)?,
        NULL_COMPONENT_INSERT_GUID,
    )?;
    if after_null_guid != at(component_identity_shifted::LEN)? {
        return None;
    }
    View::u64_le_at(bytes, at(component_identity_shifted::OCCURRENCE_IDENTITY)?)
}

fn exact_component_insert_scope_414_264_389(
    bytes: &[u8],
    start: usize,
    relation_record_index: u32,
) -> Option<(SketchPlacementMatrix, Option<usize>, u64)> {
    let at = |offset: usize| start.checked_add(offset);
    if empty_prologue_end(bytes, start)? != at(component_identity_scope::OCCURRENCE_IDENTITY)?
        || bytes.get(at(33)?..at(37)?)? != [0; 4]
        || bytes.get(at(component_matrix_414::RELATION_MARKER)?) != Some(&1)
        || View::u32_le_at(bytes, at(component_matrix_414::RELATION_RECORD_INDEX)?)?
            != relation_record_index
        || bytes.get(at(42)?..at(48)?)? != [0; 6]
        || bytes.get(
            at(component_matrix_414::MATRIX_MARKERS)?
                ..at(component_matrix_414::MATRIX_MARKERS + 2)?,
        )? != [1, 0]
    {
        return None;
    }
    let transform_at = at(component_matrix_414::TRANSFORM)?;
    let transform = rigid_transform_at(bytes, transform_at)?;
    let after_null_guid = fixed_utf16_ascii_eq(
        bytes,
        at(component_matrix_414::NULL_GUID_CODE_UNIT_COUNT)?,
        NULL_COMPONENT_INSERT_GUID,
    )?;
    if after_null_guid != at(component_matrix_414::LEN)? {
        return None;
    }
    Some((
        transform,
        Some(transform_at),
        View::u64_le_at(bytes, at(component_matrix_414::OCCURRENCE_IDENTITY)?)?,
    ))
}

fn legacy_component_insert_placements(
    bytes: &[u8],
    carrier_at: usize,
    relation_at: usize,
    carrier_record_index: u32,
    transform: SketchPlacementMatrix,
) -> Vec<(String, usize, Option<usize>)> {
    let Some((class_tag, after_tag)) =
        lp_ascii_filtered_view(bytes, carrier_at, 3..=3, u8::is_ascii_digit)
    else {
        return Vec::new();
    };
    if class_tag != "288"
        || carrier_at.checked_add(7) != Some(after_tag)
        || View::u32_le_at(bytes, after_tag) != Some(carrier_record_index)
    {
        return Vec::new();
    }
    let Some(scan_start) = carrier_at.checked_add(11) else {
        return Vec::new();
    };
    let mut placements = Vec::new();
    for first_at in scan_start..relation_at {
        let Some(role_at) = fixed_guid_end(bytes, first_at) else {
            continue;
        };
        let Some(after_role) = fixed_guid_end(bytes, role_at) else {
            continue;
        };
        let Some(after_role_flags) = after_role.checked_add(14) else {
            continue;
        };
        if bytes.get(after_role..after_role_flags)
            != Some(&[1, 2, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0])
        {
            continue;
        }
        let Some(after_asset_guid) = fixed_guid_end(bytes, after_role_flags) else {
            continue;
        };
        let Some(asset_identity_at) = after_asset_guid.checked_add(1) else {
            continue;
        };
        let Some((asset_identity, after_asset_identity)) =
            lp_utf16_bounded(bytes, asset_identity_at, 37..=256)
        else {
            continue;
        };
        if !asset_identity
            .split_once('_')
            .is_some_and(|(guid, locator)| {
                cadmpeg_f3d_native::bytes::is_guid_relaxed(guid) && locator.starts_with("urn:")
            })
            || bytes.get(after_asset_guid) != Some(&0)
            || bytes.get(after_asset_identity) != Some(&0)
        {
            continue;
        }
        let Some(carrier_transform_at) = after_asset_identity.checked_add(1) else {
            continue;
        };
        let Some(after_transform) = carrier_transform_at.checked_add(16 * 8) else {
            continue;
        };
        let Some(repeated_identity_at) = after_transform.checked_add(4) else {
            continue;
        };
        let Some((repeated_identity, after_repeated_identity)) =
            lp_utf16_bounded(bytes, repeated_identity_at, 37..=256)
        else {
            continue;
        };
        if rigid_transform_at(bytes, carrier_transform_at)
            .is_some_and(|stored| stored.agrees_with(transform))
            && repeated_identity == asset_identity
            && bytes.get(after_transform..repeated_identity_at) == Some(&[0; 4])
            && bytes.get(after_repeated_identity..relation_at)
                == Some(&[0, 1, 3, 0, 0, 0, 0, 0, 0, 0, 0, 0])
        {
            let Some((role, _)) = lp_utf16_bounded(bytes, role_at, 36..=36) else {
                continue;
            };
            let Some(role_offset) = role_at.checked_add(4) else {
                continue;
            };
            placements.push((role, role_offset, Some(carrier_transform_at)));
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
    if scope.kind() != scope::DesignFeatureKind::CopyPaste {
        return Ok(None);
    }
    let parsed = (|| {
        let stream = native_stream(&scope.id)?;
        let mut members = scope.reference_members().values().copied();
        let (Some(relation_record_index), None) = (members.next(), members.next()) else {
            return None;
        };
        let prefix = scope_prefix(bytes, scope, relation_record_index)?;
        let source_transform = prefix.source_transform?;
        let copied_transform = prefix.target_transform?;
        let relation = exactly_one(relations(
            bytes,
            records,
            relation_record_index,
            usize::try_from(scope.byte_offset()).ok()?,
            |step| {
                step.is_settled()
                    && step.scope.0 == u64::from(scope.record_index)
                    && step.names_placement()
            },
        ))?;
        let copied_occurrence_record_index = u32::try_from(relation.step.carrier.0).ok()?;
        let copied = exactly_one(occurrences.iter().filter(|occurrence| {
            native_stream(&occurrence.id) == Some(stream)
                && occurrence.record_index == copied_occurrence_record_index
                && occurrence.byte_offset() < u64_from_index(relation.at)
                && occurrence.stands_at(copied_transform)
        }))?;
        let older = || {
            occurrences.iter().filter(|occurrence| {
                native_stream(&occurrence.id) == Some(stream)
                    && occurrence.byte_offset() < copied.byte_offset()
                    && occurrence
                        .component_guid
                        .as_str()
                        .eq_ignore_ascii_case(copied.component_guid.as_str())
            })
        };
        let mut at_source = older()
            .filter(|occurrence| occurrence.stands_at(source_transform))
            .peekable();
        let source = if at_source.peek().is_some() {
            exactly_one(at_source)
        } else {
            exactly_one(older().filter(|occurrence| occurrence.transform().is_none()))
        }?;
        Some(Ok(DesignCopyPasteComponentOperation {
            relation_record_index,
            source_occurrence_record_index: source.record_index,
            copied_occurrence_record_index,
            component_guid: copied.component_guid.clone(),
            source_occurrence_guid: source.occurrence_guid.clone(),
            copied_occurrence_guid: copied.occurrence_guid.clone(),
            source_transform,
            source_transform_offset: prefix.source_matrix_at.map(u64_from_index),
            copied_transform,
            copied_transform_offset: prefix.target_matrix_at.map(u64_from_index),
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
    let Some(seed) = exactly_one(occurrences.iter().filter(|occurrence| {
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
    })) else {
        return Ok(());
    };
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
    exactly_one(occurrences.iter().filter(|occurrence| {
        native_stream(&occurrence.id) == Some(stream)
            && occurrence.transform().map(|frame| frame.offset) == Some(frame.transform.offset)
            && occurrence.occurrence_ordinal() == ordinal
    }))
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
