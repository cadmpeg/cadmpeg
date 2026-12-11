//! The chamfer rule: its edges, lists, display objects and end block.

use super::super::reader::{bad, Reader, Res, V};
use super::feature::dimension::{displays, DISPLAY};
use super::feature::{feature, isclass, lists_lead, objat, EF, FILLET_END, PMARK, SUOBLIST};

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
/// The largest u32 a chamfer writes before its end block.
const CHAMFER_END_WORD_MAX: u32 = 2;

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
        r.expect_zeros(66, "chamfer 66 zero")?;
        let word = r.u32()?;
        if !(1..=CHAMFER_END_WORD_MAX).contains(&word) {
            return Err(bad(format!("chamfer u32 {word} at +{}", r.p)));
        }
        n.set("word", V::from(word));
        if let Some(z) = (0..FILLET_END.len()).find(|&z| r.zeros(r.p, z) && objat(r, r.p + z)) {
            // Zero bytes in place of the end block.
            r.skip(z);
            return Ok(n);
        }
        if !r.eq(r.p, &[6, 0, 0, 0, 0, 0]) || !r.zeros(r.p + 26, 14) {
            return Err(bad(format!("chamfer end block at +{}", r.p)));
        }
        r.skip(40);
        if r.zeros(r.p, 6) && objat(r, r.p + 6) {
            r.skip(6);
            return Ok(n);
        }
        r.expect_bytes(&[1, 0, 0, 0, 0, 1], "chamfer 1 0 1")?;
        if r.zeros(r.p, 4) && objat(r, r.p + 4) {
            r.skip(4);
        }
        return Ok(n);
    }
    Err(bad(format!("chamfer form not read (EV-17) at +{}", r.p)))
}
