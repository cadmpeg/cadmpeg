// SPDX-License-Identifier: Apache-2.0
//! Native string classification through registered record readers.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
use cadmpeg_core::text::file_name;
use cadmpeg_core::text::hex_value;
use cadmpeg_core::{bytes, CodecError};
use serde::de::DeserializeOwned;
use serde_json::Value;
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
};

/// The string pointers of one native record that its reader constrains.
#[derive(Debug, Default, PartialEq, Eq, cadmpeg_derive::New)]
pub struct RecordFields {
    /// Pointers of strings that the reader admits as tokens.
    pub tokens: BTreeSet<String>,
    /// Pointers of [`super::bytes::NativeBytes`] payloads and of arrays whose
    /// numbers are bytes or UTF-16 code units.
    pub payloads: BTreeSet<String>,
}

/// Codec-constrained string pointers, indexed by native record identity.
pub type NativeFields = BTreeMap<String, RecordFields>;

const PROBE: &str = "__cadmpeg_repro_probe__";
const PROBE_GUID: &str = "11111111-2222-4333-8444-555555555555";
const PROBE_GUID_ALT: &str = "22222222-3333-4444-9555-666666666666";

struct ProbeShape {
    matches: fn(&str) -> bool,
    probe: fn(&str) -> String,
    /// When `true`, refusing both probes still does not classify the value as a token.
    never_token: bool,
}

const PROBE_SHAPES: &[ProbeShape] = &[
    ProbeShape {
        matches: has_path_shape,
        probe: |text| {
            let ext = extension_of(file_name(text));
            let ext = ext.map(|e| format!(".{e}")).unwrap_or_default();
            let sep = if text.contains('\\') {
                '\\'
            } else if text.contains('/') {
                '/'
            } else {
                let name = format!("__repro_probe__{ext}");
                return if name == text {
                    format!("__repro_probe_alt__{ext}")
                } else {
                    name
                };
            };
            let b = text.as_bytes();
            let prefix = if b.get(1) == Some(&b':')
                && b[0].is_ascii_alphabetic()
                && matches!(b.get(2), Some(b'/' | b'\\'))
            {
                &text[..3]
            } else if matches!(b.first(), Some(b'/' | b'\\')) {
                &text[..1]
            } else {
                ""
            };
            let tail = if text.ends_with(sep) {
                text.len()
                    .checked_sub(1)
                    .and_then(|start| text.get(start..))
                    .unwrap_or("")
            } else {
                ""
            };
            let probe = format!("{prefix}repro_probe{sep}file{ext}{tail}");
            if probe == text {
                format!("{prefix}repro_probe_alt{sep}file{ext}{tail}")
            } else {
                probe
            }
        },
        never_token: true,
    },
    ProbeShape {
        matches: has_guid_shape,
        probe: |text| {
            let p = match guid_span(text) {
                Some((_, g)) if g.eq_ignore_ascii_case(PROBE_GUID) => PROBE_GUID_ALT,
                _ => PROBE_GUID,
            };
            replace_guid(text, p).unwrap_or_else(|| p.to_owned())
        },
        never_token: false,
    },
];

fn extension_of(name: &str) -> Option<&str> {
    let (stem, ext) = name.rsplit_once('.')?;
    (!stem.is_empty()
        && (1..=10).contains(&ext.len())
        && ext.bytes().all(|b| b.is_ascii_alphanumeric())
        && ext.bytes().any(|b| b.is_ascii_alphabetic()))
    .then_some(ext)
}

pub(crate) fn has_path_shape(text: &str) -> bool {
    text.contains(['/', '\\']) || extension_of(text).is_some()
}

fn guid_span(text: &str) -> Option<(usize, &str)> {
    (0..=text.len().checked_sub(36)?).find_map(|start| {
        let end = start.checked_add(36)?;
        let slice = text.get(start..end)?;
        cadmpeg_core::text::is_guid_hyphenated(slice).then_some((start, slice))
    })
}

pub(crate) fn has_guid_shape(text: &str) -> bool {
    guid_span(text).is_some()
}

pub(crate) fn replace_guid(text: &str, replacement: &str) -> Option<String> {
    let (start, guid) = guid_span(text)?;
    let end = start.checked_add(36)?;
    let head = text.get(..start)?;
    let tail = text.get(end..)?;
    let mut replacement = replacement.to_owned();
    if guid.bytes().any(|b| b.is_ascii_uppercase()) && !guid.bytes().any(|b| b.is_ascii_lowercase())
    {
        replacement.make_ascii_uppercase();
    }
    Some(format!("{head}{replacement}{tail}"))
}
/// A number that neither a byte nor a UTF-16 code unit holds.
const WIDE_NUMBER: u64 = 1 << 16;

struct Capture {
    fields: NativeFields,
    /// A byte payload reader refused the probe that is in progress.
    payload: bool,
    probes: usize,
    limit: usize,
    exceeded: bool,
    work_bytes: usize,
}

thread_local! {
    static CAPTURE: RefCell<Option<Capture>> = const { RefCell::new(None) };
}

struct Restore(Option<Capture>);
impl Drop for Restore {
    fn drop(&mut self) {
        CAPTURE.with(|capture| {
            capture.replace(self.0.take());
        });
    }
}

/// Collect constrained strings while codec-owned readers admit native records.
pub fn collect<T>(
    limit: usize,
    operation: impl FnOnce() -> Result<T, CodecError>,
) -> Result<NativeFields, CodecError> {
    let preceding = CAPTURE.with(|capture| {
        capture.replace(Some(Capture {
            fields: NativeFields::new(),
            payload: false,
            probes: 0,
            limit,
            exceeded: false,
            work_bytes: 0,
        }))
    });
    let _restore = Restore(preceding);
    operation()?;
    let capture = CAPTURE.with(RefCell::take);
    let Some(capture) = capture else {
        return Err(CodecError::InvalidInput(
            "native privacy capture is absent".into(),
        ));
    };
    if capture.exceeded {
        return Err(CodecError::InvalidInput(
            "native privacy probe limit exceeded".into(),
        ));
    }
    Ok(capture.fields)
}

pub(super) fn capturing() -> bool {
    CAPTURE.with(|capture| capture.borrow().is_some())
}

/// Classifies the probed string as a byte payload.
pub(super) fn refused_payload(text: &str) {
    if text == PROBE {
        CAPTURE.with(|capture| {
            if let Some(capture) = capture.borrow_mut().as_mut() {
                capture.payload = true;
            }
        });
    }
}

pub(super) fn observe<T: DeserializeOwned>(id: &str, json: &str) {
    if !capturing() {
        return;
    }
    let Ok(mut value) = crate::json_text::replay::value(json) else {
        return;
    };
    let mut string_paths: Vec<(String, String)> = Vec::new();
    let mut number_arrays: Vec<(String, String, Vec<u16>)> = Vec::new();
    let mut pending = vec![(&value, String::new())];
    while let Some((item, path)) = pending.pop() {
        match item {
            Value::Object(members) => {
                for (field, value) in members {
                    let field = field.replace('~', "~0").replace('/', "~1");
                    pending.push((value, format!("{path}/{field}")));
                }
            }
            Value::Array(values) => {
                if let Some(units) = code_units(values) {
                    let shape = path
                        .split('/')
                        .map(|part| {
                            if part.bytes().all(|byte| byte.is_ascii_digit()) {
                                "*"
                            } else {
                                part
                            }
                        })
                        .collect::<Vec<_>>()
                        .join("/");
                    number_arrays.push((path, shape, units));
                    continue;
                }
                for (index, value) in values.iter().enumerate() {
                    pending.push((value, format!("{path}/{index}")));
                }
            }
            Value::String(text) if path != "/id" => {
                string_paths.push((path, text.clone()));
            }
            _ => {}
        }
    }
    let mut fields = RecordFields::default();
    let mut lanes: Vec<Vec<u8>> = Vec::new();
    let mut element_widths: BTreeMap<String, bool> = BTreeMap::new();
    for (path, shape, units) in number_arrays {
        let narrow = match element_widths.get(&shape) {
            Some(&narrow) => narrow,
            None => {
                let first = format!("{path}/0");
                let Some(refusal) =
                    refusal::<T>(&mut value, &first, WIDE_NUMBER.into(), json.len())
                else {
                    return;
                };
                element_widths.insert(shape, refusal != Refusal::None);
                refusal != Refusal::None
            }
        };
        if narrow {
            let narrow: Option<Vec<u8>> =
                units.iter().map(|&unit| u8::try_from(unit).ok()).collect();
            lanes.extend(narrow);
            lanes.push(units.iter().flat_map(|unit| unit.to_le_bytes()).collect());
            fields.payloads.insert(path);
        }
    }
    for (path, text) in string_paths {
        let first = refusal::<T>(&mut value, &path, PROBE.into(), json.len());
        let (result, never_token) = match first {
            Some(Refusal::Value) => {
                match PROBE_SHAPES.iter().find(|shape| (shape.matches)(&text)) {
                    Some(shape) => (
                        refusal::<T>(&mut value, &path, (shape.probe)(&text).into(), json.len()),
                        shape.never_token,
                    ),
                    None => (Some(Refusal::Value), false),
                }
            }
            other => (other, false),
        };
        match result {
            None => return,
            Some(Refusal::None) => {}
            Some(Refusal::Value) => {
                if !never_token {
                    fields.tokens.insert(path);
                }
            }
            Some(Refusal::Payload) => {
                lanes.push(payload_bytes(&text));
                fields.payloads.insert(path);
            }
        }
    }
    fields.tokens.retain(|path| {
        let text = value
            .pointer(path)
            .and_then(Value::as_str)
            .unwrap_or_default();
        !repeated_in(text, &lanes)
    });
    if fields != RecordFields::default() {
        CAPTURE.with(|capture| {
            if let Some(capture) = capture.borrow_mut().as_mut() {
                let known = capture.fields.entry(id.into()).or_default();
                known.tokens.append(&mut fields.tokens);
                known.payloads.append(&mut fields.payloads);
            }
        });
    }
}

/// Whether a byte lane of the record spells `text`: a reader that compares the
/// two refuses another text, although the text is no token.
fn repeated_in(text: &str, lanes: &[Vec<u8>]) -> bool {
    let wide: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
    text.chars().nth(2).is_some()
        && lanes
            .iter()
            .any(|lane| bytes::contains(lane, text.as_bytes()) || bytes::contains(lane, &wide))
}

/// The numbers of an array that can hold bytes or UTF-16 code units.
pub(crate) fn code_units(values: &[Value]) -> Option<Vec<u16>> {
    (!values.is_empty())
        .then(|| {
            values
                .iter()
                .map(|value| u16::try_from(value.as_u64()?).ok())
                .collect()
        })
        .flatten()
}

/// The bytes of the hexadecimal payload `hex`.
pub(crate) fn payload_bytes(hex: &str) -> Vec<u8> {
    let digits: Vec<u8> = hex.bytes().filter_map(hex_value).collect();
    digits
        .chunks_exact(2)
        .map(|pair| (pair[0] << 4) | pair[1])
        .collect()
}

/// How a record reader answers a probe in place of one stored value.
#[derive(PartialEq, Eq)]
enum Refusal {
    None,
    Payload,
    Value,
}

/// Reads `record` with `probe` at `path`; `None` when the probe limit is spent.
fn refusal<T: DeserializeOwned>(
    record: &mut Value,
    path: &str,
    probe: Value,
    bytes: usize,
) -> Option<Refusal> {
    if !take_probe(bytes) {
        return None;
    }
    let slot = record.pointer_mut(path)?;
    let original = std::mem::replace(slot, probe);
    let ok = cadmpeg_core::serde_erase::from_json_value::<T>(record).is_ok();
    if let Some(slot) = record.pointer_mut(path) {
        *slot = original;
    }
    if ok {
        return Some(Refusal::None);
    }
    let payload = CAPTURE.with(|capture| {
        capture
            .borrow()
            .as_ref()
            .is_some_and(|capture| capture.payload)
    });
    Some(if payload {
        Refusal::Payload
    } else {
        Refusal::Value
    })
}

fn take_probe(bytes: usize) -> bool {
    CAPTURE.with(|capture| {
        let mut capture = capture.borrow_mut();
        let Some(capture) = capture.as_mut() else {
            return false;
        };
        if capture.probes == capture.limit {
            capture.exceeded = true;
            return false;
        }
        let Some(work_bytes) = capture.work_bytes.checked_add(bytes) else {
            capture.exceeded = true;
            return false;
        };
        if work_bytes > const { 512 * 1024 * 1024 } {
            capture.exceeded = true;
            return false;
        }
        let Some(probes) = capture.probes.checked_add(1) else {
            capture.exceeded = true;
            return false;
        };
        capture.work_bytes = work_bytes;
        capture.probes = probes;
        capture.payload = false;
        true
    })
}

#[cfg(test)]
mod tests;
