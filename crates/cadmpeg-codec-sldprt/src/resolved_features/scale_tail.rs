// SPDX-License-Identifier: Apache-2.0
//! The factors and the center of a `moScale_c` object (sldprt.md §2.3).
//!
//! The archive walk reads a tail it reaches. A tail the walk does not reach
//! is read from the scale object's own interval. A scale that ends its stream
//! and scales no body still gives its tail from the stream end when the
//! interval does not.

use crate::loss::SldprtLossCode;
use cadmpeg_core::decode::View;
use cadmpeg_ir::report::loss::LossNote;
use std::collections::{BTreeMap, BTreeSet};

use crate::carchive::reader::{Scale, ScaleCenter, ScaleTail};
use crate::layout::scale_tail as layout;
use crate::records::{FeatureInputClass, FeatureInputLane, FeatureInputName};

/// The class of the scale feature.
const SCALE_CLASS: &str = "moScale_c";

/// The bytes from the first factor to the identifier count: three f64, the
/// center word, u16 `0`, and the u16 count of scaled bodies.
const FACTORS_TO_COUNT: usize = layout::LEN - layout::FACTORS;

/// Classes that belong to the scale object and do not end its interval.
const CHILD_CLASSES: &[&str] = &["moPerBodyChooserData_c", "moBBoxCenterData_c"];

/// A body written in place at the tail.
const BODY_CLASSES: &[&str] = &[
    "moCompSolidBody_c",
    "moCompSurfaceBody_c",
    "moCompAtomBody_c",
];

/// The most identifiers a body selector lists. A tail whose body references
/// are not readable cannot name more bodies than that.
const BODY_SELECTOR_IDS: u32 = 4096;

/// Bytes after a body count of zero: the identifier-count word, or nothing
/// when the next object starts at the tail.
const EMPTY_TAIL_SLACK: usize = 4;

/// One parsed tail, before the body-count rule accepts it.
struct Tail {
    at: usize,
    lead: u32,
    factors: [f64; 3],
    center: ScaleCenter,
    bodies: u16,
}

/// How many tails in the interval survived the body-count rule.
enum IntervalRead {
    One(Scale),
    Several,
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
            })
    });
    let first = fits.next()?;
    fits.next().is_none().then_some(first)
}

/// The scales of `lane` by feature name.
///
/// A name the walk read once keeps that reading. A name the walk read more
/// than once stays unread. Every other named `moScale_c` is read from its
/// interval. The stream-end tail is used only when that interval held no
/// candidate and did not hold several.
pub(crate) fn lane_scales(
    walked: Vec<ScaleTail>,
    lane: &FeatureInputLane,
    part_bodies: usize,
    losses: &mut Vec<LossNote>,
) -> Vec<(String, Scale)> {
    let mut named = BTreeMap::new();
    for tail in walked {
        if let Some(name) = tail.name {
            let entry = named.entry(name).or_insert((0usize, tail.scale));
            entry.0 += 1;
        }
    }
    let mut scales = Vec::new();
    for (name, (count, scale)) in &named {
        if *count == 1 {
            scales.push((name.clone(), *scale));
        } else {
            losses.push(SldprtLossCode::FeatureScaleNameDuplicate.note(format!(
                "Scale name {name:?} occurs on {count} walked scale objects; factors and center are unread."
            )));
        }
    }
    let mut ambiguous = BTreeSet::new();
    for (name, read) in interval_reads(
        &lane.native_payload,
        &lane.classes,
        &lane.names,
        part_bodies,
    ) {
        if named.contains_key(&name) {
            continue;
        }
        match read {
            IntervalRead::One(scale) => scales.push((name, scale)),
            IntervalRead::Several => {
                ambiguous.insert(name);
            }
        }
    }
    if let Some(last) = lane.names.iter().max_by_key(|name| name.offset) {
        let already = scales.iter().any(|(name, _)| name == &last.value);
        if !named.contains_key(&last.value) && !ambiguous.contains(&last.value) && !already {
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

/// The unique scale tails in `payload`, one per named `moScale_c`.
///
/// An interval that holds several tails contributes nothing. `part_bodies`
/// is the number of bodies the part's B-rep holds; a tail whose body list
/// cannot be read is kept only when its count does not exceed that number.
pub(crate) fn interval_scales(
    payload: &[u8],
    classes: &[FeatureInputClass],
    names: &[FeatureInputName],
    part_bodies: usize,
) -> Vec<(String, Scale)> {
    interval_reads(payload, classes, names, part_bodies)
        .into_iter()
        .filter_map(|(name, read)| match read {
            IntervalRead::One(scale) => Some((name, scale)),
            IntervalRead::Several => None,
        })
        .collect()
}

fn interval_reads(
    payload: &[u8],
    classes: &[FeatureInputClass],
    names: &[FeatureInputName],
    part_bodies: usize,
) -> Vec<(String, IntervalRead)> {
    let mut reads = Vec::new();
    for class in classes {
        let Some((name, start)) = named_scale(payload, class, names) else {
            continue;
        };
        let end = interval_end(classes, class.offset, payload.len());
        let mut kept = Vec::new();
        // An interval shorter than one tail holds no factors.
        let Some(last) = end.checked_sub(layout::LEN - 1) else {
            continue;
        };
        for at in start..last {
            let Some(tail) = parse_tail(payload, at) else {
                continue;
            };
            if accept_bodies(payload, classes, &tail, end, part_bodies) {
                kept.push(tail);
            }
        }
        if kept.iter().any(|tail| tail.lead == 1) {
            kept.retain(|tail| tail.lead == 1);
        }
        let read = match kept.as_slice() {
            [] => continue,
            [one] => IntervalRead::One(Scale {
                factors: one.factors,
                center: one.center,
            }),
            _ => IntervalRead::Several,
        };
        reads.push((name, read));
    }
    reads
}

/// The feature name and the first byte after it, when `class` is a named
/// `moScale_c`.
fn named_scale(
    payload: &[u8],
    class: &FeatureInputClass,
    names: &[FeatureInputName],
) -> Option<(String, usize)> {
    if class.name != SCALE_CLASS {
        return None;
    }
    let offset = usize::try_from(class.offset).ok()?;
    let decl_end = offset.checked_add(super::CLASS_MARKER.len() + 2 + class.name.len())?;
    let name = names
        .iter()
        .find(|name| u64::try_from(decl_end).ok() == Some(name.offset))?;
    let token = View::u16_le_at(payload, decl_end)?;
    if !super::is_class_token(token) {
        return None;
    }
    if payload.get(decl_end + 2..decl_end + 5) != Some(&[0xff, 0xfe, 0xff]) {
        return None;
    }
    let units = usize::from(*payload.get(decl_end + 5)?);
    if !(1..=128).contains(&units) {
        return None;
    }
    let start = decl_end.checked_add(6 + units.checked_mul(2)?)?;
    (start <= payload.len()).then_some((name.value.clone(), start))
}

/// The next class that is not a child of the scale, or the end of `len`.
fn interval_end(classes: &[FeatureInputClass], scale_at: u64, len: usize) -> usize {
    classes
        .iter()
        .filter(|class| class.offset > scale_at && !CHILD_CLASSES.contains(&class.name.as_str()))
        .filter_map(|class| usize::try_from(class.offset).ok())
        .min()
        .unwrap_or(len)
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
    part_bodies: usize,
) -> bool {
    if tail.bodies == 0 {
        // A zero count is the tail that ends the interval, within the slack.
        let Some(tail_end) = tail.at.checked_add(layout::LEN) else {
            return false;
        };
        let Some(gap) = end.checked_sub(tail_end) else {
            return false;
        };
        return gap <= EMPTY_TAIL_SLACK;
    }
    if let Some(refs) = inplace_bodies(classes, tail.at) {
        return refs == tail.bodies;
    }
    token_trailer(payload, tail.at + layout::LEN)
        && u32::from(tail.bodies) <= BODY_SELECTOR_IDS
        && usize::from(tail.bodies) <= part_bodies
}

/// Body classes that start at the tail. `None` when the bytes there are not
/// an in-place body class.
fn inplace_bodies(classes: &[FeatureInputClass], tail_at: usize) -> Option<u16> {
    let start = u64::try_from(tail_at + layout::LEN).ok()?;
    let mut count = 0u16;
    let mut open = false;
    for class in classes {
        if class.offset < start {
            continue;
        }
        if !open {
            if class.offset != start || !BODY_CLASSES.contains(&class.name.as_str()) {
                return None;
            }
            open = true;
        } else if !BODY_CLASSES.contains(&class.name.as_str()) {
            break;
        }
        count = count.checked_add(1)?;
    }
    open.then_some(count)
}

/// Two class tokens, the reference header whose body list this reader does
/// not parse.
fn token_trailer(payload: &[u8], at: usize) -> bool {
    let Some(first) = View::u16_le_at(payload, at) else {
        return false;
    };
    let Some(second) = View::u16_le_at(payload, at + 2) else {
        return false;
    };
    super::is_class_token(first) && super::is_class_token(second)
}

/// Records each scale on the one history feature of its name: the factors in
/// the `ScaleFactors` property and the center in the `ScaleCenter` property.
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
        }
    }
}

#[cfg(test)]
mod tests;
