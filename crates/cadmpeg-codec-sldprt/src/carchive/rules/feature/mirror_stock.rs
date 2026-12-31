//! The mirrored part feature (`moMirrorStock_c`).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::super::super::reader::{bad, Reader, Res, V};
use super::{
    bodyhead, f64s, feature, framed_tail, hd_x_is_1, isblob, isclass, len_v, list, u32s, units,
    PATTERN_INSTANCE_LIMIT, PMARK,
};

const MIRROR_STOCK_IDS: usize = 56;
const MIRROR_STOCK_ID_COUNT_AT: usize = 28;
const MIRROR_STOCK_ID_HEAD: usize = MIRROR_STOCK_ID_COUNT_AT + 4;
const MIRROR_STOCK_IDS_TAIL: usize = 20;
const MIRROR_STOCK_ID_COUNT: usize = 16;

/// The bytes between a mirror stock's scale and its identifier pairs: 28 bytes, a u32 count,
/// that many u32 identifiers and twenty zero bytes; 56 bytes when the count does not hold.
pub(super) fn mirror_stock_ids_len(r: &Reader<'_>) -> Res<usize> {
    let count_at =
        r.p.checked_add(MIRROR_STOCK_ID_COUNT_AT)
            .ok_or_else(|| bad("mirror stock identifier count"))?;
    let count =
        usize::try_from(r.pu32(count_at)?).map_err(|_| bad("mirror stock identifier count"))?;
    if !(1..=MIRROR_STOCK_ID_COUNT).contains(&count) {
        return Ok(MIRROR_STOCK_IDS);
    }
    let ids_len = count
        .checked_mul(4)
        .ok_or_else(|| bad("mirror stock identifier count"))?;
    let tail_rel = MIRROR_STOCK_ID_HEAD
        .checked_add(ids_len)
        .ok_or_else(|| bad("mirror stock identifier count"))?;
    let len = tail_rel
        .checked_add(MIRROR_STOCK_IDS_TAIL)
        .ok_or_else(|| bad("mirror stock identifier count"))?;
    let tail_at =
        r.p.checked_add(tail_rel)
            .ok_or_else(|| bad("mirror stock identifier count"))?;
    Ok(if r.zeros(tail_at, MIRROR_STOCK_IDS_TAIL) {
        len
    } else {
        MIRROR_STOCK_IDS
    })
}

/// The zero bytes before a mirror stock's references to its source features.
const MIRROR_STOCK_REFS_LEAD: usize = 6;
const MIRROR_STOCK_REFS_CLASS_AT: usize = MIRROR_STOCK_REFS_LEAD + 2;
const MIRROR_STOCK_ZEROS: usize = 36;
const MIRROR_STOCK_LINK_AT: usize = 26;
const MIRROR_STOCK_ZEROS_TAIL: usize = MIRROR_STOCK_ZEROS - MIRROR_STOCK_LINK_AT - 1;

/// `moMirrorStock_c`: the feature, its body head and mark record, sixteen
/// zero bytes, the source body, u16, a reference and the source document,
/// u32 `0`, the configuration name, eight zero bytes, a flag word, 36 zero
/// bytes, the transform (rotation, u32 `1`, an identifier, translation and
/// scale), 56 bytes, counted identifier pairs, u32 `0` and the mirror plane;
/// a block framed by the next named object follows.
pub(crate) fn mirrorstock(r: &mut Reader<'_>) -> Res<V> {
    let mut n = feature(r, "moMirrorStock_c")?;
    if r.p == r.len() {
        return Ok(n);
    }
    let hd = bodyhead(r, "moMirrorStock_c")?;
    if hd_x_is_1(&hd) {
        units(r)?;
    }
    r.ptr(Some(PMARK))?;
    r.expect_zeros(16, "mirror stock 16 zero")?;
    let body = r.ptr(Some(&["moBodyRef_w"]))?;
    r.u16()?;
    r.ptr(None)?;
    let mut bodies = 0_usize;
    while isblob(r, r.p)? {
        // A further source body: a compressed body, then a u16 and a pointer as after the first.
        super::super::sketch::blob(r)?;
        r.u16()?;
        r.ptr(None)?;
        bodies = bodies
            .checked_add(1)
            .ok_or_else(|| bad("mirror stock body count"))?;
    }
    let source = r.ptr(Some(&["moExtObject_c"]))?;
    r.expect_zeros(4, "mirror stock u32 0")?;
    let config = r.cstring()?;
    if r.zeros(r.p, MIRROR_STOCK_REFS_LEAD)
        && match r.p.checked_add(MIRROR_STOCK_REFS_CLASS_AT) {
            Some(at) => isclass(r, at, &["moDerivedFeatRef_w"])?,
            None => false,
        }
    {
        // Six zero bytes, a u16 count and that many references to the source part's
        // features, then the block's values and objects up to the next named feature.
        r.skip(MIRROR_STOCK_REFS_LEAD);
        let count = r.u16()?;
        let mut refs = Vec::new();
        for _ in 0..count {
            refs.push(V::from(r.ptr(Some(&["moDerivedFeatRef_w"]))?));
        }
        let mut parts = Vec::new();
        framed_tail(r, &mut parts, "mirror stock: no next object")?;
        n.set("body", V::from(body));
        n.set("source", V::from(source));
        n.set("config", V::from(config));
        n.set("references", V::List(refs));
        n.set("parts", V::from(parts));
        return Ok(n);
    }
    r.expect_zeros(8, "mirror stock 8 zero")?;
    let flags = r.u32()?;
    r.expect_zeros(MIRROR_STOCK_LINK_AT, "mirror stock 36 zero")?;
    let link = r.u8()?;
    if link > 1 {
        return Err(bad(format!("mirror stock link byte {link}")));
    }
    r.expect_zeros(MIRROR_STOCK_ZEROS_TAIL, "mirror stock 36 zero")?;
    let rotation = f64s(r, 9)?;
    r.expect_bytes(&[1, 0, 0, 0], "mirror stock u32 1")?;
    let id = r.u32()?;
    let translation = f64s(r, 3)?;
    if r.f64()? != 1.0 {
        return Err(bad("mirror stock scale"));
    }
    r.skip(mirror_stock_ids_len(r)?);
    let pairs = r.u32()?;
    if pairs > PATTERN_INSTANCE_LIMIT {
        return Err(bad("mirror stock pair count"));
    }
    let id_count = pairs
        .checked_mul(2)
        .ok_or_else(|| bad("mirror stock pair count"))?;
    let ids = u32s(r, id_count)?;
    r.expect_zeros(4, "mirror stock pairs u32 0")?;
    let plane = super::super::with_flag(
        r,
        |st| st.sk.mirror(),
        |st, v| st.sk.set_mirror(v),
        true,
        |r| r.ptr(None),
    )?;
    let mut parts = Vec::new();
    framed_tail(r, &mut parts, "mirror stock: no next object")?;
    n.set("body", V::from(body));
    n.set("source", V::from(source));
    n.set("config", V::from(config));
    n.set("flags", V::from(flags));
    n.set("link", V::from(link));
    n.set("bodies", len_v(bodies)?);
    n.set("rotation", list(rotation));
    n.set("id", V::from(id));
    n.set("translation", list(translation));
    n.set("pairs", list(ids));
    n.set("plane", V::from(plane));
    n.set("parts", V::from(parts));
    Ok(n)
}
