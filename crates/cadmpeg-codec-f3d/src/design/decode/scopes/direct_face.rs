// SPDX-License-Identifier: Apache-2.0
//! Exact direct-face, move and scale operation scopes.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::u64_from_index;
use cadmpeg_f3d_native::bytes::{empty_prologue_end, marked_references, Utf16Controls};

use super::parameter_scope::{parameter_scope_payload_length, payload_prologue};
use super::point_data::exact_point_data_construction;
use super::shared_frames::exact_fixed_scalar;
use super::shared_frames::marked_record_reference;
use super::shared_frames::rigid_transform_at;
use super::thicken_shell::exact_shell_wall_slots;
use crate::design::decode::parameters::PARAMETER_OWNER_TYPE_GUID;
use crate::design::design_feature_family;
use crate::design::DesignFeatureFamily;
use crate::layout::indexed_design_record_header as indexed_header;
use crate::layout::modify_marker_zero_prologue as modify_zero;
use crate::layout::move_face_marker_one_prologue as face_one;
use crate::layout::move_face_marker_zero_prologue as face_zero;
use crate::layout::move_face_typed_marker_one_prologue as typed_face_one;
use crate::layout::move_face_typed_marker_zero_prologue as typed_face_zero;
use crate::layout::move_marked_transform_prologue as marked_move;
use crate::layout::move_marker_one_transform_prologue as extended_move;
use crate::layout::move_scope_matrix_prologue as scope_matrix;
use crate::layout::move_transform_frame_253 as move_frame;
use crate::layout::move_transform_frame_254 as move_frame_254;
use crate::layout::move_transform_frame_273 as move_frame_273;
use crate::layout::move_transform_frame_274 as move_frame_274;
use crate::layout::move_transform_frame_283 as move_frame_283;
use crate::layout::move_transform_frame_284 as move_frame_284;
use crate::layout::move_transform_frame_293 as move_frame_293;
use crate::layout::move_transform_omitted_matrix_frame_125 as omitted_move_125;
use crate::layout::move_transform_omitted_matrix_frame_126 as omitted_move_126;
use crate::layout::move_transform_omitted_matrix_frame_128 as omitted_move_128;
use crate::layout::move_transform_v3_frame_256 as move_v3_frame_256;
use crate::layout::move_transform_v3_frame_276 as move_v3_frame_276;
use crate::layout::move_transform_v3_frame_286 as move_v3_frame_286;
use crate::layout::move_transform_v3_frame_296 as move_v3_frame_296;
use crate::layout::rigid_transform_leading_prefix as leading_move;
use crate::layout::scale_counted_group_head as scale_counted;
use crate::layout::scale_counted_group_suffix as scale_counted_suffix;
use crate::layout::scale_matrix_marker_zero_prologue as scale_matrix_zero;
use crate::layout::scale_owner_marker_one_head as scale_head_one;
use crate::layout::scale_owner_marker_zero_head as scale_head_zero;
use crate::layout::scale_owner_uniform_block as scale_uniform_block;
use crate::metastream::IndexedRecordOffsets;
use cadmpeg_core::decode::View;
use cadmpeg_f3d_native::bytes::lp_ascii_filtered_view;
use cadmpeg_f3d_native::bytes::{take_matrix_rows, take_reference, Reference};
use cadmpeg_f3d_native::ids::native_stream;
use cadmpeg_f3d_native::records::entity_header::SegmentType;
use cadmpeg_f3d_native::records::feature::body_ops::{DesignScaleFactors, DesignScaleOperation};
use cadmpeg_f3d_native::records::feature::direct_face;
use cadmpeg_f3d_native::records::feature::direct_face::DesignDirectFaceOperation;
use cadmpeg_f3d_native::records::feature::direct_face::DesignModifyOperation;
use cadmpeg_f3d_native::records::feature::direct_face::DesignMoveOperation;
use cadmpeg_f3d_native::records::feature::scope;
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
use cadmpeg_f3d_native::records::feature::work_geometry::POINT_DATA_TYPE_GUID;
use cadmpeg_f3d_native::records::identity::Located;
use cadmpeg_f3d_native::records::parameters::{DesignParameter, DesignParameterOwner};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::PositiveReal;
use std::collections::HashMap;

const RIGID_TRANSFORM_TYPE_GUID: &str = "84E6245F-1CDC-4FB8-8048-163A85FAD3F0";
const RIGID_TRANSFORM_TYPE_VERSION: u32 = 2;
const CONSTRUCTION_OPERAND_GROUP_TYPE_GUID: &str = "2CA5A1CD-C99B-4C9B-91AF-57989148E841";
const RIGID_TRANSFORM_TYPE_VERSION_3: u32 = 3;

/// The distance record of an `OffsetFaces` scope, named by the marked
/// distance reference of its prologue, or `None` when the prologue is not a
/// known form.
///
/// The 253- and 264-byte token-independent forms are identified by length.
/// The other forms are identified by their prologue and by the offset of the
/// ordered-reference count, because their scope tail can be 77 or 78 bytes.
/// A marker-one prologue stores `1` at offset 20 and a u32 zero at 21, so its
/// fields start four bytes later than those of a marker-zero prologue.
fn offset_faces_distance_record(
    bytes: &[u8],
    scope: &DesignParameterScope,
    start: usize,
) -> Option<u32> {
    let members = scope.reference_members();
    if members.len() < 3 {
        return None;
    }
    let mut ordered = members.values().copied();
    let first = ordered.next()?;
    let second = ordered.next()?;
    let last = ordered.next_back()?;
    if matches!(
        (parameter_scope_payload_length(scope), members.len()),
        (Some(264), 4) | (Some(253), 3)
    ) && bytes.get(start.checked_add(25)?) == Some(&1)
    {
        let distance = marked_record_reference(bytes, start.checked_add(25)?)?;
        if distance == last {
            return Some(distance);
        }
    }
    let count_offset = usize::try_from(scope.reference_count_offset())
        .ok()?
        .checked_sub(start)?;
    let distance_marker = match (bytes.get(start.checked_add(20)?)?, count_offset) {
        (1, 130 | 210) if View::u32_le_at(bytes, start.checked_add(21)?) == Some(0) => 25,
        (0, 126 | 206) => 21,
        _ => return None,
    };
    let mut cursor = start.checked_add(distance_marker)?;
    let (distance, _) = take_reference(bytes, &mut cursor)?.into_local()?;
    let distance = u32::try_from(distance).ok()?;
    if View::u32_le_at(bytes, cursor)? != 1 {
        return None;
    }
    cursor = cursor.checked_add(4)?;
    let (group, _) = take_reference(bytes, &mut cursor)?.into_local()?;
    let group = u32::try_from(group).ok()?;
    if cursor.checked_sub(start)?.checked_add(79)? != count_offset {
        return None;
    }
    ((group == first && distance == last) || (distance == first && group == second))
        .then_some(distance)
}

pub(crate) fn offset_faces_distance_reference_matches(
    scope: &DesignParameterScope,
    distance_record_index: u32,
    is_face_group: impl Fn(u32) -> bool,
) -> bool {
    let members = scope.reference_members();
    let mut ordered = members.values().copied();
    match (ordered.next(), ordered.next(), ordered.next_back()) {
        (Some(first), Some(second), Some(last)) => {
            last == distance_record_index
                || (first == distance_record_index && is_face_group(second))
        }
        _ => false,
    }
}

pub(super) fn exact_direct_face_operation(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    scope: &DesignParameterScope,
) -> Option<DesignDirectFaceOperation> {
    let start = usize::try_from(scope.byte_offset()).ok()?;
    match design_feature_family(&scope.kind())? {
        DesignFeatureFamily::OffsetFaces => {
            let distance_record_index = offset_faces_distance_record(bytes, scope, start)?;
            let scalar = exact_fixed_scalar(bytes, records, distance_record_index)?;
            Some(DesignDirectFaceOperation::OffsetFaces(
                direct_face::DesignOffsetFacesOperation {
                    distance: scalar.value,
                    distance_record_index,
                    distance_offset: scalar.value_offset,
                },
            ))
        }
        DesignFeatureFamily::Shell => exact_shell_wall_slots(bytes, records, scope),
        _ => None,
    }
}

pub(super) fn exact_move_operation(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    scope: &DesignParameterScope,
    class_types: &HashMap<u32, &SegmentType>,
) -> Option<DesignMoveOperation> {
    if design_feature_family(&scope.kind()) != Some(DesignFeatureFamily::Move) {
        return None;
    }
    marked_move_transform(bytes, records, scope, class_types)
        .or_else(|| scope_matrix_transform(bytes, scope))
        .or_else(|| {
            unique_move_transform(
                bytes,
                records,
                scope.reference_members().values(),
                class_types,
            )
        })
}

/// The motion of a `Move` scope that stores its matrix before the reference to
/// its body group.
fn scope_matrix_transform(
    bytes: &[u8],
    scope: &DesignParameterScope,
) -> Option<DesignMoveOperation> {
    let start = usize::try_from(scope.byte_offset()).ok()?;
    let table_at = usize::try_from(scope.reference_count_offset()).ok()?;
    let at = |offset: usize| start.checked_add(offset);
    if bytes.get(at(scope_matrix::ZERO_RUN)?..at(scope_matrix::MARKER)?)? != [0; 9]
        || bytes.get(at(scope_matrix::MARKER)?) != Some(&scope_matrix::MARKER_VALUE)
        || View::u32_le_at(bytes, at(scope_matrix::ZERO_WORD)?)
            != Some(scope_matrix::ZERO_WORD_VALUE)
        || View::u32_le_at(bytes, at(scope_matrix::GROUP_COUNT)?)
            != Some(scope_matrix::GROUP_COUNT_VALUE)
    {
        return None;
    }
    let group_at = at(scope_matrix::GROUP_REFERENCE)?;
    let group = marked_record_reference(bytes, group_at)?;
    let (guid, guid_end) = cadmpeg_f3d_native::bytes::lp_utf16_bounded_view(
        bytes,
        at(scope_matrix::LEN)?,
        36..=36,
        Utf16Controls::Allow,
    )?;
    let closing = bytes.get(guid_end..table_at)?;
    if !guid.eq_str("00000000-0000-0000-0000-000000000000")
        || !matches!(closing, [0] | [0, 0, 0])
        || scope.reference_members().values().next() != Some(&group)
    {
        return None;
    }
    let matrix_at = at(scope_matrix::MATRIX)?;
    Some(DesignMoveOperation {
        transform: rigid_transform_at(bytes, matrix_at)?,
        transform_offset: u64_from_index(matrix_at),
        transform_record_index: scope.record_index,
        scope_body_group: Some(Located {
            value: group,
            offset: u64_from_index(group_at.checked_add(1)?),
        }),
        ..DesignMoveOperation::default()
    })
}

fn scope_matrix_links_hold(
    scope: &DesignParameterScope,
    operation: &DesignMoveOperation,
    group: Located<u32>,
) -> bool {
    let at = |field: usize| scope.byte_offset().checked_add(u64_from_index(field));
    scope.kind() == scope::DesignFeatureKind::Move
        && operation.transform_record_index == scope.record_index
        && at(scope_matrix::MATRIX) == Some(operation.transform_offset)
        && at(scope_matrix::GROUP_REFERENCE + 1) == Some(group.offset)
        && scope.reference_members().values().next() == Some(&group.value)
        && operation.transform_reference_offset.is_none()
        && operation.prefix.is_none()
        && operation.face_group.is_none()
}

pub(super) fn exact_align_operation(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    envelope: &cadmpeg_f3d_native::records::feature::align::DesignAlignEnvelope,
    class_types: &HashMap<u32, &SegmentType>,
) -> Option<DesignMoveOperation> {
    let (version, mut operation) = marked_transform(
        bytes,
        records,
        envelope.first_reference.value,
        false,
        class_types,
    )?;
    if operation.form != direct_face::DesignMoveForm::Form4 || version.is_none() {
        return None;
    }
    operation.transform_reference_offset = Some(envelope.first_reference.offset.checked_sub(1)?);
    Some(operation)
}

fn marked_move_transform(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    scope: &DesignParameterScope,
    class_types: &HashMap<u32, &SegmentType>,
) -> Option<DesignMoveOperation> {
    let start = usize::try_from(scope.byte_offset()).ok()?;
    let transform_at = empty_prologue_end(bytes, start)?;
    let mut cursor = transform_at;
    let (transform, _) = take_reference(bytes, &mut cursor)?.into_local()?;
    let transform_record_index = u32::try_from(transform).ok()?;
    if View::u32_le_at(bytes, cursor)? != 1 {
        return None;
    }
    cursor = cursor.checked_add(4)?;
    let (group, _) = take_reference(bytes, &mut cursor)?.into_local()?;
    let group_record_index = u32::try_from(group).ok()?;
    let first = *scope.reference_members().values().next()?;
    if group_record_index == transform_record_index
        || !(first == group_record_index || first == transform_record_index)
        || !scope.names_record(group_record_index)
        || !scope.names_record(transform_record_index)
    {
        return None;
    }
    let (_, mut operation) =
        marked_transform(bytes, records, transform_record_index, true, class_types)?;
    operation.transform_reference_offset = Some(u64_from_index(transform_at));
    Some(operation)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum MoveFaceReferenceSpelling {
    /// Eleven-byte marked same-segment references.
    Plain,
    /// 51-byte inline-typed local references.
    Typed,
}

struct MoveFacePrologueForm {
    marker: u8,
    zero_word: Option<usize>,
    reference_count: usize,
    transform_flag: usize,
    transform_reference: usize,
    reference_flag: usize,
    group_reference: usize,
    spelling: MoveFaceReferenceSpelling,
}

const MOVE_FACE_PROLOGUE_FORMS: [MoveFacePrologueForm; 4] = [
    MoveFacePrologueForm {
        marker: face_zero::MARKER_VALUE,
        zero_word: None,
        reference_count: face_zero::REFERENCE_COUNT,
        transform_flag: face_zero::TRANSFORM_FLAG,
        transform_reference: face_zero::TRANSFORM_REFERENCE,
        reference_flag: face_zero::REFERENCE_FLAG,
        group_reference: face_zero::GROUP_REFERENCE,
        spelling: MoveFaceReferenceSpelling::Plain,
    },
    MoveFacePrologueForm {
        marker: face_one::MARKER_VALUE,
        zero_word: Some(face_one::ZERO_WORD),
        reference_count: face_one::REFERENCE_COUNT,
        transform_flag: face_one::TRANSFORM_FLAG,
        transform_reference: face_one::TRANSFORM_REFERENCE,
        reference_flag: face_one::REFERENCE_FLAG,
        group_reference: face_one::GROUP_REFERENCE,
        spelling: MoveFaceReferenceSpelling::Plain,
    },
    MoveFacePrologueForm {
        marker: typed_face_zero::MARKER_VALUE,
        zero_word: None,
        reference_count: typed_face_zero::REFERENCE_COUNT,
        transform_flag: typed_face_zero::TRANSFORM_FLAG,
        transform_reference: typed_face_zero::TRANSFORM_REFERENCE,
        reference_flag: typed_face_zero::REFERENCE_FLAG,
        group_reference: typed_face_zero::GROUP_REFERENCE,
        spelling: MoveFaceReferenceSpelling::Typed,
    },
    MoveFacePrologueForm {
        marker: typed_face_one::MARKER_VALUE,
        zero_word: Some(typed_face_one::ZERO_WORD),
        reference_count: typed_face_one::REFERENCE_COUNT,
        transform_flag: typed_face_one::TRANSFORM_FLAG,
        transform_reference: typed_face_one::TRANSFORM_REFERENCE,
        reference_flag: typed_face_one::REFERENCE_FLAG,
        group_reference: typed_face_one::GROUP_REFERENCE,
        spelling: MoveFaceReferenceSpelling::Typed,
    },
];

fn move_face_prologue_form(count_offset: u64) -> Option<&'static MoveFacePrologueForm> {
    MOVE_FACE_PROLOGUE_FORMS
        .iter()
        .find(|form| u64_from_index(form.reference_count) == count_offset)
}

impl MoveFaceReferenceSpelling {
    fn record_reference(self, bytes: &[u8], at: usize, guid: &str) -> Option<u32> {
        match self {
            Self::Plain => marked_record_reference(bytes, at),
            Self::Typed => cadmpeg_f3d_native::bytes::typed_local_reference(bytes, at)
                .filter(|(_, stored)| stored.eq_ignore_ascii_case(guid))
                .map(|(target, _)| target),
        }
    }
}

fn move_face_operand_markers(
    bytes: &[u8],
    scope: &DesignParameterScope,
    start: usize,
) -> Option<(usize, usize, MoveFaceReferenceSpelling)> {
    let count_offset = scope
        .reference_count_offset()
        .checked_sub(u64_from_index(start))?;
    let form = move_face_prologue_form(count_offset)?;
    let bytes = bytes.get(start..)?;
    (*bytes.get(face_zero::MARKER)? == form.marker
        && form
            .zero_word
            .is_none_or(|at| View::u32_le_at(bytes, at) == Some(0))
        && bytes.get(form.transform_flag) == Some(&1)
        && View::u32_le_at(bytes, form.reference_flag) == Some(1))
    .then_some((
        form.transform_reference,
        form.group_reference,
        form.spelling,
    ))
}

const PASSED_OVER_FRAME: &str = "another readable frame of the same index";

pub(super) fn exact_move_face_operation(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    scope: &DesignParameterScope,
    class_types: &HashMap<u32, &SegmentType>,
    losses: &mut Vec<LossNote>,
) -> Option<DesignMoveOperation> {
    if scope.kind() != scope::DesignFeatureKind::MoveFace {
        return None;
    }
    let start = usize::try_from(scope.byte_offset()).ok()?;
    let (transform_marker, group_marker, spelling) =
        move_face_operand_markers(bytes, scope, start)?;
    let transform_at = start.checked_add(transform_marker)?;
    let transform = spelling.record_reference(bytes, transform_at, RIGID_TRANSFORM_TYPE_GUID)?;
    let mut conflicting_registration = None;
    let mut unread_registration = None;
    let mut seen_readable = false;
    let mut passed_over = false;
    let readable = transform_frames(bytes, records, transform, false, class_types).filter_map(
        |TransformFrame {
             class,
             registration,
             reading,
         }| {
            let version = rigid_transform_version(registration);
            let registered = registration.map(|row| (class, row));
            if registered.is_some() && version.is_none() {
                conflicting_registration = registered;
                return None;
            }
            if reading.is_none() && version == Some(RIGID_TRANSFORM_TYPE_VERSION_3) {
                unread_registration = registered;
            }
            let (operation, breaks) = reading?;
            passed_over |= seen_readable;
            seen_readable = true;
            let rank = match version {
                Some(RIGID_TRANSFORM_TYPE_VERSION) => 0,
                Some(_) => {
                    if breaks.is_empty() {
                        1
                    } else {
                        2
                    }
                }
                None => 3,
            };
            Some((rank, (version, operation, breaks)))
        },
    );
    let chosen = lowest_ranked(readable);
    if chosen.is_empty() {
        if let Some((tag, row)) = conflicting_registration {
            losses.push(crate::loss::F3dLossCode::FeatureMoveFaceTypeConflict.note(format!(
                "MoveFace scope {} retains transform record {transform} natively after conflicting class registration {tag}: {} version {} (DR-401).",
                scope.id, row.type_guid.as_str(), row.version
            )));
        } else if let Some((tag, row)) = unread_registration {
            losses.push(crate::loss::F3dLossCode::FeatureMoveFaceTypeConflict.note(format!(
                "MoveFace scope {} retains transform record {transform} natively: its frame with class registration {tag}, {} version {}, has no readable rigid-transform grammar (DR-401).",
                scope.id, row.type_guid.as_str(), row.version
            )));
        }
        return None;
    }
    let [(version, mut operation, breaks)] = chosen.try_into().ok()?;
    if version.is_none() {
        losses.push(crate::loss::F3dLossCode::FeatureMoveFaceTypeAssumed.note(format!(
            "MoveFace scope {} reads marked transform record {transform} by its frame with unavailable type registration (DR-401).",
            scope.id
        )));
    }
    let mut breaks = if version.is_some() {
        breaks
    } else {
        Vec::new()
    };
    if passed_over {
        breaks.push(PASSED_OVER_FRAME.to_owned());
    }
    if !breaks.is_empty() {
        losses.push(crate::loss::F3dLossCode::FeatureMoveTransformAssumed.note(format!(
            "MoveFace scope {} keeps the rigid matrix of its marked transform record {transform}, which has {} (DR-306).",
            scope.id,
            breaks.join(" and ")
        )));
    }
    operation.transform_reference_offset = Some(u64_from_index(transform_at));
    operation.face_group = start.checked_add(group_marker).and_then(|at| {
        Some(cadmpeg_f3d_native::records::identity::Located {
            value: spelling.record_reference(bytes, at, CONSTRUCTION_OPERAND_GROUP_TYPE_GUID)?,
            offset: u64_from_index(at.checked_add(1)?),
        })
    });
    let prefix_fields = bytes
        .get(start.checked_add(face_zero::PREFIX_FIELDS)?..start.checked_add(face_zero::MARKER)?)?;
    if prefix_fields != [0; 9] {
        losses.push(crate::loss::F3dLossCode::FeatureMoveFacePrologueAssumed.note(format!(
            "MoveFace scope {} keeps its marked transform while prefix fields {:?} are assumed to leave motion unchanged (DR-401).",
            scope.id, prefix_fields
        )));
    }
    Some(operation)
}

struct TransformFrame<'a> {
    class: u32,
    registration: Option<&'a SegmentType>,
    reading: Option<(DesignMoveOperation, Vec<String>)>,
}

fn transform_frames<'a>(
    bytes: &'a [u8],
    records: &'a IndexedRecordOffsets,
    record_index: u32,
    allow_partial_form_two: bool,
    class_types: &'a HashMap<u32, &'a SegmentType>,
) -> impl Iterator<Item = TransformFrame<'a>> + 'a {
    records
        .frames(record_index)
        .filter_map(move |(start, paired)| {
            let (tag, _) = lp_ascii_filtered_view(bytes, start, 3..=3, u8::is_ascii_digit)?;
            let class = tag.parse().ok()?;
            let registration = class_types.get(&class).copied();
            let reading =
                move_transform_at(bytes, start, paired, record_index, allow_partial_form_two).map(
                    |operation| {
                        let breaks = rigid_transform_rule_breaks(
                            start,
                            paired,
                            operation.form,
                            rigid_transform_version(registration),
                        );
                        (operation, breaks)
                    },
                );
            Some(TransformFrame {
                class,
                registration,
                reading,
            })
        })
}

fn lowest_ranked<T>(ranked: impl Iterator<Item = (u8, T)>) -> Vec<T> {
    let mut lowest = u8::MAX;
    let mut items = Vec::new();
    for (rank, item) in ranked {
        if rank < lowest {
            items.clear();
            lowest = rank;
        }
        if rank == lowest {
            items.push(item);
        }
    }
    items
}

fn marked_transform(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    record_index: u32,
    allow_partial_form_two: bool,
    class_types: &HashMap<u32, &SegmentType>,
) -> Option<(Option<u32>, DesignMoveOperation)> {
    let [chosen] = lowest_ranked(
        transform_frames(
            bytes,
            records,
            record_index,
            allow_partial_form_two,
            class_types,
        )
        .filter_map(|frame| {
            let (operation, breaks) = frame.reading?;
            let version = rigid_transform_version(frame.registration);
            let rank = if version.is_none() {
                2
            } else {
                u8::from(!breaks.is_empty())
            };
            Some((rank, (version, operation)))
        }),
    )
    .try_into()
    .ok()?;
    Some(chosen)
}

fn move_transform_at(
    bytes: &[u8],
    start: usize,
    paired: usize,
    record_index: u32,
    allow_partial_form_two: bool,
) -> Option<DesignMoveOperation> {
    use direct_face::{DesignMoveLeading, DesignMovePrefix, DesignMoveReference};

    let frame = View::over_retained(bytes).child(start, paired)?;
    let bytes = frame.window();
    if bytes.get(indexed_header::LEN..leading_move::SCALAR) != Some(&[0; 10]) {
        return None;
    }
    let scalar =
        cadmpeg_ir::scalar::FiniteReal::new(View::f64_le_at(bytes, leading_move::SCALAR)?)?;
    let mut cursor = leading_move::LEN;
    let mut references = std::array::from_fn::<_, 6, _>(|_| DesignMoveReference::Null);
    let mut codes = [0; 2];
    for (ordinal, reference) in references.iter_mut().enumerate() {
        if ordinal == 5 {
            codes[0] = View::u32_le_at(bytes, cursor)?;
            cursor = cursor.checked_add(4)?;
        }
        *reference = match take_reference(bytes, &mut cursor)? {
            Reference::Null => DesignMoveReference::Null,
            Reference::Local {
                target,
                inline_type_guid,
            } => {
                let record_index = u32::try_from(target).ok()?;
                match inline_type_guid {
                    None => DesignMoveReference::Local { record_index },
                    Some(type_guid) => DesignMoveReference::Typed {
                        record_index,
                        type_guid: type_guid.to_owned(),
                    },
                }
            }
            _ => return None,
        };
    }
    codes[1] = View::u32_le_at(bytes, cursor)?;
    cursor = cursor.checked_add(4)?;
    let form_at = cursor;
    let form = direct_face::DesignMoveForm::try_from(View::u32_le_at(bytes, cursor)?).ok()?;
    let [first, second, third, fourth, fifth, sixth] = references;
    let leading = (form == direct_face::DesignMoveForm::Form4
        || scalar.get() != 0.0
        || [&first, &second]
            .iter()
            .any(|reference| !matches!(reference, DesignMoveReference::Null)))
    .then_some(DesignMoveLeading {
        scalar,
        references: [first, second],
    });
    let mut prefix = DesignMovePrefix {
        references: [third, fourth, fifth, sixth],
        codes,
        matrix_omitted: false,
        leading,
    };
    if form == direct_face::DesignMoveForm::Form2
        && !prefix.full_references()
        && !allow_partial_form_two
    {
        return None;
    }
    cursor = cursor.checked_add(4)?;
    prefix.matrix_omitted = match bytes.get(cursor)? {
        0 => false,
        1 => true,
        _ => return None,
    };
    let transform_at = cursor.checked_add(1)?;
    if prefix.matrix_omitted
        && (!matches!(
            form,
            direct_face::DesignMoveForm::Form4 | direct_face::DesignMoveForm::Form5
        ) || form == direct_face::DesignMoveForm::Form5
            && (prefix.codes != [0; 2]
                || prefix.leading.is_some()
                || prefix
                    .references
                    .iter()
                    .any(|reference| !matches!(reference, DesignMoveReference::Null)))
            || !matches!(
                frame
                    .window()
                    .len()
                    .checked_sub(form_at.checked_sub(move_frame::FORM)?)?,
                omitted_move_125::LEN | omitted_move_126::LEN | omitted_move_128::LEN
            ))
    {
        return None;
    }
    let mut view = frame;
    view.seek(start.checked_add(transform_at)?)?;
    let transform = if prefix.matrix_omitted {
        cadmpeg_f3d_native::records::sketch_placement::SketchPlacementMatrix::IDENTITY
    } else {
        take_matrix_rows(&mut view)?.try_into().ok()?
    };
    let prefix = (prefix
        .references
        .iter()
        .any(|reference| !matches!(reference, DesignMoveReference::Null))
        || prefix.codes != [0; 2]
        || form == direct_face::DesignMoveForm::Form2
        || prefix.matrix_omitted
        || prefix.leading.is_some())
    .then_some(prefix);
    Some(DesignMoveOperation {
        transform,
        transform_offset: u64_from_index(start.checked_add(transform_at)?),
        transform_record_index: record_index,
        form,
        form_offset: u64_from_index(start.checked_add(form_at)?),
        transform_reference_offset: None,
        prefix,
        ..DesignMoveOperation::default()
    })
}

/// The loss of each wall of a `Shell` whose scalar record states no thickness.
pub(super) fn shell_thickness_losses(
    scope: &DesignParameterScope,
    operation: &direct_face::DesignShellOperation,
) -> Vec<LossNote> {
    let inside = (operation.thickness, operation.thickness_record_index);
    let outside = operation
        .outside
        .as_ref()
        .map(|wall| (wall.thickness, wall.thickness_record_index));
    [Some(inside), outside]
        .into_iter()
        .flatten()
        .filter(|(thickness, _)| thickness.is_none())
        .map(|(_, record)| {
            crate::loss::F3dLossCode::FeatureShellThicknessUnresolved.note(format!(
                "Shell {} retains scalar reference {record} as its unresolved wall thickness because its definition is missing, ambiguous or outside the scalar grammar.",
                scope.id
            ))
        })
        .collect()
}

pub(super) fn shell_auxiliary_references_loss(
    scope: &DesignParameterScope,
    operation: &direct_face::DesignShellOperation,
) -> Option<LossNote> {
    (!operation.auxiliary_references.is_empty()).then(|| {
        crate::loss::F3dLossCode::FeatureShellAuxiliaryReferencesNative.note(format!(
            "Shell scope {} projects from its wall slot and face group; its auxiliary references {:?} have no neutral form.",
            scope.id, operation.auxiliary_references
        ))
    })
}

pub(super) fn move_transform_references_loss(
    scope: &DesignParameterScope,
    operation: &DesignMoveOperation,
) -> Option<LossNote> {
    (operation.form == direct_face::DesignMoveForm::Form2
        && operation.prefix.as_ref().is_none_or(direct_face::DesignMovePrefix::full_references)).then(|| {
        crate::loss::F3dLossCode::FeatureMoveTransformReferencesAssumed.note(format!(
            "{} scope {} takes the rigid matrix of its form-2 transform record {}; the four references of the record are assumed to leave that motion unchanged (DR-375).",
            scope.kind().as_str(),
            scope.id,
            operation.transform_record_index
        ))
    })
}

pub(super) fn move_transform_prefix_losses(
    scope: &DesignParameterScope,
    operation: &DesignMoveOperation,
) -> Vec<LossNote> {
    let prefix_assumed = operation.prefix.as_ref().is_some_and(|prefix| {
        operation.form == direct_face::DesignMoveForm::Form2 && !prefix.full_references()
            || prefix.leading.as_ref().is_some_and(|leading| {
                leading.scalar.get() != 0.0
                    || leading.references.iter().any(|reference| {
                        !matches!(reference, direct_face::DesignMoveReference::Null)
                    })
            })
            || prefix.codes != [0; 2] && !translation_direction_flag(scope, operation)
            || prefix
                .references
                .iter()
                .any(|reference| !matches!(reference, direct_face::DesignMoveReference::Null))
                && (!prefix.full_references()
                    || operation.form != direct_face::DesignMoveForm::Form2)
    });
    [
        operation.prefix.as_ref().is_some_and(|prefix| prefix.matrix_omitted).then_some(crate::loss::F3dLossCode::FeatureMoveTransformIdentityAssumed),
        matches!(operation.form, direct_face::DesignMoveForm::Form4 | direct_face::DesignMoveForm::Form6).then_some(crate::loss::F3dLossCode::FeatureMoveTransformModeAssumed),
        prefix_assumed.then_some(crate::loss::F3dLossCode::FeatureMoveTransformPrefixAssumed),
    ].into_iter().flatten().map(|code| {
        if code == crate::loss::F3dLossCode::FeatureMoveTransformIdentityAssumed {
            return code.note(format!("{} scope {} takes identity motion from the omitted-matrix marker of transform record {} (DR-306).", scope.kind().as_str(), scope.id, operation.transform_record_index));
        }
        code.note(format!(
        "{} scope {} applies the rigid matrix of form {} in transform record {}; its prefix references and codes {:?} are assumed to leave that motion unchanged (DR-306).",
        scope.kind().as_str(), scope.id, u32::from(operation.form), operation.transform_record_index, operation.prefix
    )) }).collect()
}

fn translation_direction_flag(
    scope: &DesignParameterScope,
    operation: &DesignMoveOperation,
) -> bool {
    design_feature_family(&scope.kind()) == Some(DesignFeatureFamily::Move)
        && operation.form == direct_face::DesignMoveForm::Form0
        && operation
            .prefix
            .as_ref()
            .is_some_and(|prefix| prefix.codes == [0, 1])
}

/// The one version-2 rigid-transform frame among `record_indices` that keeps
/// every rigid-transform rule.
fn unique_move_transform<'a>(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    record_indices: impl IntoIterator<Item = &'a u32>,
    class_types: &HashMap<u32, &SegmentType>,
) -> Option<DesignMoveOperation> {
    let mut candidates = record_indices.into_iter().flat_map(|record_index| {
        transform_frames(bytes, records, *record_index, false, class_types).filter_map(|frame| {
            let (operation, breaks) = frame.reading?;
            (breaks.is_empty()
                && rigid_transform_version(frame.registration)
                    == Some(RIGID_TRANSFORM_TYPE_VERSION))
            .then_some(operation)
        })
    });
    let candidate = candidates.next()?;
    candidates.next().is_none().then_some(candidate)
}

fn rigid_transform_version(registration: Option<&SegmentType>) -> Option<u32> {
    registration
        .filter(|row| row.is_type(RIGID_TRANSFORM_TYPE_GUID))
        .map(|row| row.version)
        .filter(|version| {
            matches!(
                *version,
                RIGID_TRANSFORM_TYPE_VERSION | RIGID_TRANSFORM_TYPE_VERSION_3
            )
        })
}

fn rigid_transform_rule_breaks(
    start: usize,
    paired: usize,
    form: direct_face::DesignMoveForm,
    version: Option<u32>,
) -> Vec<String> {
    let mut breaks = Vec::new();
    if version.is_none() {
        breaks.push(format!(
            "a class type other than {RIGID_TRANSFORM_TYPE_GUID} version {RIGID_TRANSFORM_TYPE_VERSION} or {RIGID_TRANSFORM_TYPE_VERSION_3}"
        ));
    }
    let Some(frame_length) = paired.checked_sub(start) else {
        breaks.push("a paired header before its primary header".to_owned());
        return breaks;
    };
    let version_3 = version == Some(RIGID_TRANSFORM_TYPE_VERSION_3);
    let length_form = match frame_length {
        move_v3_frame_256::LEN | omitted_move_128::LEN if version_3 => {
            direct_face::DesignMoveForm::Form5
        }
        move_v3_frame_276::LEN if version_3 => direct_face::DesignMoveForm::Form1,
        move_v3_frame_286::LEN if version_3 => direct_face::DesignMoveForm::Form0,
        move_v3_frame_296::LEN if version_3 => direct_face::DesignMoveForm::Form2,
        move_frame::LEN | move_frame_254::LEN if !version_3 => direct_face::DesignMoveForm::Form5,
        move_frame_273::LEN | move_frame_274::LEN if !version_3 => {
            direct_face::DesignMoveForm::Form1
        }
        move_frame_283::LEN | move_frame_284::LEN if !version_3 => {
            direct_face::DesignMoveForm::Form0
        }
        move_frame_293::LEN if !version_3 => direct_face::DesignMoveForm::Form2,
        _ => {
            breaks.push(format!("a {frame_length}-byte frame"));
            return breaks;
        }
    };
    if form != length_form {
        breaks.push(format!(
            "form word {} in a {frame_length}-byte frame",
            u32::from(form)
        ));
    }
    breaks
}

pub(super) fn marked_move_transform_loss(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    scope: &DesignParameterScope,
    operation: &DesignMoveOperation,
    class_types: &HashMap<u32, &SegmentType>,
) -> Option<cadmpeg_ir::report::loss::LossNote> {
    operation.transform_reference_offset?;
    let (chosen, others): (Vec<_>, Vec<_>) = transform_frames(
        bytes,
        records,
        operation.transform_record_index,
        true,
        class_types,
    )
    .filter_map(|frame| frame.reading)
    .partition(|(read, _)| read.form_offset == operation.form_offset);
    let (_, mut breaks) = chosen.into_iter().next()?;
    if !others.is_empty() {
        breaks.push(PASSED_OVER_FRAME.to_owned());
    }
    (!breaks.is_empty()).then(|| {
        crate::loss::F3dLossCode::FeatureMoveTransformAssumed.note(format!(
            "{} scope {} keeps the rigid matrix of its marked transform record {}, which has {} (DR-306).",
            scope.kind().as_str(),
            scope.id,
            operation.transform_record_index,
            breaks.join(" and ")
        ))
    })
}

pub(super) fn exact_modify_operation(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    scope: &DesignParameterScope,
    class_types: &HashMap<u32, &SegmentType>,
) -> Option<DesignModifyOperation> {
    if scope.kind() != scope::DesignFeatureKind::Modify {
        return None;
    }
    let start = usize::try_from(scope.byte_offset()).ok()?;
    let transform_at = empty_prologue_end(bytes, start)?;
    let count_at =
        transform_at.checked_add(modify_zero::BODY_COUNT - modify_zero::TRANSFORM_REFERENCE)?;
    let transform_record_index = marked_record_reference(bytes, transform_at)?;
    let references = scope
        .reference_members()
        .values()
        .copied()
        .collect::<Vec<_>>();
    let mut view = View::over_retained(bytes);
    view.seek(count_at)?;
    let body_group_record_indices = marked_references(&mut view)?;
    let count = body_group_record_indices.len();
    if count == 0
        || references.len() < count.checked_mul(4)?.checked_add(1)?
        || references.first() != Some(&transform_record_index)
        || !references
            .get(count.checked_mul(2)?.checked_add(1)?..)?
            .iter()
            .step_by(2)
            .take(count)
            .eq(&body_group_record_indices)
    {
        return None;
    }
    let (_, mut motion) =
        marked_transform(bytes, records, transform_record_index, false, class_types)?;
    motion.transform_reference_offset = Some(u64_from_index(transform_at));
    Some(DesignModifyOperation {
        motion,
        body_group_record_indices,
        body_count_offset: u64_from_index(count_at),
    })
}

pub(crate) fn move_operation_links_hold(
    scope: &DesignParameterScope,
    header: Option<&cadmpeg_f3d_native::records::decal::DesignRecordHeader>,
) -> bool {
    scope.move_operation().is_none_or(|operation| {
        if let Some(group) = operation.scope_body_group {
            return scope_matrix_links_hold(scope, operation, group);
        }
        let face = scope.kind() == scope::DesignFeatureKind::MoveFace;
        let face_offsets = scope
            .reference_count_offset()
            .checked_sub(scope.byte_offset())
            .and_then(move_face_prologue_form)
            .and_then(|form| {
                Some((
                    scope
                        .byte_offset()
                        .checked_add(u64_from_index(form.transform_reference))?,
                    scope
                        .byte_offset()
                        .checked_add(u64_from_index(form.group_reference))?
                        .checked_add(1)?,
                ))
            });
        let transform_offset_valid = operation.transform_reference_offset.is_none_or(|offset| {
            if face {
                face_offsets.is_some_and(|(expected, _)| offset == expected)
            } else {
                [
                    marked_move::TRANSFORM_REFERENCE,
                    extended_move::TRANSFORM_REFERENCE,
                ]
                .into_iter()
                .any(|at| scope.byte_offset().checked_add(u64_from_index(at)) == Some(offset))
            }
        });
        let marked_face_link =
            face && operation.transform_reference_offset.is_some() && transform_offset_valid;
        header.is_some_and(|header| {
            transform_offset_valid
                && operation.face_group.as_ref().is_none_or(|group| {
                    face && face_offsets.is_some_and(|(_, expected)| group.offset == expected)
                })
                && (scope
                    .names_record(operation.transform_record_index)
                    || marked_face_link)
                && header.record_index == operation.transform_record_index
                && (operation.form != direct_face::DesignMoveForm::Form4
                    || operation
                        .prefix
                        .as_ref()
                        .is_some_and(|prefix| prefix.leading.is_some()))
                && (operation.form != direct_face::DesignMoveForm::Form2
                    || operation.prefix.as_ref().is_some_and(|prefix| {
                        prefix.full_references()
                            || scope.kind() == scope::DesignFeatureKind::Move
                                && operation.transform_reference_offset.is_some()
                    }))
                && operation.prefix.as_ref().is_none_or(|prefix| {
                    !prefix.matrix_omitted
                        || (operation.form == direct_face::DesignMoveForm::Form4
                            || operation.form == direct_face::DesignMoveForm::Form5
                                && prefix.codes == [0; 2]
                                && prefix.leading.is_none()
                                && prefix.references.iter().all(|reference| {
                                    matches!(reference, direct_face::DesignMoveReference::Null)
                                }))
                            && operation.transform
                                == cadmpeg_f3d_native::records::sketch_placement::SketchPlacementMatrix::IDENTITY
                })
                && operation.relative_form_offset().is_some_and(|offset| {
                    header.byte_offset.checked_add(u64_from_index(offset))
                        == Some(operation.form_offset)
                        && operation.form_offset.checked_add(5) == Some(operation.transform_offset)
                })
        })
    })
}

const SCALE_MATRIX_CENTER_TOLERANCE: f64 = 1e-9;

fn matrix_scale(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    scope: &DesignParameterScope,
    stream_types: &crate::design::decode::meta::StreamTypes<'_>,
) -> Option<(DesignScaleOperation, u32)> {
    if design_feature_family(&scope.kind()) != Some(DesignFeatureFamily::Scale) {
        return None;
    }
    let start = usize::try_from(scope.byte_offset()).ok()?;
    let word_at = empty_prologue_end(bytes, start)?;
    let count_at = word_at.checked_add(scale_matrix_zero::BODY_COUNT - scale_matrix_zero::WORD)?;
    let word = View::u32_le_at(bytes, word_at)?;
    let references = scope
        .reference_members()
        .values()
        .copied()
        .collect::<Vec<_>>();
    let mut view = View::over_retained(bytes);
    view.seek(count_at)?;
    let groups = marked_references(&mut view)?;
    if groups.is_empty() || groups.len() > references.len() {
        return None;
    }
    let mut at = view.position();
    let center_record_index = marked_record_reference(bytes, at)?;
    at = at.checked_add(11)?;
    let mut slots = [None; 4];
    for slot in &mut slots {
        match *bytes.get(at)? {
            0 => at = at.checked_add(1)?,
            1 => {
                *slot = Some(marked_record_reference(bytes, at)?);
                at = at.checked_add(11)?;
            }
            _ => return None,
        }
    }
    if bytes.get(at) != Some(&0) {
        return None;
    }
    at = at.checked_add(1)?;
    let named = groups
        .iter()
        .chain([&center_record_index])
        .chain(slots.iter().flatten());
    if named.into_iter().any(|index| !scope.names_record(*index)) {
        return None;
    }
    if u64_from_index(at.checked_add(204)?) > scope.paired_byte_offset() {
        return None;
    }
    let mut view = View::over_retained(bytes.get(at..)?);
    let mut matrix = [0.0; 16];
    for value in &mut matrix {
        *value = view.f64_le()?;
    }
    let (guid, _) = cadmpeg_f3d_native::bytes::lp_utf16_bounded_view(
        bytes,
        at.checked_add(128)?,
        36..=36,
        Utf16Controls::Allow,
    )?;
    if !guid.eq_str("00000000-0000-0000-0000-000000000000")
        || matrix.iter().any(|value| !value.is_finite())
        || matrix[12..] != [0.0, 0.0, 0.0, 1.0]
        || [1, 2, 4, 6, 8, 9]
            .into_iter()
            .any(|cell| matrix[cell] != 0.0)
    {
        return None;
    }
    let diagonal = [matrix[0], matrix[5], matrix[10]];
    let translation = [matrix[3], matrix[7], matrix[11]];
    let positive = diagonal.map(cadmpeg_ir::scalar::PositiveReal::new);
    let [Some(x), Some(y), Some(z)] = positive else {
        return None;
    };
    let factors = match slots {
        [Some(_), None, None, None] if diagonal[0] == diagonal[1] && diagonal[1] == diagonal[2] => {
            DesignScaleFactors::Uniform {
                factor: x,
                offset: u64_from_index(at),
            }
        }
        [None, Some(_), Some(_), Some(_)] => DesignScaleFactors::PerAxis {
            factors: [x, y, z],
            offsets: [
                u64_from_index(at),
                u64_from_index(at.checked_add(40)?),
                u64_from_index(at.checked_add(80)?),
            ],
        },
        _ => return None,
    };
    let center = exact_point_data_construction(
        bytes,
        records,
        std::slice::from_ref(&center_record_index),
        stream_types,
    );
    if let Some(point) = &center {
        let holds = (0..3).all(|axis| {
            let expected = (1.0 - diagonal[axis]) * point.position[axis].get();
            expected.is_finite()
                && (translation[axis] - expected).abs()
                    <= SCALE_MATRIX_CENTER_TOLERANCE
                        * translation[axis].abs().max(expected.abs()).max(1.0)
        });
        if !holds {
            return None;
        }
    }
    Some((
        DesignScaleOperation {
            body_group_record_index: groups[0],
            further_body_group_record_indices: groups[1..].to_vec(),
            center_record_index,
            center_position: center.map(|point| cadmpeg_f3d_native::records::identity::Located {
                value: point.position,
                offset: point.position_offset,
            }),
            factors,
            matrix_offset: Some(u64_from_index(at)),
            assumed_layout: false,
            assumed_beside_plain_group: false,
        },
        word,
    ))
}

fn scale_guid_closes_prefix(bytes: &[u8], guid_at: usize, table_at: u64) -> Option<()> {
    let (guid, end) = cadmpeg_f3d_native::bytes::lp_utf16_bounded_view(
        bytes,
        guid_at,
        36..=36,
        Utf16Controls::Allow,
    )?;
    (guid.eq_str("00000000-0000-0000-0000-000000000000")
        && end.checked_add(3)? == usize::try_from(table_at).ok()?
        && View::u24_le_at(bytes, end)? == 0)
        .then_some(())
}

fn counted_group_scale(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    scope: &DesignParameterScope,
    stream_types: &crate::design::decode::meta::StreamTypes<'_>,
) -> Option<DesignScaleOperation> {
    scope.label.as_ref()?;
    let start = usize::try_from(scope.byte_offset()).ok()?;
    let start_at = |offset: usize| start.checked_add(offset);
    let count = View::u32_le_at(bytes, start_at(scale_counted::GROUP_COUNT)?)?;
    let (factor_owner, first, second, center) = match count {
        1 => {
            let [&owner, &first, _, &center] = scope.reference_members().values_array()?;
            (owner, first, None, center)
        }
        2 => {
            let [&owner, &first, &second, _, &center] = scope.reference_members().values_array()?;
            if first == second {
                return None;
            }
            (owner, first, Some(second), center)
        }
        _ => return None,
    };
    let mut at = start_at(scale_counted::LEN)?;
    for group in std::iter::once(first).chain(second) {
        if marked_record_reference(bytes, at)? != group {
            return None;
        }
        at = at.checked_add(scale_counted::FACTOR_REFERENCE - scale_counted::CENTER_REFERENCE)?;
    }
    if bytes.get(start_at(scale_counted::ZERO_RUN_5)?..start_at(scale_counted::FACTOR)?)? != [0; 5]
        || marked_record_reference(bytes, start_at(scale_counted::CENTER_REFERENCE)?)? != center
        || marked_record_reference(bytes, start_at(scale_counted::FACTOR_REFERENCE)?)?
            != factor_owner
        || *bytes.get(start_at(scale_counted::MARKER)?)? != scale_counted::MARKER_VALUE
        || View::u32_le_at(bytes, at.checked_add(scale_counted_suffix::ONE)?)?
            != scale_counted_suffix::ONE_VALUE
        || View::u32_le_at(bytes, at.checked_add(scale_counted_suffix::ZERO)?)?
            != scale_counted_suffix::ZERO_VALUE
    {
        return None;
    }
    scale_guid_closes_prefix(
        bytes,
        at.checked_add(scale_counted_suffix::LEN)?,
        scope.reference_count_offset(),
    )?;
    let factor_at = start_at(scale_counted::FACTOR)?;
    let factor = PositiveReal::new(View::f64_le_at(bytes, factor_at)?)?;
    let point = exact_point_data_construction(bytes, records, [&center], stream_types);
    Some(DesignScaleOperation {
        body_group_record_index: first,
        further_body_group_record_indices: second.into_iter().collect(),
        center_record_index: center,
        center_position: point.map(|point| Located {
            value: point.position,
            offset: point.position_offset,
        }),
        factors: DesignScaleFactors::Uniform {
            factor,
            offset: u64_from_index(factor_at),
        },
        matrix_offset: None,
        assumed_layout: false,
        assumed_beside_plain_group: false,
    })
}

/// The type of an owner-backed Scale record.
pub(super) const OWNER_SCALE_TYPE_GUID: &str = "D45FD6C4-161B-4240-BFAC-83A7C2C97A0C";

/// The ordered references of a uniform record with one body.
const SCALE_UNIFORM_REFERENCES: usize = 5;
/// The ordered references of a per-axis record with one body.
const SCALE_AXIS_REFERENCES: usize = 7;

/// Whether the specification states a uniform record of this head with this
/// count of ordered references and this scope tail, without the label.
fn uniform_tail_is_stated(
    marked_head: bool,
    references: usize,
    labeled: bool,
    tail_length: u64,
) -> bool {
    match references.checked_sub(SCALE_UNIFORM_REFERENCES) {
        Some(0) if marked_head => matches!(tail_length, 77 | 78),
        Some(0) => matches!(tail_length, 76..=78),
        Some(1) if !marked_head => tail_length == 76 || (labeled && tail_length == 78),
        Some(_) => marked_head,
        None => false,
    }
}

/// The parameter owners that a Scale record names for its factors.
#[derive(Debug, Clone, Copy)]
enum ScaleOwners {
    Uniform,
    PerAxis([u32; 3]),
}

/// The members of a Scale record before its reference table.
struct ScaleRecord {
    /// Whether the head has marker `1`.
    marked_head: bool,
    /// Scope offset and value of the uniform factor.
    factor: (usize, f64),
    center: u32,
    owners: ScaleOwners,
    groups: Vec<u32>,
    /// What the record stores that the specification does not state (DR-273).
    unstated: Vec<&'static str>,
}

/// One null or same-segment reference of a Scale record.
struct ScaleReference {
    /// The record that the reference names. `None` for a null reference.
    record: Option<u32>,
}

/// Take one null or same-segment reference, advancing `at` past it.
/// An inline type GUID must be `type_guid`. A typed reference sets `typed`.
fn take_scale_reference(
    record: &[u8],
    at: &mut usize,
    type_guid: &str,
    typed: &mut bool,
) -> Option<ScaleReference> {
    match take_reference(record, at)? {
        Reference::Null => Some(ScaleReference { record: None }),
        Reference::Local {
            target,
            inline_type_guid,
        } if inline_type_guid.is_none_or(|guid| guid.eq_ignore_ascii_case(type_guid)) => {
            *typed |= inline_type_guid.is_some();
            let record = Some(u32::try_from(target).ok()?);
            Some(ScaleReference { record })
        }
        _ => None,
    }
}

fn scale_record(bytes: &[u8], scope: &DesignParameterScope) -> Option<ScaleRecord> {
    let start = usize::try_from(scope.byte_offset()).ok()?;
    let table_at = usize::try_from(scope.reference_count_offset()).ok()?;
    let record = bytes.get(start..table_at)?;
    let head_run = record.get(indexed_header::LEN..scale_head_zero::MARKER)?;
    let (marked_head, factor_at, mut at) = match *record.get(scale_head_zero::MARKER)? {
        scale_head_zero::MARKER_VALUE
            if record.get(scale_head_zero::ZERO_RUN_4..scale_head_zero::MARKER)? == [0; 4] =>
        {
            (false, scale_head_zero::FACTOR, scale_head_zero::LEN)
        }
        scale_head_one::MARKER_VALUE
            if View::u32_le_at(record, scale_head_one::ZERO_WORD)?
                == scale_head_one::ZERO_WORD_VALUE =>
        {
            (true, scale_head_one::FACTOR, scale_head_one::LEN)
        }
        _ => return None,
    };
    let factor = View::f64_le_at(record, factor_at)?;
    let mut typed = false;
    let mut take = |at: &mut usize, type_guid| {
        take_scale_reference(record, at, type_guid, &mut typed).map(|reference| reference.record)
    };
    let center = take(&mut at, POINT_DATA_TYPE_GUID)??;
    let uniform_owner = take(&mut at, PARAMETER_OWNER_TYPE_GUID)?;
    if View::u32_le_at(record, at.checked_add(scale_uniform_block::ONE)?)?
        != scale_uniform_block::ONE_VALUE
        || *record.get(at.checked_add(scale_uniform_block::ZERO)?)?
            != scale_uniform_block::ZERO_VALUE
    {
        return None;
    }
    let uniform = *record.get(at.checked_add(scale_uniform_block::UNIFORM_FLAG)?)?;
    at = at.checked_add(scale_uniform_block::LEN)?;
    let axis_owners = [
        take(&mut at, PARAMETER_OWNER_TYPE_GUID)?,
        take(&mut at, PARAMETER_OWNER_TYPE_GUID)?,
        take(&mut at, PARAMETER_OWNER_TYPE_GUID)?,
    ];
    let named_owners = [uniform_owner].into_iter().chain(axis_owners).flatten();
    let owners = match (uniform, uniform_owner, axis_owners) {
        (1, Some(_), [None, None, None]) => ScaleOwners::Uniform,
        (0, None, [Some(x), Some(y), Some(z)]) => ScaleOwners::PerAxis([x, y, z]),
        _ => return None,
    };
    let group_count = usize::try_from(View::u32_le_at(record, at)?).ok()?;
    at = at.checked_add(4)?;
    if group_count == 0 || group_count > scope.reference_members().len() {
        return None;
    }
    let groups = (0..group_count)
        .map(|_| take(&mut at, CONSTRUCTION_OPERAND_GROUP_TYPE_GUID)?)
        .collect::<Option<Vec<_>>>()?;
    let mut table = scope.reference_members().values().copied();
    if table.next_back() != Some(center)
        || !named_owners
            .chain(groups.first().copied())
            .all(|named| table.next() == Some(named))
        || !groups[1..]
            .iter()
            .all(|group| table.any(|listed| listed == *group))
    {
        return None;
    }
    let null_guid = scale_guid_closes_prefix(
        bytes,
        start.checked_add(at)?,
        scope.reference_count_offset(),
    )
    .is_some();
    let unused_factor = matches!(owners, ScaleOwners::PerAxis(_)) && factor != 0.0;
    let unstated = [
        (
            head_run != [0; 9],
            "a byte other than zero before the head marker",
        ),
        (typed, "typed references"),
        (unused_factor, "a factor beside the axis owners"),
        (group_count > 1, "several body groups"),
        (
            !null_guid,
            "other bytes than the null GUID before the reference table",
        ),
    ];
    Some(ScaleRecord {
        marked_head,
        factor: (start.checked_add(factor_at)?, factor),
        center,
        owners,
        groups,
        unstated: conditions_met(unstated).collect(),
    })
}

/// The names of the conditions that hold.
fn conditions_met<const N: usize>(
    conditions: [(bool, &'static str); N],
) -> impl Iterator<Item = &'static str> {
    conditions
        .into_iter()
        .filter_map(|(holds, name)| holds.then_some(name))
}

fn plain_group_member_indices(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    record_index: u32,
) -> Option<Vec<u32>> {
    let (start, paired) = records.frames(record_index).next()?;
    let mut view = View::over_retained(bytes.get(..paired)?);
    view.seek(start.checked_add(21)?)?;
    marked_references(&mut view).filter(|members| !members.is_empty())
}

/// The records that the body group `record_index` names, whose members can carry
/// their type and which can have properties.
fn group_member_indices(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    record_index: u32,
) -> Option<Vec<u32>> {
    let (start, paired) = records.frames(record_index).next()?;
    let bytes = bytes.get(..paired)?;
    let mut cursor = payload_prologue(bytes, start.checked_add(indexed_header::LEN + 8)?, paired)?;
    let count = View::u32_le_at(bytes, cursor)?;
    cursor = cursor.checked_add(size_of::<u32>())?;
    let mut members = Vec::new();
    for _ in 0..count {
        let (member, _) = take_reference(bytes, &mut cursor)?.into_local()?;
        members.push(u32::try_from(member).ok()?);
    }
    (!members.is_empty()).then_some(members)
}

/// What the scope of a Scale record stores after the record that the
/// specification does not state (DR-273).
fn unstated_scale_scope(
    scope: &DesignParameterScope,
    record: &ScaleRecord,
    members: Option<&[u32]>,
    stream_types: &crate::design::decode::meta::StreamTypes<'_>,
) -> Vec<&'static str> {
    let skip_count = match record.owners {
        ScaleOwners::Uniform => 2,
        ScaleOwners::PerAxis(_) => 4,
    };
    let references = scope.reference_members().values().copied();
    let listed = references.clone().skip(skip_count);
    let table_agrees = members.is_none_or(|members| {
        members.len().checked_add(2) == Some(listed.clone().count())
            && members
                .iter()
                .copied()
                .eq(listed.clone().take(members.len()))
    });
    let tail_length = scope
        .kind_offset()
        .checked_sub(scope.byte_offset())
        .and_then(|prefix| parameter_scope_payload_length(scope)?.checked_sub(prefix));
    let uniform = matches!(record.owners, ScaleOwners::Uniform);
    let record_type = stream_types.get(u64::from(scope.record_index));
    let count = references.count();
    let labeled = scope.label.is_some();
    conditions_met([
        (
            members.is_none() && listed.count() != 3,
            "a body group that does not read and a reference table for several bodies",
        ),
        (
            !table_agrees,
            "a reference table that does not list the members of the body group",
        ),
        (
            uniform
                && tail_length.is_none_or(|length| {
                    !uniform_tail_is_stated(record.marked_head, count, labeled, length)
                }),
            "a scope tail of another length than its head marker and its count of references have",
        ),
        (
            !uniform && !labeled,
            "axis owners in a scope without a label",
        ),
        (
            !uniform && count != SCALE_AXIS_REFERENCES,
            "axis owners and a reference table for several bodies",
        ),
        (
            record_type.is_none(),
            "a record type that the type table does not give",
        ),
        (
            record_type.is_some_and(|(guid, _)| !guid.eq_ignore_ascii_case(OWNER_SCALE_TYPE_GUID)),
            "another record type",
        ),
    ])
    .collect()
}

fn owner_scale(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    scope: &DesignParameterScope,
    stream_types: &crate::design::decode::meta::StreamTypes<'_>,
    parameters: &[DesignParameter],
    parameter_owners: &[DesignParameterOwner],
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Option<DesignScaleOperation> {
    let mut record = scale_record(bytes, scope)?;
    let members_by = |read: fn(&[u8], &IndexedRecordOffsets, u32) -> Option<Vec<u32>>| {
        let group = record.groups.first()?;
        read(bytes, records, *group)
    };
    let unstated = |members: Option<Vec<u32>>| {
        unstated_scale_scope(scope, &record, members.as_deref(), stream_types)
    };
    let beside_plain_group = unstated(members_by(plain_group_member_indices));
    let further = unstated(members_by(group_member_indices));
    let assumed_beside_plain_group = !record.unstated.is_empty() || !beside_plain_group.is_empty();
    record.unstated.extend(further);
    let factors = match record.owners {
        ScaleOwners::Uniform => DesignScaleFactors::Uniform {
            factor: PositiveReal::new(record.factor.1)?,
            offset: u64_from_index(record.factor.0),
        },
        ScaleOwners::PerAxis(axis_owners) => {
            axis_owner_factors(scope, axis_owners, parameters, parameter_owners)?
        }
    };
    let center = exact_point_data_construction(bytes, records, [&record.center], stream_types);
    let mut groups = record.groups.into_iter();
    let body_group_record_index = groups.next()?;
    let assumed_layout = !record.unstated.is_empty();
    if assumed_layout {
        losses.push(crate::loss::F3dLossCode::FeatureScaleLayoutAssumed.note(format!(
            "{} has {}; its members are read with the assumption that they have the order and the meaning that the specification states for a record without this (DR-273).",
            scope.id,
            record.unstated.join(", ")
        )));
    }
    Some(DesignScaleOperation {
        body_group_record_index,
        further_body_group_record_indices: groups.collect(),
        center_record_index: record.center,
        center_position: center.map(|point| Located {
            value: point.position,
            offset: point.position_offset,
        }),
        factors,
        matrix_offset: None,
        assumed_layout,
        assumed_beside_plain_group,
    })
}

/// The factors that the `ScaleX`, `ScaleY` and `ScaleZ` owners of `scope` hold.
fn axis_owner_factors(
    scope: &DesignParameterScope,
    [x, y, z]: [u32; 3],
    parameters: &[DesignParameter],
    parameter_owners: &[DesignParameterOwner],
) -> Option<DesignScaleFactors> {
    let stream = native_stream(&scope.id)?;
    let factor = |owner_index, ordinal, kind| {
        let mut owners = parameter_owners.iter().filter(|owner| {
            native_stream(owner.id()) == Some(stream) && owner.record_index() == owner_index
        });
        let owner = owners.next()?;
        if owners.next().is_some()
            || owner.scope_record_index() != scope.record_index
            || owner.local_ordinal() != ordinal
            || owner.text_value().is_some()
        {
            return None;
        }
        let mut matches = parameters.iter().filter(|parameter| {
            native_stream(&parameter.id) == Some(stream)
                && parameter.record_index == owner.parameter_record_index()
        });
        let parameter = matches.next()?;
        if matches.next().is_some()
            || parameter.owner_record_index() != Some(owner_index)
            || parameter.source_kind_str() != kind
            || parameter.evaluated_value() != owner.evaluated_value()
        {
            return None;
        }
        Some((
            PositiveReal::new(owner.evaluated_value().get())?,
            owner.evaluated_value_offset(),
        ))
    };
    let (x, x_at) = factor(x, 0, "ScaleX")?;
    let (y, y_at) = factor(y, 1, "ScaleY")?;
    let (z, z_at) = factor(z, 2, "ScaleZ")?;
    Some(DesignScaleFactors::PerAxis {
        factors: [x, y, z],
        offsets: [x_at, y_at, z_at],
    })
}

pub(super) fn exact_scale_operation(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    scope: &DesignParameterScope,
    stream_types: &crate::design::decode::meta::StreamTypes<'_>,
    parameters: &[DesignParameter],
    parameter_owners: &[DesignParameterOwner],
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Option<DesignScaleOperation> {
    if scope.kind() != scope::DesignFeatureKind::Scale {
        return None;
    }
    owner_scale(
        bytes,
        records,
        scope,
        stream_types,
        parameters,
        parameter_owners,
        losses,
    )
        .or_else(|| counted_group_scale(bytes, records, scope, stream_types))
        .or_else(|| {
            let (operation, word) = matrix_scale(bytes, records, scope, stream_types)?;
            if word != 0 {
                losses.push(crate::loss::F3dLossCode::FeatureScaleMatrixWordAssumed.note(
                    format!(
                        "{} stores word {word:#010x} in its matrix Scale prologue; the Scale assumes that the word leaves the stored matrix unchanged (DR-465).",
                        scope.id
                    ),
                ));
            }
            Some(operation)
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    mod scale;

    #[test]
    fn shell_auxiliary_loss_names_the_scope_and_references() {
        let scope = DesignParameterScope::try_empty(
            "f3d:Design/BulkStream.dat:design-parameter-scope#10",
            scope::DesignFeatureKind::Shell,
            10,
        )
        .unwrap();
        let mut operation = direct_face::DesignShellOperation {
            thickness: PositiveReal::new(0.2),
            thickness_record_index: 20,
            thickness_offset: Some(0),
            outward: false,
            outward_offset: 0,
            tangent_chain: false,
            rounded_corners: None,
            outside: None,
            group_record_index: Some(30),
            auxiliary_references: vec![95, 96],
        };
        let loss = shell_auxiliary_references_loss(&scope, &operation).unwrap();
        assert_eq!(
            loss.code,
            crate::loss::F3dLossCode::FeatureShellAuxiliaryReferencesNative.kind()
        );
        assert!(loss.message.contains(&scope.id), "{}", loss.message);
        for reference in &operation.auxiliary_references {
            assert!(
                loss.message.contains(&reference.to_string()),
                "{}",
                loss.message
            );
        }
        operation.auxiliary_references.clear();
        assert!(shell_auxiliary_references_loss(&scope, &operation).is_none());
    }
}
