// SPDX-License-Identifier: Apache-2.0
//! Exact coil placements, discriminators and coil extents.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::shared_frames::extrude_operation_at;
use crate::design::decode::operands::face_operands::recover_face_operand;
use cadmpeg_core::decode::u64_from_index;
use cadmpeg_f3d_native::bytes::empty_prologue_end;
use cadmpeg_f3d_native::bytes::zeros_in;
use cadmpeg_ir::report::loss::LossNote;

use super::shared_frames::exact_indexed_header_at;
use super::shared_frames::marked_record_reference;
use super::shared_frames::rigid_transform_at;
use crate::design::decode::operands::entity_selections::parse_entity_selection_frame;
use crate::design::decode::operands::entity_selections::parse_entity_selection_prefix;
use crate::design::decode::operands::face_operand_frames::{
    parse_face_operand_with_index, RecipeIndex,
};
use crate::layout::coil_compact_placement_identity_frame as coil_identity;
use crate::layout::coil_compact_placement_matrix_frame as coil_matrix;
use crate::layout::coil_compact_placement_owner_identity_frame as coil_owner_identity;
use crate::layout::coil_compact_scope_discriminators as coil_compact;
use crate::layout::coil_legacy_placement_identity_frame as coil_legacy_identity;
use crate::layout::coil_long_scope_fixed_prologue as coil_long;
use crate::layout::coil_matrix_578_section;
use crate::layout::coil_matrix_boolean_section as coil_boolean_section;
use crate::layout::coil_modern_placement_matrix_frame as coil_modern_matrix;
use crate::layout::coil_short_ten_reference_compact_scope as coil_short;
use crate::layout::coil_ten_reference_compact_prologue as coil_ten;
use crate::layout::coil_ten_reference_flagged_prologue_tail as coil_ten_flagged;
use crate::metastream::IndexedRecordOffsets;
use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_f3d_native::bytes::f64s_at;
use cadmpeg_f3d_native::bytes::lp_ascii_filtered_view;
use cadmpeg_f3d_native::ids::native_stream;
use cadmpeg_f3d_native::records::decal::DesignRecordHeader;
use cadmpeg_f3d_native::records::feature::coil;
use cadmpeg_f3d_native::records::feature::coil::DesignCoilExtent;
use cadmpeg_f3d_native::records::feature::coil::DesignCoilPlacement;
use cadmpeg_f3d_native::records::feature::coil::DesignCoilSection;
use cadmpeg_f3d_native::records::feature::coil::DesignCoilSectionPlacement;
use cadmpeg_f3d_native::records::feature::coil::DesignCoilSelection;
use cadmpeg_f3d_native::records::feature::extrude::DesignExtrudeOperation;
use cadmpeg_f3d_native::records::feature::scope;
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
use cadmpeg_f3d_native::records::feature::scope_layout::sole;
use cadmpeg_f3d_native::records::parameters::DesignParameter;
use cadmpeg_f3d_native::records::recipes::ConstructionRecipe;

mod slotted;

const TEN_REFERENCE_COMPACT_FRAME: usize = 466;

/// Stored section position: `1` inside, `2` centre, `3` outside.
pub(super) fn coil_section_placement(word: u32) -> Option<DesignCoilSectionPlacement> {
    match word {
        1 => Some(DesignCoilSectionPlacement::Inside),
        2 => Some(DesignCoilSectionPlacement::Center),
        3 => Some(DesignCoilSectionPlacement::Outside),
        _ => None,
    }
}

/// `1` circle, `2` square, `3` external triangle, `4` internal triangle.
pub(super) fn coil_section_shape(word: u32) -> Option<DesignCoilSection> {
    match word {
        1 => Some(DesignCoilSection::Circular),
        2 => Some(DesignCoilSection::Square),
        3 => Some(DesignCoilSection::ExternalTriangle),
        4 => Some(DesignCoilSection::InternalTriangle),
        _ => None,
    }
}

const COMPACT_COIL_REFERENCE_COUNTS: [usize; 2] = [7, 8];

pub(super) struct CoilDiscriminators {
    pub(super) operation: DesignExtrudeOperation,
    pub(super) operation_offset: u64,
    pub(super) extent:
        Option<cadmpeg_f3d_native::records::identity::MaybeRecordedValue<DesignCoilExtent>>,
    pub(super) section: Option<DesignCoilSection>,
    pub(super) section_offset: Option<u64>,
    pub(super) section_placement: Option<DesignCoilSectionPlacement>,
    pub(super) section_placement_offset: Option<u64>,
    pub(super) clockwise: bool,
    pub(super) clockwise_offset: Option<u64>,
}

/// Decode the two ordered placement carriers of a compact Coil form.
///
/// The first carrier is a nested support-selection frame. It may carry either
/// a persistent support identity or a face recipe. The second is a rigid frame
/// whose direct identity form omits the matrix and therefore has a 213-byte
/// span. The 442-byte scope form also has an owner-referenced identity carrier:
/// it appends a marked reference to the owning scope and has a 233-byte span.
/// The explicit form has the same fixed envelope plus 128 matrix bytes and a
/// 341-byte span. The legacy 427-byte scope form has a class-395 identity
/// carrier with a 186-byte span. The modern 427-byte scope form has a
/// class-450 matrix carrier with a 315-byte span. A malformed or ambiguous
/// carrier leaves the complete placement native.
pub(super) fn exact_coil_placement(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    scope: &DesignParameterScope,
    (recipes, entry_name, losses): (&[ConstructionRecipe], &str, &mut Vec<LossNote>),
) -> Result<Option<DesignCoilPlacement>, CodecError> {
    (|| {
        if scope.kind() != scope::DesignFeatureKind::CoilPrimitive {
            return None;
        }
        match (
            scope.class_tag.as_str(),
            scope.paired_class_tag.as_str(),
            scope.frame_length(),
            scope.reference_members().len(),
        ) {
            ("393", "258", 427, 8) => {}
            ("353", "259", 427, 8) => {}
            (_, _, 411, 7) if matches!(scope.coil_extent(), Some(DesignCoilExtent::Spiral)) => {}
            (_, _, 432 | 442, 8) => {}
            _ => return None,
        }
        let selection_record_index = *scope.reference_members().values().next()?;
        let transform_record_index = *scope.reference_members().values().nth(1)?;
        let (selection_start, _) = sole(records.frames(selection_record_index))?;
        let (selection_class_tag, selection_after_tag) =
            lp_ascii_filtered_view(bytes, selection_start, 3..=3, u8::is_ascii_digit)?;
        if selection_after_tag != selection_start.checked_add(7)?
            || View::u32_le_at(bytes, selection_after_tag)? != selection_record_index
        {
            return None;
        }
        let (transform_start, transform_paired) = sole(records.frames(transform_record_index))?;
        let (transform_class_tag, transform_after_tag) =
            lp_ascii_filtered_view(bytes, transform_start, 3..=3, u8::is_ascii_digit)?;
        if transform_after_tag != transform_start.checked_add(7)?
            || View::u32_le_at(bytes, transform_after_tag)? != transform_record_index
        {
            return None;
        }
        let transform_paired_class_tag =
            exact_indexed_header_at(bytes, transform_paired, transform_record_index)?;
        let frame_length = transform_paired.checked_sub(transform_start)?;
        let explicit_transform = match frame_length {
            coil_legacy_identity::LEN
                if scope.class_tag.as_str() == "393"
                    && scope.paired_class_tag.as_str() == "258"
                    && transform_class_tag == "395"
                    && transform_paired_class_tag == "258"
                    && exact_coil_legacy_identity_frame(
                        bytes,
                        transform_start,
                        transform_paired,
                        selection_record_index,
                        transform_record_index,
                        scope.record_index,
                    ) =>
            {
                None
            }
            coil_modern_matrix::LEN
                if transform_class_tag == "450"
                    && transform_paired_class_tag == "259"
                    && exact_coil_modern_placement_matrix_frame(
                        bytes,
                        transform_start,
                        transform_paired,
                        selection_record_index,
                        transform_record_index,
                        scope.record_index,
                    ) =>
            {
                Some(cadmpeg_f3d_native::records::identity::Located {
                    value: rigid_transform_at(
                        bytes,
                        transform_start.checked_add(coil_modern_matrix::MATRIX)?,
                    )?,
                    offset: u64::try_from(transform_start.checked_add(coil_modern_matrix::MATRIX)?)
                        .ok()?,
                })
            }
            coil_identity::LEN
                if bytes.get(transform_start.checked_add(coil_identity::PLACEMENT_MARKER)?)
                    == Some(&1)
                    && bytes.get(
                        transform_start.checked_add(coil_identity::IDENTITY_ZERO_RUN)?
                            ..transform_start.checked_add(coil_identity::IDENTITY_MARKER)?,
                    ) == Some(&[0; 9][..])
                    && bytes.get(transform_start.checked_add(coil_identity::IDENTITY_MARKER)?)
                        == Some(&1) =>
            {
                None
            }
            coil_owner_identity::LEN
                if bytes.get(transform_start.checked_add(coil_identity::PLACEMENT_MARKER)?)
                    == Some(&1)
                    && bytes.get(
                        transform_start.checked_add(coil_identity::IDENTITY_ZERO_RUN)?
                            ..transform_start.checked_add(coil_identity::IDENTITY_MARKER)?,
                    ) == Some(&[0; 9][..])
                    && bytes.get(transform_start.checked_add(coil_identity::IDENTITY_MARKER)?)
                        == Some(&1)
                    && bytes.get(
                        transform_start.checked_add(coil_identity::LEN)?
                            ..transform_start
                                .checked_add(coil_owner_identity::OWNER_REFERENCE_MARKER)?,
                    ) == Some(&[0; 9][..])
                    && bytes.get(
                        transform_start.checked_add(coil_owner_identity::OWNER_REFERENCE_MARKER)?,
                    ) == Some(&1)
                    && View::u32_le_at(
                        bytes,
                        transform_start
                            .checked_add(coil_owner_identity::OWNER_SCOPE_RECORD_INDEX)?,
                    ) == Some(scope.record_index)
                    && bytes.get(
                        transform_start.checked_add(coil_owner_identity::OWNER_REFERENCE_TAIL)?
                            ..transform_start.checked_add(coil_owner_identity::LEN)?,
                    ) == Some(&[0; 6][..]) =>
            {
                None
            }
            coil_matrix::LEN
                if bytes.get(transform_start.checked_add(coil_matrix::PLACEMENT_MARKER)?)
                    == Some(&1)
                    && bytes.get(
                        transform_start.checked_add(coil_matrix::EXPLICIT_ZERO_RUN)?
                            ..transform_start.checked_add(coil_matrix::EXPLICIT_FORM_MARKER)?,
                    ) == Some(&[0; 9][..])
                    && bytes
                        .get(transform_start.checked_add(coil_matrix::EXPLICIT_FORM_MARKER)?)
                        == Some(&0) =>
            {
                Some(cadmpeg_f3d_native::records::identity::Located {
                    value: rigid_transform_at(
                        bytes,
                        transform_start.checked_add(coil_matrix::MATRIX)?,
                    )?,
                    offset: u64::try_from(transform_start.checked_add(coil_matrix::MATRIX)?)
                        .ok()?,
                })
            }
            _ => return None,
        };
        if explicit_transform
            .as_ref()
            .is_some_and(|matrix| !matrix.value.is_right_handed())
        {
            return None;
        }
        let persistent_frame = parse_entity_selection_frame(
            bytes,
            selection_record_index,
            u64::try_from(selection_start).ok()?,
            selection_class_tag,
        );
        let persistent_selection = persistent_frame.and_then(|selection| {
            Some(DesignCoilSelection::Persistent {
                asset_id: selection.asset_id.try_into().ok()?,
                context_id: selection.context_id.try_into().ok()?,
                serialization_form: selection.serialization_form,
                identity_record_index: selection.identity_record_index,
                primary_identity: selection.primary_identity,
                secondary: selection.secondary.map(|identity| {
                    cadmpeg_f3d_native::records::identity::DesignSecondaryIdentity {
                        identity: identity.identity.value,
                        curve_identity: identity.curve_identity.map(|identity| identity.value),
                    }
                }),
            })
        });
        let selection = match persistent_selection {
            Some(selection) => selection,
            None => match exact_coil_face_selection(
                ctx,
                bytes,
                records,
                scope,
                (selection_record_index, selection_start, selection_class_tag),
                transform_start,
                (recipes, entry_name, losses),
            ) {
                Ok(Some(selection)) => selection,
                Ok(None) => return None,
                Err(error) => return Some(Err(error)),
            },
        };
        Some(Ok(DesignCoilPlacement {
            selection_record_index,
            selection_record_byte_offset: u64::try_from(selection_start).ok()?,
            selection_class_tag: crate::design::decode::text::class_tag_from_view(
                selection_class_tag,
            )
            .ok()?,
            selection,
            transform_record_index,
            transform_record_byte_offset: u64::try_from(transform_start).ok()?,
            transform_class_tag: crate::design::decode::text::class_tag_from_view(
                transform_class_tag,
            )
            .ok()?,
            explicit_transform,
        }))
    })()
    .transpose()
}

fn exact_coil_modern_placement_matrix_frame(
    bytes: &[u8],
    start: usize,
    paired_at: usize,
    selection_record_index: u32,
    transform_record_index: u32,
    scope_record_index: u32,
) -> bool {
    (|| {
        let at = |offset: usize| start.checked_add(offset);
        Some(
            paired_at.checked_sub(start) == Some(coil_modern_matrix::LEN)
                && bytes.get(at(11)?..at(coil_modern_matrix::MATRIX)?) == Some(&[0; 39][..])
                && bytes.get(
                    at(coil_modern_matrix::MATRIX)?.checked_add(16 * 8)?
                        ..at(coil_modern_matrix::CONSTANT_512)?,
                ) == Some(&[0; 26][..])
                && View::u32_le_at(bytes, at(coil_modern_matrix::CONSTANT_512)?) == Some(512)
                && bytes.get(
                    at(coil_modern_matrix::CONSTANT_512)?.checked_add(4)?
                        ..at(coil_modern_matrix::CONSTANT_256)?,
                ) == Some(&[0; 4][..])
                && View::u32_le_at(bytes, at(coil_modern_matrix::CONSTANT_256)?) == Some(256)
                && bytes.get(
                    at(coil_modern_matrix::CONSTANT_256)?.checked_add(4)?
                        ..at(coil_modern_matrix::SELECTION_REFERENCE)?,
                ) == Some(&[0; 1][..])
                && marked_record_reference(bytes, at(coil_modern_matrix::SELECTION_REFERENCE)?)
                    == Some(selection_record_index)
                && bytes.get(
                    at(coil_modern_matrix::SELECTION_REFERENCE)?.checked_add(11)?
                        ..at(coil_modern_matrix::SELECTION_FLAG)?,
                ) == Some(&[0; 2][..])
                && View::u32_le_at(bytes, at(coil_modern_matrix::SELECTION_FLAG)?) == Some(1)
                && marked_record_reference(bytes, at(coil_modern_matrix::AUXILIARY_REFERENCE)?)
                    == transform_record_index.checked_add(25)
                && bytes.get(
                    at(coil_modern_matrix::AUXILIARY_REFERENCE)?.checked_add(11)?
                        ..at(coil_modern_matrix::CONSTANT_1024)?,
                ) == Some(&[0; 3][..])
                && View::u64_le_at(bytes, at(coil_modern_matrix::CONSTANT_1024)?) == Some(1024)
                && View::u64_le_at(bytes, at(coil_modern_matrix::IDENTITY_LANE_PREFIX)?)
                    == Some(0x7000_0000_0000_0000)
                && bytes.get(
                    at(coil_modern_matrix::IDENTITY_LANE_PREFIX)?.checked_add(8)?
                        ..at(coil_modern_matrix::IDENTITY_LANE)?,
                ) == Some(&[0; 4][..])
                && View::u64_le_at(bytes, at(coil_modern_matrix::IDENTITY_LANE)?)
                    .is_some_and(|value| value >> 56 == 0x70)
                && bytes.get(
                    at(coil_modern_matrix::IDENTITY_LANE)?.checked_add(8)?
                        ..at(coil_modern_matrix::SUCCESSOR_REFERENCE)?,
                ) == Some(&[0; 3][..])
                && crate::design::decode::operands::tail_marker::exact_selection_close(
                    bytes,
                    at(coil_modern_matrix::SUCCESSOR_REFERENCE)?,
                    transform_record_index,
                    scope_record_index,
                    Some(at(coil_modern_matrix::OWNER_REFERENCE)?.checked_add(11)?),
                )
                .is_some_and(|close| close.separator == [0, 0]),
        )
    })()
    .unwrap_or(false)
}

const _: () = assert!(
    coil_modern_matrix::PREDECESSOR_REFERENCE == coil_modern_matrix::SUCCESSOR_REFERENCE + 13
        && coil_modern_matrix::OWNER_REFERENCE == coil_modern_matrix::PREDECESSOR_REFERENCE + 12
);

fn exact_coil_legacy_identity_frame(
    bytes: &[u8],
    start: usize,
    paired_at: usize,
    selection_record_index: u32,
    transform_record_index: u32,
    scope_record_index: u32,
) -> bool {
    (|| {
        let at = |offset: usize| start.checked_add(offset);
        let auxiliary_record_index =
            marked_record_reference(bytes, at(coil_legacy_identity::AUXILIARY_REFERENCE_MARKER)?)?;
        Some(
            paired_at.checked_sub(start) == Some(coil_legacy_identity::LEN)
                && bytes.get(at(11)?..at(coil_legacy_identity::LEADING_REFERENCE_MARKER)?)
                    == Some(&[0; 37][..])
                && marked_record_reference(
                    bytes,
                    at(coil_legacy_identity::LEADING_REFERENCE_MARKER)?,
                ) == Some(0)
                && bytes.get(
                    at(coil_legacy_identity::LEADING_REFERENCE_MARKER)?.checked_add(11)?
                        ..at(coil_legacy_identity::PROLOGUE_VALUE)?,
                ) == Some(&[0; 17][..])
                && View::u32_le_at(bytes, at(coil_legacy_identity::PROLOGUE_VALUE)?) == Some(2)
                && bytes.get(
                    at(coil_legacy_identity::PROLOGUE_VALUE)?.checked_add(4)?
                        ..at(coil_legacy_identity::PROLOGUE_FLAG)?,
                ) == Some(&[0; 4][..])
                && View::u32_le_at(bytes, at(coil_legacy_identity::PROLOGUE_FLAG)?) == Some(1)
                && marked_record_reference(
                    bytes,
                    at(coil_legacy_identity::SELECTION_REFERENCE_MARKER)?,
                ) == Some(selection_record_index)
                && bytes.get(
                    at(coil_legacy_identity::SELECTION_RECORD_INDEX)?.checked_add(4)?
                        ..at(coil_legacy_identity::SELECTION_REFERENCE_MARKER)?.checked_add(11)?,
                ) == Some(&[0; 6][..])
                && bytes.get(
                    at(coil_legacy_identity::SELECTION_REFERENCE_MARKER)?.checked_add(11)?
                        ..at(coil_legacy_identity::SELECTION_FLAG)?,
                ) == Some(&[0; 2][..])
                && View::u32_le_at(bytes, at(coil_legacy_identity::SELECTION_FLAG)?) == Some(1)
                && auxiliary_record_index != 0
                && auxiliary_record_index != selection_record_index
                && auxiliary_record_index != transform_record_index
                && auxiliary_record_index != scope_record_index
                && bytes.get(
                    at(coil_legacy_identity::AUXILIARY_REFERENCE_MARKER)?.checked_add(5)?
                        ..at(coil_legacy_identity::AUXILIARY_REFERENCE_MARKER)?.checked_add(11)?,
                ) == Some(&[0; 6][..])
                && bytes.get(
                    at(coil_legacy_identity::AUXILIARY_REFERENCE_MARKER)?.checked_add(11)?
                        ..at(coil_legacy_identity::TAIL_VALUE)?,
                ) == Some(&[0; 4][..])
                && View::u32_le_at(bytes, at(coil_legacy_identity::TAIL_VALUE)?) == Some(4)
                && bytes.get(
                    at(coil_legacy_identity::TAIL_VALUE)?.checked_add(4)?
                        ..at(coil_legacy_identity::INTERMEDIATE_SELECTOR)?,
                ) == Some(&[0; 10][..])
                && View::u32_le_at(bytes, at(coil_legacy_identity::INTERMEDIATE_SELECTOR)?)
                    == Some(109)
                && View::f64_le_at(bytes, at(coil_legacy_identity::CARRIER_SCALAR)?)
                    .is_some_and(|value| value.is_finite() && value > 0.0)
                && View::u32_le_at(bytes, at(coil_legacy_identity::TAIL_SELECTOR)?) == Some(109)
                && crate::design::decode::operands::tail_marker::exact_selection_close(
                    bytes,
                    at(coil_legacy_identity::SUCCESSOR_REFERENCE_MARKER)?,
                    transform_record_index,
                    scope_record_index,
                    Some(at(coil_legacy_identity::OWNER_REFERENCE_MARKER)?.checked_add(11)?),
                )
                .is_some_and(|close| close.separator == [0, 0]),
        )
    })()
    .unwrap_or(false)
}

const _: () = assert!(
    coil_legacy_identity::PREDECESSOR_REFERENCE_MARKER
        == coil_legacy_identity::SUCCESSOR_REFERENCE_MARKER + 13
        && coil_legacy_identity::OWNER_REFERENCE_MARKER
            == coil_legacy_identity::PREDECESSOR_REFERENCE_MARKER + 12
);

fn exact_coil_face_selection(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    scope: &DesignParameterScope,
    (selection_record_index, selection_start, selection_class_tag): (u32, usize, &str),
    transform_start: usize,
    (recipes, entry_name, losses): (&[ConstructionRecipe], &str, &mut Vec<LossNote>),
) -> Result<Option<DesignCoilSelection>, CodecError> {
    (|| {
        let prefix = parse_entity_selection_prefix(bytes, selection_start, selection_record_index)?;
        let id = scope.id.clone();
        let header = DesignRecordHeader {
            id,
            byte_offset: u64::try_from(selection_start).ok()?,
            class_tag: selection_class_tag.to_owned().try_into().ok()?,
            record_index: selection_record_index,
        };
        let recipe_index = RecipeIndex::new(recipes);
        let face = parse_face_operand_with_index(
            ctx,
            bytes,
            records,
            crate::design::decode::operands::face_operand_frames::FaceOperandFrame {
                registered_frame: None,
                scope,
                scope_reference_ordinal: 0,
                group_ownership: None,
                next_byte_offset: Some(u64::try_from(transform_start).ok()?),
                header: &header,
            },
            &recipe_index,
        )?;
        let face = match recover_face_operand(face, losses, entry_name, &header) {
            Ok(face) => face?,
            Err(error) => return Some(Err(error)),
        };
        if face.next_byte_offset() != u64::try_from(transform_start).ok()? {
            return None;
        }
        let recipe = recipes.iter().find(|recipe| recipe.id == face.recipe_id)?;
        let recipe_id = recipe.id.clone();
        Some(Ok(DesignCoilSelection::FaceRecipe {
            asset_id: prefix.asset_id.try_into().ok()?,
            context_id: prefix.context_id.try_into().ok()?,
            serialization_form: prefix.serialization_form,
            recipe_record_index: face.recipe_record_index(),
            recipe_record_byte_offset: face.recipe_record_byte_offset(),
            recipe_id,
            recipe_kind: scope::DesignFaceRecipeKind::try_from(recipe.kind).ok()?,
            design: recipe.design.as_ref().map(|design| {
                cadmpeg_f3d_native::records::recipes::ConstructionRecipeDesign {
                    id: design.id.value.clone(),
                    selector: design.selector,
                }
            }),
        }))
    })()
    .transpose()
}

pub(super) fn exact_coil_discriminators(
    bytes: &[u8],
    start: usize,
    paired_at: usize,
    kind: &scope::DesignFeatureKind,
    reference_members: &[u32],
) -> Option<CoilDiscriminators> {
    fixed_lane_discriminators(bytes, start, paired_at, kind, reference_members).or_else(|| {
        slotted::read(bytes, start, paired_at, kind, reference_members)
            .map(|coil| coil.discriminators)
    })
}

fn fixed_lane_discriminators(
    bytes: &[u8],
    start: usize,
    paired_at: usize,
    kind: &scope::DesignFeatureKind,
    reference_members: &[u32],
) -> Option<CoilDiscriminators> {
    if let Some((frame_length, shift)) =
        long_coil_frame(bytes, start, paired_at, kind, reference_members)
    {
        return exact_long_coil_discriminators(bytes, start, frame_length, shift);
    }
    let ten_reference =
        exact_ten_reference_compact_coil(bytes, start, paired_at, kind, reference_members);
    let operation_offset = start.checked_add(if ten_reference {
        coil_ten::OPERATION
    } else {
        coil_compact::OPERATION
    })?;
    let operation = match (kind, View::u32_le_at(bytes, operation_offset)?) {
        (_, code) if ten_reference => DesignExtrudeOperation::from_code(code)
            .filter(|operation| *operation != DesignExtrudeOperation::NewBody)?,
        (&scope::DesignFeatureKind::CoilPrimitive, _)
            if !COMPACT_COIL_REFERENCE_COUNTS.contains(&reference_members.len()) =>
        {
            return None
        }
        (&scope::DesignFeatureKind::SpirePrimitive, code) => {
            DesignExtrudeOperation::from_code(code)?
        }
        (&scope::DesignFeatureKind::CoilPrimitive, 1) => DesignExtrudeOperation::NewBody,
        _ => return None,
    };
    // SpirePrimitive stores the clockwise Boolean; the compact dialect stores
    // the left-hand Boolean, so a right-hand coil travels clockwise viewed
    // along its positive axis.
    let (clockwise_offset, left_hand) = match kind {
        scope::DesignFeatureKind::SpirePrimitive => {
            (start.checked_add(coil_compact::CLOCKWISE)?, false)
        }
        scope::DesignFeatureKind::CoilPrimitive => {
            (start.checked_add(coil_compact::LEFT_HAND)?, true)
        }
        _ => return None,
    };
    let mut direction = View::over_retained(bytes);
    direction.seek(clockwise_offset)?;
    let clockwise = match (direction.u8()?, left_hand) {
        (0, false) | (1, true) => false,
        (1, false) | (0, true) => true,
        _ => return None,
    };
    let structural_constant = match kind {
        scope::DesignFeatureKind::SpirePrimitive => Some(2),
        scope::DesignFeatureKind::CoilPrimitive if ten_reference => None,
        scope::DesignFeatureKind::CoilPrimitive => Some(4),
        _ => return None,
    };
    if structural_constant.is_some_and(|constant| {
        start
            .checked_add(coil_compact::STRUCTURAL_CONSTANT)
            .and_then(|at| View::u32_le_at(bytes, at))
            != Some(constant)
    }) {
        return None;
    }
    let extent_offset = start.checked_add(coil_compact::EXTENT)?;
    let extent = match View::u32_le_at(bytes, extent_offset)? {
        1 => DesignCoilExtent::RevolutionsHeight,
        2 => DesignCoilExtent::RevolutionsPitch,
        3 => DesignCoilExtent::HeightPitch,
        4 => DesignCoilExtent::Spiral,
        _ => return None,
    };
    let section_offset = start.checked_add(coil_compact::SECTION_PLACEMENT)?;
    let section_placement_offset = start.checked_add(coil_compact::SECTION_SHAPE)?;
    let (section_value_offset, section_placement_value_offset) = match kind {
        scope::DesignFeatureKind::CoilPrimitive => (section_placement_offset, section_offset),
        _ => (section_offset, section_placement_offset),
    };
    let (section, section_placement) = match kind {
        scope::DesignFeatureKind::SpirePrimitive => (
            match View::u32_le_at(bytes, section_offset)? {
                0 => DesignCoilSection::Circular,
                1 => DesignCoilSection::Square,
                2 => DesignCoilSection::ExternalTriangle,
                3 => DesignCoilSection::InternalTriangle,
                _ => return None,
            },
            match View::u32_le_at(bytes, section_placement_offset)? {
                4 => DesignCoilSectionPlacement::Inside,
                _ => return None,
            },
        ),
        // The compact Coil dialect stores the two discriminators in the
        // opposite lanes from SpirePrimitive: position at offset 92 and
        // section shape at offset 107.
        scope::DesignFeatureKind::CoilPrimitive => (
            coil_section_shape(View::u32_le_at(bytes, section_placement_offset)?)?,
            coil_section_placement(View::u32_le_at(bytes, section_offset)?)?,
        ),
        _ => return None,
    };
    Some(CoilDiscriminators {
        operation,
        operation_offset: u64_from_index(operation_offset),
        extent: Some(
            cadmpeg_f3d_native::records::identity::MaybeRecordedValue::Located(
                cadmpeg_f3d_native::records::identity::RecordedValue {
                    value: extent,
                    offset: u64_from_index(extent_offset),
                },
            ),
        ),
        section: Some(section),
        section_offset: Some(u64_from_index(section_value_offset)),
        section_placement: Some(section_placement),
        section_placement_offset: Some(u64_from_index(section_placement_value_offset)),
        clockwise,
        clockwise_offset: Some(u64_from_index(clockwise_offset)),
    })
}

fn exact_ten_reference_compact_coil(
    bytes: &[u8],
    start: usize,
    paired_at: usize,
    kind: &scope::DesignFeatureKind,
    reference_members: &[u32],
) -> bool {
    (|| {
        let frame_length = paired_at.checked_sub(start)?;
        let at = |relative: usize| start.checked_add(relative);
        let member = |relative: usize| {
            marked_record_reference(bytes, at(relative)?)
                .filter(|reference| reference_members.contains(reference))
        };
        let zero_run = at(coil_ten::ZERO_RUN_9)?..at(coil_ten::FORM_CONSTANT)?;
        let unflagged = member(coil_ten::SECOND_MEMBER_REFERENCE).is_some()
            && match frame_length {
                TEN_REFERENCE_COMPACT_FRAME => {
                    bytes.get(at(coil_ten::TRAILING_FLAGS)?..at(coil_ten::TRAILING_FLAGS + 2)?)?
                        == [1, 0]
                }
                coil_short::LEN => {
                    bytes.get(at(coil_short::CONTROL_BYTES)?..at(coil_short::CONTROL_BYTES + 2)?)?
                        == coil_short::CONTROL_BYTES_VALUE
                }
                _ => false,
            };
        let flagged = frame_length == TEN_REFERENCE_COMPACT_FRAME
            && bytes.get(
                at(coil_ten_flagged::LEADING_FLAGS)?..at(coil_ten_flagged::LEADING_FLAGS + 2)?,
            )? == [0, 1]
            && member(coil_ten_flagged::SECOND_MEMBER_REFERENCE).is_some();
        Some(
            *kind == scope::DesignFeatureKind::CoilPrimitive
                && reference_members.len() == 10
                && matches!(frame_length, TEN_REFERENCE_COMPACT_FRAME | coil_short::LEN)
                && zeros_in(bytes, zero_run)
                && View::u32_le_at(bytes, at(coil_ten::FORM_CONSTANT)?)?
                    == coil_ten::FORM_CONSTANT_VALUE
                && member(coil_ten::FIRST_MEMBER_REFERENCE).is_some()
                && (unflagged || flagged),
        )
    })()
    .unwrap_or(false)
}

fn long_coil_shift(bytes: &[u8], start: usize) -> Option<usize> {
    let left_hand = empty_prologue_end(bytes, start)?;
    (*bytes.get(left_hand)? <= 1).then(|| {
        left_hand
            .checked_sub(start)?
            .checked_sub(coil_long::LEFT_HAND)
    })?
}

fn long_coil_frame(
    bytes: &[u8],
    start: usize,
    paired_at: usize,
    kind: &scope::DesignFeatureKind,
    reference_members: &[u32],
) -> Option<(usize, usize)> {
    if *kind != scope::DesignFeatureKind::CoilPrimitive
        || !matches!(reference_members.len(), 8 | 10)
    {
        return None;
    }
    let frame_length = paired_at.checked_sub(start)?;
    let shift = long_coil_shift(bytes, start)?;
    let at = |offset: usize| start.checked_add(offset)?.checked_add(shift);
    let repeated = [
        marked_record_reference(bytes, at(coil_long::FIFTH_REFERENCE)?)?,
        marked_record_reference(bytes, at(coil_long::NINTH_REFERENCE)?)?,
    ];
    let orders: &[[usize; 2]] = if reference_members.len() == 10 {
        &[[4, 8], [2, 6]]
    } else {
        &[[2, 6]]
    };
    let ordered = orders.iter().any(|ordinals| {
        ordinals
            .iter()
            .zip(repeated)
            .all(|(ordinal, record)| reference_members.get(*ordinal) == Some(&record))
    });
    if !matches!(
        (shift, frame_length, reference_members.len()),
        (0, 450 | 572 | 573 | 578, 10) | (4, 582, 10) | (4, 560, 8)
    ) || View::u32_le_at(bytes, at(coil_long::STRUCTURAL_CONSTANT)?)? != 1
        || !ordered
    {
        return None;
    }
    Some((frame_length, shift))
}

fn exact_long_coil_discriminators(
    bytes: &[u8],
    start: usize,
    frame_length: usize,
    shift: usize,
) -> Option<CoilDiscriminators> {
    let matrix_form = matches!(frame_length, 560 | 572 | 573 | 578 | 582)
        && exact_long_coil_matrix(bytes, start.checked_add(shift)?);
    let operation_at = start
        .checked_add(coil_long::OPERATION)?
        .checked_add(shift)?;
    let operation = extrude_operation_at(bytes, operation_at)?;
    let left_hand_at = start
        .checked_add(coil_long::LEFT_HAND)?
        .checked_add(shift)?;
    let new_body = operation == DesignExtrudeOperation::NewBody;
    let admitted = match frame_length {
        450 => !new_body,
        572 | 573 | 578 | 582 => matrix_form && !new_body,
        560 => matrix_form && new_body,
        _ => false,
    };
    if !admitted {
        return None;
    }
    let (section, section_offset, section_placement, section_placement_offset) = if matrix_form {
        let (placement_at, shape_at) = if frame_length == 572 {
            (
                coil_boolean_section::SECTION_PLACEMENT,
                coil_boolean_section::SECTION_SHAPE,
            )
        } else {
            (
                coil_matrix_578_section::SECTION_PLACEMENT,
                coil_matrix_578_section::SECTION_SHAPE,
            )
        };
        let placement_at = start.checked_add(placement_at)?.checked_add(shift)?;
        let shape_at = start.checked_add(shape_at)?.checked_add(shift)?;
        let placement = coil_section_placement(View::u32_le_at(bytes, placement_at)?);
        let section = coil_section_shape(View::u32_le_at(bytes, shape_at)?);
        (
            section,
            section.map(|_| u64_from_index(shape_at)),
            placement,
            placement.map(|_| u64_from_index(placement_at)),
        )
    } else {
        (
            Some(DesignCoilSection::Circular),
            None,
            Some(DesignCoilSectionPlacement::Inside),
            None,
        )
    };
    Some(CoilDiscriminators {
        operation,
        operation_offset: u64::try_from(operation_at).ok()?,
        extent: None,
        section,
        section_offset,
        section_placement,
        section_placement_offset,
        clockwise: *bytes.get(left_hand_at)? == 0,
        clockwise_offset: Some(u64::try_from(left_hand_at).ok()?),
    })
}

fn exact_long_coil_matrix(bytes: &[u8], start: usize) -> bool {
    let Some(values) = start
        .checked_add(77)
        .and_then(|at| f64s_at::<16>(bytes, at))
    else {
        return false;
    };
    values.iter().all(|value| value.is_finite())
        && values[12..15].iter().all(|value| *value == 0.0)
        && values[15] == 1.0
}

pub(super) fn exact_scope_coil_transform(
    bytes: &[u8],
    start: usize,
    paired_at: usize,
    kind: &scope::DesignFeatureKind,
    reference_members: &[u32],
) -> Option<coil::DesignCoilTransform> {
    exact_long_coil_transform(bytes, start, paired_at, kind, reference_members)
        .or_else(|| slotted::read(bytes, start, paired_at, kind, reference_members)?.transform)
}

fn exact_long_coil_transform(
    bytes: &[u8],
    start: usize,
    paired_at: usize,
    kind: &scope::DesignFeatureKind,
    reference_members: &[u32],
) -> Option<coil::DesignCoilTransform> {
    let shift = match (paired_at.checked_sub(start)?, reference_members.len()) {
        (572 | 573 | 578, 10) => 0,
        (582, 10) | (560, 8) => long_coil_shift(bytes, start).filter(|shift| *shift != 0)?,
        _ => return None,
    };
    if *kind != scope::DesignFeatureKind::CoilPrimitive {
        return None;
    }
    let shifted = start.checked_add(shift)?;
    let transform = exact_long_coil_transform_values(bytes, shifted)?;
    Some(coil::DesignCoilTransform {
        transform,
        transform_offset: u64::try_from(shifted.checked_add(77)?).ok()?,
    })
}

fn exact_long_coil_transform_values(
    bytes: &[u8],
    start: usize,
) -> Option<cadmpeg_f3d_native::records::sketch_placement::SketchPlacementMatrix> {
    let transform = rigid_transform_at(bytes, start.checked_add(77)?)?;
    (exact_long_coil_matrix(bytes, start) && transform.is_right_handed()).then_some(transform)
}

pub(super) fn bind_coil_extent_from_parameters(
    scope: &mut DesignParameterScope,
    parameters: &[DesignParameter],
    parameter_owners: &[cadmpeg_f3d_native::records::parameters::DesignParameterOwner],
) {
    if scope.kind() != scope::DesignFeatureKind::CoilPrimitive || scope.coil_extent().is_some() {
        return;
    }
    let Some(stream) = native_stream(&scope.id) else {
        return;
    };
    let owned_kinds = scope.owners_among(parameter_owners).filter_map(|owner| {
        parameters
            .iter()
            .find(|parameter| {
                native_stream(&parameter.id) == Some(stream)
                    && parameter.record_index == owner.parameter_record_index()
            })
            .map(|parameter| parameter.source_kind().as_str())
    });
    let mut kinds = [""; 5];
    let mut count = 0_usize;
    for kind in owned_kinds {
        let Some(slot) = kinds.get_mut(count) else {
            return;
        };
        *slot = kind;
        let Some(next) = count.checked_add(1) else {
            return;
        };
        count = next;
    }
    kinds[..count].sort_unstable();
    let extent = match &kinds[..count] {
        ["Diameter", "Height", "Revolutions", "SectionSize", "TaperAngle"] => {
            Some(DesignCoilExtent::RevolutionsHeight)
        }
        ["Diameter", "Pitch", "Revolutions", "SectionSize", "TaperAngle"] => {
            Some(DesignCoilExtent::RevolutionsPitch)
        }
        ["Diameter", "Height", "Pitch", "SectionSize", "TaperAngle"] => {
            Some(DesignCoilExtent::HeightPitch)
        }
        ["Diameter", "Pitch", "Revolutions", "SectionSize"] => Some(DesignCoilExtent::Spiral),
        _ => None,
    };
    if let Some(extent) = extent {
        if let scope::DesignScopePayloadMut::SpirePrimitive(slot)
        | scope::DesignScopePayloadMut::CoilPrimitive(slot) = scope.payload_mut()
        {
            slot.get_or_insert_with(Default::default).extent =
                Some(cadmpeg_f3d_native::records::identity::MaybeRecordedValue::Unlocated(extent));
        }
    }
}

#[cfg(test)]
mod section_words {
    use super::{coil_section_placement, coil_section_shape};
    use cadmpeg_f3d_native::records::feature::coil::{
        DesignCoilSection, DesignCoilSectionPlacement,
    };

    #[test]
    fn stored_coil_words_name_section_position_and_shape() {
        assert_eq!(
            coil_section_placement(1),
            Some(DesignCoilSectionPlacement::Inside)
        );
        assert_eq!(
            coil_section_placement(2),
            Some(DesignCoilSectionPlacement::Center)
        );
        assert_eq!(
            coil_section_placement(3),
            Some(DesignCoilSectionPlacement::Outside)
        );
        assert_eq!(coil_section_placement(0), None);
        assert_eq!(coil_section_placement(4), None);
        assert_eq!(coil_section_shape(1), Some(DesignCoilSection::Circular));
        assert_eq!(coil_section_shape(2), Some(DesignCoilSection::Square));
        assert_eq!(
            coil_section_shape(3),
            Some(DesignCoilSection::ExternalTriangle)
        );
        assert_eq!(
            coil_section_shape(4),
            Some(DesignCoilSection::InternalTriangle)
        );
        assert_eq!(coil_section_shape(0), None);
    }
}

#[cfg(test)]
mod tests;
