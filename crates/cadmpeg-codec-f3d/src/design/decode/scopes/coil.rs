// SPDX-License-Identifier: Apache-2.0
//! Exact coil placements, discriminators and coil extents.

use cadmpeg_core::decode::u64_from_index;

use super::shared_frames::exact_indexed_header_at;
use super::shared_frames::marked_record_reference;
use crate::bytes::f64s_at;
use crate::bytes::lp_ascii_filtered_view;
use crate::design::decode::operands::entity_selections::parse_entity_selection_frame;
use crate::design::decode::operands::entity_selections::parse_entity_selection_prefix;
use crate::design::decode::operands::face_operand_frames::parse_face_operand;
use crate::ids::native_stream;
use crate::layout::coil_compact_placement_identity_frame as coil_identity;
use crate::layout::coil_compact_placement_matrix_frame as coil_matrix;
use crate::layout::coil_compact_placement_owner_identity_frame as coil_owner_identity;
use crate::layout::coil_compact_scope_discriminators as coil_compact;
use crate::layout::coil_legacy_placement_identity_frame as coil_legacy_identity;
use crate::layout::coil_long_scope_fixed_prologue as coil_long;
use crate::layout::coil_matrix_boolean_section as coil_boolean_section;
use crate::layout::coil_matrix_new_body_section as coil_new_body_section;
use crate::layout::coil_modern_placement_matrix_frame as coil_modern_matrix;
use crate::layout::coil_prefixed_long_scope_prologue as coil_prefixed_long;
use crate::layout::coil_short_ten_reference_compact_scope as coil_short;
use crate::layout::coil_ten_reference_compact_prologue as coil_ten;
use crate::layout::coil_ten_reference_flagged_prologue_tail as coil_ten_flagged;
use crate::metastream::IndexedRecordOffsets;
use crate::records::decal::DesignRecordHeader;
use crate::records::feature::coil;
use crate::records::feature::coil::DesignCoilExtent;
use crate::records::feature::coil::DesignCoilPlacement;
use crate::records::feature::coil::DesignCoilSection;
use crate::records::feature::coil::DesignCoilSectionPlacement;
use crate::records::feature::coil::DesignCoilSelection;
use crate::records::feature::extrude::DesignExtrudeOperation;
use crate::records::feature::scope;
use crate::records::feature::scope::DesignParameterScope;
use crate::records::parameters::DesignParameter;
use crate::records::recipes::ConstructionRecipe;
use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;

/// Frame length of the ten-reference `CoilPrimitive` form with compact
/// discriminator lanes.
const TEN_REFERENCE_COMPACT_FRAME: usize = 466;

/// Ordered reference counts of the compact `CoilPrimitive` form.
const COMPACT_COIL_REFERENCE_COUNTS: [usize; 2] = [7, 8];

const EPS_SCOPES_VALID_RIGHT_HANDED_COIL_TRANSFORM_E10: f64 = 1.0e-10;

/// Decode the fixed discriminator block of the closed Coil scope forms.
///
/// A scope whose envelope is valid but whose Coil dialect is not recognized
/// still belongs in the native arena. Returning `None` here leaves its
/// family-local fields unset without discarding the ordered references and
/// byte span that preserve the unsupported form.
pub(super) struct CoilDiscriminators {
    pub(super) operation: DesignExtrudeOperation,
    pub(super) operation_offset: u64,
    pub(super) extent: Option<crate::records::identity::MaybeRecordedValue<DesignCoilExtent>>,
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
    recipes: &[ConstructionRecipe],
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
        let mut selection_frames = records.frames(selection_record_index);
        let (selection_start, _) = selection_frames.next()?;
        if selection_frames.next().is_some() {
            return None;
        }
        let (selection_class_tag, selection_after_tag) =
            lp_ascii_filtered_view(bytes, selection_start, 3..=3, u8::is_ascii_digit)?;
        if selection_after_tag != selection_start.checked_add(7)?
            || View::u32_le_at(bytes, selection_after_tag)? != selection_record_index
        {
            return None;
        }
        let mut transform_frames = records.frames(transform_record_index);
        let (transform_start, transform_paired) = transform_frames.next()?;
        if transform_frames.next().is_some() {
            return None;
        }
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
                let values = f64s_at::<16>(
                    bytes,
                    transform_start.checked_add(coil_modern_matrix::MATRIX)?,
                )?;
                let mut transform = [[0.0; 4]; 4];
                for (ordinal, value) in values.into_iter().enumerate() {
                    transform[ordinal / 4][ordinal % 4] = value;
                }
                Some(crate::records::identity::Located {
                    value: crate::records::sketch_placement::SketchPlacementMatrix::try_from(
                        transform,
                    )
                    .ok()?,
                    offset: u64::try_from(transform_start.checked_add(coil_modern_matrix::MATRIX)?)
                        .ok()?,
                })
            }
            coil_identity::LEN
                if bytes.get(transform_start + coil_identity::PLACEMENT_MARKER) == Some(&1)
                    && bytes.get(
                        transform_start + coil_identity::IDENTITY_ZERO_RUN
                            ..transform_start + coil_identity::IDENTITY_MARKER,
                    ) == Some(&[0; 9][..])
                    && bytes.get(transform_start + coil_identity::IDENTITY_MARKER) == Some(&1) =>
            {
                None
            }
            coil_owner_identity::LEN
                if bytes.get(transform_start + coil_identity::PLACEMENT_MARKER) == Some(&1)
                    && bytes.get(
                        transform_start + coil_identity::IDENTITY_ZERO_RUN
                            ..transform_start + coil_identity::IDENTITY_MARKER,
                    ) == Some(&[0; 9][..])
                    && bytes.get(transform_start + coil_identity::IDENTITY_MARKER) == Some(&1)
                    && bytes.get(
                        transform_start + coil_identity::LEN
                            ..transform_start + coil_owner_identity::OWNER_REFERENCE_MARKER,
                    ) == Some(&[0; 9][..])
                    && bytes.get(transform_start + coil_owner_identity::OWNER_REFERENCE_MARKER)
                        == Some(&1)
                    && View::u32_le_at(
                        bytes,
                        transform_start + coil_owner_identity::OWNER_SCOPE_RECORD_INDEX,
                    ) == Some(scope.record_index)
                    && bytes.get(
                        transform_start + coil_owner_identity::OWNER_REFERENCE_TAIL
                            ..transform_start + coil_owner_identity::LEN,
                    ) == Some(&[0; 6][..]) =>
            {
                None
            }
            coil_matrix::LEN
                if bytes.get(transform_start + coil_matrix::PLACEMENT_MARKER) == Some(&1)
                    && bytes.get(
                        transform_start + coil_matrix::EXPLICIT_ZERO_RUN
                            ..transform_start + coil_matrix::EXPLICIT_FORM_MARKER,
                    ) == Some(&[0; 9][..])
                    && bytes.get(transform_start + coil_matrix::EXPLICIT_FORM_MARKER)
                        == Some(&0) =>
            {
                let values =
                    f64s_at::<16>(bytes, transform_start.checked_add(coil_matrix::MATRIX)?)?;
                let mut transform = [[0.0; 4]; 4];
                for (ordinal, value) in values.into_iter().enumerate() {
                    transform[ordinal / 4][ordinal % 4] = value;
                }
                Some(crate::records::identity::Located {
                    value: crate::records::sketch_placement::SketchPlacementMatrix::try_from(
                        transform,
                    )
                    .ok()?,
                    offset: u64::try_from(transform_start.checked_add(coil_matrix::MATRIX)?)
                        .ok()?,
                })
            }
            _ => return None,
        };
        if explicit_transform
            .as_ref()
            .is_some_and(|matrix| !valid_right_handed_coil_transform(&matrix.value))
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
                    crate::records::identity::DesignSecondaryIdentity {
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
                recipes,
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
    paired_at.checked_sub(start) == Some(coil_modern_matrix::LEN)
        && bytes.get(start + 11..start + coil_modern_matrix::MATRIX) == Some(&[0; 39][..])
        && bytes.get(
            start + coil_modern_matrix::MATRIX + 16 * 8..start + coil_modern_matrix::CONSTANT_512,
        ) == Some(&[0; 26][..])
        && View::u32_le_at(bytes, start + coil_modern_matrix::CONSTANT_512) == Some(512)
        && bytes.get(
            start + coil_modern_matrix::CONSTANT_512 + 4..start + coil_modern_matrix::CONSTANT_256,
        ) == Some(&[0; 4][..])
        && View::u32_le_at(bytes, start + coil_modern_matrix::CONSTANT_256) == Some(256)
        && bytes.get(
            start + coil_modern_matrix::CONSTANT_256 + 4
                ..start + coil_modern_matrix::SELECTION_REFERENCE,
        ) == Some(&[0; 1][..])
        && marked_record_reference(bytes, start + coil_modern_matrix::SELECTION_REFERENCE)
            == Some(selection_record_index)
        && bytes.get(
            start + coil_modern_matrix::SELECTION_REFERENCE + 11
                ..start + coil_modern_matrix::SELECTION_FLAG,
        ) == Some(&[0; 2][..])
        && View::u32_le_at(bytes, start + coil_modern_matrix::SELECTION_FLAG) == Some(1)
        && marked_record_reference(bytes, start + coil_modern_matrix::AUXILIARY_REFERENCE)
            == transform_record_index.checked_add(25)
        && bytes.get(
            start + coil_modern_matrix::AUXILIARY_REFERENCE + 11
                ..start + coil_modern_matrix::CONSTANT_1024,
        ) == Some(&[0; 3][..])
        && View::u64_le_at(bytes, start + coil_modern_matrix::CONSTANT_1024) == Some(1024)
        && View::u64_le_at(bytes, start + coil_modern_matrix::IDENTITY_LANE_PREFIX)
            == Some(0x7000_0000_0000_0000)
        && bytes.get(
            start + coil_modern_matrix::IDENTITY_LANE_PREFIX + 8
                ..start + coil_modern_matrix::IDENTITY_LANE,
        ) == Some(&[0; 4][..])
        && View::u64_le_at(bytes, start + coil_modern_matrix::IDENTITY_LANE)
            .is_some_and(|value| value >> 56 == 0x70)
        && bytes.get(
            start + coil_modern_matrix::IDENTITY_LANE + 8
                ..start + coil_modern_matrix::SUCCESSOR_REFERENCE,
        ) == Some(&[0; 3][..])
        && marked_record_reference(bytes, start + coil_modern_matrix::SUCCESSOR_REFERENCE)
            == transform_record_index.checked_add(2)
        && bytes.get(
            start + coil_modern_matrix::SUCCESSOR_REFERENCE + 11
                ..start + coil_modern_matrix::PREDECESSOR_REFERENCE,
        ) == Some(&[0; 2][..])
        && marked_record_reference(bytes, start + coil_modern_matrix::PREDECESSOR_REFERENCE)
            == transform_record_index.checked_add(1)
        && bytes.get(
            start + coil_modern_matrix::PREDECESSOR_REFERENCE + 11
                ..start + coil_modern_matrix::OWNER_REFERENCE,
        ) == Some(&[0; 1][..])
        && marked_record_reference(bytes, start + coil_modern_matrix::OWNER_REFERENCE)
            == Some(scope_record_index)
}

fn exact_coil_legacy_identity_frame(
    bytes: &[u8],
    start: usize,
    paired_at: usize,
    selection_record_index: u32,
    transform_record_index: u32,
    scope_record_index: u32,
) -> bool {
    let Some(auxiliary_record_index) = marked_record_reference(
        bytes,
        start + coil_legacy_identity::AUXILIARY_REFERENCE_MARKER,
    ) else {
        return false;
    };
    paired_at.checked_sub(start) == Some(coil_legacy_identity::LEN)
        && bytes.get(start + 11..start + coil_legacy_identity::LEADING_REFERENCE_MARKER)
            == Some(&[0; 37][..])
        && marked_record_reference(
            bytes,
            start + coil_legacy_identity::LEADING_REFERENCE_MARKER,
        ) == Some(0)
        && bytes.get(
            start + coil_legacy_identity::LEADING_REFERENCE_MARKER + 11
                ..start + coil_legacy_identity::PROLOGUE_VALUE,
        ) == Some(&[0; 17][..])
        && View::u32_le_at(bytes, start + coil_legacy_identity::PROLOGUE_VALUE) == Some(2)
        && bytes.get(
            start + coil_legacy_identity::PROLOGUE_VALUE + 4
                ..start + coil_legacy_identity::PROLOGUE_FLAG,
        ) == Some(&[0; 4][..])
        && View::u32_le_at(bytes, start + coil_legacy_identity::PROLOGUE_FLAG) == Some(1)
        && marked_record_reference(
            bytes,
            start + coil_legacy_identity::SELECTION_REFERENCE_MARKER,
        ) == Some(selection_record_index)
        && bytes.get(
            start + coil_legacy_identity::SELECTION_RECORD_INDEX + 4
                ..start + coil_legacy_identity::SELECTION_REFERENCE_MARKER + 11,
        ) == Some(&[0; 6][..])
        && bytes.get(
            start + coil_legacy_identity::SELECTION_REFERENCE_MARKER + 11
                ..start + coil_legacy_identity::SELECTION_FLAG,
        ) == Some(&[0; 2][..])
        && View::u32_le_at(bytes, start + coil_legacy_identity::SELECTION_FLAG) == Some(1)
        && auxiliary_record_index != 0
        && auxiliary_record_index != selection_record_index
        && auxiliary_record_index != transform_record_index
        && auxiliary_record_index != scope_record_index
        && bytes.get(
            start + coil_legacy_identity::AUXILIARY_REFERENCE_MARKER + 5
                ..start + coil_legacy_identity::AUXILIARY_REFERENCE_MARKER + 11,
        ) == Some(&[0; 6][..])
        && bytes.get(
            start + coil_legacy_identity::AUXILIARY_REFERENCE_MARKER + 11
                ..start + coil_legacy_identity::TAIL_VALUE,
        ) == Some(&[0; 4][..])
        && View::u32_le_at(bytes, start + coil_legacy_identity::TAIL_VALUE) == Some(4)
        && bytes.get(
            start + coil_legacy_identity::TAIL_VALUE + 4
                ..start + coil_legacy_identity::INTERMEDIATE_SELECTOR,
        ) == Some(&[0; 10][..])
        && View::u32_le_at(bytes, start + coil_legacy_identity::INTERMEDIATE_SELECTOR) == Some(109)
        && View::f64_le_at(bytes, start + coil_legacy_identity::CARRIER_SCALAR)
            .is_some_and(|value| value.is_finite() && value > 0.0)
        && View::u32_le_at(bytes, start + coil_legacy_identity::TAIL_SELECTOR) == Some(109)
        && marked_record_reference(
            bytes,
            start + coil_legacy_identity::SUCCESSOR_REFERENCE_MARKER,
        ) == transform_record_index.checked_add(2)
        && bytes.get(
            start + coil_legacy_identity::SUCCESSOR_REFERENCE_MARKER + 11
                ..start + coil_legacy_identity::PREDECESSOR_REFERENCE_MARKER,
        ) == Some(&[0; 2][..])
        && marked_record_reference(
            bytes,
            start + coil_legacy_identity::PREDECESSOR_REFERENCE_MARKER,
        ) == transform_record_index.checked_add(1)
        && bytes.get(
            start + coil_legacy_identity::PREDECESSOR_REFERENCE_MARKER + 5
                ..start + coil_legacy_identity::PREDECESSOR_REFERENCE_MARKER + 11,
        ) == Some(&[0; 6][..])
        && bytes.get(start + coil_legacy_identity::OWNER_REFERENCE_MARKER - 1) == Some(&0)
        && marked_record_reference(bytes, start + coil_legacy_identity::OWNER_REFERENCE_MARKER)
            == Some(scope_record_index)
}

fn exact_coil_face_selection(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    scope: &DesignParameterScope,
    (selection_record_index, selection_start, selection_class_tag): (u32, usize, &str),
    transform_start: usize,
    recipes: &[ConstructionRecipe],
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
        let face = parse_face_operand(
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
            recipes,
        )?;
        let face = match face {
            Ok(face) => face,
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
                crate::records::recipes::ConstructionRecipeDesign {
                    id: design.id.value.clone(),
                    selector: design.selector,
                }
            }),
        }))
    })()
    .transpose()
}

fn valid_right_handed_coil_transform(
    transform: &crate::records::sketch_placement::SketchPlacementMatrix,
) -> bool {
    let radial = [transform[0][0], transform[1][0], transform[2][0]];
    let tangent = [transform[0][1], transform[1][1], transform[2][1]];
    let axis = [transform[0][2], transform[1][2], transform[2][2]];
    let cross = [
        radial[1] * tangent[2] - radial[2] * tangent[1],
        radial[2] * tangent[0] - radial[0] * tangent[2],
        radial[0] * tangent[1] - radial[1] * tangent[0],
    ];
    cross
        .into_iter()
        .zip(axis)
        .map(|(left, right)| left * right)
        .sum::<f64>()
        > 1.0 - EPS_SCOPES_VALID_RIGHT_HANDED_COIL_TRANSFORM_E10
}

pub(super) fn exact_coil_discriminators(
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
        (_, 1) if ten_reference => DesignExtrudeOperation::Join,
        (_, 2) if ten_reference => DesignExtrudeOperation::Cut,
        (_, 3) if ten_reference => DesignExtrudeOperation::Intersect,
        _ if ten_reference => return None,
        (&scope::DesignFeatureKind::CoilPrimitive, _)
            if !COMPACT_COIL_REFERENCE_COUNTS.contains(&reference_members.len()) =>
        {
            return None
        }
        (&scope::DesignFeatureKind::SpirePrimitive, 1) => DesignExtrudeOperation::Join,
        (&scope::DesignFeatureKind::SpirePrimitive, 2) => DesignExtrudeOperation::Cut,
        (&scope::DesignFeatureKind::SpirePrimitive, 3) => DesignExtrudeOperation::Intersect,
        (&scope::DesignFeatureKind::SpirePrimitive, 4)
        | (&scope::DesignFeatureKind::CoilPrimitive, 1) => DesignExtrudeOperation::NewBody,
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
            match View::u32_le_at(bytes, section_placement_offset)? {
                1 => DesignCoilSection::Circular,
                2 => DesignCoilSection::Square,
                3 => DesignCoilSection::ExternalTriangle,
                4 => DesignCoilSection::InternalTriangle,
                _ => return None,
            },
            match View::u32_le_at(bytes, section_offset)? {
                1 => DesignCoilSectionPlacement::Inside,
                2 => DesignCoilSectionPlacement::Center,
                3 => DesignCoilSectionPlacement::Outside,
                _ => return None,
            },
        ),
        _ => return None,
    };
    Some(CoilDiscriminators {
        operation,
        operation_offset: u64_from_index(operation_offset),
        extent: Some(crate::records::identity::MaybeRecordedValue::Located(
            crate::records::identity::RecordedValue {
                value: extent,
                offset: u64_from_index(extent_offset),
            },
        )),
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
                && bytes.get(zero_run)?.iter().all(|byte| *byte == 0)
                && View::u32_le_at(bytes, at(coil_ten::FORM_CONSTANT)?)?
                    == coil_ten::FORM_CONSTANT_VALUE
                && member(coil_ten::FIRST_MEMBER_REFERENCE).is_some()
                && (unflagged || flagged),
        )
    })()
    .unwrap_or(false)
}

/// The distance of the fields of a long Coil prologue from those of the
/// unprefixed form: zero for the unprefixed prologue, four for the prefixed one.
fn long_coil_shift(bytes: &[u8], start: usize) -> Option<usize> {
    let at = |offset: usize| start.checked_add(offset);
    let boolean = |offset: usize| {
        at(offset)
            .and_then(|at| bytes.get(at))
            .is_some_and(|byte| *byte <= 1)
    };
    if bytes.get(at(coil_long::ZERO_RUN_10)?..at(coil_long::LEFT_HAND)?)? == [0; 10]
        && boolean(coil_long::LEFT_HAND)
    {
        return Some(0);
    }
    (bytes.get(at(coil_prefixed_long::ZERO_RUN_9)?..at(coil_prefixed_long::ONE_PREFIX)?)? == [0; 9]
        && View::u32_le_at(bytes, at(coil_prefixed_long::ONE_PREFIX)?)? == 1
        && bytes.get(at(coil_prefixed_long::ZERO_FLAG)?) == Some(&0)
        && boolean(coil_prefixed_long::LEFT_HAND))
    .then_some(coil_prefixed_long::OPERATION - coil_long::OPERATION)
}

/// The frame length and prologue shift of a scope that has the ten-reference
/// long Coil envelope.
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
    // The body-target group and its member precede or follow the other eight
    // ordered references, or the table holds no target group.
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
    let operation_value = View::u32_le_at(bytes, operation_at)?;
    let left_hand_at = start
        .checked_add(coil_long::LEFT_HAND)?
        .checked_add(shift)?;
    let operation = match (frame_length, operation_value) {
        (450, 1) => DesignExtrudeOperation::Join,
        (450, 2) => DesignExtrudeOperation::Cut,
        (450, 3) => DesignExtrudeOperation::Intersect,
        (572 | 573, 1) if matrix_form => DesignExtrudeOperation::Join,
        (572 | 573, 2) if matrix_form => DesignExtrudeOperation::Cut,
        (572 | 573, 3) if matrix_form => DesignExtrudeOperation::Intersect,
        (578 | 582, 1) if matrix_form => DesignExtrudeOperation::Join,
        (578 | 582, 2) if matrix_form => DesignExtrudeOperation::NewBody,
        (560, 4) if matrix_form => DesignExtrudeOperation::NewBody,
        _ => return None,
    };
    let (section, section_offset, section_placement, section_placement_offset) = if matrix_form {
        let (placement_at, shape_at) = if frame_length == 572 {
            (
                coil_boolean_section::SECTION_PLACEMENT,
                coil_boolean_section::SECTION_SHAPE,
            )
        } else {
            (
                coil_new_body_section::SECTION_PLACEMENT,
                coil_new_body_section::SECTION_SHAPE,
            )
        };
        let placement_at = start.checked_add(placement_at)?.checked_add(shift)?;
        let shape_at = start.checked_add(shape_at)?.checked_add(shift)?;
        let placement = match View::u32_le_at(bytes, placement_at)? {
            1 => Some(DesignCoilSectionPlacement::Inside),
            2 => Some(DesignCoilSectionPlacement::Center),
            3 => Some(DesignCoilSectionPlacement::Outside),
            _ => None,
        };
        let section = match View::u32_le_at(bytes, shape_at)? {
            1 => Some(DesignCoilSection::Circular),
            2 => Some(DesignCoilSection::Square),
            3 => Some(DesignCoilSection::ExternalTriangle),
            4 => Some(DesignCoilSection::InternalTriangle),
            _ => None,
        };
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
        // The long form has no extent selector. Its exact owned parameter set
        // supplies the mode after the scope is parsed.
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

pub(super) fn exact_long_coil_transform(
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
) -> Option<crate::records::sketch_placement::SketchPlacementMatrix> {
    let values = f64s_at::<16>(bytes, start.checked_add(77)?)?;
    if !exact_long_coil_matrix(bytes, start) {
        return None;
    }
    let mut transform = [[0.0; 4]; 4];
    for (ordinal, value) in values.into_iter().enumerate() {
        transform[ordinal / 4][ordinal % 4] = value;
    }
    let transform =
        crate::records::sketch_placement::SketchPlacementMatrix::try_from(transform).ok()?;
    valid_right_handed_coil_transform(&transform).then_some(transform)
}

pub(super) fn bind_coil_extent_from_parameters(
    scope: &mut DesignParameterScope,
    parameters: &[DesignParameter],
    parameter_owners: &[crate::records::parameters::DesignParameterOwner],
) {
    if scope.kind() != scope::DesignFeatureKind::CoilPrimitive || scope.coil_extent().is_some() {
        return;
    }
    let Some(stream) = native_stream(&scope.id) else {
        return;
    };
    let owned_kinds = parameter_owners
        .iter()
        .filter(|owner| {
            native_stream(owner.id()) == Some(stream)
                && owner.scope_record_index() == scope.record_index
        })
        .filter_map(|owner| {
            parameters
                .iter()
                .find(|parameter| {
                    native_stream(&parameter.id) == Some(stream)
                        && parameter.record_index == owner.parameter_record_index()
                })
                .map(|parameter| (owner.local_ordinal(), parameter.source_kind().as_str()))
        });
    let mut sorted = [(0, ""); 5];
    let mut count = 0usize;
    for kind in owned_kinds {
        if count == sorted.len() {
            return;
        }
        sorted[count] = kind;
        count += 1;
    }
    sorted[..count].sort_unstable_by_key(|left| left.0);
    let mut kinds = [""; 5];
    for (index, (_, source_kind)) in sorted[..count].iter().enumerate() {
        kinds[index] = source_kind;
    }
    let extent = match &kinds[..count] {
        ["Diameter", "SectionSize", "TaperAngle", "Revolutions", "Height"]
        | ["Diameter", "SectionSize", "TaperAngle", "Height", "Revolutions"] => {
            Some(DesignCoilExtent::RevolutionsHeight)
        }
        ["Diameter", "SectionSize", "TaperAngle", "Revolutions", "Pitch"]
        | ["Diameter", "SectionSize", "TaperAngle", "Pitch", "Revolutions"] => {
            Some(DesignCoilExtent::RevolutionsPitch)
        }
        ["Diameter", "SectionSize", "TaperAngle", "Height", "Pitch"]
        | ["Diameter", "SectionSize", "TaperAngle", "Pitch", "Height"] => {
            Some(DesignCoilExtent::HeightPitch)
        }
        ["Diameter", "SectionSize", "Revolutions", "Pitch"]
        | ["Diameter", "SectionSize", "Pitch", "Revolutions"] => Some(DesignCoilExtent::Spiral),
        _ => None,
    };
    if let Some(extent) = extent {
        if let scope::DesignScopePayloadMut::SpirePrimitive(slot)
        | scope::DesignScopePayloadMut::CoilPrimitive(slot) = scope.payload_mut()
        {
            slot.get_or_insert_with(Default::default).extent = Some(
                crate::records::identity::MaybeRecordedValue::Unlocated(extent),
            );
        }
    }
}

#[cfg(test)]
mod tests;
