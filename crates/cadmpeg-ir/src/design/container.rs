// SPDX-License-Identifier: Apache-2.0
//! Containers: the ordered histories and unordered sets that hold features.
//!
//! Membership lives only in containers. Every feature and container is a
//! member of exactly one container or is a root of exactly one scope;
//! containers form a tree.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeSet;

use cadmpeg_derive::DeserializeName;
#[cfg(feature = "schema")]
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::construction::{kinds, Construction};
use super::ids::ContainerId;
use super::refs::{Member, Position};

/// A container of features: an ordered history that builds one cumulative
/// state, or an unordered set whose members each have their own result.
#[derive(Debug, Clone, PartialEq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(
    tag = "kind",
    content = "value",
    rename_all = "snake_case",
    deny_unknown_fields
)]
#[derive(cadmpeg_derive::OneZero)]
pub enum Container {
    /// An ordered container, which builds one cumulative state.
    Ordered {
        /// The container's identity.
        id: ContainerId,
        /// The user-visible name the source stores, `None` where the source
        /// stores none or the decoder reads none.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_name"
        )]
        name: Option<String>,
        /// What the ordered container is.
        kind: OrderedKind,
        /// The members, in order.
        members: Vec<Member>,
        /// Display groupings of contiguous runs of the members.
        folders: Vec<Folder>,
        /// How far the source builds the container. `None` where no stored
        /// fact the decoder read fixes it.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_rollback"
        )]
        rollback: Option<Rollback>,
        /// The placement the source applies to the whole of the container's
        /// result, as a construction whose components can be bound. `None`
        /// where the source has none.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_placement"
        )]
        placement: Option<Box<Construction<kinds::Frame>>>,
    },
    /// An unordered container, whose members each have their own result. It
    /// has no rollback and no order.
    Unordered {
        /// The container's identity.
        id: ContainerId,
        /// The user-visible name the source stores, `None` where the source
        /// stores none or the decoder reads none.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_name"
        )]
        name: Option<String>,
        /// What the unordered container is.
        kind: UnorderedKind,
        /// The members.
        #[serde(with = "cadmpeg_core::distinct_keys::set")]
        #[cfg_attr(feature = "schema", schemars(with = "BTreeSet<Member>"))]
        members: BTreeSet<Member>,
    },
    /// A container whose kind, order, and state are not stated, and which
    /// holds at least these members.
    Unstated {
        /// The container's identity.
        id: ContainerId,
        /// The members the document states.
        #[serde(with = "cadmpeg_core::distinct_keys::set")]
        #[cfg_attr(feature = "schema", schemars(with = "BTreeSet<Member>"))]
        members: BTreeSet<Member>,
    },
}

arena_record!(Container, DesignContainer, id());

impl Container {
    /// The container's identity.
    #[must_use]
    pub const fn id(&self) -> &ContainerId {
        match self {
            Self::Ordered { id, .. } | Self::Unordered { id, .. } | Self::Unstated { id, .. } => id,
        }
    }

    /// The container's members: in order for an ordered container.
    #[must_use]
    pub fn members(&self) -> Vec<&Member> {
        match self {
            Self::Ordered { members, .. } => members.iter().collect(),
            Self::Unordered { members, .. } | Self::Unstated { members, .. } => {
                members.iter().collect()
            }
        }
    }

    /// Whether the container states a placement, so that the coordinates of
    /// its members are not those of the containers around it.
    #[must_use]
    pub const fn is_placed(&self) -> bool {
        matches!(
            self,
            Self::Ordered {
                placement: Some(_),
                ..
            }
        )
    }

    /// The members that the stated rollback of an ordered container builds.
    /// `None` for a container with no order, for an unstated rollback, and for
    /// a rollback that names no member.
    #[must_use]
    pub fn built(&self) -> Option<&[Member]> {
        match self {
            Self::Ordered {
                members,
                rollback: Some(rollback),
                ..
            } => rollback.built(members),
            _ => None,
        }
    }

    /// The position at the rollback of an ordered container (§5.3), where
    /// [`Self::built`] states its members.
    #[must_use]
    pub fn rollback_position(&self) -> Option<Position> {
        Some(Position::after_members(self.id(), self.built()?))
    }
}

/// What an ordered container is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, DeserializeName)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
#[derive(cadmpeg_derive::OneZero)]
pub enum OrderedKind {
    /// A history of any number of bodies.
    Timeline,
    /// An ordered container whose solid features build one body and act on
    /// it (a `FreeCAD` `PartDesign` body, a CATIA body).
    Body,
    /// A CATIA ordered geometrical set: wireframe and surface features in
    /// order, each result a body of its own.
    GeometricalSet,
}

/// What an unordered container is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, DeserializeName)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
#[derive(cadmpeg_derive::OneZero)]
pub enum UnorderedKind {
    /// A CATIA geometrical set.
    GeometricalSet,
    /// A group of independent members.
    Group,
}

/// A display grouping of a contiguous run of an ordered container's members,
/// `first` to `last` by index. It scopes no state, has no position, and has
/// no rollback. Folders of one container nest or are disjoint.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, cadmpeg_derive::New)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::OneZero)]
pub struct Folder {
    /// The folder's name.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_name"
    )]
    pub name: Option<String>,
    /// The index of the first member of the run.
    pub first: u32,
    /// The index of the last member of the run.
    pub last: u32,
}

impl Folder {
    /// Whether the two runs share a member and neither holds the other.
    #[must_use]
    pub fn crosses(&self, other: &Self) -> bool {
        let overlap = self.first <= other.last && other.first <= self.last;
        let self_holds = self.first <= other.first && other.last <= self.last;
        let other_holds = other.first <= self.first && self.last <= other.last;
        overlap && !self_holds && !other_holds
    }

    /// The folder after its container's members move or leave. `new_index`
    /// gives the new index of a member, or `None` for a member that leaves.
    #[must_use]
    pub fn remap(&self, new_index: impl Fn(u32) -> Option<u32>) -> Remapped {
        let mut held = 0_u64;
        let mut run = None;
        for index in (self.first..=self.last).filter_map(new_index) {
            if let Some(next) = held.checked_add(1_u64) {
                held = next;
            }
            run = Some(run.map_or((index, index), |(first, last): (u32, u32)| {
                (first.min(index), last.max(index))
            }));
        }
        match run {
            None => Remapped::Empty,
            Some((first, last))
                if last
                    .checked_sub(first)
                    .and_then(|span| u64::from(span).checked_add(1_u64))
                    == Some(held) =>
            {
                Remapped::Run(Self {
                    name: self.name.clone(),
                    first,
                    last,
                })
            }
            Some(_) => Remapped::Split,
        }
    }

    /// Moves the run for a member inserted at index `at` of the container: a
    /// run that holds the index grows, and a later run moves.
    pub fn insert_member(&mut self, at: usize) {
        let moved = |index: u32| {
            let mut out = index;
            if let Some(next) = u32::try_from(at)
                .ok()
                .filter(|&at| at <= index)
                .and_then(|_| index.checked_add(1_u32))
            {
                out = next;
            }
            out
        };
        self.first = moved(self.first);
        self.last = moved(self.last);
    }

    /// Moves the run for the member removed at index `at` of the container,
    /// and reports whether it still holds a member.
    pub(crate) fn remove_member(&mut self, at: u32) -> bool {
        if self.first > at {
            if let Some(prev) = self.first.checked_sub(1_u32) {
                self.first = prev;
            }
            if let Some(prev) = self.last.checked_sub(1_u32) {
                self.last = prev;
            }
            true
        } else if self.last >= at {
            if self.first == self.last {
                return false;
            }
            if let Some(prev) = self.last.checked_sub(1_u32) {
                self.last = prev;
            }
            true
        } else {
            true
        }
    }

    /// `folders` after the members that do not stay leave their container,
    /// and the names of the folders that lose every member. `stays` states for
    /// each member in order whether it stays.
    #[must_use]
    pub fn keep_members<'a>(
        folders: impl IntoIterator<Item = &'a Self>,
        stays: impl IntoIterator<Item = bool>,
    ) -> (Vec<Self>, Vec<String>) {
        let mut next = 0_u32;
        let positions = stays
            .into_iter()
            .map(|stays| {
                stays.then(|| {
                    let position = next;
                    if let Some(after) = next.checked_add(1_u32) {
                        next = after;
                    }
                    position
                })
            })
            .collect::<Vec<_>>();
        let mut kept = Vec::new();
        let mut emptied = Vec::new();
        for folder in folders {
            match folder.remap(|index| *positions.get(usize::try_from(index).ok()?)?) {
                Remapped::Run(folder) => kept.push(folder),
                Remapped::Split | Remapped::Empty => {
                    emptied.push(folder.name.clone().unwrap_or_default());
                }
            }
        }
        (kept, emptied)
    }
}

/// What a folder holds after its container's members move or leave.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Remapped {
    /// The members that stay form this run.
    Run(Folder),
    /// The members that stay form no run.
    Split,
    /// No member stays.
    Empty,
}

/// An ordered container's rollback position.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(
    tag = "kind",
    content = "value",
    rename_all = "snake_case",
    deny_unknown_fields
)]
#[derive(cadmpeg_derive::OneZero)]
pub enum Rollback {
    /// After the last member.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    End,
    /// Before a member of the container.
    Before(Member),
}

impl Rollback {
    /// The rollback of the ordered container `id` whose first `built` members
    /// the source builds, and the position of the state there (§5.3). `None`
    /// for `built` is a source rollback that is not read: the container states
    /// none, and its state is after the container.
    #[must_use]
    pub fn built_through(
        id: &ContainerId,
        members: &[Member],
        built: Option<usize>,
    ) -> (Option<Self>, Position) {
        let Some(built) = built else {
            return (None, Position::After(Member::Container(id.clone())));
        };
        let (before, after) = members.split_at(built.min(members.len()));
        let rollback = after
            .first()
            .map_or(Self::End, |next| Self::Before(next.clone()));
        (Some(rollback), Position::after_members(id, before))
    }

    /// The members that the source builds, of the `members` of the rollback's
    /// container. `None` where the rollback names none of them.
    #[must_use]
    pub fn built<'a>(&self, members: &'a [Member]) -> Option<&'a [Member]> {
        match self {
            Self::End => Some(members),
            Self::Before(next) => {
                let end = members.iter().position(|member| member == next)?;
                Some(&members[..end])
            }
        }
    }
}

cadmpeg_core::named_optional_field!(deserialize_name<T>, T, "name");
cadmpeg_core::named_optional_field!(deserialize_placement<T>, T, "placement");
cadmpeg_core::named_optional_field!(deserialize_rollback<T>, T, "rollback");

#[cfg(test)]
mod tests;
