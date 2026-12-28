// SPDX-License-Identifier: Apache-2.0
//! Canonical compact JSON text printed as `serde_json` prints pretty JSON.

use super::Nesting;

/// Where [`pretty_format_compact_json`] writes its text: a `String`, or
/// nothing where only the nesting is wanted.
pub(crate) trait PrettyText {
    fn push_str(&mut self, text: &str);
    fn push(&mut self, character: char);
    fn push_line(&mut self, comma: bool, level: usize);
}

impl PrettyText for String {
    #[inline]
    fn push_str(&mut self, text: &str) {
        String::push_str(self, text);
    }

    #[inline]
    fn push(&mut self, character: char) {
        String::push(self, character);
    }

    #[inline]
    fn push_line(&mut self, comma: bool, level: usize) {
        push_line(self, comma, level);
    }
}

struct Discarded;

impl PrettyText for Discarded {
    #[inline]
    fn push_str(&mut self, _: &str) {}

    #[inline]
    fn push(&mut self, _: char) {}

    #[inline]
    fn push_line(&mut self, _: bool, _: usize) {}
}

#[inline]
fn push_line(out: &mut String, comma: bool, level: usize) {
    const LINE: &str = ",\n                                                                ";
    const SPACES: usize = LINE.len() - 2;
    let mut remaining = level * 2;
    let first = remaining.min(SPACES);
    out.push_str(&LINE[usize::from(!comma)..2 + first]);
    remaining -= first;
    while remaining > 0 {
        let part = remaining.min(SPACES);
        out.push_str(&LINE[2..2 + part]);
        remaining -= part;
    }
}

pub(crate) fn compact_nesting(text: &str) -> Nesting {
    pretty_format_compact_json(text, 0, &mut Discarded)
}

/// Format canonical compact JSON text into `serde_json::ser::PrettyFormatter`
/// text starting at `base_indent`, normalizing `-0.0` outside strings to
/// `0.0`, and return the nesting of the text.
pub(crate) fn pretty_format_compact_json<T: PrettyText>(
    compact: &str,
    base_indent: usize,
    out: &mut T,
) -> Nesting {
    let mut pretty = Pretty {
        depth: 0,
        max_depth: 1,
        containers: 0,
    };
    pretty.feed(compact, base_indent, out);
    pretty.nesting()
}

const STRUCTURAL: [bool; 256] = {
    let mut table = [false; 256];
    let mut at = 0;
    while at < table.len() {
        table[at] = matches!(at, 0x22 | 0x7B | 0x7D | 0x5B | 0x5D | 0x2C | 0x3A);
        at += 1;
    }
    table
};

pub(crate) struct Pretty {
    pub(crate) depth: usize,
    pub(crate) max_depth: usize,
    pub(crate) containers: usize,
}

impl Pretty {
    pub(crate) const fn nesting(&self) -> Nesting {
        Nesting {
            levels: self.max_depth,
            containers: self.containers,
        }
    }

    pub(crate) fn feed<T: PrettyText>(&mut self, compact: &str, base_indent: usize, out: &mut T) {
        let bytes = compact.as_bytes();
        let len = bytes.len();
        let mut i = 0;
        let Self {
            depth,
            max_depth,
            containers,
        } = self;
        while i < len {
            match bytes[i] {
                b'"' => {
                    let start = i;
                    i += 1;
                    let mut closed = false;
                    while let Some(offset) = memchr::memchr2(b'"', b'\\', &bytes[i..]) {
                        let hit = i + offset;
                        if bytes[hit] == b'"' {
                            i = hit + 1;
                            closed = true;
                            break;
                        }
                        i = (hit + 2).min(len);
                    }
                    if !closed {
                        i = len;
                    }
                    out.push_str(&compact[start..i]);
                    *max_depth = (*max_depth).max(*depth + 1);
                }
                open @ (b'{' | b'[') => {
                    let close = if open == b'{' { b'}' } else { b']' };
                    if bytes.get(i + 1) == Some(&close) {
                        out.push_str(if open == b'{' { "{}" } else { "[]" });
                        *max_depth = (*max_depth).max(*depth + 1);
                        *containers = (*containers).max(*depth + 1);
                        i += 2;
                    } else {
                        *depth += 1;
                        *max_depth = (*max_depth).max(*depth);
                        *containers = (*containers).max(*depth);
                        out.push(char::from(open));
                        out.push_line(false, base_indent + *depth);
                        i += 1;
                    }
                }
                close @ (b'}' | b']') => {
                    *depth = (*depth).max(1) - 1;
                    out.push_line(false, base_indent + *depth);
                    out.push(char::from(close));
                    i += 1;
                }
                b',' => {
                    out.push_line(true, base_indent + *depth);
                    i += 1;
                }
                b':' => {
                    out.push_str(": ");
                    i += 1;
                }
                b'-' if bytes.get(i..i + 4) == Some(b"-0.0")
                    && matches!(bytes.get(i + 4), None | Some(b',' | b'}' | b']')) =>
                {
                    out.push_str("0.0");
                    *max_depth = (*max_depth).max(*depth + 1);
                    i += 4;
                }
                _ => {
                    let start = i;
                    i += 1;
                    while i < len && !STRUCTURAL[usize::from(bytes[i])] {
                        i += 1;
                    }
                    out.push_str(&compact[start..i]);
                    *max_depth = (*max_depth).max(*depth + 1);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use cadmpeg_core::serde_erase::json;

    #[test]
    fn pretty_format_compact_json_matches_canonical_pretty_printer() {
        let samples = [
            cadmpeg_core::json!({
                "id": "test:scope:kind#0",
                "empty_obj": {},
                "empty_arr": [],
                "neg_zero": -0.0,
                "neg_zero_str": "-0.0",
                "neg_zero_arr": [-0.0, -0.05, 0.0, -0.0],
                "escaped": "a\"b\\c\n\t\"{}",
                "nested": { "k": [1, true, null, { "x": -0.0 }] }
            }),
            cadmpeg_core::json!({
                "id": "test:scope:kind#1",
                "payload": [[-0.0], [[[]]], {"a": {"b": {}}}]
            }),
            cadmpeg_core::json!({
                "id": "test:scope:kind#2",
                "deep": (0..40).fold(cadmpeg_core::json!([1, {"k": -0.0}]), |inner, _| {
                    cadmpeg_core::json!([inner, {}])
                })
            }),
        ];
        for sample in &samples {
            let compact = json::to_string(sample).unwrap();
            let mut formatted = String::new();
            let nesting = super::pretty_format_compact_json(&compact, 0, &mut formatted);
            assert!(nesting.levels >= 2);
            assert_eq!(
                nesting.containers,
                crate::bounds::text_depth(&compact),
                "container depth of {compact}"
            );
            let canonical = crate::hash::finite_json::to_canonical_json_string(sample).unwrap();
            assert_eq!(formatted, canonical, "mismatch for {compact}");
        }
    }
}
