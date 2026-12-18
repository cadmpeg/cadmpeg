//! The chamfer rule: its edges, lists, display objects and end block.

use super::super::reader::{bad, Reader, Res, V};
use super::feature::dimension::{displays, DISPLAY};
use super::feature::{feature, isclass, lists_lead, objat, EF, FILLET_END, PMARK, SUOBLIST};
use crate::layout::chamfer_surface_identity_lead as identity;

/// The bytes before a chamfer's edge: `00 00`, a flag byte and `0a 01`; a zero byte and `0a 01`;
/// [`CHAMFER_EDGE_LEAD`], with or without a leading u16 `0`; or none.
fn chamfer_edge_lead(r: &Reader<'_>) -> Res<Option<usize>> {
    Ok(
        if r.eq(r.p, &[0, 0])
            && r.byte(r.p + 2)? <= 1
            && r.eq(r.p + 3, &[0x0a, 0x01])
            && objat(r, r.p + 5)
        {
            Some(5)
        } else if r.eq(r.p, &[0, 0x0a, 0x01]) && objat(r, r.p + 3) {
            Some(3)
        } else if r.eq(r.p, &CHAMFER_EDGE_LEAD) && isclass(r, r.p + CHAMFER_EDGE_LEAD.len(), EF)? {
            Some(CHAMFER_EDGE_LEAD.len())
        } else if r.zeros(r.p, 2)
            && r.eq(r.p + 2, &CHAMFER_EDGE_LEAD)
            && isclass(r, r.p + 2 + CHAMFER_EDGE_LEAD.len(), EF)?
        {
            Some(2 + CHAMFER_EDGE_LEAD.len())
        } else if isclass(r, r.p, EF)? {
            Some(0)
        } else {
            None
        },
    )
}

/// The bytes `00 0a 00` that can stand before a chamfer's edge component.
const CHAMFER_EDGE_LEAD: [u8; 3] = [0, 0x0a, 0];
/// The zero bytes after a chamfer's last edge, before the u32 that precedes its end block.
const CHAMFER_END_ZEROS: usize = 66;
/// The zero bytes in the shorter form of that run.
const CHAMFER_END_ZEROS_SHORT: usize = 62;
/// The zero bytes after the end block of a chamfer with the shorter zero run, before the next
/// object.
const CHAMFER_SHORT_TAIL: usize = 5;
/// The largest u32 a chamfer writes before its end block.
const CHAMFER_END_WORD_MAX: u32 = 2;

/// The most identity reps or edge references a chamfer's surface-identity tail lists.
const CHAMFER_IDENTITY_ITEMS: u32 = 64;

/// Whether a chamfer's surface-identity lead stands at `p`: a u32, u32 `1` and the same u32, the
/// zero run, the count of identity reps and the first rep's declaration.
fn identity_lead(r: &Reader<'_>) -> Res<Option<u32>> {
    let Ok(first) = r.pu32(r.p) else {
        return Ok(None);
    };
    let Ok(second) = r.pu32(r.p + identity::SECOND_WORD) else {
        return Ok(None);
    };
    let Ok(count) = r.pu32(r.p + identity::REP_COUNT) else {
        return Ok(None);
    };
    let lead = r.pu32(r.p + identity::ONE)? == identity::ONE_VALUE
        && first == second
        && r.zeros(
            r.p + identity::ZERO_RUN,
            identity::REP_COUNT - identity::ZERO_RUN,
        )
        && (1..=CHAMFER_IDENTITY_ITEMS).contains(&count)
        && super::feature::rep_declared_at(r, r.p + identity::LEN);
    Ok(lead.then_some(count))
}

/// Read a chamfer's surface-identity tail: the identity reps and the edge references that its two
/// counts list. Returns whether the tail stands at `p`.
fn identity_tail(r: &mut Reader<'_>) -> Res<bool> {
    let Some(count) = identity_lead(r)? else {
        return Ok(false);
    };
    r.skip(identity::LEN);
    for _ in 0..count {
        r.ptr(None)?;
    }
    let refs = r.u16()?;
    if u32::from(refs) > CHAMFER_IDENTITY_ITEMS {
        return Err(bad(format!(
            "chamfer identity references {refs} at +{}",
            r.p
        )));
    }
    for _ in 0..refs {
        r.ptr(None)?;
    }
    r.layout_assumptions.push(format!(
        "chamfer: assume the surface-identity tail (identity reps {count}, edge references {refs})"
    ));
    Ok(true)
}

/// `Chamfer_c`.
pub(crate) fn chamfer(r: &mut Reader<'_>) -> Res<V> {
    let mut n = feature(r, "Fillet_c")?;
    r.skip(58);
    r.ptr(Some(PMARK))?;
    lists_lead(r)?;
    while isclass(r, r.p, SUOBLIST)? {
        r.ptr(None)?;
    }
    let mut dims = Vec::new();
    displays(r, &mut dims)?;
    if isclass(r, r.p, EF)? {
        let snapshot = r.snapshot();
        r.ptr(None)?;
        if !(r.eq(r.p, &[0, 0]) && isclass(r, r.p + 2, SUOBLIST)?) {
            r.restore(snapshot);
        }
    }
    if r.eq(r.p, &[0, 0]) && isclass(r, r.p + 2, SUOBLIST)? {
        r.skip(2);
        r.ptr(None)?;
        displays(r, &mut dims)?;
    }
    if r.eq(r.p, &[0, 0]) && isclass(r, r.p + 2, DISPLAY)? {
        // u16 `0` and further display objects.
        r.skip(2);
        displays(r, &mut dims)?;
    }
    if identity_tail(r)? {
        while isclass(r, r.p, SUOBLIST)? {
            r.ptr(None)?;
            displays(r, &mut dims)?;
        }
    }
    if let Some(mut pre) = chamfer_edge_lead(r)? {
        loop {
            r.skip(pre);
            r.ptr(None)?;
            while r.zeros(r.p, 2) && isclass(r, r.p + 2, EF)? {
                // u16 `0` and a further chamfered edge.
                r.skip(2);
                r.ptr(None)?;
            }
            if !(r.zeros(r.p, 2) && isclass(r, r.p + 2, SUOBLIST)?) {
                break;
            }
            // u16 `0`, a list and display objects, then a further group of edges.
            r.skip(2);
            r.ptr(None)?;
            displays(r, &mut dims)?;
            match chamfer_edge_lead(r)? {
                Some(next) if next > 0 => pre = next,
                _ => break,
            }
        }
        let word = end(r)?;
        n.set("word", V::from(word));
        return Ok(n);
    }
    Err(bad(format!("chamfer form not read (EV-12) at +{}", r.p)))
}

/// The end of a chamfer after its last edge: a zero run, a little-endian u32 from `1` to
/// [`CHAMFER_END_WORD_MAX`], and the end block or zero bytes in its place. Returns the u32.
fn end(r: &mut Reader<'_>) -> Res<u32> {
    let short = !r.zeros(r.p, CHAMFER_END_ZEROS)
        && r.zeros(r.p, CHAMFER_END_ZEROS_SHORT)
        && r.pu32(r.p + CHAMFER_END_ZEROS_SHORT)
            .is_ok_and(|word| (1..=CHAMFER_END_WORD_MAX).contains(&word));
    if short {
        r.skip(CHAMFER_END_ZEROS_SHORT);
    } else {
        r.expect_zeros(CHAMFER_END_ZEROS, "chamfer end zero")?;
    }
    let word = r.u32()?;
    if !(1..=CHAMFER_END_WORD_MAX).contains(&word) {
        return Err(bad(format!("chamfer u32 {word} at +{}", r.p)));
    }
    if !short {
        if let Some(z) = (0..FILLET_END.len()).find(|&z| r.zeros(r.p, z) && objat(r, r.p + z)) {
            // Zero bytes in place of the end block.
            r.skip(z);
            return Ok(word);
        }
    }
    if !r.eq(r.p, &[6, 0, 0, 0, 0, 0]) || !r.zeros(r.p + 26, 14) {
        return Err(bad(format!("chamfer end block at +{}", r.p)));
    }
    r.skip(40);
    if r.len()
        .checked_sub(r.p)
        .is_some_and(|rest| r.zeros(r.p, rest))
    {
        // Zero bytes to the end of the stream.
        r.p = r.len();
        return Ok(word);
    }
    if short {
        if r.zeros(r.p, CHAMFER_SHORT_TAIL) && objat(r, r.p + CHAMFER_SHORT_TAIL) {
            r.skip(CHAMFER_SHORT_TAIL);
            return Ok(word);
        }
        return Err(bad(format!("chamfer short end tail at +{}", r.p)));
    }
    if r.zeros(r.p, 6) && objat(r, r.p + 6) {
        r.skip(6);
        return Ok(word);
    }
    r.expect_bytes(&[1, 0, 0, 0, 0, 1], "chamfer 1 0 1")?;
    if r.zeros(r.p, 4) && objat(r, r.p + 4) {
        r.skip(4);
    }
    Ok(word)
}

#[cfg(test)]
mod tests;
