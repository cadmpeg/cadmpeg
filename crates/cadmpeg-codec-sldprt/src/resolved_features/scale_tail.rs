// SPDX-License-Identifier: Apache-2.0
//! The factors and the center of a `moScale_c` object (sldprt.md §2.3).
//!
//! The archive walk reads a tail it reaches. Each named scale the walk missed
//! is read from that object's interval. The first scale is the class
//! declaration. A later scale is the class tag, which the uniform factor
//! window of its own interval identifies. The interval runs from the byte
//! after the name to the next named object. A scale that ends its stream and
//! scales no body still gives its tail from the stream end when the interval
//! held no tail.

use crate::loss::SldprtLossCode;
use cadmpeg_core::decode::View;
use cadmpeg_ir::report::loss::LossNote;
use std::collections::{BTreeMap, BTreeSet};

use crate::carchive::reader::{Scale, ScaleCenter, ScaleTail};
use crate::layout::scale_body_reference as body_ref;
use crate::layout::scale_tail as layout;
use crate::records::{FeatureInputClass, FeatureInputLane, FeatureInputName};

/// The class of the scale feature.
const SCALE_CLASS: &str = "moScale_c";

/// The bytes from the first factor to the identifier count: three f64, the
/// center word, u16 `0`, and the u16 count of scaled bodies.
const FACTORS_TO_COUNT: usize = layout::LEN - layout::FACTORS;

/// A body written in place at the tail.
const BODY_CLASSES: &[&str] = &[
    "moCompSolidBody_c",
    "moCompSurfaceBody_c",
    "moCompAtomBody_c",
];

/// The most identifiers one body list holds.
const BODY_SELECTOR_IDS: u32 = 4096;

/// Zero bytes between two body lists, and the short gap before the next object.
const BODY_GAP: usize = 8;

/// Zero bytes after the last i32 `-1` when the list ends the stream.
const CLOSING_ZEROS: usize = 12;

/// Equal factors in this closed range mark a later class tag as `moScale_c`.
/// A declared `moScale_c` does not use the range.
const UNIFORM_FACTOR_MIN: f64 = 1e-4;
const UNIFORM_FACTOR_MAX: f64 = 1e5;

/// One parsed tail, before the body-list rule accepts it.
struct Tail {
    at: usize,
    lead: u32,
    factors: [f64; 3],
    center: ScaleCenter,
    bodies: u16,
}

/// How the interval of one named scale resolved.
enum IntervalRead {
    One {
        scale: Scale,
        /// The body list is read from references that repeat one class-tag pair.
        assumed: bool,
        /// The object's uniform factor window identifies it as a scale.
        tag_assumed: bool,
    },
    /// More than one tail had a body list. The factors stay unread.
    Several {
        /// The number of tails that accepted a body list.
        accepted: usize,
    },
    /// A tail was present and its body list stayed unread.
    Unread {
        /// The object's uniform factor window identifies it as a scale.
        tag_assumed: bool,
    },
}

/// The scaled bodies of one accepted tail.
enum BodyList {
    /// Bodies written in place, or an object pointer with an identifier list:
    /// the bytes carry no identity that the reader keeps.
    Stated,
    /// References that repeat one class-tag pair: the identities are read.
    References(Vec<u32>),
}

/// A named object in the stream.
struct NamedObject {
    name: String,
    /// The class tag, or the class declaration when the object opens its class.
    origin: usize,
    /// The first byte after the object's name.
    body: usize,
    /// The class tag before the name. Absent on the declaration that opens the class.
    tag: Option<u16>,
    declared_scale: bool,
}

/// The factors and the center of the `moScale_c` object named `name`, when
/// that object is the last object of the stream `payload` and scales no body.
///
/// The object ends after its identifier list, so the tail from the factors
/// has one length for each identifier count. The scale is that of the one
/// count whose center word, u16 `0`, u16 `0`, and count fields all fit; its
/// factors are finite and nonzero.
pub(crate) fn final_scale(
    payload: &[u8],
    classes: &[FeatureInputClass],
    names: &[FeatureInputName],
    name: &str,
) -> Option<Scale> {
    let last_class = classes.iter().max_by_key(|class| class.offset)?;
    let last_name = names.iter().max_by_key(|entry| entry.offset)?;
    if last_class.name != SCALE_CLASS
        || last_name.value != name
        || last_name.offset < last_class.offset
    {
        return None;
    }
    let mut fits = (0..payload.len() / 4).filter_map(|count| {
        let length = FACTORS_TO_COUNT + 4 + 4 * count;
        let start = payload.len().checked_sub(length)?;
        let at = |offset: usize| start + offset - layout::FACTORS;
        let center = ScaleCenter::from_word(View::u32_le_at(payload, at(layout::CENTER))?)?;
        let fixed = View::u16_le_at(payload, at(layout::ZERO)) == Some(0)
            && View::u16_le_at(payload, at(layout::BODY_COUNT)) == Some(0)
            && View::u32_le_at(payload, at(layout::LEN)) == u32::try_from(count).ok();
        if !fixed {
            return None;
        }
        let factors: [Option<f64>; 3] =
            std::array::from_fn(|index| View::f64_le_at(payload, start + index * 8));
        let [Some(x), Some(y), Some(z)] = factors else {
            return None;
        };
        [x, y, z]
            .iter()
            .all(|factor| factor.is_finite() && *factor != 0.0)
            .then_some(Scale {
                factors: [x, y, z],
                center,
                bodies: None,
            })
    });
    let first = fits.next()?;
    fits.next().is_none().then_some(first)
}

/// The scales of `lane` by feature name.
///
/// A name the walk read once keeps that reading. A name the walk read more
/// than once stays unread. Every other named `moScale_c` is read from its
/// interval. The stream-end tail is used when that interval held no tail.
pub(crate) fn lane_scales(
    walked: Vec<ScaleTail>,
    lane: &FeatureInputLane,
    losses: &mut Vec<LossNote>,
) -> Vec<(String, Scale)> {
    let mut named = BTreeMap::new();
    for tail in walked {
        if let Some(name) = tail.name {
            let entry = named.entry(name).or_insert((0usize, tail.scale.clone()));
            entry.0 += 1;
        }
    }
    let mut scales = Vec::new();
    for (name, (count, scale)) in &named {
        if *count == 1 {
            scales.push((name.clone(), scale.clone()));
        } else {
            losses.push(SldprtLossCode::FeatureScaleNameDuplicate.note(format!(
                "Scale name {name:?} occurs on {count} walked scale objects; factors and center are unread."
            )));
        }
    }
    let have: BTreeSet<String> = named.keys().cloned().collect();
    let mut ambiguous = BTreeSet::new();
    for (name, read) in interval_reads(&lane.native_payload, &lane.classes, &lane.names) {
        record(name, &read, &have, &mut ambiguous, losses, &mut scales);
    }
    if let Some(last) = lane.names.iter().max_by_key(|name| name.offset) {
        let already = scales.iter().any(|(name, _)| name == &last.value);
        if !have.contains(&last.value) && !ambiguous.contains(&last.value) && !already {
            let tail = final_scale(
                &lane.native_payload,
                &lane.classes,
                &lane.names,
                &last.value,
            );
            scales.extend(tail.map(|scale| (last.value.clone(), scale)));
        }
    }
    scales
}

/// The scale tails in `payload` whose names are absent from `have`.
///
/// An interval that holds several tails contributes nothing. An interval
/// whose body list stays unread charges `feature.scale-bodies-unread` and
/// contributes nothing.
pub(crate) fn interval_scales(
    payload: &[u8],
    classes: &[FeatureInputClass],
    names: &[FeatureInputName],
    have: &BTreeSet<String>,
    losses: &mut Vec<LossNote>,
) -> Vec<(String, Scale)> {
    let mut scales = Vec::new();
    let mut ambiguous = BTreeSet::new();
    for (name, read) in interval_reads(payload, classes, names) {
        record(name, &read, have, &mut ambiguous, losses, &mut scales);
    }
    scales
}

fn record(
    name: String,
    read: &IntervalRead,
    have: &BTreeSet<String>,
    ambiguous: &mut BTreeSet<String>,
    losses: &mut Vec<LossNote>,
    scales: &mut Vec<(String, Scale)>,
) {
    if have.contains(&name) {
        return;
    }
    match read {
        IntervalRead::One {
            scale,
            assumed,
            tag_assumed,
        } => {
            if *tag_assumed {
                losses.push(tag_assumed_note(&name));
            }
            if *assumed {
                losses.push(SldprtLossCode::FeatureScaleBodiesAssumed.note(format!(
                    "Scale name {name:?} body list is read from references that repeat one class-tag pair; factors, center and body identities are stored."
                )));
            }
            scales.push((name, scale.clone()));
        }
        IntervalRead::Several { accepted } => {
            losses.push(SldprtLossCode::FeatureScaleIntervalAmbiguous.note(format!(
                "Scale name {name:?} interval holds {accepted} accepted tails and states no factors of its own; the stream end states them where the object is the last of its stream."
            )));
        }
        IntervalRead::Unread { tag_assumed } => {
            if *tag_assumed {
                losses.push(tag_assumed_note(&name));
            }
            losses.push(SldprtLossCode::FeatureScaleBodiesUnread.note(format!(
                "Scale name {name:?} body list is unread; factors and center are not stored."
            )));
            ambiguous.insert(name);
        }
    }
}

/// The charge for a scale that only the uniform factor window of its interval
/// identifies.
fn tag_assumed_note(name: &str) -> LossNote {
    SldprtLossCode::FeatureScaleTagAssumed.note(format!(
        "Scale name {name:?} is a moScale_c object by the uniform factor window of its interval; no source names the class of its tag."
    ))
}

fn interval_reads(
    payload: &[u8],
    classes: &[FeatureInputClass],
    names: &[FeatureInputName],
) -> Vec<(String, IntervalRead)> {
    let objects = named_objects(payload, classes, names);
    let stream_declares_scale = objects.iter().any(|object| object.declared_scale);
    let mut reads = Vec::new();
    for object in &objects {
        let tagged_scale = !object.declared_scale
            && stream_declares_scale
            && later_scale_tag(payload, &objects, object);
        if !object.declared_scale && !tagged_scale {
            continue;
        }
        let end = interval_end(&objects, object.body, payload.len());
        if let Some(read) = read_interval(payload, classes, object.body, end, tagged_scale) {
            reads.push((object.name.clone(), read));
        }
    }
    reads
}

fn named_objects(
    payload: &[u8],
    classes: &[FeatureInputClass],
    names: &[FeatureInputName],
) -> Vec<NamedObject> {
    let mut objects: Vec<_> = names
        .iter()
        .filter_map(|entry| {
            object_bounds(payload, classes, entry).map(|(origin, body, tag, declared_scale)| {
                NamedObject {
                    name: entry.value.clone(),
                    origin,
                    body,
                    tag,
                    declared_scale,
                }
            })
        })
        .collect();
    objects.sort_by_key(|object| object.origin);
    objects
}

/// A class tag whose own interval holds a uniform lead word `1` inside
/// `UNIFORM_FACTOR_MIN` through `UNIFORM_FACTOR_MAX`.
///
/// The map counter is not on the lane, so no source names the class of a tag.
/// A tag is a later scale only when its own interval holds that tail, and the
/// identification carries [`SldprtLossCode::FeatureScaleTagAssumed`].
fn later_scale_tag(payload: &[u8], objects: &[NamedObject], object: &NamedObject) -> bool {
    if object.tag.is_none() {
        return false;
    }
    let end = interval_end(objects, object.body, payload.len());
    interval_has_uniform_lead(payload, object.body, end)
}

fn interval_end(objects: &[NamedObject], body: usize, len: usize) -> usize {
    objects
        .iter()
        .map(|object| object.origin)
        .filter(|origin| *origin > body)
        .min()
        .unwrap_or(len)
}

fn object_bounds(
    payload: &[u8],
    classes: &[FeatureInputClass],
    entry: &FeatureInputName,
) -> Option<(usize, usize, Option<u16>, bool)> {
    let name_at = usize::try_from(entry.offset).ok()?;
    let body = name_end(payload, name_at)?;
    if name_at >= 2 {
        if let Some(tag) = View::u16_le_at(payload, name_at - 2) {
            if super::is_class_token(tag) {
                return Some((name_at - 2, body, Some(tag), false));
            }
        }
    }
    let class = classes.iter().find(|class| {
        usize::try_from(class.offset)
            .ok()
            .and_then(|offset| declaration_end(class, offset))
            == Some(name_at)
    })?;
    let origin = usize::try_from(class.offset).ok()?;
    Some((origin, body, None, class.name == SCALE_CLASS))
}

fn declaration_end(class: &FeatureInputClass, offset: usize) -> Option<usize> {
    offset
        .checked_add(super::CLASS_MARKER.len())?
        .checked_add(2)?
        .checked_add(class.name.len())
}

fn name_end(payload: &[u8], name_at: usize) -> Option<usize> {
    let token = View::u16_le_at(payload, name_at)?;
    if !super::is_class_token(token) {
        return None;
    }
    if payload.get(name_at.checked_add(2)?..name_at.checked_add(5)?) != Some(&[0xff, 0xfe, 0xff]) {
        return None;
    }
    let units = usize::from(*payload.get(name_at.checked_add(5)?)?);
    if !(1..=128).contains(&units) {
        return None;
    }
    let end = name_at.checked_add(6)?.checked_add(units.checked_mul(2)?)?;
    (end <= payload.len()).then_some(end)
}

fn read_interval(
    payload: &[u8],
    classes: &[FeatureInputClass],
    start: usize,
    end: usize,
    tag_assumed: bool,
) -> Option<IntervalRead> {
    let last = end.checked_sub(layout::LEN - 1)?;
    if start >= last {
        return None;
    }
    let mut tails = Vec::new();
    for at in start..last {
        if let Some(tail) = parse_tail(payload, at) {
            tails.push(tail);
        }
    }
    // A lead word of 1 is the tail. A lead word of 0 is read when the
    // interval holds no lead word of 1, including when that lead word's
    // body list stays unread.
    if tails.iter().any(|tail| tail.lead == 1) {
        tails.retain(|tail| tail.lead == 1);
    }
    if tails.is_empty() {
        return None;
    }
    let accepted: Vec<_> = tails
        .iter()
        .filter_map(|tail| accept_bodies(payload, classes, tail, end).map(|list| (tail, list)))
        .collect();
    Some(match accepted.as_slice() {
        [] => IntervalRead::Unread { tag_assumed },
        [(tail, list)] => IntervalRead::One {
            scale: Scale {
                factors: tail.factors,
                center: tail.center,
                bodies: match list {
                    BodyList::Stated => None,
                    BodyList::References(ids) => Some(ids.clone()),
                },
            },
            assumed: matches!(list, BodyList::References(_)),
            tag_assumed,
        },
        accepted => IntervalRead::Several {
            accepted: accepted.len(),
        },
    })
}

fn interval_has_uniform_lead(payload: &[u8], start: usize, end: usize) -> bool {
    let Some(last) = end.checked_sub(layout::LEN - 1) else {
        return false;
    };
    if start >= last {
        return false;
    }
    (start..last).any(|at| {
        parse_tail(payload, at).is_some_and(|tail| tail.lead == 1 && uniform_scale(tail.factors))
    })
}

fn uniform_scale(factors: [f64; 3]) -> bool {
    let [x, y, z] = factors;
    x == y && y == z && (UNIFORM_FACTOR_MIN..=UNIFORM_FACTOR_MAX).contains(&x)
}

fn parse_tail(payload: &[u8], at: usize) -> Option<Tail> {
    if at.checked_add(layout::LEN)? > payload.len() {
        return None;
    }
    let lead = View::u32_le_at(payload, at)?;
    if lead > 1 {
        return None;
    }
    let mut factors = [0.0; 3];
    for (index, factor) in factors.iter_mut().enumerate() {
        *factor = View::f64_le_at(payload, at + layout::FACTORS + index * 8)?;
    }
    if !factors
        .iter()
        .all(|factor| factor.is_sign_positive() && factor.is_normal())
    {
        return None;
    }
    let center = ScaleCenter::from_word(View::u32_le_at(payload, at + layout::CENTER)?)?;
    if View::u16_le_at(payload, at + layout::ZERO)? != 0 {
        return None;
    }
    Some(Tail {
        at,
        lead,
        factors,
        center,
        bodies: View::u16_le_at(payload, at + layout::BODY_COUNT)?,
    })
}

fn accept_bodies(
    payload: &[u8],
    classes: &[FeatureInputClass],
    tail: &Tail,
    end: usize,
) -> Option<BodyList> {
    let tail_end = tail.at.checked_add(layout::LEN)?;
    if tail_end > end {
        return None;
    }
    if tail.bodies == 0 {
        return (tail_end == end || identifier_list(payload, tail_end, end, true) == Some(end))
            .then_some(BodyList::Stated);
    }
    if inplace_bodies(classes, tail.at, end) == Some(tail.bodies) {
        return Some(BodyList::Stated);
    }
    if body_lists(payload, tail_end, tail.bodies, end) {
        return Some(BodyList::Stated);
    }
    tagged_references(payload, tail_end, tail.bodies, end).map(BodyList::References)
}

/// Body classes that start at the tail and do not pass `end`. The class list
/// carries no order, so the run is counted in offset order. `None` when the
/// bytes there are not an in-place body class.
fn inplace_bodies(classes: &[FeatureInputClass], tail_at: usize, end: usize) -> Option<u16> {
    let start = u64::try_from(tail_at.checked_add(layout::LEN)?).ok()?;
    let limit = u64::try_from(end).ok()?;
    let mut run: Vec<(u64, &str)> = classes
        .iter()
        .filter(|class| class.offset >= start && class.offset <= limit)
        .map(|class| (class.offset, class.name.as_str()))
        .collect();
    run.sort_unstable();
    let mut count = 0u16;
    let mut open = false;
    for (offset, name) in run {
        if !open {
            if offset != start || !BODY_CLASSES.contains(&name) {
                return None;
            }
            open = true;
        } else if !BODY_CLASSES.contains(&name) {
            break;
        }
        count = count.checked_add(1)?;
    }
    open.then_some(count)
}

fn body_lists(payload: &[u8], mut at: usize, bodies: u16, end: usize) -> bool {
    if bodies == 0 || u32::from(bodies) > BODY_SELECTOR_IDS {
        return false;
    }
    for index in 0..bodies {
        let Some(after_pointer) = skip_pointer(payload, at, end) else {
            return false;
        };
        let Some(next) = identifier_list(payload, after_pointer, end, index + 1 == bodies) else {
            return false;
        };
        at = next;
    }
    at == end
}

/// The tag of one body pointer: a null, a class declaration's header, a long
/// tag, or a short tag. The object's own bytes stay in the stream.
fn skip_pointer(payload: &[u8], at: usize, end: usize) -> Option<usize> {
    let tag = View::u16_le_at(payload, at)?;
    let next = at.checked_add(2)?;
    if next > end {
        return None;
    }
    if tag == 0 {
        return Some(next);
    }
    if tag == u16::MAX {
        let schema = View::u16_le_at(payload, next)?;
        if schema > 1 {
            return None;
        }
        let len = usize::from(View::u16_le_at(payload, next.checked_add(2)?)?);
        let name_end = next.checked_add(4)?.checked_add(len)?;
        return (name_end <= end).then_some(name_end);
    }
    if tag == 0x7fff {
        let word = View::u32_le_at(payload, next)?;
        if (word & 0x8000_0000) == 0 {
            return None;
        }
        let long = next.checked_add(4)?;
        return (long <= end).then_some(long);
    }
    Some(next)
}

/// One identifier list and its closing bytes. The cursor stops at `end`, or
/// after the eight-byte gap when a further body follows.
fn identifier_list(payload: &[u8], at: usize, end: usize, last: bool) -> Option<usize> {
    let count = View::u32_le_at(payload, at)?;
    if count > BODY_SELECTOR_IDS {
        return None;
    }
    let width = usize::try_from(count).ok()?.checked_mul(4)?;
    let mut cursor = at.checked_add(4)?.checked_add(width)?;
    if cursor > end {
        return None;
    }
    if last && cursor == end && end == payload.len() {
        return Some(cursor);
    }
    if View::u32_le_at(payload, cursor)? != u32::MAX {
        return None;
    }
    cursor = cursor.checked_add(4)?;
    if !last {
        let gap_end = cursor.checked_add(BODY_GAP)?;
        if gap_end > end || !zeros(payload, cursor, BODY_GAP) {
            return None;
        }
        return Some(gap_end);
    }
    if cursor.checked_add(BODY_GAP) == Some(end) && zeros(payload, cursor, BODY_GAP) {
        return Some(end);
    }
    if cursor.checked_add(CLOSING_ZEROS) == Some(end) && zeros(payload, cursor, CLOSING_ZEROS) {
        return Some(end);
    }
    None
}

/// The identities of a body list written as that many references of one
/// class-tag pair.
///
/// The first reference starts at the body count. A later reference is any later
/// copy of that same tag pair in the interval. Each identity occurs earlier in
/// the stream, as many times as the references carry it, in the nineteen-byte
/// head of a reference; the class tags of that earlier head can differ.
fn tagged_references(payload: &[u8], at: usize, bodies: u16, end: usize) -> Option<Vec<u32>> {
    let ids = reference_run(payload, at, bodies, end)?;
    let earlier = identity_heads(payload, at);
    let mut wanted: BTreeMap<u32, usize> = BTreeMap::new();
    for id in &ids {
        *wanted.entry(*id).or_default() += 1;
    }
    wanted
        .iter()
        .all(|(id, count)| earlier.get(id).is_some_and(|seen| seen >= count))
        .then_some(ids)
}

fn reference_run(payload: &[u8], at: usize, bodies: u16, end: usize) -> Option<Vec<u32>> {
    if bodies == 0 || u32::from(bodies) > BODY_SELECTOR_IDS {
        return None;
    }
    let (body_tag, child_tag, first) = reference_at(payload, at, end)?;
    let mut ids = vec![first];
    let mut cursor = at.checked_add(body_ref::LEN)?;
    while ids.len() <= usize::from(bodies) {
        let last = end.checked_sub(body_ref::LEN)?;
        if cursor > last {
            break;
        }
        if let Some((tag, child, id)) = reference_at(payload, cursor, end) {
            if tag == body_tag && child == child_tag {
                ids.push(id);
                cursor = cursor.checked_add(body_ref::LEN)?;
                continue;
            }
        }
        cursor = cursor.checked_add(1)?;
    }
    (ids.len() == usize::from(bodies)).then_some(ids)
}

fn reference_at(payload: &[u8], at: usize, end: usize) -> Option<(u16, u16, u32)> {
    let record_end = at.checked_add(body_ref::LEN)?;
    if record_end > end {
        return None;
    }
    let (body_tag, child_tag, id) = head_at(payload, at)?;
    let zeros = payload.get(at + body_ref::ZEROS..at + body_ref::SENTINEL)?;
    if zeros != body_ref::ZEROS_VALUE.as_slice() {
        return None;
    }
    let sentinel = payload.get(at + body_ref::SENTINEL..record_end)?;
    (sentinel == body_ref::SENTINEL_VALUE.as_slice()).then_some((body_tag, child_tag, id))
}

/// Class tags, u32 `2`, three zero bytes, and a repeated nonzero identity.
fn head_at(payload: &[u8], at: usize) -> Option<(u16, u16, u32)> {
    let body_tag = View::u16_le_at(payload, at + body_ref::BODY_TAG)?;
    let child_tag = View::u16_le_at(payload, at + body_ref::CHILD_TAG)?;
    if !super::is_class_token(body_tag) || !super::is_class_token(child_tag) {
        return None;
    }
    if View::u32_le_at(payload, at + body_ref::FORM)? != body_ref::FORM_VALUE {
        return None;
    }
    let flags = payload.get(at + body_ref::FLAGS..at + body_ref::IDENTITY)?;
    if flags != body_ref::FLAGS_VALUE.as_slice() {
        return None;
    }
    let id = View::u32_le_at(payload, at + body_ref::IDENTITY)?;
    if id == 0 || id == u32::MAX || View::u32_le_at(payload, at + body_ref::IDENTITY_COPY)? != id {
        return None;
    }
    Some((body_tag, child_tag, id))
}

/// The number of times each identity of a reference head occurs before
/// `before`.
fn identity_heads(payload: &[u8], before: usize) -> BTreeMap<u32, usize> {
    let mut found = BTreeMap::new();
    let head = body_ref::IDENTITY_COPY + 4;
    let Some(last) = before.checked_sub(head) else {
        return found;
    };
    for at in 0..=last {
        if let Some((_, _, id)) = head_at(payload, at) {
            *found.entry(id).or_default() += 1;
        }
    }
    found
}

fn zeros(payload: &[u8], at: usize, len: usize) -> bool {
    let Some(end) = at.checked_add(len) else {
        return false;
    };
    payload
        .get(at..end)
        .is_some_and(|bytes| bytes.iter().all(|byte| *byte == 0))
}

/// Records each scale on the one history feature of its name: the factors in
/// the `ScaleFactors` property, the center in the `ScaleCenter` property, and
/// the identities of the scaled bodies, when the reader kept them, in the
/// `ScaleBodyIds` property.
pub(crate) fn store_scales(
    scales: Vec<(String, Scale)>,
    histories: &mut [crate::records::FeatureHistory],
) {
    for (name, scale) in scales {
        let mut features = histories
            .iter_mut()
            .flat_map(|history| &mut history.features)
            .filter(|feature| feature.name == name);
        if let Some(feature) = features.next().filter(|_| features.next().is_none()) {
            let [x, y, z] = scale.factors;
            feature.properties.insert(
                cadmpeg_core::nonblank_literal!("ScaleFactors"),
                format!("{x},{y},{z}"),
            );
            feature.properties.insert(
                cadmpeg_core::nonblank_literal!("ScaleCenter"),
                scale.center.property().to_owned(),
            );
            if let Some(bodies) = &scale.bodies {
                feature.properties.insert(
                    cadmpeg_core::nonblank_literal!("ScaleBodyIds"),
                    bodies
                        .iter()
                        .map(u32::to_string)
                        .collect::<Vec<_>>()
                        .join(","),
                );
            }
        }
    }
}

#[cfg(test)]
mod tests;
