// SPDX-License-Identifier: Apache-2.0
//! Vertex, recipe, and edge operand parse.

use super::edge_operands::edge_recipe_terminal_delta;
use super::entity_selections::parse_entity_selection_frame;
use super::recipe_structure::{
    edge_recipe_local_topology_references, edge_recipe_structure_within, RECIPE_SIDE_SEARCH_WORK,
};
use super::tail_marker::{nested_record, NESTED_AFTER_MARKER};
use crate::design::decode::dimension_frames::{
    contiguous_i32_program, decode_recipe_references, recipe_record_prefix,
};
use crate::layout::indexed_design_record_header as indexed_header;
use crate::metastream::{indexed_record_offsets, next_indexed_record_offset, IndexedRecordOffsets};
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_f3d_native::bytes::lp_ascii_filtered_view;
use cadmpeg_f3d_native::ids::native_stream;
use cadmpeg_f3d_native::records::decal::DesignRecordHeader;
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
use cadmpeg_f3d_native::records::feature::work_geometry::DesignVertexRecipe;
use cadmpeg_f3d_native::records::recipes::{ConstructionRecipe, ConstructionRecipeKind};
use cadmpeg_f3d_native::records::topology::edge_identity::DesignEdgeOperand;

pub(crate) struct ParsedRecipeOperand {
    pub(crate) paired_byte_offset: u64,
    pub(crate) paired_class_tag: cadmpeg_f3d_native::records::references::DesignClassTag,
    pub(crate) recipe_record_index: u32,
    pub(crate) recipe_record_byte_offset: u64,
    pub(crate) recipe_id: String,
    pub(crate) recipe_prefix_offset: u64,
    pub(crate) recipe_prefix_bytes: Vec<u8>,
    pub(crate) recipe_references:
        Vec<cadmpeg_f3d_native::records::dimensions::DesignRecipeReference>,
    pub(crate) recipe_program_offset: u64,
    pub(crate) recipe_program: Vec<i32>,
    pub(crate) next_record_index: u32,
    pub(crate) next_byte_offset: u64,
}

#[derive(Clone, Copy)]
pub(crate) enum RecipeOperandTerminator {
    /// Index distance to the terminal record when the status record is record
    /// `N + 2`.
    RecordDelta(u32),
    NextIndexedAfterRecipe {
        limit: u64,
    },
    /// The first indexed header after the recipe that the nested record holds.
    OwnRecord {
        limit: u64,
    },
}

/// Whether a recipe prefix lies in one record. A persistent name of three
/// digits before a zero word reads as an indexed header of record zero.
pub(crate) fn prefix_lies_in_one_record(prefix: &[u8]) -> bool {
    indexed_record_offsets(prefix).all(|header| header.record_index == 0)
}

pub(crate) fn parse_vertex_recipe(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    stream: &str,
    header: &DesignRecordHeader,
    recipes: &[ConstructionRecipe],
) -> Option<DesignVertexRecipe> {
    let parsed = parse_recipe_operand(
        bytes,
        records,
        stream,
        header,
        recipes,
        (
            ConstructionRecipeKind::Vertex,
            RecipeOperandTerminator::RecordDelta(5),
        ),
    )?;
    DesignVertexRecipe::try_new(
        cadmpeg_f3d_native::records::feature::work_geometry::DesignVertexRecipeDraft {
            record_index: header.record_index,
            byte_offset: header.byte_offset,
            class_tag: header.class_tag.clone(),
            paired_byte_offset: parsed.paired_byte_offset,
            paired_class_tag: parsed.paired_class_tag,
            recipe_record_index: parsed.recipe_record_index,
            recipe_record_byte_offset: parsed.recipe_record_byte_offset,
            recipe_id: parsed.recipe_id,
            recipe_prefix_offset: parsed.recipe_prefix_offset,
            recipe_prefix_bytes: parsed.recipe_prefix_bytes,
            recipe_references: parsed.recipe_references,
            recipe_program_offset: parsed.recipe_program_offset,
            recipe_program: parsed.recipe_program,
            resolution: None,
            next_record_index: parsed.next_record_index,
            next_byte_offset: parsed.next_byte_offset,
        },
    )
    .ok()
}

pub(crate) fn parse_recipe_operand(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    stream: &str,
    header: &DesignRecordHeader,
    recipes: &[ConstructionRecipe],
    (recipe_kind, terminator): (ConstructionRecipeKind, RecipeOperandTerminator),
) -> Option<ParsedRecipeOperand> {
    let family_name = crate::design::RECIPES
        .iter()
        .find_map(|(name, kind)| (*kind == recipe_kind).then_some(*name))?;
    let start = usize::try_from(header.byte_offset).ok()?;
    let nested = nested_record(bytes, records, start, header.record_index)?;
    let next_at = match terminator {
        RecipeOperandTerminator::RecordDelta(delta) => records.first_at_or_after(
            nested.at.checked_add(indexed_header::LEN)?,
            nested
                .record_index
                .checked_add(delta.checked_sub(NESTED_AFTER_MARKER)?)?,
        )?,
        RecipeOperandTerminator::NextIndexedAfterRecipe { limit }
        | RecipeOperandTerminator::OwnRecord { limit } => {
            let recipe_record_byte_offset = u64::try_from(nested.at).ok()?;
            let recipe = recipes
                .iter()
                .filter(|recipe| {
                    recipe.byte_offset > recipe_record_byte_offset
                        && recipe.byte_offset < limit
                        && recipe.kind == recipe_kind
                        && native_stream(&recipe.id) == Some(stream)
                })
                .min_by_key(|recipe| recipe.byte_offset)?;
            if recipe_kind == ConstructionRecipeKind::Edge
                && parse_entity_selection_frame(
                    bytes,
                    header.record_index,
                    header.byte_offset,
                    header.class_tag.as_str(),
                )
                .is_some_and(|selection| recipe.byte_offset >= selection.next_byte_offset)
            {
                return None;
            }
            let recipe_at = usize::try_from(recipe.byte_offset).ok()?;
            if matches!(terminator, RecipeOperandTerminator::OwnRecord { .. }) {
                let (_, prefix) =
                    recipe_record_prefix(bytes, nested.at, recipe_at, family_name.len())?;
                if !prefix_lies_in_one_record(prefix) {
                    return None;
                }
            }
            let recipe_program_at = recipe_at.checked_add(family_name.len())?;
            let next = next_indexed_record_offset(bytes, recipe_program_at)?;
            (u64::try_from(next).ok()? <= limit).then_some(next)?
        }
    };
    let (paired_class_tag, _) =
        lp_ascii_filtered_view(bytes, nested.paired_at, 0..=2000, u8::is_ascii_graphic)?;
    let next_record_index = records.header_at(next_at)?.record_index;
    let recipe_record_byte_offset = u64::try_from(nested.at).ok()?;
    let next_byte_offset = u64::try_from(next_at).ok()?;
    let mut matches = recipes.iter().filter(|recipe| {
        recipe.byte_offset > recipe_record_byte_offset
            && recipe.byte_offset < next_byte_offset
            && recipe.kind == recipe_kind
            && native_stream(&recipe.id) == Some(stream)
    });
    let recipe = matches.next()?;
    if matches.next().is_some()
        || !nested.holds_recipe(bytes, records, usize::try_from(recipe.byte_offset).ok()?)
    {
        return None;
    }
    let (recipe_prefix_at, recipe_prefix_bytes) = recipe_record_prefix(
        bytes,
        nested.at,
        usize::try_from(recipe.byte_offset).ok()?,
        family_name.len(),
    )?;
    let recipe_prefix_offset = u64::try_from(recipe_prefix_at).ok()?;
    let recipe_references = decode_recipe_references(recipe_prefix_bytes, recipe_prefix_offset);
    let recipe_program_at = usize::try_from(recipe.byte_offset)
        .ok()?
        .checked_add(family_name.len())?;
    let recipe_program_end = usize::try_from(next_byte_offset).ok()?;
    if recipe_program_end.checked_sub(recipe_program_at)? > 64 * 1024 {
        return None;
    }
    let recipe_program = contiguous_i32_program(bytes, recipe_program_at, recipe_program_end)?;
    let recipe_prefix_bytes = recipe_prefix_bytes.to_vec();
    let recipe_id = recipe.id.clone();
    Some(ParsedRecipeOperand {
        paired_byte_offset: u64::try_from(nested.paired_at).ok()?,
        paired_class_tag: crate::design::decode::text::class_tag_from_view(paired_class_tag)
            .ok()?,
        recipe_record_index: nested.record_index,
        recipe_record_byte_offset,
        recipe_id,
        recipe_prefix_offset,
        recipe_prefix_bytes,
        recipe_references,
        recipe_program_offset: u64::try_from(recipe_program_at).ok()?,
        recipe_program,
        next_record_index,
        next_byte_offset,
    })
}

pub(super) fn parse_edge_operand(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    scope: &DesignParameterScope,
    (scope_reference_ordinal, header): (u32, &DesignRecordHeader),
    recipes: &[ConstructionRecipe],
    (member_end, last_member): (Option<u64>, bool),
) -> Option<Result<DesignEdgeOperand, CodecError>> {
    let next_record_delta = edge_recipe_terminal_delta(&scope.kind());
    let stream = native_stream(&scope.id)?;
    let parsed = member_end
        .and_then(|limit| {
            parse_recipe_operand(
                bytes,
                records,
                stream,
                header,
                recipes,
                (
                    ConstructionRecipeKind::Edge,
                    RecipeOperandTerminator::OwnRecord { limit },
                ),
            )
        })
        .or_else(|| {
            parse_recipe_operand(
                bytes,
                records,
                stream,
                header,
                recipes,
                (
                    ConstructionRecipeKind::Edge,
                    RecipeOperandTerminator::RecordDelta(next_record_delta),
                ),
            )
        })
        .or_else(|| {
            if scope.kind()
                != cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind::WorkPlane
            {
                return None;
            }
            parse_recipe_operand(
                bytes,
                records,
                stream,
                header,
                recipes,
                (
                    ConstructionRecipeKind::Edge,
                    RecipeOperandTerminator::RecordDelta(5),
                ),
            )
        })
        .or_else(|| {
            let limit = member_end.filter(|_| last_member)?;
            parse_recipe_operand(
                bytes,
                records,
                stream,
                header,
                recipes,
                (
                    ConstructionRecipeKind::Edge,
                    RecipeOperandTerminator::NextIndexedAfterRecipe { limit },
                ),
            )
        })?;
    let budget = cadmpeg_core::decode::WorkBudget::new(RECIPE_SIDE_SEARCH_WORK);
    let recipe_structure = match edge_recipe_structure_within(ctx, &budget, &parsed.recipe_program)
    {
        Ok(structure) => structure,
        Err(error) => return Some(Err(error)),
    };
    let surface_patch_recipe_structure = super::edge_operands::two_clause_recipe_structure(
        &scope.kind(),
        &parsed.recipe_program,
        &parsed.recipe_references,
    );
    let local_topology_references = recipe_structure.as_ref().and_then(|structure| {
        edge_recipe_local_topology_references(
            structure,
            cadmpeg_f3d_native::records::dimensions::reference_lanes(&parsed.recipe_references)
                .len(),
        )
    });
    let id = format!("{stream}:design-edge-operand#{}", header.byte_offset);
    DesignEdgeOperand::try_new(
        cadmpeg_f3d_native::records::topology::edge_identity::DesignEdgeOperandDraft {
            id,
            scope_record_index: scope.record_index,
            scope_reference_ordinal,
            record_index: header.record_index,
            byte_offset: header.byte_offset,
            class_tag: header.class_tag.clone(),
            paired_byte_offset: parsed.paired_byte_offset,
            paired_class_tag: parsed.paired_class_tag,
            recipe_record_index: parsed.recipe_record_index,
            recipe_record_byte_offset: parsed.recipe_record_byte_offset,
            recipe_id: parsed.recipe_id,
            recipe_prefix_offset: parsed.recipe_prefix_offset,
            recipe_prefix_bytes: parsed.recipe_prefix_bytes.into(),
            recipe_references: parsed.recipe_references,
            recipe_program_offset: parsed.recipe_program_offset,
            recipe_program: parsed.recipe_program,
            recipe_structure,
            surface_patch_recipe_structure,
            local_topology_references,
            candidate_faces: Vec::new(),
            result_candidate_faces: Vec::new(),
            result_boundary_edge_slots: Vec::new(),
            preceding_candidate_faces: Vec::new(),
            terminal_candidate_faces: Vec::new(),
            changed_candidate_faces: Vec::new(),
            preceding_boundary_edge_slots: Vec::new(),
            terminal_boundary_edge_slots: Vec::new(),
            changed_boundary_edge_slots: Vec::new(),
            deleted_boundary_edge_slots: Vec::new(),
            transition_deleted_edge_slots: Vec::new(),
            clause_edge_slots: Vec::new(),
            two_clause_edge_slot: None,
            updated_boundary_edge_slots: Vec::new(),
            treatment_radius_candidates: Vec::new(),
            changed_boundary_edge_contexts: Vec::new(),
            terminal_boundary_edge_contexts: Vec::new(),
            terminal_reference_edge_slots: Vec::new(),
            recipe_reference_contexts: Vec::new(),
            recipe_selectors: Vec::new(),
            recipe_state_id: None,
            resolved_edge_slot: None,
            resolved_edge_source: None,
            resolved_axis: None,
            next_record_index: parsed.next_record_index,
            next_byte_offset: parsed.next_byte_offset,
        },
    )
    .ok()
    .map(|mut operand| {
        operand.recipe_search_exhausted = budget.exhausted();
        Ok(operand)
    })
}
