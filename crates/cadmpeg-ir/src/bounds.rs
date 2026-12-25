// SPDX-License-Identifier: Apache-2.0
//! The two depth bounds of a CADIR document (§2.5).
//!
//! A document nests at most [`MAX_DOCUMENT_DEPTH`] levels of JSON, the root
//! object included: a scalar is no level, and an array or object is one more
//! than its deepest member. An expression's tree is at most
//! [`MAX_EXPRESSION_DEPTH`] levels deep: a leaf is one level, and a node is
//! one more than its deepest operand. Neither bound is a setting (§2.8).
//!
//! Reading refuses text that passes the document bound before a parser
//! recurses into it ([`admit_text`]), and refuses an expression past its
//! bound where it parses one. The decode wrapper gives up each record a
//! decoder states past a bound: it finds them with [`Measure`] while it
//! writes the document's canonical JSON for the content digest.

use std::cell::Cell;
use std::collections::BTreeMap;
use std::io::{self, Write};

/// The deepest JSON a CADIR document holds, the root object included.
// resource-cap: MAX_DOCUMENT_DEPTH = 1
pub const MAX_DOCUMENT_DEPTH: usize = 128;

/// The deepest expression tree a CADIR document holds, a leaf being one level.
// resource-cap: MAX_EXPRESSION_DEPTH = 1
pub const MAX_EXPRESSION_DEPTH: usize = 64;

pub(crate) const DIGEST_WALK_DEPTH: u64 = 256;

/// Reads `text` as one JSON value of `T`, as [`deserializer`] admits it.
///
/// # Errors
///
/// Refuses text past the bound, and returns the error of `T` or of trailing
/// text.
pub(crate) fn read_json<'a, T: serde::Deserialize<'a>>(
    text: &'a str,
) -> Result<T, serde_json::Error> {
    let mut deserializer = deserializer(text)?;
    let value = T::deserialize(&mut deserializer)?;
    deserializer.end()?;
    Ok(value)
}

/// A parser of `text`. Text that nests deeper than [`MAX_DOCUMENT_DEPTH`] is
/// refused before a parser recurses into it, and the parser keeps no
/// recursion limit of its own, so a document at the bound reads. The caller
/// checks for trailing text with [`serde_json::Deserializer::end`].
///
/// # Errors
///
/// Refuses text past the bound.
pub(crate) fn deserializer(
    text: &str,
) -> Result<serde_json::Deserializer<serde_json::de::StrRead<'_>>, serde_json::Error> {
    admit_text(text).map_err(serde::de::Error::custom)?;
    let mut deserializer = serde_json::Deserializer::from_str(text);
    deserializer.disable_recursion_limit();
    Ok(deserializer)
}

fn admit_text(text: &str) -> Result<(), String> {
    if text_depth(text) > MAX_DOCUMENT_DEPTH {
        return Err(format!(
            "the document nests deeper than the {MAX_DOCUMENT_DEPTH} levels of a CADIR document"
        ));
    }
    Ok(())
}

const fn build_delim_table(comma: bool, line: bool) -> [bool; 256] {
    let mut table = [false; 256];
    let mut i = 0;
    while i < 256 {
        table[i] = matches!(i, 0x22 | 0x7b | 0x5b | 0x7d | 0x5d)
            || (comma && i == 0x2c)
            || (line && i == 0x0a);
        i += 1;
    }
    table
}

const DEEP_DELIM: [bool; 256] = build_delim_table(false, false);

const DEEP_LINE_DELIM: [bool; 256] = build_delim_table(false, true);

const SHALLOW_DELIM: [bool; 256] = build_delim_table(true, true);

fn leading_spaces(bytes: &[u8]) -> usize {
    bytes.iter().position(|&b| b != b' ').unwrap_or(bytes.len())
}

/// The depth of JSON text (§2.5), read without parsing it.
pub(crate) fn text_depth(text: &str) -> usize {
    let bytes = text.as_bytes();
    let mut pos = 0;
    let mut depth = 0_usize;
    let mut deepest = 0_usize;
    while pos < bytes.len() {
        while pos < bytes.len() && !DEEP_DELIM[usize::from(bytes[pos])] {
            pos += 1;
        }
        if pos >= bytes.len() {
            break;
        }
        match bytes[pos] {
            b'"' => {
                pos += 1;
                let mut terminated = false;
                while let Some(hit) = memchr::memchr2(b'"', b'\\', &bytes[pos..]) {
                    if bytes[pos + hit] == b'\\' {
                        pos += hit + 2;
                        if pos >= bytes.len() {
                            pos = bytes.len();
                            break;
                        }
                    } else {
                        pos += hit + 1;
                        terminated = true;
                        break;
                    }
                }
                if !terminated {
                    pos = bytes.len();
                }
            }
            b'{' | b'[' => {
                depth += 1;
                deepest = deepest.max(depth);
                pos += 1;
            }
            b'}' | b']' => {
                if let Some(next) = depth.checked_sub(1) {
                    depth = next;
                }
                pos += 1;
            }
            _ => {
                pos += 1;
            }
        }
    }
    deepest
}

#[derive(Debug, Default)]
struct Scan {
    depth: usize,
    string: bool,
    escaped: bool,
}

impl Scan {
    fn byte(&mut self, byte: u8) {
        if self.string {
            if self.escaped {
                self.escaped = false;
            } else if byte == b'\\' {
                self.escaped = true;
            } else if byte == b'"' {
                self.string = false;
            }
            return;
        }
        match byte {
            b'"' => self.string = true,
            b'{' | b'[' => self.depth += 1,
            b'}' | b']' => {
                if let Some(depth) = self.depth.checked_sub(1) {
                    self.depth = depth;
                }
            }
            _ => {}
        }
    }
}

thread_local! {
    static EXPRESSION_PAST: Cell<bool> = const { Cell::new(false) };
}

pub(crate) fn note_expression_past() {
    EXPRESSION_PAST.with(|past| past.set(true));
}

pub(crate) fn take_expression_past() -> bool {
    EXPRESSION_PAST.with(|past| past.replace(false))
}

#[inline]
fn expression_noted() -> bool {
    EXPRESSION_PAST.with(Cell::get)
}

#[derive(Debug, Clone, Copy)]
enum Balanced {
    /// One value, a stored native record's text, that nests `depth`
    /// containers.
    Value { depth: usize },
    /// `count` whole records of the arena being written, separated as the
    /// pretty writer separates them, none of which nests more than `depth`
    /// containers.
    Records { depth: usize, count: usize },
}

thread_local! {
    static BALANCED: Cell<Option<(usize, Balanced)>> = const { Cell::new(None) };
}

pub(crate) fn note_balanced(len: usize, depth: usize) {
    BALANCED.with(|balanced| balanced.set(Some((len, Balanced::Value { depth }))));
}

pub(crate) fn note_records(len: usize, depth: usize, count: usize) {
    BALANCED.with(|balanced| balanced.set(Some((len, Balanced::Records { depth, count }))));
}

pub(crate) fn clear_balanced() {
    BALANCED.with(|balanced| balanced.set(None));
}

#[inline]
fn balanced_noted() -> bool {
    BALANCED.with(|balanced| balanced.get().is_some())
}

fn take_balanced(len: usize) -> Option<Balanced> {
    BALANCED.with(|balanced| match balanced.get() {
        Some((noted, stated)) if noted == len => {
            balanced.set(None);
            Some(stated)
        }
        _ => None,
    })
}

thread_local! {
    static EXPRESSION_REFUSED: Cell<bool> = const { Cell::new(false) };
}

/// Notes that the text of an expression deeper than
/// [`MAX_EXPRESSION_DEPTH`] was refused. The CADIR reader gives up the record
/// that holds it as undecoded (§3.3).
pub(crate) fn note_expression_refused() {
    EXPRESSION_REFUSED.with(|refused| refused.set(true));
}

pub(crate) fn take_expression_refused() -> bool {
    EXPRESSION_REFUSED.with(|refused| refused.replace(false))
}

/// The depth bound of §2.5 that a record or a document passes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Bound {
    /// [`MAX_DOCUMENT_DEPTH`].
    Document,
    /// [`MAX_EXPRESSION_DEPTH`].
    Expression,
}

impl Bound {
    pub(crate) fn describe(self) -> String {
        match self {
            Self::Document => {
                format!("nests deeper than the {MAX_DOCUMENT_DEPTH} levels of a CADIR document")
            }
            Self::Expression => format!(
                "holds an expression deeper than the {MAX_EXPRESSION_DEPTH} levels of an expression"
            ),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Place {
    /// `home.arena[index]`, `home` being `geometry`, `model`, `design` or
    /// `process`.
    Home {
        home: String,
        arena: String,
        index: usize,
    },
    /// `native.codec.arena[index]`.
    Native {
        codec: String,
        arena: String,
        index: usize,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Outside {
    pub(crate) field: String,
    pub(crate) entry: Option<usize>,
}

#[derive(Debug, Default)]
pub(crate) struct Measured {
    pub(crate) records: BTreeMap<Place, Bound>,
    pub(crate) outside: BTreeMap<Outside, Bound>,
}

const HOMES: [&str; 4] = ["geometry", "model", "design", "process"];

#[derive(Debug)]
struct Level {
    array: bool,
    key: Vec<u8>,
    index: usize,
    expect_key: bool,
}

const FOLLOWED: usize = 4;

const KEYED: usize = 3;

#[derive(Debug, Default)]
struct Places {
    /// The containers of the first [`FOLLOWED`] levels open at this point.
    levels: Vec<Level>,
    found: Measured,
}

impl Places {
    fn record_level(&self) -> Option<usize> {
        let root = self.levels.first()?;
        if HOMES.iter().any(|home| home.as_bytes() == root.key) {
            Some(3)
        } else if root.key == b"native" {
            Some(4)
        } else {
            None
        }
    }

    fn place(&self) -> Option<Place> {
        let level = self.record_level()?;
        let array = self.levels.get(level - 1).filter(|array| array.array)?;
        let text = |at: usize| String::from_utf8_lossy(&self.levels[at].key).into_owned();
        Some(if level == 3 {
            let (home, arena) = (text(0), text(1));
            crate::give_up::Arena::home(&home, &arena)?;
            Place::Home {
                home,
                arena,
                index: array.index,
            }
        } else {
            Place::Native {
                codec: text(1),
                arena: text(2),
                index: array.index,
            }
        })
    }

    fn mark(&mut self, bound: Bound) {
        match self.place() {
            Some(place) => {
                self.found.records.entry(place).or_insert(bound);
            }
            None => {
                let outside = self.outside();
                self.found.outside.entry(outside).or_insert(bound);
            }
        }
    }

    fn outside(&self) -> Outside {
        let key = |at: usize| {
            self.levels
                .get(at)
                .filter(|level| !level.array)
                .map(|level| String::from_utf8_lossy(&level.key).into_owned())
        };
        let root = key(0).unwrap_or_default();
        let member = (HOMES.contains(&root.as_str()) || root == "native")
            .then(|| key(1))
            .flatten();
        match member {
            Some(member) => Outside {
                field: format!("{root}.{member}"),
                entry: self
                    .levels
                    .get(2)
                    .filter(|level| level.array)
                    .map(|level| level.index),
            },
            None => Outside {
                field: root,
                entry: None,
            },
        }
    }

    fn member_ends(&mut self, depth: usize) {
        if (1..=2).contains(&depth)
            && self.levels.get(depth - 1).is_some_and(|level| !level.array)
            && take_expression_past()
        {
            self.mark(Bound::Expression);
        }
    }

    fn element_ends(&mut self, depth: usize) {
        if self.record_level() == Some(depth)
            && self.levels.len() == depth
            && take_expression_past()
        {
            self.mark(Bound::Expression);
        }
    }
}

const PENDING_BYTES: usize = 64 * 1024;

pub(crate) trait Sink {
    fn take(&mut self, bytes: &[u8]);
}

impl Sink for Vec<u8> {
    fn take(&mut self, bytes: &[u8]) {
        self.extend_from_slice(bytes);
    }
}

impl Sink for io::Sink {
    fn take(&mut self, _bytes: &[u8]) {}
}

impl<S: Sink + ?Sized> Sink for &mut S {
    fn take(&mut self, bytes: &[u8]) {
        (**self).take(bytes);
    }
}

#[derive(Debug, Clone, Copy)]
enum Line {
    /// Reading each delimiter of the line.
    Read,
    /// Passing over the rest of a line in which nothing the measure finds
    /// can show.
    Skip,
    /// Counting the indentation that starts a line: the spaces so far.
    Indent(usize),
}

pub(crate) struct Measure<S> {
    inner: S,
    /// Bytes written and not yet read and passed on: the first `held`.
    pending: Box<[u8]>,
    held: usize,
    scan: Scan,
    line: Line,
    places: Places,
    /// The string being written is a key of the innermost level.
    in_key: bool,
}

impl<S: Sink> Measure<S> {
    pub(crate) fn new(inner: S) -> Self {
        take_expression_past();
        clear_balanced();
        Self {
            inner,
            pending: std::iter::repeat_n(0, PENDING_BYTES).collect(),
            held: 0,
            scan: Scan::default(),
            line: Line::Read,
            places: Places {
                levels: Vec::with_capacity(FOLLOWED),
                found: Measured::default(),
            },
            in_key: false,
        }
    }

    pub(crate) fn finish(mut self) -> Measured {
        self.pass_pending();
        if take_expression_past() {
            self.places
                .found
                .outside
                .entry(Outside {
                    field: String::new(),
                    entry: None,
                })
                .or_insert(Bound::Expression);
        }
        self.places.found
    }

    fn record_level(&self) -> Option<usize> {
        self.places.record_level()
    }

    fn mark(&mut self, bound: Bound) {
        self.places.mark(bound);
    }

    fn member_ends(&mut self, depth: usize) {
        self.places.member_ends(depth);
    }

    fn element_ends(&mut self, depth: usize) {
        self.places.element_ends(depth);
    }

    fn pass_pending(&mut self) {
        if self.held == 0 {
            return;
        }
        let pending = std::mem::take(&mut self.pending);
        self.scan_bytes(&pending[..self.held]);
        self.inner.take(&pending[..self.held]);
        self.pending = pending;
        self.held = 0;
    }

    fn passes_over(&self, level: usize) -> bool {
        level < MAX_DOCUMENT_DEPTH
            && (level > FOLLOWED || (level == FOLLOWED && self.record_level() != Some(FOLLOWED)))
    }

    fn scan_bytes(&mut self, mut bytes: &[u8]) {
        while !bytes.is_empty() {
            match self.line {
                Line::Read => {}
                Line::Skip => {
                    let Some(end) = memchr::memchr(b'\n', bytes) else {
                        return;
                    };
                    bytes = &bytes[end + 1..];
                    self.line = Line::Indent(0);
                    continue;
                }
                Line::Indent(spaces) => {
                    let run = leading_spaces(bytes);
                    let spaces = spaces + run;
                    bytes = &bytes[run..];
                    let Some(&first) = bytes.first() else {
                        self.line = Line::Indent(spaces);
                        return;
                    };
                    let level = spaces / 2;
                    if self.passes_over(level) {
                        self.line = Line::Skip;
                    } else {
                        self.line = Line::Read;
                        self.scan.depth = level + usize::from(matches!(first, b'}' | b']'));
                    }
                    continue;
                }
            }
            if self.scan.string {
                if self.scan.escaped {
                    self.scan.escaped = false;
                    if self.in_key {
                        if let Some(level) = self.places.levels.last_mut() {
                            level.key.push(bytes[0]);
                        }
                    }
                    bytes = &bytes[1..];
                    continue;
                }
                match memchr::memchr2(b'"', b'\\', bytes) {
                    None => {
                        if self.in_key {
                            if let Some(level) = self.places.levels.last_mut() {
                                level.key.extend_from_slice(bytes);
                            }
                        }
                        return;
                    }
                    Some(pos) => {
                        if self.in_key {
                            if let Some(level) = self.places.levels.last_mut() {
                                level.key.extend_from_slice(&bytes[..pos]);
                            }
                        }
                        if bytes[pos] == b'\\' {
                            if self.in_key {
                                if let Some(level) = self.places.levels.last_mut() {
                                    level.key.push(b'\\');
                                    if pos + 1 < bytes.len() {
                                        level.key.push(bytes[pos + 1]);
                                    }
                                }
                            }
                            if pos + 1 < bytes.len() {
                                bytes = &bytes[pos + 2..];
                            } else {
                                self.scan.escaped = true;
                                return;
                            }
                        } else {
                            self.scan.string = false;
                            self.in_key = false;
                            bytes = &bytes[pos + 1..];
                        }
                    }
                }
                continue;
            }

            if self.scan.depth > FOLLOWED {
                let mut pos = 0;
                while pos < bytes.len() {
                    while pos < bytes.len() && !DEEP_LINE_DELIM[usize::from(bytes[pos])] {
                        pos += 1;
                    }
                    if pos >= bytes.len() {
                        return;
                    }
                    let byte = bytes[pos];
                    pos += 1;
                    match byte {
                        b'\n' => {
                            self.line = Line::Indent(0);
                            bytes = &bytes[pos..];
                            break;
                        }
                        b'"' => {
                            self.scan.string = true;
                            bytes = &bytes[pos..];
                            break;
                        }
                        b'{' | b'[' => {
                            self.scan.depth += 1;
                            if self.scan.depth > MAX_DOCUMENT_DEPTH {
                                self.mark(Bound::Document);
                            }
                        }
                        b'}' | b']' => {
                            self.scan.depth -= 1;
                            if self.scan.depth <= FOLLOWED {
                                bytes = &bytes[pos..];
                                break;
                            }
                        }
                        _ => {}
                    }
                    if pos >= bytes.len() {
                        return;
                    }
                }
                continue;
            }

            let mut pos = 0;
            while pos < bytes.len() && !SHALLOW_DELIM[usize::from(bytes[pos])] {
                pos += 1;
            }
            if pos >= bytes.len() {
                return;
            }
            let byte = bytes[pos];
            bytes = &bytes[pos + 1..];
            if byte == b'\n' {
                self.line = Line::Indent(0);
            } else {
                self.outside_delim(byte);
            }
        }
    }

    fn outside_delim(&mut self, byte: u8) {
        self.scan.byte(byte);
        let followed = self.places.levels.len() == self.scan.depth;
        match byte {
            b'"' => {
                let keyed = followed && self.places.levels.len() <= KEYED;
                if let Some(level) = self
                    .places
                    .levels
                    .last_mut()
                    .filter(|level| keyed && level.expect_key)
                {
                    level.expect_key = false;
                    level.key.clear();
                    self.in_key = true;
                }
            }
            b'{' | b'[' => {
                if self.scan.depth > MAX_DOCUMENT_DEPTH {
                    self.mark(Bound::Document);
                }
                if self.places.levels.len() + 1 == self.scan.depth
                    && self.places.levels.len() < FOLLOWED
                {
                    self.places.levels.push(Level {
                        array: byte == b'[',
                        key: Vec::new(),
                        index: 0,
                        expect_key: byte == b'{',
                    });
                }
            }
            b'}' | b']' => {
                let closed = self.scan.depth + 1;
                if self.places.levels.len() == closed {
                    if byte == b']' {
                        self.element_ends(closed);
                    } else {
                        self.member_ends(closed);
                    }
                    self.places.levels.pop();
                }
            }
            b',' if followed => {
                self.element_ends(self.scan.depth);
                self.member_ends(self.scan.depth);
                if let Some(level) = self.places.levels.last_mut() {
                    if level.array {
                        level.index += 1;
                    } else {
                        level.expect_key = true;
                    }
                }
            }
            _ => {}
        }
    }
}

impl<S: Sink> Measure<S> {
    fn passes_records(&mut self, depth: usize, count: usize) -> bool {
        let level = self.scan.depth;
        if count == 0 || level + depth > MAX_DOCUMENT_DEPTH || expression_noted() {
            return false;
        }
        if level > FOLLOWED {
            return true;
        }
        let at_arena = self.record_level() == Some(level)
            && self.places.levels.len() == level
            && self.places.levels.last().is_some_and(|arena| arena.array);
        if !at_arena {
            return false;
        }
        if let Some(arena) = self.places.levels.last_mut() {
            arena.index += count - 1;
        }
        true
    }

    #[inline(never)]
    fn take(&mut self, buf: &[u8]) {
        let noted = expression_noted();
        if noted && self.held > 0 {
            take_expression_past();
            self.pass_pending();
            note_expression_past();
        }
        if let Some(stated) = take_balanced(buf.len()) {
            self.pass_pending();
            if let Line::Indent(spaces) = self.line {
                self.line = Line::Read;
                self.scan.depth = spaces / 2;
            }
            let read = matches!(self.line, Line::Read) && !self.scan.string;
            match stated {
                Balanced::Value { depth } if read && self.scan.depth >= FOLLOWED => {
                    self.inner.take(buf);
                    if self.scan.depth + depth > MAX_DOCUMENT_DEPTH {
                        self.mark(Bound::Document);
                    }
                    return;
                }
                Balanced::Records { depth, count } if read && self.passes_records(depth, count) => {
                    self.inner.take(buf);
                    return;
                }
                Balanced::Value { .. } | Balanced::Records { .. } => {}
            }
        }
        if buf.len() >= PENDING_BYTES {
            self.pass_pending();
            self.scan_bytes(buf);
            self.inner.take(buf);
            return;
        }
        if buf.len() > PENDING_BYTES - self.held {
            self.pass_pending();
        }
        self.hold(buf);
        if noted || self.held == PENDING_BYTES {
            self.pass_pending();
        }
    }

    #[inline]
    fn hold(&mut self, buf: &[u8]) {
        let end = self.held + buf.len();
        let held = &mut self.pending[self.held..end];
        if buf.len() <= 8 {
            for (held, &byte) in held.iter_mut().zip(buf) {
                *held = byte;
            }
        } else {
            held.copy_from_slice(buf);
        }
        self.held = end;
    }
}

impl<S: Sink> Write for Measure<S> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.write_all(buf).map(|()| buf.len())
    }

    #[inline]
    fn write_all(&mut self, buf: &[u8]) -> io::Result<()> {
        if buf.len() <= PENDING_BYTES - self.held && !expression_noted() && !balanced_noted() {
            self.hold(buf);
        } else {
            self.take(buf);
        }
        Ok(())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[derive(Debug)]
pub(crate) struct Unstated {
    pub(crate) field: String,
    pub(crate) what: String,
}

/// States each value of `outside`, which belongs to no record and passes a
/// bound, as the value it takes when unstated (§2.4). An entry of the name
/// table states its native name alone, or is removed where it has none
/// (§5.7); any other field takes its value in the empty document.
///
/// # Errors
///
/// [`CodecError::Malformed`] where the document does not read back from its
/// JSON.
pub(crate) fn unstate_outside(
    ir: &mut crate::document::CadIr,
    outside: &BTreeMap<Outside, Bound>,
) -> Result<Vec<Unstated>, cadmpeg_core::CodecError> {
    let mut unstated = Vec::new();
    let mut fields = Vec::new();
    let mut names = None;
    for (place, bound) in outside.iter().rev() {
        let what = match (place.field.as_str(), place.entry) {
            ("design.names", Some(entry)) => {
                let (keys, entries) = names.get_or_insert_with(|| {
                    let entries = ir.design.names.entries();
                    (entries.keys().cloned().collect::<Vec<_>>(), entries.clone())
                });
                let Some(entity) = keys.get(entry) else {
                    continue;
                };
                let Some(stated) = entries.get_mut(entity) else {
                    continue;
                };
                let what = if stated.native.is_some() {
                    stated.name = None;
                    format!(
                        "the name of {} with its native name alone, since its name {}",
                        entity.id(),
                        bound.describe()
                    )
                } else {
                    entries.remove(entity);
                    format!(
                        "no name of {}, since its name {}",
                        entity.id(),
                        bound.describe()
                    )
                };
                what
            }
            (field, _) => {
                fields.push(field);
                format!("the unstated value of a field that {}", bound.describe())
            }
        };
        unstated.push(Unstated {
            field: place.field.clone(),
            what,
        });
    }
    if let Some((_, entries)) = names {
        ir.design.names = entries.into();
    }
    unstate(ir, &fields)?;
    Ok(unstated)
}

fn unstate(
    ir: &mut crate::document::CadIr,
    fields: &[&str],
) -> Result<(), cadmpeg_core::CodecError> {
    if fields.is_empty() {
        return Ok(());
    }
    let malformed = |error: String| cadmpeg_core::CodecError::Malformed(error);
    let mut document = crate::hash::finite_json::to_json_value(&*ir)
        .map_err(|error| malformed(error.to_string()))?;
    let empty = crate::hash::finite_json::to_json_value(&crate::document::CadIr::empty())
        .map_err(|error| malformed(error.to_string()))?;
    for field in fields {
        let pointer = format!("/{}", field.replace('.', "/"));
        let unstated = empty.pointer(&pointer).cloned();
        let Some((parent, key)) = pointer.rsplit_once('/') else {
            continue;
        };
        let Some(parent) = document
            .pointer_mut(parent)
            .and_then(serde_json::Value::as_object_mut)
        else {
            continue;
        };
        match unstated {
            Some(value) => {
                parent.insert(key.to_owned(), value);
            }
            None => {
                parent.remove(key);
            }
        }
    }
    let decoded = cadmpeg_core::serde_erase::from_json_value(&document)
        .map_err(|error| malformed(error.to_string()))?;
    *ir = decoded;
    Ok(())
}

pub(crate) mod probe;

#[cfg(test)]
mod tests;
