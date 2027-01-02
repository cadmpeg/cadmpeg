// SPDX-License-Identifier: Apache-2.0
//! Stream a `Serialize` value through `write_json` with [`Structs`]
//! callbacks, tracking JSON container paths and capturing selected struct
//! slices as `serde_json::Map<String, Value>`.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::cell::RefCell;

use serde::Serialize;
use serde_json::{Map, Value};

use cadmpeg_ir::hash::finite_json::admission::CanonicalAdmission;
use cadmpeg_ir::hash::finite_json::{write_json, CanonicalJsonError, JsonFloats, Structs};

pub(in crate::validate) enum Action<T> {
    Enter,
    SkipSubtree,
    Capture { token: T, skip_children: bool },
}

pub(in crate::validate) trait StructVisitor {
    type Token;

    fn enter(&mut self, name: &'static str) -> Action<Self::Token>;
    fn finish(&mut self, token: Self::Token, path: Vec<String>, object: Map<String, Value>);
}

pub(in crate::validate) fn walk_structs<T: Serialize + ?Sized, V: StructVisitor>(
    value: &T,
    track_kind_tags: bool,
    visitor: &mut V,
) -> Result<(), CanonicalJsonError> {
    let reader = RefCell::new(Reader {
        track_kind_tags,
        visitor,
        containers: Vec::new(),
        string: StringState::Outside,
        capture_field: FieldState::None,
        map_next: false,
        tag_depth: 0,
        tag: Vec::new(),
        structs: Vec::new(),
        unentered: 0,
        captures: 0,
        text: Vec::new(),
    });
    let structs: &dyn Structs = &Sink(&reader);
    write_json(
        CanonicalAdmission::unlimited(),
        JsonFloats::SerdeJson,
        Some(structs),
        &mut Sink(&reader),
        value,
    )
}

enum Role<T> {
    Entered,
    Skipped,
    Captured {
        token: T,
        path: Vec<String>,
        start: usize,
        skipped: bool,
    },
}

enum Container {
    Array {
        index: usize,
    },
    Object {
        map: bool,
        tags: Vec<String>,
        key: Vec<u8>,
        expects_key: bool,
        has_key: bool,
    },
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum StringState {
    Outside,
    Inside,
    Escaped,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FieldState {
    None,
    Key,
    Tag,
}

struct Reader<'v, V: StructVisitor> {
    track_kind_tags: bool,
    visitor: &'v mut V,
    containers: Vec<Container>,
    string: StringState,
    capture_field: FieldState,
    map_next: bool,
    tag_depth: usize,
    tag: Vec<u8>,
    structs: Vec<Role<V::Token>>,
    unentered: usize,
    captures: usize,
    text: Vec<u8>,
}

impl<V: StructVisitor> Reader<'_, V> {
    fn in_tag(&self) -> bool {
        self.capture_field == FieldState::Tag
    }

    fn finish_tag(&mut self) {
        if !self.in_tag() {
            return;
        }
        self.capture_field = FieldState::None;
        let parsed = (self.tag_depth == 0)
            .then(|| json_value(&self.tag))
            .flatten()
            .and_then(|value| match value {
                Value::String(text) => Some(text),
                Value::Bool(flag) => Some(flag.to_string()),
                Value::Number(number) if !number.is_f64() => Some(number.to_string()),
                _ => None,
            });
        self.tag.clear();
        self.tag_depth = 0;
        if let (Some(text), Some(Container::Object { tags, .. })) =
            (parsed, self.containers.last_mut())
        {
            tags.push(text);
        }
    }

    fn read(&mut self, byte: u8) {
        if self.captures > 0 {
            self.text.push(byte);
        }
        if self.string != StringState::Outside {
            let push_tag = self.in_tag() && self.tag_depth == 0;
            if self.string == StringState::Escaped {
                self.string = StringState::Inside;
            } else if byte == b'\\' {
                self.string = StringState::Escaped;
            } else if byte == b'"' {
                self.string = StringState::Outside;
                if self.capture_field == FieldState::Key {
                    self.capture_field = FieldState::None;
                } else if push_tag {
                    self.tag.push(byte);
                }
                return;
            }
            if self.capture_field == FieldState::Key {
                if let Some(Container::Object { key, .. }) = self.containers.last_mut() {
                    key.push(byte);
                }
            } else if push_tag {
                self.tag.push(byte);
            }
            return;
        }
        match byte {
            b'"' => {
                self.string = StringState::Inside;
                if let Some(Container::Object {
                    key,
                    expects_key,
                    has_key,
                    ..
                }) = self.containers.last_mut()
                {
                    if *expects_key {
                        *expects_key = false;
                        *has_key = true;
                        key.clear();
                        self.capture_field = FieldState::Key;
                        return;
                    }
                }
                if self.in_tag() && self.tag_depth == 0 {
                    self.tag.push(byte);
                }
            }
            b'{' => {
                if self.in_tag() {
                    enter_level(&mut self.tag_depth);
                }
                self.containers.push(Container::Object {
                    map: std::mem::take(&mut self.map_next),
                    tags: Vec::new(),
                    key: Vec::new(),
                    expects_key: true,
                    has_key: false,
                });
            }
            b'[' => {
                if self.in_tag() {
                    enter_level(&mut self.tag_depth);
                }
                self.containers.push(Container::Array { index: 0 });
            }
            b'}' | b']' => {
                if self.in_tag() {
                    if self.tag_depth == 0 {
                        self.finish_tag();
                    } else {
                        leave_level(&mut self.tag_depth);
                    }
                }
                self.containers.pop();
            }
            b':' => {
                if self.track_kind_tags {
                    if let Some(Container::Object {
                        map: false,
                        key,
                        has_key: true,
                        ..
                    }) = self.containers.last()
                    {
                        if key == b"kind" && !self.in_tag() {
                            self.capture_field = FieldState::Tag;
                            self.tag_depth = 0;
                            self.tag.clear();
                            return;
                        }
                    }
                }
                if self.in_tag() && self.tag_depth == 0 {
                    self.tag.push(byte);
                }
            }
            b',' => {
                if self.in_tag() && self.tag_depth == 0 {
                    self.finish_tag();
                }
                match self.containers.last_mut() {
                    Some(Container::Array { index }) => enter_level(index),
                    Some(Container::Object {
                        expects_key,
                        has_key,
                        ..
                    }) => {
                        *expects_key = true;
                        *has_key = false;
                    }
                    None => {}
                }
            }
            _ => {
                if self.in_tag() && self.tag_depth == 0 {
                    self.tag.push(byte);
                }
            }
        }
    }

    fn path(&self) -> Vec<String> {
        let mut path = Vec::new();
        for container in &self.containers {
            match container {
                Container::Array { index } => path.push(index.to_string()),
                Container::Object {
                    tags, key, has_key, ..
                } => {
                    path.extend(tags.iter().cloned());
                    if *has_key {
                        path.push(key_text(key));
                    }
                }
            }
        }
        path
    }

    fn begin(&mut self, name: &'static str) {
        if self.unentered > 0 {
            enter_level(&mut self.unentered);
            self.structs.push(Role::Skipped);
            return;
        }
        let role = match self.visitor.enter(name) {
            Action::Enter => Role::Entered,
            Action::SkipSubtree => {
                enter_level(&mut self.unentered);
                Role::Skipped
            }
            Action::Capture {
                token,
                skip_children,
            } => {
                enter_level(&mut self.captures);
                if skip_children {
                    enter_level(&mut self.unentered);
                }
                Role::Captured {
                    token,
                    path: self.path(),
                    start: self.text.len(),
                    skipped: skip_children,
                }
            }
        };
        self.structs.push(role);
    }

    fn end(&mut self) {
        match self.structs.pop() {
            Some(Role::Captured {
                token,
                path,
                start,
                skipped,
            }) => {
                if skipped {
                    leave_level(&mut self.unentered);
                }
                let parsed = json_value(&self.text[start..]);
                leave_level(&mut self.captures);
                if self.captures == 0 {
                    self.text.clear();
                }
                if let Some(Value::Object(object)) = parsed {
                    self.visitor.finish(token, path, object);
                }
            }
            Some(Role::Skipped) => leave_level(&mut self.unentered),
            Some(Role::Entered) | None => {}
        }
    }
}

/// The counts are bounded by the length of the text in memory, so neither
/// step can leave the range of `usize`.
fn enter_level(count: &mut usize) {
    if let Some(next) = count.checked_add(1) {
        *count = next;
    }
}

fn leave_level(count: &mut usize) {
    if let Some(next) = count.checked_sub(1) {
        *count = next;
    }
}

fn json_value(bytes: &[u8]) -> Option<Value> {
    std::str::from_utf8(bytes)
        .ok()
        .and_then(|text| cadmpeg_ir::json_text::replay::value(text).ok())
}

fn key_text(raw: &[u8]) -> String {
    if !raw.contains(&b'\\') {
        return String::from_utf8_lossy(raw).into_owned();
    }
    let mut quoted = Vec::new();
    // discarded-value: fallible pre-allocation hint; extends stay bounded by raw.len()
    let _ = quoted.try_reserve_exact(raw.len());
    quoted.push(b'"');
    quoted.extend_from_slice(raw);
    quoted.push(b'"');
    match json_value(&quoted) {
        Some(Value::String(text)) => text,
        _ => String::new(),
    }
}

struct Sink<'a, V: StructVisitor>(&'a RefCell<Reader<'a, V>>);

impl<V: StructVisitor> Structs for Sink<'_, V> {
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

impl<V: StructVisitor> std::io::Write for Sink<'_, V> {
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
