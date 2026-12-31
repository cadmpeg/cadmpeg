// SPDX-License-Identifier: Apache-2.0
//! Parse dimension recipe, locus, and annotation frames.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::container::ContainerRole;
use cadmpeg_core::decode::index_from_u32;
use cadmpeg_f3d_native::bytes::zeros_in;

use crate::container::ContainerScan;
use crate::design::construction_recipe_family_name_len;
use crate::design::decode::meta::{
    asset_settings_registration, decode_types, metadata_for_bulk_stream,
    scan_cached_primary_frames, stream_types_by_class_tag, AssetSettingsRegistration,
    CachedDesignPrimaryFrame,
};
use crate::design::decode::scopes::position::has_no_references;
use crate::design::decode::scopes::shared_frames::marked_record_reference;
use crate::design::decode::text::design_record_id;
use crate::layout::design_parameter_wide_expression_trailer as wide_trailer;
use crate::layout::dimension_annotation_absent_metadata as annotation_absent_metadata;
use crate::layout::grouped_recipe_reference_prefix as grouped_recipe;
use crate::metastream::{next_indexed_record_offset, IndexedRecordOffsets};
use cadmpeg_core::decode::u64_from_index;
use cadmpeg_core::decode::View;
use cadmpeg_core::error::readable;
use cadmpeg_core::CodecError;
use cadmpeg_f3d_native::bytes::lp_ascii_filtered_view;
use cadmpeg_f3d_native::bytes::property_block::PropertyBlock;
use cadmpeg_f3d_native::bytes::{typed_local_reference, TYPED_LOCAL_REFERENCE_LEN};
use cadmpeg_f3d_native::ids::native_stream;
use cadmpeg_f3d_native::records::feature::scope_layout::sole;
use cadmpeg_f3d_native::records::{
    decal::DesignRecordHeader,
    dimensions::{
        DesignDimensionAnnotationFrame, DesignDimensionAnnotationOperand, DesignDimensionLocus,
        DesignDimensionLocusGroup, DesignDimensionLocusPair, DesignDimensionPresentationFrame,
        DesignDimensionPresentationOperand, DesignDimensionRecipeRecord,
    },
    entity_header::DesignEntityHeader,
    feature::scope::DesignParameterScope,
    parameters::{
        DesignParameter, DesignParameterCompanion, DesignParameterKind, DesignParameterOwner,
    },
    recipes::ConstructionRecipe,
    sketch_geometry::{SketchCurveIdentity, SketchPoint},
    sketch_links::PersistentSubentityTag,
    sketch_placement::DesignSketchPlacement,
    topology::edge_identity::DesignEdgeOperand,
};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::num::NonZeroU32;
use std::ops::Range;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct NullLocus(AssetSettingsRegistration);

impl NullLocus {
    fn of_stream(scan: &ContainerScan, bulk_entry_name: &str) -> Self {
        Self(asset_settings_registration(scan, bulk_entry_name))
    }

    pub(crate) fn names(self, index: u32, geometry_indices: &HashSet<u32>) -> bool {
        index == 0
            || (self.0 == AssetSettingsRegistration::Record(index)
                && !geometry_indices.contains(&index))
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct FrameReferences<'a> {
    pub(crate) geometry_indices: &'a HashSet<u32>,
    pub(crate) sketch_entities: &'a HashSet<u32>,
    pub(crate) null_locus: NullLocus,
}

pub(crate) struct DimensionDecodeInputs<'a> {
    pub(crate) scan: &'a ContainerScan<'a>,
    pub(crate) placements: &'a [DesignSketchPlacement],
    pub(crate) parameters: &'a [DesignParameter],
    pub(crate) owners: &'a [DesignParameterOwner],
    pub(crate) companions: &'a [DesignParameterCompanion],
    pub(crate) scopes: &'a [DesignParameterScope],
    pub(crate) headers: &'a [DesignRecordHeader],
    pub(crate) points: &'a [SketchPoint],
    pub(crate) curves: &'a [SketchCurveIdentity],
}

fn dimension_parameter_index(
    parameters: &[DesignParameter],
) -> cadmpeg_f3d_native::history_records::fast_map::FastMap<(&str, u32), &DesignParameter> {
    crate::design::index_by_stream_record(parameters, |p| (&p.id, p.record_index))
}

fn dimension_companion_keys<'a>(
    owners: &'a [DesignParameterOwner],
    parameters: &cadmpeg_f3d_native::history_records::fast_map::FastMap<
        (&str, u32),
        &DesignParameter,
    >,
) -> HashSet<(&'a str, u32)> {
    let mut keys = HashSet::new();
    for owner in owners {
        let Some(stream) = native_stream(owner.id()) else {
            continue;
        };
        if parameters
            .get(&(stream, owner.parameter_record_index()))
            .is_some_and(|parameter| parameter.kind() == DesignParameterKind::Dimension)
        {
            keys.insert((stream, owner.companion_record_index()));
        }
    }
    keys
}

fn dimension_geometry_indices<'a>(
    points: &'a [SketchPoint],
    curves: &'a [SketchCurveIdentity],
) -> HashMap<&'a str, HashSet<u32>> {
    let mut indices = HashMap::<_, HashSet<u32>>::new();
    for (id, index) in points
        .iter()
        .map(|point| (point.id.as_str(), point.record_index))
        .chain(
            curves
                .iter()
                .map(|curve| (curve.id.as_str(), curve.record_index)),
        )
    {
        if let Some(stream) = native_stream(id) {
            indices.entry(stream).or_default().insert(index);
        }
    }
    indices
}

fn sketch_entity_indices(entities: &[DesignEntityHeader]) -> HashMap<&str, HashSet<u32>> {
    let mut indices = HashMap::<_, HashSet<u32>>::new();
    for entity in entities.iter().filter(|entity| entity.in_sketch_module()) {
        let (Some(stream), Ok(index)) = (
            native_stream(&entity.id),
            u32::try_from(entity.entity_id.suffix()),
        ) else {
            continue;
        };
        indices.entry(stream).or_default().insert(index);
    }
    indices
}

pub(crate) fn decode_dimension_recipe_records(
    scan: &ContainerScan,
    parameters: &[DesignParameter],
    owners: &[DesignParameterOwner],
    companions: &[DesignParameterCompanion],
    recipes: &[ConstructionRecipe],
) -> Result<Vec<DesignDimensionRecipeRecord>, CodecError> {
    let parameter_index = dimension_parameter_index(parameters);
    let mut dimension_owners = HashSet::new();
    for owner in owners {
        let Some(stream) = native_stream(owner.id()) else {
            continue;
        };
        if parameter_index
            .get(&(stream, owner.parameter_record_index()))
            .is_some_and(|parameter| parameter.kind() == DesignParameterKind::Dimension)
        {
            dimension_owners.insert((stream, owner.record_index()));
        }
    }
    let mut recipe_index = HashMap::new();
    for recipe in recipes {
        recipe_index.insert(recipe.id.as_str(), recipe);
    }
    let mut out = Vec::new();
    for companion in companions.iter().filter(|companion| {
        native_stream(companion.id()).is_some_and(|stream| {
            dimension_owners.contains(&(stream, companion.owner_record_index()))
        })
    }) {
        let Some(stream) = native_stream(companion.id()) else {
            continue;
        };
        let Some(entry) = scan.design_stream_entry_for_scope(ContainerRole::Bulkstream, stream)
        else {
            continue;
        };
        let bytes = scan.entry_bytes(&entry.name)?;
        let offsets = scan.design_record_offsets(&entry.name)?;
        let Some(payload) = companion.payload() else {
            continue;
        };
        let Some(start) = usize::try_from(payload.byte_offset()).ok() else {
            continue;
        };
        let Some(end) = usize::try_from(payload.byte_length())
            .ok()
            .and_then(|length| start.checked_add(length))
            .filter(|end| *end <= bytes.len())
        else {
            continue;
        };
        for (recipe_ordinal, recipe_id) in payload.owned_recipe_ids().iter().enumerate() {
            let Some(recipe) = recipe_index.get(recipe_id.as_str()).copied() else {
                continue;
            };
            let Some(recipe_offset) = usize::try_from(recipe.byte_offset).ok() else {
                continue;
            };
            let Some((at, class_tag, record_index, record_end)) =
                indexed_record_containing(bytes, &offsets, start, end, recipe_offset)
            else {
                continue;
            };
            let Some(envelope) = recipe_envelope(
                bytes,
                at,
                recipe_offset,
                construction_recipe_family_name_len(recipe.kind),
                record_end,
            ) else {
                continue;
            };
            let class_tag = class_tag.to_owned();
            let Ok(class_tag) =
                cadmpeg_f3d_native::records::references::DesignClassTag::try_from(class_tag)
            else {
                continue;
            };
            let (Ok(recipe_ordinal), Ok(byte_offset), Some(frame_length), Ok(program_offset)) = (
                u32::try_from(recipe_ordinal),
                u64::try_from(at),
                record_end
                    .checked_sub(at)
                    .and_then(|len| u64::try_from(len).ok()),
                u64::try_from(envelope.program_at),
            ) else {
                continue;
            };
            let id = design_record_id(
                &entry.name,
                ":design-dimension-recipe-record#",
                recipe.byte_offset,
            );
            let recipe_id = recipe.id.clone();

            out.push(DesignDimensionRecipeRecord {
                id,
                companion_record_index: companion.record_index(),
                recipe_ordinal,
                recipe_id,
                recipe_kind: recipe.kind,
                byte_offset,
                class_tag,
                record_index,
                frame_length,
                prefix_offset: envelope.prefix_offset,
                prefix_bytes: envelope.prefix_bytes.into(),
                references: envelope.references,
                program_offset,
                program: envelope.program,
                matching_edge_operand_ids: Vec::new(),
            });
        }
    }
    out.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(out)
}

#[derive(Clone, Copy)]
pub(super) struct AdjacentRecipes {
    pub(super) first_record_index: u32,
    pub(super) count: u32,
    len: usize,
}

pub(super) fn adjacent_recipes(prefix: &[u8]) -> Option<AdjacentRecipes> {
    const RUNS_AT: usize = 10;
    if !zeros_in(prefix, 0..RUNS_AT) {
        return None;
    }
    let (repeated, repeated_first, at) = consecutive_reference_run(prefix, RUNS_AT)?;
    let (count, first_record_index, end) = consecutive_reference_run(prefix, at)?;
    if count == 0 || (repeated != 0 && (repeated, repeated_first) != (count, first_record_index)) {
        return None;
    }
    Some(AdjacentRecipes {
        first_record_index,
        count,
        len: end.checked_sub(RUNS_AT)?,
    })
}

fn consecutive_reference_run(prefix: &[u8], at: usize) -> Option<(u32, u32, usize)> {
    const REFERENCE_LEN: usize = 11;
    let count = View::u32_le_at(prefix, at)?;
    let mut end = at.checked_add(4)?;
    if count == 0 {
        return Some((0, 0, end));
    }
    let first = marked_record_reference(prefix, end)?;
    for ordinal in 0..count {
        if marked_record_reference(prefix, end)? != first.checked_add(ordinal)? {
            return None;
        }
        end = end.checked_add(REFERENCE_LEN)?;
    }
    Some((count, first, end))
}

const STANDARD_PREFIX_FORM: u32 = 3;
const MINIMUM_GROUP_COUNT: u32 = 4;

pub(crate) fn one_reference_per_operand(
    prefix: &[u8],
    references: &[cadmpeg_f3d_native::records::dimensions::DesignRecipeReference],
) -> bool {
    View::u32_le_at(prefix, 14) == Some(STANDARD_PREFIX_FORM)
        && cadmpeg_f3d_native::records::dimensions::reference_lanes(references).len()
            == references.len()
        && references
            .windows(2)
            .all(|pair| pair[0].selector_offset != pair[1].selector_offset)
}

pub(crate) fn decode_recipe_references(
    prefix: &[u8],
    prefix_offset: u64,
) -> Vec<cadmpeg_f3d_native::records::dimensions::DesignRecipeReference> {
    let Some((prefix, runs, group_count)) = recipe_prefix_body(prefix) else {
        return Vec::new();
    };
    let Some(prefix_offset) = prefix_offset.checked_add(u64_from_index(runs)) else {
        return Vec::new();
    };
    match group_count {
        2 => decode_paired_recipe_references(prefix, prefix_offset),
        STANDARD_PREFIX_FORM => decode_standard_recipe_references(prefix, prefix_offset),
        group_count if group_count >= MINIMUM_GROUP_COUNT => usize::try_from(group_count)
            .ok()
            .map_or_else(Vec::new, |group_count| {
                decode_grouped_recipe_references(prefix, prefix_offset, group_count)
            }),
        _ => Vec::new(),
    }
}

fn counted_operand_starts(prefix: &[u8]) -> Option<HashMap<usize, usize>> {
    let operand_count = View::u32_le_at(prefix, 18).map(index_from_u32)?;
    let mut starts = HashMap::new();
    let mut references_total = 0usize;
    let mut at = 22usize;
    for _ in 0..operand_count {
        let max_names = prefix.len().checked_div(17_usize)?;
        let names = View::u32_le_at(prefix, at)
            .map(index_from_u32)
            .filter(|names| *names != 0 && *names <= max_names)?;
        let start = at;
        for _ in 0..names {
            starts.insert(at, start);
            let name =
                scan_recipe_reference_operand(prefix, at, RecipeReferenceTokenFrame::Either)?;
            references_total = references_total.checked_add(name.reference_count)?;
            at = name.next;
        }
    }
    (references_total > operand_count && recipe_reference_suffix(prefix.get(at..)?))
        .then_some(starts)
}

fn decode_standard_recipe_references(
    prefix: &[u8],
    prefix_offset: u64,
) -> Vec<cadmpeg_f3d_native::records::dimensions::DesignRecipeReference> {
    if View::u32_le_at(prefix, 22).is_none_or(|value| value == 0) {
        return Vec::new();
    }
    let operand_starts = counted_operand_starts(prefix);
    let mut references = Vec::new();
    let mut at = 22usize;
    while prefix
        .len()
        .checked_sub(at)
        .is_some_and(|remaining| remaining > 4)
    {
        if recipe_reference_suffix(&prefix[at..]) {
            return references;
        }
        let operand_offset = match &operand_starts {
            Some(starts) => {
                let Some(start) = starts.get(&at) else {
                    return Vec::new();
                };
                let Some(offset) = u64::try_from(*start)
                    .ok()
                    .and_then(|start| prefix_offset.checked_add(start))
                else {
                    return Vec::new();
                };
                Some(offset)
            }
            None => None,
        };
        let Some(parsed) = decode_recipe_reference_operand(
            prefix,
            prefix_offset,
            at,
            RecipeReferenceTokenFrame::Either,
        ) else {
            return Vec::new();
        };
        let DecodedRecipeReferenceOperand {
            references: operand_references,
            next,
        } = parsed;
        references.extend(operand_references.into_iter().map(|mut reference| {
            reference.operand_offset = operand_offset;
            reference
        }));
        at = next;
    }
    if prefix.get(at..) == Some(&[0, 0, 0, 0]) {
        references
    } else {
        Vec::new()
    }
}

fn decode_paired_recipe_references(
    prefix: &[u8],
    prefix_offset: u64,
) -> Vec<cadmpeg_f3d_native::records::dimensions::DesignRecipeReference> {
    const MINIMUM_PAIR_SIZE: usize = 42;

    let Some(pair_count) = View::u32_le_at(prefix, 18).map(index_from_u32) else {
        return Vec::new();
    };
    if pair_count == 0
        || prefix
            .len()
            .checked_sub(22_usize)
            .and_then(|remaining| remaining.checked_div(MINIMUM_PAIR_SIZE))
            .is_none_or(|limit| pair_count > limit)
    {
        return Vec::new();
    }
    if pair_count.checked_mul(2).is_none() {
        return Vec::new();
    }
    let mut at = 22usize;
    let mut operands = Vec::new();
    for _ in 0..pair_count {
        let Some(parsed) = decode_recipe_reference_operand(
            prefix,
            prefix_offset,
            at,
            RecipeReferenceTokenFrame::Packed,
        ) else {
            return Vec::new();
        };
        let DecodedRecipeReferenceOperand {
            references: packed,
            next,
        } = parsed;
        at = next;
        let Some(parsed) = decode_recipe_reference_operand(
            prefix,
            prefix_offset,
            at,
            RecipeReferenceTokenFrame::LengthPrefixed,
        ) else {
            return Vec::new();
        };
        let DecodedRecipeReferenceOperand {
            references: length_prefixed,
            next,
        } = parsed;
        operands.push(packed);
        operands.push(length_prefixed);
        at = next;
    }
    if at != prefix.len()
        || operands.chunks_exact(2).any(|pair| {
            pair[0].first().map(|reference| reference.selector)
                != pair[1].first().map(|reference| reference.selector)
                || pair[0]
                    .iter()
                    .map(|reference| reference.design_reference)
                    .ne(pair[1].iter().map(|reference| reference.design_reference))
        })
    {
        return Vec::new();
    }
    operands.into_iter().flatten().collect()
}

fn decode_grouped_recipe_references(
    prefix: &[u8],
    prefix_offset: u64,
    group_count: usize,
) -> Vec<cadmpeg_f3d_native::records::dimensions::DesignRecipeReference> {
    grouped_recipe_operands(prefix, prefix_offset, group_count)
        .map_or_else(Vec::new, |operands| operands.references)
}

struct GroupedRecipeOperands {
    references: Vec<cadmpeg_f3d_native::records::dimensions::DesignRecipeReference>,
    /// Whether the closing table after the groups has entries.
    has_table: bool,
}

/// The names of a grouped prefix. Each group is one prefix operand, so all of
/// its names have the offset of the group.
fn grouped_recipe_operands(
    prefix: &[u8],
    prefix_offset: u64,
    group_count: usize,
) -> Option<GroupedRecipeOperands> {
    const MINIMUM_PACKED_OPERAND_SIZE: usize = 17;
    const GROUP_COUNT_WORD_SIZE: usize = 4;
    const MINIMUM_GROUP_SIZE: usize = GROUP_COUNT_WORD_SIZE + MINIMUM_PACKED_OPERAND_SIZE;

    let mut references = Vec::new();
    let mut at = grouped_recipe::LEN;
    let available = prefix.len().checked_sub(at)?;
    let required = group_count.checked_mul(MINIMUM_GROUP_SIZE)?;
    if required > available {
        return None;
    }
    for _ in 0..group_count {
        let operand_offset = prefix_offset.checked_add(u64_from_index(at))?;
        let name_count = View::u32_le_at(prefix, at).map(index_from_u32)?;
        at = at.checked_add(GROUP_COUNT_WORD_SIZE)?;
        let remaining = prefix.len().checked_sub(at)?;
        let max_names = remaining.checked_div(MINIMUM_PACKED_OPERAND_SIZE)?;
        if name_count == 0 || name_count > max_names {
            return None;
        }
        for _ in 0..name_count {
            let name = decode_recipe_reference_operand(
                prefix,
                prefix_offset,
                at,
                RecipeReferenceTokenFrame::Packed,
            )?;
            references.extend(name.references.into_iter().map(|mut reference| {
                reference.operand_offset = Some(operand_offset);
                reference
            }));
            at = name.next;
        }
    }
    let suffix = prefix.get(at..)?;
    let has_table = suffix != [0; 4];
    if has_table {
        let table = closing_table(suffix, ClosingName::WithoutDiscriminator)?;
        if table.end != suffix.len() {
            return None;
        }
    }
    Some(GroupedRecipeOperands {
        references,
        has_table,
    })
}

/// Whether a closing table with entries follows the groups of the grouped
/// prefix `prefix`.
pub(super) fn is_grouped_prefix_with_table(prefix: &[u8]) -> bool {
    recipe_prefix_body(prefix)
        .filter(|(_, _, groups)| *groups >= MINIMUM_GROUP_COUNT)
        .and_then(|(body, _, groups)| grouped_recipe_operands(body, 0, index_from_u32(groups)))
        .is_some_and(|operands| operands.has_table)
}

pub(in crate::design) fn is_paired_recipe_reference_frame(prefix: &[u8]) -> bool {
    matches!(recipe_prefix_body(prefix), Some((body, _, 2)) if !decode_paired_recipe_references(body, 0).is_empty())
}

pub(crate) fn is_grouped_recipe_reference_frame(prefix: &[u8]) -> bool {
    matches!(recipe_prefix_body(prefix), Some((body, _, groups)) if groups >= MINIMUM_GROUP_COUNT
        && !decode_grouped_recipe_references(body, 0, index_from_u32(groups)).is_empty())
}

pub(crate) fn is_standard_recipe_reference_frame(prefix: &[u8]) -> bool {
    matches!(
        recipe_prefix_body(prefix),
        Some((_, _, STANDARD_PREFIX_FORM))
    )
}

fn recipe_prefix_body(prefix: &[u8]) -> Option<(&[u8], usize, u32)> {
    if !zeros_in(prefix, 0..10) {
        return None;
    }
    let runs = adjacent_recipes(prefix).map_or(0, |adjacent| adjacent.len);
    let body = prefix.get(runs..)?;
    let headed = View::u32_le_at(body, 10) == Some(1)
        && View::u32_le_at(body, 18).is_some_and(|value| value != 0);
    headed
        .then(|| View::u32_le_at(body, grouped_recipe::GROUP_COUNT))
        .flatten()
        .map(|groups| (body, runs, groups))
}

#[derive(Clone, Copy)]
enum RecipeReferenceTokenFrame {
    Either,
    Packed,
    LengthPrefixed,
}

struct ScannedRecipeReferenceOperand<'a> {
    selector: u32,
    token: &'a str,
    token_integer: u32,
    token_at: usize,
    references_at: usize,
    reference_count: usize,
    discriminator: u32,
    next: usize,
}

fn scan_recipe_reference_operand<'a>(
    prefix: &'a [u8],
    at: usize,
    token_frame: RecipeReferenceTokenFrame,
) -> Option<ScannedRecipeReferenceOperand<'a>> {
    let selector = View::u32_le_at(prefix, at).filter(|value| *value != 0)?;
    let token_encoding_at = at.checked_add(4)?;
    let finish = |token: &'a str, token_at: usize, integer_at: usize, standard: bool| {
        let token_integer = View::u32_le_at(prefix, integer_at)?;
        let count_at = integer_at.checked_add(4)?;
        let references_at = count_at.checked_add(4)?;
        let reference_count = cadmpeg_core::decode::bounded_len(
            u64::from(View::u32_le_at(prefix, count_at).filter(|value| *value != 0)?),
            4,
            prefix.len().checked_sub(references_at)?,
        )?;
        let references_end = references_at.checked_add(reference_count.checked_mul(4)?)?;
        let (discriminator, next) = match token_frame {
            RecipeReferenceTokenFrame::Packed => (0, references_end),
            RecipeReferenceTokenFrame::Either | RecipeReferenceTokenFrame::LengthPrefixed => {
                let word = View::u32_le_at(prefix, references_end)
                    .filter(|word| standard || *word == 0)?;
                (word, references_end.checked_add(4)?)
            }
        };
        for ordinal in 0..reference_count {
            let reference_at = references_at.checked_add(ordinal.checked_mul(4)?)?;
            View::i32_le_at(prefix, reference_at).filter(|value| *value != 0)?;
        }
        Some(ScannedRecipeReferenceOperand {
            selector,
            token,
            token_integer,
            token_at,
            references_at,
            reference_count,
            discriminator,
            next,
        })
    };
    if !matches!(token_frame, RecipeReferenceTokenFrame::Packed) {
        if let Some((token, integer_at)) =
            lp_ascii_filtered_view(prefix, token_encoding_at, 0..=2000, u8::is_ascii_graphic)
                .filter(|(token, _)| is_decimal_integer_token(token.as_bytes()))
        {
            let standard = matches!(token_frame, RecipeReferenceTokenFrame::Either);
            let token_at = token_encoding_at.checked_add(4)?;
            if let Some(operand) = finish(token, token_at, integer_at, standard) {
                return Some(operand);
            }
        }
    }
    if matches!(token_frame, RecipeReferenceTokenFrame::LengthPrefixed) {
        return None;
    }
    let mut candidate = None;
    let mut ambiguous = false;
    for length in 1usize..=8 {
        let integer_at = token_encoding_at.checked_add(length)?;
        let token = prefix.get(token_encoding_at..integer_at)?;
        if token == b"-" {
            continue;
        }
        if !is_decimal_integer_token(token) {
            break;
        }
        let Some(operand) = finish(
            std::str::from_utf8(token).ok()?,
            token_encoding_at,
            integer_at,
            false,
        ) else {
            continue;
        };
        if operand.token_integer == 0 {
            return Some(operand);
        }
        if matches!(token_frame, RecipeReferenceTokenFrame::Packed) {
            continue;
        }
        ambiguous |= candidate.is_some();
        candidate = Some(operand);
    }
    if ambiguous {
        None
    } else {
        candidate
    }
}

struct DecodedRecipeReferenceOperand {
    references: Vec<cadmpeg_f3d_native::records::dimensions::DesignRecipeReference>,
    next: usize,
}

fn decode_recipe_reference_operand(
    prefix: &[u8],
    prefix_offset: u64,
    at: usize,
    token_frame: RecipeReferenceTokenFrame,
) -> Option<DecodedRecipeReferenceOperand> {
    let scanned = scan_recipe_reference_operand(prefix, at, token_frame)?;
    let selector_offset = prefix_offset.checked_add(u64::try_from(at).ok()?)?;
    let token_offset = prefix_offset.checked_add(u64::try_from(scanned.token_at).ok()?)?;
    let mut references = Vec::new();
    for reference_ordinal in 0..scanned.reference_count {
        let design_reference_at = scanned
            .references_at
            .checked_add(reference_ordinal.checked_mul(4)?)?;
        let design_reference =
            View::i32_le_at(prefix, design_reference_at).filter(|value| *value != 0)?;
        let design_reference_offset =
            prefix_offset.checked_add(u64::try_from(design_reference_at).ok()?)?;
        let token_copy = scanned.token.to_owned();
        let reference = cadmpeg_f3d_native::records::dimensions::DesignRecipeReference {
            selector: i64::from(scanned.selector),
            selector_offset,
            token: token_copy,
            token_integer: scanned.token_integer,
            discriminator: scanned.discriminator,
            token_offset,
            design_reference: i64::from(design_reference),
            design_reference_offset,
            candidate_faces: Vec::new(),
            candidate_edges: Vec::new(),
            alternate_selector_faces: Vec::new(),
            alternate_selector_edges: Vec::new(),
            operand_offset: None,
        };
        references.push(reference);
    }
    Some(DecodedRecipeReferenceOperand {
        references,
        next: scanned.next,
    })
}

fn is_decimal_integer_token(token: &[u8]) -> bool {
    let digits = token.strip_prefix(b"-").unwrap_or(token);
    !digits.is_empty() && digits.iter().all(u8::is_ascii_digit)
}

/// Whether `bytes` close the operand sequence of a standard recipe prefix: a
/// zero operand count, or a counted run of operands whose names have an empty
/// token. The run ends where `bytes` end; after a run of one name, two zero
/// bytes can follow.
fn recipe_reference_suffix(bytes: &[u8]) -> bool {
    if bytes == [0; 4] {
        return true;
    }
    let Some(table) = closing_table(bytes, ClosingName::WithDiscriminator) else {
        return false;
    };
    match bytes.get(table.end..) {
        Some([]) => true,
        Some([0, 0]) => table.name_count == 1,
        _ => false,
    }
}

/// Whether the names of a closing table end with a discriminator, as those of
/// a standard prefix do.
#[derive(Clone, Copy)]
enum ClosingName {
    WithDiscriminator,
    WithoutDiscriminator,
}

impl ClosingName {
    const fn discriminator_len(self) -> usize {
        match self {
            Self::WithDiscriminator => 4,
            Self::WithoutDiscriminator => 0,
        }
    }
}

struct ClosingTable {
    end: usize,
    name_count: usize,
}

/// The closing table with entries that starts `bytes`.
fn closing_table(bytes: &[u8], form: ClosingName) -> Option<ClosingTable> {
    /// Bytes of an entry with one name that stores one Design reference and no
    /// discriminator.
    const MINIMUM_ENTRY_SIZE: usize = 20;

    let minimum_entry_size = MINIMUM_ENTRY_SIZE.checked_add(form.discriminator_len())?;
    let max_entries = bytes.len().checked_div(minimum_entry_size)?;
    let entry_count = View::u32_le_at(bytes, 0)
        .map(index_from_u32)
        .filter(|count| (1..=max_entries).contains(count))?;
    let mut name_total = 0usize;
    let mut at = 4usize;
    let max_names = bytes.len().checked_div(4_usize)?;
    for _ in 0..entry_count {
        let name_count = View::u32_le_at(bytes, at)
            .map(index_from_u32)
            .filter(|count| (1..=max_names).contains(count))?;
        at = at.checked_add(4)?;
        for _ in 0..name_count {
            at = tokenless_name_end(bytes, at, form)?;
        }
        name_total = name_total.checked_add(name_count)?;
    }
    Some(ClosingTable {
        end: at,
        name_count: name_total,
    })
}

/// The end of the name at `at` of a closing table: an empty length-prefixed
/// token, the token integer zero, a counted run of nonzero Design references,
/// and, in a standard prefix, the discriminator zero.
fn tokenless_name_end(bytes: &[u8], at: usize, form: ClosingName) -> Option<usize> {
    if View::u32_le_at(bytes, at)? != 0 || View::u32_le_at(bytes, at.checked_add(4)?)? != 0 {
        return None;
    }
    let references_at = at.checked_add(12)?;
    let reference_count = cadmpeg_core::decode::bounded_len(
        u64::from(View::u32_le_at(bytes, at.checked_add(8)?).filter(|count| *count != 0)?),
        4,
        bytes.len().checked_sub(references_at)?,
    )?;
    let references_end = references_at.checked_add(reference_count.checked_mul(4)?)?;
    let references = bytes.get(references_at..references_end)?;
    let end = references_end.checked_add(form.discriminator_len())?;
    let discriminator = bytes.get(references_end..end)?;
    let is_name = references.chunks_exact(4).all(|word| word != [0; 4])
        && discriminator.iter().all(|byte| *byte == 0);
    is_name.then_some(end)
}

pub(crate) struct RecipeTags<'a> {
    by_reference: cadmpeg_f3d_native::history_records::fast_map::FastMap<
        i64,
        Vec<&'a PersistentSubentityTag>,
    >,
    discriminated: HashSet<&'a str>,
    past: Option<Box<RecipeTags<'a>>>,
}

impl<'a> RecipeTags<'a> {
    pub(crate) fn new(tags: &'a [PersistentSubentityTag]) -> Self {
        let of = |discriminated: HashSet<&'a str>| Self {
            by_reference: cadmpeg_f3d_native::history_records::fast_map::FastMap::default(),
            discriminated,
            past: None,
        };
        let mut index =
            of(cadmpeg_f3d_native::records::sketch_links::discriminated_attributes(tags));
        for tag in tags {
            if tag.is_past() {
                let discriminated = &index.discriminated;
                index
                    .past
                    .get_or_insert_with(|| Box::new(of(discriminated.clone())))
                    .insert(tag);
            } else {
                index.insert(tag);
            }
        }
        index
    }

    pub(crate) fn of_past_bodies(
        tags: &'a [PersistentSubentityTag],
        replaced: &'a [PersistentSubentityTag],
    ) -> Self {
        let mut index = Self {
            by_reference: cadmpeg_f3d_native::history_records::fast_map::FastMap::default(),
            discriminated: HashSet::new(),
            past: None,
        };
        for tag in tags.iter().filter(|tag| tag.is_past()).chain(replaced) {
            index.insert(tag);
        }
        index
    }

    fn insert(&mut self, tag: &'a PersistentSubentityTag) {
        for &id in &tag.design_references {
            let group = self.by_reference.entry(id).or_default();
            if group.last().is_none_or(|&last| !std::ptr::eq(last, tag)) {
                group.push(tag);
            }
        }
    }

    fn matching(&self, id: i64) -> impl Iterator<Item = &'a PersistentSubentityTag> + '_ {
        self.by_reference.get(&id).into_iter().flatten().copied()
    }

    pub(crate) fn current_then_past(&self) -> impl Iterator<Item = &Self> {
        std::iter::once(self).chain(self.past.as_deref())
    }

    pub(crate) fn recipe_faces(
        &self,
        id: i64,
        names: &[cadmpeg_f3d_native::records::dimensions::DesignRecipeReference],
        owner: &str,
    ) -> Vec<cadmpeg_ir::ids::FaceId> {
        self.recipe_faces_where(id, names, owner, |_| true)
    }

    pub(crate) fn recipe_faces_where(
        &self,
        id: i64,
        names: &[cadmpeg_f3d_native::records::dimensions::DesignRecipeReference],
        owner: &str,
        admits: impl Fn(&PersistentSubentityTag) -> bool,
    ) -> Vec<cadmpeg_ir::ids::FaceId> {
        let mut faces = Vec::new();
        let mut named = Vec::new();
        for tag in self.matching(id).filter(|tag| {
            cadmpeg_f3d_native::ids::same_native_occurrence(&tag.id, owner) && admits(tag)
        }) {
            let cadmpeg_ir::attributes::AttributeTarget::Face(face) = &tag.target else {
                continue;
            };
            if !self.discriminated.contains(tag.attribute_id()) {
                faces.push(face.clone());
            } else if names.iter().any(|name| name.candidate_faces.contains(face)) {
                named.push(face.clone());
            }
        }
        if faces.is_empty() {
            faces = named;
        }
        faces.sort_by(|left, right| left.as_str().cmp(right.as_str()));
        faces.dedup();
        faces
    }

    pub(crate) fn answering<'t>(
        &'t self,
        owner: &str,
        names: &[cadmpeg_f3d_native::records::dimensions::DesignRecipeReference],
        recipe: Option<i64>,
    ) -> &'t Self {
        let Some(past) = &self.past else {
            return self;
        };
        let owned = |tag: &PersistentSubentityTag| {
            cadmpeg_f3d_native::ids::same_native_occurrence(&tag.id, owner)
        };
        let named = |tags: &Self| {
            names.iter().any(|name| {
                tags.matching(name.design_reference)
                    .any(|tag| owned(tag) && is_named(tag, name))
            })
        };
        let joined = |tags: &Self| {
            recipe.is_some_and(|id| {
                tags.matching(id).any(|tag| {
                    owned(tag)
                        && matches!(tag.target, cadmpeg_ir::attributes::AttributeTarget::Face(_))
                })
            })
        };
        if !named(self) && (named(past) || !joined(self) && joined(past)) {
            past
        } else {
            self
        }
    }

    /// Binds each reference unless `bound` already holds, and returns the faces
    /// of the recipe's own reference.
    pub(crate) fn answer_faces(
        &self,
        owner: &str,
        references: &mut [cadmpeg_f3d_native::records::dimensions::DesignRecipeReference],
        recipe: Option<i64>,
        bound: bool,
    ) -> Vec<cadmpeg_ir::ids::FaceId> {
        let tags = self.answering(owner, references, recipe);
        if !bound {
            for reference in references.iter_mut() {
                tags.bind_answer(reference, owner);
            }
        }
        recipe.map_or_else(Vec::new, |id| tags.recipe_faces(id, references, owner))
    }

    pub(crate) fn bind(
        &self,
        reference: &mut cadmpeg_f3d_native::records::dimensions::DesignRecipeReference,
        owner: &str,
    ) {
        let id = reference.design_reference;
        let past = self.past.iter().flat_map(|past| past.matching(id));
        bind_recipe_reference_candidates(reference, self.matching(id).chain(past), Some(owner));
    }

    pub(crate) fn bind_answer(
        &self,
        reference: &mut cadmpeg_f3d_native::records::dimensions::DesignRecipeReference,
        owner: &str,
    ) {
        let id = reference.design_reference;
        bind_recipe_reference_candidates(reference, self.matching(id), Some(owner));
    }
}

pub(crate) fn bind_dimension_recipe_reference_candidates(
    records: &mut [DesignDimensionRecipeRecord],
    tags: &[PersistentSubentityTag],
) {
    if records.is_empty() {
        return;
    }
    let tags = RecipeTags::new(tags);
    for record in records {
        for reference in &mut record.references {
            tags.bind(reference, &record.id);
        }
    }
}

fn is_named(
    tag: &PersistentSubentityTag,
    name: &cadmpeg_f3d_native::records::dimensions::DesignRecipeReference,
) -> bool {
    tag.token.as_str() == name.token
        && tag.token_integer == name.token_integer
        && tag.discriminator == name.discriminator
        && tag.design_references.contains(&name.design_reference)
}

pub(crate) fn bind_recipe_reference_candidates<'a>(
    reference: &mut cadmpeg_f3d_native::records::dimensions::DesignRecipeReference,
    tags: impl IntoIterator<Item = &'a PersistentSubentityTag>,
    owner_id: Option<&str>,
) {
    use cadmpeg_ir::attributes::AttributeTarget;

    reference.candidate_faces.clear();
    reference.candidate_edges.clear();
    reference.alternate_selector_faces.clear();
    reference.alternate_selector_edges.clear();
    for tag in tags {
        let named = is_named(tag, reference)
            && owner_id.is_none_or(|owner_id| {
                cadmpeg_f3d_native::ids::same_native_occurrence(&tag.id, owner_id)
            });
        if !named {
            continue;
        }
        let matching_selector = tag.selector == reference.selector;
        match (&tag.target, matching_selector) {
            (AttributeTarget::Face(face), true) => reference.candidate_faces.push(face.clone()),
            (AttributeTarget::Edge(edge), true) => reference.candidate_edges.push(edge.clone()),
            (AttributeTarget::Face(face), false) => {
                reference.alternate_selector_faces.push(face.clone());
            }
            (AttributeTarget::Edge(edge), false) => {
                reference.alternate_selector_edges.push(edge.clone());
            }
            _ => {}
        }
    }
    reference
        .candidate_faces
        .sort_by(|a, b| a.as_str().cmp(b.as_str()));
    reference.candidate_faces.dedup();
    reference
        .candidate_edges
        .sort_by(|a, b| a.as_str().cmp(b.as_str()));
    reference.candidate_edges.dedup();
    reference
        .alternate_selector_faces
        .sort_by(|a, b| a.as_str().cmp(b.as_str()));
    reference.alternate_selector_faces.dedup();
    reference
        .alternate_selector_edges
        .sort_by(|a, b| a.as_str().cmp(b.as_str()));
    reference.alternate_selector_edges.dedup();
}

pub(crate) fn bind_dimension_recipe_edge_operands(
    records: &mut [DesignDimensionRecipeRecord],
    operands: &[DesignEdgeOperand],
) {
    let tails = EdgeRecipeTails::new(operands);
    for record in records {
        record.matching_edge_operand_ids = tails.matching_ids(record);
    }
}

/// The recipe program after its prelude of each edge operand, by stream.
pub(crate) struct EdgeRecipeTails<'a>(HashMap<Option<&'a str>, Vec<(&'a [i32], &'a str)>>);

impl<'a> EdgeRecipeTails<'a> {
    pub(crate) fn new(operands: &'a [DesignEdgeOperand]) -> Self {
        let mut tails = HashMap::<_, Vec<_>>::new();
        for operand in operands {
            let prelude = super::operands::recipe_structure::edge_recipe_prelude_length(
                &operand.recipe_program,
                &cadmpeg_core::decode::WorkBudget::new(
                    super::operands::recipe_structure::RECIPE_SIDE_SEARCH_WORK,
                ),
            );
            let tail = prelude.and_then(|length| operand.recipe_program.get(length..));
            if let Some(tail) = tail.filter(|tail| !tail.is_empty()) {
                tails
                    .entry(native_stream(&operand.id))
                    .or_default()
                    .push((tail, operand.id.as_str()));
            }
        }
        Self(tails)
    }

    /// The edge operands whose recipe the record embeds.
    pub(crate) fn matching_ids(&self, record: &DesignDimensionRecipeRecord) -> Vec<String> {
        let mut ids = self
            .0
            .get(&native_stream(&record.id))
            .into_iter()
            .flatten()
            .filter(|(tail, _)| {
                record
                    .program
                    .windows(tail.len())
                    .any(|window| window == *tail)
            })
            .map(|(_, id)| (*id).to_owned())
            .collect::<Vec<_>>();
        ids.sort();
        ids.dedup();
        ids
    }
}

pub(super) fn recipe_record_prefix(
    bytes: &[u8],
    record_offset: usize,
    family_name_offset: usize,
    family_name_len: usize,
) -> Option<(usize, &[u8])> {
    let prefix_offset = record_offset.checked_add(11)?;
    let prefix_end = family_name_offset.checked_sub(4)?;
    if View::u32_le_at(bytes, prefix_end)? != u32::try_from(family_name_len).ok()? {
        return None;
    }
    let prefix = bytes.get(prefix_offset..prefix_end)?;
    Some((prefix_offset, prefix))
}

fn indexed_record_containing<'a>(
    bytes: &'a [u8],
    offsets: &IndexedRecordOffsets,
    start: usize,
    end: usize,
    member_offset: usize,
) -> Option<(usize, &'a str, u32, usize)> {
    if start > member_offset || member_offset >= end || end > bytes.len() {
        return None;
    }
    let mut cursor = start;
    let mut containing = None;
    while let Some(at) = offsets.next_offset(cursor) {
        if at >= end {
            break;
        }
        if at > member_offset {
            return containing
                .map(|(offset, class_tag, record_index)| (offset, class_tag, record_index, at));
        }
        let (class_tag, after_tag) = dimension_class_tag(bytes, at)?;
        containing = Some((at, class_tag, View::u32_le_at(bytes, after_tag)?));
        cursor = at.checked_add(11)?;
    }
    containing.map(|(offset, class_tag, record_index)| (offset, class_tag, record_index, end))
}

pub(super) fn contiguous_i32_program(bytes: &[u8], start: usize, end: usize) -> Option<Vec<i32>> {
    let view = View::over_retained(bytes).child(start, end)?;
    if view.remaining() == 0 || !view.remaining().is_multiple_of(4) {
        return None;
    }

    let mut program = Vec::new();
    for at in (start..end).step_by(4) {
        program.push(View::i32_le_at(bytes, at)?);
    }
    Some(program)
}

pub(super) struct RecipeEnvelope {
    pub(super) prefix_offset: u64,
    pub(super) prefix_bytes: Vec<u8>,
    pub(super) references: Vec<cadmpeg_f3d_native::records::dimensions::DesignRecipeReference>,
    pub(super) program_at: usize,
    pub(super) program: Vec<i32>,
}

// resource-cap: MAX_RECIPE_PROGRAM_BYTES = N
const MAX_RECIPE_PROGRAM_BYTES: usize = 256 * 1024;

/// The [`recipe_envelope`] of an operand recipe. A program over the limit is an
/// error that the reader of the operand reports.
pub(super) fn operand_recipe_envelope(
    bytes: &[u8],
    record_at: usize,
    recipe_at: usize,
    family_name_len: usize,
    program_end: usize,
) -> Option<Result<RecipeEnvelope, CodecError>> {
    let length = program_end.checked_sub(recipe_at.checked_add(family_name_len)?)?;
    if length > MAX_RECIPE_PROGRAM_BYTES && length.is_multiple_of(4) {
        recipe_record_prefix(bytes, record_at, recipe_at, family_name_len)?;
        return Some(Err(CodecError::malformed(format_args!(
            "recipe program at byte {recipe_at} has {length} bytes, over the limit of {MAX_RECIPE_PROGRAM_BYTES}"
        ))));
    }
    recipe_envelope(bytes, record_at, recipe_at, family_name_len, program_end).map(Ok)
}

/// Prefix, selector references and i32 program of one construction recipe.
pub(super) fn recipe_envelope(
    bytes: &[u8],
    record_at: usize,
    recipe_at: usize,
    family_name_len: usize,
    program_end: usize,
) -> Option<RecipeEnvelope> {
    let (prefix_at, prefix) = recipe_record_prefix(bytes, record_at, recipe_at, family_name_len)?;
    let prefix_offset = u64::try_from(prefix_at).ok()?;
    let program_at = recipe_at.checked_add(family_name_len)?;
    let references = decode_recipe_references(prefix, prefix_offset);
    let program = contiguous_i32_program(bytes, program_at, program_end)?;
    Some(RecipeEnvelope {
        prefix_offset,
        prefix_bytes: prefix.to_vec(),
        references,
        program_at,
        program,
    })
}

#[derive(Clone, Copy)]
enum LocusPairLayout {
    TwoGeometry,
    LeadingNull,
}

pub(crate) fn decode_dimension_locus_pairs(
    inputs: &DimensionDecodeInputs<'_>,
) -> Result<Vec<DesignDimensionLocusPair>, CodecError> {
    decode_locus_pairs(
        inputs,
        &HashSet::new(),
        LocusPairLayout::TwoGeometry,
        ":design-dimension-locus-pair#",
    )
}

fn decode_locus_pairs(
    inputs: &DimensionDecodeInputs<'_>,
    claimed: &HashSet<(&str, u32)>,
    layout: LocusPairLayout,
    id_infix: &'static str,
) -> Result<Vec<DesignDimensionLocusPair>, CodecError> {
    let parameters = dimension_parameter_index(inputs.parameters);
    let by_offset = DimensionOwners::new(inputs.owners, parameters.values().copied());
    let mut null_loci = HashMap::new();
    let mut out = Vec::new();
    for_each_dimension_companion(inputs, &parameters, claimed, |owned| {
        let null_locus = *null_loci
            .entry(owned.entry_name.to_owned())
            .or_insert_with(|| NullLocus::of_stream(inputs.scan, owned.entry_name));
        let Some(mut pair) = find_dimension_locus_pair_with_offsets(
            owned.bytes,
            Some(owned.offsets),
            (owned.start, owned.end),
            owned.companion_record_index,
            owned.geometry_indices,
            null_locus,
            layout,
        ) else {
            return;
        };
        pair.id = design_record_id(owned.entry_name, id_infix, pair.byte_offset());
        let Some(governing_companion_record_index) =
            by_offset.following(&pair.id, pair.paired_byte_offset())
        else {
            return;
        };
        pair.governing_companion_record_index = governing_companion_record_index;
        out.push(pair);
    })?;
    out.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(out)
}

struct OwnedInterval<'a> {
    scope: &'a str,
    companion_record_index: u32,
    entry_name: &'a str,
    bytes: &'a [u8],
    offsets: &'a IndexedRecordOffsets,
    start: usize,
    end: usize,
    geometry_indices: &'a HashSet<u32>,
}

fn for_each_dimension_companion(
    inputs: &DimensionDecodeInputs<'_>,
    parameters: &cadmpeg_f3d_native::history_records::fast_map::FastMap<
        (&str, u32),
        &DesignParameter,
    >,
    claimed: &HashSet<(&str, u32)>,
    mut visit: impl FnMut(&OwnedInterval<'_>),
) -> Result<(), CodecError> {
    let &DimensionDecodeInputs {
        scan,
        owners,
        companions,
        scopes,
        headers,
        points,
        curves,
        ..
    } = inputs;
    let dimension_companions = dimension_companion_keys(owners, parameters);
    let bounds = CompanionBounds::new(parameters.values().copied(), owners, scopes, headers);
    let geometry = dimension_geometry_indices(points, curves);
    let no_geometry = HashSet::new();
    for (companion, scope) in companions.iter().filter_map(|companion| {
        let scope = native_stream(companion.id())?;
        let key = (scope, companion.record_index());
        (dimension_companions.contains(&key) && !claimed.contains(&key))
            .then_some((companion, scope))
    }) {
        let entry = scan.design_stream_entry_for_scope(ContainerRole::Bulkstream, scope);
        let Some(entry) = entry else {
            continue;
        };
        let geometry_indices = geometry.get(scope).unwrap_or(&no_geometry);
        let bytes = scan.entry_bytes(&entry.name)?;
        let offsets = scan.design_record_offsets(&entry.name)?;
        let Some((start, end)) = bounds.interval(companion, bytes.len()) else {
            continue;
        };
        visit(&OwnedInterval {
            scope,
            companion_record_index: companion.record_index(),
            entry_name: &entry.name,
            bytes,
            offsets: &offsets,
            start,
            end,
            geometry_indices,
        });
    }
    Ok(())
}

pub(crate) struct DimensionOwners<'a>(
    cadmpeg_f3d_native::history_records::fast_map::FastMap<(&'a str, u64), Option<u32>>,
);

impl<'a> DimensionOwners<'a> {
    pub(crate) fn new<'p>(
        owners: &'a [DesignParameterOwner],
        parameters: impl IntoIterator<Item = &'p DesignParameter>,
    ) -> Self {
        use cadmpeg_f3d_native::history_records::fast_map::FastMap;
        let mut dimensions = FastMap::default();
        for parameter in parameters {
            if let Some(stream) = native_stream(&parameter.id) {
                let key = (stream, parameter.record_index);
                cadmpeg_core::decode::insert_unique(&mut dimensions, key, parameter.kind());
            }
        }
        let mut index = FastMap::default();
        for owner in owners {
            let Some(stream) = native_stream(owner.id()) else {
                continue;
            };
            if dimensions.get(&(stream, owner.parameter_record_index()))
                == Some(&Some(DesignParameterKind::Dimension))
            {
                cadmpeg_core::decode::insert_unique(
                    &mut index,
                    (stream, owner.byte_offset()),
                    owner.companion_record_index(),
                );
            }
        }
        Self(index)
    }

    pub(crate) fn following(&self, id: &str, paired_offset: u64) -> Option<u32> {
        *self
            .0
            .get(&(native_stream(id)?, paired_offset.checked_add(59)?))?
    }
}

fn unique_locus_pair(
    bytes: &[u8],
    offsets: Option<&IndexedRecordOffsets>,
    start: usize,
    end: usize,
    parse: impl Fn(usize) -> Option<DesignDimensionLocusPair>,
) -> Option<DesignDimensionLocusPair> {
    let parse = |at| parse(at).filter(|pair| pair.paired_byte_offset() < u64_from_index(end));
    let mut candidate = parse(start);
    let mut position = start.checked_add(1);
    while let Some(at) = position.and_then(|position| match offsets {
        Some(offsets) => offsets.next_offset(position),
        None => next_indexed_record_offset(bytes, position),
    }) {
        if at >= end {
            break;
        }
        if let Some(pair) = parse(at) {
            if candidate.is_some() {
                return None;
            }
            candidate = Some(pair);
        }
        position = at.checked_add(1);
    }
    candidate
}

#[cfg(test)]
fn find_dimension_locus_pair(
    bytes: &[u8],
    start: usize,
    end: usize,
    companion_record_index: u32,
    geometry_indices: &HashSet<u32>,
    null_locus: NullLocus,
    layout: LocusPairLayout,
) -> Option<DesignDimensionLocusPair> {
    find_dimension_locus_pair_with_offsets(
        bytes,
        None,
        (start, end),
        companion_record_index,
        geometry_indices,
        null_locus,
        layout,
    )
}

fn find_dimension_locus_pair_with_offsets(
    bytes: &[u8],
    offsets: Option<&IndexedRecordOffsets>,
    (start, end): (usize, usize),
    companion_record_index: u32,
    geometry_indices: &HashSet<u32>,
    null_locus: NullLocus,
    layout: LocusPairLayout,
) -> Option<DesignDimensionLocusPair> {
    unique_locus_pair(bytes, offsets, start, end, |at| {
        parse_dimension_locus_pair_with_offsets(
            bytes,
            offsets,
            at,
            companion_record_index,
            geometry_indices,
            null_locus,
            layout,
        )
    })
}

fn pair_kind_mask(bytes: &[u8], paired_byte_offset: usize) -> Option<u64> {
    const REFERENCE: usize = 11;
    const MEMBERS: usize = 2;
    const TAIL_BEFORE_PAIRED: usize = 1 + MEMBERS * REFERENCE + 4;
    let count = paired_byte_offset.checked_sub(TAIL_BEFORE_PAIRED)?;
    let owner = count.checked_sub(REFERENCE)?;
    let referenced = |at: usize| {
        bytes.get(at..).is_some_and(|slice| {
            slice.first() == Some(&1) && slice.get(5..REFERENCE) == Some(&[0; 6])
        })
    };
    let held = referenced(owner)
        && View::u32_le_at(bytes, count).and_then(|count| usize::try_from(count).ok())
            == Some(MEMBERS)
        && (0..MEMBERS).all(|member| {
            count
                .checked_add(4)
                .and_then(|start| start.checked_add(member.checked_mul(REFERENCE)?))
                .is_some_and(referenced)
        })
        && bytes.get(paired_byte_offset.checked_sub(1)?) == Some(&0);
    held.then(|| View::u64_le_at(bytes, owner.checked_sub(8)?))?
}

pub(super) fn dimension_class_tag(bytes: &[u8], at: usize) -> Option<(&str, usize)> {
    let (tag, after) = lp_ascii_filtered_view(bytes, at, 3..=3, u8::is_ascii_digit)?;
    (!tag.starts_with('0')).then_some((tag, after))
}

fn locus_pair_head<'a>(
    bytes: &'a [u8],
    start: usize,
    member_count: u32,
    geometry_indices: &HashSet<u32>,
    null_locus: NullLocus,
) -> Option<(&'a str, u32)> {
    let (class_tag, after_tag) = dimension_class_tag(bytes, start)?;
    let record_index = View::u32_le_at(bytes, after_tag)?;
    let frame = bytes.get(start..)?;
    if after_tag != start.checked_add(7)?
        || frame.get(11..19) != Some(&[0; 8])
        || frame.get(19) != Some(&1)
        || View::u32_le_at(frame, 20) != Some(member_count)
        || frame.get(24) != Some(&1)
        || View::u32_le_at(frame, 25).is_none_or(|index| !null_locus.names(index, geometry_indices))
        || frame.get(29..35) != Some(&[0; 6])
        || frame.get(39) != Some(&1)
        || frame.get(44..50) != Some(&[0; 6])
    {
        return None;
    }
    Some((class_tag, record_index))
}

fn paired_record<'a>(
    bytes: &'a [u8],
    offsets: Option<&IndexedRecordOffsets>,
    mut position: usize,
    record_index: u32,
) -> Option<(usize, &'a str)> {
    if let Some(offsets) = offsets {
        let at = offsets.first_at_or_after(position, record_index)?;
        let (candidate_tag, _) = dimension_class_tag(bytes, at)?;
        return Some((at, candidate_tag));
    }
    loop {
        let at = next_indexed_record_offset(bytes, position)?;
        let (candidate_tag, candidate_after_tag) = dimension_class_tag(bytes, at)?;
        if View::u32_le_at(bytes, candidate_after_tag) == Some(record_index) {
            return Some((at, candidate_tag));
        }
        position = at.checked_add(1)?;
    }
}

#[cfg(test)]
fn parse_dimension_locus_pair(
    bytes: &[u8],
    start: usize,
    companion_record_index: u32,
    geometry_indices: &HashSet<u32>,
    null_locus: NullLocus,
    layout: LocusPairLayout,
) -> Option<DesignDimensionLocusPair> {
    parse_dimension_locus_pair_with_offsets(
        bytes,
        None,
        start,
        companion_record_index,
        geometry_indices,
        null_locus,
        layout,
    )
}

fn parse_dimension_locus_pair_with_offsets(
    bytes: &[u8],
    offsets: Option<&IndexedRecordOffsets>,
    start: usize,
    companion_record_index: u32,
    geometry_indices: &HashSet<u32>,
    null_locus: NullLocus,
    layout: LocusPairLayout,
) -> Option<DesignDimensionLocusPair> {
    let member_count = match layout {
        LocusPairLayout::TwoGeometry => 3,
        LocusPairLayout::LeadingNull => 2,
    };
    let (class_tag, record_index) =
        locus_pair_head(bytes, start, member_count, geometry_indices, null_locus)?;
    let frame = bytes.get(start..)?;
    let (search_offset, first_geometry, first_at, second_geometry, second_at, opaque_index) =
        match layout {
            LocusPairLayout::TwoGeometry => {
                if frame.get(54) != Some(&1) || frame.get(59..65) != Some(&[0; 6]) {
                    return None;
                }
                let first = View::u32_le_at(frame, 40)?;
                let second = View::u32_le_at(frame, 55)?;
                if !geometry_indices.contains(&first) || !geometry_indices.contains(&second) {
                    return None;
                }
                let opaque_at = start.checked_add(35)?;
                (
                    69,
                    Some(NonZeroU32::new(first)?),
                    start.checked_add(40)?,
                    NonZeroU32::new(second)?,
                    start.checked_add(55)?,
                    Some(cadmpeg_f3d_native::records::identity::Located {
                        value: View::u32_le_at(frame, 35)?,
                        offset: u64_from_index(opaque_at),
                    }),
                )
            }
            LocusPairLayout::LeadingNull => {
                let geometry = View::u32_le_at(frame, 40)?;
                if !geometry_indices.contains(&geometry) {
                    return None;
                }
                (
                    54,
                    None,
                    start.checked_add(25)?,
                    NonZeroU32::new(geometry)?,
                    start.checked_add(40)?,
                    None,
                )
            }
        };
    let (paired_byte_offset, paired_class_tag) = paired_record(
        bytes,
        offsets,
        start.checked_add(search_offset)?,
        record_index,
    )?;
    let first_role_at = first_at.checked_add(10)?;
    let second_role_at = second_at.checked_add(10)?;
    let kind_mask = match layout {
        LocusPairLayout::TwoGeometry => pair_kind_mask(bytes, paired_byte_offset),
        LocusPairLayout::LeadingNull => None,
    };
    DesignDimensionLocusPair::try_new(
        cadmpeg_f3d_native::records::dimensions::DesignDimensionLocusPairDraft {
            id: String::new(),
            companion_record_index,
            governing_companion_record_index: companion_record_index,
            byte_offset: u64_from_index(start),
            class_tag: crate::design::decode::text::class_tag_from_view(class_tag).ok()?,
            record_index,
            frame_length: u64::try_from(paired_byte_offset.checked_sub(start)?).ok()?,
            opaque_index,
            loci: [
                cadmpeg_f3d_native::records::dimensions::DesignDimensionAnnotationOperand {
                    geometry_record_index: first_geometry,
                    geometry_reference_offset: u64_from_index(first_at),
                    role: View::u32_le_at(bytes, first_role_at)?,
                    role_offset: u64_from_index(first_role_at),
                },
                cadmpeg_f3d_native::records::dimensions::DesignDimensionAnnotationOperand {
                    geometry_record_index: Some(second_geometry),
                    geometry_reference_offset: u64_from_index(second_at),
                    role: View::u32_le_at(bytes, second_role_at)?,
                    role_offset: u64_from_index(second_role_at),
                },
            ],
            kind_mask,
            paired_class_tag: crate::design::decode::text::class_tag_from_view(paired_class_tag)
                .ok()?,
            paired_byte_offset: u64_from_index(paired_byte_offset),
        },
    )
    .ok()
}

pub(crate) fn decode_dimension_null_locus_pairs(
    inputs: &DimensionDecodeInputs<'_>,
    pairs: &[DesignDimensionLocusPair],
    groups: &[DesignDimensionLocusGroup],
) -> Result<Vec<DesignDimensionLocusPair>, CodecError> {
    let mut typed_companions = HashSet::new();
    for key in
        pairs
            .iter()
            .filter_map(|pair| Some((native_stream(&pair.id)?, pair.companion_record_index)))
            .chain(groups.iter().filter_map(|group| {
                Some((native_stream(&group.id)?, group.companion_record_index))
            }))
    {
        typed_companions.insert(key);
    }
    decode_locus_pairs(
        inputs,
        &typed_companions,
        LocusPairLayout::LeadingNull,
        ":design-dimension-null-locus-pair#",
    )
}

pub(crate) fn annotation_can_follow_parameter(
    parameter: &DesignParameter,
    owners: &[DesignParameterOwner],
    stored_records: &HashSet<(&str, u32)>,
) -> bool {
    let Some(stream) = native_stream(&parameter.id) else {
        return false;
    };
    parameter.owner_record_index().is_none_or(|index| {
        !stored_records.contains(&(stream, index))
            && !owners.iter().any(|owner| {
                native_stream(owner.id()) == Some(stream) && owner.record_index() == index
            })
    })
}

/// Decode paired `EntityGenesis` dimensional frames carrying annotation data
/// and a direct backlink to the governed parameter owner. The second value is
/// the number of frames of each stream scope that are read after a parameter or
/// before an owner without a scope only because a Position scope without
/// ordered references does not limit the interval (f3d-open-items.md DR-4471).
pub(crate) fn decode_dimension_annotation_frames(
    inputs: &DimensionDecodeInputs<'_>,
    entities: &[DesignEntityHeader],
) -> Result<(Vec<DesignDimensionAnnotationFrame>, BTreeMap<String, usize>), CodecError> {
    let &DimensionDecodeInputs {
        scan,
        parameters,
        owners,
        companions,
        scopes,
        headers,
        points,
        curves,
        ..
    } = inputs;
    let document_parameters = parameters;
    let parameters = dimension_parameter_index(parameters);
    let dimension_companions = dimension_companion_keys(owners, &parameters);
    let bounds = CompanionBounds::new(parameters.values().copied(), owners, scopes, headers);
    let geometry = dimension_geometry_indices(points, curves);
    let entities = sketch_entity_indices(entities);
    let no_indices = HashSet::new();
    let stored_records: HashSet<_> = headers
        .iter()
        .filter_map(|header| Some((native_stream(&header.id)?, header.record_index)))
        .collect();
    let mut out = Vec::new();
    let mut decoded = BTreeMap::new();
    let mut streams = Vec::new();
    let mut by_stream = HashMap::new();
    let mut offsets = HashMap::new();
    for companion in companions {
        let Some(stream) = native_stream(companion.id()) else {
            continue;
        };
        by_stream
            .entry(stream)
            .or_insert_with(|| {
                streams.push(stream);
                Vec::new()
            })
            .push(companion);
        offsets
            .entry((stream, companion.record_index()))
            .or_insert(companion.byte_offset());
    }
    let scope_offsets = crate::design::index_by_stream_record(scopes, |scope| {
        (scope.id.as_str(), scope.record_index)
    })
    .into_iter()
    .map(|(key, scope)| (key, scope.byte_offset()))
    .collect::<HashMap<_, _>>();
    let mut owned_extents = HashMap::new();
    let mut parameter_of_owner = HashMap::new();
    let mut ends = HashMap::new();
    let mut governed = HashMap::new();
    for owner in owners {
        let Some(stream) = native_stream(owner.id()) else {
            continue;
        };
        if let Some(parameter) = parameters.get(&(stream, owner.parameter_record_index())) {
            parameter_of_owner.insert((stream, owner.record_index()), *parameter);
        }
        if let (Some(&scope), Some(parameter)) = (
            scope_offsets.get(&(stream, owner.scope_record_index())),
            parameters.get(&(stream, owner.parameter_record_index())),
        ) {
            owned_extents.insert(
                (stream, owner.record_index()),
                scope..parameter.byte_offset(),
            );
        }
        let key = (stream, owner.companion_record_index());
        if dimension_companions.contains(&key) {
            governed
                .entry(stream)
                .or_insert_with(HashMap::new)
                .insert(owner.record_index(), key.1);
        }
        if let Some(&offset) = offsets.get(&key) {
            let end = ends
                .entry((stream, owner.scope_record_index()))
                .or_insert(offset);
            *end = (*end).min(offset);
        }
    }
    let mut curves_of_owner = HashMap::<_, Vec<_>>::new();
    for curve in curves {
        if let (Some(stream), Some(owner)) = (native_stream(&curve.id), curve.owner_reference) {
            curves_of_owner
                .entry((stream, owner))
                .or_default()
                .push(curve);
        }
    }
    for stream in streams {
        let Some(entry) = scan.design_stream_entry_for_scope(ContainerRole::Bulkstream, stream)
        else {
            continue;
        };
        let geometry_indices = geometry.get(stream).unwrap_or(&no_indices);
        let sketch_entities = entities.get(stream).unwrap_or(&no_indices);
        let null_locus = NullLocus::of_stream(scan, &entry.name);
        let governed_owners = governed.remove(stream).unwrap_or_default();
        let bytes = scan.entry_bytes(&entry.name)?;
        let offsets = scan.design_record_offsets(&entry.name)?;
        let mut intervals = Vec::new();
        for companion in &by_stream[stream] {
            let Some((start, end)) = bounds.interval(companion, bytes.len()) else {
                continue;
            };

            intervals.push((start, end, Some(companion.record_index()), None));
        }
        for interval in scopes.iter().filter_map(|scope| {
            if native_stream(&scope.id) != Some(stream) {
                return None;
            }
            let end = usize::try_from(*ends.get(&(stream, scope.record_index))?).ok()?;
            let start = usize::try_from(scope.byte_offset()).ok()?;
            (start < end).then_some((start, end, None, None))
        }) {
            intervals.push(interval);
        }
        for parameter in document_parameters.iter().filter(|parameter| {
            native_stream(&parameter.id) == Some(stream)
                && annotation_can_follow_parameter(parameter, owners, &stored_records)
        }) {
            if let Some(interval) = bounds.after_record(stream, parameter.byte_offset()) {
                intervals.push((interval.0, interval.1, None, Some(Anchor::Start)));
            }
        }
        intervals.extend(
            bounds
                .before_unscoped_owners(owners)
                .filter(|(owner_stream, _)| *owner_stream == stream)
                .map(|(_, (start, end))| (start, end, None, Some(Anchor::End))),
        );
        for (start, end, containing_companion_record_index, anchor) in intervals {
            let mut position = start;
            while position < end {
                let at = offsets.next_offset(position);
                let Some(at) = at.filter(|at| *at < end) else {
                    break;
                };
                if let Some(mut frame) = parse_dimension_annotation_frame_with_offsets(
                    bytes,
                    Some(&offsets),
                    at,
                    end,
                    containing_companion_record_index,
                    &governed_owners,
                    FrameReferences {
                        geometry_indices,
                        sketch_entities,
                        null_locus,
                    },
                ) {
                    if frame.paired_byte_offset() >= u64_from_index(end) {
                        let Some(next) = at.checked_add(1) else {
                            break;
                        };
                        position = next;
                        continue;
                    }
                    frame.id = design_record_id(
                        &entry.name,
                        ":design-dimension-annotation-frame#",
                        frame.byte_offset(),
                    );
                    let Ok(paired_at) = usize::try_from(frame.paired_byte_offset()) else {
                        return Err(CodecError::Malformed(
                            "F3D annotation paired offset is not representable".into(),
                        ));
                    };
                    position = paired_at.checked_add(1).ok_or_else(|| {
                        CodecError::Malformed("F3D annotation paired offset overflow".into())
                    })?;
                    let to_anchor = match anchor {
                        Some(Anchor::Start) => u64_from_index(start)..frame.byte_offset(),
                        Some(Anchor::End) => frame.byte_offset()..u64_from_index(end),
                        None => 0..0,
                    };
                    let past_a_position = bounds.first_position(stream, to_anchor).is_some();
                    decoded
                        .entry((stream, frame.byte_offset()))
                        .and_modify(|held| *held &= past_a_position)
                        .or_insert_with(|| {
                            out.push(frame);
                            past_a_position
                        });
                } else {
                    let Some(next) = at.checked_add(1) else {
                        break;
                    };
                    position = next;
                }
            }
        }
        let mut candidates = Vec::new();
        for record in registered_dimension_frames(scan, &entry.name)? {
            let (start, end) = (record.start, record.end);
            if decoded.get(&(stream, u64_from_index(start))) == Some(&false) {
                continue;
            }
            let Some(mut frame) = parse_dimension_annotation_frame_with_offsets(
                bytes,
                Some(&offsets),
                start,
                end,
                None,
                &governed_owners,
                FrameReferences {
                    geometry_indices,
                    sketch_entities,
                    null_locus,
                },
            )
            .filter(|frame| {
                owned_extents
                    .get(&(stream, frame.governing_owner_record_index))
                    .is_some_and(|extent| {
                        extent.contains(&frame.byte_offset())
                            && extent.contains(&frame.paired_byte_offset())
                    })
            }) else {
                continue;
            };
            frame.id = design_record_id(
                &entry.name,
                ":design-dimension-annotation-frame#",
                frame.byte_offset(),
            );
            candidates.push(frame);
        }
        let parameters_by_record = parameter_of_owner
            .iter()
            .map(|((scope, _), parameter)| ((*scope, parameter.record_index), *parameter))
            .collect::<HashMap<_, _>>();
        let readings = crate::design::dimensions::annotation_frame_readings(
            stream,
            out.iter()
                .filter(|frame| native_stream(&frame.id) == Some(stream))
                .chain(&candidates),
            owners,
            &parameters_by_record,
        );
        let mut registered = Vec::new();
        let mut repeating = Vec::new();
        for frame in candidates {
            let repeats = parameter_of_owner
                .get(&(stream, frame.governing_owner_record_index))
                .is_some_and(|parameter| {
                    crate::design::dimensions::repeats_a_radial_size(
                        stream,
                        parameter,
                        curves_of_owner
                            .get(&(stream, frame.owner_reference))
                            .into_iter()
                            .flatten()
                            .copied(),
                        &readings,
                    )
                });
            if repeats {
                repeating.push(frame);
            } else {
                registered.push(frame);
            }
        }
        let with_own_circle = own_radius::RadialOwners {
            stream,
            owners,
            parameters: &parameter_of_owner,
            curves,
            readings: &readings,
        }
        .with_own_circle(
            out.iter()
                .filter(|frame| native_stream(&frame.id) == Some(stream))
                .chain(&registered)
                .chain(&repeating),
        );
        repeating.retain(|frame| with_own_circle.contains(&frame.governing_owner_record_index));
        for frame in registered.into_iter().chain(repeating) {
            // The type table names the record of the frame, so a `Position`
            // between the frame and its owner does not leave it assumed.
            if decoded
                .insert((stream, frame.byte_offset()), false)
                .is_none()
            {
                out.push(frame);
            }
        }
    }
    out.sort_by(|a, b| a.id.cmp(&b.id));
    let mut past_a_position = BTreeMap::<String, usize>::new();
    for ((stream, _), _) in decoded.into_iter().filter(|(_, assumed)| *assumed) {
        let count = past_a_position.entry(stream.to_owned()).or_default();
        *count = count
            .checked_add(1)
            .ok_or_else(|| CodecError::malformed("F3D annotation frame count overflows"))?;
    }
    Ok((out, past_a_position))
}

#[derive(Debug, Clone, Copy)]
enum Anchor {
    Start,
    End,
}

/// Each record of `bulk_entry_name` that the sibling
/// `MetaStream` registers to a dimension frame type. A stream whose record
/// index does not read has none.
fn registered_dimension_frames(
    scan: &ContainerScan,
    bulk_entry_name: &str,
) -> Result<Vec<CachedDesignPrimaryFrame>, CodecError> {
    let Some(meta) = metadata_for_bulk_stream(scan, bulk_entry_name)?.filter(|meta| {
        meta.types
            .iter()
            .any(|row| typed::is_dimension_frame_type(row.type_guid.as_str()))
    }) else {
        return Ok(Vec::new());
    };
    let frames = readable(scan_cached_primary_frames(scan, bulk_entry_name))?
        .flatten()
        .unwrap_or_default();
    Ok(frames
        .iter()
        .filter(|frame| {
            meta.types
                .get(frame.type_ordinal)
                .is_some_and(|row| typed::is_dimension_frame_type(row.type_guid.as_str()))
        })
        .cloned()
        .collect())
}

/// The offsets of the registered dimension frames of each stream that are not
/// in `read` and whose parameter owner is not in `stated`.
pub(crate) fn unread_dimension_frames(
    scan: &ContainerScan,
    read: &HashSet<(&str, u64)>,
    stated: &HashSet<(&str, u32)>,
) -> Result<BTreeMap<String, Vec<u64>>, CodecError> {
    let mut unread = BTreeMap::<String, Vec<u64>>::new();
    for entry in scan
        .entries
        .iter()
        .filter(|entry| scan.is_design_stream(entry, ContainerRole::Bulkstream))
    {
        let stream = cadmpeg_f3d_native::ids::native_scope(&entry.name);
        let frames = registered_dimension_frames(scan, &entry.name)?;
        if frames.is_empty() {
            continue;
        }
        let bytes = scan.entry_bytes(&entry.name)?;
        for record in frames {
            let offset = u64_from_index(record.start);
            if has_dimension_frame_head(bytes, record.start)
                && !read.contains(&(stream.as_str(), offset))
                && frame_owner(bytes, record.start, record.end)
                    .is_none_or(|owner| !stated.contains(&(stream.as_str(), owner)))
            {
                unread.entry(stream.clone()).or_default().push(offset);
            }
        }
    }
    Ok(unread)
}

fn has_dimension_frame_head(bytes: &[u8], start: usize) -> bool {
    let Some(frame) = bytes.get(start..) else {
        return false;
    };
    frame.get(11..19) == Some(&[0; 8])
        && frame.get(19) == Some(&1)
        && View::u32_le_at(frame, 20).is_some_and(|count| (1..=64).contains(&count))
}

/// The parameter owner that the dimension frame at `start` names between its
/// annotation payload and its return run, in either reference form.
fn frame_owner(bytes: &[u8], start: usize, end: usize) -> Option<u32> {
    let record_index = View::u32_le_at(bytes, start.checked_add(7)?)?;
    let operands = start.checked_add(24)?;
    let scan_end = end.checked_add(11)?.min(bytes.len());
    let (paired, _) = paired_record(bytes.get(..scan_end)?, None, operands, record_index)
        .filter(|(paired, _)| *paired < end)?;
    let reaches_paired = |run_end: usize| {
        bytes
            .get(run_end..paired)
            .is_some_and(|rest| rest.iter().all(|byte| *byte == 0))
    };
    sole((operands..paired).filter_map(|at| {
        let marked = marked_record_reference(bytes, at)
            .map(|owner| (owner, MARKED_REFERENCE_LEN))
            .filter(|(_, len)| {
                at.checked_add(*len)
                    .and_then(|run_at| {
                        return_run_end(bytes, run_at, *len, |member| {
                            marked_record_reference(bytes, member).is_some()
                        })
                    })
                    .is_some_and(reaches_paired)
            });
        let typed = || {
            typed_local_reference(bytes, at)
                .map(|(owner, _)| (owner, TYPED_LOCAL_REFERENCE_LEN))
                .filter(|(_, len)| {
                    at.checked_add(*len)
                        .and_then(|run_at| {
                            return_run_end(bytes, run_at, *len, |member| {
                                typed_local_reference(bytes, member).is_some()
                            })
                        })
                        .is_some_and(reaches_paired)
                })
        };
        marked.or_else(typed).map(|(owner, _)| owner)
    }))
}

const MARKED_REFERENCE_LEN: usize = 11;

/// The end of the counted run at `at` of references of `reference_len` bytes.
fn return_run_end(
    bytes: &[u8],
    at: usize,
    reference_len: usize,
    is_reference: impl Fn(usize) -> bool,
) -> Option<usize> {
    let count = usize::try_from(View::u32_le_at(bytes, at)?).ok()?;
    if !(1..=64).contains(&count) {
        return None;
    }
    let first = at.checked_add(4)?;
    let end = first.checked_add(count.checked_mul(reference_len)?)?;
    (first..end)
        .step_by(reference_len)
        .all(is_reference)
        .then_some(end)
}

pub(super) fn annotation_property_block(
    bytes: &[u8],
    at: usize,
) -> Option<(Option<u64>, bool, usize)> {
    let properties = PropertyBlock::read(bytes, at)?;
    let entity_genesis = match properties.find("EntityGenesis") {
        Some(genesis) => Some(genesis.value.unsigned()?),
        None => None,
    };
    let absent = bytes.get(at) == Some(&annotation_absent_metadata::PRESENT_VALUE);
    Some((entity_genesis, absent, properties.end()))
}

#[cfg(test)]
fn parse_dimension_annotation_frame(
    bytes: &[u8],
    start: usize,
    end: usize,
    companion_record_index: Option<u32>,
    governed_owners: &HashMap<u32, u32>,
    references: FrameReferences<'_>,
) -> Option<DesignDimensionAnnotationFrame> {
    parse_dimension_annotation_frame_with_offsets(
        bytes,
        None,
        start,
        end,
        companion_record_index,
        governed_owners,
        references,
    )
}

struct PlainDimensionFrameHead<'a, T> {
    class_tag: &'a str,
    record_index: u32,
    operands: Vec<T>,
    end: usize,
}

fn parse_plain_dimension_frame_head<T>(
    bytes: &[u8],
    start: usize,
    read_operand: impl Fn(usize, Option<NonZeroU32>, u32) -> Option<T>,
    resolve_geometry: impl Fn(u32) -> Option<Option<NonZeroU32>>,
) -> Option<PlainDimensionFrameHead<'_, T>> {
    let (class_tag, after_tag) = dimension_class_tag(bytes, start)?;
    let frame = bytes.get(start..)?;
    if after_tag != start.checked_add(7)?
        || frame.get(11..19) != Some(&[0; 8])
        || frame.get(19) != Some(&1)
    {
        return None;
    }
    let record_index = View::u32_le_at(bytes, after_tag)?;
    let count = usize::try_from(View::u32_le_at(frame, 20)?).ok()?;
    if !(1..=64).contains(&count) {
        return None;
    }
    let mut position = start.checked_add(24)?;
    let mut operands = Vec::new();
    for _ in 0..count {
        let operand = bytes.get(position..)?;
        if operand.first() != Some(&1) || operand.get(5..11) != Some(&[0; 6]) {
            return None;
        }
        let stored = View::u32_le_at(operand, 1)?;
        let geometry_record_index = resolve_geometry(stored)?;
        let role = View::u32_le_at(operand, 11)?;
        operands.push(read_operand(position, geometry_record_index, role)?);
        position = position.checked_add(15)?;
    }
    Some(PlainDimensionFrameHead {
        class_tag,
        record_index,
        operands,
        end: position,
    })
}

fn parse_dimension_annotation_frame_with_offsets(
    bytes: &[u8],
    offsets: Option<&IndexedRecordOffsets>,
    start: usize,
    end: usize,
    companion_record_index: Option<u32>,
    governed_owners: &HashMap<u32, u32>,
    references: FrameReferences<'_>,
) -> Option<DesignDimensionAnnotationFrame> {
    let FrameReferences {
        geometry_indices,
        sketch_entities,
        null_locus,
    } = references;
    let PlainDimensionFrameHead {
        class_tag,
        record_index,
        operands,
        end: position,
    } = parse_plain_dimension_frame_head(
        bytes,
        start,
        |pos, geometry_record_index, role| {
            Some(DesignDimensionAnnotationOperand {
                geometry_record_index,
                geometry_reference_offset: u64_from_index(pos.checked_add(1)?),
                role,
                role_offset: u64_from_index(pos.checked_add(11)?),
            })
        },
        |stored| {
            let index = if null_locus.names(stored, geometry_indices) {
                None
            } else {
                Some(NonZeroU32::new(stored)?)
            };
            if index.is_some_and(|index| !geometry_indices.contains(&index.get())) {
                return None;
            }
            Some(index)
        },
    )?;
    let (entity_genesis, metadata_absent, annotation_byte_offset) =
        annotation_property_block(bytes, position)?;
    let (paired_byte_offset, paired_class_tag) = if let Some(offsets) = offsets {
        let at = offsets.first_at_or_after(annotation_byte_offset, record_index)?;
        if at >= end {
            return None;
        }
        let (tag, _) = dimension_class_tag(bytes, at)?;
        (at, tag)
    } else {
        let scan_end = end
            .checked_add(11)
            .map_or(bytes.len(), |limit| limit.min(bytes.len()));
        let scan_bytes = &bytes[..scan_end];
        let mut paired_search = annotation_byte_offset;
        loop {
            let at = next_indexed_record_offset(scan_bytes, paired_search)?;
            if at >= end {
                return None;
            }
            let (tag, after) = dimension_class_tag(bytes, at)?;
            if View::u32_le_at(bytes, after) == Some(record_index) {
                break (at, tag);
            }
            paired_search = at.checked_add(1)?;
        }
    };
    let mut matched_tail = None;
    for tail in paired_byte_offset
        .checked_sub(15)
        .into_iter()
        .flat_map(|last| annotation_byte_offset..last)
    {
        let Some(tail_bytes) = bytes.get(tail..) else {
            continue;
        };
        if tail_bytes.first() != Some(&1) || tail_bytes.get(5..11) != Some(&[0; 6]) {
            continue;
        }
        let Some(governing_owner_record_index) = View::u32_le_at(tail_bytes, 1) else {
            continue;
        };
        let Some(governing_companion_record_index) =
            governed_owners.get(&governing_owner_record_index).copied()
        else {
            continue;
        };
        let Some(return_count) =
            View::u32_le_at(tail_bytes, 11).and_then(|count| usize::try_from(count).ok())
        else {
            continue;
        };
        if return_count > 64 {
            continue;
        }
        let Some(mut cursor) = tail.checked_add(15) else {
            continue;
        };

        let mut return_members = Vec::new();
        let mut valid = true;
        for _ in 0..return_count {
            let Some(entry) = bytes.get(cursor..) else {
                valid = false;
                break;
            };
            if entry.first() != Some(&1) || entry.get(5..11) != Some(&[0; 6]) {
                valid = false;
                break;
            }
            let Some(reference) = View::u32_le_at(entry, 1).and_then(std::num::NonZeroU32::new)
            else {
                valid = false;
                break;
            };
            if !geometry_indices.contains(&reference.get()) {
                valid = false;
                break;
            }
            let Some(reference_offset) = cursor.checked_add(1) else {
                valid = false;
                break;
            };
            return_members.push(cadmpeg_f3d_native::records::identity::Located {
                value: reference,
                offset: u64_from_index(reference_offset),
            });
            let Some(next) = cursor.checked_add(11) else {
                valid = false;
                break;
            };
            cursor = next;
        }
        if !valid
            || bytes
                .get(cursor..paired_byte_offset)?
                .iter()
                .any(|byte| *byte != 0)
        {
            continue;
        }
        let mut operand_members = [0u32; 64];
        let mut operand_count = 0usize;
        for operand in &operands {
            if let Some(index) = operand.geometry_record_index {
                let Some(slot) = operand_members.get_mut(operand_count) else {
                    valid = false;
                    break;
                };
                *slot = index.get();
                let Some(next) = operand_count.checked_add(1) else {
                    valid = false;
                    break;
                };
                operand_count = next;
            }
        }
        if !valid {
            continue;
        }
        let mut returned = [0u32; 64];
        for (slot, member) in returned.iter_mut().zip(&return_members) {
            *slot = member.value.get();
        }
        operand_members[..operand_count].sort_unstable_by(Ord::cmp);
        returned[..return_members.len()].sort_unstable_by(Ord::cmp);
        if operand_members[..operand_count] != returned[..return_members.len()] {
            continue;
        }
        if matched_tail.is_some() {
            return None;
        }
        matched_tail = Some((
            tail,
            governing_owner_record_index,
            governing_companion_record_index,
            return_members,
        ));
    }
    let (tail, governing_owner_record_index, governing_companion_record_index, return_members) =
        matched_tail?;
    let paired = bytes.get(paired_byte_offset..)?;
    if paired.get(11..19) != Some(&[0; 8])
        || paired.get(19) != Some(&1)
        || paired.get(24..30) != Some(&[0; 6])
    {
        return None;
    }
    let owner_reference = View::u32_le_at(paired, 20)?;
    if !sketch_entities.contains(&owner_reference) {
        return None;
    }
    let annotation_bytes = bytes.get(annotation_byte_offset..tail)?.to_vec();
    let draft = cadmpeg_f3d_native::records::dimensions::DesignDimensionAnnotationFrameDraft {
        id: String::new(),
        companion_record_index,
        governing_companion_record_index,
        byte_offset: u64_from_index(start),
        class_tag: crate::design::decode::text::class_tag_from_view(class_tag).ok()?,
        record_index,
        frame_length: u64::try_from(paired_byte_offset.checked_sub(start)?).ok()?,
        operands,
        entity_genesis,
        metadata_absent,
        annotation_bytes,
        annotation_byte_offset: u64_from_index(annotation_byte_offset),
        governing_owner_record_index,
        governing_owner_reference_offset: u64_from_index(tail.checked_add(1)?),
        return_members,
        paired_class_tag: crate::design::decode::text::class_tag_from_view(paired_class_tag)
            .ok()?,
        paired_byte_offset: u64_from_index(paired_byte_offset),
        owner_reference,
        owner_reference_offset: u64_from_index(paired_byte_offset.checked_add(20)?),
    };
    DesignDimensionAnnotationFrame::try_new(draft).ok()
}

const DIMENSION_PRESENTATION_TYPE_GUID: &str = "6CCF41D5-40BE-48ED-A834-18F3EAED6C57";
const DIMENSION_PRESENTATION_V3_TYPE_GUID: &str = "8C780195-72C0-4a56-A911-E43AB14357F2";
const DIMENSION_PRESENTATION_PAIR_TYPE_GUID: &str = "90055C05-546C-4EE7-B3C9-3DD922AD0C9C";
const DIMENSION_PRESENTATION_V3_PAIR_TYPE_GUID: &str = "855F0A64-6286-4FFC-B918-BC394F600107";

fn is_dimension_presentation_pair_type(type_guid: &str) -> bool {
    type_guid.eq_ignore_ascii_case(DIMENSION_PRESENTATION_PAIR_TYPE_GUID)
        || type_guid.eq_ignore_ascii_case(DIMENSION_PRESENTATION_V3_PAIR_TYPE_GUID)
}

fn is_dimension_presentation_type(type_guid: &str) -> bool {
    type_guid.eq_ignore_ascii_case(DIMENSION_PRESENTATION_TYPE_GUID)
        || type_guid.eq_ignore_ascii_case(DIMENSION_PRESENTATION_V3_TYPE_GUID)
}

pub(crate) fn decode_dimension_presentation_frames(
    inputs: &DimensionDecodeInputs<'_>,
    entities: &[DesignEntityHeader],
) -> Result<Vec<DesignDimensionPresentationFrame>, CodecError> {
    let &DimensionDecodeInputs {
        scan,
        placements,
        parameters,
        owners,
        points,
        curves,
        ..
    } = inputs;
    let parameter_kinds = dimension_parameter_index(parameters);
    let mut sketch_scope_by_entity = HashMap::new();
    for placement in placements {
        let Some(stream) = native_stream(&placement.id) else {
            continue;
        };
        let Some(scope_record_index) = placement.scope_record_index else {
            continue;
        };

        sketch_scope_by_entity.insert((stream, placement.entity_id.suffix()), scope_record_index);
    }
    let mut dimension_owners = HashMap::<_, Vec<_>>::new();
    for owner in owners {
        let Some(stream) = native_stream(owner.id()) else {
            continue;
        };
        if parameter_kinds
            .get(&(stream, owner.parameter_record_index()))
            .is_some_and(|parameter| parameter.kind() == DesignParameterKind::Dimension)
        {
            dimension_owners
                .entry((stream, owner.scope_record_index()))
                .or_default()
                .push(owner);
        }
    }
    for owners in dimension_owners.values_mut() {
        owners.sort_by_key(|owner| owner.byte_offset());
    }
    let types = decode_types(scan)?;
    let geometry = dimension_geometry_indices(points, curves);
    let entities = sketch_entity_indices(entities);
    let no_indices = HashSet::new();
    let mut out = Vec::new();
    for entry in scan
        .entries
        .iter()
        .filter(|entry| scan.is_design_stream(entry, ContainerRole::Bulkstream))
    {
        let stream = cadmpeg_f3d_native::ids::native_scope(&entry.name);
        let stream_types = stream_types_by_class_tag(&types, &entry.name);
        let mut presentation_classes = HashMap::new();
        for (class_tag, design_type) in &stream_types {
            if is_dimension_presentation_type(design_type.type_guid.as_str()) {
                presentation_classes.insert(*class_tag, design_type.type_guid.as_str());
            }
        }
        if presentation_classes.is_empty() {
            continue;
        }
        let mut paired_classes = HashSet::new();
        for (class_tag, design_type) in &stream_types {
            if is_dimension_presentation_pair_type(design_type.type_guid.as_str()) {
                paired_classes.insert(u64::from(*class_tag));
            }
        }
        if paired_classes.is_empty() {
            continue;
        }
        let geometry_indices = geometry.get(stream.as_str()).unwrap_or(&no_indices);
        let sketch_entities = entities.get(stream.as_str()).unwrap_or(&no_indices);
        let bytes = scan.entry_bytes(&entry.name)?;
        let offsets = scan.design_record_offsets(&entry.name)?;
        for &raw in offsets.headers() {
            let start = raw.offset;
            let Some(class_tag) = raw.design_class_tag() else {
                continue;
            };
            let Some(primary_type_guid) = presentation_classes.get(&class_tag.code()) else {
                continue;
            };
            let Some(parsed) = parse_dimension_presentation_frame_with_offsets(
                bytes,
                Some(&offsets),
                start,
                primary_type_guid,
                geometry_indices,
                sketch_entities,
                &paired_classes,
            ) else {
                continue;
            };
            let mut frame = parsed;
            let Some(owner) =
                sketch_scope_by_entity
                    .get(&(stream.as_str(), u64::from(frame.owner_reference)))
                    .and_then(|scope| dimension_owners.get(&(stream.as_str(), *scope)))
                    .and_then(|owners| {
                        owners.get(owners.partition_point(|owner| {
                            owner.byte_offset() <= frame.paired_byte_offset
                        }))
                    })
            else {
                continue;
            };
            frame.id = design_record_id(
                &entry.name,
                ":design-dimension-presentation-frame#",
                frame.byte_offset,
            );
            frame.governing_owner_record_index = owner.record_index();
            frame.governing_parameter_record_index = owner.parameter_record_index();
            frame.governing_companion_record_index = owner.companion_record_index();

            out.push(frame);
        }
    }
    out.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(out)
}

#[cfg(test)]
fn parse_dimension_presentation_frame(
    bytes: &[u8],
    start: usize,
    primary_type_guid: &str,
    geometry_indices: &HashSet<u32>,
    sketch_entities: &HashSet<u32>,
    paired_classes: &HashSet<u64>,
) -> Option<DesignDimensionPresentationFrame> {
    parse_dimension_presentation_frame_with_offsets(
        bytes,
        None,
        start,
        primary_type_guid,
        geometry_indices,
        sketch_entities,
        paired_classes,
    )
}

fn parse_dimension_presentation_frame_with_offsets(
    bytes: &[u8],
    offsets: Option<&IndexedRecordOffsets>,
    start: usize,
    primary_type_guid: &str,
    geometry_indices: &HashSet<u32>,
    sketch_entities: &HashSet<u32>,
    paired_classes: &HashSet<u64>,
) -> Option<DesignDimensionPresentationFrame> {
    if !is_dimension_presentation_type(primary_type_guid) {
        return None;
    }
    let PlainDimensionFrameHead {
        class_tag,
        record_index,
        operands,
        end: position,
    } = parse_plain_dimension_frame_head(
        bytes,
        start,
        |pos, geometry_record_index, role| {
            Some(DesignDimensionPresentationOperand {
                geometry_record_index: geometry_record_index?,
                geometry_reference_offset: u64::try_from(pos.checked_add(1)?).ok()?,
                role,
                role_offset: u64::try_from(pos.checked_add(11)?).ok()?,
            })
        },
        |stored| {
            let index = NonZeroU32::new(stored)?;
            geometry_indices
                .contains(&index.get())
                .then_some(Some(index))
        },
    )?;
    let presentation_byte_offset = position;
    let (paired_byte_offset, paired_class_tag) = if let Some(offsets) = offsets {
        let candidate_offsets = offsets.offsets(record_index);
        let first = candidate_offsets.partition_point(|&at| at < position);
        let mut found = None;
        for &at in candidate_offsets.get(first..)? {
            let Some((tag, _)) = dimension_class_tag(bytes, at) else {
                continue;
            };
            if tag
                .parse::<u64>()
                .ok()
                .is_some_and(|class_tag| paired_classes.contains(&class_tag))
            {
                let paired = bytes.get(at..)?;
                if paired.get(11..19) != Some(&[0; 8]) || paired.get(19) != Some(&1) {
                    return None;
                }
                found = Some((at, tag));
                break;
            }
        }
        found?
    } else {
        let mut paired_search = position;
        loop {
            let at = next_indexed_record_offset(bytes, paired_search)?;
            let (tag, after) = dimension_class_tag(bytes, at)?;
            if View::u32_le_at(bytes, after) == Some(record_index)
                && tag
                    .parse::<u64>()
                    .ok()
                    .is_some_and(|class_tag| paired_classes.contains(&class_tag))
            {
                let paired = bytes.get(at..)?;
                if paired.get(11..19) != Some(&[0; 8]) || paired.get(19) != Some(&1) {
                    return None;
                }
                break (at, tag);
            }
            paired_search = at.checked_add(1)?;
        }
    };
    let owner_reference_offset = paired_byte_offset.checked_add(20)?;
    let owner_reference = View::u32_le_at(bytes, owner_reference_offset)?;
    if !sketch_entities.contains(&owner_reference) {
        return None;
    }
    let presentation_bytes = bytes
        .get(presentation_byte_offset..paired_byte_offset)?
        .to_vec();
    Some(DesignDimensionPresentationFrame {
        id: String::new(),
        byte_offset: u64::try_from(start).ok()?,
        class_tag: crate::design::decode::text::class_tag_from_view(class_tag).ok()?,
        record_index,
        frame_length: u64::try_from(paired_byte_offset.checked_sub(start)?).ok()?,
        operands,
        presentation_bytes: presentation_bytes.into(),
        presentation_byte_offset: u64::try_from(presentation_byte_offset).ok()?,
        paired_class_tag: crate::design::decode::text::class_tag_from_view(paired_class_tag)
            .ok()?,
        paired_byte_offset: u64::try_from(paired_byte_offset).ok()?,
        owner_reference,
        owner_reference_offset: u64::try_from(owner_reference_offset).ok()?,
        governing_owner_record_index: 0,
        governing_parameter_record_index: 0,
        governing_companion_record_index: 0,
    })
}

pub(crate) fn decode_dimension_locus_groups(
    inputs: &DimensionDecodeInputs<'_>,
    entities: &[DesignEntityHeader],
) -> Result<Vec<DesignDimensionLocusGroup>, CodecError> {
    let parameters = dimension_parameter_index(inputs.parameters);
    let entities = sketch_entity_indices(entities);
    let no_indices = HashSet::new();
    let mut out = Vec::new();
    for_each_dimension_companion(inputs, &parameters, &HashSet::new(), |owned| {
        let sketch_entities = entities.get(owned.scope).unwrap_or(&no_indices);
        let candidates = find_dimension_locus_groups_with_offsets(
            owned.bytes,
            Some(owned.offsets),
            owned.start,
            owned.end,
            owned.companion_record_index,
            owned.geometry_indices,
            sketch_entities,
        );
        for mut group in candidates {
            group.id = design_record_id(
                owned.entry_name,
                ":design-dimension-locus-group#",
                group.byte_offset,
            );
            out.push(group);
        }
    })?;
    out.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(out)
}

#[cfg(test)]
fn find_dimension_locus_groups(
    bytes: &[u8],
    start: usize,
    end: usize,
    companion_record_index: u32,
    geometry_indices: &HashSet<u32>,
    sketch_entities: &HashSet<u32>,
) -> Vec<DesignDimensionLocusGroup> {
    find_dimension_locus_groups_with_offsets(
        bytes,
        None,
        start,
        end,
        companion_record_index,
        geometry_indices,
        sketch_entities,
    )
}

fn find_dimension_locus_groups_with_offsets(
    bytes: &[u8],
    offsets: Option<&IndexedRecordOffsets>,
    start: usize,
    end: usize,
    companion_record_index: u32,
    geometry_indices: &HashSet<u32>,
    sketch_entities: &HashSet<u32>,
) -> Vec<DesignDimensionLocusGroup> {
    let parse = |at| {
        parse_dimension_locus_group(
            bytes,
            at,
            companion_record_index,
            geometry_indices,
            sketch_entities,
        )
        .filter(|group| group.next_byte_offset <= u64_from_index(end))
    };
    let mut candidates = Vec::new();
    if let Some(group) = parse(start) {
        candidates.push(group);
    }
    let mut position = start.checked_add(1);
    while let Some(at) = position.and_then(|position| match offsets {
        Some(offsets) => offsets.next_offset(position),
        None => next_indexed_record_offset(bytes, position),
    }) {
        if at >= end {
            break;
        }
        if let Some(group) = parse(at) {
            candidates.push(group);
        }
        position = at.checked_add(1);
    }
    candidates.sort_by_key(|group| group.byte_offset);
    candidates.dedup_by_key(|group| group.byte_offset);
    candidates
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum MemberOf {
    One(u32),
    Several,
}

/// Whether a companion interval passes `parameter` instead of ending there: a
/// frame with the wide expression trailer and the null owner that is no
/// document parameter (f3d-open-items.md DR-4322).
fn companion_interval_passes(parameter: &DesignParameter) -> bool {
    parameter.owner_record_index().is_none()
        && parameter.kind() != DesignParameterKind::User
        && parameter.expression_trailer_length() == Some(u64_from_index(wide_trailer::LEN))
}

pub(crate) struct CompanionBounds<'a> {
    owner_scopes: HashMap<(&'a str, u32), u32>,
    record_offsets: HashMap<&'a str, Vec<usize>>,
    passed_parameters: HashMap<&'a str, Vec<usize>>,
    /// Sorted offsets of the Position scopes without ordered references, which
    /// every interval passes (f3d-open-items.md DR-4471).
    passed_scopes: HashMap<&'a str, Vec<usize>>,
    member_headers: HashMap<&'a str, Vec<(usize, MemberOf)>>,
}

impl<'a> CompanionBounds<'a> {
    pub(crate) fn new(
        parameters: impl IntoIterator<Item = &'a DesignParameter>,
        owners: &'a [DesignParameterOwner],
        scopes: &'a [DesignParameterScope],
        headers: &'a [DesignRecordHeader],
    ) -> Self {
        let mut owner_scopes = HashMap::new();
        for owner in owners {
            if let Some(stream) = native_stream(owner.id()) {
                owner_scopes
                    .entry((stream, owner.record_index()))
                    .or_insert(owner.scope_record_index());
            }
        }
        let mut record_offsets = HashMap::<_, Vec<usize>>::new();
        let mut passed_parameters = HashMap::<_, Vec<usize>>::new();
        for parameter in parameters {
            if let (Some(stream), Ok(offset)) = (
                native_stream(&parameter.id),
                usize::try_from(parameter.byte_offset()),
            ) {
                record_offsets.entry(stream).or_default().push(offset);
                if companion_interval_passes(parameter) {
                    passed_parameters.entry(stream).or_default().push(offset);
                }
            }
        }
        for (id, offset) in owners
            .iter()
            .map(|owner| (owner.id().as_str(), owner.byte_offset()))
            .chain(
                scopes
                    .iter()
                    .filter(|scope| !has_no_references(scope))
                    .map(|scope| (scope.id.as_str(), scope.byte_offset())),
            )
        {
            if let (Some(stream), Ok(offset)) = (native_stream(id), usize::try_from(offset)) {
                record_offsets.entry(stream).or_default().push(offset);
            }
        }
        let mut passed_scopes = HashMap::<_, Vec<usize>>::new();
        for scope in scopes.iter().filter(|scope| has_no_references(scope)) {
            if let (Some(stream), Ok(offset)) = (
                native_stream(&scope.id),
                usize::try_from(scope.byte_offset()),
            ) {
                passed_scopes.entry(stream).or_default().push(offset);
            }
        }
        for offsets in [
            &mut record_offsets,
            &mut passed_parameters,
            &mut passed_scopes,
        ]
        .into_iter()
        .flat_map(HashMap::values_mut)
        {
            offsets.sort_unstable();
        }
        let mut member_of = HashMap::new();
        for scope in scopes {
            let Some(stream) = native_stream(&scope.id) else {
                continue;
            };
            for &member in scope.reference_members().values() {
                member_of
                    .entry((stream, member))
                    .and_modify(|of: &mut MemberOf| {
                        if *of != MemberOf::One(scope.record_index) {
                            *of = MemberOf::Several;
                        }
                    })
                    .or_insert(MemberOf::One(scope.record_index));
            }
        }
        let mut member_headers = HashMap::<_, Vec<_>>::new();
        for header in headers {
            let (Some(stream), Ok(offset)) = (
                native_stream(&header.id),
                usize::try_from(header.byte_offset),
            ) else {
                continue;
            };
            if let Some(&of) = member_of.get(&(stream, header.record_index)) {
                member_headers.entry(stream).or_default().push((offset, of));
            }
        }
        for rows in member_headers.values_mut() {
            rows.sort_unstable_by_key(|&(offset, _)| offset);
        }
        Self {
            owner_scopes,
            record_offsets,
            passed_parameters,
            passed_scopes,
            member_headers,
        }
    }

    pub(crate) fn after_record(&self, stream: &str, byte_offset: u64) -> Option<(usize, usize)> {
        let offsets = self.record_offsets.get(stream)?;
        let next = offsets.partition_point(|&offset| u64_from_index(offset) <= byte_offset);
        let start = usize::try_from(byte_offset).ok()?.checked_add(1)?;
        Some((start, *offsets.get(next)?))
    }

    pub(crate) fn before_unscoped_owners(
        &self,
        owners: &'a [DesignParameterOwner],
    ) -> impl Iterator<Item = (&'a str, (usize, usize))> + '_ {
        owners
            .iter()
            .filter(|owner| owner.is_unscoped())
            .filter_map(|owner| {
                let stream = native_stream(owner.id())?;
                let end = usize::try_from(owner.byte_offset()).ok()?;
                let offsets = self.record_offsets.get(stream)?;
                let before = offsets
                    .partition_point(|&offset| offset < end)
                    .checked_sub(1);
                let start = match before {
                    None => 0,
                    Some(last) => offsets.get(last)?.checked_add(1)?,
                };
                Some((stream, (start, end)))
            })
    }

    pub(super) fn interval(
        &self,
        companion: &DesignParameterCompanion,
        stream_length: usize,
    ) -> Option<(usize, usize)> {
        let stream = native_stream(companion.id())?;
        let owning_scope = self
            .owner_scopes
            .get(&(stream, companion.owner_record_index()))
            .copied();
        let start = companion
            .payload_byte_offset()
            .and_then(|offset| usize::try_from(offset).ok())?;
        let after = companion.byte_offset();
        let record = self.record_offsets.get(stream).and_then(|offsets| {
            let passed = self.passed_parameters.get(stream);
            offsets[offsets.partition_point(|&offset| u64_from_index(offset) <= after)..]
                .iter()
                .copied()
                .find(|offset| passed.is_none_or(|passed| passed.binary_search(offset).is_err()))
        });
        let header = self.member_headers.get(stream).and_then(|rows| {
            rows[rows.partition_point(|&(offset, _)| u64_from_index(offset) <= after)..]
                .iter()
                .find(|(_, of)| match of {
                    MemberOf::One(scope) => owning_scope != Some(*scope),
                    MemberOf::Several => true,
                })
                .map(|&(offset, _)| offset)
        });
        let end = record
            .into_iter()
            .chain(header)
            .min()
            .unwrap_or(stream_length);
        (start <= end && end <= stream_length).then_some((start, end))
    }

    pub(super) fn passes_a_parameter(&self, stream: &str, interval: Range<u64>) -> bool {
        self.passed_parameters
            .get(stream)
            .is_some_and(|passed| holds_an_offset(passed, interval))
    }

    pub(super) fn first_position(&self, stream: &str, interval: Range<u64>) -> Option<u64> {
        let passed = self.passed_scopes.get(stream)?;
        let first = passed.partition_point(|&offset| u64_from_index(offset) < interval.start);
        passed
            .get(first)
            .map(|&offset| u64_from_index(offset))
            .filter(|&offset| offset < interval.end)
    }
}

fn holds_an_offset(offsets: &[usize], interval: Range<u64>) -> bool {
    offsets
        .get(offsets.partition_point(|offset| u64_from_index(*offset) < interval.start))
        .is_some_and(|offset| u64_from_index(*offset) < interval.end)
}

fn parse_dimension_locus_group(
    bytes: &[u8],
    start: usize,
    companion_record_index: u32,
    geometry_indices: &HashSet<u32>,
    sketch_entities: &HashSet<u32>,
) -> Option<DesignDimensionLocusGroup> {
    let PlainDimensionFrameHead {
        class_tag,
        record_index,
        operands: geometry,
        end: mut position,
    } = parse_plain_dimension_frame_head(
        bytes,
        start,
        |pos, geometry_record_index, role| {
            Some((
                geometry_record_index?.get(),
                u64_from_index(pos.checked_add(1)?),
                role,
                u64_from_index(pos.checked_add(11)?),
            ))
        },
        |index| {
            let non_zero = NonZeroU32::new(index)?;
            geometry_indices
                .contains(&non_zero.get())
                .then_some(Some(non_zero))
        },
    )?;
    let count = geometry.len();
    let owner = bytes.get(position..)?;
    if owner.first() != Some(&0) || owner.get(1) != Some(&1) || owner.get(6..12) != Some(&[0; 6]) {
        return None;
    }
    let owner_reference = View::u32_le_at(owner, 2)?;
    if !sketch_entities.contains(&owner_reference) {
        return None;
    }
    let owner_reference_offset = u64_from_index(position.checked_add(2)?);
    let owner_role = View::u32_le_at(owner, 12)?;
    let owner_role_offset = u64_from_index(position.checked_add(12)?);
    position = position.checked_add(16)?;
    let state = View::u32_le_at(bytes, position)?;
    let state_offset = u64_from_index(position);
    let return_count = usize::try_from(View::u32_le_at(bytes, position.checked_add(4)?)?).ok()?;
    if return_count != count {
        return None;
    }
    position = position.checked_add(8)?;

    let mut loci = Vec::new();
    for (geometry_record_index, geometry_reference_offset, role, role_offset) in geometry {
        let member = bytes.get(position..)?;
        if member.first() != Some(&1) || member.get(5..11) != Some(&[0; 6]) {
            return None;
        }
        let record_index = View::u32_le_at(member, 1)?;
        if !geometry_indices.contains(&record_index) {
            return None;
        }
        loci.push(DesignDimensionLocus {
            geometry_record_index,
            geometry_reference_offset,
            role,
            role_offset,
            returned: cadmpeg_f3d_native::records::identity::Located {
                value: record_index,
                offset: u64_from_index(position.checked_add(1)?),
            },
        });
        position = position.checked_add(11)?;
    }
    if bytes.get(position) != Some(&0) {
        return None;
    }
    let next_byte_offset = position.checked_add(1)?;
    let (next_class_tag, next_after_tag) = dimension_class_tag(bytes, next_byte_offset)?;
    if next_after_tag != next_byte_offset.checked_add(7)? {
        return None;
    }
    Some(DesignDimensionLocusGroup {
        id: String::new(),
        companion_record_index,
        byte_offset: u64_from_index(start),
        class_tag: crate::design::decode::text::class_tag_from_view(class_tag).ok()?,
        record_index,
        frame_length: u64::try_from(next_byte_offset.checked_sub(start)?).ok()?,
        loci,
        owner_reference,
        owner_reference_offset,
        owner_role,
        owner_role_offset,
        state,
        state_offset,
        next_class_tag: crate::design::decode::text::class_tag_from_view(next_class_tag).ok()?,
        next_record_index: View::u32_le_at(bytes, next_after_tag)?,
        next_byte_offset: u64_from_index(next_byte_offset),
    })
}

mod own_radius;
pub(crate) mod typed;

#[cfg(test)]
mod tests;
