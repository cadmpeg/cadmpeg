// SPDX-License-Identifier: Apache-2.0
//! The classes of the entries that the root of an assembly lists.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;
use std::ops::Range;

use super::text::Tag;

/// The classes of an entry that is a component.
const COMPONENT_CLASSES: [&str; 2] = ["moReference_c", "moReferencePattern_c"];
/// The classes of an entry that is a folder.
const FOLDER_CLASSES: [&str; 3] = [
    "moFtrFolder_c",
    "moMateReferenceGroupFolder_c",
    "moPosGroupFolder_c",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Kind {
    Component,
    Folder,
    /// The class has no established reading, or its number does not tell which
    /// one it is.
    Unknown,
}

/// The class tag that opens an entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Opener {
    Declaration(Kind),
    Number(u32),
}

impl Opener {
    pub(super) fn of(tag: Tag<'_>) -> Option<Self> {
        match tag {
            Tag::Declaration(name) if COMPONENT_CLASSES.contains(&name) => {
                Some(Self::Declaration(Kind::Component))
            }
            Tag::Declaration(name) if FOLDER_CLASSES.contains(&name) => {
                Some(Self::Declaration(Kind::Folder))
            }
            Tag::Declaration(_) => Some(Self::Declaration(Kind::Unknown)),
            Tag::Class(number) => Some(Self::Number(number)),
            Tag::Object(_) => None,
        }
    }
}

/// An entry by its class tag: how many classes the entries up to it declare,
/// and whether it has the parts of a placed component.
#[derive(Debug, Clone, Copy)]
pub(super) struct Opened {
    opener: Opener,
    declared: usize,
    placed: bool,
}

/// The classes that the entries declare, in their order, and the number of
/// each one that is known. The stream numbers its classes in that order (§2.2).
#[derive(Default)]
pub(super) struct Classes {
    declared: Vec<Kind>,
    /// The places of the classes of each kind, in their order.
    places: BTreeMap<Kind, Vec<usize>>,
    numbers: BTreeMap<u32, usize>,
}

impl Classes {
    /// Records the class tag of the next entry. An entry that is placed has a
    /// component class, which gives the number of the class when only one of
    /// them is possible.
    pub(super) fn opened(&mut self, opener: Opener, placed: bool) -> Opened {
        match opener {
            Opener::Declaration(kind) => {
                self.places
                    .entry(kind)
                    .or_default()
                    .push(self.declared.len());
                self.declared.push(kind);
            }
            Opener::Number(number) if placed && !self.numbers.contains_key(&number) => {
                let possible = self.possible(number, self.declared.len());
                if let [place] = *self.of_kind(Kind::Component, &possible) {
                    self.numbers.insert(number, place);
                }
            }
            Opener::Number(_) => {}
        }
        Opened {
            opener,
            declared: self.declared.len(),
            placed,
        }
    }

    /// The places of the first `declared` classes that can have `number`.
    fn possible(&self, number: u32, declared: usize) -> Range<usize> {
        let after = self
            .numbers
            .range(..number)
            .next_back()
            .map_or(0, |(_, place)| place.checked_add(1).unwrap_or(declared));
        let before = self
            .numbers
            .range(number..)
            .next()
            .map_or(declared, |(_, place)| *place);
        after..before.min(declared)
    }

    /// The places in `range` that have a class of `kind`.
    fn of_kind(&self, kind: Kind, range: &Range<usize>) -> &[usize] {
        let places = self.places.get(&kind).map_or(&[][..], Vec::as_slice);
        let start = places.partition_point(|place| *place < range.start);
        let end = places.partition_point(|place| *place < range.end);
        places.get(start..end).unwrap_or_default()
    }

    pub(super) fn kind(&self, entry: Opened) -> Kind {
        let number = match entry.opener {
            Opener::Declaration(kind) => return kind,
            Opener::Number(number) => number,
        };
        if entry.placed {
            return Kind::Component;
        }
        if let Some(place) = self.numbers.get(&number) {
            return self.declared.get(*place).copied().unwrap_or(Kind::Unknown);
        }
        let possible = self.possible(number, entry.declared);
        self.declared
            .get(possible.start)
            .copied()
            .filter(|kind| self.of_kind(*kind, &possible).len() == possible.len())
            .filter(|_| !possible.is_empty())
            .unwrap_or(Kind::Unknown)
    }
}
