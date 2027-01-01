//! The sheet-metal rules: flat patterns and their per-body data, fold transform data, bends and
//! their bend line records, the edges of a multiple-edge flange, and the edge chain of a hem.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::super::reader::{bad, FixedFace, Ptr, Reader, Res, V};
use super::feature::{
    f64s, feature, framed_tail_from, isblob, isclass, list, next_object_within, objat, ptrs, u32s,
    BLOB_MARK, FRAME_REACH, PMARK,
};
use crate::layout::fold_head;

const FLAT_PATTERN_COMPONENTS_LEAD: usize = 6;

const FLAT_PATTERN_COMPONENTS: u16 = 64;

const FLAT_PATTERN_STATE_AT: usize = 14;

/// The u32 `1` that precedes a flat pattern's per-body sheet-metal data.
const FLAT_PATTERN_DATA_FLAG: usize = 4;

pub(crate) fn flatpattern(r: &mut Reader<'_>) -> Res<V> {
    let n = feature(r, "moTemplateFlatPattern_c")?;
    if r.p >= r.len() {
        return Ok(n);
    }
    if r.p
        .checked_add(FLAT_PATTERN_MARK_AT)
        .is_some_and(|at| isclass(r, at, PMARK).unwrap_or(false))
    {
        r.skip(FLAT_PATTERN_MARK_AT);
        r.ptr(Some(PMARK))?;
        let reach =
            r.p.checked_add(FLAT_PATTERN_HEAD)
                .ok_or_else(|| bad("flat pattern head reach"))?;
        let Some(at) = (r.p..reach).find(|&q| {
            q.checked_sub(r.p).is_some_and(|len| r.zeros(r.p, len))
                && r.eq(q, &[0, 0])
                && q.checked_add(2)
                    .is_some_and(|next| isclass(r, next, &["moCompFeature_c"]).unwrap_or(false))
        }) else {
            return Err(bad(
                "flat pattern: no feature component after the mark record",
            ));
        };
        r.jump(at)?;
    } else {
        r.skip(FLAT_PATTERN_HEAD);
    }
    r.expect_bytes(&[0, 0], "flat pattern null")?;
    let cf = r.ptr(Some(&["moCompFeature_c"]))?;
    if r.p
        .checked_add(17)
        .is_some_and(|at| isclass(r, at, &["moCompSheetmetalFeat_c"]).unwrap_or(false))
    {
        r.skip(17);
        r.ptr(Some(&["moCompSheetmetalFeat_c"]))?;
        let mut k = None;
        let reach =
            r.p.checked_add(200)
                .ok_or_else(|| bad("flat pattern fixed face reach"))?;
        for q in r.p..reach {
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
        if r.p
            .checked_add(FLAT_PATTERN_STATE_AT)
            .is_some_and(|at| isclass(r, at, &["featureStateData_c"]).unwrap_or(false))
        {
            // Fourteen bytes and the feature's state data in place of the 66
            // bytes.
            r.skip(FLAT_PATTERN_STATE_AT);
            r.ptr(Some(&["featureStateData_c"]))?;
        } else {
            r.skip(66);
        }
        r.ptr(Some(&["moCompFeature_c"]))?;
        let (lead, lead_4, lead_6) = if r.zeros(r.p, FLAT_PATTERN_COMPONENTS_LEAD) {
            (
                FLAT_PATTERN_COMPONENTS_LEAD,
                const { FLAT_PATTERN_COMPONENTS_LEAD + 4 },
                const { FLAT_PATTERN_COMPONENTS_LEAD + 6 },
            )
        } else {
            (0, 4, 6)
        };
        if r.p
            .checked_add(lead)
            .is_some_and(|at| r.eq(at, &[1, 0, 0, 0]))
            && r.p.checked_add(lead_4).is_some_and(|at| {
                r.pu16(at)
                    .is_ok_and(|n| (1..=FLAT_PATTERN_COMPONENTS).contains(&n))
            })
            && r.p.checked_add(lead_6).is_some_and(|at| objat(r, at))
        {
            // Zero bytes, u32 `1`, a little-endian u16 count and that many
            // components.
            r.skip(lead_4);
            let n = r.u16()?;
            ptrs(r, usize::from(n))?;
        }
        let mut body = V::None;
        if let Some(reach) = r.p.checked_add(FLAT_PATTERN_BODY_REACH) {
            if let Some(at) = (r.p..reach).find(|&q| {
                isblob(r, q).unwrap_or(false)
                    && q.checked_add(10).is_some_and(|m| r.eq(m, &BLOB_MARK))
            }) {
                r.jump(at)?;
                body = super::sketch::blob(r)?;
            }
        }
        let rest = r
            .len()
            .checked_sub(r.p)
            .ok_or_else(|| bad("flat pattern position past end"))?;
        if objat(r, r.p) {
            return Ok(V::map([("n", n), ("body", body)]));
        }
        if let Some(reach) = r.p.checked_add(FLAT_PATTERN_DATA_REACH) {
            if let Some(at) = (r.p..reach).find(|&q| per_body_data_at(r, q)) {
                r.jump(at)?;
                let data = r.ptr(Some(&["moPerBodySheetMetalDataNew_c"]))?;
                return Ok(V::map([("n", n), ("body", body), ("data", V::from(data))]));
            }
        }
        if rest > 400 && super::feature::flat_tail_block(r)? {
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
    let short = want
        .len()
        .checked_sub(FLAT_PATTERN_DATA_FLAG)
        .ok_or_else(|| bad("flat pattern short length"))?;
    let at_237 = r.p.checked_add(237);
    if at_237.is_none_or(|at| !r.eq(at, &want))
        && at_237.is_some_and(|at| r.eq(at, &want[..short]))
        && at_237
            .and_then(|at| at.checked_add(short))
            .is_some_and(|at| objat(r, at))
    {
        r.skip(
            237_usize
                .checked_add(short)
                .ok_or_else(|| bad("flat pattern skip"))?,
        );
        return Ok(V::map([("n", n), ("cf", V::from(cf))]));
    }
    if at_237.is_some_and(|at| r.eq(at, &want)) {
        r.skip(FLAT_PATTERN_BLOCK);
    } else {
        let head = want
            .len()
            .checked_sub(4)
            .ok_or_else(|| bad("flat pattern head length"))?;
        let words = (FLAT_PATTERN_WORDS_AT..FLAT_PATTERN_WORDS_REACH).find(|&off| {
            r.p.checked_add(FLAT_PATTERN_WORDS_AT).is_some_and(|start| {
                off.checked_sub(FLAT_PATTERN_WORDS_AT)
                    .is_some_and(|len| r.zeros(start, len))
            }) && r
                .p
                .checked_add(off)
                .is_some_and(|at| r.eq(at, &want[..head]))
                && r.p
                    .checked_add(off)
                    .and_then(|at| at.checked_add(want.len()))
                    .and_then(|at| at.checked_add(4))
                    .is_some_and(|at| objat(r, at))
        });
        if let Some(off) = words {
            let skip = off
                .checked_add(want.len())
                .and_then(|n| n.checked_add(4))
                .ok_or_else(|| bad("flat pattern words skip"))?;
            r.skip(skip);
            r.ptr(Some(&["moPerBodySheetMetalDataNew_c"]))?;
            return Ok(V::map([("n", n), ("cf", V::from(cf))]));
        }
        let face =
            r.p.checked_add(FLAT_PATTERN_FACE_REACH)
                .and_then(|reach| (r.p..reach).find(|&q| objat(r, q)))
                .filter(|&q| isclass(r, q, &["moCompFace_c"]).unwrap_or(false));
        if let Some(face) = face {
            // Values, the fixed face and its second face, values and the words block before the
            // per-body sheet-metal data.
            r.jump(face)?;
            let faces = fixed_faces(r, &n)?;
            let reach =
                r.p.checked_add(FLAT_PATTERN_FACE_WORDS_REACH)
                    .ok_or_else(|| bad("flat pattern face words reach"))?;
            let Some(at) = (r.p..reach).find(|&q| {
                r.eq(q, &want[..head])
                    && q.checked_add(want.len())
                        .and_then(|p| p.checked_add(4))
                        .is_some_and(|p| objat(r, p))
            }) else {
                return Err(bad(format!("flat pattern: no words block at +{}", r.p)));
            };
            if (r.p..at).any(|q| objat(r, q)) {
                return Err(bad(format!(
                    "flat pattern: object before the words block at +{}",
                    r.p
                )));
            }
            let values_len = at
                .checked_sub(r.p)
                .ok_or_else(|| bad("flat pattern values length"))?;
            let values = r.slice(r.p, values_len).to_vec();
            r.p = at
                .checked_add(want.len())
                .and_then(|p| p.checked_add(4))
                .ok_or_else(|| bad("flat pattern data offset"))?;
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
/// face that they name.
fn fixed_faces(r: &mut Reader<'_>, pattern: &V) -> Res<[Ptr; 2]> {
    let first_at = r.p;
    let first = r.ptr(Some(&["moCompFace_c"]))?;
    let named = r.entity_in(first_at..r.p);
    r.expect_bytes(&[0, 0], "flat pattern u16 0")?;
    let second_at = r.p;
    let second = r.ptr(Some(&["moCompFace_c"]))?;
    let again = r.entity_in(second_at..r.p);
    if let V::Str(name) = pattern.get("name") {
        let face = FixedFace::of(named, again.as_ref());
        r.flat_faces.push((name.clone(), face));
    }
    Ok([first, second])
}

const FLAT_PATTERN_DATA_REACH: usize = 512;

const PER_BODY_DATA_BODIES: u16 = 64;

/// Whether a `moPerBodySheetMetalDataNew_c` object with no bodies (u16 `0`
/// and two u32) stands at `at`, followed by the next object.
fn per_body_data_at(r: &Reader<'_>, at: usize) -> bool {
    if !isclass(r, at, &["moPerBodySheetMetalDataNew_c"]).unwrap_or(false)
        || r.eq(at, &[0xff, 0xff])
    {
        return false;
    }
    let body = r.tag_end(at);
    let Ok(k) = r.pu16(body) else {
        return false;
    };
    let Some(ids_end) = body
        .checked_add(2)
        .and_then(|p| {
            4_usize
                .checked_mul(usize::from(k))
                .and_then(|n| p.checked_add(n))
        })
        .and_then(|p| p.checked_add(8))
    else {
        return false;
    };
    match k {
        0 => body.checked_add(10).is_some_and(|p| objat(r, p)),
        _ if k <= PER_BODY_DATA_BODIES => {
            body.checked_add(2).is_some_and(|p| objat(r, p)) || objat(r, ids_end)
        }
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

const FOLD_XFORM_REACH: usize = 512;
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
                let at = r.p;
                let rest = r
                    .len()
                    .checked_sub(at)
                    .ok_or_else(|| bad("fold sketch xform tail length"))?;
                tail = V::Bytes(r.slice(at, rest).to_vec());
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
            r.jump(next)?;
            break;
        }
        let len = next
            .checked_sub(r.p)
            .ok_or_else(|| bad("fold sketch xform values length"))?;
        let values = r.slice(r.p, len).to_vec();
        r.jump(next)?;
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
    let Some(z) =
        (0..=FOLD_PROPERTY_TAIL).find(|&z| r.p.checked_add(z).is_some_and(|at| objat(r, at)))
    else {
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
    if !r
        .p
        .checked_add(fold_head::LEN)
        .is_some_and(|at| isclass(r, at, PMARK).unwrap_or(false))
    {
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
    let Some(record) = r.p.checked_add(fold_head::LEN) else {
        return Ok(None);
    };
    for z in (0..=FOLD_VISUAL_LEAD).step_by(2) {
        let Some(flag) = record.checked_add(z) else {
            break;
        };
        let Some(visual) = flag.checked_add(FOLD_VISUAL_WORDS) else {
            break;
        };
        if r.zeros(record, z)
            && r.eq(flag, &[1, 0, 0, 0])
            && isclass(r, visual, &["moVisualProperties_c"])?
        {
            return Ok(Some(visual));
        }
    }
    Ok(None)
}

const FOLD_UNMARKED_RECORD: usize = 64;
const FOLD_IDENTITIES: u16 = 64;

/// Whether a fold's head at the reader's position is followed by 64 bytes in place of its mark
/// record: no mark record stands there, and the identity count, its identities and the fixed face
/// (`moCompFace_c`) follow the 64 bytes.
fn unmarked_fold_at(r: &Reader<'_>) -> Res<bool> {
    let Some(record) = r.p.checked_add(fold_head::LEN) else {
        return Ok(false);
    };
    let Some(ids_at) = record.checked_add(FOLD_UNMARKED_RECORD) else {
        return Ok(false);
    };
    let Ok(count) = r.pu16(ids_at) else {
        return Ok(false);
    };
    let Some(face_at) = ids_at.checked_add(2).and_then(|p| {
        2_usize
            .checked_mul(usize::from(count))
            .and_then(|n| p.checked_add(n))
    }) else {
        return Ok(false);
    };
    Ok(!isclass(r, record, PMARK)?
        && (1..=FOLD_IDENTITIES).contains(&count)
        && isclass(r, face_at, &["moCompFace_c"])?)
}

pub(crate) fn fold_own(r: &mut Reader<'_>, unfold: bool) -> Res<V> {
    r.ptr(Some(PMARK))?;
    fold_after_mark(r, unfold)
}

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

const UNFOLD_VALUE_LEAD: usize = 96;

fn unfold_value_lead(r: &Reader<'_>) -> Option<usize> {
    (1..=UNFOLD_VALUE_LEAD).find(|&z| {
        let Some(val_at) = r.p.checked_add(z) else {
            return false;
        };
        r.zeros(r.p, z)
            && r.pf64(val_at).is_ok_and(|v| v.is_finite() && v != 0.0)
            && val_at.checked_add(8).is_some_and(|at| objat(r, at))
    })
}

pub(crate) fn foldfeatxform(r: &mut Reader<'_>) -> Res<V> {
    r.expect_zeros(8, "fold feature xform 8 zero")?;
    Ok(V::None)
}

const FLAT_PATTERN_BODY_REACH: usize = 16;

const FLAT_PATTERN_HEAD: usize = 122;

const FLAT_PATTERN_MARK_AT: usize = 58;

/// Where a flat pattern block's four u32 `4` start.
const FLAT_PATTERN_WORDS_AT: usize = 237;

const FLAT_PATTERN_FACE_REACH: usize = 64;

const FLAT_PATTERN_FACE_WORDS_REACH: usize = 512;

/// The furthest a flat pattern block's four u32 `4` start after zero bytes.
const FLAT_PATTERN_WORDS_REACH: usize = 400;

const FLAT_PATTERN_BLOCK: usize = 269;

const FLANGE_EDGE_ZERO_REACH: usize = 128;

const FLANGE_EDGE_GEOM_GAP: usize = 66;

/// `moMultiEdgeFlangeDataPerEdge_c`: a reference, the edge component, zero
/// bytes and the edge's `moLinearEdgeGeom_c`.
pub(crate) fn flangeperedge(r: &mut Reader<'_>) -> Res<V> {
    r.ptr(None)?;
    let edge_at = r.p;
    let edge = r.ptr(None)?;
    let named = edge_at..r.p;
    let z = r.zero_run(r.p, FLANGE_EDGE_ZERO_REACH);
    if z > FLANGE_EDGE_GEOM_GAP + 2 && !r.p.checked_add(z).is_some_and(|at| objat(r, at)) {
        // A null geometry pointer after the gap; the zero bytes that follow belong to the owner.
        r.skip(FLANGE_EDGE_GEOM_GAP);
        let geom = r.ptr(None)?;
        r.note_flange_edge(named);
        return Ok(V::map([("edge", V::from(edge)), ("geom", V::from(geom))]));
    }
    r.skip(z);
    let geom = r.ptr(Some(&["moLinearEdgeGeom_c"]))?;
    r.note_flange_edge(named);
    Ok(V::map([("edge", V::from(edge)), ("geom", V::from(geom))]))
}

/// The least bytes of an element of a hem edge chain: a u16 pointer.
const HEM_EDGE_LEN: usize = 2;

/// `moHemEdgeChain_c`: a u16 count, or u16 `0xffff` and a u32 count, and that many
/// `moHemEdgeChainElement_c` objects. Keeps what each element names, with `None` for an element
/// that names no edge.
pub(crate) fn hem_chain(r: &mut Reader<'_>) -> Res<V> {
    let start = r.p;
    let mut count = u32::from(r.u16()?);
    if count == u32::from(u16::MAX) {
        count = r.u32()?;
    }
    // As in every object list, the lists inside this one are no cut list's bodies.
    r.st.sk.set_body_list(false);
    let mut elements = r.list_storage(count, HEM_EDGE_LEN, "read SLDPRT hem edge chain")?;
    let mut edges = Vec::new();
    for item in &mut elements {
        let at = r.p;
        let element = r.ptr(None)?;
        edges.push(r.hem_edge(at, &element));
        *item = V::from(element);
    }
    r.hem_chains.push((start, edges));
    Ok(V::List(elements))
}

#[cfg(test)]
mod tests {
    use super::{flatpattern, hem_chain};
    use crate::carchive::reader::{Stop, WalkedEntity};
    use crate::layout::identity_reference_header::MARKER_VALUE;
    use crate::sheet_classes::HEM_EDGE_CLASS;
    use crate::test_support::carchive::{
        declaration, named_feature_object, read_with, read_with_classes, AFTER_NAMED_OBJECT,
    };
    use cadmpeg_test_support::bytes::push_fields;
    use std::collections::HashMap;
    use std::sync::Arc;

    fn tag(id: u16) -> [u8; 2] {
        (0x8000 | id).to_le_bytes()
    }

    #[test]
    fn flatpattern_counts_declarations_in_bytes_skipped_before_data() {
        let mut head = named_feature_object(false, true);
        head.truncate(head.len() - AFTER_NAMED_OBJECT.len());
        let mut bytes = head;
        bytes.extend_from_slice(&[0; 122]);
        bytes.extend_from_slice(&[0, 0]);
        let unit = |out: &mut Vec<u8>| {
            out.extend_from_slice(&tag(6));
            out.extend_from_slice(&[2, 0, 0, 0]);
            out.extend_from_slice(&[0; 39]);
        };
        bytes.extend_from_slice(&tag(2)); // moCompFeature_c
        unit(&mut bytes);
        bytes.extend_from_slice(&[0; 8]);
        bytes.extend_from_slice(&[0; 17]);
        bytes.extend_from_slice(&tag(3)); // moCompSheetmetalFeat_c
        unit(&mut bytes);
        bytes.extend_from_slice(&[0; 8]);
        bytes.extend_from_slice(&tag(4)); // moCompFace_c
        unit(&mut bytes);
        bytes.extend_from_slice(&[0, 0, 0]);
        bytes.extend_from_slice(&[0, 0]);
        bytes.extend_from_slice(&tag(4)); // moCompFace_c
        unit(&mut bytes);
        bytes.extend_from_slice(&[0, 0, 0]);
        bytes.extend_from_slice(&[0; 66]);
        bytes.extend_from_slice(&tag(2)); // moCompFeature_c
        unit(&mut bytes);
        bytes.extend_from_slice(&[0; 8]);
        // Leading non-object bytes followed by a declaration inside the skipped span
        // before moPerBodySheetMetalDataNew_c.
        bytes.extend_from_slice(&[0; 4]);
        bytes.extend(declaration("moFavoriteFolder_c"));
        bytes.extend_from_slice(&tag(5)); // moPerBodySheetMetalDataNew_c
        bytes.extend_from_slice(&0_u16.to_le_bytes());
        bytes.extend_from_slice(&[0; 8]);
        bytes.extend_from_slice(&tag(5));

        let known = HashMap::from([
            (1, Arc::from("moNodeName_c")),
            (2, Arc::from("moCompFeature_c")),
            (3, Arc::from("moCompSheetmetalFeat_c")),
            (4, Arc::from("moCompFace_c")),
            (5, Arc::from("moPerBodySheetMetalDataNew_c")),
            (6, Arc::from("moUnitComponent_c")),
        ]);
        let found = read_with_classes(&bytes, known, 7, Some(10000), |reader| {
            reader.open.push(("moTemplateFlatPattern_c".into(), 0));
            flatpattern(reader).expect("flatpattern reads");
            reader
                .known
                .clone()
                .into_map()
                .values()
                .any(|name| &**name == "moFavoriteFolder_c")
        });
        assert!(found, "skipped declaration must be recorded in known");
    }

    /// An element whose edge lies between the faces `locals` of one feature.
    fn hem_element(locals: [u32; 2]) -> Vec<u8> {
        let mut bytes = declaration(HEM_EDGE_CLASS);
        bytes.extend(declaration("moCompEdge_c"));
        bytes.extend(declaration("moUnitComponent_c"));
        push_fields(&mut bytes, "02 00 00 00 00*39 ff*16 00*20 00");
        bytes.extend(declaration("moEdgeRef_c"));
        push_fields(&mut bytes, "u32:1 u32:0 u32:2 u32:0 u32:0");
        bytes.extend(MARKER_VALUE);
        bytes.extend([0, 0]);
        for local in locals {
            bytes.extend(declaration("moFromSktEntSurfIdRep_c"));
            bytes.extend([0, 0]);
            bytes.extend(declaration("moFR_c"));
            push_fields(&mut bytes, "00 00 u32:31 u32:77");
            bytes.extend(local.to_le_bytes());
        }
        bytes.extend([0; 8]);
        bytes
    }

    fn hem_edge(locals: [u32; 2]) -> WalkedEntity {
        let lists = locals.map(|local| vec![74, 31, 77, 0, local]);
        WalkedEntity::Edge(lists.to_vec())
    }

    /// Reads the hem edge chain of `elements`, and checks that it keeps `edges`.
    fn assert_hem_chain(elements: &[Vec<u8>], edges: Vec<Option<WalkedEntity>>) {
        let count = u16::try_from(elements.len()).unwrap();
        let bytes = [count.to_le_bytes().to_vec(), elements.concat()].concat();
        read_with(&bytes, Some(17000), |reader| {
            hem_chain(reader).expect("the counted edge chain");
            assert_eq!(reader.hem_chains, [(0, edges)]);
            assert_eq!(reader.p, bytes.len());
        });
    }

    #[test]
    fn a_hem_chain_keeps_each_counted_edge() {
        assert_hem_chain(&[hem_element([3, 0])], vec![Some(hem_edge([3, 0]))]);
        assert_hem_chain(
            &[hem_element([3, 0]), hem_element([4, 0])],
            vec![Some(hem_edge([3, 0])), Some(hem_edge([4, 0]))],
        );
    }

    #[test]
    fn a_hem_chain_keeps_the_place_of_an_element_that_names_no_edge() {
        let mut empty = declaration(HEM_EDGE_CLASS);
        empty.extend([0, 0]);
        assert_hem_chain(
            &[hem_element([3, 0]), empty],
            vec![Some(hem_edge([3, 0])), None],
        );
        assert_hem_chain(
            &[hem_element([3, 0]), vec![0, 0]],
            vec![Some(hem_edge([3, 0])), None],
        );
    }

    #[test]
    fn a_hem_chain_follows_a_pointer_to_an_earlier_element() {
        // The class takes the map index 0, and its first object the index 1.
        let repeated = 1_u16.to_le_bytes().to_vec();
        assert_hem_chain(
            &[hem_element([3, 0]), repeated],
            vec![Some(hem_edge([3, 0])), Some(hem_edge([3, 0]))],
        );
    }

    #[test]
    fn a_hem_chain_reads_its_long_count() {
        let mut bytes = Vec::new();
        push_fields(&mut bytes, "u16:0xffff u32:1");
        bytes.extend(hem_element([3, 0]));
        read_with(&bytes, Some(17000), |reader| {
            hem_chain(reader).expect("the counted edge chain");
            assert_eq!(reader.hem_chains, [(0, vec![Some(hem_edge([3, 0]))])]);
            assert_eq!(reader.p, bytes.len());
        });
    }

    #[test]
    fn a_hem_chain_that_counts_more_elements_than_its_bytes_hold_is_refused() {
        read_with(&[3, 0, 0, 0], Some(17000), |reader| {
            assert!(matches!(hem_chain(reader), Err(Stop::End(2))));
            assert!(reader.hem_chains.is_empty());
        });
    }

    #[test]
    fn a_hem_chain_is_no_list_of_the_bodies_of_a_cut_list() {
        read_with(&[0, 0], Some(17000), |reader| {
            reader.st.sk.set_body_list(true);
            hem_chain(reader).expect("an empty chain");
            assert!(!reader.st.sk.body_list());
        });
    }
}
