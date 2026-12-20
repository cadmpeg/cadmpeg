//! Sketch pictures: `moSketchBitmapData_c` and `moSketchBitmap_c`.

use super::super::reader::{bad, Reader, Res, V};
use super::feature::{f64s, feature, list, objat};

/// `moSketchBitmapData_c`.
pub(crate) fn bitmapdata(r: &mut Reader<'_>) -> Res<V> {
    let v = f64s(r, 6)?;
    let w = r.u32()?;
    let h = r.u32()?;
    if r.u32()? > 1 {
        return Err(bad(format!("bitmap u32 0 at +{}", r.p - 4)));
    }
    let nm = r.cstring()?;
    r.expect_bytes(&[1, 0, 0, 0], "bitmap u32 1")?;
    Ok(V::map([
        ("v", list(v)),
        ("w", V::from(w)),
        ("h", V::from(h)),
        ("name", V::from(nm)),
    ]))
}

/// Frame values of a sketch picture.
const BITMAP_FRAME_VALUES: usize = 7;
/// Bytes between a sketch picture's frame values and its transparent colour.
const BITMAP_GAP: usize = 15;
/// The bytes of the u32 after a sketch picture's raster.
const BITMAP_TAIL: usize = 4;

/// Whether the little-endian u32 after a sketch picture's raster, `0` or `1`, stands at `at`.
fn tail_word_at(r: &Reader<'_>, at: usize) -> bool {
    r.pu32(at).is_ok_and(|word| word <= 1)
}

/// The signature that opens a GIF image.
const GIF_SIGNATURE: &[u8] = b"GIF8";

/// The bytes before an image's GIF signature: a little-endian u16 and the image's u16 length.
const GIF_LEAD: usize = 4;

/// The end of a GIF image at `at` whose length the little-endian u16 before `at` states, when the
/// next object follows it.
fn gif_end_at(r: &Reader<'_>, at: usize) -> Option<usize> {
    let len = usize::from(r.pu16(at.checked_sub(2)?).ok()?);
    let end = at.checked_add(len)?;
    (r.eq(at, GIF_SIGNATURE) && end <= r.len() && objat(r, end)).then_some(end)
}

/// The end of an image at the reader's position: a little-endian u16, the image's u16 length and
/// that many bytes of a GIF before the next object. The reader can also stand at the signature,
/// after the two u16, which a block's children can take as back-references.
pub(crate) fn gif_image_end(r: &Reader<'_>) -> Option<usize> {
    gif_end_at(r, r.p).or_else(|| gif_end_at(r, r.p + GIF_LEAD))
}
/// Magnitude bound of a sketch picture's frame values.
const BITMAP_VALUE_LIMIT: f64 = 1e6;

/// The lead and frame-value count of the sketch picture body at `at`, and
/// the raster length that its flag selects.
fn bitmap_form(r: &Reader<'_>, at: usize, pixels: Option<usize>) -> Res<Option<(usize, usize)>> {
    let mut found = None;
    for (lead, values) in [(4, BITMAP_FRAME_VALUES), (0, BITMAP_FRAME_VALUES), (1, 0)] {
        if !r.zeros(at, lead) {
            continue;
        }
        let mut plausible = true;
        for i in 0..values {
            let x = r.pf64(at + lead + 8 * i)?;
            plausible &= x.abs() < BITMAP_VALUE_LIMIT;
        }
        let colour = at + lead + 8 * values + BITMAP_GAP;
        if !plausible || r.byte(colour + 3)? != 0 {
            continue;
        }
        let raster = match r.byte(colour + 8)? {
            0 => 0,
            1 => match pixels {
                Some(pixels) if colour + 9 + pixels <= r.len() => pixels,
                _ => continue,
            },
            _ => continue,
        };
        if !tail_word_at(r, colour + 9 + raster) {
            continue;
        }
        if raster != 0 {
            // A form whose raster fits takes precedence.
            return Ok(Some((lead, raster)));
        }
        found = found.or(Some((lead, raster)));
    }
    Ok(found)
}

/// `moSketchBitmap_c`.
pub(crate) fn sketchbitmap(r: &mut Reader<'_>) -> Res<V> {
    let mut n = feature(r, "moSketchBitmap_c")?;
    let data = r.ptr(Some(&["moSketchBitmapData_c"]))?;
    let mut handles = Vec::new();
    while objat(r, r.p) {
        handles.push(r.ptr(None)?);
    }
    let pixels = data.value().and_then(|d| {
        let w = usize::try_from(d.get("w").as_int()?).ok()?;
        let h = usize::try_from(d.get("h").as_int()?).ok()?;
        w.checked_mul(h)
    });
    let Some((lead, raster)) = bitmap_form(r, r.p, pixels)? else {
        return Err(bad(format!("sketch bitmap body at +{}", r.p)));
    };
    r.skip(lead);
    let values = if lead == 1 {
        Vec::new()
    } else {
        f64s(r, BITMAP_FRAME_VALUES)?
    };
    r.skip(BITMAP_GAP);
    let colour = r.u32()?;
    let mode = r.u32()?;
    r.u8()?;
    r.skip(raster);
    if !tail_word_at(r, r.p) {
        return Err(bad(format!("sketch bitmap tail at +{}", r.p)));
    }
    r.skip(BITMAP_TAIL);
    if r.zeros(r.p, BITMAP_TAIL) && objat(r, r.p + BITMAP_TAIL) {
        // Four further zero bytes before the next object.
        r.skip(BITMAP_TAIL);
    }
    n.set(
        "handles",
        V::List(handles.into_iter().map(|h| V::Ptr(Box::new(h))).collect()),
    );
    n.set("frame", list(values));
    n.set("colour", V::from(colour));
    n.set("mode", V::from(mode));
    n.set("raster", V::Bool(raster != 0));
    Ok(n)
}

#[cfg(test)]
mod tests;
