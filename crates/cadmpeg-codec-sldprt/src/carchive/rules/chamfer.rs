//! The chamfer rule: its edges, lists, display objects and end block.

use super::super::reader::{bad, Reader, Res, WalkedChamfer, WalkedEntity, V};
use super::feature::dimension::{displays, DISPLAY};
use super::feature::{feature, isclass, lists_lead, objat, EF, FILLET_END, PMARK, SUOBLIST};
use crate::layout::chamfer_surface_identity_lead as identity;

/// The bytes before a chamfer's edge: `00 00`, a flag byte and `0a 01`; a zero byte and `0a 01`;
/// [`CHAMFER_EDGE_LEAD`], with or without a leading u16 `0`; none; or a u32 from `1` to
/// [`CHAMFER_WORD_LEAD_MAX`] and four zero bytes before an edge, face or loop.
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
        } else if r
            .pu32(r.p)
            .is_ok_and(|word| (1..=CHAMFER_WORD_LEAD_MAX).contains(&word))
            && r.zeros(r.p + 4, 4)
            && isclass(r, r.p + 8, CHAMFER_WORD_LEAD_CLASSES)?
        {
            Some(8)
        } else {
            None
        },
    )
}

/// The zero bytes that end at the class tag of a chamfered edge, where that tag stands within
/// [`CHAMFER_EDGE_ZEROS_MAX`] bytes of the read position.
fn zero_run_to_edge(r: &Reader<'_>) -> Res<Option<usize>> {
    let mut zeros = 0;
    while zeros < CHAMFER_EDGE_ZEROS_MAX && r.zeros(r.p + zeros, 1) {
        zeros += 1;
        if isclass(r, r.p + zeros, EF)? {
            return Ok(Some(zeros));
        }
    }
    Ok(None)
}

/// The lead of a chamfer's edge: the stated lead, or the zero bytes that end at a chamfered edge.
/// The second form goes to `runs`, which the chamfer states as one assumption.
fn edge_lead(r: &Reader<'_>, runs: &mut Vec<usize>) -> Res<Option<usize>> {
    if let Some(pre) = chamfer_edge_lead(r)? {
        return Ok(Some(pre));
    }
    let Some(zeros) = zero_run_to_edge(r)? else {
        return Ok(None);
    };
    runs.push(zeros);
    Ok(Some(zeros))
}

/// The assumption that a chamfer's zero-run edge leads record: one for the whole chamfer, with the
/// number of edges they lead and the shortest and longest run.
fn note_edge_zero_runs(r: &mut Reader<'_>, at: usize, runs: &[usize]) {
    let (Some(&min), Some(&max)) = (runs.iter().min(), runs.iter().max()) else {
        return;
    };
    r.layout_assumptions.push(format!(
        "chamfer at {at}: assume the zero bytes before {} of its chamfered edges, in runs of {min} \
         to {max} bytes, are the zero bytes that the record before each edge leaves, and that each \
         edge follows them",
        runs.len()
    ));
}

/// The flag byte of the edge lead of `len` bytes at the read position: the byte before `0a 01`.
fn lead_flag(r: &Reader<'_>, len: usize) -> Option<u8> {
    let tail = r.p + len.checked_sub(EDGE_LEAD_TAIL.len())?;
    if tail == r.p || !r.eq(tail, &EDGE_LEAD_TAIL) {
        return None;
    }
    r.byte(tail - 1).ok()
}

/// The bytes after the flag byte of a chamfered edge's lead.
const EDGE_LEAD_TAIL: [u8; 2] = [0x0a, 0x01];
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
/// The largest u32 before the four zero bytes of a chamfer's word lead.
const CHAMFER_WORD_LEAD_MAX: u32 = 4;
/// The classes that a chamfer's word lead can stand before.
const CHAMFER_WORD_LEAD_CLASSES: &[&str] = &["moCompEdge_c", "moCompFace_c", "moCompLoop_c"];
/// The bytes of the head of a chamfer's end block.
const CHAMFER_END_HEAD: usize = 26;
/// The zero bytes after a chamfer's end block, before the next object.
const CHAMFER_END_TAILS: [usize; 2] = [6, 10];
/// The most zero bytes that a chamfer writes before a chamfered edge.
const CHAMFER_EDGE_ZEROS_MAX: usize = 64;

/// Whether a chamfer's surface-identity lead stands at `p`: a u32, u32 `1` and the same u32, the
/// zero run, the count of identity reps and the first rep's declaration.
fn identity_lead(r: &Reader<'_>) -> Option<u32> {
    let first = r.pu32(r.p + identity::FIRST_WORD).ok()?;
    let second = r.pu32(r.p + identity::SECOND_WORD).ok()?;
    let count = r.pu32(r.p + identity::REP_COUNT).ok()?;
    let lead = r.pu32(r.p + identity::ONE).ok()? == identity::ONE_VALUE
        && first == second
        && r.zeros(
            r.p + identity::ZERO_RUN,
            identity::REP_COUNT - identity::ZERO_RUN,
        )
        && count > 0
        && super::feature::rep_declared_at(r, r.p + identity::LEN);
    lead.then_some(count)
}

/// The edge references that the counts of a chamfer's surface-identity tail list, where both counts
/// and the objects they list read. The counts are field widths, and each listed object costs at least
/// the u16 tag of its pointer, so a count that names more objects than the unread stream holds leaves
/// the tail unread before the first object is read.
fn read_identity_tail(r: &mut Reader<'_>, count: u32) -> Option<u16> {
    r.skip(identity::LEN);
    let remaining = r.len().checked_sub(r.p)?;
    let count = cadmpeg_core::decode::bounded_len(u64::from(count), 2, remaining)?;
    for _ in 0..count {
        r.ptr(None).ok()?;
    }
    let refs = r.u16().ok()?;
    for _ in 0..refs {
        r.ptr(None).ok()?;
    }
    Some(refs)
}

/// Whether a chamfer's surface-identity tail stands at `p`. A lead whose counts or references do
/// not read leaves the reader where it started, so the edge lead is read in its place.
fn identity_tail(r: &mut Reader<'_>) -> bool {
    let Some(count) = identity_lead(r) else {
        return false;
    };
    let snapshot = r.snapshot();
    let Some(refs) = read_identity_tail(r, count) else {
        r.restore(snapshot);
        return false;
    };
    r.chamfer_identity_tails.push((count, refs));
    true
}

/// `Chamfer_c`.
pub(crate) fn chamfer(r: &mut Reader<'_>) -> Res<V> {
    let mut n = feature(r, "Fillet_c")?;
    r.skip(58);
    r.ptr(Some(PMARK))?;
    let lists_at = r.p;
    lists_lead(r)?;
    let mut nulls = 0;
    while isclass(r, r.p, SUOBLIST)? {
        if let Some(V::List(entries)) = r.ptr(None)?.value() {
            let null = |entry: &&V| matches!(entry, V::Ptr(pointer) if pointer.is_null());
            nulls += entries.iter().filter(null).count();
        }
    }
    let mut selected = r.entities_from(lists_at);
    selected.extend(std::iter::repeat_n(None, nulls));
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
    if identity_tail(r) {
        while isclass(r, r.p, SUOBLIST)? {
            r.ptr(None)?;
            displays(r, &mut dims)?;
        }
    }
    let edge_at = r.p;
    let mut runs = Vec::new();
    let Some(mut pre) = edge_lead(r, &mut runs)? else {
        return Err(bad(format!("chamfer form not read (EV-12) at +{}", r.p)));
    };
    let flag = lead_flag(r, pre);
    let mut first = None;
    loop {
        r.skip(pre);
        let at = r.p;
        r.ptr(None)?;
        first.get_or_insert_with(|| r.entity_in(at..r.p));
        while r.zeros(r.p, 2) && isclass(r, r.p + 2, EF)? {
            // u16 `0` and a further chamfered edge.
            r.skip(2);
            r.ptr(None)?;
        }
        if r.zeros(r.p, 2) && isclass(r, r.p + 2, SUOBLIST)? {
            // u16 `0`, a list and display objects, then a further group of edges.
            r.skip(2);
            r.ptr(None)?;
            displays(r, &mut dims)?;
        }
        if display_group(r)? {
            // A u32, four zero bytes and display objects, then a further group of edges.
            r.skip(8);
            displays(r, &mut dims)?;
        }
        match edge_lead(r, &mut runs)? {
            Some(next) if next > 0 => pre = next,
            _ => break,
        }
    }
    note_edge_zero_runs(r, edge_at, &runs);
    let word = end(r)?;
    if let (V::Str(name), Some(flag), Some(Some(WalkedEntity::Edge(edge)))) =
        (n.get("name"), flag, first)
    {
        r.chamfers.push(WalkedChamfer {
            name: name.clone(),
            selected,
            edge,
            reference: usize::from(flag == 0),
        });
    }
    n.set("word", V::from(word));
    Ok(n)
}

/// Whether a u32 from `1` to [`CHAMFER_END_WORD_MAX`], four zero bytes and a display object stand
/// at the read position.
fn display_group(r: &Reader<'_>) -> Res<bool> {
    Ok(r.pu32(r.p)
        .is_ok_and(|word| (1..=CHAMFER_END_WORD_MAX).contains(&word))
        && r.zeros(r.p + 4, 4)
        && isclass(r, r.p + 8, DISPLAY)?)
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
    if r.eq(r.p, &[6, 0, 0, 0, 0, 0]) && isclass(r, r.p + CHAMFER_END_HEAD, DISPLAY)? {
        // The head of the end block, then the chamfer's display objects.
        r.skip(CHAMFER_END_HEAD);
        let mut dims = Vec::new();
        displays(r, &mut dims)?;
        return Ok(word);
    }
    if !r.eq(r.p, &[6, 0, 0, 0, 0, 0]) || !r.zeros(r.p + CHAMFER_END_HEAD, 14) {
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
    if let Some(zeros) = CHAMFER_END_TAILS
        .into_iter()
        .find(|&zeros| r.zeros(r.p, zeros) && objat(r, r.p + zeros))
    {
        r.skip(zeros);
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
