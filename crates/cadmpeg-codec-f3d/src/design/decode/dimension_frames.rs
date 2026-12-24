// SPDX-License-Identifier: Apache-2.0
//! Parse dimension recipe, locus, and annotation frames.

use cadmpeg_core::container::ContainerRole;
use cadmpeg_core::decode::index_from_u32;

use crate::bytes::lp_ascii_filtered_view;
use crate::bytes::property_block::PropertyBlock;
use crate::container::ContainerScan;
use crate::design::construction_recipe_family_name_len;
use crate::design::decode::meta::{
    asset_settings_registration, decode_types, stream_types_by_class_tag, AssetSettingsRegistration,
};
use crate::design::decode::scopes::position::has_no_references;
use crate::design::decode::scopes::shared_frames::marked_record_reference;
use crate::design::decode::text::design_record_id;
use crate::ids::native_stream;
use crate::layout::design_parameter_wide_expression_trailer as wide_trailer;
use crate::layout::dimension_annotation_absent_metadata as annotation_absent_metadata;
use crate::layout::grouped_recipe_reference_prefix as grouped_recipe;
use crate::metastream::{indexed_record_offsets, next_indexed_record_offset};
use crate::records::{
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
use cadmpeg_core::decode::u64_from_index;
use cadmpeg_core::decode::View;
use cadmpeg_core::CodecError;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::num::NonZeroU32;
use std::ops::Range;

/// The record indices that the null locus of a dimension frame names in one
/// stream: record 0, and the record that the stream's type table registers as
/// `AssetSettings`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct NullLocus(AssetSettingsRegistration);

impl NullLocus {
    /// The null locus of the design `BulkStream` `bulk_entry_name`.
    fn of_stream(scan: &ContainerScan, bulk_entry_name: &str) -> Self {
        Self(asset_settings_registration(scan, bulk_entry_name))
    }

    /// Whether a frame operand that stores `index` is the null locus, where
    /// `geometry_indices` holds the typed sketch geometry of the stream.
    pub(crate) fn names(self, index: u32, geometry_indices: &HashSet<u32>) -> bool {
        index == 0
            || (self.0 == AssetSettingsRegistration::Record(index)
                && !geometry_indices.contains(&index))
    }
}

/// The records that the operands of a dimension annotation frame in one stream
/// may name.
#[derive(Debug, Clone, Copy)]
pub(crate) struct FrameReferences<'a> {
    pub(crate) geometry_indices: &'a HashSet<u32>,
    pub(crate) sketch_entities: &'a HashSet<u32>,
    pub(crate) null_locus: NullLocus,
}

/// Record slices every dimension-record decode pass reads: the container scan
/// plus the parameter, owner, companion, scope, record-header, and sketch
/// geometry tables that locate each dimension's owning companion and geometry.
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
) -> HashMap<(&str, u32), &DesignParameter> {
    let mut index = HashMap::new();
    for parameter in parameters {
        let Some(stream) = native_stream(&parameter.id) else {
            continue;
        };

        index.insert((stream, parameter.record_index), parameter);
    }
    index
}

fn dimension_companion_keys<'a>(
    owners: &'a [DesignParameterOwner],
    parameters: &HashMap<(&str, u32), &DesignParameter>,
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

/// Decode the indexed record that directly contains each construction recipe
/// owned by a dimensional parameter companion.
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
                indexed_record_containing(bytes, start, end, recipe_offset)
            else {
                continue;
            };
            let Some(program_offset) = recipe_offset
                .checked_add(construction_recipe_family_name_len(recipe.kind))
                .filter(|offset| *offset < record_end)
            else {
                continue;
            };
            let Some((prefix_offset, prefix_bytes)) = recipe_record_prefix(
                bytes,
                at,
                recipe_offset,
                construction_recipe_family_name_len(recipe.kind),
            ) else {
                continue;
            };
            let Ok(prefix_offset) = u64::try_from(prefix_offset) else {
                continue;
            };
            let references = decode_recipe_references(prefix_bytes, prefix_offset);
            let Some(program) = contiguous_i32_program(bytes, program_offset, record_end) else {
                continue;
            };
            let prefix_bytes = prefix_bytes.to_vec();
            let class_tag = class_tag.to_owned();
            let Ok(class_tag) = crate::records::references::DesignClassTag::try_from(class_tag)
            else {
                continue;
            };
            let (Ok(recipe_ordinal), Ok(byte_offset), Ok(frame_length), Ok(program_offset)) = (
                u32::try_from(recipe_ordinal),
                u64::try_from(at),
                u64::try_from(record_end - at),
                u64::try_from(program_offset),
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
                prefix_offset,
                prefix_bytes: prefix_bytes.into(),
                references,
                program_offset,
                program,
                matching_edge_operand_ids: Vec::new(),
            });
        }
    }
    out.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(out)
}

/// The recipe records of the faces that adjoin the face of a recipe, listed in
/// the prefix of that recipe.
#[derive(Clone, Copy)]
pub(super) struct AdjacentRecipes {
    /// Index of the first record. The others follow it without a gap.
    pub(super) first_record_index: u32,
    pub(super) count: u32,
    /// Length of the two reference runs that list the records.
    len: usize,
}

/// Read the two reference runs that stand before the recipe in the prefix of an
/// own-face recipe record. The first run is empty or repeats the second one.
pub(super) fn adjacent_recipes(prefix: &[u8]) -> Option<AdjacentRecipes> {
    const RUNS_AT: usize = 10;
    if prefix.get(..RUNS_AT)?.iter().any(|byte| *byte != 0) {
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
        len: end - RUNS_AT,
    })
}

/// The count, the first record index and the end of a counted run of marked
/// references to consecutive records.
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

/// The form word of the standard selector-bearing recipe prefix.
const STANDARD_PREFIX_FORM: u32 = 3;

/// Whether `prefix` has the standard form and stores one Design reference for
/// each of its operands.
pub(crate) fn one_reference_per_operand(
    prefix: &[u8],
    references: &[crate::records::dimensions::DesignRecipeReference],
) -> bool {
    View::u32_le_at(prefix, 14) == Some(STANDARD_PREFIX_FORM)
        && crate::records::dimensions::reference_lanes(references).len() == references.len()
        && references
            .windows(2)
            .all(|pair| pair[0].selector_offset != pair[1].selector_offset)
}

pub(crate) fn decode_recipe_references(
    prefix: &[u8],
    prefix_offset: u64,
) -> Vec<crate::records::dimensions::DesignRecipeReference> {
    if prefix
        .get(..10)
        .is_none_or(|bytes| bytes.iter().any(|byte| *byte != 0))
    {
        return Vec::new();
    }
    let runs = adjacent_recipes(prefix).map_or(0, |adjacent| adjacent.len);
    let (Some(prefix), Some(prefix_offset)) = (
        prefix.get(runs..),
        prefix_offset.checked_add(u64_from_index(runs)),
    ) else {
        return Vec::new();
    };
    if View::u32_le_at(prefix, 10) != Some(1)
        || View::u32_le_at(prefix, 18).is_none_or(|value| value == 0)
    {
        return Vec::new();
    }
    match View::u32_le_at(prefix, 14) {
        Some(2) => decode_paired_recipe_references(prefix, prefix_offset),
        Some(STANDARD_PREFIX_FORM) => decode_standard_recipe_references(prefix, prefix_offset),
        Some(group_count) if group_count >= 4 => usize::try_from(group_count)
            .ok()
            .map_or_else(Vec::new, |group_count| {
                decode_grouped_recipe_references(prefix, prefix_offset, group_count)
            }),
        _ => Vec::new(),
    }
}

/// Preserve the operand ordinal when its names expand to several references.
fn counted_operand_starts(prefix: &[u8]) -> Option<HashMap<usize, usize>> {
    let operand_count = View::u32_le_at(prefix, 18).map(index_from_u32)?;
    let mut starts = HashMap::new();
    let mut references_total = 0usize;
    let mut at = 22usize;
    for _ in 0..operand_count {
        let names = View::u32_le_at(prefix, at)
            .map(index_from_u32)
            .filter(|names| *names != 0 && *names <= prefix.len() / 17)?;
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
) -> Vec<crate::records::dimensions::DesignRecipeReference> {
    if View::u32_le_at(prefix, 22).is_none_or(|value| value == 0) {
        return Vec::new();
    }
    // A recipe operand may carry several persistent names; each keeps the
    // operand's offset so the names share the program's operand ordinal.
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
) -> Vec<crate::records::dimensions::DesignRecipeReference> {
    const MINIMUM_PAIR_SIZE: usize = 42;

    let Some(pair_count) = View::u32_le_at(prefix, 18).map(index_from_u32) else {
        return Vec::new();
    };
    if pair_count == 0
        || prefix
            .len()
            .checked_sub(22)
            .is_none_or(|remaining| pair_count > remaining / MINIMUM_PAIR_SIZE)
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
) -> Vec<crate::records::dimensions::DesignRecipeReference> {
    const MINIMUM_PACKED_OPERAND_SIZE: usize = 17;
    const GROUP_COUNT_WORD_SIZE: usize = 4;

    let mut references = Vec::new();
    let mut at = grouped_recipe::LEN;
    // `group_count` is parsed, so both refusals below are reachable: a prefix
    // shorter than the grouped-recipe header states no group at all, and a
    // group count whose packed groups do not fit the prefix states no group
    // this decoder can read. The multiplication states the same bound the
    // division stated, without a divisor whose zero case no input reaches.
    let Some(available) = prefix.len().checked_sub(at) else {
        return Vec::new();
    };
    let Some(required) =
        group_count.checked_mul(GROUP_COUNT_WORD_SIZE + MINIMUM_PACKED_OPERAND_SIZE)
    else {
        return Vec::new();
    };
    if required > available {
        return Vec::new();
    }
    for _ in 0..group_count {
        let Some(operand_count) = View::u32_le_at(prefix, at).map(index_from_u32) else {
            return Vec::new();
        };
        let Some(next) = at.checked_add(4) else {
            return Vec::new();
        };
        at = next;
        if operand_count == 0
            || prefix
                .len()
                .checked_sub(at)
                .is_none_or(|remaining| operand_count > remaining / MINIMUM_PACKED_OPERAND_SIZE)
        {
            return Vec::new();
        }
        for _ in 0..operand_count {
            let Some(parsed) = decode_recipe_reference_operand(
                prefix,
                prefix_offset,
                at,
                RecipeReferenceTokenFrame::Packed,
            ) else {
                return Vec::new();
            };
            let DecodedRecipeReferenceOperand {
                references: operand_references,
                next,
            } = parsed;
            references.extend(operand_references);
            at = next;
        }
    }
    if prefix.get(at..) == Some(&[0, 0, 0, 0]) {
        references
    } else {
        Vec::new()
    }
}

pub(in crate::design) fn is_paired_recipe_reference_frame(prefix: &[u8]) -> bool {
    if !recipe_reference_header(prefix)
        || View::u32_le_at(prefix, grouped_recipe::GROUP_COUNT) != Some(2)
    {
        return false;
    }
    let Some(pair_count) = View::u32_le_at(prefix, 18).map(index_from_u32) else {
        return false;
    };
    if pair_count == 0
        || prefix
            .len()
            .checked_sub(22)
            .is_none_or(|remaining| pair_count > remaining / 42)
    {
        return false;
    }
    let mut at = 22usize;
    for _ in 0..pair_count {
        let Some(packed) =
            scan_recipe_reference_operand(prefix, at, RecipeReferenceTokenFrame::Packed)
        else {
            return false;
        };
        let Some(length_prefixed) = scan_recipe_reference_operand(
            prefix,
            packed.next,
            RecipeReferenceTokenFrame::LengthPrefixed,
        ) else {
            return false;
        };
        if packed.selector != length_prefixed.selector
            || packed.reference_count != length_prefixed.reference_count
            || (0..packed.reference_count).any(|ordinal| {
                let offset = ordinal * 4;
                View::u32_le_at(prefix, packed.references_at + offset)
                    != View::u32_le_at(prefix, length_prefixed.references_at + offset)
            })
        {
            return false;
        }
        at = length_prefixed.next;
    }
    at == prefix.len()
}

pub(crate) fn is_grouped_recipe_reference_frame(prefix: &[u8]) -> bool {
    if !recipe_reference_header(prefix) {
        return false;
    }
    let Some(group_count) = View::u32_le_at(prefix, grouped_recipe::GROUP_COUNT)
        .filter(|count| *count >= 4)
        .map(index_from_u32)
    else {
        return false;
    };
    let Some(available) = prefix.len().checked_sub(grouped_recipe::LEN) else {
        return false;
    };
    let Some(required) = group_count.checked_mul(21) else {
        return false;
    };
    if required > available {
        return false;
    }
    let mut at = grouped_recipe::LEN;
    for _ in 0..group_count {
        let Some(operand_count) = View::u32_le_at(prefix, at).map(index_from_u32) else {
            return false;
        };
        let Some(next) = at.checked_add(4) else {
            return false;
        };
        at = next;
        if operand_count == 0
            || prefix
                .len()
                .checked_sub(at)
                .is_none_or(|remaining| operand_count > remaining / 17)
        {
            return false;
        }
        for _ in 0..operand_count {
            let Some(operand) =
                scan_recipe_reference_operand(prefix, at, RecipeReferenceTokenFrame::Packed)
            else {
                return false;
            };
            at = operand.next;
        }
    }
    prefix.get(at..) == Some(&[0, 0, 0, 0])
}

/// Whether `prefix` is a standard recipe prefix, whose operands each open with
/// the count of their persistent names.
pub(crate) fn is_standard_recipe_reference_frame(prefix: &[u8]) -> bool {
    recipe_reference_header(prefix)
        && View::u32_le_at(prefix, grouped_recipe::GROUP_COUNT) == Some(3)
}

fn recipe_reference_header(prefix: &[u8]) -> bool {
    prefix
        .get(..10)
        .is_some_and(|bytes| bytes.iter().all(|byte| *byte == 0))
        && View::u32_le_at(prefix, 10) == Some(1)
        && View::u32_le_at(prefix, 18).is_some_and(|value| value != 0)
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
    // A standard length-prefixed name closes with its discriminator, and every
    // other name with zero or with its last reference.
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
            if let Some(operand) = finish(token, token_encoding_at + 4, integer_at, standard) {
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
    references: Vec<crate::records::dimensions::DesignRecipeReference>,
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
        let reference = crate::records::dimensions::DesignRecipeReference {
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

fn recipe_reference_suffix(bytes: &[u8]) -> bool {
    if bytes == [0; 4] {
        return true;
    }
    let Some(entry_count) = View::u32_le_at(bytes, 0).filter(|count| *count != 0) else {
        return false;
    };
    let entry_count = index_from_u32(entry_count);
    // Each suffix entry holds `[1, 0, 0, count, refs..., 0]`, at least 24 bytes.
    let Some(remaining) = bytes.len().checked_sub(4) else {
        return false;
    };
    if entry_count
        .checked_mul(24)
        .is_none_or(|min_bytes| min_bytes > remaining)
    {
        return false;
    }
    let mut at = 4usize;
    for entry in 0..entry_count {
        let Some(tag) = View::u32_le_at(bytes, at) else {
            return false;
        };
        if tag != 1
            || View::u32_le_at(bytes, at + 4) != Some(0)
            || View::u32_le_at(bytes, at + 8) != Some(0)
        {
            return false;
        }
        let Some(reference_count) = View::u32_le_at(bytes, at + 12).filter(|count| *count != 0)
        else {
            return false;
        };
        let Some(reference_bytes) = usize::try_from(reference_count)
            .ok()
            .and_then(|count| count.checked_mul(4))
        else {
            return false;
        };
        let Some(terminator_at) = at
            .checked_add(16)
            .and_then(|o| o.checked_add(reference_bytes))
        else {
            return false;
        };
        let refs_ok = (0..index_from_u32(reference_count)).all(|ordinal| {
            View::u32_le_at(bytes, at + 16 + 4 * ordinal).is_some_and(|reference| reference != 0)
        });
        if !refs_ok {
            return false;
        }
        if entry + 1 == entry_count {
            let term_len = bytes.len().checked_sub(terminator_at);
            let allowed = if entry_count == 1 {
                matches!(term_len, Some(4 | 6))
            } else {
                term_len == Some(4)
            };
            return allowed && bytes[terminator_at..].iter().all(|byte| *byte == 0);
        }
        if View::u32_le_at(bytes, terminator_at) != Some(0) {
            return false;
        }
        let Some(next) = terminator_at.checked_add(4) else {
            return false;
        };
        at = next;
    }
    false
}

/// Keep tag order within a Design reference and count a repeated reference
/// in a single tag only once.
pub(crate) struct RecipeTags<'a> {
    by_reference: crate::history_records::fast_map::FastMap<i64, Vec<&'a PersistentSubentityTag>>,
    discriminated: HashSet<&'a str>,
    /// The tags of the bodies outside the current model, if any.
    past: Option<Box<RecipeTags<'a>>>,
}

impl<'a> RecipeTags<'a> {
    pub(crate) fn new(tags: &'a [PersistentSubentityTag]) -> Self {
        let of = |discriminated: HashSet<&'a str>| Self {
            by_reference: crate::history_records::fast_map::FastMap::default(),
            discriminated,
            past: None,
        };
        let mut index = of(crate::records::sketch_links::discriminated_attributes(tags));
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

    /// Index the tags of the bodies outside the current model in `tags`, and
    /// `replaced`, for [`Self::bind_answer`].
    pub(crate) fn of_past_bodies(
        tags: &'a [PersistentSubentityTag],
        replaced: &'a [PersistentSubentityTag],
    ) -> Self {
        let mut index = Self {
            by_reference: crate::history_records::fast_map::FastMap::default(),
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
            if !group.last().is_some_and(|&last| std::ptr::eq(last, tag)) {
                group.push(tag);
            }
        }
    }

    fn matching(&self, id: i64) -> impl Iterator<Item = &'a PersistentSubentityTag> + '_ {
        self.by_reference.get(&id).into_iter().flatten().copied()
    }

    /// The active faces that the recipe of `owner` with the Design reference
    /// `id` and the bound prefix `names` joins by that reference alone. The
    /// attributes with a nonzero discriminator supply faces only where no
    /// other attribute does, and then the faces that `names` select.
    pub(crate) fn recipe_faces(
        &self,
        id: i64,
        names: &[crate::records::dimensions::DesignRecipeReference],
        owner: &str,
    ) -> Vec<cadmpeg_ir::ids::FaceId> {
        let mut faces = Vec::new();
        let mut named = Vec::new();
        for tag in self
            .matching(id)
            .filter(|tag| crate::ids::same_native_occurrence(&tag.id, owner))
        {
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

    /// The tags that answer the recipe operand `owner` with the prefix `names`
    /// and the recipe reference `recipe`: those of the current bodies, or
    /// those of the bodies outside the current model where only they answer.
    /// The names answer before the recipe reference alone does.
    pub(crate) fn answering<'t>(
        &'t self,
        owner: &str,
        names: &[crate::records::dimensions::DesignRecipeReference],
        recipe: Option<i64>,
    ) -> &'t Self {
        let Some(past) = &self.past else {
            return self;
        };
        let owned =
            |tag: &PersistentSubentityTag| crate::ids::same_native_occurrence(&tag.id, owner);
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

    /// Bind `reference` of `owner` to the tags of the current bodies and of
    /// the bodies outside the current model.
    pub(crate) fn bind(
        &self,
        reference: &mut crate::records::dimensions::DesignRecipeReference,
        owner: &str,
    ) {
        let id = reference.design_reference;
        let past = self.past.iter().flat_map(|past| past.matching(id));
        bind_recipe_reference_candidates(reference, self.matching(id).chain(past), Some(owner));
    }

    /// Bind `reference` of `owner` to the tags that [`Self::answering`] gives.
    pub(crate) fn bind_answer(
        &self,
        reference: &mut crate::records::dimensions::DesignRecipeReference,
        owner: &str,
    ) {
        let id = reference.design_reference;
        bind_recipe_reference_candidates(reference, self.matching(id), Some(owner));
    }
}

/// Join dimension-recipe selector/reference pairs to active solved subentities.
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

/// Whether `tag` carries the token and the Design reference of `name`.
fn is_named(
    tag: &PersistentSubentityTag,
    name: &crate::records::dimensions::DesignRecipeReference,
) -> bool {
    tag.token.as_str() == name.token
        && tag.token_integer == name.token_integer
        && tag.discriminator == name.discriminator
        && tag.design_references.contains(&name.design_reference)
}

pub(crate) fn bind_recipe_reference_candidates<'a>(
    reference: &mut crate::records::dimensions::DesignRecipeReference,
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
            && owner_id
                .is_none_or(|owner_id| crate::ids::same_native_occurrence(&tag.id, owner_id));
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

/// Join dimension programs to byte-identical edge-recipe program tails.
pub(crate) fn bind_dimension_recipe_edge_operands(
    records: &mut [DesignDimensionRecipeRecord],
    operands: &[DesignEdgeOperand],
) {
    for record in records {
        let ids = dimension_recipe_matching_edge_operand_ids(record, operands);
        record.matching_edge_operand_ids = ids;
    }
}

pub(crate) fn dimension_recipe_matching_edge_operand_ids(
    record: &DesignDimensionRecipeRecord,
    operands: &[DesignEdgeOperand],
) -> Vec<String> {
    let mut ids: Vec<_> = operands
        .iter()
        .filter(|operand| dimension_recipe_edge_matches(record, operand))
        .map(|operand| operand.id.clone())
        .collect();
    ids.sort();
    ids.dedup();
    ids
}

fn dimension_recipe_edge_matches(
    record: &DesignDimensionRecipeRecord,
    operand: &DesignEdgeOperand,
) -> bool {
    if native_stream(&operand.id) != native_stream(&record.id) {
        return false;
    }
    let Some(prelude_length) = super::operands::recipe_structure::edge_recipe_prelude_length(
        &operand.recipe_program,
        &cadmpeg_core::decode::WorkBudget::new(
            super::operands::recipe_structure::RECIPE_SIDE_SEARCH_WORK,
        ),
    ) else {
        return false;
    };
    let Some(tail) = operand
        .recipe_program
        .get(prelude_length..)
        .filter(|tail| !tail.is_empty())
    else {
        return false;
    };
    record
        .program
        .windows(tail.len())
        .any(|window| window == tail)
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

fn indexed_record_containing(
    bytes: &[u8],
    start: usize,
    end: usize,
    member_offset: usize,
) -> Option<(usize, &str, u32, usize)> {
    if start > member_offset || member_offset >= end || end > bytes.len() {
        return None;
    }
    let mut cursor = start;
    let mut containing = None;
    while let Some(at) = next_indexed_record_offset(bytes, cursor) {
        if at >= end {
            break;
        }
        if at > member_offset {
            return containing
                .map(|(offset, class_tag, record_index)| (offset, class_tag, record_index, at));
        }
        let (class_tag, after_tag) =
            lp_ascii_filtered_view(bytes, at, 0..=2000, u8::is_ascii_graphic)?;
        containing = Some((at, class_tag, View::u32_le_at(bytes, after_tag)?));
        cursor = at + 11;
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

/// Decode paired typed sketch loci nested immediately after dimensional
/// parameter-companion prefixes.
pub(crate) fn decode_dimension_locus_pairs(
    inputs: &DimensionDecodeInputs<'_>,
) -> Result<Vec<DesignDimensionLocusPair>, CodecError> {
    decode_locus_pairs(
        inputs,
        &HashSet::new(),
        find_dimension_locus_pair,
        ":design-dimension-locus-pair#",
    )
}

/// Finds the locus pair of one companion interval.
type FindLocusPair =
    fn(&[u8], usize, usize, u32, &HashSet<u32>, NullLocus) -> Option<DesignDimensionLocusPair>;

/// Parse the one pair that each dimension companion outside `claimed` owns.
fn decode_locus_pairs(
    inputs: &DimensionDecodeInputs<'_>,
    claimed: &HashSet<(&str, u32)>,
    find: FindLocusPair,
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
        let Some(mut pair) = find(
            owned.bytes,
            owned.start,
            owned.end,
            owned.companion_record_index,
            owned.geometry_indices,
            null_locus,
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

/// The design stream bytes that one dimension companion owns.
struct OwnedInterval<'a> {
    scope: &'a str,
    companion_record_index: u32,
    entry_name: &'a str,
    bytes: &'a [u8],
    start: usize,
    end: usize,
    geometry_indices: &'a HashSet<u32>,
}

/// Visit the interval of each dimension companion that `claimed` does not hold.
fn for_each_dimension_companion(
    inputs: &DimensionDecodeInputs<'_>,
    parameters: &HashMap<(&str, u32), &DesignParameter>,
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
        let Some((start, end)) = bounds.interval(companion, bytes.len()) else {
            continue;
        };
        visit(&OwnedInterval {
            scope,
            companion_record_index: companion.record_index(),
            entry_name: &entry.name,
            bytes,
            start,
            end,
            geometry_indices,
        });
    }
    Ok(())
}

pub(crate) struct DimensionOwners<'a>(
    crate::history_records::fast_map::FastMap<(&'a str, u64), Option<u32>>,
);

impl<'a> DimensionOwners<'a> {
    pub(crate) fn new<'p>(
        owners: &'a [DesignParameterOwner],
        parameters: impl IntoIterator<Item = &'p DesignParameter>,
    ) -> Self {
        use crate::history_records::fast_map::FastMap;
        let mut dimensions = FastMap::default();
        for parameter in parameters {
            if let Some(stream) = native_stream(&parameter.id) {
                dimensions
                    .entry((stream, parameter.record_index))
                    .and_modify(|unique| *unique = false)
                    .or_insert(parameter.kind() == DesignParameterKind::Dimension);
            }
        }
        let mut index = FastMap::default();
        for owner in owners {
            let Some(stream) = native_stream(owner.id()) else {
                continue;
            };
            if dimensions.get(&(stream, owner.parameter_record_index())) == Some(&true) {
                index
                    .entry((stream, owner.byte_offset()))
                    .and_modify(|value| *value = None)
                    .or_insert(Some(owner.companion_record_index()));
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

/// The pair that `parse` reads at exactly one record of `start..end`.
fn unique_locus_pair(
    bytes: &[u8],
    start: usize,
    end: usize,
    parse: impl Fn(usize) -> Option<DesignDimensionLocusPair>,
) -> Option<DesignDimensionLocusPair> {
    let parse = |at| parse(at).filter(|pair| pair.paired_byte_offset() < u64_from_index(end));
    let mut candidate = parse(start);
    let mut position = start.checked_add(1);
    while let Some(at) = position.and_then(|position| next_indexed_record_offset(bytes, position)) {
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

fn find_dimension_locus_pair(
    bytes: &[u8],
    start: usize,
    end: usize,
    companion_record_index: u32,
    geometry_indices: &HashSet<u32>,
    null_locus: NullLocus,
) -> Option<DesignDimensionLocusPair> {
    unique_locus_pair(bytes, start, end, |at| {
        parse_dimension_locus_pair(
            bytes,
            at,
            companion_record_index,
            geometry_indices,
            null_locus,
        )
    })
}

/// The kind mask of a frame with two measured members: the word before the
/// owner reference, the member count, the members, and the zero byte that end
/// the frame.
fn pair_kind_mask(bytes: &[u8], paired_byte_offset: usize) -> Option<u64> {
    const REFERENCE: usize = 11;
    const MEMBERS: usize = 2;
    let count = paired_byte_offset.checked_sub(1 + MEMBERS * REFERENCE + 4)?;
    let owner = count.checked_sub(REFERENCE)?;
    let referenced =
        |at: usize| bytes.get(at) == Some(&1) && bytes.get(at + 5..at + REFERENCE) == Some(&[0; 6]);
    let held = referenced(owner)
        && View::u32_le_at(bytes, count).and_then(|count| usize::try_from(count).ok())
            == Some(MEMBERS)
        && (0..MEMBERS).all(|member| referenced(count + 4 + member * REFERENCE))
        && bytes.get(paired_byte_offset - 1) == Some(&0);
    held.then(|| View::u64_le_at(bytes, owner.checked_sub(8)?))?
}

/// The class tag and record index of a locus frame that states `member_count`
/// operands, the first two of which are the null locus and one more reference.
fn locus_pair_head<'a>(
    bytes: &'a [u8],
    start: usize,
    member_count: u32,
    geometry_indices: &HashSet<u32>,
    null_locus: NullLocus,
) -> Option<(&'a str, u32)> {
    let (class_tag, after_tag) =
        lp_ascii_filtered_view(bytes, start, 0..=2000, u8::is_ascii_graphic)?;
    let record_index = View::u32_le_at(bytes, after_tag)?;
    if after_tag != start.checked_add(7)?
        || bytes.get(start + 11..start + 19) != Some(&[0; 8])
        || bytes.get(start + 19) != Some(&1)
        || View::u32_le_at(bytes, start + 20) != Some(member_count)
        || bytes.get(start + 24) != Some(&1)
        || !View::u32_le_at(bytes, start + 25)
            .is_some_and(|index| null_locus.names(index, geometry_indices))
        || bytes.get(start + 29..start + 35) != Some(&[0; 6])
        || bytes.get(start + 39) != Some(&1)
        || bytes.get(start + 44..start + 50) != Some(&[0; 6])
    {
        return None;
    }
    Some((class_tag, record_index))
}

/// The offset and class tag of the first record at or after `position` that
/// repeats `record_index`.
fn paired_record(bytes: &[u8], mut position: usize, record_index: u32) -> Option<(usize, &str)> {
    loop {
        let at = next_indexed_record_offset(bytes, position)?;
        let (candidate_tag, candidate_after_tag) =
            lp_ascii_filtered_view(bytes, at, 0..=2000, u8::is_ascii_graphic)?;
        if View::u32_le_at(bytes, candidate_after_tag) == Some(record_index) {
            return Some((at, candidate_tag));
        }
        position = at.checked_add(1)?;
    }
}

fn parse_dimension_locus_pair(
    bytes: &[u8],
    start: usize,
    companion_record_index: u32,
    geometry_indices: &HashSet<u32>,
    null_locus: NullLocus,
) -> Option<DesignDimensionLocusPair> {
    let (class_tag, record_index) = locus_pair_head(bytes, start, 3, geometry_indices, null_locus)?;
    if bytes.get(start + 54) != Some(&1) || bytes.get(start + 59..start + 65) != Some(&[0; 6]) {
        return None;
    }
    let first_geometry_record_index = View::u32_le_at(bytes, start + 40)?;
    let second_geometry_record_index = View::u32_le_at(bytes, start + 55)?;
    if !geometry_indices.contains(&first_geometry_record_index)
        || !geometry_indices.contains(&second_geometry_record_index)
    {
        return None;
    }
    let (paired_byte_offset, paired_class_tag) =
        paired_record(bytes, start.checked_add(69)?, record_index)?;
    DesignDimensionLocusPair::try_new(crate::records::dimensions::DesignDimensionLocusPairDraft {
        id: String::new(),
        companion_record_index,
        governing_companion_record_index: companion_record_index,
        byte_offset: u64_from_index(start),
        class_tag: crate::design::decode::text::class_tag_from_view(class_tag).ok()?,
        record_index,
        frame_length: u64::try_from(paired_byte_offset.checked_sub(start)?).ok()?,
        opaque_index: Some(crate::records::identity::Located {
            value: View::u32_le_at(bytes, start + 35)?,
            offset: u64_from_index(start + 35),
        }),
        loci: [
            crate::records::dimensions::DesignDimensionAnnotationOperand {
                geometry_record_index: Some(NonZeroU32::new(first_geometry_record_index)?),
                geometry_reference_offset: u64_from_index(start + 40),
                role: View::u32_le_at(bytes, start + 50)?,
                role_offset: u64_from_index(start + 50),
            },
            crate::records::dimensions::DesignDimensionAnnotationOperand {
                geometry_record_index: Some(NonZeroU32::new(second_geometry_record_index)?),
                geometry_reference_offset: u64_from_index(start + 55),
                role: View::u32_le_at(bytes, start + 65)?,
                role_offset: u64_from_index(start + 65),
            },
        ],
        kind_mask: pair_kind_mask(bytes, paired_byte_offset),
        paired_class_tag: crate::design::decode::text::class_tag_from_view(paired_class_tag)
            .ok()?,
        paired_byte_offset: u64_from_index(paired_byte_offset),
    })
    .ok()
}

/// Decode dimension frames whose ordered operand run contains a null record
/// reference followed by one typed sketch-geometry reference.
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
        find_dimension_null_locus_pair,
        ":design-dimension-null-locus-pair#",
    )
}

fn find_dimension_null_locus_pair(
    bytes: &[u8],
    start: usize,
    end: usize,
    companion_record_index: u32,
    geometry_indices: &HashSet<u32>,
    null_locus: NullLocus,
) -> Option<DesignDimensionLocusPair> {
    unique_locus_pair(bytes, start, end, |at| {
        parse_dimension_null_locus_pair(
            bytes,
            at,
            companion_record_index,
            geometry_indices,
            null_locus,
        )
    })
}

fn parse_dimension_null_locus_pair(
    bytes: &[u8],
    start: usize,
    companion_record_index: u32,
    geometry_indices: &HashSet<u32>,
    null_locus: NullLocus,
) -> Option<DesignDimensionLocusPair> {
    let (class_tag, record_index) = locus_pair_head(bytes, start, 2, geometry_indices, null_locus)?;
    let geometry_record_index = View::u32_le_at(bytes, start + 40)?;
    if !geometry_indices.contains(&geometry_record_index) {
        return None;
    }
    let (paired_byte_offset, paired_class_tag) =
        paired_record(bytes, start.checked_add(54)?, record_index)?;
    DesignDimensionLocusPair::try_new(crate::records::dimensions::DesignDimensionLocusPairDraft {
        id: String::new(),
        companion_record_index,
        governing_companion_record_index: companion_record_index,
        byte_offset: u64_from_index(start),
        class_tag: crate::design::decode::text::class_tag_from_view(class_tag).ok()?,
        record_index,
        frame_length: u64::try_from(paired_byte_offset.checked_sub(start)?).ok()?,
        opaque_index: None,
        loci: [
            crate::records::dimensions::DesignDimensionAnnotationOperand {
                geometry_record_index: None,
                geometry_reference_offset: u64_from_index(start + 25),
                role: View::u32_le_at(bytes, start + 35)?,
                role_offset: u64_from_index(start + 35),
            },
            crate::records::dimensions::DesignDimensionAnnotationOperand {
                geometry_record_index: Some(NonZeroU32::new(geometry_record_index)?),
                geometry_reference_offset: u64_from_index(start + 40),
                role: View::u32_le_at(bytes, start + 50)?,
                role_offset: u64_from_index(start + 50),
            },
        ],
        kind_mask: None,
        paired_class_tag: crate::design::decode::text::class_tag_from_view(paired_class_tag)
            .ok()?,
        paired_byte_offset: u64_from_index(paired_byte_offset),
    })
    .ok()
}

/// Whether the frames of the next dimension can stand directly after
/// `parameter`: it has the null owner, or its owner record is not stored.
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
    let mut ends = HashMap::new();
    let mut governed = HashMap::new();
    for owner in owners {
        let Some(stream) = native_stream(owner.id()) else {
            continue;
        };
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
            let scan_end = end
                .checked_add(11)
                .map_or(bytes.len(), |limit| limit.min(bytes.len()));
            let scan_bytes = &bytes[..scan_end];
            let mut position = start;
            while position < end {
                let at = next_indexed_record_offset(scan_bytes, position);
                let Some(at) = at.filter(|at| *at < end) else {
                    break;
                };
                if let Some(mut frame) = parse_dimension_annotation_frame(
                    bytes,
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
                        position = at + 1;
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
                    position = paired_at + 1;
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
                    position = at + 1;
                }
            }
        }
    }
    out.sort_by(|a, b| a.id.cmp(&b.id));
    let mut past_a_position = BTreeMap::new();
    for ((stream, _), _) in decoded.into_iter().filter(|(_, assumed)| *assumed) {
        *past_a_position.entry(stream.to_owned()).or_default() += 1;
    }
    Ok((out, past_a_position))
}

/// The end of a frame interval at the record that the interval belongs to.
#[derive(Debug, Clone, Copy)]
enum Anchor {
    Start,
    End,
}

/// The property block of a dimension frame after its operands at `at`: the
/// `EntityGenesis` value, whether the block is absent, and the offset of the
/// measurement after it.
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

fn parse_dimension_annotation_frame(
    bytes: &[u8],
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
    let (class_tag, after_tag) =
        lp_ascii_filtered_view(bytes, start, 0..=2000, u8::is_ascii_graphic)?;
    if after_tag != start.checked_add(7)?
        || bytes.get(start + 11..start + 19) != Some(&[0; 8])
        || bytes.get(start + 19) != Some(&1)
    {
        return None;
    }
    let record_index = View::u32_le_at(bytes, after_tag)?;
    let count = usize::try_from(View::u32_le_at(bytes, start + 20)?).ok()?;
    if !(1..=64).contains(&count) {
        return None;
    }
    let mut position = start.checked_add(24)?;

    let mut operands = Vec::new();
    for _ in 0..count {
        if bytes.get(position) != Some(&1)
            || bytes.get(position + 5..position + 11) != Some(&[0; 6])
        {
            return None;
        }
        let stored = View::u32_le_at(bytes, position + 1)?;
        let geometry_record_index = if null_locus.names(stored, geometry_indices) {
            None
        } else {
            Some(NonZeroU32::new(stored)?)
        };
        if geometry_record_index.is_some_and(|index| !geometry_indices.contains(&index.get())) {
            return None;
        }
        operands.push(DesignDimensionAnnotationOperand {
            geometry_record_index,
            geometry_reference_offset: u64_from_index(position + 1),
            role: View::u32_le_at(bytes, position + 11)?,
            role_offset: u64_from_index(position + 11),
        });
        position = position.checked_add(15)?;
    }
    let (entity_genesis, metadata_absent, annotation_byte_offset) =
        annotation_property_block(bytes, position)?;
    let scan_end = end
        .checked_add(11)
        .map_or(bytes.len(), |limit| limit.min(bytes.len()));
    let scan_bytes = &bytes[..scan_end];
    let mut paired_search = annotation_byte_offset;
    let (paired_byte_offset, paired_class_tag) = loop {
        let at = next_indexed_record_offset(scan_bytes, paired_search)?;
        if at >= end {
            return None;
        }
        let (tag, after) = lp_ascii_filtered_view(bytes, at, 0..=2000, u8::is_ascii_graphic)?;
        if View::u32_le_at(bytes, after) == Some(record_index) {
            break (at, tag);
        }
        paired_search = at.checked_add(1)?;
    };
    let mut matched_tail = None;
    for tail in paired_byte_offset
        .checked_sub(15)
        .into_iter()
        .flat_map(|last| annotation_byte_offset..last)
    {
        if bytes.get(tail) != Some(&1) || bytes.get(tail + 5..tail + 11) != Some(&[0; 6]) {
            continue;
        }
        let Some(governing_owner_record_index) = View::u32_le_at(bytes, tail + 1) else {
            continue;
        };
        let Some(governing_companion_record_index) =
            governed_owners.get(&governing_owner_record_index).copied()
        else {
            continue;
        };
        let Some(return_count) =
            View::u32_le_at(bytes, tail + 11).and_then(|count| usize::try_from(count).ok())
        else {
            continue;
        };
        if return_count > 64 {
            continue;
        }
        let mut cursor = tail + 15;

        let mut return_members = Vec::new();
        let mut valid = true;
        for _ in 0..return_count {
            if bytes.get(cursor) != Some(&1) || bytes.get(cursor + 5..cursor + 11) != Some(&[0; 6])
            {
                valid = false;
                break;
            }
            let Some(reference) =
                View::u32_le_at(bytes, cursor + 1).and_then(std::num::NonZeroU32::new)
            else {
                valid = false;
                break;
            };
            if !geometry_indices.contains(&reference.get()) {
                valid = false;
                break;
            }
            return_members.push(crate::records::identity::Located {
                value: reference,
                offset: u64_from_index(cursor + 1),
            });
            cursor += 11;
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
                operand_members[operand_count] = index.get();
                operand_count += 1;
            }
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
    if bytes.get(paired_byte_offset + 11..paired_byte_offset + 19) != Some(&[0; 8])
        || bytes.get(paired_byte_offset + 19) != Some(&1)
        || bytes.get(paired_byte_offset + 24..paired_byte_offset + 30) != Some(&[0; 6])
    {
        return None;
    }
    let owner_reference = View::u32_le_at(bytes, paired_byte_offset + 20)?;
    if !sketch_entities.contains(&owner_reference) {
        return None;
    }
    let annotation_bytes = bytes.get(annotation_byte_offset..tail)?.to_vec();
    let draft = crate::records::dimensions::DesignDimensionAnnotationFrameDraft {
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
        governing_owner_reference_offset: u64_from_index(tail + 1),
        return_members,
        paired_class_tag: crate::design::decode::text::class_tag_from_view(paired_class_tag)
            .ok()?,
        paired_byte_offset: u64_from_index(paired_byte_offset),
        owner_reference,
        owner_reference_offset: u64_from_index(paired_byte_offset + 20),
    };
    DesignDimensionAnnotationFrame::try_new(draft).ok()
}

/// Stable Fusion type whose indexed records carry the older direct dimension
/// presentation geometry.
const DIMENSION_PRESENTATION_TYPE_GUID: &str = "6CCF41D5-40BE-48ED-A834-18F3EAED6C57";
/// Stable Fusion type whose indexed records carry the current direct
/// dimension presentation geometry.
const DIMENSION_PRESENTATION_V3_TYPE_GUID: &str = "8C780195-72C0-4a56-A911-E43AB14357F2";
/// Stable `EntityTracking` type used by a dimension presentation's paired
/// header.
const DIMENSION_PRESENTATION_PAIR_TYPE_GUID: &str = "90055C05-546C-4EE7-B3C9-3DD922AD0C9C";
/// Stable `Dimension` type used by a current dimension presentation's paired
/// header.
const DIMENSION_PRESENTATION_V3_PAIR_TYPE_GUID: &str = "855F0A64-6286-4FFC-B918-BC394F600107";

fn is_dimension_presentation_pair_type(type_guid: &str) -> bool {
    type_guid.eq_ignore_ascii_case(DIMENSION_PRESENTATION_PAIR_TYPE_GUID)
        || type_guid.eq_ignore_ascii_case(DIMENSION_PRESENTATION_V3_PAIR_TYPE_GUID)
}

fn is_dimension_presentation_type(type_guid: &str) -> bool {
    type_guid.eq_ignore_ascii_case(DIMENSION_PRESENTATION_TYPE_GUID)
        || type_guid.eq_ignore_ascii_case(DIMENSION_PRESENTATION_V3_TYPE_GUID)
}

/// Decode direct presentation frames that precede a dimension parameter's
/// owner. The type table selects the primary and paired classes; no numeric
/// class tag is treated as a cross-stream type identity.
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
        let stream = crate::ids::native_scope(&entry.name);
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
        for header in indexed_record_offsets(bytes) {
            let start = header.offset;
            let Some(primary_type_guid) = presentation_classes.get(&header.class_tag.code()) else {
                continue;
            };
            let Some(parsed) = parse_dimension_presentation_frame(
                bytes,
                start,
                primary_type_guid,
                geometry_indices,
                sketch_entities,
                &paired_classes,
            ) else {
                continue;
            };
            let mut frame = parsed;
            let Some(owner) = owners
                .iter()
                .filter(|owner| {
                    native_stream(owner.id()) == Some(stream.as_str())
                        && parameter_kinds
                            .get(&(stream.as_str(), owner.parameter_record_index()))
                            .is_some_and(|parameter| {
                                parameter.kind() == DesignParameterKind::Dimension
                            })
                        && owner.byte_offset() > frame.paired_byte_offset
                        && sketch_scope_by_entity
                            .get(&(stream.as_str(), u64::from(frame.owner_reference)))
                            .is_some_and(|scope_record_index| {
                                owner.scope_record_index() == *scope_record_index
                            })
                })
                .min_by_key(|owner| owner.byte_offset())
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

fn parse_dimension_presentation_frame(
    bytes: &[u8],
    start: usize,
    primary_type_guid: &str,
    geometry_indices: &HashSet<u32>,
    sketch_entities: &HashSet<u32>,
    paired_classes: &HashSet<u64>,
) -> Option<DesignDimensionPresentationFrame> {
    if !is_dimension_presentation_type(primary_type_guid) {
        return None;
    }
    let (class_tag, after_tag) = lp_ascii_filtered_view(bytes, start, 3..=3, u8::is_ascii_digit)?;
    if after_tag != start.checked_add(7)?
        || bytes.get(start + 11..start + 19) != Some(&[0; 8])
        || bytes.get(start + 19) != Some(&1)
    {
        return None;
    }
    let record_index = View::u32_le_at(bytes, after_tag)?;
    let count = usize::try_from(View::u32_le_at(bytes, start + 20)?).ok()?;
    if !(1..=64).contains(&count) {
        return None;
    }
    let mut position = start.checked_add(24)?;

    let mut operands = Vec::new();
    for _ in 0..count {
        if bytes.get(position) != Some(&1)
            || bytes.get(position + 5..position + 11) != Some(&[0; 6])
        {
            return None;
        }
        let geometry_record_index =
            std::num::NonZeroU32::new(View::u32_le_at(bytes, position + 1)?)?;
        if !geometry_indices.contains(&geometry_record_index.get()) {
            return None;
        }
        operands.push(DesignDimensionPresentationOperand {
            geometry_record_index,
            geometry_reference_offset: u64::try_from(position + 1).ok()?,
            role: View::u32_le_at(bytes, position + 11)?,
            role_offset: u64::try_from(position + 11).ok()?,
        });
        position = position.checked_add(15)?;
    }
    let presentation_byte_offset = position;
    let mut paired_search = position;
    let (paired_byte_offset, paired_class_tag) = loop {
        let at = next_indexed_record_offset(bytes, paired_search)?;
        let (tag, after) = lp_ascii_filtered_view(bytes, at, 3..=3, u8::is_ascii_digit)?;
        if View::u32_le_at(bytes, after) == Some(record_index)
            && !tag.starts_with('0')
            && tag
                .parse::<u64>()
                .ok()
                .is_some_and(|class_tag| paired_classes.contains(&class_tag))
        {
            if bytes.get(at + 11..at + 19) != Some(&[0; 8]) || bytes.get(at + 19) != Some(&1) {
                return None;
            }
            break (at, tag);
        }
        paired_search = at.checked_add(1)?;
    };
    let owner_reference = View::u32_le_at(bytes, paired_byte_offset + 20)?;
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
        owner_reference_offset: u64::try_from(paired_byte_offset + 20).ok()?,
        governing_owner_record_index: 0,
        governing_parameter_record_index: 0,
        governing_companion_record_index: 0,
    })
}

/// Decode counted typed sketch loci nested immediately after dimensional
/// parameter-companion prefixes.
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
        let candidates = find_dimension_locus_groups(
            owned.bytes,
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

fn find_dimension_locus_groups(
    bytes: &[u8],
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
    while let Some(at) = position.and_then(|position| next_indexed_record_offset(bytes, position)) {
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

/// Scopes that list one record as a reference member.
#[derive(Clone, Copy, PartialEq, Eq)]
enum MemberOf {
    /// One scope record index lists the record.
    One(u32),
    /// Two or more distinct scope record indices list the record.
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

/// Record offsets that end the byte interval a parameter companion owns,
/// indexed by stream.
pub(crate) struct CompanionBounds<'a> {
    /// Scope record index of the first owner with each (stream, record index).
    owner_scopes: HashMap<(&'a str, u32), u32>,
    /// Sorted offsets of owner and parameter records, and of the scope records
    /// that are not in `passed_scopes`.
    record_offsets: HashMap<&'a str, Vec<usize>>,
    /// Sorted offsets of the parameters that a companion interval passes.
    passed_parameters: HashMap<&'a str, Vec<usize>>,
    /// Sorted offsets of the Position scopes without ordered references, which
    /// every interval passes (f3d-open-items.md DR-4471).
    passed_scopes: HashMap<&'a str, Vec<usize>>,
    /// Record headers that a scope lists as a reference member, sorted by
    /// offset.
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

    /// The bytes after `byte_offset` up to the next owner, parameter, or scope
    /// record of `stream`, past the scopes of `passed_scopes`.
    pub(crate) fn after_record(&self, stream: &str, byte_offset: u64) -> Option<(usize, usize)> {
        let offsets = self.record_offsets.get(stream)?;
        let next = offsets.partition_point(|&offset| u64_from_index(offset) <= byte_offset);
        let start = usize::try_from(byte_offset).ok()?.checked_add(1)?;
        Some((start, *offsets.get(next)?))
    }

    /// The bytes before each parameter owner without a scope, from the owner,
    /// parameter, or scope record before it, past the scopes of `passed_scopes`,
    /// with the stream of the owner.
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
                let start = before.map_or(0, |last| offsets[last] + 1);
                Some((stream, (start, end)))
            })
    }

    /// The byte interval `companion` owns: from its payload to the next owner,
    /// parameter, or scope record, or to the next reference member of a scope
    /// other than the companion's owning scope. The interval passes the
    /// parameters of `passed_parameters` and the scopes of `passed_scopes`.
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

    /// Whether a parameter of `stream` that a companion interval passes starts in
    /// `interval`.
    pub(super) fn passes_a_parameter(&self, stream: &str, interval: Range<u64>) -> bool {
        self.passed_parameters
            .get(stream)
            .is_some_and(|passed| holds_an_offset(passed, interval))
    }

    /// The offset of the first Position scope of `stream` without ordered
    /// references that starts in `interval`.
    pub(super) fn first_position(&self, stream: &str, interval: Range<u64>) -> Option<u64> {
        let passed = self.passed_scopes.get(stream)?;
        let first = passed.partition_point(|&offset| u64_from_index(offset) < interval.start);
        passed
            .get(first)
            .map(|&offset| u64_from_index(offset))
            .filter(|&offset| offset < interval.end)
    }
}

/// Whether one of the sorted `offsets` lies in `interval`.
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
    let (class_tag, after_tag) =
        lp_ascii_filtered_view(bytes, start, 0..=2000, u8::is_ascii_graphic)?;
    if after_tag != start.checked_add(7)?
        || bytes.get(start + 11..start + 19) != Some(&[0; 8])
        || bytes.get(start + 19) != Some(&1)
    {
        return None;
    }
    let record_index = View::u32_le_at(bytes, start + 7)?;
    let count = usize::try_from(View::u32_le_at(bytes, start + 20)?).ok()?;
    if !(1..=64).contains(&count) {
        return None;
    }
    let mut position = start.checked_add(24)?;

    let mut geometry = Vec::new();
    for _ in 0..count {
        if bytes.get(position) != Some(&1)
            || bytes.get(position + 5..position + 11) != Some(&[0; 6])
        {
            return None;
        }
        let geometry_record_index = View::u32_le_at(bytes, position + 1)?;
        if !geometry_indices.contains(&geometry_record_index) {
            return None;
        }
        geometry.push((
            geometry_record_index,
            u64_from_index(position + 1),
            View::u32_le_at(bytes, position + 11)?,
            u64_from_index(position + 11),
        ));
        position = position.checked_add(15)?;
    }
    if bytes.get(position) != Some(&0)
        || bytes.get(position + 1) != Some(&1)
        || bytes.get(position + 6..position + 12) != Some(&[0; 6])
    {
        return None;
    }
    let owner_reference = View::u32_le_at(bytes, position + 2)?;
    if !sketch_entities.contains(&owner_reference) {
        return None;
    }
    let owner_reference_offset = u64_from_index(position + 2);
    let owner_role = View::u32_le_at(bytes, position + 12)?;
    let owner_role_offset = u64_from_index(position + 12);
    position = position.checked_add(16)?;
    let state = View::u32_le_at(bytes, position)?;
    let state_offset = u64_from_index(position);
    let return_count = usize::try_from(View::u32_le_at(bytes, position + 4)?).ok()?;
    if return_count != count {
        return None;
    }
    position = position.checked_add(8)?;

    let mut loci = Vec::new();
    for (geometry_record_index, geometry_reference_offset, role, role_offset) in geometry {
        if bytes.get(position) != Some(&1)
            || bytes.get(position + 5..position + 11) != Some(&[0; 6])
        {
            return None;
        }
        let record_index = View::u32_le_at(bytes, position + 1)?;
        if !geometry_indices.contains(&record_index) {
            return None;
        }
        loci.push(DesignDimensionLocus {
            geometry_record_index,
            geometry_reference_offset,
            role,
            role_offset,
            returned: crate::records::identity::Located {
                value: record_index,
                offset: u64_from_index(position + 1),
            },
        });
        position = position.checked_add(11)?;
    }
    if bytes.get(position) != Some(&0) {
        return None;
    }
    let next_byte_offset = position.checked_add(1)?;
    let (next_class_tag, next_after_tag) =
        lp_ascii_filtered_view(bytes, next_byte_offset, 0..=2000, u8::is_ascii_graphic)?;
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

pub(crate) mod typed;

#[cfg(test)]
mod tests;
