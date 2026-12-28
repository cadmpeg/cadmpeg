// SPDX-License-Identifier: Apache-2.0
//! The appearance that a complete visual token or a preset selects.

use std::collections::{BTreeSet, HashMap};

use cadmpeg_ir::appearance::Appearance;
use cadmpeg_ir::ids::{AppearanceId, BodyId};

use cadmpeg_f3d_native::records::references::{DesignMaterialAssignment, DesignVisualToken};

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Selection<'a> {
    Absent,
    One(&'a Appearance),
    Assumed(&'a Appearance),
    Several,
}

impl<'a> Selection<'a> {
    fn of(appearances: &'a [Appearance], positions: &[usize], token: Option<&str>) -> Self {
        let matching = positions
            .iter()
            .filter_map(|position| appearances.get(*position))
            .collect::<Vec<_>>();
        let exact = matching
            .iter()
            .copied()
            .filter(|appearance| token.is_some() && appearance.visual_guid.as_deref() == token)
            .collect::<Vec<_>>();
        match matching.as_slice() {
            [] => Self::Absent,
            [appearance] => Self::One(appearance),
            _ => {
                let nearest = if exact.is_empty() { matching } else { exact };
                match nearest.split_first() {
                    Some((first, rest)) if rest.iter().all(|other| show_the_same(first, other)) => {
                        Self::Assumed(first)
                    }
                    _ => Self::Several,
                }
            }
        }
    }

    pub(crate) fn appearance(self) -> Option<&'a Appearance> {
        match self {
            Self::One(appearance) | Self::Assumed(appearance) => Some(appearance),
            Self::Absent | Self::Several => None,
        }
    }
}

fn show_the_same(left: &Appearance, right: &Appearance) -> bool {
    left.base_color == right.base_color
        && left.schema == right.schema
        && left.name == right.name
        && left.library_id == right.library_id
        && left.category == right.category
        && left.properties == right.properties
        && left.textures == right.textures
}

#[derive(Default)]
pub(crate) struct AppearanceIndex {
    tokens: HashMap<String, Vec<usize>>,
    names: HashMap<String, Vec<usize>>,
}

impl AppearanceIndex {
    pub(crate) fn new(appearances: &[Appearance]) -> Self {
        let mut index = Self::default();
        for (position, appearance) in appearances.iter().enumerate() {
            index.insert(position, appearance);
        }
        index
    }

    /// The appearances that an asset gives. `placeholders` hold the identifiers
    /// of a visual token without one, and no look.
    pub(crate) fn decoded(
        appearances: &[Appearance],
        placeholders: &BTreeSet<AppearanceId>,
    ) -> Self {
        Self::of(appearances, |id| !placeholders.contains(id))
    }

    pub(crate) fn identifiers(
        appearances: &[Appearance],
        placeholders: &BTreeSet<AppearanceId>,
    ) -> Self {
        Self::of(appearances, |id| placeholders.contains(id))
    }

    fn of(appearances: &[Appearance], admits: impl Fn(&AppearanceId) -> bool) -> Self {
        let mut index = Self::default();
        for (position, appearance) in appearances.iter().enumerate() {
            if admits(&appearance.id) {
                index.insert(position, appearance);
            }
        }
        index
    }

    pub(super) fn insert(&mut self, position: usize, appearance: &Appearance) {
        if let Some(token) = appearance
            .visual_guid
            .as_deref()
            .filter(|token| DesignVisualToken::try_from((*token).to_owned()).is_ok())
        {
            self.tokens
                .entry(token.to_ascii_lowercase())
                .or_default()
                .push(position);
        }
        if let Some(name) = &appearance.name {
            self.names.entry(name.clone()).or_default().push(position);
        }
    }

    pub(crate) fn token<'a>(
        &self,
        appearances: &'a [Appearance],
        token: &DesignVisualToken,
    ) -> Selection<'a> {
        let text: &str = token;
        let positions = self.tokens.get(&text.to_ascii_lowercase());
        Selection::of(
            appearances,
            positions.map_or(&[][..], Vec::as_slice),
            Some(text),
        )
    }

    pub(crate) fn assignment<'a>(
        &self,
        appearances: &'a [Appearance],
        assignment: &DesignMaterialAssignment,
    ) -> Selection<'a> {
        let by_token = self.token(appearances, &assignment.visual_guid);
        if by_token != Selection::Absent {
            return by_token;
        }
        let positions = assignment
            .visual_preset
            .as_ref()
            .and_then(|preset| self.names.get(&preset.value));
        Selection::of(appearances, positions.map_or(&[][..], Vec::as_slice), None)
    }

    pub(crate) fn shares_token(&self, token: &str) -> bool {
        self.tokens
            .get(&token.to_ascii_lowercase())
            .is_some_and(|positions| positions.len() > 1)
    }
}

#[derive(Default)]
pub(super) struct BodySelections {
    pub(super) assumed: BTreeSet<(BodyId, AppearanceId)>,
    pub(super) several: BTreeSet<BodyId>,
    pub(super) assigned: BTreeSet<(BodyId, String)>,
    pub(super) absent: BTreeSet<BodyId>,
}

impl BodySelections {
    pub(super) fn select<'a>(
        &mut self,
        body: &BodyId,
        selection: Selection<'a>,
    ) -> Option<&'a Appearance> {
        match selection {
            Selection::Absent | Selection::One(_) => {}
            Selection::Assumed(appearance) => {
                self.assumed.insert((body.clone(), appearance.id.clone()));
            }
            Selection::Several => {
                self.several.insert(body.clone());
            }
        }
        selection.appearance()
    }
}

#[cfg(test)]
mod tests;
