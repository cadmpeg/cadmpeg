//! Feature patterns (`moLPattern_c`, `moCirPattern_c`, `moMirrorPattern_c`):
//! the seed and body lists, the instance blocks and the circular pattern's
//! axis tail.

use super::dimension::DISPLAY;
use super::{
    axistail, bodyhead, feature, isclass, item1, next_named_object, objat, u32s, units_after_head,
    M12345, PATTERN_INSTANCE_LIMIT, PMARK, REVOLVE_HEAD_REACH,
};
use crate::carchive::reader::{bad, PatternSeedList, Reader, Res, Stop, V};

/// The most bytes before a pattern's matrix index helper.
const PATTERN_HELPER_LEAD: usize = 21;
/// The zero bytes (the list's count and those after it) of the empty list after a pattern's matrix
/// index helper.
const PATTERN_HELPER_LIST_ZEROS: [usize; 2] = [12, 13];
/// The most bytes between a pattern's matrix index helper and its list.
const PATTERN_TAIL_REACH: usize = 512;

/// The most zero bytes between a circular pattern's axis and the next object
/// when the pattern ends with its axis.
const PATTERN_END_GAP: usize = 32;

/// The zero bytes after a pattern's last `suObList` at `q` (with an empty
/// count) before an object.
fn pattern_list_at(r: &Reader<'_>, q: usize) -> Option<usize> {
    if !isclass(r, q, &["suObList"]).unwrap_or(false) || !r.zeros(q + 2, 2) {
        return None;
    }
    [10_usize, 11, 13]
        .into_iter()
        .find(|&z| r.zeros(q + 4, z) && objat(r, q + 4 + z))
}

/// The zero bytes between a pattern's last `suObList` and its display objects
/// in the short form.
const PATTERN_SHORT_RUN: usize = 4;

/// The zero bytes before the flag byte `1` that can follow a pattern's last
/// `suObList`.
const PATTERN_FLAG_ZEROS: usize = 11;

/// The most bytes past a pattern's fixed block that its flagged
/// `suObList` starts.
const PATTERN_FLAG_REACH: usize = 8;

/// Whether an empty `suObList` at `q` is followed by eleven zero bytes, the
/// flag byte `1`, an optional u16 `0` and an object.
fn flagged_pattern_list_at(r: &Reader<'_>, q: usize) -> bool {
    let at = q + 4 + PATTERN_FLAG_ZEROS;
    isclass(r, q, &["suObList"]).unwrap_or(false)
        && r.zeros(q + 2, 2 + PATTERN_FLAG_ZEROS)
        && r.byte(at).is_ok_and(|flag| flag == 1)
        && (objat(r, at + 1) || (r.zeros(at + 1, 2) && objat(r, at + 3)))
}

/// The bytes of a linear pattern's single-flag block: u32 `1` and twelve
/// zero bytes before the next object.
const LPATTERN_SHORT_FLAGS: usize = 16;

/// The fewest zero bytes before a linear pattern's two u32 `1`.
const LPATTERN_FLAGS_LEAD: usize = 13;
/// The most zero bytes before a linear pattern's two u32 `1`.
const LPATTERN_FLAGS_REACH: usize = 32;

/// The fixed block of a feature pattern, between its third and fourth
/// `suObList`.
pub(super) struct PatternBlock {
    /// Its length in bytes.
    pub(super) length: usize,
    /// Whether the pattern writes the later form: a block of 197 bytes for a
    /// mirror pattern (192 in the earlier form), 233 for a circular pattern
    /// (228) and 233 for a linear pattern (192), and a flag byte `01` after the
    /// eleven zero bytes that follow the fourth `suObList`.
    pub(super) flagged: bool,
}

/// The block of the pattern `class` whose third `suObList` has just been
/// read: the first length of the class's two forms at which the fourth
/// `suObList` follows.
pub(super) fn pattern_block(reader: &Reader<'_>, class: &str) -> PatternBlock {
    let (earlier, later) = match class {
        "moCirPattern_c" => (228, 233),
        "moLPattern_c" => (192, 233),
        _ => (192, 197),
    };
    for length in [earlier, later] {
        if isclass(reader, reader.p + length, &["suObList"]).unwrap_or(false) {
            return PatternBlock {
                length,
                flagged: length == later,
            };
        }
    }
    PatternBlock {
        length: earlier,
        flagged: false,
    }
}

/// `moLPattern_c`, `moCirPattern_c`, `moMirrorPattern_c`, with the parameter
/// objects the pattern holds noted with its seed list.
pub(crate) fn featpattern(reader: &mut Reader<'_>) -> Res<V> {
    let from = reader.parameters.len();
    let lists = reader.pattern_seeds.len();
    let circular = reader
        .last_class()
        .is_some_and(|class| &*class == "moCirPattern_c");
    let opened = reader.counter;
    match featpattern_body(reader) {
        Ok(value) => {
            reader.note_pattern_parameters(from, opened);
            Ok(value)
        }
        Err(stop) => {
            if circular {
                reader.pattern_seeds.truncate(lists);
            }
            Err(stop)
        }
    }
}

/// The body of [`featpattern`].
fn featpattern_body(reader: &mut Reader<'_>) -> Res<V> {
    let class = reader.last_class().ok_or(Stop::End(reader.p))?;
    let class = &*class;
    let count = feature(reader, class)?;
    let hd = bodyhead(reader, class)?;
    units_after_head(reader, &hd)?;
    let axis_list = reader.eq(reader.p, &[0, 0]) && isclass(reader, reader.p + 2, &["suObList"])?;
    if !isclass(reader, reader.p, PMARK)? && !axis_list {
        let Some(at) = (reader.p..reader.p + REVOLVE_HEAD_REACH)
            .find(|&at| isclass(reader, at, &["suObList", "moPMarkRecord_c"]).unwrap_or(false))
        else {
            return Err(bad(format!("pattern head at +{}", reader.p)));
        };
        reader.p = at;
    }
    if !isclass(reader, reader.p, &["suObList"])? {
        reader.ptr(Some(&["moPMarkRecord_c"]))?;
    }
    if class != "moCirPattern_c" {
        if let Some(&(_, at)) = reader.open.last() {
            reader.pattern_seeds.push(PatternSeedList {
                at,
                seeds: Vec::new(),
                parameters: Vec::new(),
                axis: None,
                other_sources: false,
                mirror_plane: None,
            });
        }
    }
    let seeds = reader.ptr(Some(&["suObList"]))?;
    reader.note_pattern_seeds(&seeds);
    reader.ptr(Some(&["suObList"]))?;
    if reader.eq(reader.p, &[1, 0, 0, 0]) && isclass(reader, reader.p + 4, &["suObArray"])? {
        reader.skip(4);
        reader.ptr(Some(&["suObArray"]))?;
        reader.expect_bytes(&[1, 0, 0, 0, 0], "pattern instance array tail")?;
    } else if reader.eq(reader.p, &[1, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0])
        || reader.eq(reader.p, &[1, 0, 0, 0, 0, 0, 2, 0, 0, 0, 0])
    {
        reader.skip(11);
    } else {
        return Err(bad(format!("pattern head at +{}", reader.p)));
    }
    reader.st.sk.set_body_list(true);
    let bodies = reader.ptr(Some(&["suObList"]));
    reader.st.sk.set_body_list(false);
    bodies?;
    let mut later = false;
    if let Some(lead) = (0..=PATTERN_HELPER_LEAD)
        .find(|&k| isclass(reader, reader.p + k, &["moMatrixIndexHelper_c"]).unwrap_or(false))
    {
        reader.skip(lead);
        reader.ptr(Some(&["moMatrixIndexHelper_c"]))?;
        let tail = (reader.p..reader.p + PATTERN_TAIL_REACH).find(|&q| {
            (isclass(reader, q, &["suObList"]).unwrap_or(false)
                && PATTERN_HELPER_LIST_ZEROS
                    .iter()
                    .any(|&z| reader.zeros(q + 2, z) && objat(reader, q + 2 + z)))
                || flagged_pattern_list_at(reader, q)
        });
        let Some(tail) = tail else {
            return Err(bad(format!("pattern helper tail at +{}", reader.p)));
        };
        reader.p = tail;
    } else if let PatternBlock {
        length,
        flagged: true,
    } = pattern_block(reader, class)
    {
        later = true;
        reader.skip(length);
    } else {
        let block = if class == "moCirPattern_c" { 228 } else { 192 };
        let short = (reader.p..reader.p + block)
            .find(|&q| pattern_list_at(reader, q).is_some_and(|z| z == 10));
        let flagged = (reader.p..reader.p + block + PATTERN_FLAG_REACH)
            .find(|&q| flagged_pattern_list_at(reader, q));
        reader.p = short.or(flagged).unwrap_or(reader.p + block);
    }
    reader.ptr(Some(&["suObList"]))?;
    if reader.zeros(reader.p, PATTERN_FLAG_ZEROS)
        && reader.byte(reader.p + PATTERN_FLAG_ZEROS)? == 1
    {
        reader.skip(PATTERN_FLAG_ZEROS + 1);
        if !objat(reader, reader.p) && reader.zeros(reader.p, 2) {
            reader.skip(2);
        }
    } else {
        let run = if reader.zeros(reader.p, 10) && objat(reader, reader.p + 10) {
            10
        } else if reader.zeros(reader.p, PATTERN_SHORT_RUN)
            && objat(reader, reader.p + PATTERN_SHORT_RUN)
        {
            PATTERN_SHORT_RUN
        } else if class == "moMirrorPattern_c" {
            13
        } else {
            11
        };
        reader.expect_zeros(run, "pattern zero run")?;
    }
    display_objects(reader)?;
    if class == "moLPattern_c" {
        reader.u32()?;
        reader.expect_bytes(&[0, 0], "lpattern u16 0")?;
        let d1 = reader.ptr(None)?;
        item1(reader, &d1)?;
        axistail(reader)?;
        if reader.zeros(reader.p, 4) && objat(reader, reader.p + 4) {
            reader.skip(4);
        }
        let d2 = reader.ptr(None)?;
        if d2.is_obj() {
            axistail(reader)?;
        }
        let lead = (LPATTERN_FLAGS_LEAD..LPATTERN_FLAGS_REACH).find(|&z| {
            reader.zeros(reader.p, z)
                && reader.eq(reader.p + z, &[1, 0, 0, 0, 1, 0, 0, 0])
                && reader.zeros(reader.p + z + 8, 12)
        });
        let short = (LPATTERN_FLAGS_LEAD..LPATTERN_FLAGS_REACH).find(|&z| {
            reader.zeros(reader.p, z)
                && reader.eq(reader.p + z, &[1, 0, 0, 0])
                && reader.zeros(reader.p + z + 4, 12)
                && objat(reader, reader.p + z + LPATTERN_SHORT_FLAGS)
        });
        let zero_words = (later && lead.is_none() && short.is_none())
            .then(|| {
                (LPATTERN_FLAGS_LEAD..LPATTERN_FLAGS_REACH)
                    .find(|&z| reader.zeros(reader.p, z + 20) && objat(reader, reader.p + z + 20))
            })
            .flatten();
        if let Some(z) = zero_words {
            // The later form writes the two u32 words as zero.
            reader.skip(z + 20);
        } else if let (None, Some(z)) = (lead, short) {
            reader.skip(z + LPATTERN_SHORT_FLAGS);
        } else {
            let Some(lead) = lead else {
                return Err(bad(format!("lpattern 1 1 at +{}", reader.p)));
            };
            reader.skip(lead + 20);
        }
        display_objects(reader)?;
        let mut zeros_ = 0;
        while reader.p + zeros_ < reader.len() && reader.byte(reader.p + zeros_)? == 0 {
            zeros_ += 1;
        }
        if reader.p + zeros_ == reader.len()
            || zeros_ == 9
            || (matches!(zeros_, 8 | 12 | 13) && objat(reader, reader.p + zeros_))
        {
            reader.skip(zeros_);
            return Ok(count);
        }
        return Err(bad(format!("lpattern end {zeros_}")));
    }
    if class == "moCirPattern_c" {
        reader.expect_bytes(&[0, 0], "cirpattern u16 0")?;
        if reader.zeros(reader.p, 4) && objat(reader, reader.p + 4) {
            reader.skip(4);
        }
        let ax = reader.ptr(None)?;
        item1(reader, &ax)?;
        let mut z = 0;
        while z < PATTERN_END_GAP && reader.zeros(reader.p + z, 1) {
            z += 1;
        }
        if z < PATTERN_END_GAP && objat(reader, reader.p + z) {
            // The pattern ends with its axis.
            reader.skip(z);
            return Ok(count);
        }
        // The axis reference can end with its values, the end block following it at once.
        if !cirpattern_end_at(reader, reader.p)? {
            let tail = axistail(reader)?;
            let flag = reader.u8()?;
            if flag > 1 {
                return Err(bad("cirpattern flag byte"));
            }
            reader.note_pattern_axis(&tail, flag);
            display_objects(reader)?;
            while reader.byte(reader.p)? <= 1 && isclass(reader, reader.p + 1, DISPLAY)? {
                reader.skip(1);
                display_objects(reader)?;
            }
        }
        if !cirpattern_end_at(reader, reader.p)?
            && reader.p >= CIRPATTERN_END_OVERLAP
            && cirpattern_end_at(reader, reader.p - CIRPATTERN_END_OVERLAP)?
        {
            // The last display object's tail read the end block's first bytes.
            reader.p -= CIRPATTERN_END_OVERLAP;
        }
        let compact = !cirpattern_end_at(reader, reader.p)?
            && reader.zeros(reader.p, 2)
            && reader.eq(reader.p + 2, &[1, 0, 0]);
        if !compact && !cirpattern_end_at(reader, reader.p)? && reader.zeros(reader.p, 2) {
            reader.skip(2);
        }
        if !compact && !cirpattern_end_at(reader, reader.p)? {
            let short = (CIRPATTERN_FLAGS_MIN..=CIRPATTERN_FLAGS_MAX).find(|&z| {
                reader.slice(reader.p, z).iter().all(|&b| b <= 1)
                    && objat(reader, reader.p + z + CIRPATTERN_VALUES)
            });
            let Some(z) = short else {
                return Err(bad(format!("cirpattern end at +{}", reader.p)));
            };
            reader.skip(z);
            for _ in 0..CIRPATTERN_VALUES / 8 {
                reader.f64()?;
            }
            return Ok(count);
        }
        // u16 `0` in place of the u32 and the byte in a compact block.
        reader.skip(if compact { 5 } else { 8 });
        let triples = reader.u32()?;
        if triples > PATTERN_INSTANCE_LIMIT {
            return Err(bad("cirpattern instance triple count"));
        }
        u32s(reader, 3 * triples)?;
        let singles = reader.u32()?;
        if singles > PATTERN_INSTANCE_LIMIT {
            return Err(bad("cirpattern instance count"));
        }
        u32s(reader, singles)?;
        if !objat(reader, reader.p)
            && reader.p < reader.len()
            && (reader.zeros(reader.p, 8) || objat(reader, reader.p + CIRPATTERN_VALUES))
        {
            for _ in 0..CIRPATTERN_VALUES / 8 {
                reader.f64()?;
            }
        } else if reader.p + 52 == reader.len() {
            reader.skip(52);
        }
        return Ok(count);
    }
    if class == "moMirrorPattern_c" {
        reader.st.sk.set_mirror(true);
        let site = reader.p;
        // The mirror plane: a reference plane, or a planar face.
        let pl = reader.ptr(Some(&["moCompRefPlane_c", "moCompFace_c"]));
        reader.st.sk.set_mirror(false);
        let pl = pl?;
        reader.note_pattern_mirror_plane(site, &pl);
        if pl.obj_class() == Some("moCompFace_c") {
            // The face's handle block and plane values up to the next named object.
            let Some(next) = reader
                .find(&M12345[..8], reader.p, reader.p + MIRROR_FACE_HANDLE_REACH)
                .map(|run| next_named_object(reader, run, MIRROR_FACE_VALUES_REACH))
                .transpose()?
                .flatten()
            else {
                return Err(bad(format!("mirror face plane at +{}", reader.p)));
            };
            reader.p = next;
        }
        return Ok(count);
    }
    Err(bad("pattern form not read (EV-17)"))
}

/// How far a mirror pattern's face plane handle block can stand after the face.
const MIRROR_FACE_HANDLE_REACH: usize = 128;
/// How far the next named object can stand after that handle block.
const MIRROR_FACE_VALUES_REACH: usize = 512;

/// `while isclass(r, r.p, DISPLAY): objs.append(r.ptr()[1])`.
fn display_objects(r: &mut Reader<'_>) -> Res<()> {
    while isclass(r, r.p, DISPLAY)? {
        let p = r.ptr(None)?;
        item1(r, &p)?;
    }
    Ok(())
}

/// Whether a circular pattern's instance block opens at `at`: u32 `0` or `1`,
/// a byte `0` or `1` and the bytes `01 00 00`.
fn cirpattern_end_at(r: &Reader<'_>, at: usize) -> Res<bool> {
    Ok(at + 8 <= r.len() && r.pu32(at)? <= 1 && r.byte(at + 4)? <= 1 && r.eq(at + 5, &[1, 0, 0]))
}

/// The bytes of a circular pattern's end block that its last display object's tail can read.
const CIRPATTERN_END_OVERLAP: usize = 3;

/// The fewest flag bytes a circular pattern's short end writes before its
/// six closing f64.
const CIRPATTERN_FLAGS_MIN: usize = 8;
/// The most flag bytes a circular pattern's short end writes before its six
/// closing f64.
const CIRPATTERN_FLAGS_MAX: usize = 16;

/// The bytes of a circular pattern's six closing f64.
const CIRPATTERN_VALUES: usize = 48;
