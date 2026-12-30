//! The persistent-identity family: `moFR_c`, the `*IdRep_c` classes,
//! `moExtObject_c`, `moCStringHandle_c`.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::super::reader::{bad, Reader, Res, Stop, V};
use crate::framed_string::MARKER as STRING_MARKER;
use crate::layout::three_int_identity_own as three_int;
use crate::word::LONG_TAG_WORD;

pub(crate) fn cstringhandle(r: &mut Reader<'_>) -> Res<V> {
    let text = r.cstring()?;
    r.note_string(&text);
    Ok(V::Str(text))
}

const EXT_OBJECT_STRINGS: usize = 3;

/// The first `swVersion` whose `moExtObject_c` writes document strings; below it the gap
/// follows the u32 at once.
const EXT_OBJECT_DOCUMENT_VERSION: u32 = 9000;

pub(crate) fn extobject(reader: &mut Reader<'_>) -> Res<V> {
    let path = reader.ptr(None)?;
    let name = reader.ptr(None)?;
    if reader.u16()? != 2 {
        return Err(bad("ExtObject version"));
    }
    reader.u8()?;
    reader.u32()?;
    if super::feature::ver_or(reader, 99999) >= EXT_OBJECT_DOCUMENT_VERSION {
        // One to three document strings: a string stands only where its marker does.
        reader.cstring()?;
        for _ in 1..EXT_OBJECT_STRINGS {
            if reader.eq(reader.p, &STRING_MARKER) {
                reader.cstring()?;
            }
        }
    }
    let at = reader.p;
    let reach = at
        .checked_add(64)
        .ok_or_else(|| bad("ExtObject: offset overflow"))?;
    let Some(stop) = reader.find(&STRING_MARKER, at, reach) else {
        return Err(bad("ExtObject: no configuration string"));
    };
    let x_value = stop
        .checked_sub(at)
        .ok_or_else(|| bad("ExtObject: offset"))?;
    reader.p = stop;
    let value = super::feature::ver_or(reader, 0);
    let cfg = reader.cstring()?;
    reader.skip(if value >= 17000 { 16 } else { 12 });
    Ok(V::map([
        ("path", V::from(path)),
        ("name", V::from(name)),
        (
            "X",
            V::Int(i64::try_from(x_value).map_err(|_| bad("offset exceeds i64"))?),
        ),
        ("cfg", V::from(cfg)),
    ]))
}

pub(crate) fn fr(r: &mut Reader<'_>) -> Res<V> {
    let prod = r.ptr(None)?;
    let fid = r.u32()?;
    let ts = r.u32()?;
    r.note_fr(fid, ts);
    Ok(V::map([
        ("prod", V::from(prod)),
        ("fid", V::from(fid)),
        ("ts", V::from(ts)),
    ]))
}

const MACRO_FEATURE_REP_WORDS: u32 = 64;
const MACRO_FEATURE_REP_FIXED: usize = 2;

fn own(c: &str) -> Option<usize> {
    Some(match c {
        "moSimpleSurfIdRep_c"
        | "moDraftSurfIdRep_c"
        | "moFromSktEntSurfIdRep_c"
        | "moFromSktTopSurfIdRep_c"
        | "moFilletSurfIdRep_c"
        | "moThinOffsetSurfIdRep_c"
        | "moWireEdgeIdRep_c"
        | "moSimpleEdgeIdRep_c"
        | "moEndEdgeIdRep_c"
        | "moBottomEdgeIdRep_c"
        | "moTopEdgeIdRep_c"
        | "moStartEdgeIdRep_c"
        | "moSegmEdgeIdRep_c"
        | "moSimpleCoreSurfIdRep_c"
        | "moSimpleCavitySurfIdRep_c"
        | "moFaceBlendSurfIdRep_c" => 4,
        "moMoldPartingGeomSurfIdRep_c"
        | "moMoldPartingGeomEdgeIdRep_c"
        | "moMoldPartingGeomStartEdgeIdRep_c"
        | "moMoldPartingGeomEndEdgeIdRep_c" => 8,
        "moCornerRelief3IntSurfIdRep_c"
        | "moFromSktEnt3IntSurfIdRep_c"
        | "moEndFace3IntSurfIdRep_c"
        | "moSideFace3IntSurfIdRep_c"
        | "moPenetratedFace3IntSurfIdRep_c" => three_int::LEN,
        "moExtensionSurfIdRep_c" | "moMacroFeatEdgeIdRep_c" => 12,
        "moEndFaceSurfIdRep_c"
        | "moFormFeatureSurfIdRep_c"
        | "moThinClosingSurfIdRep_c"
        | "moUnBendSurfIdRep_c"
        | "moBendEndSurfIdRep_c"
        | "moRadiateSurfIdRep_c"
        | "moSegmLeftTrimEdgeIdRep_c"
        | "moSegmRightTrimEdgeIdRep_c"
        | "moSweepSideSurfIdRep_c"
        | "moRadiateEdgeIdRep_c"
        | "moWzdHoleSurfIdRep_c"
        | "moTrimWireExtEdgeIdRep_c"
        | "moNetSideSurfIdRep_c" => 8,
        "moSurfaceIdRep_c" => 0,
        _ => return None,
    })
}

fn wrap(c: &str) -> Option<usize> {
    Some(match c {
        "moDerivedSurfIdRep_c"
        | "moDerivedEdgeIdRep_c"
        | "moLeftTrimEdgeIdRep_c"
        | "moRightTrimEdgeIdRep_c"
        | "moTrimExtEdgeIdRep_c"
        | "moSurfExtNeighborIdRep_c"
        | "moMoldPartingLineSurfIdRep_c"
        | "moPLineProjIdRep_c"
        | "moPLineSurfIdRep_c"
        | "moPunchSurfIdRep_c"
        | "moMirPatternSurfIdRep2_c"
        | "moCopySurfIdRep_c" => 1,
        "moLPatternSurfIdRep_c"
        | "moCirPatternSurfIdRep_c"
        | "moCirPatternSurfIdRep2_c"
        | "moDerivedSurfIdRep2_c"
        | "moSurfExtTrimmedEdgeIdRep_c"
        | "moPttnBodyEdgeIdRep_c"
        | "moLeftSculptEdgeIdRep_c"
        | "moRightSculptEdgeIdRep_c" => 2,
        "moMacroFeatRefSurfIdRep_c" => 3,
        "moPLineInterSurfIdRep_c" => 2,
        "moIndirectSurfIdRep2_c" => 1,
        "moMirPatternSurfIdRep_c" | "moIndirectSurfIdRep_c" | "moShellSurfIdRep_c" => 0,
        _ => return None,
    })
}

const EXTENSION_SHORT_OWN: usize = 8;

pub(crate) fn rep(r: &mut Reader<'_>) -> Res<V> {
    let c = r
        .last_class()
        .ok_or_else(|| bad("id rep without a class"))?;
    if r.eq(r.p, &[0xff, 0xff, 1, 0])
        || (super::feature::objat(r, r.p) && !super::feature::isclass(r, r.p, &["moFR_c"])?)
    {
        let feature = r.obj(None)?;
        if !super::feature::isclass(r, r.p, &["moFR_c"])? {
            // No owner word: a feature object stands in place of the `moFR_c`.
            return Ok(V::map([("feature", V::from(feature))]));
        }
        // The owner written in place, then the `moFR_c`.
    } else if r.pu16(r.p)? == LONG_TAG_WORD {
        r.ptr(None)?;
    } else {
        r.u16()?;
    }
    let f = r.obj(Some(&["moFR_c"]))?;
    if let Some(k) = wrap(&c) {
        let outer = r.hop_marks();
        let kid = r.ptr(None)?;
        let mut tail = Vec::new();
        for i in 0..k {
            let compact = i == 1
                && matches!(&*c, "moCirPatternSurfIdRep_c" | "moCirPatternSurfIdRep2_c")
                && r.eq(r.p, &[0, 0])
                && r.p
                    .checked_add(std::mem::size_of::<u16>())
                    .is_some_and(|p| super::feature::objat(r, p));
            if compact {
                // A circular pattern's second tail word is a u16 in front of what follows it.
                tail.push(V::from(u32::from(r.u16()?)));
                continue;
            }
            if !super::feature::objat(r, r.p)
                && r.p
                    .checked_add(2)
                    .is_some_and(|p| super::feature::objat(r, p))
            {
                // A u16 and an object start what follows the hop.
                break;
            }
            if i == 0
                && (super::refs::hop_at(r, r.p)
                    || (r.zeros(r.p, 2)
                        && r.p
                            .checked_add(2)
                            .is_some_and(|p| super::refs::hop_at(r, p))))
            {
                break;
            }
            if i == 0
                && r.zeros(r.p, 8)
                && !r.zeros(r.p, 12)
                && r.p.checked_add(8).is_some_and(|tail| {
                    super::refs::VERSION_GAPS.into_iter().any(|gap| {
                        tail.checked_add(gap)
                            .is_some_and(|v| r.zeros(tail, gap) && super::feature::isver(r, v))
                    })
                })
            {
                // The reference's trailer, a version gap and the version: no tail words.
                break;
            }
            if i != 0
                && ((r.zeros(r.p, 8)
                    && r.p
                        .checked_add(8)
                        .is_some_and(|v| super::feature::isver(r, v)))
                    || (r.zeros(r.p, 8)
                        && !(r.zeros(r.p, 12)
                            && r.p
                                .checked_add(12)
                                .is_some_and(|v| super::feature::isver(r, v)))
                        && r.p.checked_add(8).is_some_and(|tail| {
                            super::refs::VERSION_GAPS.into_iter().any(|gap| {
                                tail.checked_add(gap).is_some_and(|v| {
                                    r.zeros(tail, gap) && super::feature::isver(r, v)
                                })
                            })
                        }))
                    || super::refs::hop_at(r, r.p)
                    || (r.zeros(r.p, 2)
                        && r.p
                            .checked_add(2)
                            .is_some_and(|p| super::refs::hop_at(r, p))))
            {
                break;
            }
            tail.push(V::from(r.u32()?));
        }
        let ids = r.fr_ids_of(&f);
        r.note_wrapping_id_rep(&c, ids, outer, &tail);
        return Ok(V::map([
            ("fr", V::from(f)),
            ("kid", V::from(kid)),
            ("tail", V::List(tail)),
        ]));
    }
    if &*c == "moMacroFeatSurfIdRep_c" {
        let n = r.u32()?;
        if n > MACRO_FEATURE_REP_WORDS {
            return Err(bad("macro feature id rep count"));
        }
        let counted = usize::try_from(n).map_err(|_| bad("macro feature id rep count"))?;
        let words = if r
            .p
            .checked_add(4 * MACRO_FEATURE_REP_FIXED)
            .is_some_and(|p| super::refs::hop_at(r, p))
            || 4_usize
                .checked_mul(counted)
                .and_then(|n| r.p.checked_add(n))
                .is_none_or(|p| !super::refs::hop_at(r, p))
        {
            MACRO_FEATURE_REP_FIXED
        } else {
            counted
        };
        let mut values = vec![V::from(n)];
        let from = r.p;
        for _ in 0..words {
            values.push(V::from(r.u32()?));
        }
        let own_len =
            r.p.checked_sub(from)
                .ok_or_else(|| bad("macro feature id rep length"))?;
        let own = r.slice(from, own_len).to_vec();
        if let Some((fid, ts)) = r.fr_ids_of(&f) {
            r.note_id_rep(&c, fid, ts, own);
        }
        return Ok(V::map([("fr", V::from(f)), ("words", V::List(values))]));
    }
    let mut n = own(&c).unwrap_or(0);
    if &*c == "moExtensionSurfIdRep_c"
        && r.p
            .checked_add(EXTENSION_SHORT_OWN)
            .is_some_and(|short_end| {
                super::refs::hop_at(r, short_end)
                    || (r.zeros(short_end, 8)
                        && short_end
                            .checked_add(8)
                            .is_some_and(|v| super::feature::isver(r, v)))
                    || super::refs::VERSION_GAPS.into_iter().any(|gap| {
                        gap.checked_add(8)
                            .and_then(|off| short_end.checked_add(off).map(|v| (off, v)))
                            .is_some_and(|(off, v)| {
                                r.zeros(short_end, off) && super::feature::isver(r, v)
                            })
                    })
            })
    {
        // Eight own bytes when the next hop, or the reference's trailer (and a version gap) and
        // version, follows them.
        n = EXTENSION_SHORT_OWN;
    }
    let own_bytes = r.slice(r.p, n);
    if own_bytes.len() != n {
        return Err(Stop::End(r.p));
    }
    let own_bytes = own_bytes.to_vec();
    r.skip(n);
    if let Some((fid, ts)) = r.fr_ids_of(&f) {
        r.note_id_rep(&c, fid, ts, own_bytes.clone());
    }
    Ok(V::map([("fr", V::from(f)), ("own", V::Bytes(own_bytes))]))
}

pub(crate) const KEEPER_GROUPS_LEAD: usize = 4;
const KEEPER_GROUP_ITEMS: u32 = 64;

/// Where an identifier keeper's groups written in place at `at` end: two groups of a u32 count
/// Walks the two groups of counted u16 identifier lists at `at`, returning the offset after them.
pub(crate) fn walk_keeper_groups(
    r: &Reader<'_>,
    mut q: usize,
    counts: std::ops::RangeInclusive<u32>,
    items: std::ops::RangeInclusive<u32>,
    mut list: impl FnMut(usize, std::ops::Range<usize>),
) -> Option<usize> {
    for group in 0..2 {
        let g = r.pu32(q).ok()?;
        if !counts.contains(&g) {
            return None;
        }
        q = q.checked_add(4)?;
        for _ in 0..g {
            let n = r.pu16(q).ok()?;
            if !items.contains(&u32::from(n)) {
                return None;
            }
            let start = q.checked_add(2)?;
            let end = start.checked_add(2_usize.checked_mul(usize::from(n))?)?;
            if end > r.len() {
                return None;
            }
            list(group, start..end);
            q = end;
        }
    }
    Some(q)
}

/// and that many lists (a u16 count and that many u16 identifiers), u16 `0`, a u32 count and that
/// many u32 identifiers.
pub(crate) fn keeper_groups_end(r: &Reader<'_>, at: usize) -> Option<usize> {
    let range = 1..=KEEPER_GROUP_ITEMS;
    let q = walk_keeper_groups(r, at, range.clone(), range, |_, _| {})?;
    if !r.zeros(q, 2) {
        return None;
    }
    let m = r.pu32(q.checked_add(2)?).ok()?;
    if !(1..=KEEPER_GROUP_ITEMS).contains(&m) {
        return None;
    }
    let end = q
        .checked_add(6)?
        .checked_add(4_usize.checked_mul(usize::try_from(m).ok()?)?)?;
    (end <= r.len()).then_some(end)
}
