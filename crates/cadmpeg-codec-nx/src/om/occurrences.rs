// SPDX-License-Identifier: Apache-2.0
//! What the section of the occurrences states about the components of an
//! assembly and about the part family of a part (`siemens_nx.md` §7.1).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

use super::field_forms::{read_text, Link};
use super::model_objects::{read_saves, ExtLink};
use super::number_token::{read_number, read_short};
use super::object_fields::{target, Fields, Objects, Section};
use super::section_frame::FramedSection;
use super::TypeDefinition;

const MAIN_CLASS: &str = "UGS::OCC_part";
const INSTANCE_CLASS: &str = "UGS::OCC::BasicInstance";
const OCCURRENCE_CLASS: &str = "UGS::OCC_part_occurrence";
const MEMBER_CLASS: &str = "UGS::PART_family_instance";
/// The type 63, the subtype 1, the state 3, and a zero.
const OCCURRENCE_HEAD: [u8; 4] = [0x40, 0x02, 0x04, 0x01];

/// An instance of this part that an occurrence shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Component {
    /// The bytes of the instance object in the file.
    pub(crate) instance: Range<u64>,
    pub(crate) suppressed: bool,
    /// The instances below this one that this part suppresses. Each path
    /// starts below this instance, and its steps name objects of other files.
    pub(crate) suppressed_below: Vec<Vec<ExtLink>>,
}

/// Whether the part was made from a part family.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FamilyState {
    None,
    /// The `UGS::PART_family` of the family part.
    Member(ExtLink),
    Unread,
}

/// What the section states.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Occurrences {
    /// In the order of their instances in the file.
    pub(crate) components: Vec<Component>,
    pub(crate) family: FamilyState,
    /// The number of occurrences whose state does not read.
    pub(crate) unread: usize,
    /// The number of occurrences below the components with a change or a
    /// suppression whose override does not read.
    pub(crate) unread_overrides: usize,
    /// Whether the chain of the occurrences reads to its end.
    pub(crate) complete: bool,
}

fn declares(classes: &[TypeDefinition<'_>], name: &str) -> bool {
    classes.iter().any(|class| class.name == name)
}

/// Whether a section with these classes holds the occurrences of a part.
pub(crate) fn declares_occurrences(classes: &[TypeDefinition<'_>]) -> bool {
    declares(classes, MAIN_CLASS)
}

/// Reads the section of the occurrences, whose objects can be missing.
pub(crate) fn occurrences(
    framed: Option<&FramedSection<'_>>,
    classes: &[TypeDefinition<'_>],
) -> Occurrences {
    let section = framed.map(|framed| Section {
        objects: Objects::Framed(framed),
        classes,
    });
    let mut stated = Occurrences {
        components: Vec::new(),
        family: FamilyState::None,
        unread: 0,
        unread_overrides: 0,
        complete: !declares(classes, OCCURRENCE_CLASS),
    };
    let family = section
        .as_ref()
        .zip(framed)
        .and_then(|(section, framed)| family_state(section, framed));
    stated.family = match family {
        Some(family) => family,
        None if declares(classes, MEMBER_CLASS) => FamilyState::Unread,
        None => FamilyState::None,
    };
    let first = section.as_ref().and_then(first_occurrence);
    if let Some(((section, framed), first)) = section.as_ref().zip(framed).zip(first) {
        let shown;
        (shown, stated.unread, stated.complete) = occurrence_chain(section, first);
        (stated.components, stated.unread_overrides) = components(section, framed, &shown);
    }
    stated
}

/// The main object up to its link to the first occurrence.
fn first_occurrence(section: &Section<'_>) -> Option<Link> {
    let mut fields = section.main_record()?;
    fields.read(read_saves)?;
    fields.link()?;
    fields.link()
}

/// The link of the main object to a family instance, and what it leads to.
/// `None` for a main object of another form.
fn family_state(section: &Section<'_>, framed: &FramedSection<'_>) -> Option<FamilyState> {
    const EMPTY: u8 = 0;
    let mut fields = section.main_record()?;
    fields.read(read_saves)?;
    // The links in front of each of four empty lists, and the one behind them.
    for links in [2, 2, 0, 0, 1] {
        for _ in 0..links {
            fields.link()?;
        }
        if links != 1 {
            (fields.byte()? == EMPTY).then_some(())?;
        }
    }
    Some(match fields.link()? {
        Link::Null => FamilyState::None,
        link => family(section, framed, link).map_or(FamilyState::Unread, FamilyState::Member),
    })
}

fn family(section: &Section<'_>, framed: &FramedSection<'_>, link: Link) -> Option<ExtLink> {
    let mut fields = section.record(target(link)?)?;
    // The meaning of the two numbers and of the second row is not known.
    for _ in 0..2 {
        fields.read(read_number)?;
    }
    let (Link::Row(family), Link::Row(other)) = (fields.link()?, fields.link()?) else {
        return None;
    };
    framed.row(other)?;
    fields.at_end().then_some(())?;
    framed.row(family)
}

/// The fields of an occurrence that this reader uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Occurrence {
    parent: Link,
    instance: Link,
    change: Link,
    suppressed: bool,
}

/// The occurrences that read, by their places, the number of those that do
/// not, and whether the last of them ends the chain.
fn occurrence_chain(
    section: &Section<'_>,
    first: Link,
) -> (BTreeMap<usize, Occurrence>, usize, bool) {
    let mut shown = BTreeMap::new();
    let mut unread = BTreeSet::new();
    let mut next = first;
    loop {
        let index = match next {
            Link::Record(index) => index,
            Link::Null => return (shown, unread.len(), true),
            Link::Row(_) => return (shown, unread.len(), false),
        };
        if shown.contains_key(&index) || unread.contains(&index) {
            return (shown, unread.len(), false);
        }
        let Some((fields, link)) = section.record(index).and_then(|mut fields| {
            fields.read(read_saves)?;
            let link = fields.link()?;
            Some((fields, link))
        }) else {
            return (shown, unread.len(), false);
        };
        match occurrence(fields) {
            Some(occurrence) => {
                shown.insert(index, occurrence);
            }
            None => {
                unread.insert(index);
            }
        }
        next = link;
    }
}

/// Reads an occurrence from behind its link to the next one.
fn occurrence(mut fields: Fields<'_>) -> Option<Occurrence> {
    fields.go_to(&OCCURRENCE_HEAD)?;
    for _ in 0..4 {
        fields.read(read_short)?;
    }
    fields.read(read_number)?;
    for _ in 0..2 {
        fields.read(read_short)?;
    }
    fields.scalars::<16>()?;
    // The first occurrence below, the next one beside, and an empty list.
    fields.link()?;
    fields.link()?;
    (fields.byte()? == 0).then_some(())?;
    fields.link()?;
    let parent = fields.link()?;
    if fields.holds_object()? {
        (fields.class()? == INSTANCE_CLASS).then_some(())?;
        fields.read(read_number)?;
    }
    for _ in 0..2 {
        fields.link()?;
    }
    fields.read(read_text)?;
    // One form of the class has one link more.
    super::unique_candidate([0, 1].into_iter().filter_map(|more| {
        let mut fields = fields.clone();
        for _ in 0..more {
            fields.link()?;
        }
        let instance = fields.link()?;
        for _ in 0..2 {
            fields.link()?;
        }
        fields.read(read_number)?;
        let change = fields.link()?;
        fields.read(read_short)?;
        let suppressed = match [fields.byte()?, fields.byte()?] {
            [0, 0] => false,
            [1, 1] => true,
            _ => return None,
        };
        fields.at_end().then_some(Occurrence {
            parent,
            instance,
            change,
            suppressed,
        })
    }))
}

/// The instances of the part with their states, and the number of changes of
/// instances below them that do not read.
fn components(
    section: &Section<'_>,
    framed: &FramedSection<'_>,
    shown: &BTreeMap<usize, Occurrence>,
) -> (Vec<Component>, usize) {
    let is_root = |place: &usize| {
        let occurrence = shown.get(place);
        occurrence.is_some_and(|occurrence| occurrence.parent == Link::Null)
    };
    let mut states = BTreeMap::<usize, Option<bool>>::new();
    for occurrence in shown.values() {
        let below_root = target(occurrence.parent).is_some_and(|parent| is_root(&parent));
        if let (true, Link::Record(instance)) = (below_root, occurrence.instance) {
            cadmpeg_core::collections::insert_consistent(
                &mut states,
                instance,
                occurrence.suppressed,
            );
        }
    }
    let changed = shown
        .iter()
        .filter(|(_, occurrence)| {
            let nested = matches!(occurrence.instance, Link::Row(_));
            occurrence.change != Link::Null || (nested && occurrence.suppressed)
        })
        .collect::<Vec<_>>();
    let mut below = BTreeMap::<usize, Vec<Vec<ExtLink>>>::new();
    // An override leads to one occurrence.
    let mut read = BTreeSet::new();
    for (place, occurrence) in &changed {
        let path = target(occurrence.change)
            .filter(|change| occurrence.suppressed && read.insert(*change))
            .and_then(|change| changed_instance(section, change))
            .and_then(|path| path_below(framed, shown, **place, &path));
        if let Some((instance, path)) = path {
            below.entry(instance).or_default().push(path);
        }
    }
    let components = states
        .into_iter()
        .filter_map(|(instance, suppressed)| {
            let (bytes, start) = section.objects.object(instance)?;
            let end = super::checked_relocate(start, bytes.len())?;
            Some(Component {
                instance: start..end,
                suppressed: suppressed?,
                suppressed_below: below.remove(&instance).unwrap_or_default(),
            })
        })
        .collect::<Vec<_>>();
    let placed = components.iter().map(|found| found.suppressed_below.len());
    let unread = changed.len().checked_sub(placed.sum());
    (components, unread.unwrap_or_default())
}

/// The instances that lead to the one that an override changes, the innermost
/// first.
fn changed_instance(section: &Section<'_>, change: usize) -> Option<Vec<Link>> {
    let mut fields = section.record(change)?;
    fields.read(read_saves)?;
    for _ in 0..2 {
        fields.scalars::<16>()?;
    }
    fields.list(Fields::link)
}

/// Goes up from the occurrence `place` along `path`. Gives the instance of
/// this part at the top, and the steps below it, the outermost first.
fn path_below(
    framed: &FramedSection<'_>,
    shown: &BTreeMap<usize, Occurrence>,
    place: usize,
    path: &[Link],
) -> Option<(usize, Vec<ExtLink>)> {
    let (top, below) = path.split_last()?;
    let mut steps = Vec::new();
    let mut at = shown.get(&place)?;
    for link in below {
        (at.instance == *link).then_some(())?;
        let Link::Row(row) = *link else {
            return None;
        };
        steps.push(framed.row(row)?);
        at = shown.get(&target(at.parent)?)?;
    }
    (at.instance == *top && !steps.is_empty()).then_some(())?;
    let root = shown.get(&target(at.parent)?)?;
    (root.parent == Link::Null).then_some(())?;
    steps.reverse();
    Some((target(*top)?, steps))
}

#[cfg(test)]
mod tests;
