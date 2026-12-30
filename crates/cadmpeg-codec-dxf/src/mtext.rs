// SPDX-License-Identifier: Apache-2.0
//! `MTEXT`/`TEXT` formatting cleanup including `\U+XXXX` Unicode escapes,
//! `\S...;` stacked tolerances/fractions, paragraph formatting, and `%%` codes.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

/// Cleans `AutoCAD` `TEXT` (`%%d`, `%%p`, `%%c`, `\U+XXXX`) and `MTEXT`
/// (`\P`, `\N`, `\~`, `\S...;`, `\L`/`\l`, `\O`/`\o`, `\K`/`\k`, `\f...;`,
/// `\H...;`, `\C...;`, `\W...;`, `\Q...;`, `\A...;`, `\T...;`, `\p...;`,
/// `\\`, `\{`, `\}`, `{...}` groups) into plain Unicode display text.
pub(crate) fn clean_dxf_text(raw: &str, is_mtext: bool) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '%' && chars.peek() == Some(&'%') {
            chars.next();
            match chars.peek().copied() {
                Some('d' | 'D') => {
                    chars.next();
                    out.push('\u{00B0}');
                }
                Some('p' | 'P') => {
                    chars.next();
                    out.push('\u{00B1}');
                }
                Some('c' | 'C') => {
                    chars.next();
                    out.push('\u{2205}');
                }
                Some('%') => {
                    chars.next();
                    out.push('%');
                }
                Some('u' | 'U' | 'o' | 'O' | 'k' | 'K') => {
                    chars.next();
                }
                _ => out.push_str("%%"),
            }
            continue;
        }
        if ch == '\\' {
            if let Some(decoded) = try_decode_unicode_escape(&mut chars) {
                out.push(decoded);
                continue;
            }
        }
        if is_mtext && ch == '\\' {
            match chars.peek().copied() {
                Some('P' | 'N') => {
                    chars.next();
                    out.push('\n');
                }
                Some('p') => {
                    chars.next();
                    if matches!(
                        chars.peek().copied(),
                        Some('x' | 'i' | 'l' | 'r' | 't' | 'q' | 's' | 'a' | 'b' | 'z')
                    ) {
                        skip_until_semicolon(&mut chars);
                    } else {
                        out.push('\n');
                    }
                }
                Some('\\') => {
                    chars.next();
                    out.push('\\');
                }
                Some('{') => {
                    chars.next();
                    out.push('{');
                }
                Some('}') => {
                    chars.next();
                    out.push('}');
                }
                Some('~') => {
                    chars.next();
                    out.push(' ');
                }
                Some('L' | 'l' | 'O' | 'o' | 'K' | 'k') => {
                    chars.next();
                }
                Some('S') => {
                    chars.next();
                    decode_stacked_fraction(&mut chars, &mut out);
                }
                Some('A' | 'C' | 'F' | 'f' | 'H' | 'Q' | 'T' | 'W') => {
                    chars.next();
                    skip_until_semicolon(&mut chars);
                }
                _ => out.push(ch),
            }
            continue;
        }
        if is_mtext && (ch == '{' || ch == '}') {
            continue;
        }
        out.push(ch);
    }
    out
}

fn skip_until_semicolon(chars: &mut std::iter::Peekable<std::str::Chars<'_>>) {
    for next in chars.by_ref() {
        if next == ';' {
            break;
        }
    }
}

/// Decodes `\U+XXXX` when positioned immediately after `'\\'`.
fn try_decode_unicode_escape(chars: &mut std::iter::Peekable<std::str::Chars<'_>>) -> Option<char> {
    if !matches!(chars.peek().copied(), Some('U' | 'u')) {
        return None;
    }
    let mut probe = chars.clone();
    probe.next()?;
    if probe.next() != Some('+') {
        return None;
    }
    let mut val = 0_u32;
    for _ in 0..4 {
        let hex = probe.next()?;
        let digit = hex.to_digit(16)?;
        val = val.checked_mul(16)?.checked_add(digit)?;
    }
    let decoded = char::from_u32(val)?;
    *chars = probe;
    Some(decoded)
}

/// Decodes an `MTEXT` `\S<top><sep><bottom>;` stacked tolerance or fraction
/// (`^` tolerance stack, `/` horizontal fraction, `#` diagonal fraction).
fn decode_stacked_fraction(chars: &mut std::iter::Peekable<std::str::Chars<'_>>, out: &mut String) {
    let mut body = String::new();
    for next in chars.by_ref() {
        if next == ';' {
            break;
        }
        body.push(next);
    }
    let cleaned = clean_dxf_text(&body, false);
    if let Some((top, bottom)) = split_stack(&cleaned) {
        let t = top.trim();
        let b = bottom.trim();
        if !t.is_empty() && !b.is_empty() {
            out.push_str(t);
            out.push('/');
            out.push_str(b);
        } else if !t.is_empty() {
            out.push_str(t);
        } else {
            out.push_str(b);
        }
    } else {
        out.push_str(&cleaned);
    }
}

fn split_stack(body: &str) -> Option<(&str, &str)> {
    body.split_once('^')
        .or_else(|| body.split_once('/'))
        .or_else(|| body.split_once('#'))
}
