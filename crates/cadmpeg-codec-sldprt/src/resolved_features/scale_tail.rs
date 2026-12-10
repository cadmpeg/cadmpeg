// SPDX-License-Identifier: Apache-2.0
//! The scale factors of a `moScale_c` object that ends its stream (sldprt.md
//! §2.3).

use cadmpeg_core::decode::View;

use crate::carchive::reader::ScaleTail;
use crate::records::{FeatureInputClass, FeatureInputLane, FeatureInputName};

/// The class of the scale feature.
const SCALE_CLASS: &str = "moScale_c";

/// The bytes from the first factor to the identifier count: three f64, u32
/// `0`, u16 `0`, and the u16 count of scaled bodies.
const FACTORS_TO_COUNT: usize = 24 + 4 + 2 + 2;

/// The most identifiers that the tail of a scale holds.
const MAX_IDENTIFIERS: usize = 64;

/// The factors of the `moScale_c` object named `name`, when that object is the
/// last object of the stream `payload` and scales no body.
///
/// The object ends after its identifier list, so the tail from the factors
/// has one length for each identifier count. The factors are those of the one
/// count whose u32 `0`, u16 `0`, u16 `0`, and count fields all fit; they are
/// finite and nonzero.
pub(crate) fn final_factors(
    payload: &[u8],
    classes: &[FeatureInputClass],
    names: &[FeatureInputName],
    name: &str,
) -> Option<[f64; 3]> {
    let last_class = classes.iter().max_by_key(|class| class.offset)?;
    let last_name = names.iter().max_by_key(|entry| entry.offset)?;
    if last_class.name != SCALE_CLASS
        || last_name.value != name
        || last_name.offset < last_class.offset
    {
        return None;
    }
    let mut fits = (0..=MAX_IDENTIFIERS).filter_map(|count| {
        let length = FACTORS_TO_COUNT + 4 + 4 * count;
        let start = payload.len().checked_sub(length)?;
        let count_at = start + FACTORS_TO_COUNT;
        let fixed = View::u32_le_at(payload, start + 24) == Some(0)
            && View::u16_le_at(payload, start + 28) == Some(0)
            && View::u16_le_at(payload, start + 30) == Some(0)
            && View::u32_le_at(payload, count_at) == u32::try_from(count).ok();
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
            .then_some([x, y, z])
    });
    let first = fits.next()?;
    fits.next().is_none().then_some(first)
}

/// The scale factors of `lane` by feature name: those the archive walk read,
/// and those of the scale that ends the stream where the walk read none.
pub(crate) fn lane_scales(
    walked: Vec<ScaleTail>,
    lane: &FeatureInputLane,
) -> Vec<(String, [f64; 3])> {
    let mut scales = walked
        .into_iter()
        .filter_map(|scale| Some((scale.name?, scale.factors)))
        .collect::<Vec<_>>();
    if let Some(last) = lane.names.iter().max_by_key(|name| name.offset) {
        if !scales.iter().any(|(name, _)| *name == last.value) {
            let tail = final_factors(
                &lane.native_payload,
                &lane.classes,
                &lane.names,
                &last.value,
            );
            scales.extend(tail.map(|factors| (last.value.clone(), factors)));
        }
    }
    scales
}

#[cfg(test)]
mod tests;
