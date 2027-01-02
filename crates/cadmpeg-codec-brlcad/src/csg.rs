// SPDX-License-Identifier: Apache-2.0
//! Bounded big-endian parsers for BRL-CAD v5 analytic CSG primitives
//! (`ID_TOR`, `ID_TGC`, `ID_REC`, `ID_ELL`, `ID_SPH`, `ID_ARB8`, `ID_ARBN`).
//!
//! All coordinates and lengths in BRL-CAD v5 primitive bodies are IEEE-754
//! big-endian `f64` values stored in millimeters.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]

use cadmpeg_core::decode::{index_from_u32, View, WorkBudget};
use cadmpeg_ir::report::loss::LossNote;

use crate::loss::BrlcadLossCode;

/// Exact byte length of an `ID_TOR` v5 body (8 x `f64`: `V`, `H`, `r_a`, `r_h`).
pub(crate) const TOR_BODY_BYTES: usize = 64;

/// Exact byte length of an `ID_ELL` / `ID_SPH` v5 body (12 x `f64`: `V`, `A`, `B`, `C`).
pub(crate) const ELL_BODY_BYTES: usize = 96;

/// Exact byte length of an `ID_TGC` / `ID_REC` v5 body (18 x `f64`: `V`, `H`, `A`, `B`, `C`, `D`).
pub(crate) const TGC_BODY_BYTES: usize = 144;

/// Exact byte length of an `ID_ARB8` v5 body (24 x `f64`: `V` and 7 delta vectors).
pub(crate) const ARB8_BODY_BYTES: usize = 192;

/// Maximum half-space plane equations admitted per `ID_ARBN` primitive.
// resource-cap: MAX_ARBN_PLANES = 2
pub(crate) const MAX_ARBN_PLANES: usize = 256;

/// Parsed BRL-CAD `ID_TOR` torus primitive.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ParsedTor {
    pub(crate) center: [f64; 3],
    pub(crate) normal: [f64; 3],
    pub(crate) major_radius: f64,
    pub(crate) minor_radius: f64,
}

/// Parsed BRL-CAD `ID_TGC` / `ID_REC` truncated general cone primitive.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ParsedTgc {
    pub(crate) base: [f64; 3],
    pub(crate) height: [f64; 3],
    pub(crate) a: [f64; 3],
    pub(crate) b: [f64; 3],
    pub(crate) c: [f64; 3],
    pub(crate) d: [f64; 3],
    pub(crate) is_rec: bool,
}

/// Parsed BRL-CAD `ID_ELL` / `ID_SPH` ellipsoid or sphere primitive.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ParsedEll {
    pub(crate) center: [f64; 3],
    pub(crate) a: [f64; 3],
    pub(crate) b: [f64; 3],
    pub(crate) c: [f64; 3],
    pub(crate) is_sph: bool,
}

/// Parsed BRL-CAD `ID_ARB8` arbitrary 8-vertex polyhedron (also encodes
/// collapsed ARB7, ARB6, ARB5, and ARB4 solids via repeated vertices).
#[derive(Debug, Clone, Copy)]
pub(crate) struct ParsedArb8 {
    pub(crate) vertices: [[f64; 3]; 8],
}

/// Parsed BRL-CAD `ID_ARBN` convex polyhedron defined by outward half-space
/// planes `n . p <= d`.
#[derive(Debug, Clone)]
pub(crate) struct ParsedArbn {
    pub(crate) planes: Vec<[f64; 4]>,
}

/// Parsed supported BRL-CAD v5 analytic CSG primitive payload.
#[derive(Debug, Clone)]
pub(crate) enum ParsedCsgPrimitive {
    Tor(ParsedTor),
    Tgc(ParsedTgc),
    Ell(ParsedEll),
    Arb8(ParsedArb8),
    Arbn(ParsedArbn),
}

impl ParsedCsgPrimitive {
    pub(crate) const fn label(&self) -> &'static str {
        match self {
            Self::Tor(_) => "ID_TOR",
            Self::Tgc(t) if t.is_rec => "ID_REC",
            Self::Tgc(_) => "ID_TGC",
            Self::Ell(e) if e.is_sph => "ID_SPH",
            Self::Ell(_) => "ID_ELL",
            Self::Arb8(_) => "ID_ARB8",
            Self::Arbn(_) => "ID_ARBN",
        }
    }
}

/// Supported BRL-CAD v5 analytic CSG primitive class.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CsgPrimitiveKind {
    Tor,
    Tgc,
    Rec,
    Ell,
    Sph,
    Arb8,
    Arbn,
}

impl CsgPrimitiveKind {
    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Tor => "ID_TOR",
            Self::Tgc => "ID_TGC",
            Self::Rec => "ID_REC",
            Self::Ell => "ID_ELL",
            Self::Sph => "ID_SPH",
            Self::Arb8 => "ID_ARB8",
            Self::Arbn => "ID_ARBN",
        }
    }
}

/// Parses a supported BRL-CAD v5 CSG primitive body under `budget`.
///
/// Returns `None` on malformed or out-of-bounds payloads (leaving the caller
/// to emit `brlcad/csg.primitive-decode-pending` honestly).
pub(crate) fn parse_csg_primitive(
    kind: CsgPrimitiveKind,
    view: View<'_>,
    name: &str,
    budget: &WorkBudget,
    losses: &mut Vec<LossNote>,
) -> Option<ParsedCsgPrimitive> {
    if !budget.charge() {
        losses.push(BrlcadLossCode::ScanCapped.note(format!(
            "BRL-CAD {} `{name}` exceeded work budget",
            kind.label()
        )));
        return None;
    }
    match kind {
        CsgPrimitiveKind::Tor => parse_tor(view).map(ParsedCsgPrimitive::Tor),
        CsgPrimitiveKind::Tgc => parse_tgc(view, false).map(ParsedCsgPrimitive::Tgc),
        CsgPrimitiveKind::Rec => parse_tgc(view, true).map(ParsedCsgPrimitive::Tgc),
        CsgPrimitiveKind::Ell => parse_ell(view, false).map(ParsedCsgPrimitive::Ell),
        CsgPrimitiveKind::Sph => parse_ell(view, true).map(ParsedCsgPrimitive::Ell),
        CsgPrimitiveKind::Arb8 => parse_arb8(view).map(ParsedCsgPrimitive::Arb8),
        CsgPrimitiveKind::Arbn => {
            parse_arbn(view, name, budget, losses).map(ParsedCsgPrimitive::Arbn)
        }
    }
}

fn read_vec3_be(view: &mut View<'_>) -> Option<[f64; 3]> {
    let x = view.f64_be()?;
    let y = view.f64_be()?;
    let z = view.f64_be()?;
    if x.is_finite() && y.is_finite() && z.is_finite() {
        Some([x, y, z])
    } else {
        None
    }
}

fn read_f64_finite_be(view: &mut View<'_>) -> Option<f64> {
    let val = view.f64_be()?;
    val.is_finite().then_some(val)
}

fn parse_tor(mut view: View<'_>) -> Option<ParsedTor> {
    if view.remaining() != TOR_BODY_BYTES {
        return None;
    }
    let center = read_vec3_be(&mut view)?;
    let normal = read_vec3_be(&mut view)?;
    let major_radius = read_f64_finite_be(&mut view)?;
    let minor_radius = read_f64_finite_be(&mut view)?;
    if major_radius <= 0.0 || minor_radius <= 0.0 || minor_radius >= major_radius {
        return None;
    }
    Some(ParsedTor {
        center,
        normal,
        major_radius,
        minor_radius,
    })
}

fn parse_ell(mut view: View<'_>, is_sph: bool) -> Option<ParsedEll> {
    if view.remaining() != ELL_BODY_BYTES {
        return None;
    }
    let center = read_vec3_be(&mut view)?;
    let a = read_vec3_be(&mut view)?;
    let b = read_vec3_be(&mut view)?;
    let c = read_vec3_be(&mut view)?;
    Some(ParsedEll {
        center,
        a,
        b,
        c,
        is_sph,
    })
}

fn parse_tgc(mut view: View<'_>, is_rec: bool) -> Option<ParsedTgc> {
    if view.remaining() != TGC_BODY_BYTES {
        return None;
    }
    let base = read_vec3_be(&mut view)?;
    let height = read_vec3_be(&mut view)?;
    let a = read_vec3_be(&mut view)?;
    let b = read_vec3_be(&mut view)?;
    let c = read_vec3_be(&mut view)?;
    let d = read_vec3_be(&mut view)?;
    Some(ParsedTgc {
        base,
        height,
        a,
        b,
        c,
        d,
        is_rec,
    })
}

fn parse_arb8(mut view: View<'_>) -> Option<ParsedArb8> {
    if view.remaining() != ARB8_BODY_BYTES {
        return None;
    }
    let v0 = read_vec3_be(&mut view)?;
    let mut vertices = [v0; 8];
    for slot in vertices.iter_mut().skip(1) {
        let delta = read_vec3_be(&mut view)?;
        let px = v0[0] + delta[0];
        let py = v0[1] + delta[1];
        let pz = v0[2] + delta[2];
        if !px.is_finite() || !py.is_finite() || !pz.is_finite() {
            return None;
        }
        *slot = [px, py, pz];
    }
    Some(ParsedArb8 { vertices })
}

fn parse_arbn(
    mut view: View<'_>,
    name: &str,
    budget: &WorkBudget,
    losses: &mut Vec<LossNote>,
) -> Option<ParsedArbn> {
    let neqn_u32 = view.u32_be()?;
    let neqn = index_from_u32(neqn_u32);
    if neqn < 4 {
        return None;
    }
    if neqn > MAX_ARBN_PLANES {
        losses.push(BrlcadLossCode::ScanCapped.note(format!(
            "BRL-CAD ID_ARBN `{name}` plane count ({neqn}) exceeds cap ({MAX_ARBN_PLANES})"
        )));
        return None;
    }
    let needed = neqn.checked_mul(32)?;
    if view.remaining() != needed {
        return None;
    }
    if !budget.charge_by(neqn) {
        losses.push(BrlcadLossCode::ScanCapped.note(format!(
            "BRL-CAD ID_ARBN `{name}` exceeded work budget ({neqn} planes)"
        )));
        return None;
    }
    let mut planes = Vec::new();
    if planes.try_reserve_exact(neqn).is_err() {
        return None;
    }
    for _ in 0..neqn {
        let nx = read_f64_finite_be(&mut view)?;
        let ny = read_f64_finite_be(&mut view)?;
        let nz = read_f64_finite_be(&mut view)?;
        let d = read_f64_finite_be(&mut view)?;
        planes.push([nx, ny, nz, d]);
    }
    Some(ParsedArbn { planes })
}
