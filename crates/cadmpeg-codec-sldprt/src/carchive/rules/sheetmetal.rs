//! The sheet-metal rules: flat patterns and their per-body data, fold transform data, bends and
//! their bend line records, and the edges of a multiple-edge flange.

use super::super::reader::{bad, Ptr, Reader, Res, WalkedEntity, V};
use super::feature::{
    f64s, feature, framed_tail_from, isblob, isclass, list, next_object_within, objat, ptrs, u32s,
    BLOB_MARK, FRAME_REACH, PMARK,
};
use crate::layout::fold_head;

/// The zero bytes before a flat pattern's component list after its feature component.
const FLAT_PATTERN_COMPONENTS_LEAD: usize = 6;

/// The most components a flat pattern lists after its feature component.
const FLAT_PATTERN_COMPONENTS: u16 = 64;

/// The bytes between a flat pattern's fixed face and its feature state
/// data.
const FLAT_PATTERN_STATE_AT: usize = 14;

/// The u32 `1` that precedes a flat pattern's per-body sheet-metal data.
const FLAT_PATTERN_DATA_FLAG: usize = 4;

/// `moTemplateFlatPattern_c`, `moFlatPattern_c`.
pub(crate) fn flatpattern(r: &mut Reader<'_>) -> Res<V> {
    let n = feature(r, "moTemplateFlatPattern_c")?;
    if r.p >= r.len() {
        // The flat pattern's children reach the stream's end.
        return Ok(n);
    }
    if isclass(r, r.p + FLAT_PATTERN_MARK_AT, PMARK)? {
        r.skip(FLAT_PATTERN_MARK_AT);
        r.ptr(Some(PMARK))?;
        let Some(at) = (r.p..r.p + FLAT_PATTERN_HEAD).find(|&q| {
            r.zeros(r.p, q - r.p)
                && r.eq(q, &[0, 0])
                && isclass(r, q + 2, &["moCompFeature_c"]).unwrap_or(false)
        }) else {
            return Err(bad(
                "flat pattern: no feature component after the mark record",
            ));
        };
        r.p = at;
    } else {
        r.skip(FLAT_PATTERN_HEAD);
    }
    r.expect_bytes(&[0, 0], "flat pattern null")?;
    let cf = r.ptr(Some(&["moCompFeature_c"]))?;
    if isclass(r, r.p + 17, &["moCompSheetmetalFeat_c"])? {
        r.skip(17);
        r.ptr(Some(&["moCompSheetmetalFeat_c"]))?;
        let mut k = None;
        for q in r.p..r.p + 200 {
            if isclass(r, q, &["moCompFace_c"])? {
                k = Some(q);
                break;
            }
        }
        let Some(k) = k else {
            return Err(bad("flat pattern: no fixed face"));
        };
        r.jump(k)?;
        fixed_faces(r, &n)?;
        if isclass(r, r.p + FLAT_PATTERN_STATE_AT, &["featureStateData_c"])? {
            // Fourteen bytes and the feature's state data in place of the 66
            // bytes.
            r.skip(FLAT_PATTERN_STATE_AT);
            r.ptr(Some(&["featureStateData_c"]))?;
        } else {
            r.skip(66);
        }
        r.ptr(Some(&["moCompFeature_c"]))?;
        let lead = if r.zeros(r.p, FLAT_PATTERN_COMPONENTS_LEAD) {
            FLAT_PATTERN_COMPONENTS_LEAD
        } else {
            0
        };
        if r.eq(r.p + lead, &[1, 0, 0, 0])
            && r.pu16(r.p + lead + 4)
                .is_ok_and(|n| (1..=FLAT_PATTERN_COMPONENTS).contains(&n))
            && objat(r, r.p + lead + 6)
        {
            // Zero bytes, u32 `1`, a little-endian u16 count and that many
            // components.
            r.skip(lead + 4);
            let n = r.u16()?;
            ptrs(r, usize::from(n))?;
        }
        let mut body = V::None;
        if let Some(at) = (r.p..r.p + FLAT_PATTERN_BODY_REACH)
            .find(|&q| isblob(r, q).unwrap_or(false) && r.eq(q + 10, &BLOB_MARK))
        {
            r.p = at;
            body = super::sketch::blob(r)?;
        }
        let rest = r
            .len()
            .checked_sub(r.p)
            .ok_or_else(|| bad("flat pattern position past end"))?;
        if objat(r, r.p) {
            return Ok(V::map([("n", n), ("body", body)]));
        }
        if let Some(at) = (r.p..r.p + FLAT_PATTERN_DATA_REACH).find(|&q| per_body_data_at(r, q)) {
            // The flat pattern's block values, then its per-body sheet-metal
            // data before the next object.
            r.p = at;
            let data = r.ptr(Some(&["moPerBodySheetMetalDataNew_c"]))?;
            return Ok(V::map([("n", n), ("body", body), ("data", V::from(data))]));
        }
        if rest > 400 && super::feature::flat_tail_block(r)? {
            // Objects follow: the flat pattern of a sheet-metal body that is not the last one.
            return Ok(V::map([("n", n)]));
        }
        if rest > 400 {
            let mut parts = Vec::new();
            framed_tail_from(
                r,
                &mut parts,
                "flat pattern: no next object",
                &["moPerBodySheetMetalDataNew_c"],
                FRAME_REACH,
            )?;
            return Ok(V::map([
                ("n", n),
                ("body", body),
                ("parts", V::from(parts)),
            ]));
        }
        r.p = r.len();
        return Ok(V::map([("n", n)]));
    }
    let mut want = Vec::new();
    for v in [4_u32, 4, 4, 4] {
        want.extend_from_slice(&v.to_le_bytes());
    }
    want.extend_from_slice(&[0xff; 4]);
    want.extend_from_slice(&[0, 0, 0, 0, 1, 0, 0, 0]);
    let short = want.len() - FLAT_PATTERN_DATA_FLAG;
    if !r.eq(r.p + 237, &want) && r.eq(r.p + 237, &want[..short]) && objat(r, r.p + 237 + short) {
        r.skip(237 + short);
        return Ok(V::map([("n", n), ("cf", V::from(cf))]));
    }
    if r.eq(r.p + 237, &want) {
        r.skip(FLAT_PATTERN_BLOCK);
    } else {
        let head = want.len() - 4;
        let words = (FLAT_PATTERN_WORDS_AT..FLAT_PATTERN_WORDS_REACH).find(|&off| {
            r.zeros(r.p + FLAT_PATTERN_WORDS_AT, off - FLAT_PATTERN_WORDS_AT)
                && r.eq(r.p + off, &want[..head])
                && objat(r, r.p + off + want.len() + 4)
        });
        if let Some(off) = words {
            r.skip(off + want.len() + 4);
            r.ptr(Some(&["moPerBodySheetMetalDataNew_c"]))?;
            return Ok(V::map([("n", n), ("cf", V::from(cf))]));
        }
        let face = (r.p..r.p + FLAT_PATTERN_FACE_REACH)
            .find(|&q| objat(r, q))
            .filter(|&q| isclass(r, q, &["moCompFace_c"]).unwrap_or(false));
        if let Some(face) = face {
            // Values, the fixed face and its second face, values and the words block before the
            // per-body sheet-metal data.
            r.p = face;
            let faces = fixed_faces(r, &n)?;
            let Some(at) = (r.p..r.p + FLAT_PATTERN_FACE_WORDS_REACH)
                .find(|&q| r.eq(q, &want[..head]) && objat(r, q + want.len() + 4))
            else {
                return Err(bad(format!("flat pattern: no words block at +{}", r.p)));
            };
            if (r.p..at).any(|q| objat(r, q)) {
                return Err(bad(format!(
                    "flat pattern: object before the words block at +{}",
                    r.p
                )));
            }
            let values = r.slice(r.p, at - r.p).to_vec();
            r.p = at + want.len() + 4;
            let data = r.ptr(Some(&["moPerBodySheetMetalDataNew_c"]))?;
            return Ok(V::map([
                ("n", n),
                ("cf", V::from(cf)),
                ("faces", V::List(faces.map(V::from).into())),
                ("values", V::Bytes(values)),
                ("data", V::from(data)),
            ]));
        }
        let end = super::feature::template_flat_block_end(r)?;
        r.jump(end)?;
    }
    r.ptr(Some(&["moPerBodySheetMetalDataNew_c"]))?;
    Ok(V::map([("n", n), ("cf", V::from(cf))]))
}

/// Reads the two fixed faces of the flat pattern `pattern`, u16 `0` between them, and keeps the
/// list of the one face that both name.
fn fixed_faces(r: &mut Reader<'_>, pattern: &V) -> Res<[Ptr; 2]> {
    let first_at = r.p;
    let first = r.ptr(Some(&["moCompFace_c"]))?;
    let named = r.entity_in(first_at..r.p);
    r.expect_bytes(&[0, 0], "flat pattern u16 0")?;
    let second_at = r.p;
    let second = r.ptr(Some(&["moCompFace_c"]))?;
    // The second face can refer back to the reference of the first.
    let again = r.entity_in(second_at..r.p);
    if let (V::Str(name), Some(WalkedEntity::Face(list))) = (pattern.get("name"), &named) {
        if again.is_none() || again == named {
            r.flat_faces.push((name.clone(), list.clone()));
        }
    }
    Ok([first, second])
}

/// The most bytes of a flat pattern's block values before its per-body
/// sheet-metal data.
const FLAT_PATTERN_DATA_REACH: usize = 512;

/// The most bodies a per-body sheet-metal data counts.
const PER_BODY_DATA_BODIES: u16 = 64;

/// Whether a `moPerBodySheetMetalDataNew_c` object with no bodies (u16 `0`
/// and two u32) stands at `at`, followed by the next object.
fn per_body_data_at(r: &Reader<'_>, at: usize) -> bool {
    if !isclass(r, at, &["moPerBodySheetMetalDataNew_c"]).unwrap_or(false)
        || r.eq(at, &[0xff, 0xff])
    {
        return false;
    }
    // A long class tag is `ff 7f` and a u32.
    let body = if r.eq(at, &[0xff, 0x7f]) {
        at + 6
    } else {
        at + 2
    };
    let Ok(k) = r.pu16(body) else {
        return false;
    };
    let ids_end = body + 2 + 4 * usize::from(k) + 8;
    match k {
        0 => objat(r, body + 10),
        _ if k <= PER_BODY_DATA_BODIES => objat(r, body + 2) || objat(r, ids_end),
        _ => false,
    }
}

/// `moPerBodySheetMetalDataNew_c`: a u16 count, that many u32 identifiers of the earlier bodies, the body's identifier
/// and a u32.
pub(crate) fn perbodysm(r: &mut Reader<'_>) -> Res<V> {
    let k = r.u16()?;
    let objs = u32s(r, u32::from(k))?;
    let a = r.u32()?;
    let b = r.u32()?;
    Ok(list(vec![V::from(objs), V::from(a), V::from(b)]))
}

/// How far apart the objects of a fold sketch transform's object form can stand.
const FOLD_XFORM_REACH: usize = 512;
/// The most bytes after a fold transform property data's strings before the next object.
const FOLD_PROPERTY_TAIL: usize = 16;

/// `moFoldUpDownSketchXformData_c`: sixteen zero bytes, or a little-endian u16 count, then
/// component features, values and property data up to the `moFoldUpDownFeatXformData_c`.
pub(crate) fn foldsketchxform(r: &mut Reader<'_>) -> Res<V> {
    if r.zeros(r.p, 16) {
        r.skip(16);
        return Ok(V::None);
    }
    let count = r.u16()?;
    let mut objects = Vec::new();
    let mut tail = V::None;
    loop {
        let Some(next) = next_object_within(r, r.p, FOLD_XFORM_REACH)? else {
            if !objects.is_empty()
                && r.len()
                    .checked_sub(r.p)
                    .is_some_and(|rest| rest <= FOLD_XFORM_REACH)
            {
                // The last object's values reach the stream's end.
                let at = r.p;
                tail = V::Bytes(r.slice(at, r.len() - at).to_vec());
                r.layout_assumptions.push(format!(
                    "fold sketch transform at {at}: assume its last object's values reach the \
                     stream's end"
                ));
                r.p = r.len();
                break;
            }
            return Err(bad(format!(
                "fold sketch xform: no next object at +{}",
                r.p
            )));
        };
        if isclass(r, next, &["moFoldUpDownFeatXformData_c"])? {
            r.p = next;
            break;
        }
        let values = r.slice(r.p, next - r.p).to_vec();
        r.p = next;
        objects.push(V::map([
            ("values", V::Bytes(values)),
            ("object", V::from(r.ptr(None)?)),
        ]));
    }
    Ok(V::map([
        ("count", V::from(count)),
        ("objects", V::List(objects)),
        ("tail", tail),
    ]))
}

/// `moFoldUpDownSketchXformPropertyData_c`: four little-endian u32, two Unicode `CString` values
/// (the sketch's name and an empty one) and bytes up to the next object.
pub(crate) fn foldxformproperty(r: &mut Reader<'_>) -> Res<V> {
    let words = (0..4)
        .map(|_| r.u32().map(V::from))
        .collect::<Res<Vec<_>>>()?;
    let name = r.cstring()?;
    let second = r.cstring()?;
    let Some(z) = (0..=FOLD_PROPERTY_TAIL).find(|&z| objat(r, r.p + z)) else {
        return Err(bad(format!(
            "fold transform property: no next object at +{}",
            r.p
        )));
    };
    let tail = r.slice(r.p, z).to_vec();
    r.skip(z);
    Ok(V::map([
        ("words", V::List(words)),
        ("name", V::Str(name)),
        ("second", V::Str(second)),
        ("tail", V::Bytes(tail)),
    ]))
}

/// The f64 values of an unfold's transform (a 4 by 4 matrix).
const UNFOLD_TRANSFORM_VALUES: usize = 16;

/// `moFold_c`, `moUnFold_c`: the feature, 58 bytes, a mark record, a u16-counted list of u16
/// identities, the fixed face, u16 `0`, a u32 flag and the feature component. An unfold then
/// writes a transform (sixteen f64), an edge and an f64; a fold writes u16 `0`.
pub(crate) fn fold(r: &mut Reader<'_>) -> Res<V> {
    let unfold = r.last_class().is_some_and(|c| &*c == "moUnFold_c");
    feature(r, "moFold_c")?;
    if unmarked_fold_at(r)? {
        // Sixty-four bytes in place of the mark record.
        r.skip(fold_head::LEN + FOLD_UNMARKED_RECORD);
        return fold_after_mark(r, unfold);
    }
    if let Some(visual) = fold_visual_at(r)? {
        // Zero bytes, u32 `1`, a u32 and visual properties in place of the mark record.
        r.p = visual;
        r.ptr(Some(&["moVisualProperties_c"]))?;
        return fold_after_mark(r, unfold);
    }
    if !isclass(r, r.p + fold_head::LEN, PMARK)? {
        return Err(bad("fold: no mark record after the head"));
    }
    r.skip(fold_head::LEN);
    fold_own(r, unfold)
}

/// The most zero bytes before the u32 `1` of a fold's visual properties.
const FOLD_VISUAL_LEAD: usize = 40;
/// The bytes of that u32 `1` and the u32 after it.
const FOLD_VISUAL_WORDS: usize = 8;

/// Where the `moVisualProperties_c` stands that a fold can write after its head in place of its
/// mark record: zero bytes, u32 `1` and a u32 before it.
fn fold_visual_at(r: &Reader<'_>) -> Res<Option<usize>> {
    let record = r.p + fold_head::LEN;
    for z in (0..=FOLD_VISUAL_LEAD).step_by(2) {
        let visual = record + z + FOLD_VISUAL_WORDS;
        if r.zeros(record, z)
            && r.eq(record + z, &[1, 0, 0, 0])
            && isclass(r, visual, &["moVisualProperties_c"])?
        {
            return Ok(Some(visual));
        }
    }
    Ok(None)
}

/// The bytes a fold can write in place of its mark record.
const FOLD_UNMARKED_RECORD: usize = 64;
/// The most identities a fold lists.
const FOLD_IDENTITIES: u16 = 64;

/// Whether a fold's head at the reader's position is followed by 64 bytes in place of its mark
/// record: no mark record stands there, and the identity count, its identities and the fixed face
/// (`moCompFace_c`) follow the 64 bytes.
fn unmarked_fold_at(r: &Reader<'_>) -> Res<bool> {
    let record = r.p + fold_head::LEN;
    let ids_at = record + FOLD_UNMARKED_RECORD;
    let Ok(count) = r.pu16(ids_at) else {
        return Ok(false);
    };
    Ok(!isclass(r, record, PMARK)?
        && (1..=FOLD_IDENTITIES).contains(&count)
        && isclass(r, ids_at + 2 + 2 * usize::from(count), &["moCompFace_c"])?)
}

/// A fold's own bytes from its mark record on.
pub(crate) fn fold_own(r: &mut Reader<'_>, unfold: bool) -> Res<V> {
    r.ptr(Some(PMARK))?;
    fold_after_mark(r, unfold)
}

/// A fold's own bytes after its mark record.
fn fold_after_mark(r: &mut Reader<'_>, unfold: bool) -> Res<V> {
    let count = r.u16()?;
    let mut identities = Vec::new();
    for _ in 0..count {
        identities.push(V::from(r.u16()?));
    }
    let face = r.ptr(Some(&["moCompFace_c"]))?;
    r.expect_zeros(2, "fold u16 0")?;
    let flag = r.u32()?;
    if flag > 1 {
        return Err(bad(format!("fold flag {flag}")));
    }
    let component = r.ptr(Some(&["moCompFeature_c"]))?;
    let mut out = V::map([
        ("identities", V::List(identities)),
        ("face", V::from(face)),
        ("flag", V::from(flag)),
        ("component", V::from(component)),
    ]);
    if unfold {
        out.set("transform", list(f64s(r, UNFOLD_TRANSFORM_VALUES)?));
        out.set("edge", V::from(r.ptr(Some(&["moCompEdge_c"]))?));
        if let Some(z) = unfold_value_lead(r) {
            // Zero bytes after the edge before the unfold's value.
            r.layout_assumptions.push(format!(
                "unfold value at {}: assume {z} zero bytes stand before the f64 that the next \
                 object follows",
                r.p
            ));
            r.skip(z);
        }
        out.set("value", V::from(r.f64()?));
    } else {
        r.expect_zeros(2, "fold end u16 0")?;
    }
    Ok(out)
}

/// The most zero bytes between an unfold's edge and its value.
const UNFOLD_VALUE_LEAD: usize = 96;

/// The zero bytes at the reader's position before an unfold's value: a finite nonzero f64 that
/// the next object follows at once.
fn unfold_value_lead(r: &Reader<'_>) -> Option<usize> {
    (1..=UNFOLD_VALUE_LEAD).find(|&z| {
        r.zeros(r.p, z)
            && r.pf64(r.p + z).is_ok_and(|v| v.is_finite() && v != 0.0)
            && objat(r, r.p + z + 8)
    })
}

/// `moFoldUpDownFeatXformData_c`.
pub(crate) fn foldfeatxform(r: &mut Reader<'_>) -> Res<V> {
    r.expect_zeros(8, "fold feature xform 8 zero")?;
    Ok(V::None)
}

/// The most bytes between a flat pattern's feature component and its
/// compressed body.
const FLAT_PATTERN_BODY_REACH: usize = 16;

/// The bytes between a flat pattern's feature block and its feature
/// component's null pointer.
const FLAT_PATTERN_HEAD: usize = 122;

/// Where a flat pattern's mark record stands after its feature block.
const FLAT_PATTERN_MARK_AT: usize = 58;

/// Where a flat pattern block's four u32 `4` start.
const FLAT_PATTERN_WORDS_AT: usize = 237;

/// How far after a flat pattern's feature component its fixed face can start.
const FLAT_PATTERN_FACE_REACH: usize = 64;

/// How far after a flat pattern's second face its words block can start.
const FLAT_PATTERN_FACE_WORDS_REACH: usize = 512;

/// The furthest a flat pattern block's four u32 `4` start after zero bytes.
const FLAT_PATTERN_WORDS_REACH: usize = 400;

/// The bytes of a flat pattern's block before its sheet-metal data.
const FLAT_PATTERN_BLOCK: usize = 269;

/// The most zero bytes between a flange edge's component and its geometry.
const FLANGE_EDGE_ZERO_REACH: usize = 128;

/// The zero bytes between a flange edge's component and its geometry pointer.
const FLANGE_EDGE_GEOM_GAP: usize = 66;

/// `moMultiEdgeFlangeDataPerEdge_c`: a reference, the edge component, zero
/// bytes and the edge's `moLinearEdgeGeom_c`.
pub(crate) fn flangeperedge(r: &mut Reader<'_>) -> Res<V> {
    r.ptr(None)?;
    let edge = r.ptr(None)?;
    let mut z = 0;
    while z < FLANGE_EDGE_ZERO_REACH && r.zeros(r.p + z, 1) {
        z += 1;
    }
    if z > FLANGE_EDGE_GEOM_GAP + 2 && !objat(r, r.p + z) {
        // A null geometry pointer after the gap; the zero bytes that follow belong to the owner.
        r.skip(FLANGE_EDGE_GEOM_GAP);
        let geom = r.ptr(None)?;
        return Ok(V::map([("edge", V::from(edge)), ("geom", V::from(geom))]));
    }
    r.skip(z);
    let geom = r.ptr(Some(&["moLinearEdgeGeom_c"]))?;
    Ok(V::map([("edge", V::from(edge)), ("geom", V::from(geom))]))
}

#[cfg(test)]
mod tests;
