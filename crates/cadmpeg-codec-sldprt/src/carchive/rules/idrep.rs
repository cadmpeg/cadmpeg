//! The persistent-identity family: `moFR_c`, the `*IdRep_c` classes,
//! `moExtObject_c`, `moCStringHandle_c`.

use super::super::reader::{bad, Reader, Res, Stop, V};
use crate::layout::three_int_identity_own as three_int;

#[cfg(test)]
mod tests;

/// `moCStringHandle_c`.
pub(crate) fn cstringhandle(r: &mut Reader<'_>) -> Res<V> {
    Ok(V::Str(r.cstring()?))
}

/// The most document strings a `moExtObject_c` object writes before its gap.
const EXT_OBJECT_STRINGS: usize = 3;

/// The first `swVersion` whose `moExtObject_c` writes document strings; below it the gap
/// follows the u32 at once.
const EXT_OBJECT_DOCUMENT_VERSION: u32 = 9000;

/// `moExtObject_c`.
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
            if reader.eq(reader.p, &[0xff, 0xfe, 0xff]) {
                reader.cstring()?;
            }
        }
    }
    let at = reader.p;
    let Some(stop) = reader.find(&[0xff, 0xfe, 0xff], at, at + 64) else {
        return Err(bad("ExtObject: no configuration string"));
    };
    let x_value = stop - at;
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

/// `moFR_c`.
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

/// The u16 that opens a long reference.
const LONG_REFERENCE: u16 = 0x7fff;

/// The most words a macro-feature id rep lists.
const MACRO_FEATURE_REP_WORDS: u32 = 64;
/// The u32 words a macro-feature id rep writes after its first word when
/// that word does not count them.
const MACRO_FEATURE_REP_FIXED: usize = 2;

/// `OWN`: the id-rep classes and the own bytes after their `moFR_c`.
pub(crate) fn own(c: &str) -> Option<usize> {
    Some(match c {
        "moSimpleSurfIdRep_c"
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
        "moLPatternSurfIdRep_c"
        | "moIndirectSurfIdRep_c"
        | "moIndirectSurfIdRep2_c"
        | "moSurfaceIdRep_c"
        | "moDerivedSurfIdRep_c"
        | "moCirPatternSurfIdRep_c"
        | "moCirPatternSurfIdRep2_c"
        | "moMirPatternSurfIdRep_c" => 0,
        _ => return None,
    })
}

/// `WRAP`: id-rep classes that wrap a child, and the u32 count after it.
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
        | "moPunchSurfIdRep_c" => 1,
        "moLPatternSurfIdRep_c"
        | "moCirPatternSurfIdRep_c"
        | "moCirPatternSurfIdRep2_c"
        | "moDerivedSurfIdRep2_c"
        | "moSurfExtTrimmedEdgeIdRep_c"
        | "moPttnBodyEdgeIdRep_c"
        | "moLeftSculptEdgeIdRep_c"
        | "moRightSculptEdgeIdRep_c" => 2,
        "moMacroFeatRefSurfIdRep_c" | "moCopySurfIdRep_c" => 3,
        "moPLineInterSurfIdRep_c" => 2,
        "moIndirectSurfIdRep2_c" => 1,
        "moMirPatternSurfIdRep_c" | "moIndirectSurfIdRep_c" | "moShellSurfIdRep_c" => 0,
        _ => return None,
    })
}

/// The own bytes of a `moExtensionSurfIdRep_c` that a further hop follows.
const EXTENSION_SHORT_OWN: usize = 8;

/// The largest last tail word a copy hop writes.
const WRAP_TAIL_WORD_MAX: u32 = 0xffff;
/// The index of a copy hop's last tail word.
const COPY_TAIL_LAST: usize = 2;
/// The tail words of a copy hop that wraps a `moDerivedSurfIdRep_c`.
const DERIVED_COPY_TAIL: usize = 1;
/// The tail words of a copy hop that a line hop (`moPLineSurfIdRep_c`, `moPLineProjIdRep_c`) wraps.
const LINE_COPY_TAIL: usize = 2;

/// The id-rep rule's state.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct IdRepState {
    /// Whether the id rep the walk reads is the hop that a line hop (`moPLineSurfIdRep_c`,
    /// `moPLineProjIdRep_c`) wraps.
    pub(crate) line_kid: bool,
}

/// The rule `make(c)` builds for each id-rep class.
pub(crate) fn rep(r: &mut Reader<'_>) -> Res<V> {
    let c = r
        .last_class()
        .ok_or_else(|| bad("id rep without a class"))?;
    let line_kid = std::mem::take(&mut r.st.idrep.line_kid);
    if r.eq(r.p, &[0xff, 0xff, 1, 0])
        || (super::feature::objat(r, r.p)
            && r.pu16(r.p)? & 0x8000 != 0
            && !super::feature::isclass(r, r.p, &["moFR_c"])?)
    {
        let feature = r.obj(None)?;
        if !super::feature::isclass(r, r.p, &["moFR_c"])? {
            // No owner word: a feature object stands in place of the `moFR_c`.
            return Ok(V::map([("feature", V::from(feature))]));
        }
        // The owner written in place, then the `moFR_c`.
    } else if r.pu16(r.p)? == LONG_REFERENCE {
        r.ptr(None)?;
    } else {
        r.u16()?;
    }
    let f = r.obj(Some(&["moFR_c"]))?;
    if let Some(k) = wrap(&c) {
        let line = matches!(&*c, "moPLineSurfIdRep_c" | "moPLineProjIdRep_c");
        let copy_kid = r
            .tagged_class_at(r.p)
            .is_some_and(|kid| &**kid == "moCopySurfIdRep_c");
        let derived_kid = r
            .tagged_class_at(r.p)
            .is_some_and(|kid| &**kid == "moDerivedSurfIdRep_c");
        r.st.idrep.line_kid = line;
        let kid = r.ptr(None)?;
        r.st.idrep.line_kid = false;
        let k = if line && copy_kid {
            // A line hop that wraps a copy hop writes no tail words.
            0
        } else if line_kid && &*c == "moCopySurfIdRep_c" {
            LINE_COPY_TAIL
        } else if derived_kid && &*c == "moCopySurfIdRep_c" {
            DERIVED_COPY_TAIL
        } else {
            k
        };
        let mut tail = Vec::new();
        for i in 0..k {
            let compact = i == 1
                && matches!(&*c, "moCirPatternSurfIdRep_c" | "moCirPatternSurfIdRep2_c")
                && r.eq(r.p, &[0, 0])
                && super::feature::objat(r, r.p + std::mem::size_of::<u16>());
            if compact {
                // A circular pattern's second tail word is a u16 in front of what follows it.
                tail.push(V::from(u32::from(r.u16()?)));
                continue;
            }
            let word = r.pu32(r.p).unwrap_or(0);
            if (!super::feature::objat(r, r.p) && super::feature::objat(r, r.p + 2))
                || (i == COPY_TAIL_LAST && &*c == "moCopySurfIdRep_c" && word > WRAP_TAIL_WORD_MAX)
            {
                // A u16 and an object, or a copy hop's large last word, start what follows the hop.
                break;
            }
            if i == 0
                && (super::refs::hop_at(r, r.p)
                    || (r.zeros(r.p, 2) && super::refs::hop_at(r, r.p + 2)))
            {
                break;
            }
            if i == 0
                && r.zeros(r.p, 8)
                && !r.zeros(r.p, 12)
                && super::refs::VERSION_GAPS
                    .into_iter()
                    .any(|gap| r.zeros(r.p + 8, gap) && super::feature::isver(r, r.p + 8 + gap))
            {
                // The reference's trailer, a version gap and the version: no tail words.
                break;
            }
            if i != 0
                && ((r.zeros(r.p, 8) && super::feature::isver(r, r.p + 8))
                    || (r.zeros(r.p, 8)
                        && !(r.zeros(r.p, 12) && super::feature::isver(r, r.p + 12))
                        && super::refs::VERSION_GAPS.into_iter().any(|gap| {
                            r.zeros(r.p + 8, gap) && super::feature::isver(r, r.p + 8 + gap)
                        }))
                    || (r.zeros(r.p, 8) && super::feature::is_handle_block_version(r, r.p + 8))
                    || super::refs::hop_at(r, r.p)
                    || (r.zeros(r.p, 2) && super::refs::hop_at(r, r.p + 2)))
            {
                break;
            }
            tail.push(V::from(r.u32()?));
        }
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
        let words =
            if counted == MACRO_FEATURE_REP_FIXED || !super::refs::hop_at(r, r.p + 4 * counted) {
                MACRO_FEATURE_REP_FIXED
            } else {
                counted
            };
        let mut values = vec![V::from(n)];
        for _ in 0..words {
            values.push(V::from(r.u32()?));
        }
        return Ok(V::map([("fr", V::from(f)), ("words", V::List(values))]));
    }
    let mut n = own(&c).unwrap_or(0);
    let short_end = r.p + EXTENSION_SHORT_OWN;
    if &*c == "moExtensionSurfIdRep_c"
        && (super::refs::hop_at(r, short_end)
            || (r.zeros(short_end, 8) && super::feature::isver(r, short_end + 8))
            || super::refs::VERSION_GAPS.into_iter().any(|gap| {
                r.zeros(short_end, 8 + gap) && super::feature::isver(r, short_end + 8 + gap)
            }))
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

/// The most zero bytes before an identifier keeper's groups written in place.
pub(crate) const KEEPER_GROUPS_LEAD: usize = 4;
/// The most lists or identifiers in one of those groups.
const KEEPER_GROUP_ITEMS: u32 = 64;

/// Where an identifier keeper's groups written in place at `at` end: two groups of a u32 count
/// and that many lists (a u16 count and that many u16 identifiers), u16 `0`, a u32 count and that
/// many u32 identifiers.
pub(crate) fn keeper_groups_end(r: &Reader<'_>, at: usize) -> Option<usize> {
    let mut q = at;
    for _ in 0..2 {
        let g = r.pu32(q).ok()?;
        if !(1..=KEEPER_GROUP_ITEMS).contains(&g) {
            return None;
        }
        q += 4;
        for _ in 0..g {
            let n = r.pu16(q).ok()?;
            if !(1..=KEEPER_GROUP_ITEMS).contains(&u32::from(n)) {
                return None;
            }
            q += 2 + 2 * usize::from(n);
        }
    }
    if !r.zeros(q, 2) {
        return None;
    }
    let m = r.pu32(q + 2).ok()?;
    if !(1..=KEEPER_GROUP_ITEMS).contains(&m) {
        return None;
    }
    let end = q + 6 + 4 * usize::try_from(m).ok()?;
    (end <= r.len()).then_some(end)
}
