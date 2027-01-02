// SPDX-License-Identifier: Apache-2.0
//! The DOCTYPE of an XML text as roxmltree 0.21.1 reads it, and bounds on
//! what its entity references expand to.
//!
//! roxmltree reads the internal subset only: it stores each `<!ENTITY>`
//! declaration, skips `<!ELEMENT>`, `<!ATTLIST>` and `<!NOTATION>`, and
//! fetches no external subset. The session gives it a resolver that
//! expands every external entity to empty text.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::bytes::find_from;
use std::collections::{BTreeSet, HashSet};
use std::mem::size_of;
use std::ops::Range;

use super::{u64_from_index, xml_counts_checked, XmlCounts, XmlExpansion, XmlScope};

#[derive(Clone, Copy, Default)]
pub(super) struct Unread {
    pub(super) external_subset: bool,
    pub(super) attribute_defaults: bool,
    pub(super) external_references: u64,
}

pub(super) struct Expanded {
    pub(super) counts: XmlCounts,
    pub(super) expansion: XmlExpansion,
    /// Nesting levels past the document's: the elements an expansion
    /// opens and roxmltree's recursion per entity level.
    pub(super) depth: u64,
    pub(super) unread: Unread,
}

pub(super) enum Stop<E> {
    Refused(E),
    Unbounded,
    Malformed(String),
}

struct Declared<'text> {
    name: &'text [u8],
    value: Option<Range<usize>>,
}

#[derive(Clone, Copy, Default)]
struct Roots {
    text: u64,
    value: u64,
}

#[derive(Clone, Copy)]
enum Use {
    Text,
    Attribute,
}

impl Use {
    const ALL: [Self; 2] = [Self::Text, Self::Attribute];

    fn index(self, entity: usize) -> Option<usize> {
        entity
            .checked_mul(Self::ALL.len())?
            .checked_add(usize::from(matches!(self, Self::Attribute)))
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Visit {
    New,
    Open,
    Done,
}

#[derive(Clone, Copy)]
struct Plan {
    counts: XmlCounts,
    references: (usize, usize),
    bytes: u64,
    nested: u64,
    levels: u64,
    depth: u64,
    external: u64,
    visit: Visit,
}

/// The DOCTYPE's range in the text: the first markup after a byte order
/// mark, an XML declaration, comments, processing instructions and spaces,
/// where roxmltree reads it.
fn locate(bytes: &[u8]) -> Option<usize> {
    let mut at = if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        3
    } else {
        0
    };
    if bytes.get(at..)?.starts_with(b"<?xml ") {
        at = declaration_end(bytes, at)?;
    }
    loop {
        at = spaces(bytes, at);
        let tail = bytes.get(at..)?;
        if tail.starts_with(b"<!--") {
            at = find_from(bytes, b"-->", at.checked_add(4)?)?.checked_add(3)?;
        } else if tail.starts_with(b"<?") {
            at = find_from(bytes, b"?>", at.checked_add(2)?)?.checked_add(2)?;
        } else if tail.starts_with(b"<!DOCTYPE") {
            return Some(at);
        } else {
            return None;
        }
    }
}

fn declaration_end(bytes: &[u8], at: usize) -> Option<usize> {
    let mut quote = None::<u8>;
    for (index, &byte) in bytes.iter().enumerate().skip(at) {
        match quote {
            Some(open) if byte == open => quote = None,
            Some(_) => {}
            None if matches!(byte, b'"' | b'\'') => quote = Some(byte),
            None if bytes
                .get(index..)
                .is_some_and(|tail| tail.starts_with(b"?>")) =>
            {
                return index.checked_add(2)
            }
            None => {}
        }
    }
    None
}

fn is_xml_space(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\n' | b'\r')
}

fn advance_while(bytes: &[u8], mut at: usize, keep: impl Fn(u8) -> bool) -> usize {
    while bytes.get(at).copied().is_some_and(&keep) {
        let Some(next) = at.checked_add(1) else {
            break;
        };
        at = next;
    }
    at
}

fn spaces(bytes: &[u8], at: usize) -> usize {
    advance_while(bytes, at, is_xml_space)
}

fn name_end(bytes: &[u8], at: usize) -> usize {
    advance_while(bytes, at, |byte| {
        !is_xml_space(byte) && !matches!(byte, b'"' | b'\'' | b'%' | b'[' | b'>')
    })
}

fn literal_end(bytes: &[u8], at: usize) -> Result<usize, &'static str> {
    const MISSING: &str = "a DOCTYPE literal does not close";
    let quote = *bytes
        .get(at)
        .filter(|byte| matches!(byte, b'"' | b'\''))
        .ok_or("a DOCTYPE literal has no quote")?;
    let after_open = at.checked_add(1).ok_or(MISSING)?;
    let close = bytes
        .get(after_open..)
        .ok_or(MISSING)?
        .iter()
        .position(|&byte| byte == quote)
        .ok_or(MISSING)?;
    after_open
        .checked_add(close)
        .and_then(|end| end.checked_add(1))
        .ok_or(MISSING)
}

fn external_id_end(bytes: &[u8], at: usize) -> Result<usize, &'static str> {
    let tail = bytes.get(at..).unwrap_or_default();
    let public = tail.starts_with(b"PUBLIC");
    if !public && !tail.starts_with(b"SYSTEM") {
        return Err("a DOCTYPE external identifier is neither SYSTEM nor PUBLIC");
    }
    let after_keyword = at
        .checked_add(6)
        .ok_or("a DOCTYPE external identifier does not close")?;
    let mut end = literal_end(bytes, spaces(bytes, after_keyword))?;
    if public {
        end = literal_end(bytes, spaces(bytes, end))?;
    }
    Ok(end)
}

/// The DOCTYPE at `start` as roxmltree 0.21.1 reads it: its end and what it
/// leaves unread. `declare` receives each entity declaration in order.
fn walk<'text>(
    bytes: &'text [u8],
    start: usize,
    mut declare: impl FnMut(Declared<'text>),
) -> Result<(usize, Unread), &'static str> {
    const OPEN: &str = "the DOCTYPE does not close";
    let mut unread = Unread::default();
    let mut at = spaces(bytes, start.checked_add(b"<!DOCTYPE".len()).ok_or(OPEN)?);
    at = spaces(bytes, name_end(bytes, at));
    if bytes
        .get(at..)
        .is_some_and(|tail| tail.starts_with(b"SYSTEM") || tail.starts_with(b"PUBLIC"))
    {
        unread.external_subset = true;
        at = spaces(bytes, external_id_end(bytes, at)?);
    }
    match bytes.get(at) {
        Some(b'>') => return Ok((at.checked_add(1).ok_or(OPEN)?, unread)),
        Some(b'[') => at = at.checked_add(1).ok_or(OPEN)?,
        _ => return Err("the DOCTYPE has no internal subset or end"),
    }
    loop {
        at = spaces(bytes, at);
        let tail = bytes
            .get(at..)
            .filter(|tail| !tail.is_empty())
            .ok_or(OPEN)?;
        if tail.starts_with(b"<!ENTITY") {
            at = spaces(bytes, at.checked_add(b"<!ENTITY".len()).ok_or(OPEN)?);
            if bytes.get(at) == Some(&b'%') {
                at = spaces(bytes, at.checked_add(1).ok_or(OPEN)?);
            }
            let name_start = at;
            at = name_end(bytes, at);
            let name = bytes.get(name_start..at).unwrap_or_default();
            if name.is_empty() {
                return Err("an entity declaration has no name");
            }
            at = spaces(bytes, at);
            let value = if matches!(bytes.get(at), Some(b'"' | b'\'')) {
                let end = literal_end(bytes, at)?;
                let value = at.checked_add(1).ok_or(OPEN)?..end.checked_sub(1).ok_or(OPEN)?;
                at = end;
                Some(value)
            } else {
                at = spaces(bytes, external_id_end(bytes, at)?);
                if bytes
                    .get(at..)
                    .is_some_and(|tail| tail.starts_with(b"NDATA"))
                {
                    at = name_end(
                        bytes,
                        spaces(bytes, at.checked_add(b"NDATA".len()).ok_or(OPEN)?),
                    );
                }
                None
            };
            declare(Declared { name, value });
            at = spaces(bytes, at);
            if bytes.get(at) != Some(&b'>') {
                return Err("an entity declaration does not close");
            }
            at = at.checked_add(1).ok_or(OPEN)?;
        } else if tail.starts_with(b"<!--") {
            at = find_from(bytes, b"-->", at.checked_add(4).ok_or(OPEN)?)
                .ok_or(OPEN)?
                .checked_add(3)
                .ok_or(OPEN)?;
        } else if tail.starts_with(b"<?") {
            at = find_from(bytes, b"?>", at.checked_add(2).ok_or(OPEN)?)
                .ok_or(OPEN)?
                .checked_add(2)
                .ok_or(OPEN)?;
        } else if tail.starts_with(b"]") {
            at = spaces(bytes, at.checked_add(1).ok_or(OPEN)?);
            if bytes.get(at) != Some(&b'>') {
                return Err("the DOCTYPE's internal subset does not close");
            }
            return Ok((at.checked_add(1).ok_or(OPEN)?, unread));
        } else if [&b"<!ELEMENT"[..], b"<!ATTLIST", b"<!NOTATION"]
            .iter()
            .any(|keyword| tail.starts_with(keyword))
        {
            let close = find_from(bytes, b">", at).ok_or(OPEN)?;
            if tail.starts_with(b"<!ATTLIST")
                && bytes
                    .get(at..close)
                    .is_some_and(|text| text.iter().any(|byte| matches!(byte, b'"' | b'\'')))
            {
                unread.attribute_defaults = true;
            }
            at = close.checked_add(1).ok_or(OPEN)?;
        } else {
            return Err("the DOCTYPE's internal subset holds an unknown declaration");
        }
    }
}

pub(super) fn reference(tail: &[u8]) -> Option<&[u8]> {
    let rest = tail.strip_prefix(b"&")?;
    let length = rest.iter().position(|byte| {
        is_xml_space(*byte) || matches!(byte, b';' | b'&' | b'<' | b'>' | b'"' | b'\'')
    })?;
    let name = rest.get(..length)?;
    let predefined = matches!(name, b"lt" | b"gt" | b"amp" | b"apos" | b"quot");
    (rest.get(length) == Some(&b';') && !name.is_empty() && !name.starts_with(b"#") && !predefined)
        .then_some(name)
}

pub(super) struct RetryInsertion {
    at: usize,
    new_subset: bool,
}

pub(super) struct Prepared {
    pub(super) text: String,
    pub(super) at: usize,
    pub(super) inserted: usize,
}

pub(super) fn retry_insertion(text: &str) -> Option<RetryInsertion> {
    if matches!(
        xmlparser::Tokenizer::from(text).next(),
        Some(Ok(xmlparser::Token::Declaration {
            standalone: Some(true),
            ..
        }))
    ) {
        return None;
    }
    let bytes = text.as_bytes();
    let (end, _) = walk(bytes, locate(bytes)?, |_| {}).ok()?;
    let before_close = text
        .get(..end.checked_sub(1)?)?
        .trim_end_matches([' ', '\t', '\r', '\n']);
    if let Some(subset) = before_close.strip_suffix(']') {
        Some(RetryInsertion {
            at: subset.len(),
            new_subset: false,
        })
    } else {
        Some(RetryInsertion {
            at: end.checked_sub(1)?,
            new_subset: true,
        })
    }
}

impl RetryInsertion {
    pub(super) fn prepare(&self, source: &str) -> Option<Prepared> {
        use xmlparser::{Reference, Stream};

        const OPEN: &str = "<!ENTITY ";
        const CLOSE: &str = " SYSTEM ''>";
        let names = memchr::memchr_iter(b'&', source.as_bytes())
            .filter_map(|at| match Stream::from(&source[at..]).consume_reference() {
                Ok(Reference::Entity(name)) => Some(name),
                _ => None,
            })
            .collect::<BTreeSet<_>>();
        if names.is_empty() {
            return None;
        }
        let bracket = if self.new_subset { " []".len() } else { 0 };
        let inserted = names.iter().try_fold(bracket, |size, name| {
            size.checked_add(OPEN.len().checked_add(CLOSE.len())?)?
                .checked_add(name.len())
        })?;
        let mut text = String::with_capacity(source.len().checked_add(inserted)?);
        text.push_str(&source[..self.at]);
        if self.new_subset {
            text.push_str(" [");
        }
        for name in names {
            text.push_str(OPEN);
            text.push_str(name);
            text.push_str(CLOSE);
        }
        if self.new_subset {
            text.push(']');
        }
        text.push_str(&source[self.at..]);
        Some(Prepared {
            text,
            at: self.at,
            inserted,
        })
    }
}

pub(super) struct Doctype<'text> {
    pub(super) range: Range<usize>,
    unread: Unread,
    declared: Vec<Declared<'text>>,
    names: Vec<usize>,
    roots: Vec<Roots>,
    analysis: u64,
}

impl<'text> Doctype<'text> {
    pub(super) fn read<E>(
        text: &'text str,
        admit: impl FnOnce(u64) -> Result<(), E>,
    ) -> Result<Option<Self>, Stop<E>> {
        let bytes = text.as_bytes();
        let Some(start) = locate(bytes) else {
            return Ok(None);
        };
        let mut entities = 0_usize;
        let mut entity_overflow = false;
        let (end, unread) = walk(bytes, start, |_| match entities.checked_add(1) {
            Some(next) => entities = next,
            None => entity_overflow = true,
        })
        .map_err(|reason| Stop::Malformed(reason.to_owned()))?;
        if entity_overflow {
            return Err(Stop::Unbounded);
        }
        let references =
            memchr::memchr_iter(b'&', bytes.get(start..end).unwrap_or_default()).count();
        let plan_pair_bytes = u64_from_index(size_of::<Plan>())
            .checked_add(u64_from_index(size_of::<(usize, usize)>()))
            .ok_or(Stop::Unbounded)?;
        let per_entity = [
            size_of::<Declared<'_>>(),
            size_of::<usize>(),
            size_of::<Roots>(),
        ]
        .into_iter()
        .try_fold(0_u64, |sum, size| sum.checked_add(u64_from_index(size)))
        .and_then(|sum| {
            let per_use = u64_from_index(Use::ALL.len()).checked_mul(plan_pair_bytes)?;
            sum.checked_add(per_use)
        })
        .ok_or(Stop::Unbounded)?;
        let analysis = u64_from_index(entities)
            .checked_mul(per_entity)
            .and_then(|bytes| {
                let ref_bytes = u64_from_index(Use::ALL.len())
                    .checked_mul(u64_from_index(size_of::<usize>()))?;
                bytes.checked_add(u64_from_index(references).checked_mul(ref_bytes)?)
            })
            .ok_or(Stop::Unbounded)?;
        admit(analysis).map_err(Stop::Refused)?;
        let mut declared = Vec::new();
        declared
            .try_reserve_exact(entities)
            .map_err(|_| Stop::Unbounded)?;
        walk(bytes, start, |entity| declared.push(entity))
            .map_err(|reason| Stop::Malformed(reason.to_owned()))?;
        let mut names = (0..declared.len()).collect::<Vec<_>>();
        names.sort_unstable_by(|&left, &right| {
            declared[left]
                .name
                .cmp(declared[right].name)
                .then(left.cmp(&right))
        });
        names.dedup_by(|later, earlier| declared[*later].name == declared[*earlier].name);
        let mut roots = Vec::new();
        roots
            .try_reserve_exact(declared.len())
            .map_err(|_| Stop::Unbounded)?;
        for _ in 0..declared.len() {
            roots.push(Roots::default());
        }
        Ok(Some(Self {
            range: start..end,
            unread,
            roots,
            declared,
            names,
            analysis,
        }))
    }

    pub(super) fn analysis(&self) -> u64 {
        self.analysis
    }

    fn find(&self, name: &[u8]) -> Option<usize> {
        self.names
            .binary_search_by(|&index| self.declared[index].name.cmp(name))
            .ok()
            .and_then(|at| self.names.get(at).copied())
    }

    pub(super) fn refer(&mut self, name: &[u8], in_text: bool) -> bool {
        let Some(index) = self.find(name) else {
            return true;
        };
        let roots = &mut self.roots[index];
        let count = if in_text {
            &mut roots.text
        } else {
            &mut roots.value
        };
        let Some(next) = count.checked_add(1) else {
            return false;
        };
        *count = next;
        true
    }

    pub(super) fn expand<E>(
        &self,
        text: &'text str,
        prefixes: &mut HashSet<&'text [u8]>,
        mut check: impl FnMut() -> Result<(), E>,
        mut admit_prefix: impl FnMut(u64) -> Result<(), E>,
    ) -> Result<Expanded, Stop<E>> {
        let bytes = text.as_bytes();
        let capacity =
            memchr::memchr_iter(b'&', bytes.get(self.range.clone()).unwrap_or_default()).count();
        let ref_cap = capacity
            .checked_mul(Use::ALL.len())
            .ok_or(Stop::Unbounded)?;
        let mut references = Vec::new();
        references
            .try_reserve_exact(ref_cap)
            .map_err(|_| Stop::Unbounded)?;
        let plan_count = self
            .declared
            .len()
            .checked_mul(Use::ALL.len())
            .ok_or(Stop::Unbounded)?;
        let mut plans = Vec::new();
        plans
            .try_reserve_exact(plan_count)
            .map_err(|_| Stop::Unbounded)?;
        for entity in &self.declared {
            for usage in Use::ALL {
                let first = references.len();
                let mut counts = XmlCounts {
                    balanced: true,
                    ..XmlCounts::default()
                };
                let mut bytes_held = 0;
                if let Some(value) = &entity.value {
                    bytes_held = u64_from_index(value.len());
                    let mut refer = |name, usage: Use| {
                        let Some(index) = self.find(name) else {
                            return true;
                        };
                        let Some(slot) = usage.index(index) else {
                            return false;
                        };
                        references.push(slot);
                        true
                    };
                    match usage {
                        Use::Text => {
                            let scope = XmlScope {
                                range: value.clone(),
                                skip: 0..0,
                                open: 1,
                            };
                            counts = xml_counts_checked(
                                text,
                                &scope,
                                prefixes,
                                &mut check,
                                &mut admit_prefix,
                                |name, in_text| {
                                    let usage = if in_text { Use::Text } else { Use::Attribute };
                                    refer(name, usage)
                                },
                            )?;
                        }
                        Use::Attribute => {
                            for at in value.clone() {
                                check().map_err(Stop::Refused)?;
                                if let Some(slice) = bytes.get(at..value.end) {
                                    if let Some(name) = reference(slice) {
                                        if !refer(name, Use::Attribute) {
                                            return Err(Stop::Unbounded);
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                plans.push(Plan {
                    counts,
                    references: (first, references.len()),
                    bytes: bytes_held,
                    nested: 0,
                    levels: 1,
                    depth: counts.depth.max(2).abs_diff(2),
                    external: u64::from(entity.value.is_none()),
                    visit: Visit::New,
                });
            }
        }
        let mut stack = Vec::new();
        stack
            .try_reserve_exact(plan_count)
            .map_err(|_| Stop::Unbounded)?;
        let names = self
            .declared
            .iter()
            .try_fold(u64_from_index(self.declared.len()), |sum, entity| {
                sum.checked_add(u64_from_index(entity.name.len()))
            })
            .ok_or(Stop::Unbounded)?;
        let mut expanded = Expanded {
            counts: XmlCounts::default(),
            expansion: XmlExpansion {
                declared: u64_from_index(self.declared.len()),
                analysis: self.analysis,
                ..XmlExpansion::default()
            },
            depth: 0,
            unread: self.unread,
        };
        let mut levels = 0;
        let root_counts = self
            .roots
            .iter()
            .flat_map(|roots| [roots.text, roots.value]);
        for (root, count) in root_counts.enumerate() {
            if count == 0 {
                continue;
            }
            self.fold(root, &references, &mut plans, &mut stack)?;
            let plan = plans[root];
            let mut counts = expanded
                .counts
                .plus(&plan.counts, count)
                .ok_or(Stop::Unbounded)?;
            let expansions = plan.nested.checked_add(1).ok_or(Stop::Unbounded)?;
            let scaled = |value: u64| value.checked_mul(count);
            counts.copied = counts
                .copied
                .checked_add(scaled(plan.bytes).ok_or(Stop::Unbounded)?)
                .ok_or(Stop::Unbounded)?;
            let references = scaled(expansions).ok_or(Stop::Unbounded)?;
            counts.copies = counts
                .copies
                .checked_add(references)
                .ok_or(Stop::Unbounded)?;
            expanded.counts = counts;
            expanded.expansion.references = expanded
                .expansion
                .references
                .checked_add(references)
                .ok_or(Stop::Unbounded)?;
            expanded.unread.external_references = expanded
                .unread
                .external_references
                .checked_add(scaled(plan.external).ok_or(Stop::Unbounded)?)
                .ok_or(Stop::Unbounded)?;
            expanded.depth = expanded.depth.max(plan.depth);
            levels = plan.levels.max(levels);
        }
        expanded.depth = expanded.depth.checked_add(levels).ok_or(Stop::Unbounded)?;
        expanded.expansion.lookups = expanded
            .expansion
            .references
            .checked_mul(names)
            .ok_or(Stop::Unbounded)?;
        expanded.expansion.attributes = expanded.counts.attributes != 0;
        Ok(expanded)
    }

    fn fold<E>(
        &self,
        root: usize,
        references: &[usize],
        plans: &mut [Plan],
        stack: &mut Vec<(usize, usize)>,
    ) -> Result<(), Stop<E>> {
        if plans[root].visit != Visit::New {
            return Ok(());
        }
        plans[root].visit = Visit::Open;
        stack.push((root, plans[root].references.0));
        while let Some(&mut (entity, ref mut next)) = stack.last_mut() {
            let (_, last) = plans[entity].references;
            if *next < last {
                let target = references[*next];
                *next = next.checked_add(1).ok_or(Stop::Unbounded)?;
                match plans[target].visit {
                    Visit::New => {
                        plans[target].visit = Visit::Open;
                        stack.push((target, plans[target].references.0));
                    }
                    Visit::Open => {
                        let decl = target.checked_div(Use::ALL.len()).ok_or(Stop::Unbounded)?;
                        return Err(Stop::Malformed(format!(
                            "entity {:?} refers to itself",
                            String::from_utf8_lossy(self.declared[decl].name)
                        )));
                    }
                    Visit::Done => {}
                }
                continue;
            }
            stack.pop();
            let mut plan = plans[entity];
            if !plan.counts.balanced {
                let decl = entity.checked_div(Use::ALL.len()).ok_or(Stop::Unbounded)?;
                return Err(Stop::Malformed(format!(
                    "entity {:?} expands to content that does not nest",
                    String::from_utf8_lossy(self.declared[decl].name)
                )));
            }
            let (first, last) = plan.references;
            let mut deepest = 0;
            let mut levels = 0;
            for &target in references.get(first..last).unwrap_or_default() {
                let nested = plans[target];
                plan.counts = plan.counts.plus(&nested.counts, 1).ok_or(Stop::Unbounded)?;
                plan.bytes = plan
                    .bytes
                    .checked_add(nested.bytes)
                    .ok_or(Stop::Unbounded)?;
                plan.nested = nested
                    .nested
                    .checked_add(1)
                    .and_then(|count| plan.nested.checked_add(count))
                    .ok_or(Stop::Unbounded)?;
                plan.external = plan
                    .external
                    .checked_add(nested.external)
                    .ok_or(Stop::Unbounded)?;
                deepest = nested.depth.max(deepest);
                levels = nested.levels.max(levels);
            }
            plan.depth = plan.depth.checked_add(deepest).ok_or(Stop::Unbounded)?;
            plan.levels = levels.checked_add(1).ok_or(Stop::Unbounded)?;
            plan.visit = Visit::Done;
            plans[entity] = plan;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
