// SPDX-License-Identifier: Apache-2.0
//! Streaming JSON struct walker built on [`write_json`].
//!
//! Tracks container path segments (`Vec<String>`) without separator collisions
//! and optionally records non-map `"kind"` tags and raw JSON slices for
//! selected structs.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::cell::RefCell;

use serde::Serialize;
use serde_json::Value;

use cadmpeg_ir::hash::finite_json::admission::CanonicalAdmission;
use cadmpeg_ir::hash::finite_json::{write_json, CanonicalJsonError, JsonFloats, Structs};

pub(super) trait WalkHook {
    /// Called when a struct starts. Returns whether to capture its JSON text
    /// until the matching [`Self::end`].
    fn begin(
        &mut self,
        name: &'static str,
        path: impl FnOnce() -> Vec<String>,
        start: usize,
    ) -> bool;
    /// Called when a struct ends, with the buffered text slice if captured.
    /// Returns whether the ending struct was captured.
    fn end(&mut self, text: &[u8]) -> bool;
}

pub(super) fn walk_json<T: Serialize + ?Sized>(
    record: &T,
    track_tags: bool,
    hook: &mut impl WalkHook,
) -> Result<(), CanonicalJsonError> {
    let reader = RefCell::new(Reader::new(track_tags, hook));
    let structs: &dyn Structs = &Sink(&reader);
    write_json(
        CanonicalAdmission::unlimited(),
        JsonFloats::SerdeJson,
        Some(structs),
        &mut Sink(&reader),
        record,
    )
}

pub(super) fn parse_value(text: &[u8]) -> Option<Value> {
    std::str::from_utf8(text)
        .ok()
        .and_then(|text| cadmpeg_ir::json_text::replay::value(text).ok())
}

pub(super) fn format_path(path: &[String]) -> String {
    let mut out = String::new();
    for segment in path {
        out.push('/');
        out.push_str(segment);
    }
    out
}

enum Container {
    Array {
        index: usize,
    },
    Object {
        map: bool,
        tags: Vec<String>,
        key: Vec<u8>,
        has_key: bool,
        expects_key: bool,
        tag_from: Option<usize>,
    },
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum StrState {
    Outside,
    Value,
    Key,
    EscapedValue,
    EscapedKey,
}

struct Reader<'h, H> {
    track_tags: bool,
    containers: Vec<Container>,
    string: StrState,
    map_next: bool,
    text: Vec<u8>,
    captures: usize,
    hook: &'h mut H,
}

impl<'h, H: WalkHook> Reader<'h, H> {
    fn new(track_tags: bool, hook: &'h mut H) -> Self {
        Self {
            track_tags,
            containers: Vec::new(),
            string: StrState::Outside,
            map_next: false,
            text: Vec::new(),
            captures: 0,
            hook,
        }
    }

    fn read(&mut self, byte: u8) {
        if self.track_tags || self.captures > 0 {
            self.text.push(byte);
        }
        match self.string {
            StrState::EscapedValue => {
                self.string = StrState::Value;
                return;
            }
            StrState::EscapedKey => {
                if let Some(Container::Object { key, .. }) = self.containers.last_mut() {
                    key.push(byte);
                }
                self.string = StrState::Key;
                return;
            }
            StrState::Value | StrState::Key => {
                let in_key = self.string == StrState::Key;
                if byte == b'\\' {
                    self.string = if in_key {
                        StrState::EscapedKey
                    } else {
                        StrState::EscapedValue
                    };
                } else if byte == b'"' {
                    self.string = StrState::Outside;
                    return;
                }
                if in_key {
                    if let Some(Container::Object { key, .. }) = self.containers.last_mut() {
                        key.push(byte);
                    }
                }
                return;
            }
            StrState::Outside => {}
        }
        match byte {
            b'"' => {
                let mut is_key = false;
                if let Some(Container::Object {
                    key,
                    has_key,
                    expects_key,
                    ..
                }) = self.containers.last_mut()
                {
                    if *expects_key {
                        *expects_key = false;
                        *has_key = true;
                        key.clear();
                        is_key = true;
                    }
                }
                self.string = if is_key {
                    StrState::Key
                } else {
                    StrState::Value
                };
            }
            b'{' => self.containers.push(Container::Object {
                map: std::mem::take(&mut self.map_next),
                tags: Vec::new(),
                key: Vec::new(),
                has_key: false,
                expects_key: true,
                tag_from: None,
            }),
            b'[' => self.containers.push(Container::Array { index: 0 }),
            b'}' | b']' => {
                self.containers.pop();
            }
            b':' if self.track_tags => {
                if let Some(Container::Object {
                    map: false,
                    key,
                    tag_from,
                    ..
                }) = self.containers.last_mut()
                {
                    if key.as_slice() == b"kind" {
                        *tag_from = Some(self.text.len());
                    }
                }
            }
            b',' => match self.containers.last_mut() {
                Some(Container::Array { index }) => {
                    if let Some(next) = index.checked_add(1_usize) {
                        *index = next;
                    }
                }
                Some(Container::Object {
                    tags,
                    expects_key,
                    tag_from,
                    ..
                }) => {
                    if let Some(from) = tag_from.take() {
                        if let Some(end) = self.text.len().checked_sub(1_usize) {
                            tags.extend(tag_text(&self.text[from..end]));
                        }
                    }
                    *expects_key = true;
                }
                None => {}
            },
            _ => {}
        }
    }

    fn begin(&mut self, name: &'static str) {
        let start = self.text.len();
        let track_tags = self.track_tags;
        let containers = &self.containers;
        let captured = self
            .hook
            .begin(name, || build_path(track_tags, containers), start);
        if captured {
            if let Some(next) = self.captures.checked_add(1_usize) {
                self.captures = next;
            }
        }
    }

    fn end(&mut self) {
        if self.hook.end(&self.text) {
            if let Some(next) = self.captures.checked_sub(1_usize) {
                self.captures = next;
            }
            if self.captures == 0 && !self.track_tags {
                self.text.clear();
            }
        }
    }
}

fn build_path(track_tags: bool, containers: &[Container]) -> Vec<String> {
    let mut path = Vec::new();
    for container in containers {
        match container {
            Container::Array { index } => path.push(index.to_string()),
            Container::Object {
                tags, key, has_key, ..
            } => {
                if track_tags {
                    path.extend(tags.iter().cloned());
                }
                if *has_key {
                    path.push(key_text(key));
                }
            }
        }
    }
    path
}

fn key_text(raw: &[u8]) -> String {
    if !raw.contains(&b'\\') {
        return String::from_utf8_lossy(raw).into_owned();
    }
    let cap = raw.len().checked_add(2_usize).map_or(raw.len(), |n| n);
    let mut quoted = String::with_capacity(cap);
    quoted.push('"');
    quoted.push_str(&String::from_utf8_lossy(raw));
    quoted.push('"');
    serde_json::from_str(&quoted).unwrap_or_default()
}

fn tag_text(text: &[u8]) -> Option<String> {
    match parse_value(text)? {
        Value::String(text) => Some(text),
        Value::Bool(flag) => Some(flag.to_string()),
        Value::Number(number) if !number.is_f64() => Some(number.to_string()),
        _ => None,
    }
}

struct Sink<'a, 'h, H>(&'a RefCell<Reader<'h, H>>);

impl<H: WalkHook> Structs for Sink<'_, '_, H> {
    fn begin(&self, name: &'static str) {
        self.0.borrow_mut().begin(name);
    }

    fn end(&self) {
        self.0.borrow_mut().end();
    }

    fn map(&self) {
        self.0.borrow_mut().map_next = true;
    }
}

impl<H: WalkHook> std::io::Write for Sink<'_, '_, H> {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        let mut reader = self.0.borrow_mut();
        for &byte in bytes {
            reader.read(byte);
        }
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
