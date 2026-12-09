// SPDX-License-Identifier: Apache-2.0
//! DATA instances parsed on several threads.
//!
//! The DATA section is cut into byte ranges that each start at a candidate
//! instance name. Each range is parsed by its own parser in a decode context
//! resumed from the section's checkpoint. The ranges are then accepted in
//! source order while each one starts where the accepted prefix ends, holds
//! no given-up or omitted statement, repeats no instance name, and its
//! resource trace replays against the caller's context. The first range that
//! fails any of these is not used: the serial loop parses the rest of the
//! section from where the accepted prefix ends, so the records, diagnostics,
//! charges and any refusal are those of a serial parse.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::{DecodeArena, DecodeCheckpoint, DecodeTrace};

use super::{ParseDiagnostic, Parser, RawRecord};
use crate::lex::{Token, TokenKind};

/// Sections shorter than this are parsed on the calling thread alone.
const MIN_PARALLEL_BYTES: usize = 4 << 20;
/// Each range is at least this long, so a thread has enough work to repay
/// its start.
const MIN_RANGE_BYTES: usize = 1 << 20;
/// Most ranges one section is cut into.
const RANGE_CEILING: usize = 16;
/// The stack of each parsing thread. Nested parameter lists recurse; this is
/// the main thread's usual stack, so a range nests as deep as a serial parse.
const RANGE_STACK_BYTES: usize = 8 << 20;

/// One range's parse, ready to be accepted after the ranges before it.
struct RangeParse {
    start: usize,
    /// The records in source order, each name once.
    records: Vec<(u64, RawRecord)>,
    /// The instance names of `records` in ascending order.
    names: Vec<u64>,
    diagnostics: Vec<ParseDiagnostic>,
    /// The token after the last record: the next range's first instance
    /// name, `ENDSEC`, or the end of input.
    current: Option<Token>,
    /// The end of the last record's semicolon.
    last_end: usize,
    /// Where the lexer stands after `current`.
    lexer_at: usize,
    trace: DecodeTrace,
}

impl Parser<'_, '_, '_> {
    /// Parses a prefix of the DATA section that starts at the current token
    /// on several threads and leaves the parser after it, as the serial loop
    /// would. Leaves the parser where it is when the section is short, the
    /// host runs one thread, or the first range cannot be used.
    pub(super) fn parse_data_ranges(
        &mut self,
        records: &mut BTreeMap<u64, RawRecord>,
        stated: &mut BTreeSet<u64>,
    ) {
        if !self.parallel_data
            || !matches!(
                self.current.as_ref().map(|token| &token.kind),
                Some(TokenKind::Instance(_))
            )
        {
            return;
        }
        let input = self.lexer.input();
        let start = self.current_offset();
        let threads = std::thread::available_parallelism().map_or(1, std::num::NonZero::get);
        let starts = range_starts(input, start, threads);
        if starts.len() < 2 {
            return;
        }
        let checkpoint = self.budget.checkpoint();
        let parses = std::thread::scope(|scope| {
            let mut handles = Vec::new();
            for (index, &from) in starts.iter().enumerate() {
                let to = starts.get(index + 1).copied().unwrap_or(input.len());
                let checkpoint = &checkpoint;
                let handle = std::thread::Builder::new()
                    .stack_size(RANGE_STACK_BYTES)
                    .spawn_scoped(scope, move || parse_range(input, from, to, checkpoint));
                handles.push(handle);
            }
            handles
                .into_iter()
                .map(|handle| handle.ok().and_then(|handle| handle.join().ok().flatten()))
                .collect::<Vec<_>>()
        });
        let mut at = start;
        let mut accepted_names = Vec::<Vec<u64>>::new();
        let mut accepted = Vec::new();
        let mut resume = None;
        for parse in parses {
            let Some(parse) = parse else {
                break;
            };
            let follows = matches!(
                parse.current.as_ref().map(|token| &token.kind),
                None | Some(TokenKind::Instance(_))
            ) || matches!(
                parse.current.as_ref().map(|token| &token.kind),
                Some(TokenKind::Name(name)) if name == "ENDSEC"
            );
            let new_names = disjoint_from_set(&parse.names, stated)
                && accepted_names
                    .iter()
                    .all(|names| disjoint(&parse.names, names));
            if parse.start != at
                || !follows
                || !new_names
                || !self.budget.accept_trace(&parse.trace)
            {
                break;
            }
            accepted_names.push(parse.names);
            accepted.push(parse.records);
            self.diagnostics.extend(parse.diagnostics);
            at = parse
                .current
                .as_ref()
                .map_or(input.len(), |token| token.span.start);
            resume = Some((parse.current, parse.last_end, parse.lexer_at));
        }
        let mut parsed = Vec::with_capacity(accepted.iter().map(Vec::len).sum());
        for range in accepted {
            parsed.extend(range);
        }
        if stated.is_empty() {
            *stated = parsed.iter().map(|(id, _)| *id).collect();
            *records = parsed.into_iter().collect();
        } else {
            for (id, record) in parsed {
                stated.insert(id);
                records.insert(id, record);
            }
        }
        if let Some((current, last_end, lexer_at)) = resume {
            self.lexer.seek(lexer_at);
            self.last_end = last_end;
            self.current = current;
        }
    }
}

/// Parses the records that start in `from..to` in a context resumed from
/// `checkpoint`. `None` when a statement in the range is given up, an
/// instance name repeats, or the parse fails: the serial loop then reads it.
fn parse_range(
    input: &[u8],
    from: usize,
    to: usize,
    checkpoint: &DecodeCheckpoint,
) -> Option<RangeParse> {
    let arena = DecodeArena::new();
    let ctx = checkpoint.resume(&arena);
    let mut parser = Parser::new(input, &ctx);
    parser.defer_lexical_errors = true;
    parser.lexer.seek(from);
    parser.last_end = from;
    parser.current = parser.lex_next().ok()?;
    let mut records = Vec::new();
    while parser.current_offset() < to && !parser.peek_name("ENDSEC") && parser.current.is_some() {
        records.push(parser.statement_part(Parser::record).ok()?.ok()?);
    }
    let mut names = records.iter().map(|(id, _)| *id).collect::<Vec<_>>();
    names.sort_unstable();
    if names.windows(2).any(|pair| pair[0] == pair[1]) {
        return None;
    }
    let trace = ctx.take_trace();
    Some(RangeParse {
        start: from,
        records,
        names,
        diagnostics: parser.diagnostics,
        lexer_at: parser.lexer.position(),
        last_end: parser.last_end,
        current: parser.current,
        trace,
    })
}

/// Whether no name of the ascending `names` is in `set`.
fn disjoint_from_set(names: &[u64], set: &BTreeSet<u64>) -> bool {
    let (Some(&lowest), Some(&highest)) = (names.first(), names.last()) else {
        return true;
    };
    set.range(lowest..=highest)
        .all(|name| names.binary_search(name).is_err())
}

/// Whether the ascending `left` and `right` share no name.
fn disjoint(left: &[u64], right: &[u64]) -> bool {
    if let (Some(left_first), Some(left_last), Some(right_first), Some(right_last)) =
        (left.first(), left.last(), right.first(), right.last())
    {
        if left_last < right_first || right_last < left_first {
            return true;
        }
    }
    let (mut left, mut right) = (left.iter().peekable(), right.iter().peekable());
    while let (Some(&&a), Some(&&b)) = (left.peek(), right.peek()) {
        match a.cmp(&b) {
            std::cmp::Ordering::Less => {
                left.next();
            }
            std::cmp::Ordering::Greater => {
                right.next();
            }
            std::cmp::Ordering::Equal => return false,
        }
    }
    true
}

/// The first byte of each range of the section from `start`: `start`, then
/// one instance name that follows a semicolon past each even cut. A cut may
/// fall inside a string; the range before it then does not end there, and
/// is accepted only up to where it does end.
pub(super) fn range_starts(input: &[u8], start: usize, threads: usize) -> Vec<usize> {
    let Some(length) = input.len().checked_sub(start) else {
        return Vec::new();
    };
    if threads < 2 || length < MIN_PARALLEL_BYTES {
        return Vec::new();
    }
    let ranges = threads
        .min(RANGE_CEILING)
        .min(length / MIN_RANGE_BYTES)
        .max(1);
    let step = length / ranges;
    let mut starts = vec![start];
    for index in 1..ranges {
        let cut = start + step * index;
        let Some(next) = instance_after_semicolon(input, cut) else {
            break;
        };
        if starts.last().is_some_and(|&last| next > last) {
            starts.push(next);
        }
    }
    starts
}

/// The offset of the first `#` at or after `at` that begins an instance name
/// and follows a semicolon across only spaces and line breaks.
fn instance_after_semicolon(input: &[u8], at: usize) -> Option<usize> {
    let mut search = at;
    loop {
        let hash = search + input.get(search..)?.iter().position(|&byte| byte == b'#')?;
        let digit = input.get(hash + 1).is_some_and(u8::is_ascii_digit);
        let after_semicolon = input[..hash]
            .iter()
            .rev()
            .find(|byte| !matches!(byte, b' ' | b'\t' | b'\r' | b'\n'))
            == Some(&b';');
        if digit && after_semicolon {
            return Some(hash);
        }
        search = hash + 1;
    }
}
