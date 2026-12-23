// SPDX-License-Identifier: Apache-2.0
//! USDA text emission: indentation, names, strings, and numbers.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::ops::Bound;

use crate::text::grammar::STORED;
use crate::text::syntax::{Numbers, Packed, Value};

/// Spaces per nesting level.
const INDENT: usize = 4;
/// Active text buffer flush threshold; keeps prior chunks out of reallocs.
const CHUNK_LIMIT: usize = 8 << 20;
/// Magnitudes at or above this, and below [`SMALLEST_PLAIN`], use exponent
/// notation.
const LARGEST_PLAIN: f64 = 1e15;
const SMALLEST_PLAIN: f64 = 1e-5;
/// Values written on one line of an array before a line break.
const VALUES_PER_LINE: usize = 8;
/// Numeric arrays split at line boundaries so workers format complete lines.
const VALUES_PER_CHUNK: usize = 512 * VALUES_PER_LINE;
/// Start workers only for arrays large enough to fill the window.
const FORMAT_WINDOW: usize = 8;

/// The text [`point32`] writes for a coordinate past the binary32 range.
/// No USDA token holds a NUL character (strings write control characters
/// as `\x` escapes), so a line that contains it holds a point the layer
/// does not state, and the prim whose geometry needs it is left out.
const PAST_RANGE_POINT: &str = "\0";

/// The text [`float`] and [`floats`] write for a value past the binary32
/// range: the attribute line that holds it is left out, and the attribute
/// takes its fallback value. The `PhysX` placeholders use `U+0001`.
const PAST_RANGE_VALUE: &str = "\u{2}";

/// One open block.
#[derive(Debug)]
struct Block {
    /// The prim name, or `None` for a block that is not a named prim.
    name: Option<String>,
    /// Where the prim's head starts in the text.
    start: usize,
    /// Whether a line of the prim, outside its named child prims, holds a
    /// point past the binary32 range.
    past_range: bool,
    /// The points written in the block that binary32 rounds.
    rounded: usize,
}

/// What [`Emitter::finish`] returns.
#[derive(Debug, Default)]
pub(super) struct Finished {
    pub(super) text: String,
    pub(super) depth: usize,
    pub(super) has_physx_placeholders: bool,
    /// The paths of the prims left out because their geometry holds a
    /// point past the binary32 range.
    pub(super) prims: Vec<String>,
    /// The attributes left out because their value is past the binary32
    /// range, each as `prim.attribute`, or as the attribute name outside
    /// every prim.
    pub(super) values: Vec<String>,
    /// The points written that binary32 rounds, in the prims written.
    pub(super) rounded: usize,
    /// The values held beside the text ([`Emitter::holding`]).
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
    /// Total bytes already drained into a live [`StreamState`].
    drained_len: usize,
    /// Set if a rollback attempted to truncate past [`Self::drained_len`].
    stream_rollback: bool,
    text: String,
    depth: usize,
    /// Each open block, innermost last.
    blocks: Vec<Block>,
    /// The prim name that the next opened block takes, where its head
    /// starts, and whether a line of its head holds a point past the
    /// binary32 range.
    pending: Option<(String, usize, bool)>,
    /// Whether the lines up to the next `)` are the metadata of a line
    /// left out.
    skipping: bool,
    left_out: Finished,
    /// The array values held beside the text, when the emitter holds them.
    stored: Option<Vec<Value>>,
}

impl Emitter {
    /// An emitter that holds the value of each numeric array beside the
    /// text and writes [`STORED`] and its index in its place, for
    /// [`crate::text::grammar::parse_written_layer`] to read.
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

    /// Prepare numeric properties at relative indentation. Properties
    /// outside the binary32 range need the enclosing prim to record losses.
    #[cfg(test)]
    pub(super) fn properties(holding: bool, write: impl FnOnce(&mut Self)) -> Option<Finished> {
        Self::properties_at_depth(0, holding, write)
    }

    /// Prepare numeric properties indented for `depth`. When appended at the
    /// same depth on a non-holding emitter, the formatted buffer moves in O(1).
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

    /// Append prepared properties at the current depth, numbering held
    /// arrays after all properties already emitted in scene order.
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

/// Chunked layer output returned without flattening into one contiguous buffer.
pub(super) struct ChunkedLayer {
    pub(super) chunks: Vec<String>,
    pub(super) meta: Finished,
    pub(super) stream_rollback: bool,
}

/// Live streaming destination for flushed USDA chunks.
///
/// Tracks leading header bytes so `holds_prims` matches the contiguous check
/// byte-for-byte, and latches `aborted` if any rewrite condition invalidates
/// already-flushed output.
pub(super) struct StreamState<'a> {
    sink: cadmpeg_ir::codec::write::SpoolSink<'a>,
    skip_header: usize,
    holds_prims: bool,
    aborted: bool,
}

impl<'a> StreamState<'a> {
    pub(super) fn new(spool: &'a dyn cadmpeg_core::decode::Spool, header_len: usize) -> Self {
        Self {
            sink: cadmpeg_ir::codec::write::SpoolSink::new(spool),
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

    pub(super) fn finish(self) -> (cadmpeg_ir::hash::digest::Sha256Digest, bool) {
        (self.sink.finish(), self.holds_prims)
    }
}

impl Emitter {
    /// Drains completed chunks into `stream` without waiting for `layer()` to
    /// finish. Leaves any block already marked past-range in memory so it can
    /// roll back cleanly; latches `stream.aborted` if a rollback or rewrite
    /// condition has already occurred.
    pub(super) fn drain_to_stream(
        &mut self,
        stream: &mut StreamState<'_>,
        flush_text_if_large: bool,
    ) {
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

    /// Consumes the emitter without concatenating its chunks into one `String`.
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
    /// The text, and what was left out because the layer does not state it.
    pub(crate) fn finish(self) -> Finished {
        debug_assert_eq!(self.drained_len, 0, "cannot finish a drained Emitter");
        let text = if self.chunks.is_empty() {
            self.text
        } else {
            let mut out = String::with_capacity(self.past_len + self.text.len());
            for chunk in self.chunks {
                out.push_str(&chunk);
                drop(chunk);
            }
            out.push_str(&self.text);
            out
        };
        Finished {
            text,
            depth: 0,
            stored: self.stored.unwrap_or_default(),
            ..self.left_out
        }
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

    /// Writes one indented line.
    pub(crate) fn line(&mut self, content: &str) {
        if self.skipping {
            self.skipping = content != ")";
            return;
        }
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

    /// Records the attribute of the line `content`, which is not written,
    /// and leaves out the metadata block the line opens.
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

    /// Records a point written in the innermost block that binary32
    /// rounds.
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

    /// Names the prim whose block opens next; its head starts here.
    pub(crate) fn name_next(&mut self, name: &str) {
        self.pending = Some((name.to_owned(), self.total_len(), false));
    }

    /// The path of the innermost open prim.
    pub(crate) fn path(&self) -> String {
        let mut path = String::new();
        for name in self.blocks.iter().filter_map(|block| block.name.as_ref()) {
            path.push('/');
            path.push_str(name);
        }
        path
    }

    /// Writes `head = [` then `items`, wrapped, then `]` and `tail`. An
    /// item past the binary32 range leaves the attribute out.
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

    /// Writes numeric items as [`Self::array`] writes their texts, each as
    /// `format` writes it. A holding emitter holds the numbers of the items
    /// instead where each item states its numbers.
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
                });
                let line = format!("{head} = {STORED}{}{tail}", stored.len());
                stored.push(value);
                self.line(&line);
                return;
            }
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
        let checked = format.may_mark() || self.skipping;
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
            // Write clean numeric/token rows directly into `self.text` without
            // a scratch line buffer or marker scans.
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
    fn may_mark(&self) -> bool {
        false
    }
    fn repeated_token(&self) -> Option<&'static str> {
        None
    }
}

const PAIRS:&[u8;200]=b"00010203040506070809101112131415161718192021222324252627282930313233343536373839404142434445464748495051525354555657585960616263646566676869707172737475767778798081828384858687888990919293949596979899";

/// Integers in decimal digits, and tuples of them.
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

/// One integer for every item.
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

/// One pre-quoted static token for every item.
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

/// A boolean formatted as one of two pre-quoted static tokens.
pub(crate) struct BoolToken(pub(crate) &'static str, pub(crate) &'static str);

impl Format<bool> for BoolToken {
    fn text(&self, out: &mut String, value: bool) {
        out.push_str(if value { self.0 } else { self.1 });
    }

    fn pack(&self, _: &[bool]) -> Option<Numbers> {
        None
    }
}

/// Binary64 values as [`push_real`] writes them, a negative zero as zero,
/// and tuples of them.
pub(crate) struct Reals;

impl Format<f64> for Reals {
    fn text(&self, out: &mut String, value: f64) {
        push_real(out, unsigned_zero(value));
    }

    fn pack(&self, items: &[f64]) -> Option<Numbers> {
        items
            .iter()
            .map(|&v| v.is_finite().then(|| unsigned_zero(v)))
            .collect::<Option<Vec<_>>>()
            .map(Numbers::DirectF64)
    }
}

impl<const N: usize> Format<[f64; N]> for Reals {
    fn text(&self, out: &mut String, value: [f64; N]) {
        push_tuple(out, &value.map(unsigned_zero));
    }

    fn width(&self) -> usize {
        N
    }
    fn pack(&self, items: &[[f64; N]]) -> Option<Numbers> {
        self.pack(items.as_flattened())
    }
}

/// Tuples of values rounded to binary32, a value past the binary32 range
/// written as the marker the field holds.
pub(crate) struct Binary32(&'static str);

/// Points of a prim's geometry: a point past the binary32 range leaves the
/// prim out ([`point32`]).
pub(crate) const POINTS: Binary32 = Binary32(PAST_RANGE_POINT);

/// `float` tuples: a value past the binary32 range leaves the attribute out
/// ([`floats`]).
pub(crate) const FLOATS: Binary32 = Binary32(PAST_RANGE_VALUE);

/// Pre-checked `float` tuples known to stay within binary32 range.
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

/// Pre-rounded, pre-checked binary32 point tuples.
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

    fn may_mark(&self) -> bool {
        true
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

/// `value` with a negative zero written as zero.
fn unsigned_zero(value: f64) -> f64 {
    if value == 0.0 {
        0.0
    } else {
        value
    }
}

/// The layer text `text` without the attribute lines whose value is the
/// asset path of one of `paths`, with the metadata block each opens: each
/// attribute takes its fallback value.
pub(crate) fn without_assets(text: &str, paths: &[String]) -> String {
    let values: Vec<String> = paths.iter().map(|path| asset(path)).collect();
    let mut out = String::with_capacity(text.len());
    let mut skipping = false;
    for line in text.split_inclusive('\n') {
        if skipping {
            skipping = line.trim() != ")";
            continue;
        }
        let value = line
            .split_once(" = ")
            .map_or("", |(_, value)| value.trim_end());
        let (value, opens) = value
            .strip_suffix(" (")
            .map_or((value, false), |value| (value, true));
        if values.iter().any(|asset| asset == value) {
            skipping = opens;
            continue;
        }
        out.push_str(line);
    }
    out
}

/// What [`cut_links`] left out.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Cut {
    /// The text without them.
    pub(super) text: String,
    /// The prims left out because they need a prim left out: a joint that
    /// names it, and a prim whose composition arc reaches it.
    pub(super) needing: Vec<String>,
    /// Each link target left out, as `prim.property <target>`.
    pub(super) links: Vec<String>,
}

/// A prim of the text [`cut_links`] reads.
struct Prim {
    path: String,
    /// Whether the prim is a joint: it needs each prim it names.
    joint: bool,
}

/// Whether the trimmed line `line` states a composition arc: the prim
/// composes the prims it targets, so it needs each of them.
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

/// Whether `path` is one of `prims` or below one.
fn below(path: &str, prims: &BTreeSet<&str>) -> bool {
    prims.contains(path)
        || path
            .match_indices('/')
            .any(|(i, _)| prims.contains(&path[..i]))
}

/// The lines of `needs` whose target is `path` or below it.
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

/// The type and name of the prim whose head is the trimmed line `line`.
fn prim_head(line: &str) -> Option<(&str, &str)> {
    let (keyword, rest) = line.split_once(' ')?;
    if !matches!(keyword, "def" | "over" | "class") {
        return None;
    }
    let (kind, rest) = rest.split_once('"')?;
    let (name, _) = rest.split_once('"')?;
    Some((kind.trim(), name))
}

/// The prim paths `line` targets in this layer: each `<path>` outside a
/// string that no asset path precedes.
fn targets(line: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut quoted = false;
    let mut escaped = false;
    let mut previous = ' ';
    for (at, character) in line.char_indices() {
        if quoted {
            match (escaped, character) {
                (false, '\\') => escaped = true,
                (false, '"') => quoted = false,
                _ => escaped = false,
            }
        } else if character == '"' {
            quoted = true;
        } else if character == '<' && previous != '@' {
            if let Some(length) = line[at + 1..].find('>') {
                let target = &line[at + 1..at + 1 + length];
                if target.starts_with('/') {
                    out.push(target);
                }
            }
        }
        previous = character;
    }
    out
}

/// The prim part of the path `target`.
fn prim_of(target: &str) -> &str {
    target.split('.').next().unwrap_or(target)
}

/// `text` without each link whose target is a prim of `left_out`, a prim
/// below one, or a property of either: a link list keeps its other targets,
/// and a line whose targets are all left out is not written. A joint that
/// names such a prim, and a prim whose composition arc reaches one, needs
/// it, so it is left out too, as are the links that name it.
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
        if let Some((kind, name)) = prim_head(trimmed) {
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
    // The lines through which their prim needs each target.
    let mut needs: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    for (at, (line, owner)) in lines.iter().zip(&owners).enumerate() {
        if owner.is_some_and(|index| prims[index].joint || composes(line.trim())) {
            for target in targets(line) {
                needs.entry(prim_of(target)).or_default().push(at);
            }
        }
    }
    let mut needing = Vec::new();
    let mut reached: Vec<usize> = left_out
        .iter()
        .flat_map(|path| lines_below(&needs, path))
        .collect();
    while let Some(line) = reached.pop() {
        let Some(index) = owners[line] else {
            continue;
        };
        let path = prims[index].path.as_str();
        if below(path, &gone) {
            continue;
        }
        gone.insert(path);
        needing.push(index);
        reached.extend(lines_below(&needs, path));
    }
    needing.sort_unstable();
    let needing = needing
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
        let dangling: Vec<&str> = targets(line)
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
                        !targets(item)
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

/// The lowercase hexadecimal digit of a value below 16.
fn hex_digit(value: u32) -> char {
    char::from_digit(value, 16).unwrap_or('0')
}

/// An asset path in the delimiter its text admits (spec §2.8).
pub(crate) fn asset(path: &str) -> String {
    if path.contains('@') {
        format!("@@@{}@@@", path.replace("@@@", "\\@@@"))
    } else {
        format!("@{path}@")
    }
}

/// A prim name: the identifier of spec §2.4 nearest to `name`, in ASCII.
pub(super) fn identifier(name: &str) -> String {
    let mut out: String = name
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || character == '_' {
                character
            } else {
                '_'
            }
        })
        .collect();
    if out.is_empty() || out.starts_with(|character: char| character.is_ascii_digit()) {
        out.insert(0, '_');
    }
    out
}

/// Unique sibling names.
#[derive(Clone, Debug, Default)]
pub(super) struct Names {
    taken: BTreeSet<String>,
    /// Per base, the least suffix that [`Self::unique`] has not found taken.
    next_suffix: HashMap<String, usize>,
    /// Names given by [`Self::unique`], in order.
    given: Vec<String>,
}

impl Names {
    pub(crate) fn reserve(&mut self, name: &str) {
        self.taken.insert(name.to_owned());
    }

    /// `base` made an identifier and made unique among the names taken.
    pub(crate) fn unique(&mut self, base: &str) -> String {
        let base = identifier(base);
        let name = if self.taken.insert(base.clone()) {
            base
        } else {
            let suffix = self.next_suffix.entry(base.clone()).or_insert(1);
            loop {
                let candidate = format!("{base}_{suffix}");
                *suffix += 1;
                if self.taken.insert(candidate.clone()) {
                    break candidate;
                }
            }
        };
        self.given.push(name.clone());
        name
    }

    /// The first name [`Self::unique`] gave.
    pub(crate) fn first(&self) -> Option<&str> {
        self.given.first().map(String::as_str)
    }
}

/// The USDA token of a non-finite value: `inf`, `-inf` or `nan`. A
/// floating-point attribute holds it exactly.
fn non_finite(value: f64) -> &'static str {
    if value.is_nan() {
        "nan"
    } else if value.is_sign_negative() {
        "-inf"
    } else {
        "inf"
    }
}

/// A binary64 value in the shortest text that reads back to it.
pub(super) fn real(value: f64) -> String {
    let mut out = String::new();
    push_real(&mut out, value);
    out
}

/// Appends `arguments` formatted to `out`.
pub(super) fn push_formatted(out: &mut String, arguments: std::fmt::Arguments<'_>) {
    // A `String` accepts every write.
    std::fmt::Write::write_fmt(out, arguments).unwrap_or(());
}

/// `zmij` uses plain fixed decimal across `dec_exp` -6..=12 for f32; cap below
/// `2^23` so integer halfway ties never enter the fast path.
const LARGEST_ZMIJ_F32: f64 = 8_388_608.0;

/// Returns true when `value` could be an exact decimal halfway midpoint at
/// `text`'s final digit, where `zmij` (round-half-to-even) and Rust's
/// `std::fmt` (round-half-away-from-zero) disagree.
#[inline]
fn maybe_halfway_tie_f64(value: f64, text: &str) -> bool {
    let bytes = text.as_bytes();
    let Some(&last) = bytes.last() else {
        return false;
    };
    if (last & 1) != 0 {
        return false;
    }
    let Some(dot) = bytes.iter().position(|&b| b == b'.') else {
        return false;
    };
    let bits = value.to_bits();
    let exp = i32::from(u16::try_from((bits >> 52) & 0x7ff).unwrap_or(0)) - 1023;
    let tz = i32::from(u8::try_from(bits.trailing_zeros()).unwrap_or(0));
    let frac = i32::try_from(bytes.len() - dot - 1).unwrap_or(0);
    exp - 52 + tz == -frac - 1
}

/// Binary32 counterpart to [`maybe_halfway_tie_f64`].
#[inline]
fn maybe_halfway_tie_f32(value: f32, text: &str) -> bool {
    let bytes = text.as_bytes();
    let Some(&last) = bytes.last() else {
        return false;
    };
    if (last & 1) != 0 {
        return false;
    }
    let Some(dot) = bytes.iter().position(|&b| b == b'.') else {
        return false;
    };
    let bits = value.to_bits();
    let exp = i32::from(u16::try_from((bits >> 23) & 0xff).unwrap_or(0)) - 127;
    let tz = i32::from(u8::try_from(bits.trailing_zeros()).unwrap_or(0));
    let frac = i32::try_from(bytes.len() - dot - 1).unwrap_or(0);
    exp - 23 + tz == -frac - 1
}

/// Appends [`real`] of `value` to `out`.
pub(super) fn push_real(out: &mut String, value: f64) {
    if !value.is_finite() {
        out.push_str(non_finite(value));
        return;
    }
    if value == 0.0 {
        out.push_str(if value.is_sign_negative() { "-0" } else { "0" });
        return;
    }
    if value == 1.0 {
        out.push('1');
        return;
    }
    if value == -1.0 {
        out.push_str("-1");
        return;
    }
    let magnitude = value.abs();
    if (SMALLEST_PLAIN..LARGEST_PLAIN).contains(&magnitude) {
        // `zmij` uses plain fixed decimal across `dec_exp` -5..=15 for f64,
        // matching Rust's `Display` except for a trailing ".0" on integers
        // and halfway tie-breaking (round-half-to-even vs `std::fmt`).
        let mut buf = zmij::Buffer::new();
        let text = buf.format_finite(value);
        let plain = text.strip_suffix(".0").unwrap_or(text);
        if !maybe_halfway_tie_f64(value, plain) {
            out.push_str(plain);
            return;
        }
        push_formatted(out, format_args!("{value}"));
    } else {
        push_formatted(out, format_args!("{value:e}"));
    }
}

/// A binary32 value in the shortest text that reads back to it.
pub(super) fn real32(value: f32) -> String {
    let mut out = String::new();
    push_real32(&mut out, value);
    out
}

/// Appends [`real32`] of `value` to `out`.
fn push_real32(out: &mut String, value: f32) {
    if !value.is_finite() {
        out.push_str(non_finite(f64::from(value)));
        return;
    }
    if value == 0.0 {
        out.push_str(if value.is_sign_negative() { "-0" } else { "0" });
        return;
    }
    if value == 1.0 {
        out.push('1');
        return;
    }
    if value == -1.0 {
        out.push_str("-1");
        return;
    }
    let magnitude = f64::from(value.abs());
    if (SMALLEST_PLAIN..LARGEST_ZMIJ_F32).contains(&magnitude) {
        let mut buf = zmij::Buffer::new();
        let text = buf.format_finite(value);
        let plain = text.strip_suffix(".0").unwrap_or(text);
        if !maybe_halfway_tie_f32(value, plain) {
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

/// Whether `value` is finite and past the binary32 range.
pub(super) fn past_binary32(value: f64) -> bool {
    value.is_finite() && !crate::text::value::round_f32(value).is_finite()
}

/// `value` rounded to binary32, or `past_range` for a finite value past
/// the binary32 range.
fn binary32(value: f64, past_range: &str) -> String {
    let mut out = String::new();
    push_binary32(&mut out, value, past_range);
    out
}

/// Appends [`binary32`] of `value` to `out`.
fn push_binary32(out: &mut String, value: f64, past_range: &str) {
    if past_binary32(value) {
        out.push_str(past_range);
    } else {
        push_real32(out, crate::text::value::round_f32(value));
    }
}

/// Appends a tuple of `values`, each as [`binary32`] writes it, to `out`.
fn push_binary32_tuple(out: &mut String, values: &[f64], past_range: &str) {
    out.push('(');
    for (at, value) in values.iter().enumerate() {
        if at > 0 {
            out.push_str(", ");
        }
        push_binary32(out, *value, past_range);
    }
    out.push(')');
}

/// A `float` attribute value: `value` rounded to binary32. A value past
/// the binary32 range leaves its attribute out ([`Emitter`]).
pub(super) fn float(value: f64) -> String {
    binary32(value, PAST_RANGE_VALUE)
}

/// A `float` tuple value, each component rounded to binary32. A component
/// past the binary32 range leaves its attribute out ([`Emitter`]).
pub(super) fn floats(values: &[f64]) -> String {
    let mut out = String::new();
    push_floats(&mut out, values);
    out
}

/// Appends [`floats`] of `values` to `out`.
pub(super) fn push_floats(out: &mut String, values: &[f64]) {
    push_binary32_tuple(out, values, PAST_RANGE_VALUE);
}

/// A point of a prim's geometry, each coordinate rounded to binary32. A
/// coordinate past the binary32 range leaves the prim out ([`Emitter`]).
pub(super) fn point32(values: &[f64]) -> String {
    let mut out = String::new();
    push_point32(&mut out, values);
    out
}

/// Appends [`point32`] of `values` to `out`.
pub(super) fn push_point32(out: &mut String, values: &[f64]) {
    push_binary32_tuple(out, values, PAST_RANGE_POINT);
}

/// A tuple of binary64 values.
pub(super) fn tuple(values: &[f64]) -> String {
    let mut out = String::new();
    push_tuple(&mut out, values);
    out
}

/// Appends [`tuple`] of `values` to `out`.
pub(super) fn push_tuple(out: &mut String, values: &[f64]) {
    out.push('(');
    for (at, value) in values.iter().enumerate() {
        if at > 0 {
            out.push_str(", ");
        }
        push_real(out, *value);
    }
    out.push(')');
}

/// A tuple of binary32 values.
pub(super) fn tuple32(values: &[f32]) -> String {
    format!(
        "({})",
        values
            .iter()
            .map(|value| real32(*value))
            .collect::<Vec<_>>()
            .join(", ")
    )
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod format_parity_tests {
    use super::{
        push_formatted, push_real, push_real32, BoolToken, ConstToken, Emitter, LARGEST_PLAIN,
        SMALLEST_PLAIN,
    };

    fn ref_push_real(out: &mut String, value: f64) {
        if !value.is_finite() {
            out.push_str(super::non_finite(value));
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
            out.push_str(super::non_finite(f64::from(value)));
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
