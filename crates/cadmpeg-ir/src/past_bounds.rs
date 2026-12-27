// SPDX-License-Identifier: Apache-2.0
//! The records of a document past a depth bound of §2.5.
//!
//! The decode wrapper gives up each record a decoder states past a bound: it
//! finds them with [`Measure`] while it writes the document's canonical JSON
//! for the content digest, or with [`probe`] where no caller reads the digest.

use crate::bounds::{
    balanced_noted, build_delim_table, clear_balanced, expression_noted, note_expression_past,
    take_balanced, take_expression_past, Balanced,
};
use crate::document::CadIr;
use std::collections::BTreeMap;
use std::io::{self, Write};

use crate::bounds::{Bound, MAX_DOCUMENT_DEPTH};

pub(crate) mod probe;

const DEEP_LINE_DELIM: [bool; 256] = build_delim_table(false, true);

const SHALLOW_DELIM: [bool; 256] = build_delim_table(true, true);

fn leading_spaces(bytes: &[u8]) -> usize {
    bytes.iter().position(|&b| b != b' ').unwrap_or(bytes.len())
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

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Place {
    Home {
        home: String,
        arena: String,
        index: usize,
    },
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
            crate::arenas::Arena::home(&home, &arena)?;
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
    Read,
    Skip,
    Indent(usize),
}

pub(crate) struct Measure<S> {
    inner: S,
    pending: Box<[u8]>,
    held: usize,
    scan: Scan,
    line: Line,
    places: Places,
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

impl CadIr {
    pub(crate) fn record_at(
        &self,
        place: &crate::past_bounds::Place,
    ) -> Option<crate::arenas::Seed> {
        use crate::arenas::{Arena, Seed};
        use crate::past_bounds::Place;
        match place {
            Place::Home { home, arena, index } => {
                let id = match home.as_str() {
                    "geometry" => self.geometry.id_at(arena, *index),
                    "model" => self.model.id_at(arena, *index),
                    "design" => self.design.id_at(arena, *index),
                    "process" => self.process.id_at(arena, *index),
                    _ => None,
                }?;
                Some(Seed {
                    arena: Arena::home(home, arena)?,
                    id,
                })
            }
            Place::Native {
                codec,
                arena,
                index,
            } => Some(Seed {
                id: self.native.id_at(codec, arena, *index)?,
                arena: Arena::Native {
                    codec: codec.clone(),
                    arena: arena.clone(),
                },
            }),
        }
    }
}

#[cfg(test)]
mod tests;
