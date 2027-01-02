//! The chamfer rule: its edges, lists, display objects and end block.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]

use super::super::reader::{bad, Reader, Res, Stop, WalkedChamfer, WalkedEntity, V};
use super::feature::dimension::{displays, DISPLAY};
use super::feature::{
    feature, isclass, lists_lead, objat, object_after_zeros, EF, FILLET_END, FILLET_END_LEAD,
    PMARK, SUOBLIST,
};
use crate::layout::chamfer_surface_identity_lead as identity;

/// The bytes before a chamfer's edge: `00 00`, a flag byte and `0a 01`; a zero byte and `0a 01`;
/// [`CHAMFER_EDGE_LEAD`], with or without a leading u16 `0`; none; or a u32 from `1` to
/// [`CHAMFER_WORD_LEAD_MAX`] and four zero bytes before an edge, face or loop.
fn chamfer_edge_lead(r: &Reader<'_>) -> Res<Option<usize>> {
    let p = r.p;
    Ok(
        if r.eq(p, &[0, 0])
            && p.checked_add(2)
                .is_some_and(|at| r.byte(at).is_ok_and(|b| b <= 1))
            && p.checked_add(3).is_some_and(|at| r.eq(at, &[0x0a, 0x01]))
            && p.checked_add(5).is_some_and(|at| objat(r, at))
        {
            Some(5)
        } else if r.eq(p, &[0, 0x0a, 0x01]) && p.checked_add(3).is_some_and(|at| objat(r, at)) {
            Some(3)
        } else if r.eq(p, &CHAMFER_EDGE_LEAD)
            && p.checked_add(CHAMFER_EDGE_LEAD.len())
                .is_some_and(|at| isclass(r, at, EF).unwrap_or(false))
        {
            Some(CHAMFER_EDGE_LEAD.len())
        } else if r.zeros(p, 2)
            && p.checked_add(2)
                .is_some_and(|at| r.eq(at, &CHAMFER_EDGE_LEAD))
            && p.checked_add(const { 2 + CHAMFER_EDGE_LEAD.len() })
                .is_some_and(|at| isclass(r, at, EF).unwrap_or(false))
        {
            Some(const { 2 + CHAMFER_EDGE_LEAD.len() })
        } else if isclass(r, p, EF)? {
            Some(0)
        } else if r
            .pu32(p)
            .is_ok_and(|word| (1..=CHAMFER_WORD_LEAD_MAX).contains(&word))
            && p.checked_add(4).is_some_and(|at| r.zeros(at, 4))
            && p.checked_add(8)
                .is_some_and(|at| isclass(r, at, CHAMFER_WORD_LEAD_CLASSES).unwrap_or(false))
        {
            Some(8)
        } else {
            None
        },
    )
}

fn zero_run_to_edge(r: &Reader<'_>) -> Res<Option<usize>> {
    for zeros in 1..=r.zero_run(r.p, CHAMFER_EDGE_ZEROS_MAX) {
        let Some(at) = r.p.checked_add(zeros) else {
            break;
        };
        if isclass(r, at, EF)? {
            return Ok(Some(zeros));
        }
    }
    Ok(None)
}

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
    let tail = r.p.checked_add(len.checked_sub(EDGE_LEAD_TAIL.len())?)?;
    if tail == r.p || !r.eq(tail, &EDGE_LEAD_TAIL) {
        return None;
    }
    r.byte(tail.checked_sub(1)?).ok()
}

const EDGE_LEAD_TAIL: [u8; 2] = [0x0a, 0x01];
/// The bytes `00 0a 00` that can stand before a chamfer's edge component.
const CHAMFER_EDGE_LEAD: [u8; 3] = [0, 0x0a, 0];
/// The zero bytes after a chamfer's last edge, before the u32 that precedes its end block.
const CHAMFER_END_ZEROS: usize = 66;
const CHAMFER_END_ZEROS_SHORT: usize = 62;
/// The zero bytes after the end block of a chamfer with the shorter zero run, before the next
/// object.
const CHAMFER_SHORT_TAIL: usize = 5;
const CHAMFER_END_WORD_MAX: u32 = 2;
/// The largest u32 before the four zero bytes of a chamfer's word lead.
const CHAMFER_WORD_LEAD_MAX: u32 = 4;
const CHAMFER_WORD_LEAD_CLASSES: &[&str] = &["moCompEdge_c", "moCompFace_c", "moCompLoop_c"];
const CHAMFER_END_HEAD: usize = 26;
const CHAMFER_END_TAILS: [usize; 2] = [6, 10];
const CHAMFER_EDGE_ZEROS_MAX: usize = 64;

/// Whether a chamfer's surface-identity lead stands at `p`: a u32, u32 `1` and the same u32, the
/// zero run, the count of identity reps and the first rep's declaration.
fn identity_lead(r: &Reader<'_>) -> Option<u32> {
    let first = r.pu32(r.p.checked_add(identity::FIRST_WORD)?).ok()?;
    let second = r.pu32(r.p.checked_add(identity::SECOND_WORD)?).ok()?;
    let count = r.pu32(r.p.checked_add(identity::REP_COUNT)?).ok()?;
    let one = r.pu32(r.p.checked_add(identity::ONE)?).ok()?;
    let zero_run = r.p.checked_add(identity::ZERO_RUN)?;
    let rep_at = r.p.checked_add(identity::LEN)?;
    let lead = one == identity::ONE_VALUE
        && first == second
        && r.zeros(zero_run, identity::REP_COUNT - identity::ZERO_RUN)
        && count > 0
        && super::feature::rep_declared_at(r, rep_at);
    lead.then_some(count)
}

/// The edge references that the counts of a chamfer's surface-identity tail list. The counts are
/// field widths, and each listed object costs at least the u16 tag of its pointer, so a count that
/// names more objects than the unread stream holds refuses the tail before the first object is read.
fn read_identity_tail(r: &mut Reader<'_>, count: u32) -> Res<u16> {
    r.skip(identity::LEN);
    let count = r
        .len()
        .checked_sub(r.p)
        .and_then(|left| cadmpeg_core::decode::bounded_len(u64::from(count), 2, left))
        .ok_or(Stop::End(r.p))?;
    for _ in 0..count {
        r.ptr(None)?;
    }
    super::feature::skip_counted_ptrs(r, u16::MAX, "chamfer identity refs")
}

fn identity_tail(r: &mut Reader<'_>) -> Res<bool> {
    let Some(count) = identity_lead(r) else {
        return Ok(false);
    };
    let refs = r.attempt(|r| read_identity_tail(r, count))?;
    if let Ok(refs) = refs {
        r.chamfer_identity_tails.push((count, refs));
    }
    Ok(refs.is_ok())
}

pub(crate) fn chamfer(r: &mut Reader<'_>) -> Res<V> {
    let mut n = feature(r, "Fillet_c")?;
    r.skip(58);
    r.ptr(Some(PMARK))?;
    let lists_at = r.p;
    lists_lead(r)?;
    let mut nulls = 0_usize;
    while isclass(r, r.p, SUOBLIST)? {
        if let Some(V::List(entries)) = r.ptr(None)?.value() {
            let null = |entry: &&V| matches!(entry, V::Ptr(pointer) if pointer.is_null());
            nulls = nulls
                .checked_add(entries.iter().filter(null).count())
                .ok_or_else(|| bad("chamfer null count"))?;
        }
    }
    let mut selected = r.entities_from(lists_at);
    for _ in 0..nulls {
        selected.push(None);
    }
    let mut dims = Vec::new();
    displays(r, &mut dims)?;
    if isclass(r, r.p, EF)? {
        r.form(|r| {
            r.ptr(None)?;
            let sub_at =
                r.p.checked_add(2)
                    .ok_or_else(|| bad("chamfer sublist offset"))?;
            Ok((r.eq(r.p, &[0, 0]) && isclass(r, sub_at, SUOBLIST)?).then_some(()))
        })?;
    }
    if r.eq(r.p, &[0, 0])
        && r.p
            .checked_add(2)
            .is_some_and(|at| isclass(r, at, SUOBLIST).unwrap_or(false))
    {
        r.skip(2);
        r.ptr(None)?;
        displays(r, &mut dims)?;
    }
    if r.eq(r.p, &[0, 0])
        && r.p
            .checked_add(2)
            .is_some_and(|at| isclass(r, at, DISPLAY).unwrap_or(false))
    {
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
        first.get_or_insert_with(|| {
            let entity = r.entity_in(at..r.p)?;
            let faces = entity.is_unlisted_edge().then(|| r.edge_faces_in(at..r.p));
            let faces = faces.flatten().map(Vec::from);
            Some(faces.map_or(entity, WalkedEntity::Edge))
        });
        while r.zeros(r.p, 2)
            && r.p
                .checked_add(2)
                .is_some_and(|at| isclass(r, at, EF).unwrap_or(false))
        {
            // u16 `0` and a further chamfered edge.
            r.skip(2);
            r.ptr(None)?;
        }
        if r.zeros(r.p, 2)
            && r.p
                .checked_add(2)
                .is_some_and(|at| isclass(r, at, SUOBLIST).unwrap_or(false))
        {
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
    match (n.get("name"), first) {
        (V::Str(name), Some(Some(WalkedEntity::Edge(edge)))) => {
            r.chamfers.push(WalkedChamfer {
                name: name.clone(),
                selected,
                edge,
                reference: flag.map(|flag| usize::from(flag == 0)),
            });
        }
        (V::Str(name), other) => {
            r.layout_assumptions.push(format!(
                "chamfer {name:?}: first edge resolved to {other:?} without full face-id lists; \
                 dropped walked record ({} selected, reference flag {flag:?})",
                selected.len()
            ));
        }
        _ => {}
    }
    n.set("word", V::from(word));
    Ok(n)
}

/// Whether a u32 from `1` to [`CHAMFER_END_WORD_MAX`], four zero bytes and a display object stand
/// at the read position.
fn display_group(r: &Reader<'_>) -> Res<bool> {
    let Some(z_at) = r.p.checked_add(4) else {
        return Ok(false);
    };
    let Some(disp_at) = r.p.checked_add(8) else {
        return Ok(false);
    };
    Ok(r.pu32(r.p)
        .is_ok_and(|word| (1..=CHAMFER_END_WORD_MAX).contains(&word))
        && r.zeros(z_at, 4)
        && isclass(r, disp_at, DISPLAY)?)
}

/// The end of a chamfer after its last edge: a zero run, a little-endian u32 from `1` to
/// [`CHAMFER_END_WORD_MAX`], and the end block or zero bytes in its place. Returns the u32.
fn end(r: &mut Reader<'_>) -> Res<u32> {
    let short = !r.zeros(r.p, CHAMFER_END_ZEROS)
        && r.zeros(r.p, CHAMFER_END_ZEROS_SHORT)
        && r.p.checked_add(CHAMFER_END_ZEROS_SHORT).is_some_and(|at| {
            r.pu32(at)
                .is_ok_and(|word| (1..=CHAMFER_END_WORD_MAX).contains(&word))
        });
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
        if let Some(next) = object_after_zeros(r, r.p, const { FILLET_END.len() - 1 }) {
            r.p = next;
            return Ok(word);
        }
    }
    let Some(end_head_at) = r.p.checked_add(CHAMFER_END_HEAD) else {
        return Err(bad(format!("chamfer end block at +{}", r.p)));
    };
    if r.eq(r.p, &FILLET_END_LEAD) && isclass(r, end_head_at, DISPLAY)? {
        r.skip(CHAMFER_END_HEAD);
        let mut dims = Vec::new();
        displays(r, &mut dims)?;
        return Ok(word);
    }
    if !r.eq(r.p, &FILLET_END_LEAD) || !r.zeros(end_head_at, 14) {
        return Err(bad(format!("chamfer end block at +{}", r.p)));
    }
    r.skip(40);
    if r.len()
        .checked_sub(r.p)
        .is_some_and(|rest| r.zeros(r.p, rest))
    {
        r.p = r.len();
        return Ok(word);
    }
    if short {
        if r.zeros(r.p, CHAMFER_SHORT_TAIL)
            && r.p
                .checked_add(CHAMFER_SHORT_TAIL)
                .is_some_and(|at| objat(r, at))
        {
            r.skip(CHAMFER_SHORT_TAIL);
            return Ok(word);
        }
        return Err(bad(format!("chamfer short end tail at +{}", r.p)));
    }
    if let Some(zeros) = CHAMFER_END_TAILS
        .into_iter()
        .find(|&zeros| r.zeros(r.p, zeros) && r.p.checked_add(zeros).is_some_and(|at| objat(r, at)))
    {
        r.skip(zeros);
        return Ok(word);
    }
    r.expect_bytes(&[1, 0, 0, 0, 0, 1], "chamfer 1 0 1")?;
    if r.zeros(r.p, 4) && r.p.checked_add(4).is_some_and(|at| objat(r, at)) {
        r.skip(4);
    }
    Ok(word)
}

#[cfg(test)]
mod tests;
