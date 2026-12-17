// SPDX-License-Identifier: Apache-2.0
//! The factors and the center of a `moScale_c` object that ends its stream
//! (sldprt.md §2.3).

use crate::loss::SldprtLossCode;
use cadmpeg_core::decode::View;
use cadmpeg_ir::report::loss::LossNote;
use std::collections::BTreeMap;

use crate::carchive::reader::{Scale, ScaleCenter, ScaleTail};
use crate::layout::scale_tail as layout;
use crate::records::{FeatureInputClass, FeatureInputLane, FeatureInputName};

/// The class of the scale feature.
const SCALE_CLASS: &str = "moScale_c";

/// The bytes from the first factor to the identifier count: three f64, the
/// center word, u16 `0`, and the u16 count of scaled bodies.
const FACTORS_TO_COUNT: usize = layout::LEN - layout::FACTORS;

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

/// The scales of `lane` by feature name: those the archive walk read, and
/// that of the scale that ends the stream where the walk read none.
pub(crate) fn lane_scales(
    walked: Vec<ScaleTail>,
    lane: &FeatureInputLane,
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
    if let Some(last) = lane.names.iter().max_by_key(|name| name.offset) {
        if !named.contains_key(&last.value) {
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
