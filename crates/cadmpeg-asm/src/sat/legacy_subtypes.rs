// SPDX-License-Identifier: Apache-2.0
//! ACIS 1.x through 7.0 unstamped text subtype grammars (`asm.md` §7.2, §7.5).

use super::{
    bs_curve_block, bs_surface_block, nullable_bs2, nullable_surface_flex, sense_word, take_slot,
    type_subtype, BsKind, Cur, Prim, Slot, Token, CLOSURE, SINGULARITY,
};

fn legacy_counted_string(cur: &mut Cur<'_, '_, '_>, out: &mut Vec<Token>) -> Option<String> {
    match cur.peek()? {
        Prim::Str(_) => {
            let Some(Prim::Str(value)) = cur.bump() else {
                return None;
            };
            let text = value.clone();
            cur.push_text_token(out, &text, true);
            Some(text)
        }
        Prim::Integer(0) if cur.save_format < 700 => {
            cur.bump();
            cur.push_text_token(out, "", true);
            Some(String::new())
        }
        Prim::Integer(count) if cur.save_format < 700 => {
            let count = usize::try_from(*count).ok()?;
            cur.bump();
            let text = match cur.bump()? {
                Prim::Word(word) => word.clone(),
                Prim::Integer(value) => value.to_string(),
                Prim::Real(value) => value.to_string(),
                _ => return None,
            };
            if text.len() != count {
                return None;
            }
            cur.push_text_token(out, &text, true);
            Some(text)
        }
        _ => None,
    }
}

fn surf_selector(cur: &mut Cur<'_, '_, '_>, out: &mut Vec<Token>) -> Option<()> {
    let token = match cur.word()? {
        "surf1" => Token::False,
        "surf2" => Token::True,
        _ => return None,
    };
    cur.push_token(out, token);
    Some(())
}

/// Embedded curve inside a legacy procedural curve or surface construction:
/// `straight`, `ellipse`, `degenerate_curve`, or `intcurve`, followed by two
/// optional parameter bounds.
pub(super) fn embedded_curve(cur: &mut Cur<'_, '_, '_>, out: &mut Vec<Token>) -> Option<()> {
    let word = match cur.peek()? {
        Prim::Word(word) => word.as_str(),
        _ => return None,
    };
    match word {
        "straight" => {
            cur.bump();
            cur.push_token(out, Token::Ident("straight".into()));
            take_slot(cur, Slot::P, out)?;
            take_slot(cur, Slot::VLen, out)?;
        }
        "ellipse" => {
            cur.bump();
            cur.push_token(out, Token::Ident("ellipse".into()));
            for slot in [Slot::P, Slot::VUnit, Slot::VLen, Slot::D] {
                take_slot(cur, slot, out)?;
            }
        }
        "degenerate_curve" => {
            cur.bump();
            cur.push_token(out, Token::Ident("degenerate_curve".into()));
            take_slot(cur, Slot::P, out)?;
        }
        "intcurve" => {
            cur.bump();
            cur.push_token(out, Token::Ident("intcurve".into()));
            sense_word(cur, out)?;
            type_subtype(cur, out)?;
        }
        _ => return None,
    }
    if cur.save_format >= 106 {
        cur.opt_bound(out)?;
        cur.opt_bound(out)?;
    }
    Some(())
}

/// Shared unstamped ACIS 1.x–7.0 cache-first intcurve context:
/// - ACIS 5.0–7.0 `full`: `full <bs3> <tol> <surf1> <surf2> <bs2_1> <bs2_2> <opt_b> <opt_b> <3 arrays>`
/// - ACIS 5.0–7.0 `summary`: `summary <N> <N params> <tol> <closure> <surf1> <surf2> <bs2_1> <bs2_2> <opt_b> <opt_b> <3 arrays>`
/// - ACIS 1.4–1.7 bare: `<bs3> <tol> <surf1> <surf2> <bs2_1> <bs2_2> [<opt_b> <opt_b>]`
fn acis_curve_context(cur: &mut Cur<'_, '_, '_>, out: &mut Vec<Token>) -> Option<bool> {
    let word = match cur.peek()? {
        Prim::Word(word) => word.as_str(),
        _ => return None,
    };
    let has_discontinuities = match word {
        "full" => {
            cur.bump();
            cur.push_token(out, Token::Enum(0));
            bs_curve_block(cur, BsKind::Model, out)?;
            let tolerance = cur.num()?;
            let tolerance = cur.length(tolerance)?;
            cur.push_token(out, Token::Double(tolerance));
            true
        }
        "summary" => {
            cur.bump();
            cur.push_token(out, Token::Enum(1));
            cur.float_array(out)?;
            let tolerance = cur.num()?;
            let tolerance = cur.length(tolerance)?;
            cur.push_token(out, Token::Double(tolerance));
            cur.enum_word(CLOSURE, out)?;
            true
        }
        "nubs" | "nurbs" if cur.save_format < 200 => {
            bs_curve_block(cur, BsKind::Model, out)?;
            let tolerance = cur.num()?;
            let tolerance = cur.length(tolerance)?;
            cur.push_token(out, Token::Double(tolerance));
            false
        }
        _ => return None,
    };
    let first = nullable_surface_flex(cur, out, true)?;
    let second = nullable_surface_flex(cur, out, true)?;
    nullable_bs2(cur, first, out)?;
    nullable_bs2(cur, second, out)?;
    if has_discontinuities {
        cur.opt_bound(out)?;
        cur.opt_bound(out)?;
        for _ in 0..3 {
            cur.float_array(out)?;
        }
    } else if !matches!(cur.peek(), Some(Prim::Close)) {
        cur.opt_bound(out)?;
        cur.opt_bound(out)?;
    }
    Some(has_discontinuities)
}

/// Unstamped ACIS 1.4–7.0 `exactcur` payload after the subtype name.
pub(super) fn exactcur_tail(cur: &mut Cur<'_, '_, '_>, out: &mut Vec<Token>) -> Option<()> {
    let has_discontinuities = acis_curve_context(cur, out)?;
    if has_discontinuities {
        cur.opt_bound(out)?;
        cur.opt_bound(out)?;
    }
    Some(())
}

/// Unstamped ACIS 1.7–7.0 `surfintcur` payload after the subtype name.
pub(super) fn surfintcur_tail(cur: &mut Cur<'_, '_, '_>, out: &mut Vec<Token>) -> Option<()> {
    acis_curve_context(cur, out)?;
    Some(())
}

/// Unstamped ACIS 5.0–7.0 `parcur`, `surfcur`, or `bldcur` payload after the
/// subtype name.
pub(super) fn surface_curve_tail(cur: &mut Cur<'_, '_, '_>, out: &mut Vec<Token>) -> Option<()> {
    acis_curve_context(cur, out)?;
    surf_selector(cur, out)
}

/// Unstamped ACIS 5.0–7.0 `projcur` payload after the subtype name.
pub(super) fn projcur_tail(cur: &mut Cur<'_, '_, '_>, out: &mut Vec<Token>) -> Option<()> {
    acis_curve_context(cur, out)?;
    embedded_curve(cur, out)?;
    cur.opt_bound(out)?;
    cur.opt_bound(out)?;
    surf_selector(cur, out)
}

/// Unstamped ACIS 5.0–7.0 `offintcur` payload after the subtype name.
pub(super) fn offintcur_tail(cur: &mut Cur<'_, '_, '_>, out: &mut Vec<Token>) -> Option<()> {
    acis_curve_context(cur, out)?;
    take_slot(cur, Slot::DLen, out)?;
    take_slot(cur, Slot::DLen, out)?;
    Some(())
}

fn law_text_expression(cur: &mut Cur<'_, '_, '_>, out: &mut Vec<Token>) -> Option<()> {
    let _expr = legacy_counted_string(cur, out)?;
    let sublaws = cur.long()?;
    let sublaws = usize::try_from(sublaws).ok()?;
    if sublaws > cur.prims.len().checked_sub(cur.pos)? {
        return None;
    }
    cur.push_token(out, Token::Long(i64::try_from(sublaws).ok()?));
    for _ in 0..sublaws {
        let kind = legacy_counted_string(cur, out)?;
        match kind.as_str() {
            "TRANS" => {
                for slot in [
                    Slot::VUnit,
                    Slot::VUnit,
                    Slot::VUnit,
                    Slot::VLen,
                    Slot::D,
                    Slot::B,
                    Slot::B,
                    Slot::B,
                ] {
                    take_slot(cur, slot, out)?;
                }
            }
            _ => return None,
        }
    }
    Some(())
}

/// Unstamped ACIS 6.0 `offsetintcur` payload after the subtype name.
pub(super) fn offsetintcur_tail(cur: &mut Cur<'_, '_, '_>, out: &mut Vec<Token>) -> Option<()> {
    acis_curve_context(cur, out)?;
    embedded_curve(cur, out)?;
    take_slot(cur, Slot::D, out)?;
    take_slot(cur, Slot::D, out)?;
    take_slot(cur, Slot::VUnit, out)?;
    law_text_expression(cur, out)?;
    law_text_expression(cur, out)?;
    Some(())
}

/// Unstamped ACIS 5.0–7.0 surface tail:
/// - `full <bs_surface> <tol> <6 float_arrays>`
/// - `none <4 opt_bounds> <2 closures> <2 singularities> <6 float_arrays>`
fn acis_surface_tail(cur: &mut Cur<'_, '_, '_>, out: &mut Vec<Token>) -> Option<()> {
    match cur.word()? {
        "full" => {
            cur.push_token(out, Token::Enum(0));
            bs_surface_block(cur, out)?;
            let tolerance = cur.num()?;
            let tolerance = cur.length(tolerance)?;
            cur.push_token(out, Token::Double(tolerance));
        }
        "none" => {
            cur.push_token(out, Token::Enum(2));
            for _ in 0..4 {
                cur.opt_bound(out)?;
            }
            cur.enum_word(CLOSURE, out)?;
            cur.enum_word(CLOSURE, out)?;
            cur.enum_word(SINGULARITY, out)?;
            cur.enum_word(SINGULARITY, out)?;
        }
        _ => return None,
    }
    for _ in 0..6 {
        cur.float_array(out)?;
    }
    Some(())
}

/// Unstamped ACIS 1.7–7.0 `exactsur` payload after the subtype name.
pub(super) fn exactsur_tail(cur: &mut Cur<'_, '_, '_>, out: &mut Vec<Token>) -> Option<()> {
    match cur.peek()? {
        Prim::Word(word) if word == "full" => {
            acis_surface_tail(cur, out)?;
            for _ in 0..4 {
                cur.opt_bound(out)?;
            }
            Some(())
        }
        Prim::Word(word) if matches!(word.as_str(), "nubs" | "nurbs") && cur.save_format < 200 => {
            bs_surface_block(cur, out)?;
            let tolerance = cur.num()?;
            let tolerance = cur.length(tolerance)?;
            cur.push_token(out, Token::Double(tolerance));
            Some(())
        }
        _ => None,
    }
}

/// Unstamped ACIS 1.7–7.0 `sumsur` payload after the subtype name.
pub(super) fn sumsur_tail(cur: &mut Cur<'_, '_, '_>, out: &mut Vec<Token>) -> Option<()> {
    embedded_curve(cur, out)?;
    embedded_curve(cur, out)?;
    take_slot(cur, Slot::P, out)?;
    if cur.save_format < 200
        && matches!(cur.peek(), Some(Prim::Word(w)) if matches!(w.as_str(), "I" | "F"))
    {
        for _ in 0..4 {
            cur.opt_bound(out)?;
        }
        return Some(());
    }
    acis_surface_tail(cur, out)
}

/// Unstamped ACIS 5.0–7.0 `rotsur` payload after the subtype name.
pub(super) fn rotsur_tail(cur: &mut Cur<'_, '_, '_>, out: &mut Vec<Token>) -> Option<()> {
    embedded_curve(cur, out)?;
    take_slot(cur, Slot::P, out)?;
    take_slot(cur, Slot::VUnit, out)?;
    acis_surface_tail(cur, out)
}

/// Unstamped ACIS 5.0–7.0 `netsur` payload after the subtype name.
pub(super) fn netsur_tail(cur: &mut Cur<'_, '_, '_>, out: &mut Vec<Token>) -> Option<()> {
    let mut curve_counts = [0usize; 2];
    for count in &mut curve_counts {
        let n = cur.long()?;
        let n_usize = usize::try_from(n).ok()?;
        if n_usize == 0 || n_usize > cur.prims.len().checked_sub(cur.pos)? {
            return None;
        }
        cur.push_token(out, Token::Long(n));
        for _ in 0..n_usize {
            take_slot(cur, Slot::D, out)?;
            embedded_curve(cur, out)?;
        }
        *count = n_usize;
    }
    let intersections = curve_counts[0].checked_mul(curve_counts[1])?;
    if intersections.checked_mul(2)? > cur.prims.len().checked_sub(cur.pos)? {
        return None;
    }
    for _ in 0..intersections {
        take_slot(cur, Slot::D, out)?;
        take_slot(cur, Slot::D, out)?;
    }
    if matches!(cur.peek(), Some(Prim::Integer(_))) {
        take_slot(cur, Slot::L, out)?;
    }
    if matches!(cur.peek(), Some(Prim::Str(_))) {
        for _ in 0..4 {
            take_slot(cur, Slot::S, out)?;
        }
    }
    acis_surface_tail(cur, out)
}

/// Unstamped ACIS 6.0–7.0 `sweepsur` payload after the subtype name.
pub(super) fn sweepsur_tail(cur: &mut Cur<'_, '_, '_>, out: &mut Vec<Token>) -> Option<()> {
    let kind1 = cur.word()?;
    cur.push_text_token(out, kind1, false);
    embedded_curve(cur, out)?;
    embedded_curve(cur, out)?;
    let kind2 = cur.word()?;
    cur.push_text_token(out, kind2, false);
    // Direction, origin, 3 orthonormal frame axes, and 4 scalar parameters.
    take_slot(cur, Slot::VUnit, out)?;
    take_slot(cur, Slot::P, out)?;
    for _ in 0..3 {
        take_slot(cur, Slot::VUnit, out)?;
    }
    for _ in 0..4 {
        take_slot(cur, Slot::D, out)?;
    }
    for _ in 0..3 {
        law_text_expression(cur, out)?;
    }
    acis_surface_tail(cur, out)
}

/// Unstamped ACIS 5.0–6.0 `skinsur` payload after the subtype name:
/// `FALSE ISO SKIN <count> (<5 doubles> <curve> <vec3> <surf> <d> <law>)* <long> <surface_tail>`.
pub(super) fn skinsur_tail(cur: &mut Cur<'_, '_, '_>, out: &mut Vec<Token>) -> Option<()> {
    for expected in ["FALSE", "ISO", "SKIN"] {
        let word = cur.word()?;
        if word != expected {
            return None;
        }
        cur.push_text_token(out, word, false);
    }
    let count = cur.long()?;
    let count_usize = usize::try_from(count).ok()?;
    if count_usize == 0 || count_usize > cur.prims.len().checked_sub(cur.pos)? {
        return None;
    }
    cur.push_token(out, Token::Long(count));
    for _ in 0..count_usize {
        for _ in 0..5 {
            take_slot(cur, Slot::D, out)?;
        }
        embedded_curve(cur, out)?;
        take_slot(cur, Slot::VUnit, out)?;
        let surf = cur.word()?;
        if surf != "null_surface" {
            return None;
        }
        cur.push_text_token(out, surf, false);
        take_slot(cur, Slot::D, out)?;
        let _law = legacy_counted_string(cur, out)?;
    }
    let mode = cur.long()?;
    cur.push_token(out, Token::Long(mode));
    acis_surface_tail(cur, out)
}

/// Unstamped ACIS 6.0 `pipesur` payload after the subtype name.
pub(super) fn pipesur_tail(cur: &mut Cur<'_, '_, '_>, out: &mut Vec<Token>) -> Option<()> {
    take_slot(cur, Slot::DLen, out)?;
    embedded_curve(cur, out)?;
    if matches!(
        cur.peek(),
        Some(Prim::Word(word))
            if matches!(
                word.as_str(),
                "straight" | "ellipse" | "degenerate_curve" | "intcurve"
            )
    ) {
        embedded_curve(cur, out)?;
    }
    cur.opt_bound(out)?;
    cur.opt_bound(out)?;
    acis_surface_tail(cur, out)
}
