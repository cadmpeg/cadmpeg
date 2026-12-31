// SPDX-License-Identifier: Apache-2.0
//! `TABLES`/`DIMSTYLE` records, `ACAD`/`DSTYLE` XDATA overrides on `DIMENSION`,
//! and effective dimension-style resolution helpers.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_ir::design::parameter::{Deviations, Tolerance};
use cadmpeg_ir::scalar::FiniteReal;

use crate::stream::GroupValue;

/// Upper bound on `DSTYLE` override entries retained per `DIMENSION` entity.
// resource-cap: MAX_DSTYLE_OVERRIDES = 2
const MAX_DSTYLE_OVERRIDES: usize = 64;

/// Parsed `TABLES` -> `DIMSTYLE` table record.
#[derive(Debug, Clone, Default)]
pub(crate) struct DimStyleRecord {
    pub(crate) name: String,
    pub(crate) dimscale: Option<f64>,
    pub(crate) dimasz: Option<f64>,
    pub(crate) dimtxt: Option<f64>,
    pub(crate) dimlfac: Option<f64>,
    pub(crate) dimdec: Option<i64>,
    pub(crate) dimaunit: Option<i64>,
    pub(crate) dimpost: Option<String>,
    pub(crate) dimapost: Option<String>,
    pub(crate) dimtol: Option<bool>,
    pub(crate) dimlim: Option<bool>,
    pub(crate) dimtp: Option<f64>,
    pub(crate) dimtm: Option<f64>,
}

impl DimStyleRecord {
    /// Applies one `(group_code, value)` pair from a `TABLES`/`DIMSTYLE` entry.
    pub(crate) fn apply(
        &mut self,
        code: i32,
        value: &GroupValue<'_>,
        decode_text: &mut impl FnMut(&[u8]) -> String,
    ) {
        match code {
            2 => {
                if let Some(raw) = value.as_raw_bytes() {
                    let s = decode_text(raw).trim().to_owned();
                    if !s.is_empty() {
                        self.name = s;
                    }
                }
            }
            3 => {
                if let Some(raw) = value.as_raw_bytes() {
                    self.dimpost = Some(decode_text(raw));
                }
            }
            4 => {
                if let Some(raw) = value.as_raw_bytes() {
                    self.dimapost = Some(decode_text(raw));
                }
            }
            40 => {
                if let Some(v) = value.parse_f64() {
                    self.dimscale = Some(v);
                }
            }
            41 => {
                if let Some(v) = value.parse_f64() {
                    self.dimasz = Some(v);
                }
            }
            47 => {
                if let Some(v) = value.parse_f64() {
                    self.dimtp = Some(v);
                }
            }
            48 => {
                if let Some(v) = value.parse_f64() {
                    self.dimtm = Some(v);
                }
            }
            71 => {
                if let Some(v) = value.parse_i64() {
                    self.dimtol = Some(v != 0);
                }
            }
            72 => {
                if let Some(v) = value.parse_i64() {
                    self.dimlim = Some(v != 0);
                }
            }
            140 => {
                if let Some(v) = value.parse_f64() {
                    self.dimtxt = Some(v);
                }
            }
            144 => {
                if let Some(v) = value.parse_f64() {
                    self.dimlfac = Some(v);
                }
            }
            271 => {
                if let Some(v) = value.parse_i64() {
                    self.dimdec = Some(v);
                }
            }
            275 => {
                if let Some(v) = value.parse_i64() {
                    self.dimaunit = Some(v);
                }
            }
            _ => {}
        }
    }
}

/// Per-entity `ACAD`/`DSTYLE` XDATA overrides attached to a `DIMENSION`.
#[derive(Debug, Clone, Default)]
pub(crate) struct DimStyleOverrides {
    pub(crate) dimscale: Option<f64>,
    pub(crate) dimasz: Option<f64>,
    pub(crate) dimtxt: Option<f64>,
    pub(crate) dimlfac: Option<f64>,
    pub(crate) dimdec: Option<i64>,
    pub(crate) dimaunit: Option<i64>,
    pub(crate) dimpost: Option<String>,
    pub(crate) dimapost: Option<String>,
    pub(crate) dimtol: Option<bool>,
    pub(crate) dimlim: Option<bool>,
    pub(crate) dimtp: Option<f64>,
    pub(crate) dimtm: Option<f64>,
}

impl DimStyleOverrides {
    pub(crate) fn is_empty(&self) -> bool {
        self.dimscale.is_none()
            && self.dimasz.is_none()
            && self.dimtxt.is_none()
            && self.dimlfac.is_none()
            && self.dimdec.is_none()
            && self.dimaunit.is_none()
            && self.dimpost.is_none()
            && self.dimapost.is_none()
            && self.dimtol.is_none()
            && self.dimlim.is_none()
            && self.dimtp.is_none()
            && self.dimtm.is_none()
    }
}

/// Streaming state machine that extracts `1001 "ACAD"` -> `1000 "DSTYLE"` ->
/// `1002 "{" ... 1002 "}"` overrides from a `DIMENSION` entity's XDATA.
#[derive(Debug, Default)]
pub(crate) struct DstyleXdataParser {
    in_acad: bool,
    in_dstyle: bool,
    brace_depth: usize,
    pending_code: Option<i64>,
    seen_overrides: usize,
    overrides: DimStyleOverrides,
    capped: bool,
}

impl DstyleXdataParser {
    /// Consumes one `(code, value)` pair if it is in the XDATA range `1000..=1071`.
    pub(crate) fn apply(
        &mut self,
        code: i32,
        value: &GroupValue<'_>,
        decode_text: &mut impl FnMut(&[u8]) -> String,
    ) {
        if !(1000..=1071).contains(&code) {
            return;
        }
        if code == 1001 {
            let app = value.as_trimmed_str().unwrap_or("");
            self.in_acad = app.eq_ignore_ascii_case("ACAD");
            self.in_dstyle = false;
            self.brace_depth = 0;
            self.pending_code = None;
            return;
        }
        if !self.in_acad {
            return;
        }
        if code == 1000 && !self.in_dstyle {
            if let Some(tag) = value.as_trimmed_str() {
                if tag.eq_ignore_ascii_case("DSTYLE") {
                    self.in_dstyle = true;
                    self.brace_depth = 0;
                    self.pending_code = None;
                }
            }
            return;
        }
        if !self.in_dstyle {
            return;
        }
        if code == 1002 {
            if let Some(tok) = value.as_trimmed_str() {
                if tok == "{" {
                    if let Some(next) = self.brace_depth.checked_add(1) {
                        self.brace_depth = next;
                    }
                } else if tok == "}" {
                    if let Some(next) = self.brace_depth.checked_sub(1) {
                        self.brace_depth = next;
                    }
                    self.pending_code = None;
                    if self.brace_depth == 0 {
                        self.in_dstyle = false;
                    }
                }
            }
            return;
        }
        if self.brace_depth == 0 {
            return;
        }
        if let Some(target_code) = self.pending_code.take() {
            if self.seen_overrides >= MAX_DSTYLE_OVERRIDES {
                self.capped = true;
                return;
            }
            if let Some(next) = self.seen_overrides.checked_add(1) {
                self.seen_overrides = next;
            }
            apply_dstyle_value(&mut self.overrides, target_code, code, value, decode_text);
        } else if code == 1070 {
            self.pending_code = value.parse_i64();
        }
    }

    pub(crate) const fn was_capped(&self) -> bool {
        self.capped
    }

    pub(crate) fn finish(self) -> Option<DimStyleOverrides> {
        (!self.overrides.is_empty()).then_some(self.overrides)
    }
}

fn apply_dstyle_value(
    out: &mut DimStyleOverrides,
    target_code: i64,
    xdata_code: i32,
    value: &GroupValue<'_>,
    decode_text: &mut impl FnMut(&[u8]) -> String,
) {
    match (target_code, xdata_code) {
        (40, 1040) => {
            if let Some(v) = value.parse_f64() {
                out.dimscale = Some(v);
            }
        }
        (41, 1040) => {
            if let Some(v) = value.parse_f64() {
                out.dimasz = Some(v);
            }
        }
        (47, 1040) => {
            if let Some(v) = value.parse_f64() {
                out.dimtp = Some(v);
            }
        }
        (48, 1040) => {
            if let Some(v) = value.parse_f64() {
                out.dimtm = Some(v);
            }
        }
        (140, 1040) => {
            if let Some(v) = value.parse_f64() {
                out.dimtxt = Some(v);
            }
        }
        (144, 1040) => {
            if let Some(v) = value.parse_f64() {
                out.dimlfac = Some(v);
            }
        }
        (71, 1070) => {
            if let Some(v) = value.parse_i64() {
                out.dimtol = Some(v != 0);
            }
        }
        (72, 1070) => {
            if let Some(v) = value.parse_i64() {
                out.dimlim = Some(v != 0);
            }
        }
        (271, 1070) => {
            if let Some(v) = value.parse_i64() {
                out.dimdec = Some(v);
            }
        }
        (275, 1070) => {
            if let Some(v) = value.parse_i64() {
                out.dimaunit = Some(v);
            }
        }
        (3, 1000) => {
            if let Some(raw) = value.as_raw_bytes() {
                out.dimpost = Some(decode_text(raw));
            }
        }
        (4, 1000) => {
            if let Some(raw) = value.as_raw_bytes() {
                out.dimapost = Some(decode_text(raw));
            }
        }
        _ => {}
    }
}

/// Effective dimension style obtained by merging a `TABLES`/`DIMSTYLE` record
/// with per-entity `ACAD`/`DSTYLE` XDATA overrides.
#[derive(Debug, Clone, Default)]
pub(crate) struct ResolvedDimStyle {
    pub(crate) dimscale: Option<f64>,
    pub(crate) dimasz: Option<f64>,
    pub(crate) dimtxt: Option<f64>,
    pub(crate) dimlfac: Option<f64>,
    pub(crate) dimdec: Option<i64>,
    pub(crate) dimaunit: Option<i64>,
    pub(crate) dimpost: Option<String>,
    pub(crate) dimapost: Option<String>,
    pub(crate) dimtol: bool,
    pub(crate) dimlim: bool,
    pub(crate) dimtp: Option<f64>,
    pub(crate) dimtm: Option<f64>,
}

impl ResolvedDimStyle {
    pub(crate) fn resolve(
        base: Option<&DimStyleRecord>,
        overrides: Option<&DimStyleOverrides>,
    ) -> Self {
        let mut out = Self::default();
        if let Some(b) = base {
            out.dimscale = b.dimscale;
            out.dimasz = b.dimasz;
            out.dimtxt = b.dimtxt;
            out.dimlfac = b.dimlfac;
            out.dimdec = b.dimdec;
            out.dimaunit = b.dimaunit;
            out.dimpost.clone_from(&b.dimpost);
            out.dimapost.clone_from(&b.dimapost);
            out.dimtol = b.dimtol.unwrap_or(false);
            out.dimlim = b.dimlim.unwrap_or(false);
            out.dimtp = b.dimtp;
            out.dimtm = b.dimtm;
        }
        if let Some(o) = overrides {
            if o.dimscale.is_some() {
                out.dimscale = o.dimscale;
            }
            if o.dimasz.is_some() {
                out.dimasz = o.dimasz;
            }
            if o.dimtxt.is_some() {
                out.dimtxt = o.dimtxt;
            }
            if o.dimlfac.is_some() {
                out.dimlfac = o.dimlfac;
            }
            if o.dimdec.is_some() {
                out.dimdec = o.dimdec;
            }
            if o.dimaunit.is_some() {
                out.dimaunit = o.dimaunit;
            }
            if o.dimpost.is_some() {
                out.dimpost.clone_from(&o.dimpost);
            }
            if o.dimapost.is_some() {
                out.dimapost.clone_from(&o.dimapost);
            }
            if let Some(tol) = o.dimtol {
                out.dimtol = tol;
            }
            if let Some(lim) = o.dimlim {
                out.dimlim = lim;
            }
            if o.dimtp.is_some() {
                out.dimtp = o.dimtp;
            }
            if o.dimtm.is_some() {
                out.dimtm = o.dimtm;
            }
        }
        out
    }

    /// Linear measurement scale factor (`DIMLFAC`), defaulting to `1.0` when
    /// absent or non-positive/non-finite.
    pub(crate) fn linear_scale_factor(&self) -> f64 {
        match self.dimlfac {
            Some(v) if v.is_finite() && v != 0.0 => v.abs(),
            _ => 1.0,
        }
    }

    /// Effective text height in canonical millimetres (`DIMTXT * DIMSCALE * mm_per_unit`).
    pub(crate) fn text_height_mm(&self, mm_per_unit: f64) -> Option<f64> {
        let txt = self.dimtxt.filter(|v| v.is_finite() && *v > 0.0)?;
        let scale = match self.dimscale {
            Some(s) if s.is_finite() && s > 0.0 => s,
            _ => 1.0,
        };
        let h = txt * scale * mm_per_unit;
        (h.is_finite() && h > 0.0).then_some(h)
    }

    /// Display decimals clamped to `0..=8` when `DIMDEC` is present.
    pub(crate) fn decimals_u8(&self) -> Option<u8> {
        let raw = self.dimdec?;
        u8::try_from(raw.clamp(0, 8)).ok()
    }

    /// Bilateral/limit tolerance in canonical unit when `DIMTOL` or `DIMLIM` is active.
    pub(crate) fn tolerance(&self, unit_scale: f64) -> Option<Tolerance> {
        if !self.dimtol && !self.dimlim {
            return None;
        }
        let tp = self.dimtp.unwrap_or(0.0);
        let tm = self.dimtm.unwrap_or(0.0);
        if !tp.is_finite() || !tm.is_finite() || !unit_scale.is_finite() || unit_scale <= 0.0 {
            return None;
        }
        let lower = FiniteReal::new(-tm * unit_scale)?;
        let upper = FiniteReal::new(tp * unit_scale)?;
        let devs = Deviations { lower, upper };
        devs.is_ordered().then_some(Tolerance::Deviations(devs))
    }

    /// Splits effective `DIMPOST` into `(prefix, suffix)` around `"<>"`, or
    /// treats a non-empty string without `"<>"` as a suffix per DXF semantics.
    pub(crate) fn dimpost_affixes(&self) -> (Option<String>, Option<String>) {
        let Some(post) = self.dimpost.as_deref() else {
            return (None, None);
        };
        if post.is_empty() || post == "<>" {
            return (None, None);
        }
        if let Some((pre, suf)) = post.split_once("<>") {
            let prefix = (!pre.is_empty()).then(|| pre.to_owned());
            let suffix = (!suf.is_empty()).then(|| suf.to_owned());
            (prefix, suffix)
        } else {
            (None, Some(post.to_owned()))
        }
    }

    /// Applies `DIMPOST` prefix/suffix around `formatted_number`.
    pub(crate) fn format_with_dimpost(&self, formatted_number: &str) -> String {
        let (pre, suf) = self.dimpost_affixes();
        format!(
            "{}{}{}",
            pre.as_deref().unwrap_or(""),
            formatted_number,
            suf.as_deref().unwrap_or("")
        )
    }
}
