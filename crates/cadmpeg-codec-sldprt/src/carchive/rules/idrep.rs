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

/// `moExtObject_c`.
pub(crate) fn extobject(reader: &mut Reader<'_>) -> Res<V> {
    let path = reader.ptr(None)?;
    let name = reader.ptr(None)?;
    if reader.u16()? != 2 {
        return Err(bad("ExtObject version"));
    }
    reader.u8()?;
    reader.u32()?;
    // One to three document strings: a string stands only where its marker does.
    reader.cstring()?;
    for _ in 1..EXT_OBJECT_STRINGS {
        if reader.eq(reader.p, &[0xff, 0xfe, 0xff]) {
            reader.cstring()?;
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
    Ok(V::map([
        ("prod", V::from(prod)),
        ("fid", V::from(fid)),
        ("ts", V::from(ts)),
    ]))
}

/// `OWN`: the id-rep classes and the own bytes after their `moFR_c`.
pub(crate) fn own(c: &str) -> Option<usize> {
    Some(match c {
        "moSimpleSurfIdRep_c"
        | "moFromSktEntSurfIdRep_c"
        | "moFilletSurfIdRep_c"
        | "moThinOffsetSurfIdRep_c"
        | "moWireEdgeIdRep_c"
        | "moSimpleEdgeIdRep_c" => 4,
        "moCornerRelief3IntSurfIdRep_c"
        | "moFromSktEnt3IntSurfIdRep_c"
        | "moEndFace3IntSurfIdRep_c"
        | "moSideFace3IntSurfIdRep_c" => three_int::LEN,
        "moEndFaceSurfIdRep_c"
        | "moThinClosingSurfIdRep_c"
        | "moUnBendSurfIdRep_c"
        | "moBendEndSurfIdRep_c"
        | "moRadiateSurfIdRep_c"
        | "moSegmLeftTrimEdgeIdRep_c"
        | "moSegmRightTrimEdgeIdRep_c"
        | "moSweepSideSurfIdRep_c"
        | "moWzdHoleSurfIdRep_c" => 8,
        "moLPatternSurfIdRep_c"
        | "moIndirectSurfIdRep_c"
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
        "moDerivedSurfIdRep_c" => 1,
        "moLPatternSurfIdRep_c" | "moCirPatternSurfIdRep_c" | "moCirPatternSurfIdRep2_c" => 2,
        "moMirPatternSurfIdRep_c" | "moIndirectSurfIdRep_c" | "moShellSurfIdRep_c" => 0,
        _ => return None,
    })
}

/// The rule `make(c)` builds for each id-rep class.
pub(crate) fn rep(r: &mut Reader<'_>) -> Res<V> {
    let c = r
        .last_class()
        .ok_or_else(|| bad("id rep without a class"))?;
    r.u16()?;
    let f = r.obj(Some(&["moFR_c"]))?;
    if let Some(k) = wrap(&c) {
        let kid = r.ptr(None)?;
        let mut tail = Vec::new();
        for field in 0..k {
            let compact = field == 1
                && matches!(&*c, "moCirPatternSurfIdRep_c" | "moCirPatternSurfIdRep2_c")
                && r.eq(r.p, &[0, 0])
                && super::feature::objat(r, r.p + std::mem::size_of::<u16>());
            tail.push(if compact {
                V::from(u32::from(r.u16()?))
            } else {
                V::from(r.u32()?)
            });
        }
        return Ok(V::map([
            ("fr", V::from(f)),
            ("kid", V::from(kid)),
            ("tail", V::List(tail)),
        ]));
    }
    let n = own(&c).unwrap_or(0);
    let own_bytes = r.slice(r.p, n);
    if own_bytes.len() != n {
        return Err(Stop::End(r.p));
    }
    let own_bytes = own_bytes.to_vec();
    r.skip(n);
    Ok(V::map([("fr", V::from(f)), ("own", V::Bytes(own_bytes))]))
}
