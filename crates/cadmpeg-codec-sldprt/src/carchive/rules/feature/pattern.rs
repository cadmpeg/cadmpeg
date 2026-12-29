//! Feature patterns (`moLPattern_c`, `moCirPattern_c`, `moMirrorPattern_c`):
//! the seed and body lists, the instance blocks and the circular pattern's
//! axis tail.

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

const PATTERN_FLAG_ZEROS: usize = 11;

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

pub(super) struct PatternBlock {
    pub(super) length: usize,
    /// Whether the pattern writes the later form: a block of 197 bytes for a
    /// mirror pattern (192 in the earlier form), 233 for a circular pattern
    /// (228) and 233 for a linear pattern (192), and a flag byte `01` after the
    /// eleven zero bytes that follow the fourth `suObList`.
    pub(super) flagged: bool,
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
    for length in [earlier, later] {
        if isclass(reader, reader.p + length, &["suObList"]).unwrap_or(false) {
            return PatternBlock {
                length,
                flagged: length == later,
                body_ids: None,
                helper_byte: None,
            };
        }
    }
    PatternBlock {
        length: earlier,
        flagged: false,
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
                && isclass(reader, reader.p + flags.len(), &["moMatrixIndexHelper_c"])
                    .unwrap_or(false)
        }) else {
            return Err(bad("pattern body matrix helper"));
        };
        reader.skip(flags.len());
        reader.ptr(Some(&["moMatrixIndexHelper_c"]))?;
        let (second, _) = selector_with_zero_words(reader, "pattern body identifiers")?;
        let helper_byte = reader.u8()?;
        let mut block = pattern_block(reader, "moCirPattern_c");
        if !isclass(reader, reader.p + block.length, &["suObList"])? {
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
        let count = view
            .counted(
                u64::from(count),
                PATTERN_BODY_ROW_LEN + 4 * expected_ids.len(),
            )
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
        && isclass(reader, reader.p + 2, &["moCompSolidBody_c"])?
    {
        let n = reader.u16()?;
        for _ in 0..n {
            reader.ptr(Some(&["moCompSolidBody_c"]))?;
        }
        body_selector(reader)?;
        if reader.eq(reader.p, &[1, 0, 0, 0]) && isclass(reader, reader.p + 4, PMARK)? {
            reader.skip(4);
        }
    }
    let axis_list = reader.eq(reader.p, &[0, 0]) && isclass(reader, reader.p + 2, &["suObList"])?;
    if !isclass(reader, reader.p, PMARK)? && !axis_list {
        let Some(at) = (reader.p..reader.p + REVOLVE_HEAD_REACH)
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
    let skipped_items =
        if reader.eq(reader.p, &[1, 0, 0, 0]) && isclass(reader, reader.p + 4, &["suObArray"])? {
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
    reader.st.sk.set_body_list(true);
    let bodies_at = reader.p;
    let bodies = reader.ptr(Some(&["suObList"]));
    reader.st.sk.set_body_list(false);
    let body_count = pattern_body_count(&bodies?);
    let body_block = match (class, body_count) {
        ("moCirPattern_c", Some(count)) => pattern_body_block(reader, count)?,
        _ => None,
    };
    if class == "moCirPattern_c" {
        note_body_seeds(reader, &seeds, body_count, bodies_at);
    }
    let mut body_ids = None;
    let mut later = false;
    if let Some(block) = body_block {
        if let Some(helper_byte) = block.helper_byte {
            reader.note_pattern_body_helper(helper_byte);
        }
        body_ids = block.body_ids;
        reader.skip(block.length);
    } else if let Some(lead) = (0..=PATTERN_HELPER_LEAD)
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
        reader.jump(tail)?;
    } else if let PatternBlock {
        length,
        flagged: true,
        ..
    } = pattern_block(reader, class)
    {
        later = true;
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
            later,
            body_ids.as_deref(),
            skipped_items.as_ref(),
        );
    } else {
        let block = if class == "moCirPattern_c" { 228 } else { 192 };
        let short = (reader.p..reader.p + block)
            .find(|&q| pattern_list_at(reader, q).is_some_and(|z| z == 10));
        let flagged = (reader.p..reader.p + block + PATTERN_FLAG_REACH)
            .find(|&q| flagged_pattern_list_at(reader, q));
        reader.p = short.or(flagged).unwrap_or(reader.p + block);
    }
    reader.ptr(Some(&["suObList"]))?;
    pattern_list_end(reader, class)?;
    pattern_fields(
        reader,
        class,
        count,
        later,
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

/// The zero bytes behind a pattern's fourth `suObList`: eleven zero bytes, or
/// the flag byte `1` after them, or the four zero bytes that a display object
/// follows.
fn pattern_list_end(reader: &mut Reader<'_>, class: &str) -> Res<()> {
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
    later: bool,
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
        if reader.zeros(reader.p, 4) && objat(reader, reader.p + 4) {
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
        let zeros_ = reader.zero_run(reader.p, usize::MAX);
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
        // A favourite handle's zero bytes can take the u16 `0` before a
        // temporary axis.
        let taken = reader.p >= 2
            && reader.zeros(reader.p - 2, 2)
            && isclass(reader, reader.p, &["moTempAxisRef_w"])?;
        if !taken && cirpattern_axis_lead(reader) != 0 {
            reader.expect_bytes(&[0, 0], "cirpattern u16 0")?;
        }
        if reader.zeros(reader.p, 4) && objat(reader, reader.p + 4) {
            reader.skip(4);
        }
        let axis_at = reader.p;
        let ax = reader.ptr(None)?;
        let axis_entity = reader.entity_from(axis_at);
        item1(reader, &ax)?;
        let z = reader.zero_run(reader.p, PATTERN_END_GAP);
        let held_axis = z < PATTERN_END_GAP && objat(reader, reader.p + z);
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
            while reader.byte(reader.p)? <= 1 && isclass(reader, reader.p + 1, DISPLAY)? {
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
            while reader.byte(reader.p)? <= 1 && isclass(reader, reader.p + 1, DISPLAY)? {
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
        let pl = reader.ptr(Some(&["moCompRefPlane_c", "moCompFace_c"]));
        reader.st.sk.set_mirror(false);
        let pl = pl?;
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
            let Some(next) = reader
                .find(&M12345[..8], reader.p, reader.p + MIRROR_FACE_HANDLE_REACH)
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
    let lead = flags::LEN - flags::SEPARATOR_VALUE.len();
    let at = reader.p;
    if at >= lead
        && at + lead <= reader.len()
        && reader.zeros(at, flags::SEPARATOR_VALUE.len())
        && reader.pu16(at + flags::SEPARATOR_VALUE.len())? == 0xffff
    {
        let word = reader.pu32(at - lead)?;
        if crate::carchive::reader::pattern_reverse_flags(word.to_le_bytes()).is_some() {
            reader.layout_assumptions.push(format!(
                "linear pattern: assume the reverse-flags record starts {lead} bytes before the \
                 position its display objects leave"
            ));
            reader.skip(flags::SEPARATOR_VALUE.len());
            return Ok(word);
        }
    }
    let word = reader.u32()?;
    reader.expect_bytes(&[0, 0], "lpattern u16 0")?;
    Ok(word)
}

fn display_objects(r: &mut Reader<'_>) -> Res<()> {
    each_display(r, |r, p| item1(r, &p).map(|_| ()))
}

/// Whether a circular pattern's instance block opens at `at`: u32 `0` or `1`,
/// a byte `0` or `1` and the bytes `01 00 00`.
fn cirpattern_end_at(r: &Reader<'_>, at: usize) -> Res<bool> {
    Ok(at + 8 <= r.len() && r.pu32(at)? <= 1 && r.byte(at + 4)? <= 1 && r.eq(at + 5, &[1, 0, 0]))
}

const CIRPATTERN_END_OVERLAP: usize = 3;

const CIRPATTERN_FLAGS_MIN: usize = 8;
const CIRPATTERN_FLAGS_MAX: usize = 16;

const CIRPATTERN_VALUES: usize = 48;

#[cfg(test)]
mod tests {
    use super::*;
    use cadmpeg_core::decode::test_support::service_decode_context;
    use std::collections::HashMap;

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
