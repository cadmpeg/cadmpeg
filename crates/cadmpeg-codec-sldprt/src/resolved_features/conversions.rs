// SPDX-License-Identifier: Apache-2.0
//! The Convert to Sheet Metal feature (`moSolidToSheetMetal_c`) as its object
//! stream states it: the parameters in the `moCompSheetmetalFeat_c` that
//! follows its bend features, the fixed face, and the bends
//! (`docs/formats/sldprt.md` §2, sheet metal).

use std::collections::HashMap;

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;

use super::component_paths::is_profile_feature_object;
use super::is_class_token;
use super::terminations::declared_single_face_path;
use crate::records::{
    Feature, FeatureHistory, FeatureInputComponentPathEntry, FeatureInputLane, ObjectId,
};

pub(crate) const CONVERT_CLASS: &str = "moSolidToSheetMetal_c";
const BEND_CLASS: &str = "moOneBend_c";
const PARAMETERS_DECLARATION: &[u8] = b"\xff\xff\x01\x00\x16\x00moCompSheetmetalFeat_c";
const FACE_DECLARATION: &[u8] = b"\xff\xff\x01\x00\x11\x00moSingleFaceRef_w";
const BEND_DECLARATION: &[u8] = b"\xff\xff\x01\x00\x12\x00moSingleBendData_c";
const LINE_DECLARATION: &[u8] = b"\xff\xff\x01\x00\x0b\x00moLineRef_w";

/// The four f64 that follow the fixed face.
const FRAME: [f64; 4] = [-1.0, 1.0, 1.0, -1.0];
/// The bytes of one f64.
const F64_BYTES: usize = 8;
/// The bytes of one u32.
const U32_BYTES: usize = 4;
/// The bytes of one class token.
const TOKEN_BYTES: usize = 2;
/// The bytes from the end of the four f64 to the relief ratio: two u32 `0`
/// and one u32 whose meaning is not read.
const RATIO_AT: usize = 3 * U32_BYTES;
/// The bytes from the relief ratio to the bend count: the ratio, the default
/// radius, the default gap and a u32 `0`.
const COUNT_AT: usize = 3 * F64_BYTES + U32_BYTES;
/// The bytes from the end of the `moCompSheetmetalFeat_c` declaration to the
/// f64 thickness; the fixed face's class follows the thickness.
const THICKNESS_AT: usize = 111;
/// The bytes of a bend element's radius and flag.
const BEND_FIELDS: usize = F64_BYTES + U32_BYTES;
/// The most bends one conversion holds.
const BEND_CEILING: u32 = 1024;
/// The greatest length, in metres, of a stored thickness, radius or gap.
const LENGTH_CEILING: f64 = 1.0;
/// The radius a bend stores where it takes the default radius.
const DEFAULT_RADIUS: f64 = -1.0;

/// The radius of one stored bend.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum BendRadius {
    /// Flag `1` with radius `-1.0`: the conversion's default radius.
    Default,
    /// Flag `0` with its own radius, in metres.
    Own(f64),
}

/// What the object stream states of one conversion.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Conversion {
    /// The history record of the conversion.
    pub(crate) feature: String,
    /// What the lanes holding the object agree on, or `None`.
    pub(crate) stated: Option<Stated>,
}

/// The parameters a conversion stores.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Stated {
    /// The sheet thickness, in metres.
    pub(crate) thickness: f64,
    /// The default inner bend radius, in metres.
    pub(crate) radius: f64,
    /// The relief ratio that follows the four f64.
    pub(crate) relief_ratio: f64,
    /// The component path of the fixed face.
    pub(crate) fixed: Vec<FeatureInputComponentPathEntry>,
    /// The bends, in stream order.
    pub(crate) bends: Vec<BendRadius>,
}

/// The conversions of `histories`, with what the lanes of `lanes` that hold
/// each object agree on.
pub(crate) fn read(
    ctx: &DecodeContext<'_>,
    histories: &[FeatureHistory],
    lanes: &[FeatureInputLane],
) -> Result<Vec<Conversion>, CodecError> {
    let mut conversions = Vec::new();
    for history in histories {
        let by_source = sources(history);
        for feature in history
            .features
            .iter()
            .filter(|feature| feature.input_class.as_deref() == Some(CONVERT_CLASS))
        {
            let stated = match feature.source_value() {
                Some(source) => agreed(ctx, lanes, source, &by_source)?,
                None => None,
            };
            conversions.push(Conversion {
                feature: feature.id.clone(),
                stated,
            });
        }
    }
    Ok(conversions)
}

/// The reading of the lanes that hold the object `source`, where each reads
/// it and they agree.
fn agreed(
    ctx: &DecodeContext<'_>,
    lanes: &[FeatureInputLane],
    source: u32,
    by_source: &HashMap<u32, Option<&Feature>>,
) -> Result<Option<Stated>, CodecError> {
    let mut readings = Vec::new();
    for lane in lanes {
        let Some(window) = window(lane, source, by_source) else {
            continue;
        };
        readings.push(stated(ctx, &lane.native_payload, window)?.map(|(stated, _)| stated));
    }
    let Some((first, rest)) = readings.split_first() else {
        return Ok(None);
    };
    Ok(match first {
        Some(first) if rest.iter().all(|other| other.as_ref() == Some(first)) => {
            Some(first.clone())
        }
        _ => None,
    })
}

/// The bytes of `lane` from the object `source` to the next object of a
/// feature that is neither a bend nor a profile feature: the conversion
/// writes its parameters after its bends.
fn window(
    lane: &FeatureInputLane,
    source: u32,
    by_source: &HashMap<u32, Option<&Feature>>,
) -> Option<(usize, usize)> {
    let mut first = HashMap::<u32, u64>::new();
    for name in &lane.names {
        if let Some(id) = name.object_id.and_then(ObjectId::value) {
            first
                .entry(id)
                .and_modify(|offset| *offset = (*offset).min(name.offset))
                .or_insert(name.offset);
        }
    }
    let start = *first.get(&source)?;
    let mut order = first
        .into_iter()
        .map(|(id, offset)| (offset, id))
        .collect::<Vec<_>>();
    order.sort_unstable();
    let mut end = lane.native_payload.len();
    for &(offset, id) in order.iter().filter(|(offset, _)| *offset > start) {
        match by_source.get(&id) {
            Some(Some(feature))
                if feature.input_class.as_deref() == Some(BEND_CLASS)
                    || is_profile_feature_object(feature) => {}
            Some(_) => {
                end = usize::try_from(offset).ok()?;
                break;
            }
            None => {}
        }
    }
    Some((usize::try_from(start).ok()?, end))
}

/// The fixed face of the conversion `feature` in `lane`: the marker of its
/// component path, and the path.
pub(crate) fn fixed_face(
    ctx: &DecodeContext<'_>,
    histories: &[FeatureHistory],
    lane: &FeatureInputLane,
    feature: &Feature,
) -> Result<Option<(usize, Vec<FeatureInputComponentPathEntry>)>, CodecError> {
    let Some(source) = feature.source_value() else {
        return Ok(None);
    };
    let Some(history) = histories
        .iter()
        .find(|history| history.features.iter().any(|held| held.id == feature.id))
    else {
        return Ok(None);
    };
    let Some(window) = window(lane, source, &sources(history)) else {
        return Ok(None);
    };
    Ok(stated(ctx, &lane.native_payload, window)?.map(|(stated, marker)| (marker, stated.fixed)))
}

/// The feature of each object identifier of `history`, or `None` where
/// several features share it.
fn sources(history: &FeatureHistory) -> HashMap<u32, Option<&Feature>> {
    let mut by_source = HashMap::<u32, Option<&Feature>>::new();
    for feature in &history.features {
        if let Some(source) = feature.source_value() {
            by_source
                .entry(source)
                .and_modify(|slot| *slot = None)
                .or_insert(Some(feature));
        }
    }
    by_source
}

/// The parameters of the one `moCompSheetmetalFeat_c` that `payload`
/// declares between `start` and `end`, with the marker of the fixed face's
/// component path.
fn stated(
    ctx: &DecodeContext<'_>,
    payload: &[u8],
    (start, end): (usize, usize),
) -> Result<Option<(Stated, usize)>, CodecError> {
    let Some(window) = payload.get(start..end) else {
        return Ok(None);
    };
    let Some(parameters) = only(window, PARAMETERS_DECLARATION).map(|at| start + at) else {
        return Ok(None);
    };
    let parameters = parameters + PARAMETERS_DECLARATION.len();
    let thickness_at = parameters + THICKNESS_AT;
    let Some(thickness) = View::f64_le_at(payload, thickness_at).filter(|value| length(*value))
    else {
        return Ok(None);
    };
    let face = thickness_at + F64_BYTES;
    let Some(face_body) = class_end(payload, face, FACE_DECLARATION) else {
        return Ok(None);
    };
    let frame = FRAME
        .iter()
        .flat_map(|value| value.to_le_bytes())
        .collect::<Vec<_>>();
    let Some(after_face) = payload
        .get(face..end)
        .and_then(|bytes| memchr::memmem::find(bytes, &frame))
        .map(|at| face + at)
    else {
        return Ok(None);
    };
    let Some((marker, fixed)) = declared_single_face_path(ctx, payload, face_body, after_face)?
    else {
        return Ok(None);
    };
    let ratio_at = after_face + frame.len() + RATIO_AT;
    let tail = (|| {
        let relief_ratio = View::f64_le_at(payload, ratio_at)?;
        let radius = View::f64_le_at(payload, ratio_at + F64_BYTES)?;
        let gap = View::f64_le_at(payload, ratio_at + 2 * F64_BYTES)?;
        let count = View::u32_le_at(payload, ratio_at + COUNT_AT)?;
        (relief_ratio.is_finite()
            && relief_ratio > 0.0
            && length(radius)
            && length(gap)
            && (1..=BEND_CEILING).contains(&count))
        .then_some((relief_ratio, radius, count))
    })();
    let Some((relief_ratio, radius, count)) = tail else {
        return Ok(None);
    };
    let first = ratio_at + COUNT_AT + U32_BYTES;
    let Some(bends) = bends(payload, first, end, count) else {
        return Ok(None);
    };
    Ok(Some((
        Stated {
            thickness,
            radius,
            relief_ratio,
            fixed,
            bends,
        },
        marker,
    )))
}

/// The `count` bend elements from `first`. Each writes the class of
/// `moSingleBendData_c`, an f64 radius and a u32 flag, then the class of
/// `moLineRef_w` and its reference. A class is its declaration where the
/// stream first writes it and a class token after that.
fn bends(payload: &[u8], first: usize, end: usize, count: u32) -> Option<Vec<BendRadius>> {
    let fields = class_end(payload, first, BEND_DECLARATION)?;
    let line = fields + BEND_FIELDS;
    let lead_at = class_end(payload, line, LINE_DECLARATION)?;
    let lead = payload.get(lead_at..lead_at + TOKEN_BYTES)?;
    let mut radii = vec![radius_at(payload, fields)?];
    let mut tokens = None;
    for at in lead_at + TOKEN_BYTES..end {
        let Some(element) = element_at(payload, at, lead) else {
            continue;
        };
        match tokens {
            None => tokens = Some(element.0),
            Some(known) if known == element.0 => {}
            Some(_) => return None,
        }
        radii.push(element.1);
    }
    (radii.len() == usize::try_from(count).ok()?).then_some(radii)
}

/// The end of the class at `at`: its declaration `declaration`, or a class
/// token.
fn class_end(payload: &[u8], at: usize, declaration: &[u8]) -> Option<usize> {
    if payload.get(at..at + declaration.len())? == declaration {
        return Some(at + declaration.len());
    }
    View::u16_le_at(payload, at)
        .filter(|token| is_class_token(*token))
        .map(|_| at + TOKEN_BYTES)
}

/// A later bend element at `at`: its two class tokens and its radius, where
/// its line reference opens with `lead` as the first one does.
fn element_at(payload: &[u8], at: usize, lead: &[u8]) -> Option<([u16; 2], BendRadius)> {
    let bend = View::u16_le_at(payload, at).filter(|token| is_class_token(*token))?;
    let line_at = at + TOKEN_BYTES + BEND_FIELDS;
    let line = View::u16_le_at(payload, line_at).filter(|token| is_class_token(*token))?;
    let lead_at = line_at + TOKEN_BYTES;
    if payload.get(lead_at..lead_at + TOKEN_BYTES)? != lead {
        return None;
    }
    Some(([bend, line], radius_at(payload, at + TOKEN_BYTES)?))
}

/// The radius of the bend whose radius and flag start at `at`.
fn radius_at(payload: &[u8], at: usize) -> Option<BendRadius> {
    let radius = View::f64_le_at(payload, at)?;
    match View::u32_le_at(payload, at + F64_BYTES)? {
        1 if radius.to_bits() == DEFAULT_RADIUS.to_bits() => Some(BendRadius::Default),
        0 if length(radius) => Some(BendRadius::Own(radius)),
        _ => None,
    }
}

/// Whether `value` is a positive length in metres a stored part can hold.
fn length(value: f64) -> bool {
    value.is_finite() && value > 0.0 && value <= LENGTH_CEILING
}

/// The offset of the one occurrence of `needle` in `haystack`.
fn only(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    let mut found = memchr::memmem::find_iter(haystack, needle);
    let at = found.next()?;
    found.next().is_none().then_some(at)
}

#[cfg(test)]
mod tests;
