// SPDX-License-Identifier: Apache-2.0
//! Bind retained expressions in their original Design streams before the
//! generator places the records together in one stream.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{HashMap, HashSet};

use cadmpeg_core::CodecError;

use crate::design::parameters::lex::{lex, Kind};
use cadmpeg_f3d_native::ids::native_stream;
use cadmpeg_f3d_native::records::parameters::DesignParameter;

#[derive(Default)]
pub(super) struct Renames<'a> {
    original: HashMap<(&'a str, &'a str), Option<&'a str>>,
    written: HashMap<&'a str, &'a str>,
    old: HashSet<(Option<&'a str>, &'a str)>,
    new: HashSet<&'a str>,
}

impl<'a> Renames<'a> {
    pub(super) fn new(
        records: &'a [DesignParameter],
        destination: impl Fn(&DesignParameter) -> Option<&'a str>,
    ) -> Self {
        let mut names = Self::default();
        for record in records {
            if let Some(name) = destination(record).filter(|name| *name != record.name()) {
                names.written.insert(&record.id, name);
                names.old.insert((native_stream(&record.id), record.name()));
                names.old.insert((None, record.name()));
                names.new.insert(name);
            }
        }
        if !names.is_empty() {
            for record in records {
                if let Some(stream) = native_stream(&record.id) {
                    cadmpeg_core::decode::insert_unique(
                        &mut names.original,
                        (stream, record.name()),
                        &record.id,
                    );
                }
            }
        }
        names
    }

    pub(super) fn is_empty(&self) -> bool {
        self.written.is_empty()
    }

    pub(super) fn rewrite(
        &self,
        owner: Option<&DesignParameter>,
        text: &str,
    ) -> Result<Option<String>, CodecError> {
        let scope = owner.and_then(|record| native_stream(&record.id));
        let mut cursor = 0_usize;
        let mut out_len = 0_usize;
        let mut splices = Vec::new();
        let mut replacements = Vec::new();
        for (at, word, kind) in lex(text) {
            if kind != Kind::Name || !(self.old.contains(&(scope, word)) || self.new.contains(word))
            {
                continue;
            }
            let unsafe_name = || {
                CodecError::InvalidInput(format!(
                    "F3D cannot preserve the binding of `{word}` in {} during parameter rename",
                    owner.map_or("an unresolved configuration column", |record| &record.id)
                ))
            };
            let name = scope
                .and_then(|stream| *self.original.get(&(stream, word))?)
                .and_then(|id| self.written.get(id))
                .ok_or_else(unsafe_name)?;
            let gap = at.checked_sub(cursor).ok_or_else(|| {
                CodecError::InvalidInput("parameter rename offset overflows usize".into())
            })?;
            out_len = out_len.checked_add(gap).ok_or_else(|| {
                CodecError::InvalidInput("parameter rename offset overflows usize".into())
            })?;
            replacements.push((out_len, *name));
            out_len = out_len.checked_add(name.len()).ok_or_else(|| {
                CodecError::InvalidInput("parameter rename offset overflows usize".into())
            })?;
            let end = at.checked_add(word.len()).ok_or_else(|| {
                CodecError::InvalidInput("parameter rename offset overflows usize".into())
            })?;
            splices.push(cadmpeg_core::bytes::Splice {
                range: at..end,
                with: std::borrow::Cow::Borrowed(name.as_bytes()),
            });
            cursor = end;
        }
        if splices.is_empty() {
            return Ok(None);
        }
        let output = cadmpeg_core::bytes::splice_str(text, &mut splices).map_err(|_| {
            CodecError::InvalidInput("parameter rename overlaps or leaves its expression".into())
        })?;
        {
            let mut tokens = lex(&output);
            for (at, name) in replacements {
                if tokens.find(|(offset, _, _)| *offset >= at) != Some((at, name, Kind::Name)) {
                    return Err(CodecError::InvalidInput(format!(
                        "F3D parameter rename to `{name}` changes the token boundaries in `{text}`"
                    )));
                }
            }
        }
        Ok(Some(output))
    }
}
