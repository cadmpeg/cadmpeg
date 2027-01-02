//! The mirrored body feature (`moMirrorSolid_c`).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]

use super::super::super::reader::{bad, Reader, Res, WalkedMirror, V};
use super::super::{contact, with_flag};
use super::{
    at_eq, at_obj, at_zeros, bodyhead, feature, isclass, list, mirror_body_ids, mirror_faces,
    selector_with_zero_words, u32s, BODY_SELECTOR_IDS, M12345, PMARK,
};

const MIRROR_SCOPE_LEAD: usize = 24;
const MIRROR_SCOPE_TAIL: usize = 34;
/// The bytes of a mirror body's scope block: the lead, three u32 and the
/// tail.
const MIRROR_SCOPE_BLOCK: usize = MIRROR_SCOPE_LEAD + 12 + MIRROR_SCOPE_TAIL;

const MIRROR_FACE_TAIL_REACH: usize = 32;
const MIRROR_BODY_BLOCK: usize = 60;

pub(crate) fn mirrorsolid(r: &mut Reader<'_>) -> Res<V> {
    let mut n = feature(r, "moMirrorSolid_c")?;
    bodyhead(r, "moMirrorSolid_c")?;
    r.ptr(Some(PMARK))?;
    let lead = MIRROR_SCOPE_LEAD;
    if r.zeros(r.p, lead)
        && at_zeros(r, r.p, const { MIRROR_SCOPE_LEAD + 12 }, MIRROR_SCOPE_TAIL)
        && at_eq(r, r.p, MIRROR_SCOPE_BLOCK, &[0, 0, 1, 0, 0, 0, 1, 0, 0, 0])
    {
        r.skip(lead);
        n.set("scope", list(u32s(r, 3)?));
        r.skip(MIRROR_SCOPE_TAIL);
    }
    if let Some(faces) = mirror_faces::face_list(r, &[0, 0, 1, 0, 0, 0, 1, 0, 0, 0])? {
        n.set("faces", V::List(faces.into_iter().map(V::from).collect()));
    }
    let counted = r.p.checked_add(MIRROR_BODY_BLOCK).is_some_and(|p| {
        r.pu16(p)
            .is_ok_and(|n| (1..=BODY_SELECTOR_IDS).contains(&u32::from(n)))
    }) && at_obj(r, r.p, const { MIRROR_BODY_BLOCK + 2 });
    if !r.eq(r.p, &[0, 0, 1, 0, 0, 0, 1, 0, 0, 0])
        || !(at_eq(r, r.p, 34, &1.0_f64.to_le_bytes()) || counted)
    {
        return Err(bad("mirror body block"));
    }
    r.skip(MIRROR_BODY_BLOCK);
    let nb = r.u16()?;
    if u32::from(nb) > BODY_SELECTOR_IDS {
        return Err(bad("mirror body count"));
    }
    for _ in 0..nb {
        r.ptr(None)?;
        mirror_body_ids(r)?;
    }
    if r.u32()? > 1 {
        return Err(bad("mirror body flag"));
    }
    let plane_at = r.p;
    let plane = with_flag(
        r,
        |st| st.sk.mirror(),
        |st, v| st.sk.set_mirror(v),
        true,
        |r| r.ptr(None),
    )?;
    let mirror_index = if let (V::Str(name), Some(plane)) = (n.get("name"), r.entity_from(plane_at))
    {
        let idx = r.mirrors.len();
        r.mirrors.push(WalkedMirror {
            name: name.clone(),
            plane,
            stored_plane: None,
        });
        Some(idx)
    } else {
        None
    };
    if plane.obj_class() == Some("moSingleFaceRef_w")
        && !isclass(r, r.p, &["moMatrixIndexHelper_c"])?
    {
        if let Some(at) = r.p.checked_add(MIRROR_FACE_TAIL_REACH).and_then(|limit| {
            (r.p..limit).find(|&t| {
                r.zeros(t, 10)
                    && t.checked_add(10)
                        .is_some_and(|p| r.pu32(p).is_ok_and(|id| id != 0))
                    && t.checked_add(14).is_some_and(|p| r.zeros(p, 4))
                    && t.checked_add(26).is_some_and(|p| r.eq(p, &M12345[..8]))
            })
        }) {
            r.jump(at)?;
            n.set("plane tail", contact::face_selection_tail(r)?);
        }
    }
    if !isclass(r, r.p, &["moMatrixIndexHelper_c"])? {
        r.expect_zeros(4, "mirror body plane u32 0")?;
    }
    r.ptr(Some(&["moMatrixIndexHelper_c"]))?;
    // The first word is i32 `-1` or u32 `0`.
    selector_with_zero_words(r, "mirror body tail")?;
    let slots = r.u32()?;
    let mut tail = [0; 6].to_vec();
    tail.extend_from_slice(&[1, 1]);
    tail.extend_from_slice(&[0; 9]);
    let bare =
        (MIRROR_TAIL_BARE..=MIRROR_TAIL_BARE_REACH).find(|&z| r.zeros(r.p, z) && at_obj(r, r.p, z));
    let short = if bare.is_some() {
        bare
    } else {
        // A tail that ends six zero bytes after its bytes `01 01`, or right after them, with no
        // plane flag.
        [MIRROR_TAIL_SHORT, MIRROR_TAIL_FLAGS]
            .into_iter()
            .find(|&len| {
                // The first byte can be a flag byte `1`.
                (r.eq(r.p, &tail[..len]) || (r.eq(r.p, &[1]) && at_eq(r, r.p, 1, &tail[1..len])))
                    && at_obj(r, r.p, len)
            })
            .or_else(|| {
                // The stream ends with zero bytes after the bytes `01 01`.
                let after_flags = r.p.checked_add(MIRROR_TAIL_FLAGS)?;
                let rest = r.len().checked_sub(after_flags)?;
                (r.eq(r.p, &tail[..MIRROR_TAIL_FLAGS]) && r.zeros(after_flags, rest))
                    .then(|| MIRROR_TAIL_FLAGS.checked_add(rest))
                    .flatten()
            })
    };
    if let Some(len) = short {
        r.skip(len);
        return Ok(V::map([
            ("n", n),
            ("bodies", V::from(nb)),
            ("slots", V::from(slots)),
        ]));
    }
    if r.byte(r.p)? == 1 && at_eq(r, r.p, 1, &tail[1..]) {
        // A flag byte `1` in place of the first zero byte.
        r.skip(tail.len());
    } else {
        r.expect_bytes(&tail, "mirror body tail end")?;
    }
    if r.len()
        .checked_sub(r.p)
        .is_some_and(|rest| rest < 4 && r.zeros(r.p, rest))
    {
        r.p = r.len();
        return Ok(V::map([
            ("n", n),
            ("bodies", V::from(nb)),
            ("slots", V::from(slots)),
        ]));
    }
    let mut stored_plane = None;
    match r.u32()? {
        0 => {}
        1 => {
            let point = [r.f64()?, r.f64()?, r.f64()?];
            let normal = [r.f64()?, r.f64()?, r.f64()?];
            stored_plane = Some((point, normal));
        }
        _ => return Err(bad("mirror body plane flag")),
    }
    if let Some((point, normal)) = stored_plane {
        if let Some(index) = mirror_index {
            r.mirrors[index].stored_plane = Some((point, normal));
        }
        n.set(
            "plane_point",
            list(point.into_iter().map(V::from).collect()),
        );
        n.set(
            "plane_normal",
            list(normal.into_iter().map(V::from).collect()),
        );
    }
    Ok(V::map([
        ("n", n),
        ("bodies", V::from(nb)),
        ("slots", V::from(slots)),
    ]))
}

/// The bytes of a mirror body tail that ends at the next object: six zero
/// bytes, two bytes `1` and six zero bytes.
const MIRROR_TAIL_SHORT: usize = 14;
/// The length of a mirror body tail that ends after its bytes `01 01`.
const MIRROR_TAIL_FLAGS: usize = 8;
const MIRROR_TAIL_BARE: usize = 8;
const MIRROR_TAIL_BARE_REACH: usize = 32;
