// SPDX-License-Identifier: Apache-2.0
//! The stored form of an `App::PropertyEnumeration`: the index of the selected
//! entry, and the entries where the file states a list of its own.

use crate::property_type::INTEGER_TAG;
use std::fmt;

use roxmltree::Node;

use crate::native::{stored_index, stored_property, PropertyRecord, ValueRecord};

/// The selection of a property that [`check`] admitted.
#[derive(Clone, Copy)]
pub(crate) struct Enumeration<'a> {
    /// `None` where `FreeCAD` states that nothing is selected.
    pub(crate) index: Option<usize>,
    signed: Option<i64>,
    /// The raw `Integer/@value` text, retained for signed and literal selection readers.
    raw: Option<&'a str>,
    entries: Option<&'a [ValueRecord]>,
}

impl<'a> Enumeration<'a> {
    pub(crate) fn of(property: &'a PropertyRecord) -> Option<Self> {
        if property.type_name != "App::PropertyEnumeration" {
            return None;
        }
        let (selected, list) = property.values().split_first()?;
        let raw = selected.attributes.get("value").map(String::as_str);
        let signed = raw.and_then(stored_index);
        Some(Self {
            index: signed.and_then(|index| usize::try_from(index).ok()),
            signed,
            raw,
            entries: list.split_first().map(|(_, entries)| entries),
        })
    }

    pub(crate) fn named(properties: &[&'a PropertyRecord], name: &str) -> Option<Self> {
        Self::of(stored_property(properties, name)?)
    }

    /// The raw `Integer/@value` text of the selected entry.
    pub(crate) fn raw_index(self) -> Option<&'a str> {
        self.raw
    }

    /// The signed integer index of the selected entry.
    pub(crate) fn signed_index(&self) -> Option<i64> {
        self.signed
    }

    /// Whether the file states the entries, so that a built-in list does not apply.
    pub(crate) fn has_own_entries(&self) -> bool {
        self.entries.is_some()
    }

    /// The entries that the file states.
    pub(crate) fn labels(&self) -> impl Iterator<Item = &'a str> {
        self.entries
            .unwrap_or_default()
            .iter()
            .filter_map(|entry| entry.attributes.get("value").map(String::as_str))
    }

    /// The selected entry of the list that the file states.
    pub(crate) fn label(&self) -> Option<&'a str> {
        let entry = self.entries?.get(self.index?)?;
        entry.attributes.get("value").map(String::as_str)
    }

    /// The selected entry, from the `built_in` list where the file states none.
    pub(crate) fn entry(&self, built_in: &[&'a str]) -> Option<&'a str> {
        if self.has_own_entries() {
            return self.label();
        }
        built_in.get(self.index?).copied()
    }

    /// The position in the `built_in` list of the selected entry.
    pub(crate) fn position(&self, built_in: &[&'a str]) -> Option<usize> {
        let entry = self.entry(built_in)?;
        built_in.iter().position(|known| *known == entry)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum EnumerationFault {
    Integer,
    NestedInteger,
    ExtraRoots,
    Marker,
    Carriers,
    NoIndex,
    Index,
    NoCount,
    Count,
    Entries { count: usize, found: usize },
    NestedEntry,
    Entry,
    Range { index: i64, count: usize },
}

impl fmt::Display for EnumerationFault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Integer => "requires one direct Integer value",
            Self::NestedInteger => "has nested Integer values",
            Self::ExtraRoots => "has extra direct value roots",
            Self::Marker => "has an invalid CustomEnum marker",
            Self::Carriers => "has inconsistent custom enumeration carriers",
            Self::NoIndex => "has no Integer value",
            Self::Index => "has an invalid Integer value",
            Self::NoCount => "CustomEnumList has no count",
            Self::Count => "CustomEnumList count is invalid",
            Self::Entries { count, found } => {
                return write!(
                    f,
                    "CustomEnumList count={count} but {found} direct Enum values were found"
                )
            }
            Self::NestedEntry => "has nested Enum values",
            Self::Entry => "Enum has no value",
            Self::Range { index, count } => {
                return write!(f, "selects entry {index} of a list of {count}")
            }
        })
    }
}

/// The grammar of the value of an enumeration property, and its index in range.
pub(crate) fn check(property: Node<'_, '_>) -> Result<(), EnumerationFault> {
    let elements = |node| Node::children(&node).filter(Node::is_element);
    let mut values = elements(property);
    let integer = values
        .next()
        .filter(|value| value.has_tag_name(INTEGER_TAG))
        .ok_or(EnumerationFault::Integer)?;
    if elements(integer).next().is_some() {
        return Err(EnumerationFault::NestedInteger);
    }
    let list = values.next();
    if values.next().is_some() || list.is_some_and(|value| !value.has_tag_name("CustomEnumList")) {
        return Err(EnumerationFault::ExtraRoots);
    }
    let marked = match integer.attribute("CustomEnum") {
        None => false,
        Some("true") => true,
        Some(_) => return Err(EnumerationFault::Marker),
    };
    if marked != list.is_some() {
        return Err(EnumerationFault::Carriers);
    }
    let index = stored_index(
        integer
            .attribute("value")
            .ok_or(EnumerationFault::NoIndex)?,
    )
    .ok_or(EnumerationFault::Index)?;
    let Some(list) = list else {
        return Ok(());
    };
    let count = list
        .attribute("count")
        .ok_or(EnumerationFault::NoCount)?
        .parse::<usize>()
        .map_err(|_| EnumerationFault::Count)?;
    let found = elements(list).count();
    if found != count || elements(list).any(|entry| !entry.has_tag_name("Enum")) {
        return Err(EnumerationFault::Entries { count, found });
    }
    for entry in elements(list) {
        if elements(entry).next().is_some() {
            return Err(EnumerationFault::NestedEntry);
        }
        entry.attribute("value").ok_or(EnumerationFault::Entry)?;
    }
    if usize::try_from(index).is_ok_and(|index| index >= count) {
        return Err(EnumerationFault::Range { index, count });
    }
    Ok(())
}
