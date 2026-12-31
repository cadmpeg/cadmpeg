// SPDX-License-Identifier: Apache-2.0
//! The text of a feature control frame as `AutoCAD` `TOLERANCE` entities store
//! it in DWG and DXF: one line for each row, `%%v` between the boxes of a row,
//! and `{\Fgdt;...}` symbol runs.
//!
//! A row holds the symbol box, then the tolerance boxes, then the datum boxes.
//! The boxes after the symbol that hold a value or no letters are tolerance
//! boxes, at most two; from there each box is a datum box.

use cadmpeg_core::text::CodecId;

use super::modifiers::{DatumModifier, ToleranceModifier};
use super::zones::ToleranceZoneForm;
use super::GeometricToleranceKind;
use crate::design::names::NativeName;

/// The most rows read from one frame.
// resource-cap: MAX_ROWS = 1
const MAX_ROWS: usize = 16;
/// The most datum boxes read from one row, and the most datums of them all.
// resource-cap: MAX_DATUMS = 1
const MAX_DATUMS: usize = 16;

/// One datum that a box names.
#[derive(Debug, Clone, PartialEq)]
pub struct FrameDatum {
    /// The datum letter or letters.
    pub identifier: String,
    /// The material condition and other modifiers of the reference.
    pub modifiers: Vec<DatumModifier>,
}

/// One row of a frame.
#[derive(Debug, Clone, PartialEq)]
pub struct FrameRow {
    /// The text of the symbol box.
    pub symbol: String,
    /// The characteristic that the symbol box states. `None` where it states
    /// none that is known.
    pub characteristic: Option<GeometricToleranceKind>,
    /// The form of the zone.
    pub zone_form: Option<ToleranceZoneForm>,
    /// The value of the first tolerance box, in drawing units.
    pub magnitude: Option<f64>,
    /// The modifiers of the tolerance.
    pub modifiers: Vec<ToleranceModifier>,
    /// The datum boxes in order. An empty box keeps its place.
    pub datums: Vec<Vec<FrameDatum>>,
    /// The symbols and values that the row states and no field above holds.
    pub unread: Vec<String>,
}

/// The rows of one frame.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Frame {
    /// One entry for each line of the text, `None` for a blank line.
    pub rows: Vec<Option<FrameRow>>,
    /// The text holds more rows or datums than are read.
    pub truncated: bool,
}

#[derive(Debug)]
enum Token {
    Gdt(char),
    Text(String),
}

/// The lines of `text`, one for each row of the frame.
pub fn frame_lines(text: &str) -> Vec<String> {
    text.replace("\r\n", "\n")
        .replace("\\P", "\n")
        .replace("\\p", "\n")
        .replace("^J", "\n")
        .split('\n')
        .map(|line| line.trim().to_owned())
        .collect()
}

/// The frame that `text` states. `plain` decodes the character escapes of one
/// text run, and `codec` names the modifiers that are the codec's own.
pub fn read_frame(text: &str, codec: &CodecId, plain: &dyn Fn(&str) -> String) -> Frame {
    let mut frame = Frame::default();
    for line in frame_lines(text) {
        if line.is_empty() {
            frame.rows.push(None);
            continue;
        }
        if frame.rows.iter().flatten().count() == MAX_ROWS {
            frame.truncated = true;
            break;
        }
        let row = read_row(&line, codec, plain, &mut frame.truncated);
        frame.rows.push(Some(row));
    }
    frame
}

fn read_row(
    line: &str,
    codec: &CodecId,
    plain: &dyn Fn(&str) -> String,
    truncated: &mut bool,
) -> FrameRow {
    let line = line.replace("%%V", "%%v");
    let mut boxes = line.split("%%v").map(|part| tokens(part, plain));
    let symbol = line.split("%%v").next().unwrap_or("").trim().to_owned();
    let mut row = FrameRow {
        symbol,
        characteristic: None,
        zone_form: None,
        magnitude: None,
        modifiers: Vec::new(),
        datums: Vec::new(),
        unread: Vec::new(),
    };
    row.characteristic = characteristic(&boxes.next().unwrap_or_default(), &mut row.unread);
    for (position, tokens) in boxes.enumerate() {
        if row.datums.is_empty() && position < 2 && is_tolerance_box(&tokens) {
            if position == 0 {
                read_tolerance_box(&tokens, codec, &mut row);
            } else {
                unread_tolerance_box(&tokens, &mut row.unread);
            }
            continue;
        }
        if row.datums.len() == MAX_DATUMS {
            *truncated = true;
            break;
        }
        let mut cell = read_datum_box(&tokens, codec, &mut row.unread);
        let room = MAX_DATUMS.checked_sub(row.datums.iter().map(Vec::len).sum());
        if room.is_none_or(|room| cell.len() > room) {
            cell.truncate(room.unwrap_or(0));
            *truncated = true;
        }
        row.datums.push(cell);
    }
    row
}

/// The symbols and text runs of one box.
fn tokens(part: &str, plain: &dyn Fn(&str) -> String) -> Vec<Token> {
    let mut tokens = Vec::new();
    let mut chars = part.chars().peekable();
    let mut text = String::new();
    let mut gdt_brace: Option<usize> = None;
    let mut depth = 0_usize;
    let flush = |buffer: &mut String, out: &mut Vec<Token>| {
        if !buffer.is_empty() {
            out.push(Token::Text(plain(&std::mem::take(buffer))));
        }
    };
    while let Some(ch) = chars.next() {
        if ch == '{' {
            if let Some(deeper) = depth.checked_add(1) {
                depth = deeper;
            }
            continue;
        }
        if ch == '}' {
            if gdt_brace == Some(depth) {
                gdt_brace = None;
            }
            if let Some(shallower) = depth.checked_sub(1) {
                depth = shallower;
            }
            continue;
        }
        if ch == '\\' {
            if matches!(chars.peek(), Some('F' | 'f')) {
                chars.next();
                let font: String = chars.by_ref().take_while(|next| *next != ';').collect();
                let base = font.split('|').next().unwrap_or("").trim();
                if base.eq_ignore_ascii_case("gdt") {
                    flush(&mut text, &mut tokens);
                    gdt_brace = Some(depth);
                }
                continue;
            }
            if matches!(chars.peek(), Some('C' | 'H' | 'W' | 'Q' | 'A' | 'T')) {
                chars
                    .by_ref()
                    .take_while(|next| *next != ';')
                    .for_each(drop);
                continue;
            }
        }
        if ch == '%' && chars.peek() == Some(&'%') {
            let mut probe = chars.clone();
            probe.next();
            if matches!(probe.peek(), Some('c' | 'C')) {
                chars.next();
                chars.next();
                flush(&mut text, &mut tokens);
                tokens.push(Token::Gdt('n'));
                continue;
            }
        }
        if gdt_brace == Some(depth) {
            if ch.is_ascii_alphabetic() {
                flush(&mut text, &mut tokens);
                tokens.push(Token::Gdt(ch.to_ascii_lowercase()));
            } else if !ch.is_whitespace() {
                text.push(ch);
                flush(&mut text, &mut tokens);
            }
        } else {
            text.push(ch);
        }
    }
    flush(&mut text, &mut tokens);
    tokens
}

/// Whether a box holds a tolerance value, or no letter that could name a datum.
fn is_tolerance_box(tokens: &[Token]) -> bool {
    let text: String = tokens
        .iter()
        .filter_map(|token| match token {
            Token::Text(text) => Some(text.as_str()),
            Token::Gdt(_) => None,
        })
        .collect();
    let value = text.trim_start_matches(|ch: char| {
        ch.is_whitespace() || matches!(ch, '+' | 'S' | 's' | '\u{2205}' | '\u{00D8}' | '\u{00F8}')
    });
    value
        .chars()
        .next()
        .is_none_or(|first| first.is_ascii_digit() || first == '.')
}

fn characteristic(tokens: &[Token], unread: &mut Vec<String>) -> Option<GeometricToleranceKind> {
    use GeometricToleranceKind as Kind;
    for token in tokens {
        let found = match token {
            Token::Gdt(symbol) => {
                let kind = match symbol {
                    'a' => Some(Kind::Angularity),
                    'b' => Some(Kind::Perpendicularity),
                    'c' => Some(Kind::Flatness),
                    'd' => Some(Kind::SurfaceProfile),
                    'e' => Some(Kind::Roundness),
                    'f' => Some(Kind::Parallelism),
                    'g' => Some(Kind::Cylindricity),
                    'h' => Some(Kind::CircularRunout),
                    'i' => Some(Kind::Symmetry),
                    'j' => Some(Kind::Position),
                    'k' => Some(Kind::LineProfile),
                    'r' => Some(Kind::Concentricity),
                    't' => Some(Kind::TotalRunout),
                    'u' => Some(Kind::Straightness),
                    _ => None,
                };
                if kind.is_none() {
                    unread.push(format!("characteristic:{symbol}"));
                }
                kind
            }
            Token::Text(text) => text.chars().find_map(|ch| match ch {
                '\u{2312}' => Some(Kind::LineProfile),
                '\u{2313}' => Some(Kind::SurfaceProfile),
                '\u{2316}' => Some(Kind::Position),
                '\u{232D}' => Some(Kind::Cylindricity),
                '\u{232E}' => Some(Kind::CircularRunout),
                '\u{232F}' => Some(Kind::Symmetry),
                '\u{2330}' => Some(Kind::TotalRunout),
                '\u{23E4}' => Some(Kind::Straightness),
                '\u{23E5}' => Some(Kind::Flatness),
                '\u{25CB}' => Some(Kind::Roundness),
                '\u{25CE}' => Some(Kind::Concentricity),
                '\u{2220}' => Some(Kind::Angularity),
                '\u{22A5}' => Some(Kind::Perpendicularity),
                '\u{2225}' => Some(Kind::Parallelism),
                _ => None,
            }),
        };
        if found.is_some() {
            return found;
        }
    }
    None
}

fn read_tolerance_box(tokens: &[Token], codec: &CodecId, row: &mut FrameRow) {
    let mut spherical = false;
    for token in tokens {
        match token {
            Token::Gdt('n') => {
                row.zone_form = Some(if spherical {
                    ToleranceZoneForm::Spherical
                } else {
                    ToleranceZoneForm::CylindricalOrCircular
                });
                spherical = false;
            }
            Token::Gdt('m') => row
                .modifiers
                .push(ToleranceModifier::MaximumMaterialRequirement),
            Token::Gdt('l') => row
                .modifiers
                .push(ToleranceModifier::LeastMaterialRequirement),
            Token::Gdt('s') => row
                .modifiers
                .push(ToleranceModifier::Native(NativeName::text(
                    codec.clone(),
                    cadmpeg_core::nonblank_const!("rfs"),
                ))),
            Token::Gdt('p') => row
                .modifiers
                .push(ToleranceModifier::ProjectedZone { length: None }),
            Token::Gdt('f') => row.modifiers.push(ToleranceModifier::FreeState),
            Token::Gdt('t') => row.modifiers.push(ToleranceModifier::TangentPlane),
            Token::Gdt(other) => row.unread.push(format!("zone:{other}")),
            Token::Text(text) => {
                let text = text.trim();
                if text.is_empty() {
                    continue;
                }
                if text.ends_with(['S', 's']) {
                    spherical = true;
                }
                if text.contains(['\u{2205}', '\u{00D8}', '\u{00F8}']) {
                    row.zone_form = Some(if spherical || text.contains('S') {
                        ToleranceZoneForm::Spherical
                    } else {
                        ToleranceZoneForm::CylindricalOrCircular
                    });
                    spherical = false;
                }
                if row.magnitude.is_none() {
                    row.magnitude = leading_value(text);
                }
            }
        }
    }
}

/// A frame row states one magnitude, so what the second tolerance box holds is
/// named as not read.
fn unread_tolerance_box(tokens: &[Token], unread: &mut Vec<String>) {
    let stated: String = tokens
        .iter()
        .map(|token| match token {
            Token::Gdt(symbol) => format!("{{{symbol}}}"),
            Token::Text(text) => text.trim().to_owned(),
        })
        .collect();
    if !stated.is_empty() {
        unread.push(format!("second tolerance:{stated}"));
    }
}

fn leading_value(text: &str) -> Option<f64> {
    let digits: String = text
        .chars()
        .skip_while(|ch| !ch.is_ascii_digit() && !matches!(ch, '.' | '+'))
        .enumerate()
        .take_while(|(at, ch)| ch.is_ascii_digit() || *ch == '.' || (*at == 0 && *ch == '+'))
        .map(|(_, ch)| ch)
        .collect();
    let value = digits.parse::<f64>().ok()?;
    (value.is_finite() && value >= 0.0).then_some(value)
}

fn read_datum_box(tokens: &[Token], codec: &CodecId, unread: &mut Vec<String>) -> Vec<FrameDatum> {
    let mut datums = Vec::new();
    let mut identifier = String::new();
    let mut modifiers = Vec::new();
    let mut close = |identifier: &mut String, modifiers: &mut Vec<DatumModifier>| {
        let modifiers = std::mem::take(modifiers);
        if !identifier.is_empty() {
            datums.push(FrameDatum {
                identifier: std::mem::take(identifier),
                modifiers,
            });
        }
    };
    for token in tokens {
        match token {
            Token::Gdt('m') => modifiers.push(DatumModifier::MaximumMaterialRequirement),
            Token::Gdt('l') => modifiers.push(DatumModifier::LeastMaterialRequirement),
            Token::Gdt('s') => modifiers.push(DatumModifier::Native(NativeName::text(
                codec.clone(),
                cadmpeg_core::nonblank_const!("rfs"),
            ))),
            Token::Gdt('f') => modifiers.push(DatumModifier::FreeState),
            Token::Gdt('p') => modifiers.push(DatumModifier::Plane),
            Token::Gdt(other) => unread.push(format!("datum:{other}")),
            Token::Text(text) => {
                for ch in text.chars() {
                    if ch == '-' {
                        close(&mut identifier, &mut modifiers);
                    } else if ch.is_alphanumeric() {
                        identifier.push(ch);
                    }
                }
            }
        }
    }
    close(&mut identifier, &mut modifiers);
    datums
}

#[cfg(test)]
mod tests;
