// SPDX-License-Identifier: Apache-2.0
//! Bind retained expressions in their original Design streams before the
//! generator places the records together in one stream.

use std::collections::{HashMap, HashSet};

use cadmpeg_core::CodecError;

use crate::design::parameters::lex::{lex, Kind};
use crate::ids::native_stream;
use crate::records::parameters::DesignParameter;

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
                    names
                        .original
                        .entry((stream, record.name()))
                        .and_modify(|id| *id = None)
                        .or_insert(Some(&record.id));
                }
            }
        }
        names
    }

    pub(super) fn is_empty(&self) -> bool {
        self.written.is_empty()
    }

    /// Change only name tokens. A name swap must resolve both operands
    /// against the source, including records absent from the neutral design.
    pub(super) fn rewrite(
        &self,
        owner: Option<&DesignParameter>,
        text: &str,
    ) -> Result<Option<String>, CodecError> {
        let scope = owner.and_then(|record| native_stream(&record.id));
        let mut output = String::new();
        let mut start = 0;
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
            output.push_str(&text[start..at]);
            replacements.push((output.len(), *name));
            output.push_str(name);
            start = at + word.len();
        }
        if start == 0 {
            return Ok(None);
        }
        output.push_str(&text[start..]);
        // An adjacent number can consume a new name as its exponent.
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
