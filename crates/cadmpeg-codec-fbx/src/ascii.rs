// SPDX-License-Identifier: Apache-2.0
//! Bounded Autodesk FBX ASCII text node-tree parser.

#![cfg_attr(
    not(test),
    deny(
        clippy::arithmetic_side_effects,
        clippy::disallowed_methods,
        clippy::indexing_slicing
    )
)]

use cadmpeg_core::decode::{DecodeContext, WorkBudget};
use cadmpeg_core::CodecError;
use cadmpeg_ir::report::loss::LossNote;

use crate::ast::{FbxDocument, FbxNode, FbxProperty};
use crate::dialect::FbxDialect;
use crate::loss::FbxLossCode;

/// Maximum work units spent lexing and building an ASCII FBX node tree.
// resource-cap: MAX_ASCII_WORK = 4
const MAX_ASCII_WORK: usize = 4_000_000;

/// Maximum recursion depth for nested ASCII FBX blocks.
// resource-cap: MAX_ASCII_NODE_DEPTH = 2
const MAX_ASCII_NODE_DEPTH: usize = 64;

/// Maximum total ASCII FBX nodes admitted per document.
// resource-cap: MAX_ASCII_NODES = 2
const MAX_ASCII_NODES: usize = 250_000;

/// Maximum elements admitted in an ASCII FBX property list or array.
// resource-cap: MAX_ASCII_ARRAY_ELEMENTS = 2
const MAX_ASCII_ARRAY_ELEMENTS: usize = 2_000_000;

/// Maximum string literal byte length retained in the ASCII AST.
// resource-cap: MAX_ASCII_STRING_BYTES = 2
const MAX_ASCII_STRING_BYTES: usize = 1024 * 1024;

struct AsciiParser<'p, 'a, 'ctx> {
    ctx: &'ctx DecodeContext<'a>,
    src: &'p str,
    bytes: &'p [u8],
    pos: usize,
    budget: WorkBudget,
    node_count: usize,
    comment_version: Option<u32>,
    losses: Vec<LossNote>,
    capped: bool,
    syntax_loss_noted: bool,
}

#[derive(Debug, Clone)]
enum ScalarValue {
    Int(i64),
    Float(f64),
    String(String),
    /// FBX ASCII v7 array length hint (`*N`), e.g. `Vertices: *24 { a: ... }`.
    ArrayHint(i64),
}

/// Parses an FBX ASCII document from raw bytes.
pub(crate) fn parse(ctx: &DecodeContext<'_>, raw_bytes: &[u8]) -> Result<FbxDocument, CodecError> {
    let trimmed_bytes = raw_bytes
        .strip_prefix(&[0xEF, 0xBB, 0xBF])
        .unwrap_or(raw_bytes);
    let mut losses = Vec::new();
    let owned_lossy: String;
    let src: &str = match std::str::from_utf8(trimmed_bytes) {
        Ok(text) => text,
        Err(_) => {
            owned_lossy = String::from_utf8_lossy(trimmed_bytes).into_owned();
            losses
                .push(FbxLossCode::SyntaxNoncanonical.note(
                    "FBX ASCII input contains non-UTF-8 byte sequence; replaced with U+FFFD",
                ));
            owned_lossy.as_str()
        }
    };

    let mut parser = AsciiParser {
        ctx,
        src,
        bytes: src.as_bytes(),
        pos: 0,
        budget: WorkBudget::new(MAX_ASCII_WORK),
        node_count: 0,
        comment_version: None,
        losses,
        capped: false,
        syntax_loss_noted: false,
    };

    let nodes = parser.parse_node_list(0, false)?;
    Ok(FbxDocument {
        dialect: FbxDialect::Ascii,
        binary_version: parser.comment_version,
        nodes,
        total_node_count: parser.node_count,
        losses: parser.losses,
        given_up: Vec::new(),
    })
}

impl AsciiParser<'_, '_, '_> {
    fn note_capped(&mut self, detail: &str) {
        if !self.capped {
            self.capped = true;
            self.losses.push(FbxLossCode::ScanCapped.note(detail));
        }
    }

    fn note_syntax(&mut self, detail: &str) {
        if !self.syntax_loss_noted {
            self.syntax_loss_noted = true;
            self.losses
                .push(FbxLossCode::SyntaxNoncanonical.note(detail));
        }
    }

    fn charge_work(&mut self, units: usize) -> bool {
        if self.budget.charge_by(units) {
            true
        } else {
            self.note_capped("FBX ASCII parse exceeded work budget; remaining nodes skipped");
            false
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn advance(&mut self, step: usize) {
        self.pos = self
            .pos
            .checked_add(step)
            .map_or(self.bytes.len(), |next| next.min(self.bytes.len()));
    }

    fn skip_ws_and_comments(&mut self) {
        while let Some(b) = self.peek() {
            match b {
                b' ' | b'\t' | b'\r' | b'\n' => {
                    self.advance(1);
                }
                b';' => {
                    let line_start = self.pos.checked_add(1).unwrap_or(self.bytes.len());
                    while let Some(c) = self.peek() {
                        self.advance(1);
                        if c == b'\n' {
                            break;
                        }
                    }
                    if self.comment_version.is_none() {
                        if let Some(line) = self.src.get(line_start..self.pos) {
                            if let Some(ver) = parse_fbx_comment_version(line) {
                                self.comment_version = Some(ver);
                            }
                        }
                    }
                }
                _ => break,
            }
        }
    }

    fn skip_inline_ws(&mut self) {
        while let Some(b) = self.peek() {
            if b == b' ' || b == b'\t' {
                self.advance(1);
            } else {
                break;
            }
        }
    }

    fn parse_node_list(
        &mut self,
        depth: usize,
        stop_at_brace: bool,
    ) -> Result<Vec<FbxNode>, CodecError> {
        if depth >= MAX_ASCII_NODE_DEPTH {
            self.note_capped("FBX ASCII nesting depth cap reached");
            return Ok(Vec::new());
        }
        let _depth_guard = self.ctx.enter_nested("fbx ascii node list")?;

        let mut nodes = Vec::new();
        loop {
            self.skip_ws_and_comments();
            let Some(b) = self.peek() else {
                if stop_at_brace {
                    self.note_syntax("FBX ASCII block ended before closing `}`");
                }
                break;
            };
            if b == b'}' {
                if stop_at_brace {
                    self.advance(1);
                } else {
                    self.note_syntax("FBX ASCII contains unexpected top-level `}`");
                    self.advance(1);
                }
                break;
            }
            if !self.charge_work(1) {
                break;
            }
            if self.node_count >= MAX_ASCII_NODES {
                self.note_capped("FBX ASCII node count cap reached");
                break;
            }

            let Some(name) = self.read_node_name() else {
                self.note_syntax("FBX ASCII encountered malformed token where node name expected");
                self.skip_to_next_line();
                continue;
            };

            self.skip_inline_ws();
            if self.peek() != Some(b':') {
                self.note_syntax("FBX ASCII node header missing `:` delimiter");
                self.skip_to_next_line();
                continue;
            }
            self.advance(1); // consume ':'

            let Some(next_node_count) = self.node_count.checked_add(1) else {
                self.note_capped("FBX ASCII node count overflowed");
                break;
            };
            self.node_count = next_node_count;
            let properties = self.read_property_list(&name);

            self.skip_ws_and_comments();
            let children = if self.peek() == Some(b'{') {
                self.advance(1);
                let Some(next_depth) = depth.checked_add(1) else {
                    self.note_capped("FBX ASCII node nesting depth overflowed");
                    break;
                };
                self.parse_node_list(next_depth, true)?
            } else {
                Vec::new()
            };

            nodes.push(FbxNode {
                name,
                properties,
                children,
            });
        }

        Ok(nodes)
    }

    fn read_node_name(&mut self) -> Option<String> {
        let start = self.pos;
        while let Some(b) = self.peek() {
            if b.is_ascii_alphanumeric() || b == b'_' || b == b'-' || b == b'.' {
                self.advance(1);
            } else {
                break;
            }
        }
        if self.pos == start {
            None
        } else {
            self.src.get(start..self.pos).map(str::to_owned)
        }
    }

    fn skip_to_next_line(&mut self) {
        while let Some(b) = self.peek() {
            self.advance(1);
            if b == b'\n' {
                break;
            }
        }
    }

    fn read_property_list(&mut self, node_name: &str) -> Vec<FbxProperty> {
        let is_array_node = matches!(
            node_name,
            "a" | "Vertices"
                | "PolygonVertexIndex"
                | "Normals"
                | "NormalsIndex"
                | "UV"
                | "UVIndex"
                | "Colors"
                | "ColorIndex"
                | "Materials"
                | "Edges"
                | "Points"
                | "KnotVector"
                | "KnotVectorU"
                | "KnotVectorV"
        );

        let mut scalars: Vec<ScalarValue> = Vec::new();
        let mut all_int = true;
        let mut all_numeric = true;

        self.skip_inline_ws();
        // Check if property list is immediately followed by newline, comment, '{', or '}'.
        match self.peek() {
            None | Some(b'\n' | b'\r' | b';' | b'{' | b'}') => return Vec::new(),
            _ => {}
        }

        loop {
            if scalars.len() >= MAX_ASCII_ARRAY_ELEMENTS {
                self.note_capped("FBX ASCII property/array element cap reached");
                break;
            }
            if !self.charge_work(1) {
                break;
            }
            let Some(val) = self.read_scalar_value() else {
                break;
            };
            match val {
                ScalarValue::Int(_) => {}
                ScalarValue::Float(_) => {
                    all_int = false;
                }
                ScalarValue::String(_) | ScalarValue::ArrayHint(_) => {
                    all_int = false;
                    all_numeric = false;
                }
            }
            scalars.push(val);

            // Check whether a comma continues this property list (possibly across newlines).
            let saved = self.pos;
            self.skip_ws_and_comments();
            if self.peek() == Some(b',') {
                self.advance(1);
                self.skip_ws_and_comments();
                // Guard against trailing comma right before `{` or `}`.
                if matches!(self.peek(), None | Some(b'{' | b'}')) {
                    break;
                }
            } else {
                self.pos = saved;
                break;
            }
        }

        if is_array_node && all_numeric && !scalars.is_empty() {
            if all_int {
                let i32s: Option<Vec<i32>> = scalars
                    .iter()
                    .map(|val| match *val {
                        ScalarValue::Int(v) => i32::try_from(v).ok(),
                        _ => None,
                    })
                    .collect();
                if let Some(i32s) = i32s {
                    return vec![FbxProperty::I32Array(i32s)];
                }
                let i64s: Vec<i64> = scalars
                    .into_iter()
                    .filter_map(|v| match v {
                        ScalarValue::Int(n) => Some(n),
                        _ => None,
                    })
                    .collect();
                return vec![FbxProperty::I64Array(i64s)];
            }
            let f64s: Vec<f64> = scalars
                .into_iter()
                .filter_map(|v| match v {
                    ScalarValue::Float(f) => Some(f),
                    ScalarValue::Int(n) => i32::try_from(n).ok().map(f64::from),
                    ScalarValue::String(_) | ScalarValue::ArrayHint(_) => None,
                })
                .collect();
            return vec![FbxProperty::F64Array(f64s)];
        }

        scalars
            .into_iter()
            .map(|v| match v {
                ScalarValue::Int(n) | ScalarValue::ArrayHint(n) => FbxProperty::I64(n),
                ScalarValue::Float(f) => FbxProperty::F64(f),
                ScalarValue::String(s) => FbxProperty::String(s),
            })
            .collect()
    }

    fn read_scalar_value(&mut self) -> Option<ScalarValue> {
        self.skip_inline_ws();
        let b = self.peek()?;
        match b {
            b'{' | b'}' | b'\n' | b'\r' | b';' => None,
            b'"' => Some(ScalarValue::String(self.read_quoted_string())),
            b'*' => {
                // Array length marker like `*24`
                self.advance(1);
                let start = self.pos;
                while let Some(c) = self.peek() {
                    if c.is_ascii_digit() {
                        self.advance(1);
                    } else {
                        break;
                    }
                }
                let digits = self.src.get(start..self.pos).unwrap_or_default();
                if let Ok(n) = digits.parse::<i64>() {
                    Some(ScalarValue::ArrayHint(n))
                } else {
                    Some(ScalarValue::String(format!("*{digits}")))
                }
            }
            _ => {
                let start = self.pos;
                while let Some(c) = self.peek() {
                    if matches!(c, b',' | b'{' | b'}' | b'\n' | b'\r' | b';' | b' ' | b'\t') {
                        break;
                    }
                    self.advance(1);
                }
                if self.pos == start {
                    return None;
                }
                let token = self.src.get(start..self.pos)?;
                if let Ok(i) = token.parse::<i64>() {
                    Some(ScalarValue::Int(i))
                } else if let Ok(f) = token.parse::<f64>() {
                    Some(ScalarValue::Float(f))
                } else {
                    Some(ScalarValue::String(token.to_owned()))
                }
            }
        }
    }

    fn read_quoted_string(&mut self) -> String {
        self.advance(1); // opening '"'
        let mut out = String::new();
        while let Some(b) = self.peek() {
            if b == b'"' {
                self.advance(1);
                break;
            }
            if b == b'\\' {
                if let Some(&next) = self.pos.checked_add(1).and_then(|idx| self.bytes.get(idx)) {
                    if next == b'"' || next == b'\\' {
                        self.advance(2);
                        if out.len() < MAX_ASCII_STRING_BYTES {
                            out.push(char::from(next));
                        }
                        continue;
                    }
                }
            }
            let ch = self
                .src
                .get(self.pos..)
                .and_then(|tail| tail.chars().next());
            let Some(ch) = ch else { break };
            self.advance(ch.len_utf8());
            if out
                .len()
                .checked_add(ch.len_utf8())
                .is_some_and(|next| next <= MAX_ASCII_STRING_BYTES)
            {
                out.push(ch);
            } else {
                self.note_capped("FBX ASCII string literal exceeded size cap");
            }
        }
        out
    }
}

/// Parses a comment line like ` FBX 7.4.0 project file` into numeric version `7400`.
fn parse_fbx_comment_version(comment: &str) -> Option<u32> {
    let rest = comment.trim_start().strip_prefix("FBX ")?;
    let ver_token = rest.split_whitespace().next()?;
    let mut parts = ver_token.split('.');
    let major: u32 = parts.next()?.parse().ok()?;
    let minor: u32 = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    let patch: u32 = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    major
        .checked_mul(1000)?
        .checked_add(minor.checked_mul(100)?)?
        .checked_add(patch)
}
