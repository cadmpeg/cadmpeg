// SPDX-License-Identifier: Apache-2.0
//! Feature-state recipes, operation names, and model reference names.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};

pub(crate) mod lists;
pub(crate) mod symbols;

use super::schema::SchemaClass;
use crate::psb;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FeatureRecipe {
    ProtrudeExtrude,
    CutExtrude,
    ProtrudeRevolve,
    CutRevolve,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FeatureRecipeKind {
    Extrude,
    Revolve,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FeatureRecipeEffect {
    Protrude,
    Cut,
}

impl FeatureRecipe {
    pub(crate) const fn name(self) -> &'static str {
        match self {
            Self::ProtrudeExtrude => "protextrude",
            Self::CutExtrude => "cutextrude",
            Self::ProtrudeRevolve => "protrevolve",
            Self::CutRevolve => "cutrevolve",
        }
    }

    pub(crate) const fn kind(self) -> FeatureRecipeKind {
        match self {
            Self::ProtrudeExtrude | Self::CutExtrude => FeatureRecipeKind::Extrude,
            Self::ProtrudeRevolve | Self::CutRevolve => FeatureRecipeKind::Revolve,
        }
    }

    pub(crate) const fn effect(self) -> FeatureRecipeEffect {
        match self {
            Self::ProtrudeExtrude | Self::ProtrudeRevolve => FeatureRecipeEffect::Protrude,
            Self::CutExtrude | Self::CutRevolve => FeatureRecipeEffect::Cut,
        }
    }
}

const FEATURE_RECIPES: &[(&[u8], FeatureRecipe)] = &[
    (b"protextrude\0", FeatureRecipe::ProtrudeExtrude),
    (b"cutextrude\0", FeatureRecipe::CutExtrude),
    (b"protrevolve\0", FeatureRecipe::ProtrudeRevolve),
    (b"cutrevolve\0", FeatureRecipe::CutRevolve),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum IdKeyword {
    Id,
    ID,
}

impl IdKeyword {
    fn from_bytes(bytes: &[u8]) -> Option<Self> {
        match bytes {
            b"id" => Some(Self::Id),
            b"ID" => Some(Self::ID),
            _ => None,
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::Id => "id",
            Self::ID => "ID",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum OperationName {
    Stored {
        /// Exact stored operation-name bytes excluding the NUL terminator.
        bytes: Vec<u8>,
        keyword: IdKeyword,
    },
    Derived,
}

impl OperationName {
    pub(crate) fn display_name_stored(&self) -> bool {
        matches!(self, Self::Stored { .. })
    }

    #[cfg(test)]
    pub(crate) fn stored_name(&self) -> Option<String> {
        self.stored_name_bytes()
            .map(|bytes| String::from_utf8_lossy(bytes).into_owned())
    }

    pub(crate) fn stored_name_bytes(&self) -> Option<&[u8]> {
        match self {
            Self::Stored { bytes, .. } => Some(bytes),
            Self::Derived => None,
        }
    }

    pub(crate) fn identifier_keyword(&self) -> Option<&str> {
        match self {
            Self::Stored { keyword, .. } => Some(keyword.as_str()),
            Self::Derived => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum OperationKind {
    Stored(String),
    Extrude,
    Revolve,
    Native,
}

impl OperationKind {
    pub(crate) fn as_str(&self) -> &str {
        match self {
            Self::Stored(value) => value,
            Self::Extrude => "Extrude",
            Self::Revolve => "Revolve",
            Self::Native => "Native Feature",
        }
    }

    fn from_recipe(recipe: FeatureRecipe) -> Self {
        match recipe.kind() {
            FeatureRecipeKind::Extrude => Self::Extrude,
            FeatureRecipeKind::Revolve => Self::Revolve,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct DepdbPrefix {
    pub(crate) schema: SchemaClass,
    pub(crate) parent: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RecipeState {
    None,
    Resolved(FeatureRecipe),
    Conflicting { candidate: Option<FeatureRecipe> },
}

impl RecipeState {
    #[cfg(test)]
    pub(super) fn resolved(self) -> Option<FeatureRecipe> {
        match self {
            Self::Resolved(recipe) => Some(recipe),
            Self::None | Self::Conflicting { .. } => None,
        }
    }

    pub(crate) fn candidate(self) -> Option<FeatureRecipe> {
        match self {
            Self::Resolved(recipe) => Some(recipe),
            Self::Conflicting { candidate } => candidate,
            Self::None => None,
        }
    }

    pub(crate) fn is_conflicting(self) -> bool {
        matches!(self, Self::Conflicting { .. })
    }
}

impl From<Option<FeatureRecipe>> for RecipeState {
    fn from(recipe: Option<FeatureRecipe>) -> Self {
        recipe.map_or(Self::None, Self::Resolved)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RecipeResolution {
    None,
    Resolved(FeatureRecipe),
    Conflicting,
}

impl RecipeResolution {
    pub(crate) fn resolved(self) -> Option<FeatureRecipe> {
        match self {
            Self::Resolved(recipe) => Some(recipe),
            Self::None | Self::Conflicting => None,
        }
    }

    pub(crate) fn is_conflicting(self) -> bool {
        matches!(self, Self::Conflicting)
    }
}

impl From<Option<FeatureRecipe>> for RecipeResolution {
    fn from(recipe: Option<FeatureRecipe>) -> Self {
        recipe.map_or(Self::None, Self::Resolved)
    }
}

impl From<RecipeState> for RecipeResolution {
    fn from(state: RecipeState) -> Self {
        match state {
            RecipeState::None => Self::None,
            RecipeState::Resolved(recipe) => Self::Resolved(recipe),
            RecipeState::Conflicting { .. } => Self::Conflicting,
        }
    }
}

mod sealed {
    pub(crate) trait Sealed {}

    impl Sealed for super::RecipeState {}
    impl Sealed for super::RecipeResolution {}
}

pub(crate) trait RecipeForm: sealed::Sealed {}

impl RecipeForm for RecipeState {}
impl RecipeForm for RecipeResolution {}

pub(crate) type FeatureOperationState = FeatureOperation<RecipeState>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FeatureOperation<R: RecipeForm = RecipeResolution> {
    pub(crate) feature_id: u32,
    pub(crate) kind: OperationKind,
    pub(crate) name: OperationName,
    pub(crate) recipe: R,
    pub(crate) display_state_conflict: bool,
    pub(crate) depdb: Option<DepdbPrefix>,
    pub(crate) offset: usize,
}

impl FeatureOperationState {
    fn project(&self) -> FeatureOperation {
        FeatureOperation {
            feature_id: self.feature_id,
            kind: self.kind.clone(),
            name: self.name.clone(),
            recipe: self.recipe.into(),
            display_state_conflict: self.display_state_conflict,
            depdb: self.depdb,
            offset: self.offset,
        }
    }
}

impl<R: RecipeForm> FeatureOperation<R> {
    pub(crate) fn display_name_stored(&self) -> bool {
        self.name.display_name_stored()
    }

    #[cfg(test)]
    pub(crate) fn stored_name(&self) -> Option<String> {
        self.name.stored_name()
    }

    pub(crate) fn root_schema_class(&self) -> Option<SchemaClass> {
        self.depdb.map(|prefix| prefix.schema)
    }

    pub(crate) fn parent_feature_id(&self) -> Option<u32> {
        self.depdb.map(|prefix| prefix.parent)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FeatureReferenceName {
    pub(crate) feature_id: u32,
    pub(crate) name_bytes: Vec<u8>,
    pub(crate) own_reference_id: u32,
    pub(crate) reference_type: u32,
    /// The class in the `f7 <class>` before the entry. Only the first entry of
    /// a list and an entry outside a list have one.
    pub(crate) header_class: Option<u32>,
    /// Byte offset of the `f7` before the entry, or of the entry without one.
    pub(crate) offset: usize,
}

impl FeatureReferenceName {
    /// Whether the name can choose an operation or give a feature row its model
    /// identity. A display name is free text, so names of other entries only
    /// label a step.
    pub(crate) fn selects_operation(&self) -> bool {
        const OPERATION_NAME_CLASS: u32 = 0x71;
        self.header_class == Some(OPERATION_NAME_CLASS)
    }
}

/// The feature names in the reference lists of `payload`, and in the entries
/// that follow a class header outside a list.
pub(crate) fn reference_names(payload: &[u8]) -> Vec<FeatureReferenceName> {
    let mut names = Vec::new();
    let mut cursor = 0_usize;
    while cursor < payload.len() {
        let end = if let Some((listed, end)) = lists::names_at(payload, cursor) {
            names.extend(listed);
            Some(end)
        } else if let Some((name, end)) = reference_name(payload, cursor) {
            names.push(name);
            Some(end)
        } else {
            cursor.checked_add(1)
        };
        let Some(end) = end else {
            break;
        };
        cursor = end;
    }
    names
}

/// The entry after the class header at `offset`, and the offset after it.
fn reference_name(payload: &[u8], offset: usize) -> Option<(FeatureReferenceName, usize)> {
    (payload.get(offset) == Some(&psb::token::ENTITY_REF)).then_some(())?;
    let (class, next) = psb::compact_int(payload, offset.checked_add(1)?)?;
    let (own_reference_id, next) = psb::compact_int(payload, next)?;
    let (reference_type, next) = psb::compact_int(payload, next)?;
    let (feature_id, name_start) = psb::compact_int(payload, next)?;
    (feature_id != 0).then_some(())?;
    let name = payload.get(name_start..)?;
    let name = name.get(..name.iter().take(256).position(|byte| *byte == 0)?)?;
    (!name.is_empty() && !name.iter().any(u8::is_ascii_control)).then_some(())?;
    let (first_close, next) =
        psb::compact_int(payload, name_start.checked_add(name.len())?.checked_add(1)?)?;
    let (second_close, end) = psb::compact_int(payload, next)?;
    ([first_close, second_close] == [own_reference_id; 2]).then(|| {
        (
            FeatureReferenceName {
                feature_id,
                name_bytes: name.to_vec(),
                own_reference_id,
                reference_type,
                header_class: Some(class),
                offset,
            },
            end,
        )
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FeatureRecipeBinding {
    recipe: FeatureRecipe,
    root_schema_class: SchemaClass,
    parent_feature_id: u32,
    offset: usize,
}

fn recipe_bindings(payload: &[u8]) -> Vec<(u32, FeatureRecipeBinding)> {
    (0..payload.len())
        .filter_map(|marker| recipe_binding(payload, marker))
        .collect()
}

/// The name record of a protrusion or cut.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FeatureNameRecord<'a> {
    pub(crate) feature_id: u32,
    pub(crate) root_schema_class: SchemaClass,
    parent_feature_id: u32,
    /// The recipe name without its NUL terminator.
    pub(crate) recipe: &'a [u8],
}

pub(crate) fn name_records(payload: &[u8]) -> impl Iterator<Item = FeatureNameRecord<'_>> + '_ {
    (0..payload.len()).filter_map(move |marker| name_record(payload, marker))
}

fn name_record(payload: &[u8], marker: usize) -> Option<FeatureNameRecord<'_>> {
    let (_, after_marker) = psb::entity_ref(payload, marker)?;
    let (feature_id, next) = psb::compact_int(payload, after_marker)?;
    let (schema_class, next) = psb::compact_int(payload, next)?;
    (matches!(schema_class, 916 | 917) && payload.get(next) == Some(&0xf6)).then_some(())?;
    let (parent_feature_id, display_start) = psb::compact_int(payload, next.checked_add(1)?)?;
    let display = payload.get(display_start..)?;
    let length = display.iter().take(96).position(|byte| *byte == 0)?;
    (length > 0).then_some(())?;
    let recipe = display.get(length..)?.strip_prefix(&[0x00, 0xf6, 0x00])?;
    let recipe = recipe.get(..recipe.iter().take(65).position(|byte| *byte == 0)?)?;
    (!recipe.is_empty() && recipe.iter().all(u8::is_ascii_graphic)).then_some(())?;
    Some(FeatureNameRecord {
        feature_id,
        root_schema_class: SchemaClass::from(schema_class),
        parent_feature_id,
        recipe,
    })
}

fn recipe_binding(payload: &[u8], marker: usize) -> Option<(u32, FeatureRecipeBinding)> {
    let record = name_record(payload, marker)?;
    let (_, recipe) = FEATURE_RECIPES
        .iter()
        .find(|(_, recipe)| recipe.name().as_bytes() == record.recipe)?;
    let binding = FeatureRecipeBinding {
        recipe: *recipe,
        root_schema_class: record.root_schema_class,
        parent_feature_id: record.parent_feature_id,
        offset: marker,
    };
    Some((record.feature_id, binding))
}

fn agreeing_recipe_binding(bindings: &[FeatureRecipeBinding]) -> Option<FeatureRecipeBinding> {
    let first = *bindings.first()?;
    bindings
        .iter()
        .all(|binding| {
            binding.recipe == first.recipe
                && binding.root_schema_class == first.root_schema_class
                && binding.parent_feature_id == first.parent_feature_id
        })
        .then_some(first)
}

fn inline_recipe_resolution(record: &[u8]) -> RecipeState {
    let mut found = None;
    for (name, recipe) in FEATURE_RECIPES {
        let Some(first) = cadmpeg_core::bytes::find(record, name) else {
            continue;
        };
        if found.is_some()
            || first
                .checked_add(1)
                .is_some_and(|from| cadmpeg_core::bytes::find_from(record, name, from).is_some())
        {
            return RecipeState::Conflicting { candidate: None };
        }
        found = Some(*recipe);
    }
    found.into()
}

fn conflicting_recipe_features(bindings: &[(u32, FeatureRecipeBinding)]) -> BTreeSet<u32> {
    let mut by_feature = BTreeMap::<u32, Vec<FeatureRecipeBinding>>::new();
    for (feature_id, binding) in bindings {
        match by_feature.entry(*feature_id) {
            std::collections::btree_map::Entry::Vacant(entry) => {
                let values = vec![*binding];
                entry.insert(values);
            }
            std::collections::btree_map::Entry::Occupied(mut entry) => {
                let values = entry.get_mut();
                values.push(*binding);
            }
        }
    }
    let mut conflicting = BTreeSet::new();
    for (feature_id, bindings) in by_feature {
        if agreeing_recipe_binding(&bindings).is_none() {
            conflicting.insert(feature_id);
        }
    }
    conflicting
}

const TIMESTAMP_FIELD_RANGES: [std::ops::RangeInclusive<u32>; 5] =
    [0..=60, 0..=59, 0..=23, 1..=31, 0..=11];
const TIMESTAMP_YEAR_MAX_BYTES: usize = 2;

fn timestamp_ends_at(payload: &[u8], end: usize) -> bool {
    const SHORTEST: usize = 1 + TIMESTAMP_FIELD_RANGES.len() + 1;
    const LONGEST: usize = SHORTEST + TIMESTAMP_YEAR_MAX_BYTES;
    (SHORTEST..LONGEST).any(|length| {
        let Some(start) = end.checked_sub(length) else {
            return false;
        };
        if payload.get(start) != Some(&0xe2) {
            return false;
        }
        let Some(mut cursor) = start.checked_add(1) else {
            return false;
        };
        for range in &TIMESTAMP_FIELD_RANGES {
            match psb::compact_int(payload, cursor) {
                Some((value, next)) if range.contains(&value) => cursor = next,
                _ => return false,
            }
        }
        psb::compact_int(payload, cursor).is_some_and(|(_, next)| next == end)
    })
}

fn item_name_after_timestamp(
    payload: &[u8],
    family_start: usize,
    separator: usize,
) -> Option<usize> {
    const TIMESTAMP_END_CANDIDATES: usize = TIMESTAMP_YEAR_MAX_BYTES + 1;
    let ends = (family_start..=separator)
        .take(TIMESTAMP_END_CANDIDATES)
        .filter(|end| timestamp_ends_at(payload, *end));
    cadmpeg_core::decode::exactly_one(ends)
}

/// Decode every NUL-terminated `<Kind> id <N>` operation state and bounded
/// procedural-recipe record from one feature-state namespace, in byte order.
pub(crate) fn operation_states(payload: &[u8]) -> Vec<FeatureOperationState> {
    const SEPARATORS: &[&[u8]] = &[b" id ", b" ID "];
    let family_byte = |byte: u8| {
        byte.is_ascii_alphanumeric()
            || byte >= 0x80
            || matches!(byte, b' ' | b'_' | b'-' | b'/' | b'(' | b')')
    };
    let bound_recipes = recipe_bindings(payload);
    let conflicting_features = conflicting_recipe_features(&bound_recipes);
    let mut first_bindings = BTreeMap::new();
    let repeated = cadmpeg_core::decode::repeated_keys(bound_recipes.iter().map(|(id, _)| *id));
    for &(feature_id, binding) in &bound_recipes {
        first_bindings.entry(feature_id).or_insert(binding);
    }
    let mut displayed = BTreeSet::new();
    let mut result = Vec::new();
    let Some(last) = payload.len().checked_sub(4) else {
        return result;
    };
    for separator in 0..last {
        let Some(separator_bytes) = SEPARATORS.iter().find(|candidate| {
            separator
                .checked_add(candidate.len())
                .is_some_and(|end| payload.get(separator..end) == Some(**candidate))
        }) else {
            continue;
        };
        let mut offset = separator;
        while let Some(prev) = offset.checked_sub(1) {
            if !payload.get(prev).copied().is_some_and(family_byte) {
                break;
            }
            offset = prev;
        }
        if let Some(name_start) = item_name_after_timestamp(payload, offset, separator) {
            offset = name_start;
        }
        while offset < separator && std::str::from_utf8(&payload[offset..separator]).is_err() {
            let Some(next) = offset.checked_add(1) else {
                break;
            };
            offset = next;
        }
        let family = &payload[offset..separator];
        if family.is_empty() || family.first() == Some(&b' ') || family.last() == Some(&b' ') {
            continue;
        }
        let Some(digits_start) = separator.checked_add(separator_bytes.len()) else {
            continue;
        };
        let Some(digits) = payload.get(digits_start..) else {
            continue;
        };
        let Some(end) = digits.iter().position(|byte| *byte == 0) else {
            continue;
        };
        if end == 0 || !digits[..end].iter().all(u8::is_ascii_digit) {
            continue;
        }
        let Some(feature_id) = std::str::from_utf8(&digits[..end])
            .ok()
            .and_then(|digits| digits.parse::<u32>().ok())
        else {
            continue;
        };
        let record_start = match payload[..offset].iter().rposition(|byte| *byte == 0xe3) {
            Some(position) => match position.checked_add(1) {
                Some(next) => next,
                None => continue,
            },
            None => 0,
        };
        let record = &payload[record_start..offset];
        let first_binding = first_bindings.get(&feature_id).copied();
        let bound_recipe = first_binding.filter(|_| !conflicting_features.contains(&feature_id));
        displayed.insert(feature_id);
        let recipe = if first_binding.is_none() {
            inline_recipe_resolution(record)
        } else {
            bound_recipe.map_or(RecipeState::Conflicting { candidate: None }, |binding| {
                RecipeState::Resolved(binding.recipe)
            })
        };
        let kind = String::from_utf8_lossy(family).into_owned();
        let Some(name_end) = digits_start.checked_add(end) else {
            continue;
        };
        let Some(name_bytes) = payload.get(offset..name_end).map(<[u8]>::to_vec) else {
            continue;
        };
        result.push(FeatureOperation {
            feature_id,
            kind: OperationKind::Stored(kind),
            name: OperationName::Stored {
                bytes: name_bytes,
                keyword: separator_bytes
                    .strip_prefix(b" ")
                    .and_then(|s| s.strip_suffix(b" "))
                    .and_then(IdKeyword::from_bytes)
                    .unwrap_or(IdKeyword::Id),
            },
            recipe,
            display_state_conflict: false,
            depdb: bound_recipe.map(|binding| DepdbPrefix {
                schema: binding.root_schema_class,
                parent: binding.parent_feature_id,
            }),
            offset,
        });
    }
    for (feature_id, binding) in bound_recipes {
        if !repeated.contains(&feature_id) && displayed.contains(&feature_id) {
            continue;
        }
        result.push(FeatureOperation {
            feature_id,
            kind: OperationKind::from_recipe(binding.recipe),
            name: OperationName::Derived,
            recipe: if conflicting_features.contains(&feature_id) {
                RecipeState::Conflicting {
                    candidate: Some(binding.recipe),
                }
            } else {
                RecipeState::Resolved(binding.recipe)
            },
            display_state_conflict: false,
            depdb: Some(DepdbPrefix {
                schema: binding.root_schema_class,
                parent: binding.parent_feature_id,
            }),
            offset: binding.offset,
        });
    }
    result.as_mut_slice().sort_by_key(|left| left.offset);
    let conflicting_display_features = cadmpeg_core::decode::repeated_keys(
        result
            .iter()
            .filter(|operation| operation.display_name_stored())
            .map(|operation| operation.feature_id),
    );
    for operation in &mut result {
        operation.display_state_conflict =
            conflicting_display_features.contains(&operation.feature_id);
    }
    result
}

pub(crate) fn operations(payload: &[u8]) -> Vec<FeatureOperation> {
    project_states(&operation_states(payload))
}

pub(crate) fn project_states(states: &[FeatureOperationState]) -> Vec<FeatureOperation> {
    let mut by_feature = BTreeMap::<u32, Vec<&FeatureOperationState>>::new();
    for state in states {
        by_feature.entry(state.feature_id).or_default().push(state);
    }
    let mut projections = Vec::new();
    for states in by_feature.into_values() {
        let Some(first) = states.first() else {
            continue;
        };
        if !states.iter().all(|state| {
            state.kind == first.kind && state.recipe == first.recipe && state.depdb == first.depdb
        }) {
            continue;
        }
        let repeated = states.len() > 1;
        if let Some(state) = states.into_iter().next() {
            let mut projection = state.project();
            if repeated {
                projection.name = OperationName::Derived;
                projection.display_state_conflict = true;
            }
            projections.push(projection);
        }
    }
    projections.sort_by_key(|state| state.offset);
    projections
}

#[cfg(test)]
mod tests {
    mod item_names;
    mod name_records;
    mod reference_lists;
}
