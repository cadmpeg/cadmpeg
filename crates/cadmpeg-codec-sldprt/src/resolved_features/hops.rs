// SPDX-License-Identifier: Apache-2.0
//! The identity hops of the reference vectors of a lane
//! (`docs/formats/sldprt.md` §2.3).
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use crate::sole::sole;
use crate::word::{class_tag_at, CLASS_TAG_BIT};
use cadmpeg_core::bytes::take_front;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::ops::Bound;

use cadmpeg_core::decode::{bounded_len, View};

use super::is_class_token;
use super::parameter_classes::{has_assignment, only_assignments, DECLARATION_PREFIX};
use super::selections::{component_vector_at, component_vector_markers};
use crate::layout::{identity_hop_body as body, identity_reference_header as header};
use crate::records::FeatureInputLane;

// resource-cap: MAX_HOP_GAP = N
const MAX_HOP_GAP: usize = 20;

const VECTOR_TRAILER: [u8; 4] = [0; 4];

/// The map index of the null object, which no class has (§2.2).
const NO_CLASS: u16 = 0;

/// The classes whose faces have the words of the hops of a tag, by tag.
type Joins = HashMap<u16, BTreeSet<&'static str>>;

/// The classes of a hop that wraps no other: the class, its code in a
/// `FACE_ID_2001` list (§5), and its own words.
const CLASSES: [(&str, u32); 20] = [
    ("moFromSktEntSurfIdRep_c", 74),
    ("moFromSktEnt3IntSurfIdRep_c", 83),
    ("moEndFaceSurfIdRep_c", 40),
    ("moEndFace3IntSurfIdRep_c", 81),
    ("moFilletSurfIdRep_c", 72),
    ("moSurfaceIdRep_c", 36),
    ("moWzdHoleSurfIdRep_c", code::WIZARD_HOLE),
    ("moSweepSideSurfIdRep_c", 46),
    ("moSimpleSurfIdRep_c", 77),
    ("moThinOffsetSurfIdRep_c", 78),
    ("moBendEndSurfIdRep_c", 39),
    ("moRadiateSurfIdRep_c", 44),
    ("moThinClosingSurfIdRep_c", 47),
    ("moUnBendSurfIdRep_c", 48),
    ("moDraftSurfIdRep_c", 70),
    ("moFaceBlendSurfIdRep_c", 71),
    ("moSideFace3IntSurfIdRep_c", 82),
    ("moMoldPartingGeomSurfIdRep_c", 86),
    ("moNetSideSurfIdRep_c", 100),
    ("moPenetratedFace3IntSurfIdRep_c", 101),
];

#[derive(Debug, Default)]
pub(crate) struct SelectionHops<'c> {
    pub(crate) hops: HashMap<u64, Vec<Vec<u32>>>,
    pub(crate) contradicted: Vec<u16>,
    /// The class of each hop tag that the face-list joins and the declaration
    /// order settle, by its map index (the tag with bit 15 clear). A
    /// contradicted tag is not listed.
    pub(crate) classes: HashMap<u16, &'c str>,
}

/// The classes of a hop that wraps the hop of a face it copies or offsets: the class, its code
/// in a `FACE_ID_2001` list (§5), and its own words, which stand before the wrapped hop there and
/// after it in a lane. A word that the lane leaves out is `0`.
const WRAPPING_CLASSES: [(&str, u32); 11] = [
    ("moDerivedSurfIdRep_c", code::DERIVED),
    ("moDerivedSurfIdRep2_c", code::DERIVED_2),
    ("moPLineSurfIdRep_c", code::SPLIT_LINE),
    ("moMirPatternSurfIdRep_c", code::MIRROR_PATTERN),
    ("moMirPatternSurfIdRep2_c", code::MIRROR_PATTERN_2),
    ("moIndirectSurfIdRep_c", code::INDIRECT),
    ("moLPatternSurfIdRep_c", code::LINEAR_PATTERN),
    ("moCirPatternSurfIdRep_c", code::CIRCULAR_PATTERN),
    ("moCirPatternSurfIdRep2_c", code::CIRCULAR_PATTERN_2),
    ("moShellSurfIdRep_c", code::SHELL),
    ("moCopySurfIdRep_c", code::COPY),
];

pub(crate) mod code {
    pub(crate) const WIZARD_HOLE: u32 = 49;
    pub(crate) const CIRCULAR_PATTERN: u32 = 52;
    pub(crate) const COPY: u32 = 53;
    pub(crate) const DERIVED: u32 = 55;
    pub(crate) const INDIRECT: u32 = 56;
    pub(crate) const LINEAR_PATTERN: u32 = 57;
    pub(crate) const MIRROR_PATTERN: u32 = 59;
    pub(crate) const SPLIT_LINE: u32 = 62;
    pub(crate) const SHELL: u32 = 65;
    pub(crate) const DERIVED_2: u32 = 109;
    pub(crate) const CIRCULAR_PATTERN_2: u32 = 124;
    pub(crate) const MIRROR_PATTERN_2: u32 = 132;
}

/// The code of `class` in a `FACE_ID_2001` list, for a class that wraps no other hop.
pub(super) fn simple_class_code(class: &str) -> Option<u32> {
    let mut classes = CLASSES.iter();
    classes
        .find(|(name, _)| *name == class)
        .map(|(_, code)| *code)
}

pub(crate) fn listed_class(class: &str) -> bool {
    WRAPPING_CLASSES.iter().any(|(name, _)| *name == class)
}

pub(crate) fn wrapper_words(code: u32) -> Option<usize> {
    let mut classes = WRAPPING_CLASSES.iter();
    classes
        .find(|(_, known)| *known == code)
        .and_then(|(name, _)| crate::word::wrapper_identity_words(name).map(|(_, list)| list))
}

/// A `FACE_ID_2001` list of a wrapping class.
pub(crate) struct Wrapped<'a> {
    pub(crate) code: u32,
    pub(crate) producer: u32,
    pub(crate) words: &'a [u32],
    pub(crate) inner: &'a [u32],
}

/// The parts of `list`, whose first hop is of a wrapping class.
pub(crate) fn split_wrapped(list: &[u32]) -> Option<Wrapped<'_>> {
    let &[code, producer, _, 0, ref fields @ ..] = list else {
        return None;
    };
    let (words, inner) = fields.split_at_checked(wrapper_words(code)?)?;
    Some(Wrapped {
        code,
        producer,
        words,
        inner,
    })
}

pub(crate) fn circular_instance(code: u32, words: &[u32]) -> Option<i32> {
    match (code, words) {
        (code::CIRCULAR_PATTERN, &[first]) | (code::CIRCULAR_PATTERN_2, &[first, 0]) => {
            i32::try_from(first).ok()
        }
        (code::CIRCULAR_PATTERN_2, &[0, second]) => {
            i32::try_from(second).ok().and_then(i32::checked_neg)
        }
        _ => None,
    }
}

pub(crate) fn wrapper_list(
    class: &str,
    producer: u32,
    timestamp: u32,
    words: &[u32],
    inner: &[u32],
) -> Option<Vec<u32>> {
    let &(_, code) = WRAPPING_CLASSES.iter().find(|(name, _)| *name == class)?;
    let (_, own) = crate::word::wrapper_identity_words(class)?;
    let written = words.len().min(own);
    if words
        .get(written..)
        .is_none_or(|tail| tail.iter().any(|word| *word != 0))
    {
        return None;
    }
    let mut list = vec![code, producer, timestamp, 0];
    list.extend_from_slice(words.get(..written)?);
    let total = list.len().checked_add(own.checked_sub(written)?)?;
    while list.len() < total {
        list.push(0);
    }
    list.extend_from_slice(inner);
    Some(list)
}

/// The own words one identity class writes (`sldprt.md` §2.3).
pub(crate) fn own_words(class: &str) -> Option<usize> {
    CLASSES
        .iter()
        .any(|(name, _)| *name == class)
        .then(|| crate::word::identity_own_words(class))
        .flatten()
}

pub(crate) fn face_id_list(
    class: &str,
    producer: u32,
    timestamp: u32,
    own: &[u8],
) -> Option<Vec<u32>> {
    let &(_, code) = CLASSES.iter().find(|(name, _)| *name == class)?;
    let words = crate::word::identity_own_words(class)?;
    if own.len() != words.checked_mul(4)? {
        return None;
    }
    let mut list = vec![code, producer, timestamp, 0];
    for index in 0..words {
        list.push(View::u32_le_at(own, index.checked_mul(4)?)?);
    }
    Some(list)
}

#[cfg(test)]
pub(crate) fn selection_hops<'a>(
    lane: &'a FeatureInputLane,
    declared: impl Iterator<Item = &'a str>,
    faces: impl Iterator<Item = &'a [u32]>,
) -> SelectionHops<'a> {
    selection_hops_with(lane, declared, faces, &[])
}

pub(crate) fn selection_hops_with<'a>(
    lane: &'a FeatureInputLane,
    declared: impl Iterator<Item = &'a str>,
    faces: impl Iterator<Item = &'a [u32]>,
    extra_surface_offsets: &[u64],
) -> SelectionHops<'a> {
    let Some(vectors) = Vectors::new_with(lane, extra_surface_offsets) else {
        return SelectionHops::default();
    };
    let (mut classes, contradicted) = vectors.classes(declared, faces);
    let edges = lane.edge_selections.iter().filter_map(|edge| {
        let marker = usize::try_from(edge.offset).ok()?;
        Some((edge.offset, vectors.lists(marker, &classes)?))
    });
    let faces = lane
        .surface_selections
        .iter()
        .map(|face| face.offset)
        .chain(extra_surface_offsets.iter().copied())
        .filter_map(|offset| {
            let marker = usize::try_from(offset).ok()?;
            vectors.count(marker)?;
            let (list, _) = vectors.list(entries(marker)?, &classes)?;
            Some((offset, vec![list]))
        });
    let hops = edges.chain(faces).collect();
    classes.retain(|tag, _| !contradicted.contains(tag));
    SelectionHops {
        hops,
        contradicted,
        classes,
    }
}

pub(crate) fn face_lists(values: &[i64]) -> Option<Vec<&[i64]>> {
    let lists = face_list_prefix(values);
    let read = lists.iter().map(|list| list.len()).sum::<usize>();
    (read == values.len()).then_some(lists)
}

pub(crate) fn face_list_prefix(mut values: &[i64]) -> Vec<&[i64]> {
    let mut lists = Vec::new();
    while let [code, _, _, 0, ..] = values {
        let Some(words) = CLASSES
            .iter()
            .find(|(_, class)| i64::from(*class) == *code)
            .and_then(|(name, _)| crate::word::identity_own_words(name))
        else {
            break;
        };
        let Some(len) = words.checked_add(4) else {
            break;
        };
        let Some(list) = take_front(&mut values, len) else {
            break;
        };
        lists.push(list);
    }
    lists
}

fn room(hops: &BTreeMap<usize, Hop<'_>>) -> HashMap<u16, usize> {
    let mut room = HashMap::<u16, usize>::new();
    for (&at, hop) in hops {
        let HopClass::Tag(tag) = hop.class else {
            continue;
        };
        let next = hops.range((Bound::Excluded(at), Bound::Unbounded)).next();
        if let Some((&next, _)) = next.filter(|&(&next, _)| next >= hop.own) {
            let Some(words) = next
                .checked_sub(hop.own)
                .and_then(|bytes| bytes.checked_div(4))
            else {
                continue;
            };
            room.entry(tag)
                .and_modify(|room| *room = (*room).min(words))
                .or_insert(words);
        }
    }
    room
}

fn offsets(lane: &FeatureInputLane) -> impl Iterator<Item = u64> + '_ {
    let edges = lane.edge_selections.iter().map(|edge| edge.offset);
    edges.chain(lane.surface_selections.iter().map(|surface| surface.offset))
}

#[derive(Clone, Copy)]
enum HopClass<'a> {
    Declared(&'a str),
    Tag(u16),
}

#[derive(Clone, Copy)]
struct Hop<'a> {
    class: HopClass<'a>,
    producer: u32,
    timestamp: u32,
    own: usize,
}

struct Vectors<'a> {
    lane: &'a FeatureInputLane,
    declarations: BTreeMap<usize, (&'a str, usize)>,
    record: u16,
}

impl<'a> Vectors<'a> {
    fn new_with(lane: &'a FeatureInputLane, extra_offsets: &[u64]) -> Option<Self> {
        let declarations = lane
            .classes
            .iter()
            .filter_map(|class| {
                let end = class
                    .offset
                    .checked_add(DECLARATION_PREFIX)?
                    .checked_add(u64::try_from(class.name.len()).ok()?)?;
                Some((
                    usize::try_from(class.offset).ok()?,
                    (class.name.as_str(), usize::try_from(end).ok()?),
                ))
            })
            .collect();
        let mut vectors = Self {
            lane,
            declarations,
            record: 0,
        };
        let records = offsets(lane)
            .chain(extra_offsets.iter().copied())
            .filter_map(|offset| {
                let entry = entries(usize::try_from(offset).ok()?)?;
                let (_, body) = vectors.opening(entry)?;
                vectors.u16_at(body.checked_add(body::RECORD_TAG)?)
            })
            .filter(|&tag| is_class_token(tag))
            .collect::<BTreeSet<_>>();
        let mut records = records.into_iter();
        if let Some(record) = records.next() {
            if records.next().is_some() {
                return None;
            }
            vectors.record = record;
        }
        Some(vectors)
    }

    fn u16_at(&self, at: usize) -> Option<u16> {
        View::u16_le_at(&self.lane.native_payload, at)
    }

    fn u32_at(&self, at: usize) -> Option<u32> {
        View::u32_le_at(&self.lane.native_payload, at)
    }

    fn opening(&self, at: usize) -> Option<(HopClass<'a>, usize)> {
        if let Some(&(name, end)) = self.declarations.get(&at) {
            return Some((HopClass::Declared(name), end));
        }
        let (index, end) = class_tag_at(&self.lane.native_payload, at)?;
        let index = u16::try_from(index)
            .ok()
            .filter(|&index| index != NO_CLASS)?;
        Some((HopClass::Tag(index), end))
    }

    fn hop(&self, at: usize) -> Option<Hop<'a>> {
        const INLINE_FR_DECLARATION: [u8; 12] = [
            0xff, 0xff, 0x01, 0x00, 0x06, 0x00, b'm', b'o', b'F', b'R', b'_', b'c',
        ];
        let (class, start) = self.opening(at)?;
        if self.u16_at(start.checked_add(body::ZERO)?)? != body::ZERO_VALUE {
            return None;
        }
        let tag_at = start.checked_add(body::RECORD_TAG)?;
        let shift = if tag_at
            .checked_add(INLINE_FR_DECLARATION.len())
            .and_then(|end| self.lane.native_payload.get(tag_at..end))
            == Some(INLINE_FR_DECLARATION.as_slice())
        {
            const { INLINE_FR_DECLARATION.len() - 2 }
        } else if self.record != 0 && self.u16_at(tag_at)? == self.record {
            0
        } else {
            return None;
        };
        let document = self.u16_at(start.checked_add(body::DOCUMENT.checked_add(shift)?)?)?;
        if document & CLASS_TAG_BIT != 0 {
            return None;
        }
        Some(Hop {
            class,
            producer: self.u32_at(start.checked_add(body::PRODUCER.checked_add(shift)?)?)?,
            timestamp: self.u32_at(start.checked_add(body::TIMESTAMP.checked_add(shift)?)?)?,
            own: start.checked_add(body::LEN.checked_add(shift)?)?,
        })
    }

    fn count(&self, marker: usize) -> Option<usize> {
        let payload = &self.lane.native_payload;
        let (count, _) = component_vector_at(payload, marker)?;
        bounded_len(
            u64::try_from(count).ok()?,
            body::LEN,
            payload.len().checked_sub(entries(marker)?)?,
        )
    }

    fn hops(&self) -> BTreeMap<usize, Hop<'a>> {
        let mut hops = BTreeMap::new();
        for marker in
            component_vector_markers(&self.lane.native_payload, 0..self.lane.native_payload.len())
        {
            let mut next = entries(marker);
            for _ in 0..self.count(marker).unwrap_or(0) {
                let Some((at, hop)) = next.and_then(|at| Some((at, self.hop(at)?))) else {
                    break;
                };
                hops.insert(at, hop);
                next = (0..=MAX_HOP_GAP)
                    .step_by(2)
                    .filter_map(|gap| hop.own.checked_add(gap))
                    .find(|&at| self.hop(at).is_some());
            }
        }
        hops
    }

    /// The class of each hop tag. Map indices rise in declaration order
    /// (§2.2), so the tags, ascending, are given declared identity classes in
    /// order, each declared before the tag's first use, and a tag that a join
    /// with a face names takes that class. A tag to which every such
    /// assignment gives one class has that class; any other has the class of
    /// its join, where it has one. Where several tags join only the same class,
    /// the join is that of the one tag to which an assignment can give it. Each
    /// such class is judged without the others, and all of these joins drop
    /// where no assignment holds them together. If no assignment exists, only
    /// singleton joins constrain the declaration-order assignment.
    fn classes<'c>(
        &self,
        declared: impl Iterator<Item = &'c str>,
        faces: impl Iterator<Item = &'c [u32]>,
    ) -> (HashMap<u16, &'c str>, Vec<u16>)
    where
        'a: 'c,
    {
        let hops = self.hops();
        let mut first_use = BTreeMap::<u16, usize>::new();
        for (&at, hop) in &hops {
            if let HopClass::Tag(tag) = hop.class {
                first_use.entry(tag).or_insert(at);
            }
        }
        let tokens = first_use.into_iter().collect::<Vec<_>>();
        let mut seen = BTreeSet::new();
        let declarations = declared
            .map(|name| (None, name))
            .chain(
                self.declarations
                    .iter()
                    .map(|(&at, &(name, _))| (Some(at), name)),
            )
            .filter(|(_, name)| crate::word::is_id_rep_class(name))
            .filter(|(_, name)| seen.insert(*name))
            .collect::<Vec<_>>();
        let (mut joined, contested) = self.joined(&hops, faces);
        let fits = |joined: &Joins, token: usize, declaration: usize, singleton: bool| {
            let (Some(&(tag, first_use)), Some(&(at, name))) =
                (tokens.get(token), declarations.get(declaration))
            else {
                return false;
            };
            at.is_none_or(|at| at < first_use)
                && joined
                    .get(&tag)
                    .is_none_or(|joined| (singleton && joined.len() != 1) || joined.contains(name))
        };
        let assigned = |joined: &Joins| {
            has_assignment(tokens.len(), declarations.len(), |t, d| {
                fits(joined, t, d, false)
            })
        };
        let mut settled = joined.clone();
        for (name, tags) in contested {
            let possible = tags.into_iter().filter(|&tag| {
                let mut held = joined.clone();
                held.insert(tag, BTreeSet::from([name]));
                assigned(&held)
            });
            if let Some(tag) = crate::sole::sole(possible) {
                settled.insert(tag, BTreeSet::from([name]));
            }
        }
        if assigned(&settled) {
            joined = settled;
        }
        let fallback = !assigned(&joined);
        let only = only_assignments(tokens.len(), declarations.len(), |t, d| {
            fits(&joined, t, d, fallback)
        });
        let mut contradicted = Vec::new();
        let mut classes = joined
            .iter()
            .filter_map(|(&tag, names)| sole(names).map(|&name| (tag, name)))
            .collect::<HashMap<_, _>>();
        for ((tag, _), only) in tokens.into_iter().zip(only) {
            if let Some((_, name)) = only.and_then(|declaration| declarations.get(declaration)) {
                if fallback && joined.get(&tag).is_some_and(|names| !names.contains(name)) {
                    contradicted.push(tag);
                }
                classes.insert(tag, name);
            }
        }
        (classes, contradicted)
    }

    /// The classes that the lists `faces` give each tag, and the tags of each
    /// class that is the only one of several tags. The first part leaves those
    /// tags out.
    fn joined<'f>(
        &self,
        hops: &BTreeMap<usize, Hop<'a>>,
        faces: impl Iterator<Item = &'f [u32]>,
    ) -> (Joins, BTreeMap<&'static str, BTreeSet<u16>>) {
        let mut by_stamp = HashMap::<(u32, u32), Vec<(&'static str, &[u32])>>::new();
        for list in faces {
            let &[code, producer, timestamp, 0, ref fields @ ..] = list else {
                continue;
            };
            let class = CLASSES.iter().find(|&&(name, class)| {
                class == code
                    && crate::word::identity_own_words(name) == Some(fields.len())
                    && !fields.is_empty()
            });
            if let Some(&(name, _)) = class {
                by_stamp
                    .entry((producer, timestamp))
                    .or_default()
                    .push((name, fields));
            }
        }
        let room = room(hops);
        let mut votes = Joins::new();
        for hop in hops.values() {
            let HopClass::Tag(tag) = hop.class else {
                continue;
            };
            let names = by_stamp
                .get(&(hop.producer, hop.timestamp))
                .into_iter()
                .flatten()
                .filter(|(_, fields)| room.get(&tag).is_none_or(|&room| fields.len() <= room))
                .filter(|(_, fields)| self.words(hop.own, fields.len()).as_deref() == Some(*fields))
                .map(|&(name, _)| name)
                .collect::<BTreeSet<_>>();
            if !names.is_empty() {
                votes
                    .entry(tag)
                    .and_modify(|votes| votes.retain(|name| names.contains(name)))
                    .or_insert(names);
            }
        }
        votes.retain(|_, names| !names.is_empty());
        let mut contested = BTreeMap::<&'static str, BTreeSet<u16>>::new();
        for (&tag, names) in &votes {
            if let (Some(&name), 1) = (names.first(), names.len()) {
                contested.entry(name).or_default().insert(tag);
            }
        }
        contested.retain(|_, tags| tags.len() > 1);
        votes.retain(|tag, _| !contested.values().any(|tags| tags.contains(tag)));
        (votes, contested)
    }

    fn words(&self, at: usize, count: usize) -> Option<Vec<u32>> {
        (0..count)
            .map(|word| self.u32_at(at.checked_add(word.checked_mul(4)?)?))
            .collect()
    }

    fn list(&self, at: usize, classes: &HashMap<u16, &str>) -> Option<(Vec<u32>, usize)> {
        let hop = self.hop(at)?;
        let class = match hop.class {
            HopClass::Declared(name) => name,
            HopClass::Tag(tag) => classes.get(&tag)?,
        };
        let &(_, code) = CLASSES.iter().find(|(name, _)| *name == class)?;
        let words = crate::word::identity_own_words(class)?;
        let mut list = vec![code, hop.producer, hop.timestamp, 0];
        list.extend(self.words(hop.own, words)?);
        Some((list, hop.own.checked_add(words.checked_mul(4)?)?))
    }

    fn lists(&self, marker: usize, classes: &HashMap<u16, &str>) -> Option<Vec<Vec<u32>>> {
        let mut at = entries(marker)?;
        let mut lists = Vec::new();
        for _ in 0..self.count(marker)? {
            let (list, end) = self.list(at, classes)?;
            lists.push(list);
            at = end;
        }
        (self
            .lane
            .native_payload
            .get(at..at.checked_add(VECTOR_TRAILER.len())?)?
            == VECTOR_TRAILER)
            .then_some(lists)
    }
}

fn entries(marker: usize) -> Option<usize> {
    marker.checked_sub(header::MARKER)?.checked_add(header::LEN)
}

impl crate::carchive::reader::WalkedFaceHop {
    pub(crate) fn list(&self) -> Option<Vec<u32>> {
        match &self.wraps {
            None => face_id_list(&self.class, self.fid, self.ts, &self.own),
            Some((inner, words)) => {
                wrapper_list(&self.class, self.fid, self.ts, words, &inner.list()?)
            }
        }
    }

    pub(crate) fn unlisted(&self) -> bool {
        let listed = match &self.wraps {
            None => own_words(&self.class).is_some(),
            Some(_) => listed_class(&self.class),
        };
        !listed
            || self
                .wraps
                .as_ref()
                .is_some_and(|(inner, _)| inner.unlisted())
    }
}

#[cfg(test)]
mod tests;
