// SPDX-License-Identifier: Apache-2.0
//! USDA text emission: indentation, names, strings, and numbers.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Bound;

use cadmpeg_core::text::plain_if_exact;
use cadmpeg_ir::codec::taken_names::TakenNames;

use crate::text::grammar::{scan_path_targets, scan_prim_head, STORED};
use crate::text::syntax::{Numbers, Packed, Value};
use cadmpeg_ir::math::normalize_zero;

const INDENT: usize = 4;
const CHUNK_LIMIT: usize = 8 << 20;
const LARGEST_PLAIN: f64 = 1e15;
const SMALLEST_PLAIN: f64 = 1e-5;
const VALUES_PER_LINE: usize = 8;
const VALUES_PER_CHUNK: usize = 512 * VALUES_PER_LINE;
const FORMAT_WINDOW: usize = 8;

const PAST_RANGE_POINT: &str = "\0";

const PAST_RANGE_VALUE: &str = "\u{2}";

#[derive(Debug)]
struct Block {
    name: Option<String>,
    start: usize,
    past_range: bool,
    /// The points written in the block that binary32 rounds.
    rounded: usize,
}

#[derive(Debug, Default)]
pub(super) struct Finished {
    pub(super) text: String,
    pub(super) depth: usize,
    pub(super) has_physx_placeholders: bool,
    pub(super) prims: Vec<String>,
    pub(super) values: Vec<String>,
    pub(super) rounded: usize,
    pub(super) stored: Vec<Value>,
}

/// A text buffer with a nesting depth and the names of the open prims.
///
/// A named prim one of whose lines holds a point past the binary32 range is
/// left out when it closes, with its child prims, and its path is
/// recorded: its geometry needs the point. A line outside every named prim
/// that holds one, and an attribute line whose value is past the range, is
/// not written with the metadata block it opens, and the attribute takes
/// its fallback value (CADIR §3.4).
#[derive(Debug, Default)]
pub(super) struct Emitter {
    chunks: Vec<String>,
    past_len: usize,
    drained_len: usize,
    stream_rollback: bool,
    text: String,
    depth: usize,
    blocks: Vec<Block>,
    /// The prim name that the next opened block takes, where its head
    /// starts, and whether a line of its head holds a point past the
    /// binary32 range.
    pending: Option<(String, usize, bool)>,
    skipping: bool,
    left_out: Finished,
    stored: Option<Vec<Value>>,
}

impl Emitter {
    pub(crate) fn holding() -> Self {
        Self {
            stored: Some(Vec::new()),
            ..Self::default()
        }
    }

    pub(super) fn holds_arrays(&self) -> bool {
        self.stored.is_some()
    }

    pub(super) fn current_depth(&self) -> usize {
        self.depth
    }

    pub(super) fn properties_at_depth(
        depth: usize,
        holding: bool,
        write: impl FnOnce(&mut Self),
    ) -> Option<Finished> {
        let mut out = if holding {
            Self::holding()
        } else {
            Self::default()
        };
        out.depth = depth;
        write(&mut out);
        let mut finished = out.finish();
        if !finished.values.is_empty() {
            return None;
        }
        if holding {
            crate::usdc::write::compress_indices(&mut finished.stored);
        }
        finished.depth = depth;
        Some(finished)
    }

    pub(super) fn append(&mut self, properties: Finished) {
        self.left_out.has_physx_placeholders |= properties.has_physx_placeholders;
        match self.blocks.last_mut() {
            Some(block) => block.rounded += properties.rounded,
            None => self.left_out.rounded += properties.rounded,
        }
        if self.depth == properties.depth && self.stored.is_none() && !self.skipping {
            self.push_preformatted_owned(properties.text);
            return;
        }
        let strip = properties.depth * INDENT;
        let mut next = self.stored.as_ref().map_or(0, Vec::len);
        for line in properties.text.split_terminator('\n') {
            let mut stripped = line;
            for _ in 0..strip {
                if let Some(rest) = stripped.strip_prefix(' ') {
                    stripped = rest;
                } else {
                    break;
                }
            }
            if self.stored.is_some() {
                if let Some((before, after)) = stripped.split_once(STORED) {
                    let tail = after.trim_start_matches(|c: char| c.is_ascii_digit());
                    self.raw_line(&format!("{before}{STORED}{next}{tail}"));
                    next += 1;
                    continue;
                }
            }
            self.raw_line(stripped);
        }
        if let Some(stored) = &mut self.stored {
            stored.extend(properties.stored);
            debug_assert_eq!(stored.len(), next);
        }
    }

    pub(super) fn begin_layer(&mut self, header: &str) {
        debug_assert!(self.chunks.is_empty() && self.text.is_empty() && self.drained_len == 0);
        self.text.push_str(header);
    }
}

pub(super) struct ChunkedLayer {
    pub(super) chunks: Vec<String>,
    pub(super) meta: Finished,
    pub(super) stream_rollback: bool,
}

impl ChunkedLayer {
    pub(super) fn into_text(mut self) -> Finished {
        let text = if self.chunks.len() <= 1 {
            self.chunks.pop().unwrap_or_default()
        } else {
            let mut text = String::with_capacity(self.chunks.iter().map(String::len).sum());
            for chunk in self.chunks {
                text.push_str(&chunk);
            }
            text
        };
        Finished { text, ..self.meta }
    }
}

pub(super) struct StreamState {
    sink: cadmpeg_ir::hash::spooled::SpoolSink,
    skip_header: usize,
    holds_prims: bool,
    aborted: bool,
}

impl StreamState {
    pub(super) fn new(spool: &dyn cadmpeg_core::decode::Spool, header_len: usize) -> Self {
        Self {
            sink: cadmpeg_ir::hash::spooled::SpoolSink::new(spool),
            skip_header: header_len,
            holds_prims: false,
            aborted: false,
        }
    }

    fn note_chunk(&mut self, chunk: &str) {
        if self.holds_prims {
            return;
        }
        if self.skip_header >= chunk.len() {
            self.skip_header -= chunk.len();
            return;
        }
        if !chunk[self.skip_header..].trim().is_empty() {
            self.holds_prims = true;
        }
        self.skip_header = 0;
    }

    pub(super) fn flush_chunk(&mut self, chunk: String) {
        if self.aborted || chunk.is_empty() {
            return;
        }
        self.note_chunk(&chunk);
        self.sink
            .write_shared(std::sync::Arc::new(chunk.into_bytes()));
    }

    pub(super) fn is_aborted(&self) -> bool {
        self.aborted
    }

    pub(super) fn abort(&mut self) {
        self.aborted = true;
    }

    pub(super) fn finish(self) -> (cadmpeg_ir::hash::spooled::SpooledPayload, bool) {
        (self.sink.finish(), self.holds_prims)
    }
}

impl Emitter {
    pub(super) fn drain_to_stream(&mut self, stream: &mut StreamState, flush_text_if_large: bool) {
        if stream.aborted {
            return;
        }
        if self.stream_rollback
            || self.left_out.has_physx_placeholders
            || !self.left_out.prims.is_empty()
        {
            stream.abort();
            return;
        }
        if self.blocks.iter().any(|block| block.past_range)
            || self.pending.as_ref().is_some_and(|(_, _, head)| *head)
        {
            return;
        }
        if flush_text_if_large && self.text.len() >= CHUNK_LIMIT {
            self.flush_chunk();
        }
        if self.chunks.is_empty() {
            return;
        }
        for chunk in self.chunks.drain(..) {
            self.past_len -= chunk.len();
            self.drained_len += chunk.len();
            stream.flush_chunk(chunk);
        }
        debug_assert_eq!(self.past_len, 0);
    }

    pub(super) fn into_chunks(mut self) -> ChunkedLayer {
        if !self.text.is_empty() {
            self.chunks.push(self.text);
        }
        ChunkedLayer {
            chunks: self.chunks,
            meta: Finished {
                text: String::new(),
                depth: 0,
                stored: self.stored.unwrap_or_default(),
                ..self.left_out
            },
            stream_rollback: self.stream_rollback,
        }
    }
}

impl Emitter {
    pub(crate) fn finish(self) -> Finished {
        debug_assert_eq!(self.drained_len, 0, "cannot finish a drained Emitter");
        self.into_chunks().into_text()
    }

    fn total_len(&self) -> usize {
        self.drained_len + self.past_len + self.text.len()
    }

    fn flush_chunk(&mut self) {
        if !self.text.is_empty() {
            let chunk = std::mem::take(&mut self.text);
            self.past_len += chunk.len();
            self.chunks.push(chunk);
        }
    }

    fn push_preformatted_owned(&mut self, text: String) {
        if text.is_empty() {
            return;
        }
        if text.len() >= CHUNK_LIMIT {
            self.flush_chunk();
            self.past_len += text.len();
            self.chunks.push(text);
            return;
        }
        if self.text.len() + text.len() > CHUNK_LIMIT {
            self.flush_chunk();
            self.text = text;
            return;
        }
        self.text.push_str(&text);
    }

    fn truncate(&mut self, len: usize) {
        if len < self.drained_len {
            self.stream_rollback = true;
            return;
        }
        let local = len - self.drained_len;
        while local < self.past_len {
            if let Some(last) = self.chunks.pop() {
                self.past_len -= last.len();
                self.text = last;
            } else {
                break;
            }
        }
        self.text.truncate(local - self.past_len);
    }

    pub(crate) fn line(&mut self, content: &str) {
        if self.skipping {
            self.skipping = content != ")";
            return;
        }
        // Fast single-pass check: PAST_RANGE_POINT = 0, physx::MARK = 1, PAST_RANGE_VALUE = 2.
        // Multi-byte UTF-8 sequences never contain bytes <= 2.
        if content.as_bytes().iter().any(|&b| b <= 2) {
            self.left_out.has_physx_placeholders |= content.contains(super::physx::MARK);
            if content.contains(PAST_RANGE_POINT) {
                if let Some((_, _, head)) = &mut self.pending {
                    *head = true;
                } else if let Some(prim) = self
                    .blocks
                    .iter_mut()
                    .rev()
                    .find(|block| block.name.is_some())
                {
                    prim.past_range = true;
                } else {
                    self.leave_out(content);
                    return;
                }
            } else if content.contains(PAST_RANGE_VALUE) {
                self.leave_out(content);
                return;
            }
        }
        self.raw_line(content);
    }

    fn reserve(&mut self, additional: usize) {
        if self.text.len() >= CHUNK_LIMIT && self.text.len() + additional > self.text.capacity() {
            self.flush_chunk();
        }
    }

    fn raw_line(&mut self, content: &str) {
        let indent = self.depth * INDENT;
        self.reserve(indent + content.len() + 1);
        push_spaces(&mut self.text, indent);
        self.text.push_str(content);
        self.text.push('\n');
    }

    fn leave_out(&mut self, content: &str) {
        let head = content.split(" = ").next().unwrap_or(content).trim();
        let attribute = head.rsplit(' ').next().unwrap_or(head);
        let mut owner = self.path();
        if let Some((name, _, _)) = &self.pending {
            owner.push('/');
            owner.push_str(name);
        }
        self.left_out.values.push(if owner.is_empty() {
            attribute.to_owned()
        } else {
            format!("{owner}.{attribute}")
        });
        self.skipping = content.ends_with(" (");
    }

    pub(crate) fn rounded_point(&mut self) {
        match self.blocks.last_mut() {
            Some(block) => block.rounded += 1,
            None => self.left_out.rounded += 1,
        }
    }

    pub(crate) fn blank(&mut self) {
        self.reserve(1);
        self.text.push('\n');
    }

    fn outdent(&mut self) {
        if self.depth > 0 {
            self.depth -= 1;
        }
    }

    pub(crate) fn open(&mut self) {
        let (name, start, past_range) = match self.pending.take() {
            Some((name, start, head)) => (Some(name), start, head),
            None => (None, self.total_len(), false),
        };
        self.line("{");
        self.depth += 1;
        self.blocks.push(Block {
            name,
            start,
            past_range,
            rounded: 0,
        });
    }

    pub(crate) fn close(&mut self) {
        self.outdent();
        self.line("}");
        let path = self.path();
        let Some(block) = self.blocks.pop() else {
            return;
        };
        if block.past_range {
            self.truncate(block.start);
            let inside = format!("{path}/");
            let property = format!("{path}.");
            self.left_out
                .prims
                .retain(|left_out| !left_out.starts_with(&inside));
            self.left_out.values.retain(|left_out| {
                !left_out.starts_with(&inside) && !left_out.starts_with(&property)
            });
            self.left_out.prims.push(path);
        } else {
            match self.blocks.last_mut() {
                Some(parent) => parent.rounded += block.rounded,
                None => self.left_out.rounded += block.rounded,
            }
        }
    }

    pub(crate) fn name_next(&mut self, name: &str) {
        self.pending = Some((name.to_owned(), self.total_len(), false));
    }

    pub(crate) fn path(&self) -> String {
        let mut path = String::new();
        for name in self.blocks.iter().filter_map(|block| block.name.as_ref()) {
            path.push('/');
            path.push_str(name);
        }
        path
    }

    pub(crate) fn array(&mut self, head: &str, items: &[String], tail: &str) {
        if items.iter().any(|item| item.contains(PAST_RANGE_VALUE)) {
            self.line(&format!("{head} = {PAST_RANGE_VALUE}{tail}"));
            return;
        }
        if items.len() <= VALUES_PER_LINE {
            self.line(&format!("{head} = [{}]{tail}", items.join(", ")));
            return;
        }
        self.line(&format!("{head} = ["));
        self.depth += 1;
        let chunks: Vec<&[String]> = items.chunks(VALUES_PER_LINE).collect();
        for (index, chunk) in chunks.iter().enumerate() {
            let separator = if index + 1 == chunks.len() { "" } else { "," };
            self.line(&format!("{}{separator}", chunk.join(", ")));
        }
        self.outdent();
        self.line(&format!("]{tail}"));
    }

    pub(crate) fn integers(&mut self, head: &str, items: &[i64], tail: &str) {
        let push_i64 = |out: &mut String, value: i64| {
            let mut digits = [0u8; 20];
            let mut start = digits.len();
            if value < 0 {
                out.push('-');
            }
            let mut v = value.unsigned_abs();
            loop {
                let pair = usize::try_from(v % 100).unwrap_or_default() * 2;
                start -= 2;
                digits[start..start + 2].copy_from_slice(&PAIRS[pair..pair + 2]);
                if v < 100 {
                    start += usize::from(v < 10);
                    break;
                }
                v /= 100;
            }
            if let Ok(text) = std::str::from_utf8(&digits[start..]) {
                out.push_str(text);
            }
        };
        if items.len() <= VALUES_PER_LINE {
            let mut line = format!("{head} = [");
            for (at, value) in items.iter().enumerate() {
                if at > 0 {
                    line.push_str(", ");
                }
                push_i64(&mut line, *value);
            }
            line.push(']');
            line.push_str(tail);
            self.line(&line);
            return;
        }
        self.line(&format!("{head} = ["));
        self.depth += 1;
        let last = items.len().div_ceil(VALUES_PER_LINE) - 1;
        let mut line = String::new();
        for (index, chunk) in items.chunks(VALUES_PER_LINE).enumerate() {
            line.clear();
            for (at, value) in chunk.iter().enumerate() {
                if at > 0 {
                    line.push_str(", ");
                }
                push_i64(&mut line, *value);
            }
            if index < last {
                line.push(',');
            }
            if !self.skipping {
                self.raw_line(&line);
            }
        }
        self.outdent();
        self.line(&format!("]{tail}"));
    }

    pub(crate) fn texts(&mut self, head: &str, items: &[String], tail: &str) {
        if items.len() <= VALUES_PER_LINE {
            let mut line = format!("{head} = [");
            for (at, value) in items.iter().enumerate() {
                if at > 0 {
                    line.push_str(", ");
                }
                line.push_str(&quoted(value));
            }
            line.push(']');
            line.push_str(tail);
            self.line(&line);
            return;
        }
        self.line(&format!("{head} = ["));
        self.depth += 1;
        let last = items.len().div_ceil(VALUES_PER_LINE) - 1;
        let mut line = String::new();
        for (index, chunk) in items.chunks(VALUES_PER_LINE).enumerate() {
            line.clear();
            for (at, value) in chunk.iter().enumerate() {
                if at > 0 {
                    line.push_str(", ");
                }
                line.push_str(&quoted(value));
            }
            if index < last {
                line.push(',');
            }
            self.line(&line);
        }
        self.outdent();
        self.line(&format!("]{tail}"));
    }

    pub(crate) fn values<T: Copy + Sync>(
        &mut self,
        head: &str,
        items: &[T],
        tail: &str,
        format: &impl Format<T>,
    ) {
        if let Some(stored) = &mut self.stored {
            if let Some(numbers) = (!items.is_empty()).then(|| format.pack(items)).flatten() {
                let value = Value::Packed(Packed {
                    numbers,
                    width: format.width(),
                    rows: None,
                });
                let line = format!("{head} = {STORED}{}{tail}", stored.len());
                stored.push(value);
                self.line(&line);
                return;
            }
        }
        if let Some(mark) = items.iter().find_map(|value| format.mark(*value)) {
            self.line(&format!("{head} = {mark}{tail}"));
            return;
        }
        let item = |line: &mut String, value: T| format.text(line, value);
        let joined = |line: &mut String, chunk: &[T]| {
            for (at, value) in chunk.iter().enumerate() {
                if at > 0 {
                    line.push_str(", ");
                }
                item(line, *value);
            }
        };
        if items.len() <= VALUES_PER_LINE {
            let mut line = format!("{head} = [");
            joined(&mut line, items);
            line.push(']');
            line.push_str(tail);
            self.line(&line);
            return;
        }
        self.line(&format!("{head} = ["));
        self.depth += 1;
        let last = items.len().div_ceil(VALUES_PER_LINE) - 1;
        let append = |out: &mut String, index: usize, values: &[T]| {
            joined(out, values);
            if index < last {
                out.push(',');
            }
        };
        if let Some(tok) = format.repeated_token().filter(|_| !self.skipping) {
            let mut line = " ".repeat(self.depth * INDENT);
            for at in 0..VALUES_PER_LINE {
                if at > 0 {
                    line.push_str(", ");
                }
                line.push_str(tok);
            }
            line.push_str(",\n");
            let lines = (4096 / line.len()).max(1).min(last);
            let block = line.repeat(lines);
            for _ in 0..last / lines {
                self.reserve(block.len());
                self.text.push_str(&block);
            }
            let rest = &block[..last % lines * line.len()];
            self.reserve(rest.len());
            self.text.push_str(rest);
            line.clear();
            joined(&mut line, &items[last * VALUES_PER_LINE..]);
            self.raw_line(&line);
            self.outdent();
            self.line(&format!("]{tail}"));
            return;
        }
        let checked = self.skipping;
        let indent = self.depth * INDENT;
        let workers = cadmpeg_core::parallelism().min(FORMAT_WINDOW);
        if workers > 1 && items.len() >= FORMAT_WINDOW * VALUES_PER_CHUNK {
            cadmpeg_core::parallelism::stream(
                items.len().div_ceil(VALUES_PER_CHUNK),
                workers,
                cadmpeg_core::parallelism::Window {
                    items: FORMAT_WINDOW,
                    weight: 1 << 20,
                },
                |at| {
                    let first = at * VALUES_PER_CHUNK;
                    let chunk = &items[first..items.len().min(first + VALUES_PER_CHUNK)];
                    let mut text = String::new();
                    for (offset, values) in chunk.chunks(VALUES_PER_LINE).enumerate() {
                        if !checked {
                            push_spaces(&mut text, indent);
                        }
                        append(&mut text, first / VALUES_PER_LINE + offset, values);
                        text.push('\n');
                    }
                    text
                },
                String::capacity,
                |_, text| {
                    if checked {
                        for line in text.lines() {
                            self.line(line);
                        }
                    } else {
                        self.push_preformatted_owned(text);
                    }
                    true
                },
            );
        } else if !checked {
            for (index, values) in items.chunks(VALUES_PER_LINE).enumerate() {
                self.reserve(indent + values.len() * 24 + 2);
                push_spaces(&mut self.text, indent);
                append(&mut self.text, index, values);
                self.text.push('\n');
            }
        } else {
            let mut line = String::new();
            for (index, values) in items.chunks(VALUES_PER_LINE).enumerate() {
                line.clear();
                append(&mut line, index, values);
                self.line(&line);
            }
        }
        self.outdent();
        self.line(&format!("]{tail}"));
    }
}

fn push_spaces(out: &mut String, mut indent: usize) {
    const SPACES: &str = "                                                                ";
    while indent >= SPACES.len() {
        out.push_str(SPACES);
        indent -= SPACES.len();
    }
    out.push_str(&SPACES[..indent]);
}

pub(crate) trait Format<T>: Sync {
    fn text(&self, out: &mut String, value: T);
    fn pack(&self, items: &[T]) -> Option<Numbers>;
    fn width(&self) -> usize {
        1
    }
    /// The mark that stands for `value` where the literal cannot state it.
    fn mark(&self, _value: T) -> Option<&'static str> {
        None
    }
    fn repeated_token(&self) -> Option<&'static str> {
        None
    }
}

const PAIRS:&[u8;200]=b"00010203040506070809101112131415161718192021222324252627282930313233343536373839404142434445464748495051525354555657585960616263646566676869707172737475767778798081828384858687888990919293949596979899";

pub(crate) struct Integers;

impl Format<u32> for Integers {
    fn text(&self, out: &mut String, value: u32) {
        let mut digits = [0; 10];
        let mut start = digits.len();
        let mut v = value;
        loop {
            let pair = usize::try_from(v % 100).unwrap_or_default() * 2;
            start -= 2;
            digits[start..start + 2].copy_from_slice(&PAIRS[pair..pair + 2]);
            if v < 100 {
                start += usize::from(v < 10);
                break;
            }
            v /= 100;
        }
        if let Ok(text) = std::str::from_utf8(&digits[start..]) {
            out.push_str(text);
        }
    }

    fn pack(&self, items: &[u32]) -> Option<Numbers> {
        Some(Numbers::DirectU32(items.to_vec()))
    }
}

impl<const N: usize> Format<[u32; N]> for Integers {
    fn text(&self, out: &mut String, value: [u32; N]) {
        out.push('(');
        for (at, value) in value.into_iter().enumerate() {
            if at > 0 {
                out.push_str(", ");
            }
            self.text(out, value);
        }
        out.push(')');
    }

    fn width(&self) -> usize {
        N
    }
    fn pack(&self, items: &[[u32; N]]) -> Option<Numbers> {
        Some(Numbers::DirectU32(items.as_flattened().to_vec()))
    }
}

pub(crate) struct Constant(pub(crate) u32);

impl<T> Format<T> for Constant {
    fn text(&self, out: &mut String, _: T) {
        Integers.text(out, self.0);
    }

    fn pack(&self, items: &[T]) -> Option<Numbers> {
        Some(Numbers::DirectConstU32 {
            value: self.0,
            len: items.len(),
        })
    }
    fn repeated_token(&self) -> Option<&'static str> {
        (self.0 == 3).then_some("3")
    }
}

pub(crate) struct ConstToken(pub(crate) &'static str);

impl<T> Format<T> for ConstToken {
    fn text(&self, out: &mut String, _: T) {
        out.push_str(self.0);
    }

    fn pack(&self, _: &[T]) -> Option<Numbers> {
        None
    }

    fn repeated_token(&self) -> Option<&'static str> {
        Some(self.0)
    }
}

pub(crate) struct BoolToken(pub(crate) &'static str, pub(crate) &'static str);

impl Format<bool> for BoolToken {
    fn text(&self, out: &mut String, value: bool) {
        out.push_str(if value { self.0 } else { self.1 });
    }

    fn pack(&self, _: &[bool]) -> Option<Numbers> {
        None
    }
}

pub(crate) struct Reals;

impl Format<f64> for Reals {
    fn text(&self, out: &mut String, value: f64) {
        push_real(out, normalize_zero(value));
    }

    fn mark(&self, value: f64) -> Option<&'static str> {
        (!value.is_finite()).then_some(PAST_RANGE_VALUE)
    }

    fn pack(&self, items: &[f64]) -> Option<Numbers> {
        items
            .iter()
            .map(|&v| v.is_finite().then(|| normalize_zero(v)))
            .collect::<Option<Vec<_>>>()
            .map(Numbers::DirectF64)
    }
}

impl<const N: usize> Format<[f64; N]> for Reals {
    fn text(&self, out: &mut String, value: [f64; N]) {
        push_tuple(out, &value.map(normalize_zero));
    }

    fn mark(&self, value: [f64; N]) -> Option<&'static str> {
        value.iter().find_map(|value| self.mark(*value))
    }

    fn width(&self) -> usize {
        N
    }
    fn pack(&self, items: &[[f64; N]]) -> Option<Numbers> {
        self.pack(items.as_flattened())
    }
}

pub(crate) struct Binary32(&'static str);

pub(crate) const POINTS: Binary32 = Binary32(PAST_RANGE_POINT);

pub(crate) const FLOATS: Binary32 = Binary32(PAST_RANGE_VALUE);

pub(crate) struct FloatsClean;

pub(crate) const FLOATS_CLEAN: FloatsClean = FloatsClean;

impl<const N: usize> Format<[f64; N]> for FloatsClean {
    fn text(&self, out: &mut String, value: [f64; N]) {
        out.push('(');
        for (at, v) in value.iter().enumerate() {
            if at > 0 {
                out.push_str(", ");
            }
            push_real32(out, crate::text::value::round_f32(*v));
        }
        out.push(')');
    }

    fn width(&self) -> usize {
        N
    }

    fn pack(&self, items: &[[f64; N]]) -> Option<Numbers> {
        FLOATS.pack(items)
    }
}

pub(crate) struct PointsF32;

pub(crate) const POINTS_F32: PointsF32 = PointsF32;

impl<const N: usize> Format<[f32; N]> for PointsF32 {
    fn text(&self, out: &mut String, value: [f32; N]) {
        out.push('(');
        for (at, v) in value.iter().enumerate() {
            if at > 0 {
                out.push_str(", ");
            }
            push_real32(out, *v);
        }
        out.push(')');
    }

    fn width(&self) -> usize {
        N
    }

    fn pack(&self, items: &[[f32; N]]) -> Option<Numbers> {
        Some(Numbers::DirectF32(items.as_flattened().to_vec()))
    }
}

impl<const N: usize> Format<[f64; N]> for Binary32 {
    fn text(&self, out: &mut String, value: [f64; N]) {
        push_binary32_tuple(out, &value, self.0);
    }

    fn mark(&self, value: [f64; N]) -> Option<&'static str> {
        value
            .iter()
            .any(|value| past_binary32(*value))
            .then_some(self.0)
    }
    fn width(&self) -> usize {
        N
    }
    fn pack(&self, items: &[[f64; N]]) -> Option<Numbers> {
        items
            .as_flattened()
            .iter()
            .map(|&v| {
                let rounded = crate::text::value::round_f32(v);
                rounded.is_finite().then_some(rounded)
            })
            .collect::<Option<Vec<_>>>()
            .map(Numbers::DirectF32)
    }
}

pub(super) const API_SCHEMAS_PREFIX: &str = "prepend apiSchemas = [";

#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Cut {
    pub(super) text: String,
    pub(super) needing: Vec<String>,
    pub(super) links: Vec<String>,
}

struct Prim {
    path: String,
    joint: bool,
}

fn composes(line: &str) -> bool {
    let head = line.split(" = ").next().unwrap_or_default();
    let mut words = head.split_whitespace();
    let Some(first) = words.next() else {
        return false;
    };
    let last = words.last().unwrap_or(first);
    !matches!(first, "delete" | "reorder")
        && matches!(last, "references" | "inherits" | "specializes" | "payload")
}

fn below(path: &str, prims: &BTreeSet<&str>) -> bool {
    prims.contains(path)
        || path
            .match_indices('/')
            .any(|(i, _)| prims.contains(&path[..i]))
}

fn lines_below<'a>(
    needs: &'a BTreeMap<&str, Vec<usize>>,
    path: &str,
) -> impl Iterator<Item = usize> + 'a {
    let under = format!("{path}/");
    let nested = needs
        .range::<str, _>((Bound::Included(under.as_str()), Bound::Unbounded))
        .take_while(move |(target, _)| target.starts_with(&under))
        .map(|(_, lines)| lines);
    needs.get(path).into_iter().chain(nested).flatten().copied()
}

fn prim_of(target: &str) -> &str {
    target.split('.').next().unwrap_or(target)
}

pub(super) fn cut_links(text: String, left_out: &[String]) -> Cut {
    if left_out.is_empty() {
        return Cut {
            text,
            needing: Vec::new(),
            links: Vec::new(),
        };
    }
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    let mut prims: Vec<Prim> = Vec::new();
    let mut owners: Vec<Option<usize>> = Vec::with_capacity(lines.len());
    let mut stack: Vec<Option<usize>> = Vec::new();
    let mut pending: Option<usize> = None;
    for line in &lines {
        let trimmed = line.trim();
        let enclosing = stack.iter().rev().find_map(|block| *block);
        if let Some((kind, name)) = scan_prim_head(trimmed) {
            let parent = enclosing.map_or("", |index| prims[index].path.as_str());
            prims.push(Prim {
                path: format!("{parent}/{name}"),
                joint: kind.ends_with("Joint"),
            });
            pending = Some(prims.len() - 1);
            owners.push(pending);
            continue;
        }
        match trimmed {
            "{" => stack.push(pending.take()),
            "}" => {
                owners.push(enclosing);
                stack.pop();
                continue;
            }
            _ => {}
        }
        owners.push(pending.or_else(|| stack.iter().rev().find_map(|block| *block)));
    }
    let mut gone: BTreeSet<_> = left_out.iter().map(String::as_str).collect();
    let mut needs: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    for (at, (line, owner)) in lines.iter().zip(&owners).enumerate() {
        if owner.is_some_and(|index| prims[index].joint || composes(line.trim())) {
            for target in scan_path_targets(line) {
                needs.entry(prim_of(target)).or_default().push(at);
            }
        }
    }
    let reached_lines = cadmpeg_core::graph::reached(
        left_out.iter().flat_map(|path| lines_below(&needs, path)),
        |line| {
            owners[line]
                .into_iter()
                .flat_map(|index| lines_below(&needs, prims[index].path.as_str()))
        },
    );
    let mut needing: Vec<usize> = reached_lines
        .into_iter()
        .filter_map(|line| owners[line])
        .collect();
    needing.sort_unstable();
    needing.dedup();
    let mut kept_needing = Vec::with_capacity(needing.len());
    for index in needing {
        let path = prims[index].path.as_str();
        if !below(path, &gone) {
            gone.insert(path);
            kept_needing.push(index);
        }
    }
    let needing = kept_needing
        .into_iter()
        .map(|index| prims[index].path.as_str())
        .filter(|path| {
            path.rsplit_once('/')
                .is_none_or(|(parent, _)| !below(parent, &gone))
        })
        .map(str::to_owned)
        .collect();
    let mut out = Cut {
        text: String::with_capacity(text.len()),
        needing,
        links: Vec::new(),
    };
    let mut skipping = false;
    for (line, owner) in lines.iter().zip(&owners) {
        let owner = owner.map_or("", |index| prims[index].path.as_str());
        if below(owner, &gone) {
            continue;
        }
        if skipping {
            skipping = line.trim() != ")";
            continue;
        }
        let dangling: Vec<&str> = scan_path_targets(line)
            .into_iter()
            .filter(|target| below(prim_of(target), &gone))
            .collect();
        if dangling.is_empty() {
            out.text.push_str(line);
            continue;
        }
        let (head, value) = line.split_once(" = ").unwrap_or((line, ""));
        let value = value.trim_end();
        let (value, tail) = value
            .strip_suffix(" (")
            .map_or((value, ""), |value| (value, " ("));
        let property = head.trim().rsplit(' ').next().unwrap_or_default();
        out.links.extend(
            dangling
                .iter()
                .map(|target| format!("{owner}.{property} <{target}>")),
        );
        let kept: Vec<&str> = value
            .strip_prefix('[')
            .and_then(|list| list.strip_suffix(']'))
            .map(|list| {
                list.split(", ")
                    .filter(|item| {
                        !scan_path_targets(item)
                            .iter()
                            .any(|target| below(prim_of(target), &gone))
                    })
                    .collect()
            })
            .unwrap_or_default();
        if kept.is_empty() {
            skipping = !tail.is_empty();
        } else {
            for part in [head, " = [", kept.join(", ").as_str(), "]", tail, "\n"] {
                out.text.push_str(part);
            }
        }
    }
    out
}

/// A quoted string with the escapes of spec §2.7.
pub(super) fn quoted(text: &str) -> String {
    let mut out = String::from('"');
    for character in text.chars() {
        match character {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            control if u32::from(control) < 0x20 || control == '\u{7f}' => {
                out.push_str("\\x");
                out.push(hex_digit(u32::from(control) >> 4));
                out.push(hex_digit(u32::from(control) & 0xf));
            }
            other => out.push(other),
        }
    }
    out.push('"');
    out
}

fn hex_digit(value: u32) -> char {
    char::from_digit(value, 16).unwrap_or('0')
}

/// A prim name: the identifier of spec §2.4 nearest to `name`, in ASCII.
pub(super) fn identifier(name: &str) -> String {
    cadmpeg_ir::codec::taken_names::legal_identifier(name, |_| false)
}

#[derive(Clone, Debug, Default)]
pub(super) struct Names {
    taken: TakenNames,
    given: Vec<String>,
}

impl Names {
    pub(crate) fn reserve(&mut self, name: &str) {
        self.taken.take(name);
    }

    pub(crate) fn unique(&mut self, base: &str) -> String {
        let name = self.taken.unique(&identifier(base), "_", 1);
        self.given.push(name.clone());
        name
    }

    pub(crate) fn first(&self) -> Option<&str> {
        self.given.first().map(String::as_str)
    }
}

/// The literal of `value`, or, where it is not finite, the mark that leaves the
/// attribute out and records it.
pub(super) fn real(value: f64) -> String {
    if !value.is_finite() {
        return PAST_RANGE_VALUE.to_owned();
    }
    let mut out = String::new();
    push_real(&mut out, value);
    out
}

pub(super) fn push_formatted(out: &mut String, arguments: std::fmt::Arguments<'_>) {
    std::fmt::Write::write_fmt(out, arguments).unwrap_or(());
}

trait FloatFormat: Copy + std::fmt::Display + std::fmt::LowerExp + zmij::Float {
    const ZMIJ_MAX: f64;
    fn to_f64(self) -> f64;
}

impl FloatFormat for f64 {
    const ZMIJ_MAX: f64 = LARGEST_PLAIN;

    fn to_f64(self) -> f64 {
        self
    }
}

impl FloatFormat for f32 {
    const ZMIJ_MAX: f64 = LARGEST_ZMIJ_F32;

    fn to_f64(self) -> f64 {
        f64::from(self)
    }
}

/// `zmij` uses plain fixed decimal across `dec_exp` -6..=12 for f32; cap below
/// `2^23` so integer halfway ties never enter the fast path.
const LARGEST_ZMIJ_F32: f64 = 8_388_608.0;

fn push_float<F: FloatFormat>(out: &mut String, value: F) {
    let wide = value.to_f64();
    if !wide.is_finite() {
        out.push_str(PAST_RANGE_VALUE);
        return;
    }
    if wide == 0.0 {
        out.push_str(if wide.is_sign_negative() { "-0" } else { "0" });
        return;
    }
    if wide == 1.0 {
        out.push('1');
        return;
    }
    if wide == -1.0 {
        out.push_str("-1");
        return;
    }
    let magnitude = wide.abs();
    if (SMALLEST_PLAIN..F::ZMIJ_MAX).contains(&magnitude) {
        // `zmij` uses plain fixed decimal matching Rust's `Display` except for
        // a trailing ".0" on integers and halfway tie-breaking.
        let mut buf = zmij::Buffer::new();
        if let Some(plain) = plain_if_exact(wide, buf.format_finite(value)) {
            out.push_str(plain);
            return;
        }
        push_formatted(out, format_args!("{value}"));
    } else if (SMALLEST_PLAIN..LARGEST_PLAIN).contains(&magnitude) {
        push_formatted(out, format_args!("{value}"));
    } else {
        push_formatted(out, format_args!("{value:e}"));
    }
}

pub(super) fn push_real(out: &mut String, value: f64) {
    push_float(out, value);
}

#[cfg(test)]
pub(super) fn real32(value: f32) -> String {
    let mut out = String::new();
    push_real32(&mut out, value);
    out
}

fn push_real32(out: &mut String, value: f32) {
    push_float(out, value);
}

fn push_separated<T>(
    out: &mut String,
    prefix: &str,
    suffix: &str,
    items: &[T],
    mut push: impl FnMut(&mut String, &T),
) {
    out.push_str(prefix);
    for (at, item) in items.iter().enumerate() {
        if at > 0 {
            out.push_str(", ");
        }
        push(out, item);
    }
    out.push_str(suffix);
}

pub(super) fn separated_list<T>(
    prefix: &str,
    suffix: &str,
    items: &[T],
    push: impl FnMut(&mut String, &T),
) -> String {
    let mut out = String::new();
    push_separated(&mut out, prefix, suffix, items, push);
    out
}

pub(super) fn api_schemas<S: AsRef<str>>(names: &[S]) -> String {
    separated_list(API_SCHEMAS_PREFIX, "]", names, |out, name| {
        out.push_str(&quoted(name.as_ref()));
    })
}

pub(super) fn past_binary32(value: f64) -> bool {
    !crate::text::value::round_f32(value).is_finite()
}

fn binary32(value: f64, past_range: &str) -> String {
    let mut out = String::new();
    push_binary32(&mut out, value, past_range);
    out
}

fn push_binary32(out: &mut String, value: f64, past_range: &str) {
    if past_binary32(value) {
        out.push_str(past_range);
    } else {
        push_real32(out, crate::text::value::round_f32(value));
    }
}

fn push_binary32_tuple(out: &mut String, values: &[f64], past_range: &str) {
    push_separated(out, "(", ")", values, |out, value| {
        push_binary32(out, *value, past_range);
    });
}

pub(super) fn float(value: f64) -> String {
    binary32(value, PAST_RANGE_VALUE)
}

pub(super) fn floats(values: &[f64]) -> String {
    let mut out = String::new();
    push_floats(&mut out, values);
    out
}

/// The tuple of `values`, or, where one of them is not finite, the mark that
/// leaves the attribute out and records it.
pub(super) fn finite_floats_or_left_out(values: &[f64]) -> String {
    if values.iter().all(|value| value.is_finite()) {
        floats(values)
    } else {
        PAST_RANGE_VALUE.to_owned()
    }
}

pub(super) fn push_floats(out: &mut String, values: &[f64]) {
    push_binary32_tuple(out, values, PAST_RANGE_VALUE);
}

pub(super) fn point32(values: &[f64]) -> String {
    let mut out = String::new();
    push_point32(&mut out, values);
    out
}

pub(super) fn push_point32(out: &mut String, values: &[f64]) {
    push_binary32_tuple(out, values, PAST_RANGE_POINT);
}

pub(super) fn tuple(values: &[f64]) -> String {
    let mut out = String::new();
    push_tuple(&mut out, values);
    out
}

pub(super) fn push_tuple(out: &mut String, values: &[f64]) {
    push_separated(out, "(", ")", values, |out, value| push_real(out, *value));
}

pub(super) fn tuple32(values: &[f32]) -> String {
    separated_list("(", ")", values, |out, value| push_real32(out, *value))
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod sentinel_tests {
    use super::*;

    #[test]
    fn line_detects_sentinels_and_streams_integers_and_texts() {
        let mut emitter = Emitter::default();
        emitter.name_next("Root");
        emitter.open();
        emitter.line("string label = \"hello café — 日本語\"");
        emitter.line(&format!(
            "custom string p = \"{}\"",
            super::super::physx::MARK
        ));
        emitter.line(&format!("custom double bad = {PAST_RANGE_VALUE}"));
        emitter.integers(
            "custom uniform int64[] nums",
            &[-42, 0, 7, i64::MIN, i64::MAX],
            "",
        );
        emitter.texts(
            "custom uniform string[] names",
            &["a".to_owned(), "b\"c".to_owned(), "\u{2}ctrl".to_owned()],
            "",
        );
        let mut expected = Emitter::default();
        expected.name_next("Root");
        expected.open();
        expected.line("string label = \"hello café — 日本語\"");
        expected.line(&format!(
            "custom string p = \"{}\"",
            super::super::physx::MARK
        ));
        expected.line(&format!("custom double bad = {PAST_RANGE_VALUE}"));
        let int_strs: Vec<String> = [-42, 0, 7, i64::MIN, i64::MAX]
            .iter()
            .map(i64::to_string)
            .collect();
        expected.array("custom uniform int64[] nums", &int_strs, "");
        let text_strs: Vec<String> = ["a", "b\"c", "\u{2}ctrl"]
            .iter()
            .map(|s| quoted(s))
            .collect();
        expected.array("custom uniform string[] names", &text_strs, "");
        assert!(emitter.left_out.has_physx_placeholders);
        assert_eq!(emitter.text, expected.text);
        assert_eq!(emitter.left_out.values, expected.left_out.values);

        let many: Vec<i64> = (0..25).collect();
        let mut skipping = Emitter {
            skipping: true,
            ..Default::default()
        };
        skipping.integers("custom uniform int64[] many", &many, "");
        assert!(skipping.text.is_empty());

        let mut pt_emitter = Emitter::default();
        pt_emitter.name_next("BadPrim");
        pt_emitter.open();
        pt_emitter.line(&format!("point3f[] points = [{PAST_RANGE_POINT}]"));
        pt_emitter.close();
        assert_eq!(pt_emitter.left_out.prims, vec!["/BadPrim".to_owned()]);
    }
}

#[cfg(test)]
mod format_parity_tests {
    use super::{
        push_formatted, push_real, push_real32, BoolToken, ConstToken, Emitter, LARGEST_PLAIN,
        SMALLEST_PLAIN,
    };

    fn ref_push_real(out: &mut String, value: f64) {
        if !value.is_finite() {
            out.push_str(super::PAST_RANGE_VALUE);
            return;
        }
        let magnitude = value.abs();
        if magnitude == 0.0 || (SMALLEST_PLAIN..LARGEST_PLAIN).contains(&magnitude) {
            push_formatted(out, format_args!("{value}"));
        } else {
            push_formatted(out, format_args!("{value:e}"));
        }
    }

    fn ref_push_real32(out: &mut String, value: f32) {
        if !value.is_finite() {
            out.push_str(super::PAST_RANGE_VALUE);
            return;
        }
        let magnitude = f64::from(value.abs());
        if magnitude == 0.0 || (SMALLEST_PLAIN..LARGEST_PLAIN).contains(&magnitude) {
            push_formatted(out, format_args!("{value}"));
        } else {
            push_formatted(out, format_args!("{value:e}"));
        }
    }

    fn next_u64(state: &mut u64) -> u64 {
        let mut x = *state;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        *state = x;
        x
    }

    #[test]
    fn zmij_push_real_matches_std_fmt_byte_for_byte() {
        let boundaries = [
            0.0_f64,
            -0.0,
            1.0,
            -1.0,
            2.0,
            -42.0,
            1000.0,
            1e-6,
            -1e-6,
            9.999_999_999_999_999e-6,
            1e-5,
            -1e-5,
            1.000_000_000_000_001e-5,
            0.1,
            0.125,
            std::f64::consts::PI,
            9.999_999_999_999_998e14,
            1e14,
            1e15,
            -1e15,
            1e16,
            662_936_471_232_937.3,
            15_422_185.833_007_813,
            0.000_010_728_836_059_570_313,
            f64::MIN_POSITIVE,
            f64::MIN_POSITIVE * 0.5,
            f64::MAX,
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::NAN,
        ];
        let mut fast = String::new();
        let mut reference = String::new();
        for v in boundaries {
            fast.clear();
            reference.clear();
            push_real(&mut fast, v);
            ref_push_real(&mut reference, v);
            assert_eq!(fast, reference, "mismatch on boundary f64 {v:?}");
        }
        let mut rng = 0x9E37_79B9_7F4A_7C15_u64;
        for _ in 0..100_000 {
            let v = f64::from_bits(next_u64(&mut rng));
            fast.clear();
            reference.clear();
            push_real(&mut fast, v);
            ref_push_real(&mut reference, v);
            assert_eq!(fast, reference, "mismatch on f64 {v:?}");
        }
    }

    #[test]
    fn zmij_push_real32_matches_std_fmt_byte_for_byte() {
        let boundaries = [
            0.0_f32,
            -0.0,
            1.0,
            -1.0,
            2.0,
            -42.0,
            1000.0,
            1e-7,
            1e-6,
            9.999_999e-6,
            1e-5,
            -1e-5,
            0.1,
            std::f32::consts::PI,
            1e12,
            9.999_999e12,
            1e13,
            -1e13,
            1e14,
            1e15,
            -1e15,
            f32::MIN_POSITIVE,
            2_616_772.3_f32,
            7.019_531_3_f32,
            492_138.13_f32,
            f32::MIN_POSITIVE * 0.5,
            f32::MAX,
            f32::INFINITY,
            f32::NEG_INFINITY,
            f32::NAN,
        ];
        let mut fast = String::new();
        let mut reference = String::new();
        for v in boundaries {
            fast.clear();
            reference.clear();
            push_real32(&mut fast, v);
            ref_push_real32(&mut reference, v);
            assert_eq!(fast, reference, "mismatch on boundary f32 {v:?}");
        }
        let mut rng = 0xD1B5_4A32_D192_ED03_u64;
        for _ in 0..100_000 {
            let bits = u32::try_from(next_u64(&mut rng) & 0xFFFF_FFFF).unwrap_or(0);
            let v = f32::from_bits(bits);
            fast.clear();
            reference.clear();
            push_real32(&mut fast, v);
            ref_push_real32(&mut reference, v);
            assert_eq!(fast, reference, "mismatch on f32 {v:?}");
        }
    }

    #[test]
    fn const_and_bool_token_formatters_match_array() {
        for len in 0..=25 {
            let items: Vec<bool> = (0..len).map(|i| i % 3 == 0).collect();
            let mut via_array = Emitter::default();
            let quoted_const: Vec<String> = vec!["\"general\"".to_owned(); len];
            via_array.array("uniform token[] a", &quoted_const, "");
            let quoted_bool: Vec<String> = items
                .iter()
                .map(|&b| if b { "\"same\"" } else { "\"opposite\"" }.to_owned())
                .collect();
            via_array.array("uniform token[] b", &quoted_bool, "");

            let mut via_values = Emitter::default();
            via_values.values("uniform token[] a", &items, "", &ConstToken("\"general\""));
            via_values.values(
                "uniform token[] b",
                &items,
                "",
                &BoolToken("\"same\"", "\"opposite\""),
            );
            assert_eq!(
                via_values.finish().text,
                via_array.finish().text,
                "mismatch at len {len}"
            );
        }
    }
}
