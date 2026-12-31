// SPDX-License-Identifier: Apache-2.0
//! Straight-line canonical compact JSON emission for native records.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::push_json_str;

pub(super) fn format_u64(mut value: u64, buf: &mut [u8; 20]) -> &str {
    const DIGITS: &[u8; 10] = b"0123456789";
    let mut pos = buf.len();
    while let Some(next) = pos.checked_sub(1) {
        let Some(rem) = value.checked_rem(10).and_then(|r| usize::try_from(r).ok()) else {
            break;
        };
        let Some(digit) = DIGITS.get(rem) else {
            break;
        };
        pos = next;
        buf[pos] = *digit;
        let Some(quot) = value.checked_div(10) else {
            break;
        };
        value = quot;
        if value == 0 {
            break;
        }
    }
    std::str::from_utf8(&buf[pos..]).unwrap_or("0")
}

/// Append `value` in decimal to `out`.
#[inline]
pub fn push_u64(out: &mut String, value: u64) {
    let mut buf = [0_u8; 20];
    out.push_str(format_u64(value, &mut buf));
}

/// Append signed `value` in decimal to `out`.
#[inline]
pub fn push_i64(out: &mut String, value: i64) {
    if value < 0 {
        out.push('-');
    }
    push_u64(out, value.unsigned_abs());
}

/// Append finite `value` as canonical JSON text (negative zero written as `0.0`).
#[inline]
fn push_f64(out: &mut String, value: f64) -> bool {
    if !value.is_finite() {
        return false;
    }
    let normalized = value + 0.0;
    let mut buf = [0_u8; 64];
    let mut cursor = std::io::Cursor::new(&mut buf[..]);
    if serde_json::to_writer(&mut cursor, &normalized).is_err() {
        return false;
    }
    let len = usize::try_from(cursor.position()).unwrap_or(0);
    let Ok(text) = std::str::from_utf8(&buf[..len]) else {
        return false;
    };
    out.push_str(text);
    true
}

/// Append `raw` as lowercase hexadecimal bytes inside an already-open JSON string.
#[inline]
fn push_hex_bytes(out: &mut String, raw: &[u8]) {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut buf = [0_u8; 256];
    for chunk in raw.chunks(128) {
        for (i, &byte) in chunk.iter().enumerate() {
            let Some(hi_idx) = i.checked_mul(2) else {
                break;
            };
            let Some(lo_idx) = hi_idx.checked_add(1) else {
                break;
            };
            buf[hi_idx] = HEX[usize::from(byte >> 4)];
            buf[lo_idx] = HEX[usize::from(byte & 0x0f)];
        }
        if let Some(text) = chunk
            .len()
            .checked_mul(2)
            .and_then(|hex_len| buf.get(..hex_len))
            .and_then(|slice| std::str::from_utf8(slice).ok())
        {
            out.push_str(text);
        }
    }
}

/// Builds canonical compact JSON text for one native record (`id` first,
/// remaining object keys sorted in UTF-8 byte order, single `0.0` zero, tracked
/// container nesting depth).
pub struct CanonicalWriter {
    out: String,
    depth: usize,
    max_depth: usize,
    invalid: bool,
}

impl CanonicalWriter {
    /// Starts a record object with `"id"` as its first member.
    #[must_use]
    pub fn record(id: &str, capacity: usize) -> Self {
        let mut out = String::with_capacity(capacity);
        out.push_str("{\"id\":");
        push_json_str(&mut out, id);
        Self {
            out,
            depth: 1,
            max_depth: 1,
            invalid: false,
        }
    }

    /// Opens the root object for appending sorted members after `"id"`.
    pub fn root(&mut self) -> CanonicalObject<'_> {
        CanonicalObject {
            w: self,
            has_member: true,
            #[cfg(debug_assertions)]
            last_key: None,
        }
    }

    /// Closes the record object and returns `(json_text, max_container_depth)`,
    /// or `None` when a non-finite float was written.
    #[must_use]
    pub fn finish(mut self) -> Option<(String, usize)> {
        if self.invalid {
            return None;
        }
        self.out.push('}');
        Some((self.out, self.max_depth))
    }

    fn enter(&mut self, open: char) {
        self.out.push(open);
        if let Some(depth) = self.depth.checked_add(1) {
            self.depth = depth;
            self.max_depth = self.max_depth.max(depth);
        } else {
            self.invalid = true;
        }
    }

    fn leave(&mut self, close: char) {
        self.out.push(close);
        if let Some(depth) = self.depth.checked_sub(1) {
            self.depth = depth;
        } else {
            self.invalid = true;
        }
    }
}

/// Writer guard for sorted JSON object members.
pub struct CanonicalObject<'a> {
    w: &'a mut CanonicalWriter,
    has_member: bool,
    #[cfg(debug_assertions)]
    last_key: Option<&'static str>,
}

struct JsonStrBody<'a>(&'a mut String);

impl std::fmt::Write for JsonStrBody<'_> {
    fn write_str(&mut self, s: &str) -> std::fmt::Result {
        super::push_json_str_body(self.0, s);
        Ok(())
    }
}

impl CanonicalObject<'_> {
    fn key(&mut self, key: &'static str) {
        #[cfg(debug_assertions)]
        {
            debug_assert!(
                key != "id" && self.last_key.is_none_or(|prev| prev < key),
                "canonical keys must exclude id and rise in byte order: prev={:?}, next={key}",
                self.last_key
            );
            self.last_key = Some(key);
        }
        if self.has_member {
            self.w.out.push(',');
        }
        self.has_member = true;
        push_json_str(&mut self.w.out, key);
        self.w.out.push(':');
    }

    /// Writes a quoted string member.
    pub fn str(&mut self, key: &'static str, value: &str) {
        self.key(key);
        push_json_str(&mut self.w.out, value);
    }

    /// Writes a quoted JSON string member formatted via `Display` without heap allocation.
    pub fn str_display(&mut self, key: &'static str, value: impl std::fmt::Display) {
        use std::fmt::Write as _;
        self.key(key);
        self.w.out.push('"');
        if write!(JsonStrBody(&mut self.w.out), "{value}").is_err() {
            self.w.invalid = true;
        }
        self.w.out.push('"');
    }

    /// Writes a lowercase hexadecimal string member.
    pub fn hex(&mut self, key: &'static str, raw: &[u8]) {
        self.key(key);
        self.w.out.push('"');
        push_hex_bytes(&mut self.w.out, raw);
        self.w.out.push('"');
    }

    /// Writes an unsigned integer member.
    pub fn u64(&mut self, key: &'static str, value: u64) {
        self.key(key);
        push_u64(&mut self.w.out, value);
    }

    /// Writes a signed integer member.
    pub fn i64(&mut self, key: &'static str, value: i64) {
        self.key(key);
        push_i64(&mut self.w.out, value);
    }

    /// Writes a boolean member.
    pub fn bool(&mut self, key: &'static str, value: bool) {
        self.key(key);
        self.w.out.push_str(if value { "true" } else { "false" });
    }

    /// Writes a `null` member.
    pub fn null(&mut self, key: &'static str) {
        self.key(key);
        self.w.out.push_str("null");
    }

    /// Writes a finite floating-point member (marking the record invalid if non-finite).
    pub fn f64(&mut self, key: &'static str, value: f64) {
        self.key(key);
        if !push_f64(&mut self.w.out, value) {
            self.w.invalid = true;
        }
    }

    /// Writes a nested object member.
    pub fn object(&mut self, key: &'static str, build: impl FnOnce(&mut CanonicalObject<'_>)) {
        self.key(key);
        self.w.enter('{');
        let mut child = CanonicalObject {
            w: self.w,
            has_member: false,
            #[cfg(debug_assertions)]
            last_key: None,
        };
        build(&mut child);
        self.w.leave('}');
    }

    /// Writes a nested array member.
    pub fn array(&mut self, key: &'static str, build: impl FnOnce(&mut CanonicalArray<'_>)) {
        self.key(key);
        self.w.enter('[');
        let mut child = CanonicalArray {
            w: self.w,
            has_item: false,
        };
        build(&mut child);
        self.w.leave(']');
    }
}

/// Writer guard for JSON array elements.
pub struct CanonicalArray<'a> {
    w: &'a mut CanonicalWriter,
    has_item: bool,
}

impl CanonicalArray<'_> {
    fn comma(&mut self) {
        if self.has_item {
            self.w.out.push(',');
        }
        self.has_item = true;
    }

    /// Appends a quoted string element.
    pub fn str(&mut self, value: &str) {
        self.comma();
        push_json_str(&mut self.w.out, value);
    }

    /// Appends an unsigned integer element.
    pub fn u64(&mut self, value: u64) {
        self.comma();
        push_u64(&mut self.w.out, value);
    }

    /// Appends a signed integer element.
    pub fn i64(&mut self, value: i64) {
        self.comma();
        push_i64(&mut self.w.out, value);
    }

    /// Appends a nested object element.
    pub fn object(&mut self, build: impl FnOnce(&mut CanonicalObject<'_>)) {
        self.comma();
        self.w.enter('{');
        let mut child = CanonicalObject {
            w: self.w,
            has_member: false,
            #[cfg(debug_assertions)]
            last_key: None,
        };
        build(&mut child);
        self.w.leave('}');
    }
}
