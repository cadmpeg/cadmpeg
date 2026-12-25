// SPDX-License-Identifier: Apache-2.0
//! The stored form of an `App::PropertyEnumeration`: the index of the selected
//! entry, and the entries where the file states a list of its own.

use std::fmt;

use roxmltree::Node;

/// A stored enumeration.
pub(crate) struct Enumeration<'a> {
    /// The index of the selected entry.
    pub(crate) index: usize,
    /// The selected entry of the stored list, where the file stores a list that
    /// has the index.
    pub(crate) label: Option<&'a str>,
}

/// What is wrong with a stored enumeration.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum EnumerationFault {
    Root,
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
}

impl fmt::Display for EnumerationFault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Root => "has no Property root",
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
        })
    }
}

/// The enumeration that the `Property` element `root` stores: one `Integer`,
/// then the `CustomEnumList` that its `CustomEnum` marker announces.
pub(crate) fn read<'a>(root: Node<'a, '_>) -> Result<Enumeration<'a>, EnumerationFault> {
    if !root.has_tag_name("Property") {
        return Err(EnumerationFault::Root);
    }
    let elements = |node: Node<'a, '_>| node.children().filter(Node::is_element);
    let mut values = elements(root);
    let integer = values
        .next()
        .filter(|value| value.has_tag_name("Integer"))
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
    let index = integer
        .attribute("value")
        .ok_or(EnumerationFault::NoIndex)?
        .parse()
        .map_err(|_| EnumerationFault::Index)?;
    let Some(list) = list else {
        return Ok(Enumeration { index, label: None });
    };
    let count = list
        .attribute("count")
        .ok_or(EnumerationFault::NoCount)?
        .parse()
        .map_err(|_| EnumerationFault::Count)?;
    let found = elements(list).count();
    if found != count || elements(list).any(|entry| !entry.has_tag_name("Enum")) {
        return Err(EnumerationFault::Entries { count, found });
    }
    let mut label = None;
    for (position, entry) in elements(list).enumerate() {
        if elements(entry).next().is_some() {
            return Err(EnumerationFault::NestedEntry);
        }
        let text = entry.attribute("value").ok_or(EnumerationFault::Entry)?;
        if position == index {
            label = Some(text);
        }
    }
    Ok(Enumeration { index, label })
}
