// SPDX-License-Identifier: Apache-2.0
//! Face operand frames and group retention.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::face_operands::RegisteredFaceOperandFrame;
use super::face_recipe_program_kind;
use super::recipe_structure::{face_recipe_next_boundary_in, face_recipe_nodes};
use super::sketch_profiles::parse_sketch_profile_region_selection_frame;
use super::tail_marker::{nested_record, NestedRecord, NESTED_AFTER_MARKER};
use crate::design::decode::dimension_frames::recipe_envelope;
#[cfg(test)]
use crate::design::decode::SliceCache;
use crate::metastream::IndexedRecordOffsets;
use cadmpeg_f3d_native::bytes::lp_ascii_filtered_view;
use cadmpeg_f3d_native::history_records::fast_map::FastMap;
use cadmpeg_f3d_native::ids::native_stream;
use cadmpeg_f3d_native::records::decal::DesignRecordHeader;
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
use cadmpeg_f3d_native::records::recipes::{ConstructionRecipe, ConstructionRecipeKind};
use cadmpeg_f3d_native::records::topology::face::DesignFaceOperand;

// resource-cap: MAX_FACE_RECIPE_PROGRAM_BYTES = 4
const MAX_FACE_RECIPE_PROGRAM_BYTES: usize = 256 * 1024;
use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
#[cfg(test)]
use std::cell::RefCell;

#[cfg(test)]
type RecipeIndexByStream = FastMap<String, Vec<(usize, u64, ConstructionRecipeKind)>>;

#[cfg(test)]
std::thread_local! {
    static RECIPE_INDEX_CACHE: RefCell<SliceCache<RecipeIndexByStream>> =
        const { RefCell::new(SliceCache::new()) };
}

#[cfg(test)]
fn full_recipe_fingerprint(recipes: &[ConstructionRecipe]) -> u64 {
    use std::hash::Hasher;
    let mut hasher = cadmpeg_ir::identity_hash::IdentityHasher::default();
    hasher.write_usize(recipes.len());
    for recipe in recipes {
        hasher.write_u64(recipe.byte_offset);
        let kind_tag = match recipe.kind {
            ConstructionRecipeKind::Body => 0,
            ConstructionRecipeKind::Face => 1,
            ConstructionRecipeKind::BoundedFace => 2,
            ConstructionRecipeKind::Edge => 3,
            ConstructionRecipeKind::Vertex => 4,
        };
        hasher.write_u8(kind_tag);
        hasher.write(recipe.id.as_bytes());
        hasher.write_u8(0);
    }
    hasher.finish()
}

#[cfg(test)]
fn with_recipe_index_cache<R>(
    recipes: &[ConstructionRecipe],
    f: impl FnOnce(&RecipeIndexByStream) -> Option<R>,
) -> Option<R> {
    RECIPE_INDEX_CACHE.with(|cell| {
        cell.borrow_mut().with(
            recipes,
            full_recipe_fingerprint,
            || {
                let mut by_stream: RecipeIndexByStream = FastMap::default();
                for (index, recipe) in recipes.iter().enumerate() {
                    let Some(s) = native_stream(&recipe.id) else {
                        continue;
                    };
                    by_stream.entry(s.to_owned()).or_default().push((
                        index,
                        recipe.byte_offset,
                        recipe.kind,
                    ));
                }
                for entries in by_stream.values_mut() {
                    entries.sort_by_key(|&(index, offset, _)| (offset, index));
                }
                by_stream
            },
            |by_stream| f(by_stream),
        )
    })
}

#[cfg(test)]
fn find_first_recipe<'a>(
    recipes: &'a [ConstructionRecipe],
    stream: &str,
    recipe_start: u64,
    next_byte_offset: Option<u64>,
) -> Option<&'a ConstructionRecipe> {
    if recipes.len() < 16 {
        return recipes
            .iter()
            .filter(|recipe| {
                native_stream(&recipe.id) == Some(stream)
                    && recipe.byte_offset > recipe_start
                    && next_byte_offset.is_none_or(|end| recipe.byte_offset < end)
            })
            .min_by_key(|recipe| recipe.byte_offset);
    }
    with_recipe_index_cache(recipes, |by_stream| {
        let entries = by_stream.get(stream)?;
        let pos = entries.partition_point(|&(_, offset, _)| offset <= recipe_start);
        let &(index, offset, _) = entries.get(pos)?;
        if next_byte_offset.is_some_and(|end| offset >= end) {
            return None;
        }
        recipes.get(index)
    })
}

#[cfg(test)]
fn find_unique_recipe<'a>(
    recipes: &'a [ConstructionRecipe],
    stream: &str,
    recipe_start: u64,
    next_byte_offset: u64,
    allow_any_kind: bool,
) -> Option<&'a ConstructionRecipe> {
    if recipes.len() < 16 {
        let mut matches = recipes.iter().filter(|recipe| {
            recipe.byte_offset > recipe_start
                && recipe.byte_offset < next_byte_offset
                && (allow_any_kind
                    || matches!(
                        recipe.kind,
                        ConstructionRecipeKind::Face | ConstructionRecipeKind::BoundedFace
                    ))
                && native_stream(&recipe.id) == Some(stream)
        });
        let recipe = matches.next()?;
        return matches.next().is_none().then_some(recipe);
    }
    with_recipe_index_cache(recipes, |by_stream| {
        let entries = by_stream.get(stream)?;
        let lo = entries.partition_point(|&(_, offset, _)| offset <= recipe_start);
        let hi = lo.checked_add(
            entries
                .get(lo..)?
                .partition_point(|&(_, offset, _)| offset < next_byte_offset),
        )?;
        let mut matches = entries.get(lo..hi)?.iter().filter(|&&(_, _, kind)| {
            allow_any_kind
                || matches!(
                    kind,
                    ConstructionRecipeKind::Face | ConstructionRecipeKind::BoundedFace
                )
        });
        let &(index, _, _) = matches.next()?;
        matches.next().is_none().then(|| &recipes[index])
    })
}

#[derive(Clone, Copy)]
enum RecipeLookup<'a> {
    Indexed(&'a RecipeIndex<'a>),
    #[cfg(test)]
    Unindexed(&'a [ConstructionRecipe]),
}

impl<'a> RecipeLookup<'a> {
    fn find_first(
        self,
        stream: &str,
        recipe_start: u64,
        next_byte_offset: Option<u64>,
    ) -> Option<&'a ConstructionRecipe> {
        match self {
            Self::Indexed(index) => index.find_first(stream, recipe_start, next_byte_offset),
            #[cfg(test)]
            Self::Unindexed(recipes) => {
                find_first_recipe(recipes, stream, recipe_start, next_byte_offset)
            }
        }
    }

    fn find_unique(
        self,
        stream: &str,
        recipe_start: u64,
        next_byte_offset: u64,
        allow_any_kind: bool,
    ) -> Option<&'a ConstructionRecipe> {
        match self {
            Self::Indexed(index) => {
                index.find_unique(stream, recipe_start, next_byte_offset, allow_any_kind)
            }
            #[cfg(test)]
            Self::Unindexed(recipes) => find_unique_recipe(
                recipes,
                stream,
                recipe_start,
                next_byte_offset,
                allow_any_kind,
            ),
        }
    }
}

pub(crate) struct RecipeIndex<'a> {
    recipes: &'a [ConstructionRecipe],
    by_stream: FastMap<&'a str, Vec<(usize, u64, ConstructionRecipeKind)>>,
}

impl<'a> RecipeIndex<'a> {
    pub(crate) fn new(recipes: &'a [ConstructionRecipe]) -> Self {
        let mut by_stream: FastMap<&'a str, Vec<(usize, u64, ConstructionRecipeKind)>> =
            FastMap::default();
        for (index, recipe) in recipes.iter().enumerate() {
            let Some(stream) = native_stream(&recipe.id) else {
                continue;
            };
            by_stream
                .entry(stream)
                .or_default()
                .push((index, recipe.byte_offset, recipe.kind));
        }
        for entries in by_stream.values_mut() {
            entries.sort_by_key(|&(index, offset, _)| (offset, index));
        }
        Self { recipes, by_stream }
    }

    pub(crate) fn find_first(
        &self,
        stream: &str,
        recipe_start: u64,
        next_byte_offset: Option<u64>,
    ) -> Option<&'a ConstructionRecipe> {
        let entries = self.by_stream.get(stream)?;
        let pos = entries.partition_point(|&(_, offset, _)| offset <= recipe_start);
        let &(index, offset, _) = entries.get(pos)?;
        if next_byte_offset.is_some_and(|end| offset >= end) {
            return None;
        }
        self.recipes.get(index)
    }

    pub(crate) fn find_unique(
        &self,
        stream: &str,
        recipe_start: u64,
        next_byte_offset: u64,
        allow_any_kind: bool,
    ) -> Option<&'a ConstructionRecipe> {
        let entries = self.by_stream.get(stream)?;
        let lo = entries.partition_point(|&(_, offset, _)| offset <= recipe_start);
        let hi = lo.checked_add(
            entries
                .get(lo..)?
                .partition_point(|&(_, offset, _)| offset < next_byte_offset),
        )?;
        let mut matches = entries.get(lo..hi)?.iter().filter(|&&(_, _, kind)| {
            allow_any_kind
                || matches!(
                    kind,
                    ConstructionRecipeKind::Face | ConstructionRecipeKind::BoundedFace
                )
        });
        let &(index, _, _) = matches.next()?;
        matches.next().is_none().then(|| self.recipes.get(index))?
    }
}

#[derive(Clone, Copy)]
pub(crate) struct FaceOperandFrame<'a> {
    pub(crate) scope: &'a DesignParameterScope,
    pub(crate) scope_reference_ordinal: u32,
    pub(crate) group_ownership: Option<(u32, u32)>,
    pub(crate) next_byte_offset: Option<u64>,
    pub(crate) registered_frame: Option<&'a RegisteredFaceOperandFrame>,
    pub(crate) header: &'a DesignRecordHeader,
}

#[cfg(test)]
pub(crate) fn parse_face_operand(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    input: FaceOperandFrame<'_>,
    recipes: &[ConstructionRecipe],
) -> Option<Result<DesignFaceOperand, CodecError>> {
    parse_face_operand_impl(ctx, bytes, records, input, RecipeLookup::Unindexed(recipes))
}

pub(crate) fn parse_face_operand_with_index(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    input: FaceOperandFrame<'_>,
    recipe_index: &RecipeIndex<'_>,
) -> Option<Result<DesignFaceOperand, CodecError>> {
    parse_face_operand_impl(
        ctx,
        bytes,
        records,
        input,
        RecipeLookup::Indexed(recipe_index),
    )
}

fn parse_face_operand_impl(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    input: FaceOperandFrame<'_>,
    recipes: RecipeLookup<'_>,
) -> Option<Result<DesignFaceOperand, CodecError>> {
    let FaceOperandFrame {
        scope,
        scope_reference_ordinal,
        group_ownership,
        next_byte_offset,
        registered_frame,
        header,
    } = input;
    let stream = native_stream(&scope.id)?;
    let (nested, next_at, next_record_index) = if let Some(frame) = registered_frame {
        if frame.header.record_index != header.record_index
            || frame.header.byte_offset != header.byte_offset
        {
            return None;
        }
        let [paired_at, first, second, recipe_at, next_at] = frame.offsets;
        let recipe_record_index = header.record_index.checked_add(NESTED_AFTER_MARKER)?;
        for (offset, record_index) in [
            (paired_at, header.record_index),
            (first, header.record_index.checked_add(1)?),
            (second, header.record_index.checked_add(2)?),
            (recipe_at, recipe_record_index),
            (next_at, frame.next_record_index),
        ] {
            let (_, after_tag) =
                lp_ascii_filtered_view(bytes, offset, 0..=2000, u8::is_ascii_graphic)?;
            if View::u32_le_at(bytes, after_tag)? != record_index {
                return None;
            }
        }
        (
            NestedRecord {
                paired_at,
                record_index: recipe_record_index,
                at: recipe_at,
                separate_status: false,
            },
            next_at,
            frame.next_record_index,
        )
    } else {
        let start = usize::try_from(header.byte_offset).ok()?;
        let nested = nested_record(bytes, records, start, header.record_index)?;
        if parse_sketch_profile_region_selection_frame(
            bytes,
            header.record_index,
            nested.paired_at,
            nested.record_index.checked_sub(header.record_index)?,
        )
        .is_some()
        {
            return None;
        }
        let nested = nested.selected_face_recipe(bytes, records, start);
        let recipe_start = u64::try_from(nested.at).ok()?;
        let first_recipe = recipes.find_first(stream, recipe_start, next_byte_offset)?;
        if !nested.holds_recipe(
            bytes,
            records,
            usize::try_from(first_recipe.byte_offset).ok()?,
        ) {
            return None;
        }
        let family_name_len = match first_recipe.kind {
            ConstructionRecipeKind::Face => b"face_recipe_data".len(),
            ConstructionRecipeKind::BoundedFace => b"bounded_face_recipe_data".len(),
            _ => return None,
        };
        let program_start = usize::try_from(first_recipe.byte_offset)
            .ok()?
            .checked_add(family_name_len)?;
        let (next_at, next_record_index) = face_recipe_next_boundary_in(
            bytes.len(),
            records,
            program_start,
            nested.record_index,
            next_byte_offset,
        )?;
        (nested, next_at, next_record_index)
    };
    let recipe_start = u64::try_from(nested.at).ok()?;
    let (paired_class_tag, _) =
        lp_ascii_filtered_view(bytes, nested.paired_at, 0..=2000, u8::is_ascii_graphic)?;
    let next_byte_offset = u64::try_from(next_at).ok()?;
    let recipe = recipes.find_unique(
        stream,
        recipe_start,
        next_byte_offset,
        registered_frame.is_some(),
    )?;
    let family_name_len = match recipe.kind {
        ConstructionRecipeKind::Face => b"face_recipe_data".len(),
        ConstructionRecipeKind::BoundedFace => b"bounded_face_recipe_data".len(),
        _ => return None,
    };
    if registered_frame.is_some() {
        let family = match recipe.kind {
            ConstructionRecipeKind::Face => b"face_recipe_data".as_slice(),
            ConstructionRecipeKind::BoundedFace => b"bounded_face_recipe_data".as_slice(),
            _ => return None,
        };
        let at = usize::try_from(recipe.byte_offset).ok()?;
        let end = at.checked_add(family.len())?;
        if end >= next_at || bytes.get(at..end)? != family {
            return None;
        }
    }
    let envelope = recipe_envelope(
        bytes,
        nested.at,
        usize::try_from(recipe.byte_offset).ok()?,
        family_name_len,
        usize::try_from(next_byte_offset).ok()?,
        MAX_FACE_RECIPE_PROGRAM_BYTES,
    )?;
    let program_kind = face_recipe_program_kind(&envelope.program)?;
    let mut exhausted = 0;
    let recipe_nodes = match face_recipe_nodes(
        ctx,
        &envelope.program,
        envelope.program_at,
        program_kind,
        &mut exhausted,
    ) {
        Ok(Some(nodes)) => nodes,
        Ok(None) => return None,
        Err(error) => return Some(Err(error)),
    };
    let recipe_id = recipe.id.clone();
    let id = format!("{stream}:design-face-operand#{}", header.byte_offset);
    DesignFaceOperand::try_new(
        cadmpeg_f3d_native::records::topology::face::DesignFaceOperandDraft {
            id,
            scope_record_index: scope.record_index,
            scope_reference_ordinal,
            group: group_ownership.map(|(group_record_index, group_member_ordinal)| {
                cadmpeg_f3d_native::records::topology::body_recipe::DesignOperandGroup {
                    group_record_index,
                    group_member_ordinal,
                }
            }),
            record_index: header.record_index,
            byte_offset: header.byte_offset,
            class_tag: header.class_tag.clone(),
            paired_byte_offset: u64::try_from(nested.paired_at).ok()?,
            paired_class_tag: crate::design::decode::text::class_tag_from_view(paired_class_tag)
                .ok()?,
            recipe_record_index: nested.record_index,
            recipe_record_byte_offset: recipe_start,
            recipe_id,
            recipe_prefix_offset: envelope.prefix_offset,
            recipe_prefix_bytes: envelope.prefix_bytes,
            recipe_references: envelope.references,
            recipe_kind: recipe.kind,
            recipe_program_offset: u64::try_from(envelope.program_at).ok()?,
            recipe_program: envelope.program,
            recipe_nodes,
            candidate_faces: Vec::new(),
            unreferenced_candidate_faces: Vec::new(),
            alternate_selector_candidate_faces: Vec::new(),
            preceding_candidate_faces: Vec::new(),
            changed_candidate_faces: Vec::new(),
            historical_support_contexts: Vec::new(),
            resolved_face_slots: Vec::new(),
            resolved_active_face: None,
            next_record_index,
            next_byte_offset,
        },
    )
    .and_then(|mut operand| {
        operand.recipe_search_exhaustions = exhausted;
        operand.with_registered_recipe_frame(registered_frame.and_then(|frame| frame.recipe_frame))
    })
    .ok()
    .map(Ok)
}

pub(crate) fn construction_operand_group_is_retained(
    scope: Option<&cadmpeg_f3d_native::records::feature::scope::DesignParameterScope>,
    has_selection_identity: bool,
) -> bool {
    scope.is_none_or(|s| !crate::design::is_localized_edge_treatment(s)) || has_selection_identity
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadmpeg_f3d_native::records::recipes::ConstructionRecipeKind;

    #[test]
    fn recipe_index_cache_reflects_unsampled_changes_at_the_same_address() {
        let recipe =
            |id: &str, byte_offset: u64, kind: ConstructionRecipeKind| ConstructionRecipe {
                id: id.to_owned(),
                byte_offset,
                kind,
                design: None,
                recipe_index: 0,
                record_index: None,
            };
        let mut recipes = (0..16_u64)
            .map(|i| {
                recipe(
                    &format!("f3d:Design/BulkStream.dat:recipe#{i}"),
                    i * 100,
                    ConstructionRecipeKind::Face,
                )
            })
            .collect::<Vec<_>>();
        let first = find_first_recipe(&recipes, "f3d:Design/BulkStream.dat", 75, None)
            .expect("recipe at 100")
            .byte_offset;
        assert_eq!(first, 100);
        // The recipe leaves the queried range; the slice keeps its address and length.
        recipes[1] = recipe(
            "f3d:Design/BulkStream.dat:recipe#1",
            50,
            ConstructionRecipeKind::Face,
        );
        let second = find_first_recipe(&recipes, "f3d:Design/BulkStream.dat", 75, None)
            .expect("recipe at 200")
            .byte_offset;
        assert_eq!(second, 200);
    }
}
