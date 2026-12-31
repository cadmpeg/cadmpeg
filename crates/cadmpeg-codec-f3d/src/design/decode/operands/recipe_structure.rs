// SPDX-License-Identifier: Apache-2.0
//! Edge, surface patch, and face recipe structure.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::FaceRecipeProgramKind;
use cadmpeg_core::decode::{DecodeContext, WorkBudget};
use cadmpeg_core::CodecError;
use cadmpeg_f3d_native::records::topology::edge_recipe::{
    DesignTopologyRecipeEntry, DesignTopologyRecipeSide, DesignTopologyRecipeTriplet,
};

pub(crate) const RECIPE_SIDE_SEARCH_WORK: usize = 1 << 22;

pub(crate) fn edge_recipe_structure(
    ctx: &DecodeContext<'_>,
    program: &[i32],
) -> Result<
    Option<cadmpeg_f3d_native::records::topology::edge_recipe::DesignEdgeRecipeStructure>,
    CodecError,
> {
    edge_recipe_structure_within(ctx, &WorkBudget::new(RECIPE_SIDE_SEARCH_WORK), program)
}

pub(crate) fn edge_recipe_structure_within(
    ctx: &DecodeContext<'_>,
    budget: &WorkBudget,
    program: &[i32],
) -> Result<
    Option<cadmpeg_f3d_native::records::topology::edge_recipe::DesignEdgeRecipeStructure>,
    CodecError,
> {
    let Some(prelude_length) = edge_recipe_prelude_length(program, budget) else {
        return Ok(None);
    };
    let Some(tail) = program.get(prelude_length..) else {
        return Ok(None);
    };
    let structure = edge_recipe_structure_tail(ctx, budget, tail)?;
    Ok(structure.filter(|_| !budget.exhausted()))
}

pub(in crate::design::decode) fn edge_recipe_prelude_length(
    program: &[i32],
    budget: &WorkBudget,
) -> Option<usize> {
    let tag = is_recipe_ordinal_tag;
    if let Some([-1, -1, 2, 0, first, 1, second]) = program.get(..7) {
        return (budget.charge_by(7) && tag(*first) && tag(*second)).then_some(7);
    }
    let [0, first_tag, count] = program.get(..3)? else {
        return None;
    };
    let count = usize::try_from(*count).ok().filter(|count| *count != 0)?;
    let length = count.checked_mul(2)?.checked_add(3)?;
    if !tag(*first_tag) || length > program.len() || !budget.charge_by(length) {
        return None;
    }
    for (ordinal, pair) in program[3..length].chunks_exact(2).enumerate() {
        if pair[0] != i32::try_from(ordinal.checked_add(1)?).ok()? || !tag(pair[1]) {
            return None;
        }
    }
    Some(length)
}

pub(crate) fn names_faces_without_clauses(program: &[i32]) -> bool {
    matches!(program, [-1, -1, 2, 0, first, 1, second, 0, -1..=1]
        if is_recipe_ordinal_tag(*first) && is_recipe_ordinal_tag(*second))
}

pub(super) fn clause_face_count(word: i32, words: usize) -> Option<usize> {
    let max = words.checked_div(2_usize)?;
    usize::try_from(word)
        .ok()
        .filter(|count| (1_usize..=max).contains(count))
}

/// Decode the alternate two-clause edge-recipe grammar of `SurfacePatch` and
/// `SurfaceExtend`.
///
/// After the seven-word prelude, each of the two clauses begins with its
/// boundary-face reference count (`>= 1`), followed by that many single-word
/// `-1`-delimited face-reference ordinal fields and four fixed `-1`-delimited
/// fields (`[2, edge_ord_0]`, `[0, 0]`, `[edge_ord_1]`, `[0, 0]`). The final
/// field is a counted sequence of the standard eight-word topology entries.
pub(crate) fn surface_patch_recipe_structure(
    program: &[i32],
    reference_count: usize,
) -> Option<cadmpeg_f3d_native::records::topology::edge_recipe::DesignSurfacePatchRecipeStructure> {
    let mut remaining = program.get(7..)?;
    let mut clauses = Vec::new();
    for _ in 0..2 {
        let (&face_count_word, tail) = remaining.split_first()?;
        let face_count = clause_face_count(face_count_word, tail.len())?;
        remaining = tail;
        let mut fields = Vec::new();
        let mut face_reference_ordinals = Vec::with_capacity(face_count);
        let ordinal_word = |word: i32| {
            let ordinal = usize::try_from(word).ok()?;
            (ordinal < reference_count).then_some(u32::try_from(ordinal).ok()?)
        };
        for _ in 0..face_count {
            let delimiter_at = remaining.iter().position(|word| *word == -1)?;
            if delimiter_at > 2 {
                return None;
            }
            let field = remaining.get(..delimiter_at)?;
            if field.len() != 1 || field[0] < 0 {
                return None;
            }
            face_reference_ordinals.push(ordinal_word(field[0])?);
            fields.push(field.to_vec());
            remaining = remaining.get(delimiter_at.checked_add(1_usize)?..)?;
        }
        let mut trailing_fields = Vec::with_capacity(4);
        for _ in 0..4 {
            let delimiter_at = remaining.iter().position(|word| *word == -1)?;
            if delimiter_at > 2 {
                return None;
            }
            let field = remaining.get(..delimiter_at)?;
            let field = field.to_vec();
            if field.is_empty() || field.iter().any(|word| *word < 0) {
                return None;
            }
            remaining = remaining.get(delimiter_at.checked_add(1_usize)?..)?;
            trailing_fields.push(field);
        }
        let (&payload_entry_count, tail) = remaining.split_first()?;
        let Ok(payload_entry_count) = u32::try_from(payload_entry_count) else {
            return None;
        };
        let payload_word_count = usize::try_from(payload_entry_count)
            .ok()
            .and_then(|count| count.checked_mul(8))?;
        let payload = tail.get(..payload_word_count)?;
        let entries = edge_recipe_entries(payload)?;
        if u32::try_from(entries.len()).ok() != Some(payload_entry_count) {
            return None;
        }
        let (&delimiter, tail) = tail
            .get(payload_word_count..)
            .and_then(|tail| tail.split_first())?;
        if delimiter != -1 {
            return None;
        }
        remaining = tail;
        let [third, fourth, fifth, sixth] = trailing_fields.as_slice() else {
            return None;
        };
        if third.len() != 2
            || third[0] != 2
            || fourth.as_slice() != [0, 0]
            || fifth.len() != 1
            || sixth.as_slice() != [0, 0]
        {
            return None;
        }
        let edge_reference_ordinals = [ordinal_word(third[1])?, ordinal_word(fifth[0])?];
        fields.extend(trailing_fields);
        clauses.push(
            cadmpeg_f3d_native::records::topology::edge_recipe::DesignSurfacePatchRecipeClause {
                fields,
                face_reference_ordinals,
                edge_reference_ordinals,
                entries,
            },
        );
    }
    if let Some(&delimiter) = remaining.first() {
        if delimiter != 0 {
            return None;
        }
        remaining = remaining.get(1..)?;
    }
    if !remaining.is_empty() {
        return None;
    }
    clauses.try_into().ok().map(|clauses| {
        cadmpeg_f3d_native::records::topology::edge_recipe::DesignSurfacePatchRecipeStructure {
            clauses,
        }
    })
}

pub(super) fn edge_recipe_local_topology_references(
    structure: &cadmpeg_f3d_native::records::topology::edge_recipe::DesignEdgeRecipeStructure,
    reference_count: usize,
) -> Option<Vec<std::num::NonZeroU32>> {
    topology_recipe_references(
        structure
            .sides
            .iter()
            .flat_map(DesignTopologyRecipeSide::values),
        reference_count,
    )
}

pub(super) fn edge_recipe_structure_tail(
    ctx: &DecodeContext<'_>,
    budget: &WorkBudget,
    program: &[i32],
) -> Result<
    Option<cadmpeg_f3d_native::records::topology::edge_recipe::DesignEdgeRecipeStructure>,
    CodecError,
> {
    let Some((&root, mut remaining)) = program.split_first() else {
        return Ok(None);
    };
    let Ok(side_count) = usize::try_from(root) else {
        return Ok(None);
    };
    if side_count == 0 {
        return Ok(None);
    }
    let Some(delimited) = RecipeSideGrammar::Edge.delimiter(remaining) else {
        return Ok(None);
    };
    remaining = delimited;
    let mut structure = None;
    for RecipeSideSequence {
        sides,
        remaining: tail,
    } in
        edge_recipe_side_sequences(ctx, budget, remaining, side_count, RecipeSideGrammar::Edge)?
    {
        if !matches!(tail, [-1..=1]) {
            continue;
        }
        if structure.is_some() {
            return Ok(None);
        }
        structure = Some(
            cadmpeg_f3d_native::records::topology::edge_recipe::DesignEdgeRecipeStructure {
                root,
                sides,
            },
        );
    }
    Ok(structure)
}

pub(super) struct RecipeSideSequence<'a> {
    pub(super) sides: Vec<DesignTopologyRecipeSide>,
    pub(super) remaining: &'a [i32],
}

pub(super) fn edge_recipe_side_sequences<'w>(
    ctx: &DecodeContext<'_>,
    budget: &WorkBudget,
    words: &'w [i32],
    side_count: usize,
    grammar: RecipeSideGrammar,
) -> Result<Vec<RecipeSideSequence<'w>>, CodecError> {
    let _depth = ctx.enter_nested("f3d recipe side recursion")?;
    if !budget.charge() {
        return Ok(Vec::new());
    }
    if side_count == 0 {
        return Ok(vec![RecipeSideSequence {
            sides: Vec::new(),
            remaining: words,
        }]);
    }
    let mut out = Vec::new();
    for (side, tail) in edge_recipe_counted_side_candidates(budget, words, grammar) {
        let remaining = if side_count == 1 {
            tail
        } else if let Some(remaining) = grammar.delimiter(tail) {
            remaining
        } else {
            continue;
        };
        let Some(next_side_count) = side_count.checked_sub(1_usize) else {
            return Ok(Vec::new());
        };
        for RecipeSideSequence {
            sides: mut following,
            remaining: tail,
        } in edge_recipe_side_sequences(ctx, budget, remaining, next_side_count, grammar)?
        {
            if !budget.charge() {
                return Ok(Vec::new());
            }
            following.insert(0, side.clone());
            out.push(RecipeSideSequence {
                sides: following,
                remaining: tail,
            });
        }
    }
    Ok(out)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum RecipeSideGrammar {
    Edge,
    Face,
    /// The sides of a mixed node, whose payload prefix lists edge ordinals.
    Mixed {
        min_faces: u32,
    },
}

impl RecipeSideGrammar {
    pub(super) fn delimiter(self, words: &[i32]) -> Option<&[i32]> {
        match self {
            Self::Edge => words
                .split_first()
                .filter(|(&word, _)| matches!(word, -1..=1))
                .map(|(_, rest)| rest),
            Self::Face | Self::Mixed { .. } => recipe_delimiter(words),
        }
    }
}

/// Whether `word` can follow a prefix-operand ordinal: `-1`, or the zero-based
/// ordinal of an entry of the closing table of the recipe prefix.
pub(crate) const fn is_recipe_ordinal_tag(word: i32) -> bool {
    word >= -1
}

pub(crate) fn recipe_ordinal_tag(words: &[i32]) -> Option<&[i32]> {
    let (&tag, remaining) = words.split_first()?;
    is_recipe_ordinal_tag(tag).then_some(remaining)
}

pub(crate) fn recipe_delimiter(words: &[i32]) -> Option<&[i32]> {
    words
        .split_first()
        .filter(|(&word, _)| matches!(word, -1 | 0))
        .map(|(_, rest)| rest)
}

pub(super) fn complete_recipe_payload_prefix(budget: &WorkBudget, prefix: &[i32]) -> bool {
    if prefix == [0] {
        return true;
    }
    if prefix.is_empty() {
        return false;
    }
    let mut pending = vec![prefix];
    while let Some(remaining) = pending.pop() {
        if remaining.is_empty() {
            return true;
        }
        if !budget.charge_by(remaining.len()) {
            return false;
        }
        let Some(at) = remaining.iter().position(|word| *word < 0) else {
            continue;
        };
        if remaining[at] != -1 {
            continue;
        }
        if at >= 1
            && at
                .checked_add(1_usize)
                .zip(at.checked_add(4_usize))
                .and_then(|(start, end)| remaining.get(start..end))
                == Some(&[0, 0, -1])
        {
            if let Some(rest) = at
                .checked_add(4_usize)
                .and_then(|start| remaining.get(start..))
            {
                pending.push(rest);
            }
        }
        if at >= 4
            && at
                .checked_sub(3_usize)
                .and_then(|start| remaining.get(start..at))
                == Some(&[0, 0, 0])
        {
            if let Some(rest) = at
                .checked_add(1_usize)
                .and_then(|start| remaining.get(start..))
            {
                pending.push(rest);
            }
        }
    }
    false
}

/// The edge ordinals that the payload prefix of a mixed-node side lists: the
/// word zero, or a count and that many ordinals, each before `-1, 0, 0, -1`.
pub(crate) fn mixed_side_edges(prefix: &[i32]) -> Option<Vec<i32>> {
    if prefix == [0] {
        return Some(Vec::new());
    }
    let (&count_word, mut remaining) = prefix.split_first()?;
    let count = usize::try_from(count_word)
        .ok()
        .filter(|&count| count > 0)?;
    let mut edges = Vec::with_capacity(remaining.len() / 5);
    for _ in 0..count {
        let (&edge_ord, tail) = remaining.split_first()?;
        if edge_ord < 0 {
            return None;
        }
        remaining = tail.strip_prefix(&[-1, 0, 0, -1])?;
        edges.push(edge_ord);
    }
    remaining.is_empty().then_some(edges)
}

/// The length of the payload prefix that starts `remaining` as a mixed-node
/// side states it.
fn mixed_payload_prefix_len(remaining: &[i32]) -> Option<usize> {
    let count = usize::try_from(*remaining.first()?).ok()?;
    let len = count.checked_mul(5)?.checked_add(1)?;
    mixed_side_edges(remaining.get(..len)?)?;
    Some(len)
}

fn face_recipe_payload_prefix_ends(budget: &WorkBudget, remaining: &[i32]) -> Vec<usize> {
    let Some(&first) = remaining.first() else {
        return Vec::new();
    };
    if first == 0 {
        if !budget.charge() {
            return Vec::new();
        }
        return (remaining.len() > 1).then_some(1).into_iter().collect();
    }
    if first < 0 {
        return Vec::new();
    }
    let mut ends = Vec::new();
    let mut pos = 0usize;
    while pos < remaining.len() {
        let Some(&field_first) = remaining.get(pos) else {
            break;
        };
        if field_first < 0 {
            break;
        }
        if !budget.charge() {
            return Vec::new();
        }
        let Some(mut cursor) = pos.checked_add(1_usize) else {
            break;
        };
        while let Some(&word) = remaining.get(cursor) {
            if !budget.charge() {
                return Vec::new();
            }
            if word < 0 {
                break;
            }
            let Some(next_cursor) = cursor.checked_add(1_usize) else {
                return ends;
            };
            cursor = next_cursor;
        }
        let Some(next) = cursor.checked_add(4) else {
            break;
        };
        if remaining.get(cursor..next) != Some(&[-1, 0, 0, -1]) {
            break;
        }
        pos = next;
        if pos < remaining.len() {
            ends.push(pos);
        }
    }
    ends
}

/// The face count, header value, scalars, and remaining words of a counted
/// recipe side.
pub(crate) fn read_counted_side_header(
    words: &[i32],
    min_faces: u32,
) -> Option<(i32, Vec<i32>, &[i32])> {
    let face_count = u32::try_from(*words.first()?)
        .ok()
        .filter(|&count| count >= min_faces)?;
    let scalar_count = usize::try_from(face_count).ok()?.checked_sub(1)?;
    let &header_value = words.get(1)?;
    let mut remaining = words.get(2..).and_then(recipe_ordinal_tag)?;
    if scalar_count > remaining.len() {
        return None;
    }
    let mut scalars = Vec::with_capacity(scalar_count);
    for _ in 0..scalar_count {
        let (&scalar, tail) = remaining.split_first()?;
        scalars.push(scalar);
        remaining = recipe_ordinal_tag(tail)?;
    }
    Some((header_value, scalars, remaining))
}

/// The side and words after its entries for one payload-prefix end position.
pub(crate) fn read_counted_side_payload(
    remaining: &[i32],
    entry_count_at: usize,
    header_value: i32,
    scalars: Vec<i32>,
    reject_empty_edge_payload: bool,
) -> Option<(DesignTopologyRecipeSide, &[i32])> {
    let payload_entry_count = u32::try_from(*remaining.get(entry_count_at)?).ok()?;
    if reject_empty_edge_payload && entry_count_at != 1 && payload_entry_count == 0 {
        return None;
    }
    let payload_len = usize::try_from(payload_entry_count).ok()?.checked_mul(8)?;
    let entries_at = entry_count_at.checked_add(1)?;
    let entries_end = entries_at.checked_add(payload_len)?;
    let tail = remaining.get(entries_end..)?;
    let entries = edge_recipe_entries(&remaining[entries_at..entries_end])?;
    Some((
        DesignTopologyRecipeSide {
            header_value,
            scalars,
            payload_prefix: remaining[..entry_count_at].to_vec(),
            entries,
        },
        tail,
    ))
}

pub(crate) fn edge_recipe_counted_side_candidates<'w>(
    budget: &WorkBudget,
    words: &'w [i32],
    grammar: RecipeSideGrammar,
) -> Vec<(DesignTopologyRecipeSide, &'w [i32])> {
    let min_faces = match grammar {
        RecipeSideGrammar::Face => 2,
        RecipeSideGrammar::Edge => 1,
        RecipeSideGrammar::Mixed { min_faces } => min_faces,
    };
    let Some((header_value, scalars, remaining)) = read_counted_side_header(words, min_faces)
    else {
        return Vec::new();
    };
    let mut candidates = Vec::new();
    let entry_count_positions = match grammar {
        RecipeSideGrammar::Face => face_recipe_payload_prefix_ends(budget, remaining),
        RecipeSideGrammar::Mixed { .. } => mixed_payload_prefix_len(remaining)
            .filter(|&len| budget.charge_by(len))
            .into_iter()
            .collect(),
        RecipeSideGrammar::Edge => (0..remaining.len())
            .filter(|&entry_count_at| {
                entry_count_at
                    .checked_add(1_usize)
                    .is_some_and(|cost| budget.charge_by(cost))
                    && remaining
                        .get(..entry_count_at)
                        .is_some_and(|prefix| complete_recipe_payload_prefix(budget, prefix))
            })
            .collect(),
    };
    for entry_count_at in entry_count_positions {
        if let Some(candidate) = read_counted_side_payload(
            remaining,
            entry_count_at,
            header_value,
            scalars.clone(),
            grammar != RecipeSideGrammar::Edge,
        ) {
            candidates.push(candidate);
        }
    }
    candidates
}

pub(crate) fn face_recipe_structure(
    ctx: &DecodeContext<'_>,
    program: &[i32],
) -> Result<
    Option<cadmpeg_f3d_native::records::topology::face::DesignFaceRecipeStructure>,
    CodecError,
> {
    face_recipe_structure_within(ctx, &WorkBudget::new(RECIPE_SIDE_SEARCH_WORK), program)
}

pub(crate) fn face_recipe_structure_within(
    ctx: &DecodeContext<'_>,
    budget: &WorkBudget,
    program: &[i32],
) -> Result<
    Option<cadmpeg_f3d_native::records::topology::face::DesignFaceRecipeStructure>,
    CodecError,
> {
    let Some((&root, remaining)) = program.split_first() else {
        return Ok(None);
    };
    let Some(remaining) = recipe_ordinal_tag(remaining) else {
        return Ok(None);
    };
    let Some((&first_prelude, remaining)) = remaining.split_first() else {
        return Ok(None);
    };
    let Some(remaining) = recipe_ordinal_tag(remaining) else {
        return Ok(None);
    };
    let Some((&second_prelude, remaining)) = remaining.split_first() else {
        return Ok(None);
    };
    let Some(remaining) = recipe_delimiter(remaining) else {
        return Ok(None);
    };
    let side_count = match second_prelude {
        1 => 1,
        2 => 2,
        _ => return Ok(None),
    };
    let mut structure = None;
    for RecipeSideSequence {
        sides,
        remaining: tail,
    } in
        edge_recipe_side_sequences(ctx, budget, remaining, side_count, RecipeSideGrammar::Face)?
    {
        let postlude = match tail {
            [] | [-1 | 0] => None,
            [-1, value, -1, 0, 0, -1] => Some(*value),
            _ => continue,
        };
        if structure.is_some() {
            return Ok(None);
        }
        structure = Some(
            cadmpeg_f3d_native::records::topology::face::DesignFaceRecipeStructure {
                root,
                prelude: [first_prelude, second_prelude],
                sides,
                postlude_value: postlude,
            },
        );
    }
    Ok(structure.filter(|_| !budget.exhausted()))
}

pub(crate) fn scan_face_recipe_node(
    ctx: &DecodeContext<'_>,
    program: &[i32],
    exhausted: &mut u32,
) -> Result<
    Option<cadmpeg_f3d_native::records::topology::face::DesignFaceRecipeStructure>,
    CodecError,
> {
    let Some(tail) = program.get(3..) else {
        return Ok(None);
    };
    let budget = WorkBudget::new(RECIPE_SIDE_SEARCH_WORK);
    let structure = face_recipe_structure_within(ctx, &budget, tail)?;
    *exhausted = exhausted
        .checked_add(u32::from(budget.exhausted()))
        .ok_or_else(|| CodecError::malformed("face recipe search exhaustion count overflowed"))?;
    Ok(structure)
}

pub(super) fn face_recipe_nodes(
    ctx: &DecodeContext<'_>,
    recipe_program: &[i32],
    recipe_program_at: usize,
    program_kind: FaceRecipeProgramKind,
    exhausted: &mut u32,
) -> Result<
    Option<Vec<cadmpeg_f3d_native::records::topology::face::DesignFaceRecipeNode>>,
    CodecError,
> {
    let mut recipe_node_indices = Vec::new();
    for (index, values) in recipe_program.windows(3).enumerate() {
        if values != [-1, -1, 2] {
            continue;
        }
        recipe_node_indices.push(index);
    }
    if recipe_node_indices.first().is_some_and(|index| *index < 3) {
        return Ok(None);
    }
    if program_kind == FaceRecipeProgramKind::Terminal && !recipe_node_indices.is_empty() {
        return Ok(None);
    }
    let node_ranges = recipe_node_indices.iter().copied().zip(
        recipe_node_indices
            .iter()
            .copied()
            .skip(1)
            .chain(std::iter::once(recipe_program.len())),
    );
    let mut recipe_nodes = Vec::new();
    for (start, end) in node_ranges {
        let Some(program) = recipe_program.get(start..end) else {
            return Ok(None);
        };
        let Some(byte_offset) = start
            .checked_mul(4)
            .and_then(|offset| recipe_program_at.checked_add(offset))
            .and_then(|offset| u64::try_from(offset).ok())
        else {
            return Ok(None);
        };
        let Some(end_byte_offset) = end
            .checked_mul(4)
            .and_then(|offset| recipe_program_at.checked_add(offset))
            .and_then(|offset| u64::try_from(offset).ok())
        else {
            return Ok(None);
        };
        let recipe_structure = scan_face_recipe_node(ctx, program, exhausted)?;
        let program = program.to_vec();
        recipe_nodes.push(
            cadmpeg_f3d_native::records::topology::face::DesignFaceRecipeNode {
                byte_offset,
                end_byte_offset,
                program,
                recipe_structure,
            },
        );
    }
    Ok(Some(recipe_nodes))
}

pub(super) fn topology_recipe_references(
    words: impl IntoIterator<Item = i32>,
    reference_count: usize,
) -> Option<Vec<std::num::NonZeroU32>> {
    let mut references = Vec::new();
    for word in words {
        if word == 0 {
            continue;
        }
        let ordinal = u32::try_from(word)
            .ok()
            .and_then(std::num::NonZeroU32::new)?;
        if usize::try_from(ordinal.get())
            .ok()
            .is_none_or(|index| index > reference_count)
        {
            return None;
        }
        references.push(ordinal);
    }
    Some(references)
}

pub(crate) fn edge_recipe_entries(words: &[i32]) -> Option<Vec<DesignTopologyRecipeEntry>> {
    let mut entries = Vec::new();
    for entry in words.chunks_exact(8) {
        let parsed = (|| {
            let selector = entry[0];
            if selector < 0 {
                return None;
            }
            let boundary_edge_count = std::num::NonZeroU32::new(u32::try_from(entry[1]).ok()?)?;
            let topology_triplets = [
                edge_recipe_topology_triplet(&entry[2..5], boundary_edge_count)?,
                edge_recipe_topology_triplet(&entry[5..8], boundary_edge_count)?,
            ];
            topology_triplets
                .iter()
                .all(|triplet| triplet.outer.get() <= boundary_edge_count.get())
                .then_some(DesignTopologyRecipeEntry {
                    selector,
                    boundary_edge_count,
                    topology_triplets,
                })
        })()?;
        if entries
            .last()
            .is_some_and(|last: &DesignTopologyRecipeEntry| last.selector >= parsed.selector)
        {
            return None;
        }
        entries.push(parsed);
    }
    Some(entries)
}

pub(super) fn edge_recipe_topology_triplet(
    words: &[i32],
    boundary_edge_count: std::num::NonZeroU32,
) -> Option<DesignTopologyRecipeTriplet> {
    let [outer, middle, third] = words else {
        return None;
    };
    let vertex = |word: i32| std::num::NonZeroU32::new(u32::try_from(word).ok()?);
    let (outer, third) = (vertex(*outer)?, vertex(*third)?);
    if third != outer {
        return (third <= boundary_edge_count).then_some(DesignTopologyRecipeTriplet {
            outer,
            middle: *middle,
            outer_end: Some(third),
            incident: None,
        });
    }
    let vertex_ordinal = outer.get().checked_sub(1)?;
    let incident = if *middle == i32::try_from(outer.get()).ok()? {
        Some((
            cadmpeg_f3d_native::records::topology::edge_recipe::DesignTopologyIncidentSide::Following,
            vertex_ordinal,
        ))
    } else if *middle >= 0 && middle.checked_add(1_i32) == i32::try_from(outer.get()).ok() {
        Some((
            cadmpeg_f3d_native::records::topology::edge_recipe::DesignTopologyIncidentSide::Preceding,
            vertex_ordinal
                .checked_add(boundary_edge_count.get())?
                .checked_sub(1_u32)?
                .checked_rem(boundary_edge_count.get())?,
        ))
    } else {
        None
    };
    Some(DesignTopologyRecipeTriplet {
        outer,
        middle: *middle,
        outer_end: None,
        incident: incident.map(|(side, ordinal)| {
            cadmpeg_f3d_native::records::topology::edge_recipe::DesignTopologyIncident {
                ordinal,
                side,
            }
        }),
    })
}

pub(super) fn face_recipe_next_boundary_in(
    bytes_len: usize,
    records: &crate::metastream::IndexedRecordOffsets,
    position: usize,
    recipe_record_index: u32,
    limit: Option<u64>,
) -> Option<(usize, u32)> {
    let within_limit = |offset: usize| {
        limit.is_none_or(|limit| {
            usize::try_from(limit)
                .ok()
                .is_some_and(|limit| offset <= limit)
        })
    };
    [
        recipe_record_index.checked_add(1)?,
        recipe_record_index.checked_add(2)?,
    ]
    .into_iter()
    .filter_map(|expected_index| {
        records
            .first_at_or_after(position, expected_index)
            .map(|offset| (expected_index, offset))
    })
    .filter(|(_, offset)| within_limit(*offset))
    .min_by_key(|(_, offset)| *offset)
    .or_else(|| match records.next_header(position) {
        Some(header) => within_limit(header.offset).then_some((header.record_index, header.offset)),
        None => limit.is_none().then_some((0, bytes_len)),
    })
    .map(|(record_index, offset)| (offset, record_index))
}
