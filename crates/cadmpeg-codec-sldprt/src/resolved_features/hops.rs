// SPDX-License-Identifier: Apache-2.0
//! The identity hops of the reference vectors of a lane
//! (`docs/formats/sldprt.md` §2.3).

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::ops::Bound;

use cadmpeg_core::decode::View;

use super::is_class_token;
use super::parameter_classes::{has_assignment, only_assignments, DECLARATION_PREFIX};
use crate::layout::{identity_hop_body as body, identity_reference_header as header};
use crate::records::FeatureInputLane;

const IDENTITY_CLASS_SUFFIX: &str = "IdRep_c";

// resource-cap: MAX_VECTOR_HOPS = 1
const MAX_VECTOR_HOPS: u32 = 64;

/// The bytes that can lie between the end of a hop's `moFR_c` object and the
/// next hop: its own words, and a null entry.
// resource-cap: MAX_HOP_GAP = N
const MAX_HOP_GAP: usize = 20;

/// The zero bytes that follow the entries of a vector in every form.
const VECTOR_TRAILER: [u8; 4] = [0; 4];

/// The classes of a hop that wraps no other: the class, its code in a
/// `FACE_ID_2001` list (§5), and its own words.
const CLASSES: [(&str, u32, usize); 20] = [
    ("moFromSktEntSurfIdRep_c", 74, 1),
    ("moFromSktEnt3IntSurfIdRep_c", 83, 3),
    ("moEndFaceSurfIdRep_c", 40, 2),
    ("moEndFace3IntSurfIdRep_c", 81, 3),
    ("moFilletSurfIdRep_c", 72, 1),
    ("moSurfaceIdRep_c", 36, 0),
    ("moWzdHoleSurfIdRep_c", 49, 2),
    ("moSweepSideSurfIdRep_c", 46, 2),
    ("moSimpleSurfIdRep_c", 77, 1),
    ("moThinOffsetSurfIdRep_c", 78, 1),
    ("moBendEndSurfIdRep_c", 39, 2),
    ("moRadiateSurfIdRep_c", 44, 2),
    ("moThinClosingSurfIdRep_c", 47, 2),
    ("moUnBendSurfIdRep_c", 48, 2),
    ("moDraftSurfIdRep_c", 70, 1),
    ("moFaceBlendSurfIdRep_c", 71, 1),
    ("moSideFace3IntSurfIdRep_c", 82, 3),
    ("moMoldPartingGeomSurfIdRep_c", 86, 2),
    ("moNetSideSurfIdRep_c", 100, 2),
    ("moPenetratedFace3IntSurfIdRep_c", 101, 3),
];

/// What [`selection_hops`] reads of the reference vectors of a lane.
#[derive(Debug, Default)]
pub(crate) struct SelectionHops<'c> {
    /// The hops of each edge selection and the first hop of each surface
    /// selection, by the offset of the vector's marker, each hop as the
    /// `FACE_ID_2001` list of the face it names.
    pub(crate) hops: HashMap<u64, Vec<Vec<u32>>>,
    /// The tags whose fallback classes contradict their face-list candidates.
    pub(crate) contradicted: Vec<u16>,
    /// The class of each hop tag that the face-list joins and the declaration
    /// order settle, by its map index (the tag with bit 15 clear). A
    /// contradicted tag is not listed.
    pub(crate) classes: HashMap<u16, &'c str>,
}

/// The classes of a hop that wraps the hop of a face it copies or offsets: the class, its code
/// in a `FACE_ID_2001` list (§5), and its own words, which stand before the wrapped hop there and
/// after it in a lane. A word that the lane leaves out is `0`.
const WRAPPING_CLASSES: [(&str, u32, usize); 11] = [
    ("moDerivedSurfIdRep_c", code::DERIVED, 1),
    ("moDerivedSurfIdRep2_c", code::DERIVED_2, 1),
    ("moPLineSurfIdRep_c", code::SPLIT_LINE, 1),
    ("moMirPatternSurfIdRep_c", code::MIRROR_PATTERN, 0),
    ("moMirPatternSurfIdRep2_c", code::MIRROR_PATTERN_2, 1),
    ("moIndirectSurfIdRep_c", code::INDIRECT, 0),
    ("moLPatternSurfIdRep_c", code::LINEAR_PATTERN, 2),
    ("moCirPatternSurfIdRep_c", code::CIRCULAR_PATTERN, 1),
    ("moCirPatternSurfIdRep2_c", code::CIRCULAR_PATTERN_2, 2),
    ("moShellSurfIdRep_c", code::SHELL, 0),
    ("moCopySurfIdRep_c", code::COPY, 1),
];

/// The codes of the wrapping classes in a `FACE_ID_2001` list.
pub(crate) mod code {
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

/// Whether the wrapping class `class` has a code.
pub(crate) fn listed_class(class: &str) -> bool {
    WRAPPING_CLASSES.iter().any(|(name, _, _)| *name == class)
}

/// The own words of the wrapping class whose code is `code`.
pub(crate) fn wrapper_words(code: u32) -> Option<usize> {
    let mut classes = WRAPPING_CLASSES.iter();
    classes
        .find(|(_, known, _)| *known == code)
        .map(|(_, _, words)| *words)
}

/// A `FACE_ID_2001` list of a wrapping class.
pub(crate) struct Wrapped<'a> {
    pub(crate) code: u32,
    /// The source id of the feature that made the face.
    pub(crate) producer: u32,
    /// The own words of the hop.
    pub(crate) words: &'a [u32],
    /// The list of the face that the hop copies or offsets.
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

/// The instance that the own words `words` of a circular pattern's hop of the
/// class `code` name: positive on the first arm, negative on the second, which
/// turns against it. `None` for a hop of another class.
pub(crate) fn circular_instance(code: u32, words: &[u32]) -> Option<i32> {
    match (code, words) {
        (code::CIRCULAR_PATTERN, &[first]) | (code::CIRCULAR_PATTERN_2, &[first, 0]) => {
            i32::try_from(first).ok()
        }
        (code::CIRCULAR_PATTERN_2, &[0, second]) => Some(-i32::try_from(second).ok()?),
        _ => None,
    }
}

/// The `FACE_ID_2001` list of a hop of `class` that wraps the hop of the list `inner` and
/// writes `words` after it.
pub(crate) fn wrapper_list(
    class: &str,
    producer: u32,
    timestamp: u32,
    words: &[u32],
    inner: &[u32],
) -> Option<Vec<u32>> {
    let &(_, code, own) = WRAPPING_CLASSES
        .iter()
        .find(|(name, _, _)| *name == class)?;
    let written = words.len().min(own);
    if words[written..].iter().any(|word| *word != 0) {
        return None;
    }
    let mut list = vec![code, producer, timestamp, 0];
    list.extend_from_slice(&words[..written]);
    list.resize(list.len() + own - written, 0);
    list.extend_from_slice(inner);
    Some(list)
}

/// The own words one identity class writes (`sldprt.md` §2.3).
pub(crate) fn own_words(class: &str) -> Option<usize> {
    CLASSES
        .iter()
        .find(|(name, _, _)| *name == class)
        .map(|(_, _, words)| *words)
}

/// `FACE_ID_2001` list words for one `*IdRep_c` hop (`[code, fid, ts, 0, own...]`).
pub(crate) fn face_id_list(
    class: &str,
    producer: u32,
    timestamp: u32,
    own: &[u8],
) -> Option<Vec<u32>> {
    let &(_, code, words) = CLASSES.iter().find(|(name, _, _)| *name == class)?;
    if own.len() != words.checked_mul(4)? {
        return None;
    }
    let mut list = vec![code, producer, timestamp, 0];
    for index in 0..words {
        list.push(View::u32_le_at(own, index.checked_mul(4)?)?);
    }
    Some(list)
}

/// The hops of each edge selection of `lane` and the first hop of each surface
/// selection, by the offset of the vector's marker, each hop as the
/// `FACE_ID_2001` list of the face it names. The first hop of a face's vector
/// is the face, and the hops after it are the faces beside it. A null entry, a
/// wrapping hop and a hop whose class is not established have no list, and the
/// vector that needs it is not listed.
///
/// `declared` are the identity classes that the lane's `Config-N` declares,
/// in stream order, and `faces` the `FACE_ID_2001` lists of the part.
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

/// The `FACE_ID_2001` lists that `values` holds end to end, each of a class
/// that wraps no other.
pub(crate) fn face_lists(values: &[i64]) -> Option<Vec<&[i64]>> {
    let lists = face_list_prefix(values);
    let read = lists.iter().map(|list| list.len()).sum::<usize>();
    (read == values.len()).then_some(lists)
}

/// The `FACE_ID_2001` lists that `values` holds end to end, up to the first
/// word that no class of established own-word count delimits: a wrapping
/// class, whose hop follows its own words, ends them.
pub(crate) fn face_list_prefix(mut values: &[i64]) -> Vec<&[i64]> {
    let mut lists = Vec::new();
    while let [code, _, _, 0, ..] = values {
        let Some(&(_, _, words)) = CLASSES
            .iter()
            .find(|(_, class, _)| i64::from(*class) == *code)
        else {
            break;
        };
        let Some((list, rest)) = values.split_at_checked(words + 4) else {
            break;
        };
        lists.push(list);
        values = rest;
    }
    lists
}

/// The most own words that a hop of each tag can hold: the words before the
/// next hop that starts after it.
fn room(hops: &BTreeMap<usize, Hop<'_>>) -> HashMap<u16, usize> {
    let mut room = HashMap::<u16, usize>::new();
    for (&at, hop) in hops {
        let HopClass::Tag(tag) = hop.class else {
            continue;
        };
        let next = hops.range((Bound::Excluded(at), Bound::Unbounded)).next();
        if let Some((&next, _)) = next.filter(|&(&next, _)| next >= hop.own) {
            let words = (next - hop.own) / 4;
            room.entry(tag)
                .and_modify(|room| *room = (*room).min(words))
                .or_insert(words);
        }
    }
    room
}

/// The offset of the vector of each edge and surface selection of `lane`.
fn offsets(lane: &FeatureInputLane) -> impl Iterator<Item = u64> + '_ {
    let edges = lane.edge_selections.iter().map(|edge| edge.offset);
    edges.chain(lane.surface_selections.iter().map(|surface| surface.offset))
}

/// The class of a hop, as the stream writes it.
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
    /// The offset of the class's own words.
    own: usize,
}

struct Vectors<'a> {
    lane: &'a FeatureInputLane,
    /// The class of each declaration of the lane and the offset at which it
    /// ends, by its offset.
    declarations: BTreeMap<usize, (&'a str, usize)>,
    /// The class tag of `moFR_c`.
    record: u16,
}

impl<'a> Vectors<'a> {
    /// `None` where the first hops of the lane's vectors give `moFR_c` no one
    /// tag.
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
            .filter(|&tag| tag != 0xffff && is_class_token(tag))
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

    /// The class of the object at `at` and the offset of its body.
    fn opening(&self, at: usize) -> Option<(HopClass<'a>, usize)> {
        if let Some(&(name, end)) = self.declarations.get(&at) {
            return Some((HopClass::Declared(name), end));
        }
        let tag = self.u16_at(at).filter(|&tag| is_class_token(tag))?;
        Some((HopClass::Tag(tag & 0x7fff), at.checked_add(2)?))
    }

    /// The hop at `at`, where its `moFR_c` object refers to a document
    /// written before it or declares `moFR_c` inline.
    fn hop(&self, at: usize) -> Option<Hop<'a>> {
        const INLINE_FR_DECLARATION: [u8; 12] = [
            0xff, 0xff, 0x01, 0x00, 0x06, 0x00, b'm', b'o', b'F', b'R', b'_', b'c',
        ];
        let (class, start) = self.opening(at)?;
        if self.u16_at(start.checked_add(body::ZERO)?)? != body::ZERO_VALUE {
            return None;
        }
        let tag_at = start.checked_add(body::RECORD_TAG)?;
        let shift = if self
            .lane
            .native_payload
            .get(tag_at..tag_at + INLINE_FR_DECLARATION.len())
            == Some(INLINE_FR_DECLARATION.as_slice())
        {
            INLINE_FR_DECLARATION.len() - 2
        } else if self.record != 0 && self.u16_at(tag_at)? == self.record {
            0
        } else {
            return None;
        };
        let document = self.u16_at(start.checked_add(body::DOCUMENT + shift)?)?;
        if document & 0x8000 != 0 {
            return None;
        }
        Some(Hop {
            class,
            producer: self.u32_at(start.checked_add(body::PRODUCER + shift)?)?,
            timestamp: self.u32_at(start.checked_add(body::TIMESTAMP + shift)?)?,
            own: start.checked_add(body::LEN + shift)?,
        })
    }

    /// The number of entries of the vector whose marker is at `marker`.
    fn count(&self, marker: usize) -> Option<u32> {
        let start = marker.checked_sub(header::MARKER)?;
        (self.u16_at(start.checked_add(header::ZERO_TAIL)?)? == header::ZERO_TAIL_VALUE)
            .then_some(())?;
        self.u32_at(start.checked_add(header::HOP_COUNT)?)
            .filter(|count| (1..=MAX_VECTOR_HOPS).contains(count))
    }

    /// The hops of every reference vector of the lane, by their offset.
    fn hops(&self) -> BTreeMap<usize, Hop<'a>> {
        let mut hops = BTreeMap::new();
        for marker in memchr::memmem::find_iter(&self.lane.native_payload, &header::MARKER_VALUE) {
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
    /// its join, where it has one. If no assignment exists, only singleton
    /// joins constrain the declaration-order assignment.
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
            .filter(|(_, name)| name.ends_with(IDENTITY_CLASS_SUFFIX))
            .filter(|(_, name)| seen.insert(*name))
            .collect::<Vec<_>>();
        let joined = self.joined(&hops, faces);
        let fits = |token: usize, declaration: usize, singleton: bool| {
            let (tag, first_use) = tokens[token];
            let (at, name) = declarations[declaration];
            at.is_none_or(|at| at < first_use)
                && joined
                    .get(&tag)
                    .is_none_or(|joined| (singleton && joined.len() != 1) || joined.contains(name))
        };
        let fallback = !has_assignment(tokens.len(), declarations.len(), |t, d| fits(t, d, false));
        let only = only_assignments(tokens.len(), declarations.len(), |t, d| {
            fits(t, d, fallback)
        });
        let mut contradicted = Vec::new();
        let mut classes = joined
            .iter()
            .filter_map(|(&tag, names)| {
                let mut names = names.iter();
                let name = *names.next()?;
                names.next().is_none().then_some((tag, name))
            })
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

    /// The classes that each tag can name by the faces its hops join: a hop
    /// joins a `FACE_ID_2001` list of its producer and time stamp whose
    /// fields are the hop's own words. A tag's classes are those of the lists
    /// that every one of its joining hops joins; a tag whose hops share no
    /// list has none.
    fn joined<'f>(
        &self,
        hops: &BTreeMap<usize, Hop<'a>>,
        faces: impl Iterator<Item = &'f [u32]>,
    ) -> HashMap<u16, BTreeSet<&'static str>> {
        let mut by_stamp = HashMap::<(u32, u32), Vec<(&'static str, &[u32])>>::new();
        for list in faces {
            let &[code, producer, timestamp, 0, ref fields @ ..] = list else {
                continue;
            };
            let class = CLASSES.iter().find(|&&(_, class, words)| {
                class == code && words == fields.len() && !fields.is_empty()
            });
            if let Some(&(name, _, _)) = class {
                by_stamp
                    .entry((producer, timestamp))
                    .or_default()
                    .push((name, fields));
            }
        }
        let room = room(hops);
        let mut votes = HashMap::<u16, BTreeSet<&'static str>>::new();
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
        let mut takers = HashMap::<&'static str, usize>::new();
        for names in votes.values() {
            if let [name] = names.iter().collect::<Vec<_>>().as_slice() {
                *takers.entry(**name).or_default() += 1;
            }
        }
        // One class takes one cell: tags that each join only the same class
        // contradict one another, and the declarations pair them instead.
        votes.retain(|_, names| names.len() != 1 || names.iter().all(|name| takers[name] == 1));
        votes
    }

    fn words(&self, at: usize, count: usize) -> Option<Vec<u32>> {
        (0..count)
            .map(|word| self.u32_at(at.checked_add(word.checked_mul(4)?)?))
            .collect()
    }

    /// The list of the hop at `at`, and where its own words end.
    fn list(&self, at: usize, classes: &HashMap<u16, &str>) -> Option<(Vec<u32>, usize)> {
        let hop = self.hop(at)?;
        let class = match hop.class {
            HopClass::Declared(name) => name,
            HopClass::Tag(tag) => classes.get(&tag)?,
        };
        let &(_, code, words) = CLASSES.iter().find(|(name, _, _)| *name == class)?;
        let mut list = vec![code, hop.producer, hop.timestamp, 0];
        list.extend(self.words(hop.own, words)?);
        Some((list, hop.own.checked_add(words.checked_mul(4)?)?))
    }

    /// The hop lists of the vector whose marker is at `marker`.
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

/// The offset of the first entry of the vector whose marker is at `marker`.
fn entries(marker: usize) -> Option<usize> {
    marker.checked_sub(header::MARKER)?.checked_add(header::LEN)
}

#[cfg(test)]
mod tests;
