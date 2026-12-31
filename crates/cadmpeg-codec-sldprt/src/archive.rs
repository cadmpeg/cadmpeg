// SPDX-License-Identifier: Apache-2.0
//! The MFC `CArchive` class map of a `Contents/Config-N` object stream.
//!
//! A class is declared once, as `ff ff`, a u16 schema, a u16 length and the
//! class name, and an object of an already declared class opens with the tag
//! `0x8000 | index`. Classes and objects share one map counter: a declaration
//! takes an index for the class and the next one for the object it opens, and
//! a class tag takes the next index for the object it opens. The stream's
//! `Config-N-ResolvedFeatures` stream opens with the count at which the map of
//! `Config-N` ended (`docs/formats/sldprt.md` §2.2).
//!
//! A body carries no length, so the reader scans every byte pair for a tag of
//! a declared class and decides from the bytes after it whether the pair opens
//! an object or lies inside a body. The count it reaches agrees with the
//! `ResolvedFeatures` count when every such decision was right; a
//! configuration whose count disagrees has a class map that is wrong from its
//! first wrong decision on.
//!
//! The decisions:
//! - A tag opens an object when the word after it is not data-like, or when
//!   the class's declared body also opens with data. A class whose bodies
//!   open with data (a colour, a float) instead has an anchor: the first
//!   offset in its body at which its declaration and its first accepted
//!   objects all carry an archive event. A tag the first test rejects opens
//!   an object when an event lies at the class's anchor.
//! - A declaration whose six-byte body opening no other declaration shares is
//!   read against the tags that recur with that opening later in the stream.
//!   When the recurring tags name one index other than the counter's, the
//!   counter moves to it, and every class declared since the last confirmed
//!   declaration moves with it when its own recurrences favour the move.
//! - The `ResolvedFeatures` stream writes objects of the declared classes by
//!   their map indices. A tag of the counter's index in it, followed by the
//!   unique body opening of the declaration, confirms the declaration at that
//!   index, and a reference site moves a class only to an index with at least
//!   as many such objects as the class's current index.
//! - A tag naming an index the map does not hold, followed by the unique body
//!   opening of a declared class, names that class's index. The class and the
//!   classes declared after it move to it on the same evidence.
//! - The root class has one object, so a tag naming it never opens one.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::cell::OnceCell;
use std::collections::{HashMap, HashSet};

use cadmpeg_core::decode::{u64_from_index, DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::identity_hash::FastBuildHasher;
use cadmpeg_ir::report::decode::{Coverage, CoverageKey};

type FastMap<K, V> = HashMap<K, V, FastBuildHasher>;

use crate::container::ContainerScan;
use crate::declaration::{declarations, Declaration};
use crate::framed_string::{text_range, MARKER as STRING_MARKER};
use crate::word::{
    class_tag_at, is_class_token, word_at, Word, CLASS_TAG_BIT, LONG_TAG_WORD, TAG_LEN,
};

const WALKED_CONFIGURATION_COUNT: CoverageKey =
    CoverageKey::new("object_stream_class_map_configuration_count");
const RECONCILED_CONFIGURATION_COUNT: CoverageKey =
    CoverageKey::new("object_stream_class_map_reconciled_configuration_count");
const CLASS_DECLARATION_COUNT: CoverageKey =
    CoverageKey::new("object_stream_class_declaration_count");

/// The tag that opens a class declaration (§2.2).
const NEW_CLASS_TAG: [u8; 2] = [0xff, 0xff];
pub(crate) const COMPOUND_OPENING_LEN: usize = 2;
const SCHEMA_LIMIT: u16 = 0x0200;
const OPENING_LEN: usize = 6;
const HIGHEST_NAME_TAG_INDEX: u8 = 0x10;
const NAME_CLASS_ABOVE_FIRST_INDEX: i64 = 2;
const FALLBACK_FIRST_INDEX: i64 = 2;
const NAME_CLASS: &str = "moNodeName_c";
pub(crate) const DECLARATION_INDICES: i64 = 2;
const HIGHEST_DECLARED_FIRST_INDEX: i64 = 0x7e;
const LARGEST_MOVE_DOWN: i64 = 50;
const LARGEST_MOVE_UP: i64 = 1500;
const MIN_MOVE_SUPPORT: usize = 3;
const MOVE_DOMINANCE: usize = 2;
// resource-cap: MAX_OPENING_OCCURRENCES = 4
const MAX_OPENING_OCCURRENCES: usize = 20_000;
const FIRST_ANCHOR_OFFSET: usize = 4;
const LAST_ANCHOR_OFFSET: usize = 24;
const ANCHOR_SAMPLES: u8 = 5;
const MIN_REFERENCE_SITE_OCCURRENCES: usize = 2;
/// Bytes after a handle class's tag in the cell form whose first word is `0x777f`.
const EXTENDED_HANDLE_CELL: [u8; 4] = [0x7f, 0x77, 0xfe, 0xff];
const AMBIGUOUS_OPENING_CLASSES: [&str; 4] = [
    "moAtom_c",
    "moDirectionLight_c",
    "moFaceRef_c",
    "moSketchRegion_c",
];
const TAG_INDICES: usize = 1 << 15;
const CLASS_MAP_INDEX_BYTES_PER_CHARGE: usize = 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ClassMap {
    /// The map count after the stream's last object.
    end: i64,
    declarations: usize,
    consistent: bool,
}

#[derive(Debug)]
pub(crate) struct ClassIndexMap {
    pub(crate) classes: std::collections::BTreeMap<u32, String>,
    pub(crate) assumptions: Vec<String>,
}

impl ClassIndexMap {
    pub(crate) fn stated(classes: std::collections::BTreeMap<u32, String>) -> Self {
        Self {
            classes,
            assumptions: Vec::new(),
        }
    }
}

impl ClassMap {
    fn reconciles(&self, resolved_count: u32) -> bool {
        self.consistent && self.end == i64::from(resolved_count)
    }
}

pub(crate) fn coverage(
    scan: &ContainerScan<'_>,
    ctx: &DecodeContext<'_>,
) -> Result<Coverage, CodecError> {
    let mut streams = HashMap::<String, Option<&[u8]>>::new();
    for section in scan.sections() {
        if let Some(name) = section.name() {
            cadmpeg_core::collections::insert_consistent(
                &mut streams,
                name.replace('\\', "/").to_ascii_lowercase(),
                section.payload(),
            );
        }
    }
    let mut walked = 0_usize;
    let mut reconciled = 0_usize;
    let mut declarations = 0_usize;
    for (name, payload) in &streams {
        let Some(payload) = *payload else {
            continue;
        };
        if !crate::container::is_configuration(name) {
            continue;
        }
        let Some(features) = streams
            .get(&format!("{name}-resolvedfeatures"))
            .copied()
            .flatten()
        else {
            continue;
        };
        let Some(count) = resolved_count(features) else {
            continue;
        };
        let map = walk(payload, Some(count), features, ctx)?;
        walked = walked.checked_add(1).ok_or_else(count_overflow)?;
        if map.reconciles(count) {
            reconciled = reconciled.checked_add(1).ok_or_else(count_overflow)?;
        }
        declarations = declarations
            .checked_add(map.declarations)
            .ok_or_else(count_overflow)?;
    }
    let mut coverage = Coverage::default();
    if walked > 0 {
        coverage.record(WALKED_CONFIGURATION_COUNT, walked);
        coverage.record(RECONCILED_CONFIGURATION_COUNT, reconciled);
        coverage.record(CLASS_DECLARATION_COUNT, declarations);
    }
    Ok(coverage)
}

pub(crate) fn resolved_count(resolved: &[u8]) -> Option<u32> {
    if declaration_at(resolved, 0) || declaration_at(resolved, COMPOUND_OPENING_LEN) {
        return None;
    }
    View::u32_le_at(resolved, 0)
}

pub(crate) fn compound_opening(resolved: &[u8]) -> bool {
    !declaration_at(resolved, 0) && declaration_at(resolved, COMPOUND_OPENING_LEN)
}

fn declaration_at(stream: &[u8], at: usize) -> bool {
    at.checked_add(NEW_CLASS_TAG.len())
        .and_then(|end| stream.get(at..end))
        == Some(&NEW_CLASS_TAG[..])
}

fn count_overflow() -> CodecError {
    CodecError::malformed("SLDPRT object-stream class map count overflows")
}

pub(crate) fn walk(
    payload: &[u8],
    resolved_count: Option<u32>,
    features: &[u8],
    ctx: &DecodeContext<'_>,
) -> Result<ClassMap, CodecError> {
    let stream = ObjectStream::new(payload, features, ctx);
    let walker = walked(&stream, resolved_count.map(i64::from))?;
    Ok(ClassMap {
        end: walker.next,
        declarations: walker.index.declarations.len(),
        consistent: walker.consistent()?,
    })
}

#[cfg(test)]
pub(crate) fn class_index_map(
    payload: &[u8],
    resolved_count: u32,
    features: &[u8],
    ctx: &DecodeContext<'_>,
) -> Result<Option<std::collections::BTreeMap<u32, String>>, CodecError> {
    Ok(class_index_scan(payload, resolved_count, features, ctx)?
        .ok()
        .map(|map| map.classes))
}

pub(crate) fn class_index_scan(
    payload: &[u8],
    resolved_count: u32,
    features: &[u8],
    ctx: &DecodeContext<'_>,
) -> Result<Result<ClassIndexMap, i64>, CodecError> {
    Ok(
        match scan_class_index(payload, resolved_count, features, ctx)? {
            ClassIndexScan::Reconciled(map) => Ok(map),
            ClassIndexScan::Ended { reached, .. } => Err(reached),
        },
    )
}

pub(crate) enum ClassIndexScan {
    Reconciled(ClassIndexMap),
    Ended {
        reached: i64,
        classes: std::collections::BTreeMap<u32, String>,
    },
}

pub(crate) fn scan_class_index(
    payload: &[u8],
    resolved_count: u32,
    features: &[u8],
    ctx: &DecodeContext<'_>,
) -> Result<ClassIndexScan, CodecError> {
    scan_object_stream(&ObjectStream::new(payload, features, ctx), resolved_count)
}

pub(crate) fn scan_object_stream(
    stream: &ObjectStream<'_, '_, '_>,
    resolved_count: u32,
) -> Result<ClassIndexScan, CodecError> {
    let bound = i64::from(resolved_count);
    let walker = walked(stream, Some(bound))?;
    if !walker.reaches(bound)? {
        return Ok(ClassIndexScan::Ended {
            reached: walker.next,
            classes: walker.classes(),
        });
    }
    Ok(ClassIndexScan::Reconciled(ClassIndexMap {
        classes: walker.classes(),
        assumptions: walker.assumptions,
    }))
}

fn walked<'p, 'a, 'c>(
    stream: &'c ObjectStream<'p, 'a, '_>,
    bound: Option<i64>,
) -> Result<Walker<'p, 'a, 'c>, CodecError> {
    let walker = walked_reading(stream, bound, NestedTagReading::Unchecked, false)?;
    if let Some(count) = bound {
        if !walker.reaches(count)? {
            let mut ordered = Vec::new();
            if walker.next == count {
                ordered.push(NestedTagReading::Unchecked);
            }
            for reading in [NestedTagReading::Anchored, NestedTagReading::Held] {
                let other = walked_reading(stream, bound, reading, false)?;
                if other.reaches(count)? {
                    return Ok(other);
                }
                if other.next == count {
                    ordered.push(reading);
                }
            }
            for reading in ordered {
                let other = walked_reading(stream, bound, reading, true)?;
                if other.reaches(count)? {
                    return Ok(other);
                }
            }
        }
    }
    Ok(walker)
}

fn walked_reading<'p, 'a, 'c>(
    stream: &'c ObjectStream<'p, 'a, '_>,
    bound: Option<i64>,
    nested_tags: NestedTagReading,
    fit_order: bool,
) -> Result<Walker<'p, 'a, 'c>, CodecError> {
    let (first, alternate) = match name_tag_first_index(stream.payload) {
        Some(first) => (first, None),
        None => match declared_first_index(stream.payload) {
            Some(first) => (first, Some(FALLBACK_FIRST_INDEX)),
            None => (FALLBACK_FIRST_INDEX, None),
        },
    };
    let mut walker = Walker::new(stream, bound, first)?;
    walker.nested_tags = nested_tags;
    walker.fit_order = fit_order;
    walker.run()?;
    if let (Some(alternate), Some(bound)) = (alternate, bound) {
        if !walker.reaches(bound)? {
            let mut other = Walker::new(stream, Some(bound), alternate)?;
            other.nested_tags = nested_tags;
            other.fit_order = fit_order;
            other.run()?;
            if other.reaches(bound)? {
                walker = other;
            }
        }
    }
    Ok(walker)
}

pub(crate) fn seeded_class_index_map(
    stream: &ObjectStream<'_, '_, '_>,
    resolved_count: u32,
    seed: Seed,
) -> Result<Option<std::collections::BTreeMap<u32, String>>, CodecError> {
    let bound = i64::from(resolved_count);
    let mut walker = Walker::new(stream, Some(bound), FALLBACK_FIRST_INDEX)?;
    walker.seed = Some(seed);
    walker.run()?;
    if let Some(seed) = walker.seed.take() {
        walker.apply(&seed);
    }
    if !walker.reaches(bound)? {
        return Ok(None);
    }
    Ok(Some(walker.classes()))
}

/// The class map of a configuration object stream and the map count at
/// which its walk ends, without a count to reconcile with. A compound-file
/// part's `ResolvedFeatures` stream continues the map from that count and
/// does not state it (§2.2), so the caller confirms the count by a walk of
/// that stream.
pub(crate) fn unbounded_class_index_map(
    payload: &[u8],
    features: &[u8],
    ctx: &DecodeContext<'_>,
) -> Result<Option<(ClassIndexMap, u32)>, CodecError> {
    let stream = ObjectStream::new(payload, features, ctx);
    let walker = walked(&stream, None)?;
    let Ok(end) = u32::try_from(walker.next) else {
        return Ok(None);
    };
    let classes = walker.classes();
    Ok(Some((
        ClassIndexMap {
            classes,
            assumptions: walker.assumptions,
        },
        end,
    )))
}

pub(crate) fn resolved_features_count(resolved: &[u8]) -> Option<u32> {
    resolved_count(resolved)
}

#[derive(Debug, Clone)]
struct Class {
    index: i64,
    body: usize,
    opening: Word,
    /// Bit `s` set: an archive event lies at body offset `s`.
    anchors: u32,
    anchored: bool,
    samples: u8,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum NestedTagReading {
    Unchecked,
    Anchored,
    Held,
}

pub(crate) struct ObjectStream<'p, 'a, 'c> {
    payload: &'p [u8],
    features: &'p [u8],
    ctx: &'c DecodeContext<'a>,
    index: OnceCell<StreamIndex<'p>>,
}

impl<'p, 'a, 'c> ObjectStream<'p, 'a, 'c> {
    pub(crate) fn new(payload: &'p [u8], features: &'p [u8], ctx: &'c DecodeContext<'a>) -> Self {
        Self {
            payload,
            features,
            ctx,
            index: OnceCell::new(),
        }
    }

    fn index(&self) -> Result<&StreamIndex<'p>, CodecError> {
        if let Some(index) = self.index.get() {
            return Ok(index);
        }
        let index_bytes = TAG_INDICES
            .checked_mul(std::mem::size_of::<Vec<usize>>())
            .and_then(|bytes| bytes.checked_add(self.payload.len()))
            .and_then(|bytes| bytes.checked_add(self.features.len()))
            .ok_or_else(count_overflow)?;
        let index_charges = index_bytes
            .checked_div(CLASS_MAP_INDEX_BYTES_PER_CHARGE)
            .and_then(|quot| {
                index_bytes
                    .checked_rem(CLASS_MAP_INDEX_BYTES_PER_CHARGE)
                    .and_then(|rem| quot.checked_add(usize::from(rem != 0)))
            })
            .ok_or_else(count_overflow)?;
        self.ctx.charge_entities(
            u64_from_index(index_charges),
            "walk SLDPRT object-stream class map",
        )?;
        Ok(self
            .index
            .get_or_init(|| StreamIndex::new(self.payload, self.features)))
    }
}

struct StreamIndex<'p> {
    declarations: Vec<Declaration<'p>>,
    /// Occurrences of each class tag word, by 15-bit index, in stream order.
    tags: Vec<Vec<usize>>,
    openings: FastMap<&'p [u8], Vec<usize>>,
    feature_openings: FastMap<&'p [u8], Vec<usize>>,
    single_openings: FastMap<&'p [u8], Option<()>>,
    site_openings: FastMap<&'p [u8], &'p str>,
}

impl<'p> StreamIndex<'p> {
    fn new(payload: &'p [u8], features: &'p [u8]) -> Self {
        let declarations = class_declarations(payload).collect::<Vec<_>>();
        let mut single_openings = FastMap::default();
        cadmpeg_core::decode::extend_unique(
            &mut single_openings,
            declarations
                .iter()
                .filter_map(|declaration| Some((opening(payload, declaration.body()?), ()))),
        );
        let unique =
            |bytes: &[u8]| single_openings.get(bytes) == Some(&Some(())) && distinct_bytes(bytes);
        let mut site_openings = FastMap::default();
        let mut openings = FastMap::<&[u8], Vec<usize>>::default();
        for declaration in &declarations {
            let Some(body) = declaration.body() else {
                continue;
            };
            let bytes = opening(payload, body);
            if unique(bytes) {
                openings.entry(bytes).or_default();
                if !AMBIGUOUS_OPENING_CLASSES.contains(&declaration.name) {
                    site_openings.insert(bytes, declaration.name);
                }
            }
        }
        let mut starts = [0u64; 1024];
        for bytes in openings.keys() {
            if let (Some(&b0), Some(&b1)) = (bytes.first(), bytes.get(1)) {
                let code = (usize::from(b0) << 8) | usize::from(b1);
                if let Some(bit) = 1_u64.checked_shl(u32::from(b1 & 63)) {
                    starts[code >> 6] |= bit;
                }
            }
        }
        let candidates = |stream: &'p [u8]| {
            stream
                .windows(OPENING_LEN)
                .enumerate()
                .filter(move |(_, window)| {
                    let code = (usize::from(window[0]) << 8) | usize::from(window[1]);
                    1_u64
                        .checked_shl(u32::from(window[1] & 63))
                        .is_some_and(|bit| (starts[code >> 6] & bit) != 0)
                })
        };
        let mut feature_openings = FastMap::<&[u8], Vec<usize>>::default();
        if !openings.is_empty() {
            for (at, window) in candidates(payload) {
                if let Some(found) = openings.get_mut(window) {
                    found.push(at);
                }
            }
            for (at, window) in candidates(features) {
                if openings.contains_key(window) {
                    feature_openings.entry(window).or_default().push(at);
                }
            }
        }
        let mut tags = (0..TAG_INDICES)
            .map(|_| Vec::new())
            .collect::<Vec<Vec<usize>>>();
        for (at, pair) in payload.windows(2).enumerate() {
            if pair[1] & 0x80 != 0 {
                tags[tag_key(pair[0], pair[1])].push(at);
            }
        }
        Self {
            declarations,
            tags,
            openings,
            feature_openings,
            single_openings,
            site_openings,
        }
    }
}

struct Walker<'p, 'a, 'c> {
    nested_tags: NestedTagReading,
    fit_order: bool,
    assumptions: Vec<String>,
    payload: &'p [u8],
    features: &'p [u8],
    ctx: &'c DecodeContext<'a>,
    index: &'c StreamIndex<'p>,
    bound: Option<i64>,
    next: i64,
    known: FastMap<i64, &'p str>,
    classes: FastMap<&'p str, Class>,
    order: Vec<&'p str>,
    since: Vec<&'p str>,
    released: FastMap<i64, usize>,
    seed: Option<Seed>,
}

#[derive(Debug, Clone)]
pub(crate) struct Seed {
    pub(crate) at: usize,
    pub(crate) known: std::collections::BTreeMap<u32, String>,
    pub(crate) next: u32,
}

impl<'p, 'a, 'c> Walker<'p, 'a, 'c> {
    fn new(
        stream: &'c ObjectStream<'p, 'a, '_>,
        bound: Option<i64>,
        first: i64,
    ) -> Result<Self, CodecError> {
        Ok(Self {
            nested_tags: NestedTagReading::Unchecked,
            fit_order: false,
            assumptions: Vec::new(),
            payload: stream.payload,
            features: stream.features,
            ctx: stream.ctx,
            index: stream.index()?,
            bound,
            next: first,
            known: FastMap::default(),
            classes: FastMap::default(),
            order: Vec::new(),
            since: Vec::new(),
            released: FastMap::default(),
            seed: None,
        })
    }

    fn charge(&self, work: u64) -> Result<(), CodecError> {
        self.ctx
            .charge_entities(work, "walk SLDPRT object-stream class map")
    }

    fn run(&mut self) -> Result<(), CodecError> {
        const SITE_OPENING_LEN: usize = 2 + OPENING_LEN;
        let payload = self.payload;
        let mut declaration = 0_usize;
        let mut at = 0_usize;
        while at.checked_add(1).is_some_and(|next| next < payload.len()) {
            if self.seed.as_ref().is_some_and(|seed| at >= seed.at) {
                if let Some(seed) = self.seed.take() {
                    self.apply(&seed);
                }
            }
            while self
                .index
                .declarations
                .get(declaration)
                .is_some_and(|found| found.offset < at)
            {
                declaration = declaration.checked_add(1).ok_or_else(count_overflow)?;
            }
            if let Some(found) = self
                .index
                .declarations
                .get(declaration)
                .copied()
                .filter(|found| found.offset == at)
            {
                declaration = declaration.checked_add(1).ok_or_else(count_overflow)?;
                self.declare(found)?;
                at = found.body().ok_or_else(count_overflow)?;
                continue;
            }
            let Some(word) = View::u16_le_at(payload, at) else {
                break;
            };
            if let Some((index, body_at)) = class_tag_at(payload, at) {
                let index = i64::from(index);
                let held = self
                    .known
                    .get(&index)
                    .copied()
                    .filter(|name| self.order.first() != Some(name));
                if let Some(name) = held {
                    if self.opens_object(body_at, name) {
                        self.next = add(self.next, 1)?;
                        at = body_at;
                        continue;
                    }
                } else if word != LONG_TAG_WORD
                    && at
                        .checked_add(SITE_OPENING_LEN)
                        .is_some_and(|end| end <= payload.len())
                    && self.reference_site(at, index)?
                {
                    self.next = add(self.next, 1)?;
                    at = body_at;
                    continue;
                }
            }
            at = at.checked_add(1).ok_or_else(count_overflow)?;
        }
        Ok(())
    }

    fn apply(&mut self, seed: &Seed) {
        let mut known = FastMap::default();
        for (&index, name) in &seed.known {
            let Some((&held, _)) = self.classes.get_key_value(name.as_str()) else {
                continue;
            };
            let index = i64::from(index);
            known.insert(index, held);
            if let Some(class) = self.classes.get_mut(held) {
                class.index = index;
            }
        }
        self.known = known;
        self.next = i64::from(seed.next);
        self.since.clear();
        self.released.clear();
    }

    fn declare(&mut self, found: Declaration<'p>) -> Result<(), CodecError> {
        let body = found.body().ok_or_else(count_overflow)?;
        let bytes = opening(self.payload, body);
        let mut index = self.next;
        let mut confirmed = false;
        if self.index.single_openings.get(bytes) == Some(&Some(())) && distinct_bytes(bytes) {
            let readings = self.readings(body, index)?;
            if readings.get(&0).is_some_and(|count| *count > 0) {
                confirmed = true;
            } else if let Some(shift) = dominant_shift(&readings) {
                index = add(index, shift)?;
                confirmed = true;
                let since = std::mem::take(&mut self.since);
                self.move_classes(&since, shift, found.offset)?;
                if self.fit_order {
                    self.fit_preceding(&since, index, found.offset)?;
                }
            }
        }
        self.known.insert(index, found.name);
        self.order.push(found.name);
        let opening_word = word_at(self.payload, body);
        let class = self.classes.entry(found.name).or_insert_with(|| Class {
            index,
            body,
            opening: opening_word,
            anchors: 0,
            anchored: false,
            samples: 0,
        });
        class.index = index;
        self.next = add(index, DECLARATION_INDICES)?;
        if confirmed {
            self.since.clear();
        } else {
            self.since.push(found.name);
        }
        if self
            .classes
            .get(found.name)
            .is_some_and(|class| !class.anchored)
        {
            let anchors = self.anchors(body);
            if let Some(class) = self.classes.get_mut(found.name) {
                class.anchors = anchors;
                class.anchored = true;
            }
        }
        Ok(())
    }

    /// Whether the tag of the class `name` that ends at `body_at` opens an object.
    fn opens_object(&mut self, body_at: usize, name: &'p str) -> bool {
        let Some(class) = self.classes.get(name) else {
            return false;
        };
        let after = word_at(self.payload, body_at);
        if after == Word::Tag
            && class.opening != Word::Data
            && self.nested_tags == NestedTagReading::Held
            && !self.event(body_at)
        {
            return false;
        }
        let mut opens = class.opening == Word::Data
            || match after {
                Word::Data => false,
                Word::Tag => self.nested_tags == NestedTagReading::Unchecked || self.event(body_at),
                _ => true,
            };
        if opens && class.samples < ANCHOR_SAMPLES {
            let anchors = self.anchors(body_at);
            if let Some(class) = self.classes.get_mut(name) {
                class.anchors &= anchors;
                if let Some(next_samples) = class.samples.checked_add(1) {
                    class.samples = next_samples;
                }
            }
        }
        let anchors = self.classes.get(name).map_or(0, |class| class.anchors);
        if !opens && anchors != 0 {
            opens = body_at
                .checked_add(first_anchor(anchors))
                .is_some_and(|pos| self.event(pos));
        }
        if !opens && name.ends_with("Handle") {
            opens = body_at
                .checked_add(4)
                .and_then(|end| self.payload.get(body_at..end))
                == Some(&EXTENDED_HANDLE_CELL[..]);
        }
        opens
    }

    fn reference_site(&mut self, at: usize, index: i64) -> Result<bool, CodecError> {
        const NEG_LARGEST_MOVE_DOWN: i64 = -LARGEST_MOVE_DOWN;
        self.charge(1)?;
        let payload = self.payload;
        let Some(body_at) = at.checked_add(2) else {
            return Ok(false);
        };
        let Some(&name) = body_at
            .checked_add(OPENING_LEN)
            .and_then(|end| payload.get(body_at..end))
            .and_then(|bytes| self.index.site_openings.get(bytes))
        else {
            return Ok(false);
        };
        let Some(held) = self.classes.get(name).map(|class| class.index) else {
            return Ok(false);
        };
        if self.bound.is_some_and(|bound| index >= bound) {
            return Ok(false);
        }
        let shift = sub(index, held)?;
        if shift == 0 || !(NEG_LARGEST_MOVE_DOWN..=LARGEST_MOVE_UP).contains(&shift) {
            return Ok(false);
        }
        if self.site_occurrences(at)? < MIN_REFERENCE_SITE_OCCURRENCES {
            return Ok(false);
        }
        let bytes = clipped(payload, body_at, OPENING_LEN);
        if self.feature_support(held, bytes)? > self.feature_support(index, bytes)? {
            return Ok(false);
        }
        self.known.remove(&held);
        self.released.insert(held, at);
        self.known.insert(index, name);
        if let Some(class) = self.classes.get_mut(name) {
            class.index = index;
        }
        if let Some(position) = self.order.iter().position(|declared| *declared == name) {
            let later = position
                .checked_add(1)
                .and_then(|start| self.order.get(start..))
                .unwrap_or(&[])
                .to_vec();
            self.move_classes(&later, shift, at)?;
        }
        if self.since.contains(&name) {
            self.next = add(self.next, shift)?;
        }
        if self.order.first() != Some(&name) {
            self.count_passed(name, index, at)?;
        }
        Ok(true)
    }

    fn count_passed(&mut self, name: &'p str, index: i64, at: usize) -> Result<(), CodecError> {
        let body = self.classes.get(name).map_or(at, |class| class.body);
        let start = self
            .released
            .get(&index)
            .copied()
            .map_or(body, |released| released.max(body));
        let passed = usize::try_from(index)
            .ok()
            .and_then(|key| self.index.tags.get(key))
            .map(|sites| {
                let first = sites.partition_point(|&site| site <= start);
                let end = sites.partition_point(|&site| site < at);
                sites.get(first..end).unwrap_or_default().to_vec()
            })
            .unwrap_or_default();
        self.charge(u64_from_index(passed.len()))?;
        let mut free = start;
        for site in passed {
            if site < free || self.in_declaration(site) {
                continue;
            }
            let body_at = site.checked_add(TAG_LEN).ok_or_else(count_overflow)?;
            if self.opens_object(body_at, name) {
                self.next = add(self.next, 1)?;
                free = body_at;
            }
        }
        Ok(())
    }

    fn in_declaration(&self, at: usize) -> bool {
        let after = self
            .index
            .declarations
            .partition_point(|found| found.offset <= at);
        after
            .checked_sub(1)
            .and_then(|last| self.index.declarations.get(last))
            .is_some_and(|found| found.body().is_some_and(|body| at < body))
    }

    fn classes(&self) -> std::collections::BTreeMap<u32, String> {
        self.known
            .iter()
            .filter_map(|(&index, &name)| Some((u32::try_from(index).ok()?, name.to_owned())))
            .collect()
    }

    fn reaches(&self, bound: i64) -> Result<bool, CodecError> {
        Ok(self.next == bound && self.consistent()?)
    }

    fn consistent(&self) -> Result<bool, CodecError> {
        let mut seen = HashSet::new();
        let mut floor: Option<i64> = None;
        for name in &self.order {
            if !seen.insert(*name) {
                continue;
            }
            let Some(index) = self.classes.get(name).map(|class| class.index) else {
                continue;
            };
            if floor.is_some_and(|floor| index < floor) {
                return Ok(false);
            }
            floor = Some(add(index, DECLARATION_INDICES)?);
        }
        Ok(true)
    }

    fn move_classes(&mut self, names: &[&'p str], shift: i64, at: usize) -> Result<(), CodecError> {
        for name in names {
            self.charge(1)?;
            let Some((index, body)) = self
                .classes
                .get(name)
                .map(|class| (class.index, class.body))
            else {
                continue;
            };
            let moved = add(index, shift)?;
            if moved < 0 || self.known.contains_key(&moved) {
                continue;
            }
            let bytes = opening(self.payload, body);
            if self.recurrences(moved, body, bytes)? > self.recurrences(index, body, bytes)? {
                self.known.remove(&index);
                self.released.insert(index, at);
                self.known.insert(moved, name);
                if let Some(class) = self.classes.get_mut(name) {
                    class.index = moved;
                }
            }
        }
        Ok(())
    }

    fn fit_preceding(
        &mut self,
        names: &[&'p str],
        mut ceiling: i64,
        at: usize,
    ) -> Result<(), CodecError> {
        self.charge(u64_from_index(names.len()))?;
        let mut moves = Vec::new();
        let mut seen = HashSet::new();
        for &name in names.iter().rev() {
            if !seen.insert(name) {
                return Ok(());
            }
            let Some(class) = self.classes.get(name) else {
                return Ok(());
            };
            let (old, body) = (class.index, class.body);
            let target = sub(ceiling, DECLARATION_INDICES)?;
            if old <= target {
                ceiling = old;
                continue;
            }
            if target < 0
                || sub(old, target)? > LARGEST_MOVE_DOWN
                || self.order.first() == Some(&name)
                || name == NAME_CLASS
            {
                return Ok(());
            }
            let bytes = opening(self.payload, body);
            if self.index.single_openings.get(bytes) == Some(&Some(()))
                && distinct_bytes(bytes)
                && self.recurrences(old, body, bytes)? > self.recurrences(target, body, bytes)?
            {
                return Ok(());
            }
            moves.push((name, old, target));
            ceiling = target;
        }
        let old_indices = moves.iter().map(|&(_, old, _)| old).collect::<HashSet<_>>();
        if moves.iter().any(|&(name, old, target)| {
            self.known.get(&old) != Some(&name)
                || (self.known.get(&target).is_some_and(|&held| held != name)
                    && !old_indices.contains(&target))
        }) {
            return Ok(());
        }
        if moves.is_empty() {
            return Ok(());
        }
        for &(_, old, _) in &moves {
            self.known.remove(&old);
            self.released.insert(old, at);
        }
        for (name, _, target) in moves {
            self.known.insert(target, name);
            if let Some(class) = self.classes.get_mut(name) {
                class.index = target;
            }
        }
        self.assumptions.push(
            "class map: assume the nearest preceding class indices allowed by the confirmed declaration"
                .to_owned(),
        );
        Ok(())
    }

    fn readings(&self, body: usize, index: i64) -> Result<HashMap<i64, usize>, CodecError> {
        const NEG_LARGEST_MOVE_DOWN: i64 = -LARGEST_MOVE_DOWN;
        let payload = self.payload;
        let bytes = opening(payload, body);
        let mut readings = HashMap::<i64, usize>::new();
        let Some(occurrences) = self.index.openings.get(bytes) else {
            return Ok(readings);
        };
        let supported = self.feature_support(index, bytes)?;
        if supported > 0 {
            readings.insert(0, supported);
        }
        let first = occurrences.partition_point(|&at| at < body);
        let considered = occurrences[first..].len().min(MAX_OPENING_OCCURRENCES);
        self.charge(u64_from_index(considered))?;
        for &at in occurrences[first..].iter().take(MAX_OPENING_OCCURRENCES) {
            let Some(tag_at) = at.checked_sub(2).filter(|&tag_at| tag_at > body) else {
                continue;
            };
            let Some(word) = View::u16_le_at(payload, tag_at) else {
                continue;
            };
            if !is_class_token(word) {
                continue;
            }
            let shift = sub(i64::from(word & !CLASS_TAG_BIT), index)?;
            let named = add(index, shift)?;
            if (NEG_LARGEST_MOVE_DOWN..=LARGEST_MOVE_UP).contains(&shift)
                && named >= 0
                && (shift == 0 || !self.known.contains_key(&named))
            {
                let entry = readings.entry(shift).or_default();
                *entry = entry.checked_add(1).ok_or_else(count_overflow)?;
            }
        }
        Ok(readings)
    }

    /// Tags `0x8000 | index` after `body` followed by `bytes`.
    fn recurrences(&self, index: i64, body: usize, bytes: &[u8]) -> Result<usize, CodecError> {
        let in_features = self.feature_support(index, bytes)?;
        let Some(sites) = usize::try_from(index)
            .ok()
            .and_then(|key| self.index.tags.get(key))
        else {
            return Ok(in_features);
        };
        let first = sites.partition_point(|&at| at <= body);
        let tail = &sites[first..];
        self.charge(u64_from_index(tail.len()))?;
        let in_payload = tail
            .iter()
            .filter(|&&at| {
                at.checked_add(2)
                    .is_some_and(|body_at| clipped(self.payload, body_at, OPENING_LEN) == bytes)
            })
            .count();
        in_features
            .checked_add(in_payload)
            .ok_or_else(count_overflow)
    }

    /// Tags `0x8000 | index` in the feature stream that are followed by the unique
    /// opening `bytes`: objects of the class that holds `index`.
    fn feature_support(&self, index: i64, bytes: &[u8]) -> Result<usize, CodecError> {
        let Some(sites) = self.index.feature_openings.get(bytes) else {
            return Ok(0);
        };
        let Some(tag) = u16::try_from(index)
            .ok()
            .filter(|index| index & CLASS_TAG_BIT == 0)
            .map(|index| index | CLASS_TAG_BIT)
        else {
            return Ok(0);
        };
        let considered = sites.len().min(MAX_OPENING_OCCURRENCES);
        self.charge(u64_from_index(considered))?;
        Ok(sites
            .iter()
            .take(MAX_OPENING_OCCURRENCES)
            .filter(|&&at| {
                at.checked_sub(2)
                    .is_some_and(|tag_at| View::u16_le_at(self.features, tag_at) == Some(tag))
            })
            .count())
    }

    fn site_occurrences(&self, at: usize) -> Result<usize, CodecError> {
        const PATTERN_LEN: usize = 2 + OPENING_LEN;
        let payload = self.payload;
        let pattern = clipped(payload, at, PATTERN_LEN);
        let second = at.checked_add(1).ok_or_else(count_overflow)?;
        let key = tag_key(payload[at], payload[second]);
        let mut count = 0_usize;
        let sites = &self.index.tags[key];
        let start = sites.partition_point(|&site| site < at);
        let mut scanned = 0_usize;
        let mut free = at;
        for &site in &sites[start..] {
            scanned = scanned.checked_add(1).ok_or_else(count_overflow)?;
            if site < free
                || site
                    .checked_add(pattern.len())
                    .and_then(|end| payload.get(site..end))
                    != Some(pattern)
            {
                continue;
            }
            count = count.checked_add(1).ok_or_else(count_overflow)?;
            if count >= MIN_REFERENCE_SITE_OCCURRENCES {
                break;
            }
            free = site.checked_add(pattern.len()).ok_or_else(count_overflow)?;
        }
        self.charge(u64_from_index(scanned))?;
        Ok(count)
    }

    fn anchors(&self, body: usize) -> u32 {
        (FIRST_ANCHOR_OFFSET..=LAST_ANCHOR_OFFSET)
            .filter(|&offset| body.checked_add(offset).is_some_and(|pos| self.event(pos)))
            .fold(0_u32, |mask, offset| {
                u32::try_from(offset)
                    .ok()
                    .and_then(|shift| 1_u32.checked_shl(shift))
                    .map_or(mask, |bit| mask | bit)
            })
    }

    fn event(&self, at: usize) -> bool {
        let payload = self.payload;
        let Some(end) = at.checked_add(3) else {
            return false;
        };
        if end > payload.len() {
            return false;
        }
        if payload[at..end] == STRING_MARKER
            || self
                .index
                .declarations
                .binary_search_by_key(&at, |declaration| declaration.offset)
                .is_ok()
        {
            return true;
        }
        View::u16_le_at(payload, at).is_some_and(|word| {
            is_class_token(word) && self.known.contains_key(&i64::from(word & !CLASS_TAG_BIT))
        })
    }
}

fn first_anchor(anchors: u32) -> usize {
    const FALLBACK_ANCHOR_OFFSET: usize = LAST_ANCHOR_OFFSET + 1;
    usize::try_from(anchors.trailing_zeros()).unwrap_or(FALLBACK_ANCHOR_OFFSET)
}

fn dominant_shift(readings: &HashMap<i64, usize>) -> Option<i64> {
    let mut counts = readings
        .iter()
        .map(|(&shift, &count)| (count, shift))
        .collect::<Vec<_>>();
    counts.sort_unstable_by(|left, right| right.cmp(left));
    let &(best, shift) = counts.first()?;
    let runner_up = counts.get(1).map_or(0, |&(count, _)| count);
    (best >= MIN_MOVE_SUPPORT && best >= runner_up.checked_mul(MOVE_DOMINANCE)?).then_some(shift)
}

fn declared_first_index(payload: &[u8]) -> Option<i64> {
    const MARKED_STRING_LEN: usize = 2 + STRING_MARKER.len();
    let declarations = class_declarations(payload).collect::<Vec<_>>();
    let position = declarations
        .iter()
        .position(|declaration| declaration.name == NAME_CLASS)?;
    let name = declarations.get(position)?.body()?;
    let mut at = text_range(payload, name)?.end;
    let before = i64::try_from(position)
        .ok()?
        .checked_mul(DECLARATION_INDICES)?;
    while at.checked_add(MARKED_STRING_LEN)? <= payload.len() {
        let word = View::u16_le_at(payload, at)?;
        let marker_start = at.checked_add(2)?;
        let marker_end = marker_start.checked_add(STRING_MARKER.len())?;
        if is_class_token(word) && payload.get(marker_start..marker_end) == Some(&STRING_MARKER[..])
        {
            let first = i64::from(word & !CLASS_TAG_BIT).checked_sub(before)?;
            return (0..=HIGHEST_DECLARED_FIRST_INDEX)
                .contains(&first)
                .then_some(first);
        }
        at = at.checked_add(1)?;
    }
    None
}

fn name_tag_first_index(payload: &[u8]) -> Option<i64> {
    let mut counts = Vec::<(u8, usize)>::new();
    let mut at = 0_usize;
    while at.checked_add(5)? <= payload.len() {
        let index = payload[at];
        let at1 = at.checked_add(1)?;
        let at2 = at.checked_add(2)?;
        let at5 = at.checked_add(5)?;
        if (1..=HIGHEST_NAME_TAG_INDEX).contains(&index)
            && payload[at1] == 0x80
            && payload[at2..at5] == STRING_MARKER
        {
            match counts.iter_mut().find(|(found, _)| *found == index) {
                Some((_, count)) => *count = count.checked_add(1)?,
                None => counts.push((index, 1)),
            }
            at = at5;
        } else {
            at = at1;
        }
    }
    let mut best: Option<(u8, usize)> = None;
    for &(index, count) in &counts {
        if best.is_none_or(|(_, most)| count > most) {
            best = Some((index, count));
        }
    }
    best.and_then(|(index, _)| i64::from(index).checked_sub(NAME_CLASS_ABOVE_FIRST_INDEX))
}

pub(crate) fn first_map_index(payload: &[u8]) -> u32 {
    name_tag_first_index(payload)
        .or_else(|| declared_first_index(payload))
        .and_then(|first| u32::try_from(first).ok())
        .or_else(|| u32::try_from(FALLBACK_FIRST_INDEX).ok())
        .unwrap_or_default()
}

fn class_declarations(payload: &[u8]) -> impl Iterator<Item = Declaration<'_>> {
    declarations(payload)
        .filter(|declaration| declaration.schema < SCHEMA_LIMIT && declaration.is_distinct())
}

fn opening(payload: &[u8], body: usize) -> &[u8] {
    clipped(payload, body, OPENING_LEN)
}

pub(crate) fn clipped(payload: &[u8], at: usize, len: usize) -> &[u8] {
    let start = at.min(payload.len());
    let end = at
        .checked_add(len)
        .map_or(payload.len(), |end| end.min(payload.len()));
    &payload[start..end]
}

fn distinct_bytes(bytes: &[u8]) -> bool {
    bytes
        .first()
        .is_some_and(|first| bytes.iter().any(|byte| byte != first))
}

fn tag_key(low: u8, high: u8) -> usize {
    usize::from(high & 0x7f) << 8 | usize::from(low)
}

fn add(left: i64, right: i64) -> Result<i64, CodecError> {
    left.checked_add(right).ok_or_else(count_overflow)
}

fn sub(left: i64, right: i64) -> Result<i64, CodecError> {
    left.checked_sub(right).ok_or_else(count_overflow)
}

#[cfg(test)]
mod tests;
