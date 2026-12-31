// SPDX-License-Identifier: Apache-2.0
//! `OpenSCAD` `.csg` and `.scad` content detection and bounded lexer.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::{View, WorkBudget};
use cadmpeg_ir::codec::Confidence;

use crate::ast::{BuiltinKind, Span};

/// Maximum prefix bytes scanned during content detection.
// resource-cap: MAX_DETECT_BYTES = 2
const MAX_DETECT_BYTES: usize = 64 * 1024;

/// Maximum tokens scanned during content detection.
// resource-cap: MAX_DETECT_TOKENS = 2
const MAX_DETECT_TOKENS: usize = 2_048;

/// Keywords from unrelated programming or markup languages that never appear as
/// top-level `OpenSCAD` statements.
const FOREIGN_KEYWORDS: &[&str] = &[
    "class",
    "struct",
    "enum",
    "impl",
    "trait",
    "interface",
    "package",
    "namespace",
    "typedef",
    "template",
    "public",
    "private",
    "protected",
    "return",
    "switch",
    "case",
    "while",
    "void",
    "int",
    "float",
    "double",
    "char",
    "const",
    "var",
    "def",
    "fn",
    "pub",
    "async",
    "await",
    "export",
    "from",
    "try",
    "catch",
    "throw",
    "static",
    "extern",
    "using",
    "select",
    "CREATE",
    "SELECT",
];

/// Special `OpenSCAD` variables recognized during detection.
const OPENSCAD_SPECIAL_VARS: &[&str] = &[
    "$fn",
    "$fa",
    "$fs",
    "$t",
    "$vpr",
    "$vpt",
    "$vpd",
    "$vpf",
    "$children",
    "$preview",
];

/// Lexer token kind.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum TokenKind {
    Ident(String),
    Number(f64),
    String(String),
    AnglePath(String),
    LParen,
    RParen,
    LBracket,
    RBracket,
    LBrace,
    RBrace,
    Comma,
    Semi,
    Colon,
    Question,
    Dot,
    Plus,
    Minus,
    Star,
    Slash,
    Percent,
    Caret,
    Bang,
    Hash,
    Assign,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    And,
    Or,
}

#[derive(Debug, Clone)]
pub(crate) struct Token {
    pub(crate) kind: TokenKind,
    pub(crate) span: Span,
}

pub(crate) struct LexResult {
    pub(crate) tokens: Vec<Token>,
    pub(crate) noncanonical_count: usize,
    pub(crate) capped: bool,
}

pub(crate) fn inc_usize(counter: &mut usize) -> bool {
    let Some(next) = (*counter).checked_add(1) else {
        return false;
    };
    *counter = next;
    true
}

fn adv_usize(index: &mut usize, step: usize) -> bool {
    let Some(next) = (*index).checked_add(step) else {
        return false;
    };
    *index = next;
    true
}

/// Content-based detection of `OpenSCAD` `.csg` and `.scad` files.
pub(crate) fn detect(prefix: View<'_>) -> Confidence {
    let raw = prefix.window();
    let truncated = raw.len() > MAX_DETECT_BYTES;
    let slice = if truncated {
        &raw[..MAX_DETECT_BYTES]
    } else {
        raw
    };
    let Some(text) = decode_utf8_prefix(slice, truncated) else {
        return Confidence::No;
    };
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    if !is_plausible_openscad_text(text) {
        return Confidence::No;
    }

    let lexed = lex_text(text, MAX_DETECT_TOKENS, None);
    if lexed.tokens.is_empty() {
        return Confidence::No;
    }
    // Reject inputs dominated by unrecognized lexical characters while allowing
    // genuine OpenSCAD files with isolated syntax faults (such as an
    // unterminated trailing comment) to decode with `ContainerNoncanonical`.
    if !truncated
        && lexed
            .noncanonical_count
            .checked_mul(4)
            .is_none_or(|n| n > lexed.tokens.len())
    {
        return Confidence::No;
    }

    classify_detect_tokens(&lexed.tokens, truncated)
}

fn decode_utf8_prefix(slice: &[u8], truncated: bool) -> Option<&str> {
    if slice.is_empty() || slice.contains(&0) {
        return None;
    }
    match std::str::from_utf8(slice) {
        Ok(s) => Some(s),
        Err(err) => {
            if truncated && err.error_len().is_none() {
                std::str::from_utf8(&slice[..err.valid_up_to()]).ok()
            } else {
                None
            }
        }
    }
}

fn is_plausible_openscad_text(text: &str) -> bool {
    // Reject non-whitespace ASCII control bytes.
    if text
        .bytes()
        .any(|b| (b < 0x20 && !matches!(b, b'\t' | b'\n' | b'\r' | 0x0c)) || b == 0x7f)
    {
        return false;
    }

    let trimmed = text.trim_start();
    if trimmed.is_empty() {
        return false;
    }

    // Reject obvious competing CAD / exchange / markup / data text formats.
    let first_byte = trimmed.as_bytes()[0];
    if matches!(first_byte, b'<' | b'[' | b'{') {
        return false;
    }
    if trimmed.starts_with("ISO-10303-21;")
        || trimmed.starts_with("#usda")
        || trimmed.starts_with("#sdf")
        || trimmed.starts_with("#!")
        || trimmed.starts_with("#include")
        || trimmed.starts_with("#define")
        || trimmed.starts_with("#pragma")
        || trimmed.starts_with("#ifdef")
        || trimmed.starts_with("#ifndef")
        || trimmed.starts_with("#if ")
        || trimmed.starts_with("# ")
        || trimmed.starts_with("%PDF-")
        || trimmed.starts_with("CASCADE Topology")
        || trimmed.starts_with("DBRep_DrawableShape")
        || trimmed.starts_with("Open CASCADE")
        || trimmed.starts_with("SolveSpace")
        || trimmed.starts_with("**PART")
        || trimmed.starts_with(".HEADER")
        || trimmed.starts_with(".BOARD_OUTLINE")
        || trimmed.starts_with(".PLACEMENT")
        || trimmed.starts_with(".DRILLED_HOLES")
        || trimmed.starts_with("$$")
        || trimmed.starts_with("---")
        || trimmed.starts_with("ply\n")
        || trimmed.starts_with("ply\r\n")
        || trimmed.starts_with("mtllib ")
        || trimmed.starts_with("usemtl ")
        || trimmed.starts_with("v ")
        || trimmed.starts_with("AC10")
    {
        return false;
    }
    // Reject ASCII STL ("solid ..." + "facet normal" or "endsolid").
    if trimmed.starts_with("solid ")
        && (trimmed.contains("facet normal") || trimmed.contains("endsolid"))
    {
        return false;
    }
    // Reject DXF ("0\nSECTION").
    if is_dxf_prefix(trimmed) {
        return false;
    }
    // Reject 80-column IGES ("...S      1" or "...S0000001") and VDA-FS ("HEADER").
    if is_iges_or_vda_prefix(text) {
        return false;
    }
    true
}

fn is_dxf_prefix(trimmed: &str) -> bool {
    let mut lines = trimmed.lines().map(str::trim);
    matches!(
        (lines.next(), lines.next()),
        (Some("0"), Some("SECTION" | "EOF"))
    )
}

fn is_iges_or_vda_prefix(text: &str) -> bool {
    let Some(first_line) = text.lines().next() else {
        return false;
    };
    let line = first_line.trim_end_matches('\r');
    if line.len() == 80 {
        let bytes = line.as_bytes();
        // IGES Start/Global section column 73 (0-based 72) is 'S' or 'G' followed by 7-digit seq.
        if matches!(bytes[72], b'S' | b'G')
            && bytes[73..80]
                .iter()
                .all(|b| b.is_ascii_digit() || *b == b' ')
        {
            return true;
        }
        // VDA-FS 80-column header line (`<name> = HEADER / <n>`).
        if line.contains("= HEADER /") || line.contains("=HEADER/") {
            return true;
        }
    }
    false
}

fn classify_detect_tokens(tokens: &[Token], truncated: bool) -> Confidence {
    // Check statement-level structure and look for positive OpenSCAD markers
    // while rejecting foreign programming languages.
    let mut strong_hits = 0usize;
    let mut medium_hits = 0usize;
    let mut i = 0usize;
    let mut depth = 0usize;

    // First token must be plausible OpenSCAD start.
    match &tokens[0].kind {
        TokenKind::Ident(id) if !is_foreign_keyword(id) => {}
        TokenKind::Star
        | TokenKind::Bang
        | TokenKind::Hash
        | TokenKind::Percent
        | TokenKind::Semi => {}
        _ => return Confidence::No,
    }

    while let Some(tok) = tokens.get(i) {
        let next1 = i.checked_add(1);
        let next2 = i.checked_add(2);
        match &tok.kind {
            TokenKind::LBrace => {
                if !inc_usize(&mut depth) {
                    return Confidence::No;
                }
                if !adv_usize(&mut i, 1) {
                    break;
                }
            }
            TokenKind::RBrace => {
                if let Some(next) = depth.checked_sub(1) {
                    depth = next;
                }
                if !adv_usize(&mut i, 1) {
                    break;
                }
            }
            TokenKind::Ident(word) => {
                if depth == 0 && is_foreign_keyword(word) {
                    return Confidence::No;
                }
                // `include <...>` / `use <...>`
                if matches!(word.as_str(), "include" | "use")
                    && matches!(
                        next1.and_then(|idx| tokens.get(idx)).map(|t| &t.kind),
                        Some(TokenKind::AnglePath(_))
                    )
                {
                    if !inc_usize(&mut strong_hits) || !adv_usize(&mut i, 2) {
                        break;
                    }
                    continue;
                }
                // `module <name>(...) {`
                if word == "module" {
                    if let Some(TokenKind::Ident(_)) =
                        next1.and_then(|idx| tokens.get(idx)).map(|t| &t.kind)
                    {
                        if let Some(lparen_idx) = next2 {
                            if matches!(
                                tokens.get(lparen_idx).map(|t| &t.kind),
                                Some(TokenKind::LParen)
                            ) {
                                if let Some(after_paren) = skip_balanced_parens(tokens, lparen_idx)
                                {
                                    if matches!(
                                        tokens.get(after_paren).map(|t| &t.kind),
                                        Some(
                                            TokenKind::LBrace
                                                | TokenKind::Ident(_)
                                                | TokenKind::Semi
                                        )
                                    ) || (truncated && after_paren >= tokens.len())
                                    {
                                        if !inc_usize(&mut strong_hits) || !adv_usize(&mut i, 2) {
                                            break;
                                        }
                                        continue;
                                    }
                                }
                            }
                        }
                    }
                    // `module` not followed by `ident(` is not OpenSCAD (e.g. Verilog/JS).
                    return Confidence::No;
                }
                // `function <name>(...) =`
                if word == "function" {
                    if let Some(TokenKind::Ident(_)) =
                        next1.and_then(|idx| tokens.get(idx)).map(|t| &t.kind)
                    {
                        if let Some(lparen_idx) = next2 {
                            if matches!(
                                tokens.get(lparen_idx).map(|t| &t.kind),
                                Some(TokenKind::LParen)
                            ) {
                                if let Some(after_paren) = skip_balanced_parens(tokens, lparen_idx)
                                {
                                    if matches!(
                                        tokens.get(after_paren).map(|t| &t.kind),
                                        Some(TokenKind::Assign)
                                    ) {
                                        if !inc_usize(&mut strong_hits) || !adv_usize(&mut i, 2) {
                                            break;
                                        }
                                        continue;
                                    }
                                    // `function foo() {` is JavaScript/TypeScript, not OpenSCAD.
                                    if matches!(
                                        tokens.get(after_paren).map(|t| &t.kind),
                                        Some(TokenKind::LBrace)
                                    ) {
                                        return Confidence::No;
                                    }
                                }
                            }
                        }
                    }
                }
                // Special variable assignment: `$fn = ...;`
                if OPENSCAD_SPECIAL_VARS.contains(&word.as_str())
                    && matches!(
                        next1.and_then(|idx| tokens.get(idx)).map(|t| &t.kind),
                        Some(TokenKind::Assign)
                    )
                {
                    if !inc_usize(&mut strong_hits) || !adv_usize(&mut i, 2) {
                        break;
                    }
                    continue;
                }
                // Builtin CSG/transform/boolean call: `name(...)`
                if let Some(builtin) = BuiltinKind::from_name(word) {
                    if let Some(lparen_idx) = next1.filter(|&idx| {
                        builtin.is_csg_marker()
                            && matches!(tokens.get(idx).map(|t| &t.kind), Some(TokenKind::LParen))
                    }) {
                        if let Some(after_paren) = skip_balanced_parens(tokens, lparen_idx) {
                            let valid_follow = match tokens.get(after_paren).map(|t| &t.kind) {
                                Some(
                                    TokenKind::Semi
                                    | TokenKind::LBrace
                                    | TokenKind::Ident(_)
                                    | TokenKind::Star
                                    | TokenKind::Bang
                                    | TokenKind::Hash
                                    | TokenKind::Percent,
                                ) => true,
                                None if truncated => true,
                                _ => false,
                            };
                            if valid_follow {
                                let counted = if matches!(
                                    builtin,
                                    BuiltinKind::Import | BuiltinKind::Color
                                ) {
                                    inc_usize(&mut medium_hits)
                                } else {
                                    inc_usize(&mut strong_hits)
                                };
                                if !counted || !adv_usize(&mut i, 2) {
                                    break;
                                }
                                continue;
                            }
                        } else if truncated {
                            // Truncated mid-argument list of a known OpenSCAD call (e.g. huge polyhedron).
                            if matches!(
                                builtin,
                                BuiltinKind::Polyhedron
                                    | BuiltinKind::Multmatrix
                                    | BuiltinKind::LinearExtrude
                                    | BuiltinKind::RotateExtrude
                                    | BuiltinKind::Cylinder
                                    | BuiltinKind::Cube
                                    | BuiltinKind::Sphere
                                    | BuiltinKind::Polygon
                            ) && !inc_usize(&mut strong_hits)
                            {
                                break;
                            }
                        }
                    } else if matches!(builtin, BuiltinKind::Import) && depth == 0 {
                        // Bare `import foo` without `(` is Python/JS/Java, not OpenSCAD.
                        return Confidence::No;
                    }
                }
                if !adv_usize(&mut i, 1) {
                    break;
                }
            }
            _ => {
                if !adv_usize(&mut i, 1) {
                    break;
                }
            }
        }
    }

    if strong_hits > 0 {
        Confidence::High
    } else if medium_hits > 0 {
        Confidence::Medium
    } else {
        Confidence::No
    }
}

fn is_foreign_keyword(word: &str) -> bool {
    FOREIGN_KEYWORDS.contains(&word)
}

fn skip_balanced_parens(tokens: &[Token], open_idx: usize) -> Option<usize> {
    let mut depth = 0usize;
    let mut i = open_idx;
    while let Some(tok) = tokens.get(i) {
        match tok.kind {
            TokenKind::LParen => {
                depth = depth.checked_add(1)?;
            }
            TokenKind::RParen => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return i.checked_add(1);
                }
            }
            _ => {}
        }
        i = i.checked_add(1)?;
    }
    None
}

pub(crate) fn lex_text(text: &str, max_tokens: usize, work: Option<&WorkBudget>) -> LexResult {
    let bytes = text.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;
    let mut tokens = Vec::new();
    let mut noncanonical_count = 0usize;
    let mut capped = false;
    let mut expect_angle_path = false;

    while let Some(&b) = bytes.get(i) {
        if tokens.len() >= max_tokens {
            capped = true;
            break;
        }
        if let Some(budget) = work {
            if !budget.charge() {
                capped = true;
                break;
            }
        }

        // Whitespace
        if b.is_ascii_whitespace() {
            if !adv_usize(&mut i, 1) {
                capped = true;
                break;
            }
            continue;
        }
        let next1 = i.checked_add(1);
        // Line comment `// ...`
        if b == b'/' && next1.and_then(|idx| bytes.get(idx)) == Some(&b'/') {
            if !adv_usize(&mut i, 2) {
                capped = true;
                break;
            }
            while bytes.get(i).is_some_and(|&ch| ch != b'\n') {
                if !adv_usize(&mut i, 1) {
                    capped = true;
                    break;
                }
            }
            continue;
        }
        // Block comment `/* ... */`
        if b == b'/' && next1.and_then(|idx| bytes.get(idx)) == Some(&b'*') {
            if !adv_usize(&mut i, 2) {
                capped = true;
                break;
            }
            let mut closed = false;
            while let Some(c1) = i.checked_add(1).filter(|&idx| idx < len) {
                if bytes.get(i) == Some(&b'*') && bytes.get(c1) == Some(&b'/') {
                    if !adv_usize(&mut i, 2) {
                        capped = true;
                    }
                    closed = true;
                    break;
                }
                if !adv_usize(&mut i, 1) {
                    capped = true;
                    break;
                }
            }
            if !closed {
                if !inc_usize(&mut noncanonical_count) {
                    capped = true;
                }
                i = len;
            }
            continue;
        }

        // Angle-bracket path after `include` or `use`
        if expect_angle_path && b == b'<' {
            let start = i;
            if !adv_usize(&mut i, 1) {
                capped = true;
                break;
            }
            let path_start = i;
            while bytes
                .get(i)
                .is_some_and(|&ch| ch != b'>' && ch != b'\n' && ch != b'\r')
            {
                if !adv_usize(&mut i, 1) {
                    capped = true;
                    break;
                }
            }
            if bytes.get(i) == Some(&b'>') {
                let path = text.get(path_start..i).unwrap_or("").trim().to_owned();
                if !adv_usize(&mut i, 1) {
                    capped = true;
                    break;
                }
                tokens.push(Token {
                    kind: TokenKind::AnglePath(path),
                    span: Span { start, end: i },
                });
            } else if !inc_usize(&mut noncanonical_count) {
                capped = true;
                break;
            }
            expect_angle_path = false;
            continue;
        }
        expect_angle_path = false;

        // String literal `"..."`
        if b == b'"' {
            let start = i;
            if !adv_usize(&mut i, 1) {
                capped = true;
                break;
            }
            let mut out = String::new();
            let mut closed = false;
            while let Some(&ch) = bytes.get(i) {
                if ch == b'"' {
                    if !adv_usize(&mut i, 1) {
                        capped = true;
                    }
                    closed = true;
                    break;
                }
                if ch == b'\\' && i.checked_add(1).is_some_and(|idx| idx < len) {
                    if !adv_usize(&mut i, 1) {
                        capped = true;
                        break;
                    }
                    if let Some(&esc) = bytes.get(i) {
                        match esc {
                            b'"' => out.push('"'),
                            b'\\' => out.push('\\'),
                            b'n' => out.push('\n'),
                            b'r' => out.push('\r'),
                            b't' => out.push('\t'),
                            other => {
                                out.push('\\');
                                out.push(char::from(other));
                            }
                        }
                    }
                    if !adv_usize(&mut i, 1) {
                        capped = true;
                        break;
                    }
                } else {
                    let Some(c) = text.get(i..).and_then(|s| s.chars().next()) else {
                        break;
                    };
                    out.push(c);
                    if !adv_usize(&mut i, c.len_utf8()) {
                        capped = true;
                        break;
                    }
                }
            }
            if !closed && !inc_usize(&mut noncanonical_count) {
                capped = true;
            }
            tokens.push(Token {
                kind: TokenKind::String(out),
                span: Span { start, end: i },
            });
            continue;
        }

        // Number literal (`123`, `12.34`, `.5`, `1e-3`)
        if b.is_ascii_digit()
            || (b == b'.'
                && next1
                    .and_then(|idx| bytes.get(idx))
                    .is_some_and(u8::is_ascii_digit))
        {
            let start = i;
            while bytes.get(i).is_some_and(u8::is_ascii_digit) {
                if !adv_usize(&mut i, 1) {
                    capped = true;
                    break;
                }
            }
            if bytes.get(i) == Some(&b'.') {
                if !adv_usize(&mut i, 1) {
                    capped = true;
                    break;
                }
                while bytes.get(i).is_some_and(u8::is_ascii_digit) {
                    if !adv_usize(&mut i, 1) {
                        capped = true;
                        break;
                    }
                }
            }
            if matches!(bytes.get(i), Some(b'e' | b'E')) {
                let exp_mark = i;
                if !adv_usize(&mut i, 1) {
                    capped = true;
                    break;
                }
                if matches!(bytes.get(i), Some(b'+' | b'-')) && !adv_usize(&mut i, 1) {
                    capped = true;
                    break;
                }
                let digits_start = i;
                while bytes.get(i).is_some_and(u8::is_ascii_digit) {
                    if !adv_usize(&mut i, 1) {
                        capped = true;
                        break;
                    }
                }
                if i == digits_start {
                    i = exp_mark;
                }
            }
            let raw_num = text.get(start..i).unwrap_or("");
            match raw_num.parse::<f64>() {
                Ok(v) if v.is_finite() => tokens.push(Token {
                    kind: TokenKind::Number(v),
                    span: Span { start, end: i },
                }),
                _ => {
                    if !inc_usize(&mut noncanonical_count) {
                        capped = true;
                        break;
                    }
                }
            }
            continue;
        }

        // Identifier (`foo`, `$fn`, `_a1`)
        if b.is_ascii_alphabetic() || b == b'_' || b == b'$' {
            let start = i;
            if !adv_usize(&mut i, 1) {
                capped = true;
                break;
            }
            while bytes
                .get(i)
                .is_some_and(|ch| ch.is_ascii_alphanumeric() || *ch == b'_')
            {
                if !adv_usize(&mut i, 1) {
                    capped = true;
                    break;
                }
            }
            let ident = text.get(start..i).unwrap_or("").to_owned();
            if matches!(ident.as_str(), "include" | "use") {
                expect_angle_path = true;
            }
            tokens.push(Token {
                kind: TokenKind::Ident(ident),
                span: Span { start, end: i },
            });
            continue;
        }

        // Two-character operators
        let start = i;
        if let Some(&b2) = next1.and_then(|idx| bytes.get(idx)) {
            let pair = (b, b2);
            let two = match pair {
                (b'=', b'=') => Some(TokenKind::Eq),
                (b'!', b'=') => Some(TokenKind::Ne),
                (b'<', b'=') => Some(TokenKind::Le),
                (b'>', b'=') => Some(TokenKind::Ge),
                (b'&', b'&') => Some(TokenKind::And),
                (b'|', b'|') => Some(TokenKind::Or),
                _ => None,
            };
            if let Some(kind) = two {
                if !adv_usize(&mut i, 2) {
                    capped = true;
                    break;
                }
                tokens.push(Token {
                    kind,
                    span: Span { start, end: i },
                });
                continue;
            }
        }

        // Single-character punctuation/operators
        let single = match b {
            b'(' => Some(TokenKind::LParen),
            b')' => Some(TokenKind::RParen),
            b'[' => Some(TokenKind::LBracket),
            b']' => Some(TokenKind::RBracket),
            b'{' => Some(TokenKind::LBrace),
            b'}' => Some(TokenKind::RBrace),
            b',' => Some(TokenKind::Comma),
            b';' => Some(TokenKind::Semi),
            b':' => Some(TokenKind::Colon),
            b'?' => Some(TokenKind::Question),
            b'.' => Some(TokenKind::Dot),
            b'+' => Some(TokenKind::Plus),
            b'-' => Some(TokenKind::Minus),
            b'*' => Some(TokenKind::Star),
            b'/' => Some(TokenKind::Slash),
            b'%' => Some(TokenKind::Percent),
            b'^' => Some(TokenKind::Caret),
            b'!' => Some(TokenKind::Bang),
            b'#' => Some(TokenKind::Hash),
            b'=' => Some(TokenKind::Assign),
            b'<' => Some(TokenKind::Lt),
            b'>' => Some(TokenKind::Gt),
            _ => None,
        };
        if let Some(kind) = single {
            if !adv_usize(&mut i, 1) {
                capped = true;
                break;
            }
            tokens.push(Token {
                kind,
                span: Span { start, end: i },
            });
        } else {
            if !inc_usize(&mut noncanonical_count) {
                capped = true;
                break;
            }
            let step = text
                .get(i..)
                .and_then(|s| s.chars().next())
                .map_or(1, char::len_utf8);
            if !adv_usize(&mut i, step) {
                capped = true;
                break;
            }
        }
    }

    LexResult {
        tokens,
        noncanonical_count,
        capped,
    }
}
