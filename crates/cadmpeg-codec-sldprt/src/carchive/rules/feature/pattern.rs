//! Feature patterns (`moLPattern_c`, `moCirPattern_c`, `moMirrorPattern_c`):
//! the seed and body lists, the instance blocks and the circular pattern's
//! axis tail.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::axis::axistail;
use super::dimension::{each_display, DISPLAY};
use super::{
    body_selector, bodyhead, feature, isclass, item1, named_object_at, named_object_has_id,
    next_named_object, objat, selector_with_zero_words, u32s, units_after_head, ver_or,
    BODY_SELECTOR_IDS, M12345, PATTERN_INSTANCE_LIMIT, PMARK, REVOLVE_HEAD_REACH,
};
use crate::carchive::reader::WalkedEntity;
use crate::carchive::reader::{
    bad, PatternBodyEnd, PatternSeedList, Ptr, Reader, Res, Stop, WalkedMirror, V,
};
use cadmpeg_core::decode::View;

const PATTERN_HELPER_LEAD: usize = 21;
const PATTERN_HELPER_LIST_ZEROS: [usize; 2] = [12, 13];
const PATTERN_TAIL_REACH: usize = 512;

const PATTERN_END_GAP: usize = 32;

/// The zero bytes after a pattern's last `suObList` at `q` (with an empty
/// count) before an object.
fn pattern_list_at(r: &Reader<'_>, q: usize) -> Option<usize> {
    let tag_end = q.checked_add(2)?;
    if !isclass(r, q, &["suObList"]).unwrap_or(false) || !r.zeros(tag_end, 2) {
        return None;
    }
    let body = q.checked_add(4)?;
    [10_usize, 11, 13].into_iter().find(|&z| {
        body.checked_add(z)
            .is_some_and(|at| r.zeros(body, z) && objat(r, at))
    })
}

/// The zero bytes between a pattern's last `suObList` and its display objects
/// in the short form.
const PATTERN_SHORT_RUN: usize = 4;

const PATTERN_FLAG_ZEROS: usize = 11;

const PATTERN_FLAG_REACH: usize = 8;

/// Whether an empty `suObList` at `q` is followed by eleven zero bytes, the
/// flag byte `1`, an optional u16 `0` and an object.
fn flagged_pattern_list_at(r: &Reader<'_>, q: usize) -> bool {
    const FLAG_LIST_ZEROS: usize = 2 + PATTERN_FLAG_ZEROS;
    const FLAG_LIST_HEAD: usize = 4 + PATTERN_FLAG_ZEROS;
    let Some(tag_end) = q.checked_add(2) else {
        return false;
    };
    let Some(at) = q.checked_add(FLAG_LIST_HEAD) else {
        return false;
    };
    let Some(after_1) = at.checked_add(1) else {
        return false;
    };
    let Some(after_3) = at.checked_add(3) else {
        return false;
    };
    isclass(r, q, &["suObList"]).unwrap_or(false)
        && r.zeros(tag_end, FLAG_LIST_ZEROS)
        && r.byte(at).is_ok_and(|flag| flag == 1)
        && (objat(r, after_1) || (r.zeros(after_1, 2) && objat(r, after_3)))
}

const PATTERN_FIELDS_REACH: usize = 512;

/// The first `swVersion` whose feature pattern writes a fourth `suObList` and
/// the fixed block that precedes it.
const PATTERN_FOURTH_LIST_VERSION: u32 = 10000;

fn pattern_field_object_at(r: &Reader<'_>, q: usize, class: &str) -> bool {
    isclass(r, q, DISPLAY).unwrap_or(false)
        || (class == "moMirrorPattern_c"
            && isclass(r, q, &["moCompRefPlane_c", "moCompFace_c"]).unwrap_or(false))
}

/// Where a pattern's own fields open, behind a third `suObList` that no fourth
/// list and no fixed block follow: the first display object, or the first plane
/// of a mirror pattern. `None` where the stream states no `swVersion` below
/// [`PATTERN_FOURTH_LIST_VERSION`], where another object stands before the first
/// of those, or where none stands within reach.
pub(super) fn pattern_field_start(r: &Reader<'_>, class: &str) -> Option<usize> {
    if ver_or(r, u32::MAX) >= PATTERN_FOURTH_LIST_VERSION {
        return None;
    }
    let from = r.p;
    let to = from.checked_add(PATTERN_FIELDS_REACH)?.min(r.len());
    for q in from..to {
        if pattern_field_object_at(r, q, class) {
            return Some(q);
        }
        if objat(r, q) {
            return None;
        }
    }
    None
}

/// The bytes of a linear pattern's single-flag block: u32 `1` and twelve
/// zero bytes before the next object.
const LPATTERN_SHORT_FLAGS: usize = 16;

/// The fewest zero bytes before a linear pattern's two u32 `1`.
const LPATTERN_FLAGS_LEAD: usize = 13;
/// The most zero bytes before a linear pattern's two u32 `1`.
const LPATTERN_FLAGS_REACH: usize = 32;
/// The `swVersion` below which a linear pattern can end behind its directions, without its two u32
/// words and further display objects.
const LPATTERN_WORDS_VERSION: u32 = 6000;

pub(super) struct PatternBlock {
    pub(super) length: usize,
    /// Whether the pattern writes the later form: a block of 197 bytes for a
    /// mirror pattern (192 in the earlier form), 233 for a circular pattern
    /// (228) and 233 for a linear pattern (192 or 228), and a flag byte `01` after the
    /// eleven zero bytes that follow the fourth `suObList`.
    pub(super) flagged: bool,
    /// Whether a linear pattern writes a block longer than 192 bytes. Its two u32 words behind the
    /// directions can then be zero.
    pub(super) long: bool,
    pub(super) body_ids: Option<Vec<V>>,
    pub(super) helper_byte: Option<u8>,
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
    // A linear pattern can write the earlier block of a circular one.
    let middle = (class == "moLPattern_c").then_some(228);
    for length in [Some(earlier), middle, Some(later)].into_iter().flatten() {
        if reader
            .p
            .checked_add(length)
            .is_some_and(|at| isclass(reader, at, &["suObList"]).unwrap_or(false))
        {
            return PatternBlock {
                length,
                flagged: length == later,
                long: class == "moLPattern_c" && length != earlier,
                body_ids: None,
                helper_byte: None,
            };
        }
    }
    PatternBlock {
        length: earlier,
        flagged: false,
        long: false,
        body_ids: None,
        helper_byte: None,
    }
}

pub(super) fn pattern_body_count(list: &Ptr) -> Option<usize> {
    let V::List(entries) = list.value()? else {
        return None;
    };
    if entries.is_empty() {
        return None;
    }
    entries
        .iter()
        .all(|entry| {
            let V::Ptr(pointer) = entry else {
                return false;
            };
            let class = match &**pointer {
                Ptr::Obj { class, .. }
                | Ptr::Ref {
                    class: Some(class), ..
                } => &**class,
                _ => return false,
            };
            matches!(class, "moCompSolidBody_c" | "moCompSurfaceBody_c")
        })
        .then_some(entries.len())
}

/// The bytes before a body pattern's matrix index helper: the flag byte `1`, or u16 `0` and
/// u32 `1`.
const PATTERN_HELPER_FLAGS: [&[u8]; 2] = [&[1], &[0, 0, 1, 0, 0, 0]];

/// The u16 `0` that a circular pattern writes before its axis reference, or none when the
/// reference object follows at once.
pub(super) fn cirpattern_axis_lead(reader: &Reader<'_>) -> usize {
    if objat(reader, reader.p) {
        0
    } else {
        2
    }
}

pub(super) fn pattern_body_block(
    reader: &mut Reader<'_>,
    body_count: usize,
) -> Res<Option<PatternBlock>> {
    let block = reader.attempt(|reader| {
        let (first, _) = selector_with_zero_words(reader, "pattern body identifiers")?;
        let Some(flags) = PATTERN_HELPER_FLAGS.into_iter().find(|flags| {
            reader.eq(reader.p, flags)
                && reader.p.checked_add(flags.len()).is_some_and(|at| {
                    isclass(reader, at, &["moMatrixIndexHelper_c"]).unwrap_or(false)
                })
        }) else {
            return Err(bad("pattern body matrix helper"));
        };
        reader.skip(flags.len());
        reader.ptr(Some(&["moMatrixIndexHelper_c"]))?;
        let (second, _) = selector_with_zero_words(reader, "pattern body identifiers")?;
        let helper_byte = reader.u8()?;
        let mut block = pattern_block(reader, "moCirPattern_c");
        let list_at = reader
            .p
            .checked_add(block.length)
            .ok_or_else(|| bad("pattern body block boundary"))?;
        if !isclass(reader, list_at, &["suObList"])? {
            return Err(bad("pattern body block boundary"));
        }
        block.helper_byte = Some(helper_byte);
        if first == second && first.len() == body_count {
            block.body_ids = Some(first);
        }
        Ok(block)
    })?;
    Ok(block.ok())
}

pub(super) fn pattern_body_end(
    reader: &mut Reader<'_>,
    expected_ids: &[V],
) -> Res<Option<PatternBodyEnd>> {
    let Ok(width) = u32::try_from(expected_ids.len()) else {
        return Ok(None);
    };
    if width == 0 || width > BODY_SELECTOR_IDS {
        return Ok(None);
    }
    let end = reader.attempt(|reader| {
        reader.expect_bytes(&[1, 0, 0, 0, 0, 1, 0, 0], "circular body end marker")?;
        let count = reader.u32()?;
        if count > PATTERN_BODY_ROW_LIMIT {
            return Err(bad("circular body end row count"));
        }
        let mut view = View::over_retained(reader.b);
        view.seek(reader.p).ok_or(Stop::End(reader.p))?;
        let row_extra = expected_ids
            .len()
            .checked_mul(4)
            .ok_or_else(|| bad("circular body end row width"))?;
        let row_len = PATTERN_BODY_ROW_LEN
            .checked_add(row_extra)
            .ok_or_else(|| bad("circular body end row width"))?;
        let count = view
            .counted(u64::from(count), row_len)
            .ok_or_else(|| bad("circular body end row extent"))?
            .get();
        let mut rows = Vec::new();
        for _ in 0..count {
            let key = reader.u32()?;
            let width = reader.u32()?;
            if usize::try_from(width).ok() != Some(expected_ids.len()) {
                return Err(bad("circular body end row width"));
            }
            let values = (0..width).map(|_| reader.u32()).collect::<Res<Vec<_>>>()?;
            rows.push((key, values));
        }
        let count = reader.u32()?;
        if usize::try_from(count).ok() != Some(expected_ids.len()) {
            return Err(bad("circular body end identifier count"));
        }
        let body_ids = (0..count).map(|_| reader.u32()).collect::<Res<Vec<_>>>()?;
        if body_ids
            .iter()
            .map(|&id| V::from(id))
            .ne(expected_ids.iter().cloned())
        {
            return Err(bad("circular body end identifiers"));
        }
        let name_at = reader.tag_end(reader.tag_end(reader.p));
        if !objat(reader, reader.p)
            || !named_object_at(reader, reader.p)
            || !named_object_has_id(reader, name_at)
        {
            return Err(bad("circular body end named-object boundary"));
        }
        Ok(PatternBodyEnd { rows, body_ids })
    })?;
    if end.is_ok() {
        reader.layout_assumptions.push(
            "circular pattern: assume the matching counted end map belongs to its body identifiers"
                .to_owned(),
        );
    }
    Ok(end.ok())
}

const PATTERN_BODY_ROW_LIMIT: u32 = 4096;
const PATTERN_BODY_ROW_LEN: usize = 8;

/// `moLPattern_c`, `moCirPattern_c`, `moMirrorPattern_c`, with the parameter
/// objects the pattern holds noted with its seed list.
pub(crate) fn featpattern(reader: &mut Reader<'_>) -> Res<V> {
    let from = reader.parameters.len();
    let lists = reader.pattern_seeds.len();
    let circular = reader
        .last_class()
        .is_some_and(|class| &*class == "moCirPattern_c");
    let table = reader
        .last_class()
        .is_some_and(|class| &*class == "moTablePattern_c");
    let opened = reader.counter;
    match featpattern_body(reader) {
        Ok(value) => {
            reader.note_pattern_parameters(from, opened);
            Ok(value)
        }
        Err(stop) => {
            let owner = reader.open.last().map(|(_, at)| *at);
            for list in &mut reader.pattern_seeds {
                if Some(list.at) == owner {
                    list.reverse = None;
                }
            }
            let body = reader
                .pattern_seeds
                .iter()
                .skip(lists)
                .any(|list| Some(list.at) == owner && list.body_sources.is_some());
            if (circular && !body) || table {
                reader.pattern_seeds.truncate(lists);
            } else if body {
                reader.note_pattern_parameters(from, opened);
            }
            Err(stop)
        }
    }
}

/// Read the common feature-pattern header and its stated seed list.
pub(super) fn seed_head(reader: &mut Reader<'_>, class: &str) -> Res<(V, Ptr)> {
    let count = feature(reader, class)?;
    let hd = bodyhead(reader, class)?;
    units_after_head(reader, &hd)?;
    if class == "moTablePattern_c"
        && reader
            .pu16(reader.p)
            .is_ok_and(|n| n > 0 && u32::from(n) <= BODY_SELECTOR_IDS)
        && match reader.p.checked_add(2) {
            Some(at) => isclass(reader, at, &["moCompSolidBody_c"])?,
            None => false,
        }
    {
        let n = reader.u16()?;
        for _ in 0..n {
            reader.ptr(Some(&["moCompSolidBody_c"]))?;
        }
        body_selector(reader)?;
        if reader.eq(reader.p, &[1, 0, 0, 0])
            && match reader.p.checked_add(4) {
                Some(at) => isclass(reader, at, PMARK)?,
                None => false,
            }
        {
            reader.skip(4);
        }
    }
    let axis_list = reader.eq(reader.p, &[0, 0])
        && match reader.p.checked_add(2) {
            Some(at) => isclass(reader, at, &["suObList"])?,
            None => false,
        };
    if !isclass(reader, reader.p, PMARK)? && !axis_list {
        let reach = reader
            .p
            .checked_add(REVOLVE_HEAD_REACH)
            .ok_or_else(|| bad(format!("pattern head at +{}", reader.p)))?;
        let Some(at) = (reader.p..reach)
            .find(|&at| isclass(reader, at, &["suObList", "moPMarkRecord_c"]).unwrap_or(false))
        else {
            return Err(bad(format!("pattern head at +{}", reader.p)));
        };
        reader.jump(at)?;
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
                body_sources: None,
                axis_line: false,
                axis_reference: None,
                axis_entity: None,
                directions: [None, None],
                body_carrier: None,
                other_sources: false,
                copy_word: None,
                mirror_plane: None,
                reverse: None,
                table_pattern: None,
            });
        }
    }
    let seeds = reader.ptr(Some(&["suObList"]))?;
    reader.note_pattern_seeds(&seeds);
    Ok((count, seeds))
}

fn featpattern_body(reader: &mut Reader<'_>) -> Res<V> {
    let class = reader.last_class().ok_or(Stop::End(reader.p))?;
    let class = &*class;
    let (count, seeds) = seed_head(reader, class)?;
    reader.ptr(Some(&["suObList"]))?;
    let skipped_items = if reader.eq(reader.p, &[1, 0, 0, 0])
        && match reader.p.checked_add(4) {
            Some(at) => isclass(reader, at, &["suObArray"])?,
            None => false,
        } {
        reader.skip(4);
        let items = reader.ptr(Some(&["suObArray"]))?;
        reader.expect_bytes(&[1, 0, 0, 0, 0], "pattern instance array tail")?;
        Some(items)
    } else if reader.eq(reader.p, &[1, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0])
        || reader.eq(reader.p, &[1, 0, 0, 0, 0, 0, 2, 0, 0, 0, 0])
    {
        reader.skip(11);
        None
    } else {
        return Err(bad(format!("pattern head at +{}", reader.p)));
    };
    let bodies_at = reader.p;
    let bodies = super::super::with_flag(
        reader,
        |st| st.sk.body_list(),
        |st, v| st.sk.set_body_list(v),
        true,
        |r| r.ptr(Some(&["suObList"])),
    );
    let body_count = pattern_body_count(&bodies?);
    let body_block = match (class, body_count) {
        ("moCirPattern_c", Some(count)) => pattern_body_block(reader, count)?,
        _ => None,
    };
    if class == "moCirPattern_c" {
        note_body_seeds(reader, &seeds, body_count, bodies_at);
    }
    let mut body_ids = None;
    let mut long = false;
    if let Some(block) = body_block {
        if let Some(helper_byte) = block.helper_byte {
            reader.note_pattern_body_helper(helper_byte);
        }
        body_ids = block.body_ids;
        reader.skip(block.length);
    } else if let Some(lead) = (0..=PATTERN_HELPER_LEAD).find(|&k| {
        reader
            .p
            .checked_add(k)
            .is_some_and(|at| isclass(reader, at, &["moMatrixIndexHelper_c"]).unwrap_or(false))
    }) {
        reader.skip(lead);
        reader.ptr(Some(&["moMatrixIndexHelper_c"]))?;
        let tail_limit = reader
            .p
            .checked_add(PATTERN_TAIL_REACH)
            .ok_or_else(|| bad(format!("pattern helper tail at +{}", reader.p)))?;
        let tail = (reader.p..tail_limit).find(|&q| {
            (isclass(reader, q, &["suObList"]).unwrap_or(false)
                && q.checked_add(2).is_some_and(|at| {
                    PATTERN_HELPER_LIST_ZEROS.iter().any(|&z| {
                        at.checked_add(z)
                            .is_some_and(|end| reader.zeros(at, z) && objat(reader, end))
                    })
                }))
                || flagged_pattern_list_at(reader, q)
        });
        let Some(tail) = tail else {
            return Err(bad(format!("pattern helper tail at +{}", reader.p)));
        };
        reader.jump(tail)?;
    } else if let PatternBlock {
        length,
        flagged: true,
        long: longer,
        ..
    } = pattern_block(reader, class)
    {
        long = longer;
        reader.skip(length);
    } else if let Some(at) = pattern_field_start(reader, class) {
        reader.p = at;
        reader.layout_assumptions.push(
            "feature pattern: assume the pattern's own fields stand behind the first object \
             that follows its third list, which no fourth list and no fixed block follow"
                .to_owned(),
        );
        return pattern_fields(
            reader,
            class,
            count,
            long,
            body_ids.as_deref(),
            skipped_items.as_ref(),
        );
    } else {
        let block = pattern_block(reader, class);
        long = block.long;
        let short_limit = reader
            .p
            .checked_add(block.length)
            .ok_or_else(|| bad(format!("pattern block at +{}", reader.p)))?;
        let flagged_limit = short_limit
            .checked_add(PATTERN_FLAG_REACH)
            .ok_or_else(|| bad(format!("pattern block at +{}", reader.p)))?;
        let short =
            (reader.p..short_limit).find(|&q| pattern_list_at(reader, q).is_some_and(|z| z == 10));
        let flagged = (reader.p..flagged_limit).find(|&q| flagged_pattern_list_at(reader, q));
        reader.p = short.or(flagged).unwrap_or(short_limit);
    }
    reader.ptr(Some(&["suObList"]))?;
    pattern_list_end(reader, class)?;
    pattern_fields(
        reader,
        class,
        count,
        long,
        body_ids.as_deref(),
        skipped_items.as_ref(),
    )
}

/// Keep the body list at `at` as the seeds of a circular pattern whose seed list is empty.
fn note_body_seeds(reader: &mut Reader<'_>, seeds: &Ptr, count: Option<usize>, at: usize) {
    let empty = matches!(seeds.value(), Some(V::List(entries)) if entries.is_empty());
    if let Some(count) = count.filter(|_| empty) {
        reader.note_pattern_body_sources(at, count);
        reader.layout_assumptions.push(
            "circular pattern: assume the framed body list supplies the body seeds".to_owned(),
        );
    }
}

/// The zero bytes between a mirror pattern's fourth `suObList` and its plane: 13, or 14 in the later
/// form where its flag byte is `0`.
fn mirror_plane_lead(reader: &Reader<'_>) -> usize {
    const LEAD: usize = 13;
    const LATER_LEAD: usize = 14;
    let plane_at = |lead: usize| {
        reader.p.checked_add(lead).is_some_and(|at| {
            isclass(reader, at, &["moCompRefPlane_c", "moCompFace_c"]).unwrap_or(false)
        })
    };
    if !plane_at(LEAD) && plane_at(LATER_LEAD) {
        LATER_LEAD
    } else {
        LEAD
    }
}

/// The zero bytes behind a pattern's fourth `suObList`: eleven zero bytes, or
/// the flag byte `1` after them, or the four zero bytes that a display object
/// follows.
fn pattern_list_end(reader: &mut Reader<'_>, class: &str) -> Res<()> {
    const FLAG_SKIP: usize = PATTERN_FLAG_ZEROS + 1;
    if reader.zeros(reader.p, PATTERN_FLAG_ZEROS)
        && reader
            .p
            .checked_add(PATTERN_FLAG_ZEROS)
            .is_some_and(|at| reader.byte(at).is_ok_and(|b| b == 1))
    {
        reader.skip(FLAG_SKIP);
        if !objat(reader, reader.p) && reader.zeros(reader.p, 2) {
            reader.skip(2);
        }
    } else {
        let run = if reader.zeros(reader.p, 10)
            && reader.p.checked_add(10).is_some_and(|at| objat(reader, at))
        {
            10
        } else if reader.zeros(reader.p, PATTERN_SHORT_RUN)
            && reader
                .p
                .checked_add(PATTERN_SHORT_RUN)
                .is_some_and(|at| objat(reader, at))
        {
            PATTERN_SHORT_RUN
        } else if class == "moMirrorPattern_c" {
            mirror_plane_lead(reader)
        } else {
            11
        };
        reader.expect_zeros(run, "pattern zero run")?;
    }
    Ok(())
}

/// The feature whose temporary axis `reference` names, a reference that stands at `at` and was the
/// last object that `reader` read. A component in a context names a feature of another part.
pub(super) fn own_turned_axis(
    reader: &Reader<'_>,
    at: usize,
    reference: &Ptr,
) -> Option<WalkedEntity> {
    let read = reader.trace.iter().rev();
    let mut read = read.take_while(|object| object.at > at);
    if read.any(|object| &*object.class == "moContextChainComponent_c") {
        return None;
    }
    turned_axis(reference)
}

/// The feature whose temporary axis the reference `reference` (`moTempAxisRef_w`) names.
pub(super) fn turned_axis(reference: &Ptr) -> Option<WalkedEntity> {
    if reference.obj_class() != Some("moTempAxisRef_w") {
        return None;
    }
    let value = reference.value()?;
    let component = match value.as_list() {
        Some(values) => values.first()?,
        None => value,
    };
    let V::Ptr(component) = component else {
        return None;
    };
    if component.obj_class() != Some("moCompBodyFeature_c") {
        return None;
    }
    let feature = component.value()?.get("fid").as_int()?;
    u32::try_from(feature).ok().map(WalkedEntity::Axis)
}

fn pattern_fields(
    reader: &mut Reader<'_>,
    class: &str,
    count: V,
    long: bool,
    body_ids: Option<&[V]>,
    skipped_items: Option<&Ptr>,
) -> Res<V> {
    if class == "moTablePattern_c" {
        return super::table_pattern::table_pattern_fields(reader, count, skipped_items);
    }
    display_objects(reader)?;
    if class == "moLPattern_c" {
        let flags = linear_pattern_reverse(reader)?;
        reader.note_pattern_reverse(flags);
        let first = reader.p;
        let d1 = reader.ptr(None)?;
        let entity = reader
            .entity_from(first)
            .or_else(|| own_turned_axis(reader, first, &d1));
        reader.note_pattern_direction(0, entity);
        item1(reader, &d1)?;
        axistail(reader)?;
        if reader.zeros(reader.p, 4) && reader.p.checked_add(4).is_some_and(|at| objat(reader, at))
        {
            reader.skip(4);
        }
        let second = reader.p;
        let d2 = reader.ptr(None)?;
        if d2.is_obj() {
            let entity = reader
                .entity_from(second)
                .or_else(|| own_turned_axis(reader, second, &d2));
            reader.note_pattern_direction(1, entity);
            axistail(reader)?;
        }
        if linear_pattern_ends(reader, &d2) {
            reader.skip(1);
            return Ok(count);
        }
        let flagged = linear_pattern_flagged(reader, &d2);
        let lead = (LPATTERN_FLAGS_LEAD..LPATTERN_FLAGS_REACH).find(|&z| {
            let Some(at) = reader.p.checked_add(z) else {
                return false;
            };
            let Some(zeros_at) = at.checked_add(8) else {
                return false;
            };
            reader.zeros(reader.p, z)
                && reader.eq(at, &[1, 0, 0, 0, 1, 0, 0, 0])
                && reader.zeros(zeros_at, 12)
        });
        let short = (LPATTERN_FLAGS_LEAD..LPATTERN_FLAGS_REACH).find(|&z| {
            let Some(at) = reader.p.checked_add(z) else {
                return false;
            };
            let Some(zeros_at) = at.checked_add(4) else {
                return false;
            };
            let Some(obj_at) = at.checked_add(LPATTERN_SHORT_FLAGS) else {
                return false;
            };
            reader.zeros(reader.p, z)
                && reader.eq(at, &[1, 0, 0, 0])
                && reader.zeros(zeros_at, 12)
                && objat(reader, obj_at)
        });
        let zero_words = (long && lead.is_none() && short.is_none())
            .then(|| {
                (LPATTERN_FLAGS_LEAD..LPATTERN_FLAGS_REACH).find(|&z| {
                    let Some(len) = z.checked_add(20) else {
                        return false;
                    };
                    let Some(obj_at) = reader.p.checked_add(len) else {
                        return false;
                    };
                    reader.zeros(reader.p, len) && objat(reader, obj_at)
                })
            })
            .flatten();
        if let Some(z) = zero_words {
            // A pattern with the longer block can write the two u32 words as zero.
            let skip = z.checked_add(20).ok_or_else(|| bad("lpattern skip"))?;
            reader.skip(skip);
        } else if flagged {
            reader.layout_assumptions.push(
                "linear pattern: assume a flag byte `1` stands behind the second direction's axis"
                    .to_owned(),
            );
            reader.skip(LPATTERN_FLAGGED_WORDS);
        } else if let (None, Some(z)) = (lead, short) {
            let skip = z
                .checked_add(LPATTERN_SHORT_FLAGS)
                .ok_or_else(|| bad("lpattern skip"))?;
            reader.skip(skip);
        } else {
            let Some(lead) = lead else {
                return Err(bad(format!("lpattern 1 1 at +{}", reader.p)));
            };
            let skip = lead.checked_add(20).ok_or_else(|| bad("lpattern skip"))?;
            reader.skip(skip);
        }
        display_objects(reader)?;
        let zeros_ = reader.zero_run(reader.p, usize::MAX);
        if reader.p.checked_add(zeros_) == Some(reader.len())
            || zeros_ == 9
            || (matches!(zeros_, 8 | 12 | 13)
                && reader
                    .p
                    .checked_add(zeros_)
                    .is_some_and(|at| objat(reader, at)))
        {
            reader.skip(zeros_);
            return Ok(count);
        }
        return Err(bad(format!("lpattern end {zeros_}")));
    }
    if class == "moCirPattern_c" {
        // A favourite handle's zero bytes can take the u16 `0` before a
        // temporary axis.
        let taken = reader
            .p
            .checked_sub(2)
            .is_some_and(|at| reader.zeros(at, 2))
            && isclass(reader, reader.p, &["moTempAxisRef_w"])?;
        if !taken && cirpattern_axis_lead(reader) != 0 {
            reader.expect_bytes(&[0, 0], "cirpattern u16 0")?;
        }
        if reader.zeros(reader.p, 4) && reader.p.checked_add(4).is_some_and(|at| objat(reader, at))
        {
            reader.skip(4);
        }
        let axis_at = reader.p;
        let ax = reader.ptr(None)?;
        let axis_entity = reader.entity_from(axis_at);
        item1(reader, &ax)?;
        let z = reader.zero_run(reader.p, PATTERN_END_GAP);
        let held_axis =
            z < PATTERN_END_GAP && reader.p.checked_add(z).is_some_and(|at| objat(reader, at));
        if held_axis {
            if let Some(V::List(read)) = ax.value() {
                if let [_, values @ V::List(_)] = read.as_slice() {
                    reader.note_pattern_axis(values, 0, false);
                }
            }
            if !ax.is_null() {
                reader.note_pattern_axis_reference(axis_at, axis_entity.clone());
            }
            reader.skip(z);
            if !isclass(reader, reader.p, DISPLAY)? {
                return Ok(count);
            }
            display_objects(reader)?;
            while reader.byte(reader.p)? <= 1
                && match reader.p.checked_add(1) {
                    Some(at) => isclass(reader, at, DISPLAY)?,
                    None => false,
                }
            {
                reader.skip(1);
                display_objects(reader)?;
            }
        }
        if !held_axis && !cirpattern_end_at(reader, reader.p)? {
            let tail = axistail(reader)?;
            let flag = reader.u8()?;
            if flag > 1 {
                return Err(bad("cirpattern flag byte"));
            }
            reader.note_pattern_axis(&tail, flag, ax.class() == Some("moLineRef_w"));
            if !ax.is_null() {
                reader.note_pattern_axis_reference(axis_at, axis_entity.clone());
            }
            display_objects(reader)?;
            while reader.byte(reader.p)? <= 1
                && match reader.p.checked_add(1) {
                    Some(at) => isclass(reader, at, DISPLAY)?,
                    None => false,
                }
            {
                reader.skip(1);
                display_objects(reader)?;
            }
        }
        if let Some(ids) = body_ids {
            if let Some(end) = pattern_body_end(reader, ids)? {
                reader.note_pattern_body_end(end);
                return Ok(count);
            }
        }
        if !cirpattern_end_at(reader, reader.p)? {
            if let Some(overlap_at) = reader.p.checked_sub(CIRPATTERN_END_OVERLAP) {
                if cirpattern_end_at(reader, overlap_at)? {
                    // The last display object's tail read the end block's first bytes.
                    reader.p = overlap_at;
                }
            }
        }
        let compact = !cirpattern_end_at(reader, reader.p)?
            && reader.zeros(reader.p, 2)
            && reader
                .p
                .checked_add(2)
                .is_some_and(|at| reader.eq(at, &[1, 0, 0]));
        if !compact && !cirpattern_end_at(reader, reader.p)? && reader.zeros(reader.p, 2) {
            reader.skip(2);
        }
        if !compact && !cirpattern_end_at(reader, reader.p)? {
            let short = (CIRPATTERN_FLAGS_MIN..=CIRPATTERN_FLAGS_MAX).find(|&z| {
                let Some(end) = z
                    .checked_add(CIRPATTERN_VALUES)
                    .and_then(|off| reader.p.checked_add(off))
                else {
                    return false;
                };
                reader.slice(reader.p, z).iter().all(|&b| b <= 1) && objat(reader, end)
            });
            let Some(z) = short else {
                return Err(bad(format!("cirpattern end at +{}", reader.p)));
            };
            reader.skip(z);
            for _ in 0..CIRPATTERN_VALUE_COUNT {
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
        let triple_count = triples
            .checked_mul(3)
            .ok_or_else(|| bad("cirpattern instance triple count"))?;
        u32s(reader, triple_count)?;
        let singles = reader.u32()?;
        if singles > PATTERN_INSTANCE_LIMIT {
            return Err(bad("cirpattern instance count"));
        }
        u32s(reader, singles)?;
        if !objat(reader, reader.p)
            && reader.p < reader.len()
            && (reader.zeros(reader.p, 8)
                || reader
                    .p
                    .checked_add(CIRPATTERN_VALUES)
                    .is_some_and(|at| objat(reader, at)))
        {
            for _ in 0..CIRPATTERN_VALUE_COUNT {
                reader.f64()?;
            }
        } else if reader.p.checked_add(52) == Some(reader.len()) {
            reader.skip(52);
        }
        return Ok(count);
    }
    if class == "moMirrorPattern_c" {
        let site = reader.p;
        let pl = super::super::with_flag(
            reader,
            |st| st.sk.mirror(),
            |st, v| st.sk.set_mirror(v),
            true,
            |r| r.ptr(Some(&["moCompRefPlane_c", "moCompFace_c"])),
        )?;
        reader.note_pattern_mirror_plane(site, &pl);
        if let (V::Str(name), Some(plane)) = (count.get("name"), reader.entity_from(site)) {
            reader.mirrors.push(WalkedMirror {
                name: name.clone(),
                plane,
                stored_plane: None,
            });
        }
        if pl.obj_class() == Some("moCompFace_c") {
            // The face's handle block and plane values up to the next named object.
            let reach = reader
                .p
                .checked_add(MIRROR_FACE_HANDLE_REACH)
                .ok_or_else(|| bad(format!("mirror face plane at +{}", reader.p)))?;
            let Some(next) = reader
                .find(&M12345[..8], reader.p, reach)
                .map(|run| next_named_object(reader, run, MIRROR_FACE_VALUES_REACH))
                .transpose()?
                .flatten()
            else {
                return Err(bad(format!("mirror face plane at +{}", reader.p)));
            };
            reader.jump(next)?;
        }
        return Ok(count);
    }
    Err(bad("pattern form not read (EV-17)"))
}

const MIRROR_FACE_HANDLE_REACH: usize = 128;
const MIRROR_FACE_VALUES_REACH: usize = 512;

/// The reverse-flags record of a linear pattern, whose start can stand four
/// bytes before the position the display objects leave: its u32 and its zero
/// bytes then stand before that position, its separator at it, and the first
/// direction's reference follows the separator.
pub(super) fn linear_pattern_reverse(reader: &mut Reader<'_>) -> Res<u32> {
    use crate::layout::linear_pattern_reverse_flags as flags;
    const LEAD: usize = flags::LEN - flags::SEPARATOR_VALUE.len();
    let at = reader.p;
    if let (Some(word_at), Some(end), Some(sep_end)) = (
        at.checked_sub(LEAD),
        at.checked_add(LEAD),
        at.checked_add(flags::SEPARATOR_VALUE.len()),
    ) {
        if end <= reader.len()
            && reader.zeros(at, flags::SEPARATOR_VALUE.len())
            && reader.pu16(sep_end)? == 0xffff
        {
            let word = reader.pu32(word_at)?;
            if crate::carchive::reader::pattern_reverse_flags(word.to_le_bytes()).is_some() {
                reader.layout_assumptions.push(format!(
                    "linear pattern: assume the reverse-flags record starts {LEAD} bytes before the \
                     position its display objects leave"
                ));
                reader.skip(flags::SEPARATOR_VALUE.len());
                return Ok(word);
            }
        }
    }
    let word = reader.u32()?;
    reader.expect_bytes(&[0, 0], "lpattern u16 0")?;
    Ok(word)
}

/// Whether a linear pattern below [`LPATTERN_WORDS_VERSION`] ends one zero byte behind its null
/// second direction `second`: the stream ends there, or the next object opens.
fn linear_pattern_ends(r: &Reader<'_>, second: &Ptr) -> bool {
    matches!(second, Ptr::Null)
        && ver_or(r, u32::MAX) < LPATTERN_WORDS_VERSION
        && r.zeros(r.p, 1)
        && r.p
            .checked_add(1)
            .is_some_and(|end| end == r.len() || objat(r, end))
}

/// The bytes of a linear pattern's flag byte, its twelve zero bytes, its two u32 `1` and the twelve
/// zero bytes behind them.
const LPATTERN_FLAGGED_WORDS: usize = 33;

/// Whether the flag byte `1` stands in place of the first of the thirteen zero bytes behind the
/// second direction `second`. An object follows the words of this form.
fn linear_pattern_flagged(r: &Reader<'_>, second: &Ptr) -> bool {
    const WORDS: [u8; 21] = [
        1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0,
    ];
    let Some(zeros_at) = r.p.checked_add(WORDS.len()) else {
        return false;
    };
    let Some(end) = r.p.checked_add(LPATTERN_FLAGGED_WORDS) else {
        return false;
    };
    second.is_obj() && r.eq(r.p, &WORDS) && r.zeros(zeros_at, 12) && objat(r, end)
}

fn display_objects(r: &mut Reader<'_>) -> Res<()> {
    each_display(r, |r, p| item1(r, &p).map(|_| ()))
}

/// Whether a circular pattern's instance block opens at `at`: u32 `0` or `1`,
/// a byte `0` or `1` and the bytes `01 00 00`.
fn cirpattern_end_at(r: &Reader<'_>, at: usize) -> Res<bool> {
    let Some(end) = at.checked_add(8) else {
        return Ok(false);
    };
    let Some(flag_at) = at.checked_add(4) else {
        return Ok(false);
    };
    let Some(bytes_at) = at.checked_add(5) else {
        return Ok(false);
    };
    Ok(end <= r.len() && r.pu32(at)? <= 1 && r.byte(flag_at)? <= 1 && r.eq(bytes_at, &[1, 0, 0]))
}

const CIRPATTERN_END_OVERLAP: usize = 3;

const CIRPATTERN_FLAGS_MIN: usize = 8;
const CIRPATTERN_FLAGS_MAX: usize = 16;

const CIRPATTERN_VALUES: usize = 48;
const CIRPATTERN_VALUE_COUNT: usize = CIRPATTERN_VALUES / 8;

#[cfg(test)]
mod tests {
    use super::*;
    use cadmpeg_core::decode::test_support::service_decode_context;
    use std::collections::HashMap;

    /// `docs/formats/sldprt.md`, feature patterns: the block before the fourth `suObList`.
    #[test]
    fn the_fourth_list_tells_the_length_of_a_pattern_block() {
        for (class, at, length, flagged, long) in [
            ("moLPattern_c", 192, 192, false, false),
            ("moLPattern_c", 228, 228, false, true),
            ("moLPattern_c", 233, 233, true, true),
            ("moLPattern_c", 200, 192, false, false),
            ("moCirPattern_c", 228, 228, false, false),
            ("moCirPattern_c", 233, 233, true, false),
            ("moMirrorPattern_c", 228, 192, false, false),
            ("moMirrorPattern_c", 197, 197, true, false),
        ] {
            let mut bytes = vec![0; at];
            bytes.extend([1, 0x80]);
            bytes.resize(256, 0);
            let ctx = service_decode_context();
            let known = HashMap::from([(1, "suObList".into())]);
            let reader = Reader::new(&ctx, &bytes, 0, known, 2, None);
            let block = pattern_block(&reader, class);
            assert_eq!(
                (block.length, block.flagged, block.long),
                (length, flagged, long),
                "{class} {at}"
            );
        }
    }

    /// `docs/formats/sldprt.md`, feature patterns: the bytes before the plane of a mirror pattern.
    #[test]
    fn the_plane_of_a_mirror_pattern_follows_a_flag_byte_of_one_or_zero() {
        let plane = [2, 0x80];
        let earlier = [[0; 13].as_slice(), &plane].concat();
        let flag = |byte: u8| [[0; 11].as_slice(), &[byte, 0, 0], &plane].concat();
        for (lead, end) in [(earlier, 13), (flag(0), 14), (flag(1), 14)] {
            let mut bytes = lead;
            bytes.resize(64, 0);
            let ctx = service_decode_context();
            let known = HashMap::from([(2, "moCompRefPlane_c".into())]);
            let mut reader = Reader::new(&ctx, &bytes, 0, known, 3, None);
            pattern_list_end(&mut reader, "moMirrorPattern_c").expect("the bytes before the plane");
            assert_eq!(reader.p, end);
        }
    }

    /// `docs/formats/sldprt.md`, feature patterns: the line of a direction that a plane gives.
    #[test]
    fn a_linear_pattern_reads_the_line_of_a_plane_that_gives_its_direction() {
        let mut bytes = [0xc7, 0xcf, 0xff, 0xff].repeat(3);
        bytes.extend(0_u32.to_le_bytes());
        bytes.extend(16_000_u32.to_le_bytes());
        bytes.extend([0; 12]);
        bytes.extend([0xff; 4]);
        for value in [0.0_f64, 2.0, 0.0, 0.25, 0.5, 0.0, 1.0, 0.0] {
            bytes.extend(value.to_le_bytes());
        }
        let end = bytes.len() + 1;
        bytes.resize(end + 15, 0);
        bytes.extend([1, 0, 0, 0, 1, 0, 0, 0]);
        bytes.resize(bytes.len() + 24, 0);
        let ctx = service_decode_context();
        for (owner, read) in [("moLPattern_c", true), ("moExtrusion_c", false)] {
            let mut reader = Reader::new(&ctx, &bytes, 0, HashMap::new(), 2, None);
            reader.open.push((owner.into(), 0));
            reader.open.push(("moLineRef_w".into(), 0));
            let tail = crate::carchive::rules::sketch::pattern_plane_line(&reader, 0);
            assert_eq!(tail.is_some(), read, "{owner}");
            let Some(tail) = tail else { continue };
            reader.p = tail;
            let values = axistail(&mut reader).expect("the line of the plane");
            let line = [2.0, 0.0, 0.25, 0.5, 0.0, 1.0, 0.0];
            assert_eq!(values.as_list(), Some(line.map(V::from).as_slice()));
            assert_eq!(reader.p, end);
        }
    }

    #[test]
    fn the_body_list_is_the_seeds_only_where_no_feature_is_a_seed() {
        let list = |entries| Ptr::Obj {
            class: "suObList".into(),
            value: V::List(entries),
        };
        let seed = Ptr::Ref {
            index: 9,
            class: None,
        };
        for (seeds, count, expected) in [
            (vec![], Some(1), Some((40, 1))),
            (vec![], None, None),
            (vec![V::from(seed)], Some(1), None),
        ] {
            let ctx = service_decode_context();
            let mut reader = Reader::new(&ctx, &[], 0, HashMap::new(), 0, None);
            reader.open.push(("moCirPattern_c".into(), 100));
            let seeds = list(seeds);
            reader.note_pattern_seeds(&seeds);
            note_body_seeds(&mut reader, &seeds, count, 40);
            assert_eq!(reader.pattern_seeds[0].body_sources, expected);
            assert_eq!(reader.layout_assumptions.is_empty(), expected.is_none());
        }
    }

    /// `docs/formats/sldprt.md`, feature patterns: what stands behind a linear pattern's directions.
    #[test]
    fn a_linear_pattern_can_end_or_write_a_flag_byte_behind_its_directions() {
        const NEXT: [u8; 2] = [1, 0x80];
        let second = || Ptr::Obj {
            class: "moLineRef_w".into(),
            value: V::None,
        };
        let read = |bytes: &[u8], version, second: &Ptr| {
            let ctx = service_decode_context();
            let known = HashMap::from([(1, "moNodeName_c".into())]);
            let reader = Reader::new(&ctx, bytes, 0, known, 2, version);
            (
                linear_pattern_ends(&reader, second),
                linear_pattern_flagged(&reader, second),
            )
        };
        let before = |zeros: usize| [vec![0; zeros], NEXT.to_vec()].concat();
        for (bytes, version, second, ends) in [
            (vec![0], Some(5000), Ptr::Null, true),
            (before(1), Some(5000), Ptr::Null, true),
            (before(1), Some(6000), Ptr::Null, false),
            (before(1), Some(14_000), Ptr::Null, false),
            (before(1), None, Ptr::Null, false),
            (before(1), Some(5000), second(), false),
            (before(2), Some(5000), Ptr::Null, false),
            (vec![0, 0], Some(5000), Ptr::Null, false),
        ] {
            let found = read(&bytes, version, &second);
            assert_eq!(found, (ends, false), "{bytes:?} {version:?}");
        }
        let words = |flag: u8, zeros: usize, after: usize| {
            let mut bytes = vec![flag];
            bytes.resize(1 + zeros, 0);
            bytes.extend([1, 0, 0, 0, 1, 0, 0, 0]);
            bytes.resize(bytes.len() + after, 0);
            bytes.extend(NEXT);
            bytes
        };
        for (bytes, second, flagged) in [
            (words(1, 12, 12), second(), true),
            (words(1, 12, 12), Ptr::Null, false),
            (words(0, 12, 12), second(), false),
            (words(2, 12, 12), second(), false),
            (words(1, 11, 12), second(), false),
            (words(1, 12, 11), second(), false),
        ] {
            let found = read(&bytes, Some(17_000), &second);
            assert_eq!(found, (false, flagged), "{bytes:?}");
        }
    }

    #[test]
    fn pattern_reverse_flags_accepts_only_bool_pairs_with_zero_high_bytes() {
        use crate::carchive::reader::pattern_reverse_flags;
        for (word, expected) in [
            ([0, 0, 0, 0], Some([false, false])),
            ([1, 0, 0, 0], Some([true, false])),
            ([0, 1, 0, 0], Some([false, true])),
            ([1, 1, 0, 0], Some([true, true])),
            ([2, 0, 0, 0], None),
            ([0, 2, 0, 0], None),
            ([0, 0, 1, 0], None),
            ([0, 0, 0, 1], None),
        ] {
            assert_eq!(pattern_reverse_flags(word), expected, "{word:?}");
        }
    }
}
