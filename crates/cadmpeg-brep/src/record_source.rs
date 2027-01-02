// SPDX-License-Identifier: Apache-2.0
//! The two forms of a shape set as sources of one sequence of values.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]

use std::fmt::Display;

use cadmpeg_core::decode::{bounded_len, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::scalar::{FiniteBinary32, FiniteReal};
use cadmpeg_ir::scalar::{FinitePoint2, FinitePoint3, FiniteVector3};

use super::{TextOrientation, TextShapeKind};

// resource-cap: MAX_BSPLINE_DEGREE = 2
pub(super) const MAX_BSPLINE_DEGREE: u32 = 64;

pub(super) trait RecordSource {
    /// The name of the form in error texts.
    const FORM: &'static str;

    /// A count of elements that each store `reals` real and `integers` integer
    /// values. An element that stores no value takes at least one place.
    fn elements(&mut self, label: &str, reals: usize, integers: usize)
        -> Result<usize, CodecError>;
    /// Refuses `count` elements of `reals` real values that the rest of the
    /// input cannot hold.
    fn bounded(&self, label: &str, count: usize, reals: usize) -> Result<(), CodecError>;
    fn real(&mut self, label: &str) -> Result<FiniteReal, CodecError>;
    fn flag(&mut self, label: &str) -> Result<bool, CodecError>;
    /// A code that selects the kind of a record.
    fn code(&mut self, label: &str) -> Result<u8, CodecError>;
    /// A non-negative code that selects a curve or surface family.
    fn family_code(&mut self, label: &str) -> Result<u64, CodecError> {
        self.code(label).map(u64::from)
    }
    /// The one-based index of one of `rows`, or zero.
    fn optional_index(&mut self, label: &str, rows: usize) -> Result<usize, CodecError>;
    /// The one-based index of one of `rows`.
    fn index(&mut self, label: &str, rows: usize) -> Result<usize, CodecError> {
        match self.optional_index(label, rows)? {
            0 => Err(CodecError::malformed(format_args!(
                "{} {label} index is zero",
                Self::FORM
            ))),
            index => Ok(index),
        }
    }
    /// Reads `count` records passing each one-based index (`1..=count`).
    fn read_indexed<T>(
        &mut self,
        count: usize,
        mut read: impl FnMut(&mut Self, usize) -> Result<T, CodecError>,
    ) -> Result<Vec<T>, CodecError> {
        let mut records = Vec::new();
        for index in 1..=count {
            records.push(read(self, index)?);
        }
        Ok(records)
    }
    /// Reads `count` records sequentially.
    fn read_many<T>(
        &mut self,
        count: usize,
        mut read: impl FnMut(&mut Self) -> Result<T, CodecError>,
    ) -> Result<Vec<T>, CodecError> {
        self.read_indexed(count, |source, _| read(source))
    }
    fn degree(&mut self, label: &str) -> Result<u32, CodecError>;
    /// A knot of a B-spline with its multiplicity.
    fn knot(&mut self) -> Result<(FiniteReal, usize), CodecError>;
    fn location_power(&mut self) -> Result<i64, CodecError>;
    fn normal(&mut self, label: &str) -> Result<FiniteVector3, CodecError>;
    /// The marker between the nodes and the deflection of an indexed polygon.
    fn polygon_marker(&mut self) -> Result<(), CodecError>;
    fn shape_kind(&mut self) -> Result<TextShapeKind, CodecError>;
    /// The kind and the parameter of the next point representation of a vertex.
    fn point_representation(&mut self) -> Result<Option<(u8, FiniteReal)>, CodecError>;
    fn continuity(&mut self) -> Result<String, CodecError>;
    /// The second of two parameter curves, with the continuity over the seam.
    fn seam_curve(&mut self, label: &str, rows: usize) -> Result<(usize, String), CodecError>;
    /// Whether a triangulation index follows the location of a face.
    fn face_triangulation(&mut self) -> Result<bool, CodecError>;
    fn shape_flags(&mut self) -> Result<[bool; 7], CodecError>;
    /// The orientation of the next shape use and its index, counted from the
    /// last of `shapes`. `None` at the end of the list.
    fn oriented_shape(
        &mut self,
        shapes: usize,
    ) -> Result<Option<(TextOrientation, usize)>, CodecError>;

    fn point2(&mut self, label: &str) -> Result<FinitePoint2, CodecError> {
        Ok(FinitePoint2::from_coordinates(
            self.real(label)?,
            self.real(label)?,
        ))
    }

    fn real3(&mut self, label: &str) -> Result<[FiniteReal; 3], CodecError> {
        Ok([self.real(label)?, self.real(label)?, self.real(label)?])
    }

    fn point3(&mut self, label: &str) -> Result<FinitePoint3, CodecError> {
        let [x, y, z] = self.real3(label)?;
        Ok(FinitePoint3::from_coordinates(x, y, z))
    }

    fn vector3(&mut self, label: &str) -> Result<FiniteVector3, CodecError> {
        let [x, y, z] = self.real3(label)?;
        Ok(FiniteVector3::from_components(x, y, z))
    }
}

/// A suffix of the UTF-8 input. ASCII whitespace always falls on character boundaries.
#[derive(Clone, Copy)]
pub(super) struct TextLexer<'a> {
    rest: &'a str,
}

const SHAPE_KINDS: [(&str, TextShapeKind); 8] = [
    ("Co", TextShapeKind::Compound),
    ("CS", TextShapeKind::CompSolid),
    ("So", TextShapeKind::Solid),
    ("Sh", TextShapeKind::Shell),
    ("Fa", TextShapeKind::Face),
    ("Wi", TextShapeKind::Wire),
    ("Ed", TextShapeKind::Edge),
    ("Ve", TextShapeKind::Vertex),
];

const SECTIONS: [&str; 8] = [
    "Locations",
    "Curve2ds",
    "Curves",
    "Polygon3D",
    "PolygonOnTriangulations",
    "Surfaces",
    "Triangulations",
    "TShapes",
];

impl<'a> TextLexer<'a> {
    pub(super) fn new(text: &'a str) -> Self {
        Self {
            rest: text.trim_ascii_start(),
        }
    }

    pub(super) fn header(&mut self) -> Result<u8, CodecError> {
        let mut version = None;
        while let Some(token) = self.peek() {
            if token == "Locations" {
                break;
            }
            if SECTIONS.contains(&token) {
                return Err(CodecError::malformed(format_args!(
                    "text B-rep {token} table is out of order"
                )));
            }
            if let Some(offset) = token.strip_suffix("CASCADE").map(str::len) {
                let tail = &self.rest[offset..];
                for (header, number) in [
                    ("CASCADE Topology V1, (c) Matra-Datavision", 1),
                    ("CASCADE Topology V2, (c) Matra-Datavision", 2),
                    ("CASCADE Topology V3, (c) Open Cascade", 3),
                ] {
                    if tail.starts_with(header) {
                        match version.replace(number) {
                            Some(old) if old == number => {
                                return Err(CodecError::Malformed(
                                    "text B-rep has duplicate topology headers".into(),
                                ))
                            }
                            Some(_) => {
                                return Err(CodecError::Malformed(
                                    "text B-rep has multiple topology headers".into(),
                                ))
                            }
                            None => {}
                        }
                    }
                }
            }
            self.take();
        }
        version.ok_or_else(|| {
            CodecError::Malformed("text B-rep has no supported topology header".into())
        })
    }

    pub(super) fn section(&mut self, name: &str) -> Result<usize, CodecError> {
        let token = self.take();
        if token != Some(name) {
            if let Some(found) = token.and_then(|t| SECTIONS.iter().position(|&s| s == t)) {
                if SECTIONS[..found].contains(&name) {
                    return Err(CodecError::malformed(format_args!(
                        "text B-rep {name} table is out of order"
                    )));
                }
                return Err(CodecError::Malformed(
                    "text B-rep has duplicate section markers".into(),
                ));
            }
            return Err(CodecError::malformed(format_args!(
                "text B-rep has no {name} table"
            )));
        }
        let count = self
            .take()
            .and_then(|s| s.parse::<usize>().ok())
            .ok_or_else(|| CodecError::malformed(format_args!("invalid {name} count")))?;
        if !self.fits(count, 1) {
            return Err(CodecError::malformed(format_args!(
                "{name} count exceeds remaining input"
            )));
        }
        Ok(count)
    }

    pub(super) fn is_empty(&self) -> bool {
        self.rest.is_empty()
    }

    fn fits(&self, count: usize, width: usize) -> bool {
        let Some(needed) = count.checked_mul(width) else {
            return false;
        };
        needed <= self.rest.len().div_ceil(2)
            && self.rest.split_ascii_whitespace().take(needed).count() == needed
    }

    fn take(&mut self) -> Option<&'a str> {
        if self.rest.is_empty() {
            return None;
        }
        let len = self
            .rest
            .as_bytes()
            .iter()
            .position(u8::is_ascii_whitespace)
            .unwrap_or(self.rest.len());
        let (token, rest) = self.rest.split_at(len);
        self.rest = rest.trim_ascii_start();
        Some(token)
    }

    pub(super) fn take_root_terminator(&mut self) -> bool {
        if self.peek() == Some("0") {
            self.rest = match self
                .rest
                .as_bytes()
                .iter()
                .position(u8::is_ascii_whitespace)
            {
                Some(len) => self.rest.get(len..).unwrap_or("").trim_ascii_start(),
                None => "",
            };
            return true;
        }
        false
    }

    pub(super) fn skip_nul_padding(&mut self) {
        self.rest = self
            .rest
            .trim_start_matches(|ch: char| ch == '\0' || ch.is_ascii_whitespace());
    }

    fn peek(&self) -> Option<&'a str> {
        self.rest.split_ascii_whitespace().next()
    }

    fn integer(&mut self, label: &str) -> Result<i64, CodecError> {
        self.next(label)?.parse().map_err(|_| {
            CodecError::malformed(format_args!("invalid {label} in text B-rep Curves table"))
        })
    }

    pub(super) fn declared(
        &mut self,
        label: &str,
        element_size: usize,
    ) -> Result<usize, CodecError> {
        let count = self.count(label, usize::MAX)?;
        self.fits(count, element_size)
            .then_some(count)
            .ok_or_else(|| CodecError::malformed(format_args!("{label} exceeds remaining input")))
    }

    fn count(&mut self, label: &str, maximum: usize) -> Result<usize, CodecError> {
        let value = self.integer(label)?;
        let value = usize::try_from(value)
            .map_err(|_| CodecError::malformed(format_args!("negative {label}")))?;
        if value > maximum {
            return Err(CodecError::malformed(format_args!(
                "{label} limit exceeded"
            )));
        }
        Ok(value)
    }

    fn boolean(&mut self, label: &str) -> Result<bool, CodecError> {
        match self.integer(label)? {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err(CodecError::malformed(format_args!("invalid {label}"))),
        }
    }

    fn finite_real(&mut self, label: &str) -> Result<FiniteReal, CodecError> {
        if let Some((value, len)) = parse_plain_decimal(self.rest.as_bytes()) {
            // `len` ends after ASCII bytes (`-`, `.`, `0..=9`), so it is a UTF-8 boundary.
            if let Some(tail) = self.rest.get(len..) {
                self.rest = tail.trim_ascii_start();
                return FiniteReal::new(value).ok_or_else(|| {
                    CodecError::malformed(format_args!(
                        "non-finite {label} in text B-rep Curves table"
                    ))
                });
            }
        }
        let value = self.next(label)?.parse::<f64>().map_err(|_| {
            CodecError::malformed(format_args!("invalid {label} in text B-rep Curves table"))
        })?;
        FiniteReal::new(value).ok_or_else(|| {
            CodecError::malformed(format_args!(
                "non-finite {label} in text B-rep Curves table"
            ))
        })
    }

    fn next(&mut self, label: &str) -> Result<&'a str, CodecError> {
        self.take().ok_or_else(|| {
            CodecError::malformed(format_args!("truncated {label} in text B-rep Curves table"))
        })
    }
}

const POW10_F64: [f64; 23] = [
    1e0, 1e1, 1e2, 1e3, 1e4, 1e5, 1e6, 1e7, 1e8, 1e9, 1e10, 1e11, 1e12, 1e13, 1e14, 1e15, 1e16,
    1e17, 1e18, 1e19, 1e20, 1e21, 1e22,
];

const POW10_U64: [u64; 16] = [
    1,
    10,
    100,
    1_000,
    10_000,
    100_000,
    1_000_000,
    10_000_000,
    100_000_000,
    1_000_000_000,
    10_000_000_000,
    100_000_000_000,
    1_000_000_000_000,
    10_000_000_000_000,
    100_000_000_000_000,
    1_000_000_000_000_000,
];

const EIGHT_ASCII_ZEROS: u64 = u64::from_ne_bytes([b'0'; 8]);
const BILLION: u64 = 1_000_000_000;

/// Exact Clinger fast path for plain ASCII decimals (`[-]?<int>(.<frac>)?`)
/// with at most 15 significant digits and at most 22 effective fractional
/// digits. Returns `None` on anything else so callers fall back to `f64::from_str`.
pub(super) fn parse_plain_decimal(bytes: &[u8]) -> Option<(f64, usize)> {
    let mut index = 0_usize;
    let negative = match bytes.first() {
        Some(b'-') => {
            index = 1;
            true
        }
        Some(_) => false,
        None => return None,
    };
    let mut mantissa = 0_u64;
    let mut sig_digits = 0_usize;
    let mut saw_digit = false;
    while let Some(&byte) = bytes.get(index) {
        let Some(digit) = byte.checked_sub(b'0').filter(|&digit| digit <= 9) else {
            break;
        };
        saw_digit = true;
        if digit != 0 || mantissa != 0 {
            if sig_digits >= 15 {
                return None;
            }
            mantissa = mantissa.checked_mul(10)?.checked_add(u64::from(digit))?;
            sig_digits = sig_digits.checked_add(1)?;
        }
        index = index.checked_add(1)?;
    }
    let mut frac_digits = 0_usize;
    if bytes.get(index) == Some(&b'.') {
        index = index.checked_add(1)?;
        let mut pending_zeros = 0_usize;
        loop {
            if let Some(chunk) = bytes.get(index..).and_then(|tail| tail.first_chunk::<8>()) {
                if u64::from_ne_bytes(*chunk) == EIGHT_ASCII_ZEROS {
                    saw_digit = true;
                    pending_zeros = pending_zeros.checked_add(8)?;
                    index = index.checked_add(8)?;
                    continue;
                }
            }
            let Some(&byte) = bytes.get(index) else {
                break;
            };
            let Some(digit) = byte.checked_sub(b'0').filter(|&digit| digit <= 9) else {
                break;
            };
            saw_digit = true;
            if digit == 0 {
                pending_zeros = pending_zeros.checked_add(1)?;
            } else {
                let step = pending_zeros.checked_add(1)?;
                let next_sig = sig_digits.checked_add(step)?;
                let next_frac = frac_digits.checked_add(step)?;
                if next_frac > 22 {
                    return None;
                }
                if mantissa == 0 {
                    mantissa = u64::from(digit);
                    sig_digits = 1;
                } else {
                    if next_sig > 15 {
                        return None;
                    }
                    let scale = *POW10_U64.get(step)?;
                    mantissa = mantissa.checked_mul(scale)?.checked_add(u64::from(digit))?;
                    sig_digits = next_sig;
                }
                frac_digits = next_frac;
                pending_zeros = 0;
            }
            index = index.checked_add(1)?;
        }
    }
    if !saw_digit {
        return None;
    }
    if let Some(&next) = bytes.get(index) {
        if !next.is_ascii_whitespace() {
            return None;
        }
    }
    let magnitude = if mantissa == 0 {
        0.0
    } else {
        let exact = match u32::try_from(mantissa) {
            Ok(small) => f64::from(small),
            Err(_) => {
                // `mantissa < 10^15`, so `hi < 10^6` and `lo < 10^9` fit in `u32`
                // and `hi * 1e9 + lo` is exact in binary64.
                let hi = u32::try_from(mantissa.checked_div(BILLION)?).ok()?;
                let lo = u32::try_from(mantissa.checked_rem(BILLION)?).ok()?;
                f64::from(hi).mul_add(1e9, f64::from(lo))
            }
        };
        if frac_digits == 0 {
            exact
        } else {
            exact / *POW10_F64.get(frac_digits)?
        }
    };
    let value = if negative { -magnitude } else { magnitude };
    Some((value, index))
}

pub(super) struct BinaryCursor<'a> {
    pub(super) view: View<'a>,
}

impl<'a> BinaryCursor<'a> {
    pub(super) fn new(bytes: &'a [u8]) -> Self {
        Self {
            view: View::over_retained(bytes),
        }
    }

    pub(super) fn remaining(&self) -> usize {
        self.view.remaining()
    }

    fn truncated(label: impl Display + Copy) -> CodecError {
        CodecError::malformed(format_args!("truncated {label}"))
    }

    fn fits(
        &self,
        count: usize,
        element_size: usize,
        label: impl Display,
    ) -> Result<(), CodecError> {
        bounded_len(
            cadmpeg_core::decode::u64_from_index(count),
            element_size,
            self.remaining(),
        )
        .map(drop)
        .ok_or_else(|| CodecError::malformed(format_args!("{label} count exceeds remaining input")))
    }

    fn take(&mut self, count: usize, label: impl Display + Copy) -> Result<&'a [u8], CodecError> {
        self.view.take(count).ok_or_else(|| Self::truncated(label))
    }

    pub(super) fn line(&mut self, label: &str) -> Result<&'a str, CodecError> {
        let tail = self.view.unread();
        let length = tail
            .iter()
            .position(|byte| *byte == b'\n')
            .ok_or_else(|| CodecError::malformed(format_args!("unterminated {label}")))?;
        let line_len = length
            .checked_add(1)
            .ok_or_else(|| Self::truncated(label))?;
        let line = self.take(line_len, label)?;
        let line_bytes = line
            .strip_suffix(b"\n")
            .ok_or_else(|| Self::truncated(label))?;
        std::str::from_utf8(line_bytes)
            .map_err(|_| CodecError::malformed(format_args!("non-UTF-8 {label}")))
    }

    pub(super) fn section_count(&mut self, name: &str) -> Result<usize, CodecError> {
        let line = loop {
            let line = self.line(name)?;
            if !line.trim().is_empty() {
                break line;
            }
        };
        let mut tokens = line.split_ascii_whitespace();
        if tokens.next() != Some(name) || tokens.clone().count() != 1 {
            return Err(CodecError::malformed(format_args!(
                "binary B-rep expected {name} section, found {line:?}"
            )));
        }
        let count = tokens
            .next()
            .and_then(|value| value.parse::<usize>().ok())
            .ok_or_else(|| CodecError::malformed(format_args!("invalid binary {name} count")))?;
        self.fits(count, 1, format_args!("binary {name}"))?;
        Ok(count)
    }

    fn u8(&mut self, label: impl Display + Copy) -> Result<u8, CodecError> {
        self.view.u8().ok_or_else(|| Self::truncated(label))
    }

    fn bool(&mut self, label: impl Display + Copy) -> Result<bool, CodecError> {
        match self.u8(label)? {
            0 => Ok(false),
            1 => Ok(true),
            other => Err(CodecError::malformed(format_args!(
                "invalid {label} byte {other}"
            ))),
        }
    }

    pub(super) fn i32(&mut self, label: impl Display + Copy) -> Result<i32, CodecError> {
        self.view.i32_le().ok_or_else(|| Self::truncated(label))
    }

    fn non_negative(&mut self, label: impl Display + Copy) -> Result<usize, CodecError> {
        let value = self.i32(label)?;
        usize::try_from(value).map_err(|_| CodecError::malformed(format_args!("invalid {label}")))
    }

    pub(super) fn count(
        &mut self,
        label: impl Display + Copy,
        element_size: usize,
    ) -> Result<usize, CodecError> {
        let count = self.non_negative(label)?;
        bounded_len(
            cadmpeg_core::decode::u64_from_index(count),
            element_size,
            self.remaining(),
        )
        .ok_or_else(|| CodecError::malformed(format_args!("{label} exceeds remaining input")))
    }

    fn finite_f64(&mut self, label: impl Display + Copy) -> Result<FiniteReal, CodecError> {
        let value = self.view.f64_le().ok_or_else(|| Self::truncated(label))?;
        FiniteReal::new(value)
            .ok_or_else(|| CodecError::malformed(format_args!("non-finite {label}")))
    }

    fn f32(&mut self, label: impl Display + Copy) -> Result<FiniteBinary32, CodecError> {
        let value = self.view.f32_le().ok_or_else(|| Self::truncated(label))?;
        FiniteBinary32::new(value)
            .ok_or_else(|| CodecError::malformed(format_args!("non-finite {label}")))
    }

    fn finite_vector3_f32(
        &mut self,
        label: impl Display + Copy,
    ) -> Result<FiniteVector3, CodecError> {
        Ok(FiniteVector3::from_components(
            self.f32(label)?.into(),
            self.f32(label)?.into(),
            self.f32(label)?.into(),
        ))
    }
}

impl RecordSource for TextLexer<'_> {
    const FORM: &'static str = "text B-rep";

    fn elements(
        &mut self,
        label: &str,
        reals: usize,
        integers: usize,
    ) -> Result<usize, CodecError> {
        let width = reals.checked_add(integers).ok_or_else(|| {
            CodecError::malformed(format_args!("{label} element width overflows"))
        })?;
        self.declared(label, width.max(1))
    }

    fn bounded(&self, label: &str, count: usize, reals: usize) -> Result<(), CodecError> {
        if self.fits(count, reals) {
            return Ok(());
        }
        Err(CodecError::malformed(format_args!(
            "{label} count exceeds available tokens"
        )))
    }

    fn real(&mut self, label: &str) -> Result<FiniteReal, CodecError> {
        self.finite_real(label)
    }

    fn flag(&mut self, label: &str) -> Result<bool, CodecError> {
        self.boolean(label)
    }

    fn code(&mut self, label: &str) -> Result<u8, CodecError> {
        u8::try_from(self.integer(label)?)
            .map_err(|_| CodecError::malformed(format_args!("invalid {label}")))
    }

    fn family_code(&mut self, label: &str) -> Result<u64, CodecError> {
        u64::try_from(self.integer(label)?)
            .map_err(|_| CodecError::malformed(format_args!("invalid {label}")))
    }

    fn optional_index(&mut self, label: &str, rows: usize) -> Result<usize, CodecError> {
        self.count(label, rows)
    }

    fn degree(&mut self, label: &str) -> Result<u32, CodecError> {
        let cap = usize::try_from(MAX_BSPLINE_DEGREE)
            .map_err(|_| CodecError::Malformed("B-rep degree exceeds usize".into()))?;
        u32::try_from(self.count(label, cap)?)
            .map_err(|_| CodecError::Malformed("B-rep integer exceeds u32".into()))
    }

    fn knot(&mut self) -> Result<(FiniteReal, usize), CodecError> {
        let knot = self.finite_real("B-spline knot")?;
        let multiplicity = self.integer("B-spline knot multiplicity")?;
        let multiplicity = usize::try_from(multiplicity)
            .map_err(|_| CodecError::Malformed("negative B-spline knot multiplicity".into()))?;
        Ok((knot, multiplicity))
    }

    fn location_power(&mut self) -> Result<i64, CodecError> {
        self.integer("location factor power")
    }

    fn normal(&mut self, label: &str) -> Result<FiniteVector3, CodecError> {
        self.vector3(label)
    }

    fn polygon_marker(&mut self) -> Result<(), CodecError> {
        if self.next("polygon-on-triangulation parameter marker")? != "p" {
            return Err(CodecError::Malformed(
                "polygon-on-triangulation has no parameter marker".into(),
            ));
        }
        Ok(())
    }

    fn shape_kind(&mut self) -> Result<TextShapeKind, CodecError> {
        let token = self.next("TShape kind")?;
        SHAPE_KINDS
            .iter()
            .find_map(|&(tag, kind)| (tag == token).then_some(kind))
            .ok_or_else(|| CodecError::malformed(format_args!("invalid TShape kind {token:?}")))
    }

    fn point_representation(&mut self) -> Result<Option<(u8, FiniteReal)>, CodecError> {
        let parameter = self.finite_real("vertex representation parameter")?;
        let kind = self.code("vertex representation kind")?;
        Ok((kind != 0).then_some((kind, parameter)))
    }

    fn continuity(&mut self) -> Result<String, CodecError> {
        Ok(self.next("edge continuity")?.to_owned())
    }

    fn seam_curve(&mut self, label: &str, rows: usize) -> Result<(usize, String), CodecError> {
        let token = self.next(label)?;
        let split = token
            .find(|character: char| !character.is_ascii_digit())
            .unwrap_or(token.len());
        let (index, joined) = token.split_at(split);
        let index = index
            .parse::<usize>()
            .map_err(|_| CodecError::malformed(format_args!("invalid {label}")))?;
        if index == 0 || index > rows {
            return Err(CodecError::malformed(format_args!(
                "{label} limit exceeded"
            )));
        }
        let continuity = if joined.is_empty() {
            self.continuity()?
        } else {
            joined.to_owned()
        };
        Ok((index, continuity))
    }

    fn face_triangulation(&mut self) -> Result<bool, CodecError> {
        let marked = self.peek() == Some("2");
        if marked {
            self.take();
        }
        Ok(marked)
    }

    fn shape_flags(&mut self) -> Result<[bool; 7], CodecError> {
        let token = self.next("TShape flags")?;
        <[u8; 7]>::try_from(token.as_bytes())
            .ok()
            .filter(|flags| flags.iter().all(|flag| matches!(flag, b'0' | b'1')))
            .map(|flags| flags.map(|flag| flag == b'1'))
            .ok_or_else(|| CodecError::malformed(format_args!("invalid TShape flags {token:?}")))
    }

    fn oriented_shape(
        &mut self,
        shapes: usize,
    ) -> Result<Option<(TextOrientation, usize)>, CodecError> {
        let token = self.next("shape use")?;
        let orientation = match token.as_bytes().first() {
            Some(b'*') if token.len() == 1 => return Ok(None),
            Some(b'+') => TextOrientation::Forward,
            Some(b'-') => TextOrientation::Reversed,
            Some(b'i') => TextOrientation::Internal,
            Some(b'e') => TextOrientation::External,
            _ => {
                return Err(CodecError::malformed(format_args!(
                    "invalid shape use {token:?}"
                )));
            }
        };
        let index = token[1..]
            .parse::<usize>()
            .map_err(|_| CodecError::malformed(format_args!("invalid shape use {token:?}")))?;
        if index == 0 || index > shapes {
            return Err(CodecError::malformed(format_args!(
                "shape use index {index} is out of range"
            )));
        }
        Ok(Some((orientation, index)))
    }
}

pub(super) fn binary_index(
    cursor: &mut BinaryCursor<'_>,
    label: impl Display + Copy,
    rows: usize,
) -> Result<usize, CodecError> {
    let index = usize::try_from(cursor.i32(label)?)
        .map_err(|_| CodecError::malformed(format_args!("negative {label}")))?;
    if index > rows {
        return Err(CodecError::malformed(format_args!(
            "{label} index {index} exceeds table count {rows}"
        )));
    }
    Ok(index)
}

pub(super) fn binary_orientation(value: i32) -> Result<TextOrientation, CodecError> {
    match value {
        0 => Ok(TextOrientation::Forward),
        1 => Ok(TextOrientation::Reversed),
        2 => Ok(TextOrientation::Internal),
        3 => Ok(TextOrientation::External),
        other => Err(CodecError::malformed(format_args!(
            "invalid binary orientation {other}"
        ))),
    }
}

impl RecordSource for BinaryCursor<'_> {
    const FORM: &'static str = "binary";

    fn elements(
        &mut self,
        label: &str,
        reals: usize,
        integers: usize,
    ) -> Result<usize, CodecError> {
        let real_bytes = reals.checked_mul(8).ok_or_else(|| {
            CodecError::malformed(format_args!("binary {label} element width overflows"))
        })?;
        let int_bytes = integers.checked_mul(4).ok_or_else(|| {
            CodecError::malformed(format_args!("binary {label} element width overflows"))
        })?;
        let width = real_bytes.checked_add(int_bytes).ok_or_else(|| {
            CodecError::malformed(format_args!("binary {label} element width overflows"))
        })?;
        self.count(format_args!("binary {label}"), width.max(1))
    }

    fn bounded(&self, label: &str, count: usize, reals: usize) -> Result<(), CodecError> {
        let width = reals.checked_mul(8).ok_or_else(|| {
            CodecError::malformed(format_args!("binary {label} element width overflows"))
        })?;
        self.fits(count, width, format_args!("binary {label}"))
    }

    fn real(&mut self, label: &str) -> Result<FiniteReal, CodecError> {
        self.finite_f64(format_args!("binary {label}"))
    }

    fn flag(&mut self, label: &str) -> Result<bool, CodecError> {
        self.bool(format_args!("binary {label}"))
    }

    fn code(&mut self, label: &str) -> Result<u8, CodecError> {
        self.u8(format_args!("binary {label}"))
    }

    fn optional_index(&mut self, label: &str, rows: usize) -> Result<usize, CodecError> {
        binary_index(self, format_args!("binary {label}"), rows)
    }

    fn degree(&mut self, label: &str) -> Result<u32, CodecError> {
        let degree = u32::from(
            self.view
                .u16_le()
                .ok_or_else(|| Self::truncated(format_args!("binary {label}")))?,
        );
        if degree > MAX_BSPLINE_DEGREE {
            return Err(CodecError::malformed(format_args!(
                "binary {label} exceeds {MAX_BSPLINE_DEGREE}"
            )));
        }
        Ok(degree)
    }

    fn knot(&mut self) -> Result<(FiniteReal, usize), CodecError> {
        Ok((
            self.finite_f64("binary B-spline knot")?,
            self.non_negative("binary B-spline knot multiplicity")?,
        ))
    }

    fn location_power(&mut self) -> Result<i64, CodecError> {
        self.i32("binary location power").map(i64::from)
    }

    fn normal(&mut self, label: &str) -> Result<FiniteVector3, CodecError> {
        self.finite_vector3_f32(format_args!("binary {label}"))
    }

    fn polygon_marker(&mut self) -> Result<(), CodecError> {
        Ok(())
    }

    fn shape_kind(&mut self) -> Result<TextShapeKind, CodecError> {
        let code = self.u8("binary TShape kind")?;
        SHAPE_KINDS
            .get(usize::from(code))
            .map(|&(_, kind)| kind)
            .ok_or_else(|| CodecError::malformed(format_args!("invalid binary TShape kind {code}")))
    }

    fn point_representation(&mut self) -> Result<Option<(u8, FiniteReal)>, CodecError> {
        match self.u8("binary vertex representation kind")? {
            0 => Ok(None),
            kind => Ok(Some((kind, self.real("vertex representation parameter")?))),
        }
    }

    fn continuity(&mut self) -> Result<String, CodecError> {
        Ok(self.u8("binary edge continuity")?.to_string())
    }

    fn seam_curve(&mut self, label: &str, rows: usize) -> Result<(usize, String), CodecError> {
        Ok((self.index(label, rows)?, self.continuity()?))
    }

    fn face_triangulation(&mut self) -> Result<bool, CodecError> {
        match self.u8("binary face triangulation marker")? {
            0 | 1 => Ok(false),
            2 => Ok(true),
            other => Err(CodecError::malformed(format_args!(
                "invalid binary face triangulation marker {other}"
            ))),
        }
    }

    fn shape_flags(&mut self) -> Result<[bool; 7], CodecError> {
        let mut flags = [false; 7];
        for flag in &mut flags {
            *flag = self.bool("binary TShape flag")?;
        }
        Ok(flags)
    }

    fn oriented_shape(
        &mut self,
        shapes: usize,
    ) -> Result<Option<(TextOrientation, usize)>, CodecError> {
        match self.u8("binary shape use orientation")? {
            b'*' => Ok(None),
            orientation => Ok(Some((
                binary_orientation(i32::from(orientation))?,
                self.index("shape use", shapes)?,
            ))),
        }
    }
}
