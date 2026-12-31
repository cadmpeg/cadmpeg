// SPDX-License-Identifier: Apache-2.0
//! The sheet-metal edge flange (`moEdgeFlange_c`) as its object stream
//! states it: the bend children its window names, the form words of its bend
//! block, and the pick points of its one edge record
//! (`docs/formats/sldprt.md` §2, sheet metal).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::stream_votes::StreamVotes;
use crate::sheet_classes::BEND_CLASS;
use crate::sheet_classes::EDGE_FLANGE_CLASS;
use std::collections::HashMap;
use std::f64::consts::PI;

use cadmpeg_core::decode::View;

use super::component_paths::is_profile_feature_object;
use super::lane_objects::{before, from_object};
use super::selections::component_vector_markers;
use crate::records::{Feature, FeatureHistory, FeatureInputLane};
use crate::sole::sole;

const EDGE_DATA_CLASS: &str = "moMultiEdgeFlangeDataPerEdge_c";
const EDGE_GEOMETRY_CLASS: &str = "moLinearEdgeGeom_c";

const RELIEF_RATIO_FLOOR: f64 = 0.01;
const RELIEF_RATIO_CEILING: f64 = 10.0;
const BLOCK_ANGLE_FLOOR: f64 = 1e-3;
const BLOCK_LENGTH_FLOOR: f64 = 1e-6;
const BLOCK_LENGTH_CEILING: f64 = 0.1;
const F64_BYTES: usize = 8;
const BLOCK_ANGLE_AT: usize = 0;
const RELIEF_RATIO_AT: usize = F64_BYTES;
const BLOCK_LENGTH_AT: usize = 2 * F64_BYTES;
const BLOCK_RADIUS_AT: usize = 3 * F64_BYTES;
const BLOCK_WORDS_AT: usize = 4 * F64_BYTES;
const WORD_BYTES: usize = 4;
const POSITION_WORD: usize = 2;
const DATUM_WORD: usize = 8;
const POSITION_INSIDE: u32 = 1;
const POSITION_OUTSIDE: u32 = 2;
const POSITION_AT_EDGE: u32 = 3;
const POSITION_OUTER_SHARP: u32 = 6;
/// The words of the bend block between its position word and its datum word that are zero.
const ZERO_WORDS: std::ops::Range<usize> = 4..8;
const DATUM_OUTER: u32 = 1;
const DATUM_INNER: u32 = 0;

const POINTS_AT: usize = 76;
/// The bytes of one pick point: three f64.
const POINT_BYTES: usize = 3 * F64_BYTES;
const POINT_LIMIT: f64 = 1000.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Position {
    MaterialInside,
    MaterialOutside,
    AtEdge,
    /// The outer faces of the sheet and the flange meet at the picked edge, at each angle.
    OuterSharp,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Datum {
    OuterSharp,
    InnerSharp,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Form {
    /// The angle in radians through which the flange turns from the sheet.
    pub(crate) turn: f64,
    pub(crate) position: Option<Position>,
    pub(crate) datum: Option<Datum>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Picks {
    pub(crate) faces: [[f64; 3]; 2],
    pub(crate) edge: [f64; 3],
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct EdgeFlange {
    pub(crate) feature: String,
    pub(crate) source: Option<u32>,
    pub(crate) bend: Option<String>,
    pub(crate) bends: Vec<String>,
    pub(crate) children_disagree: bool,
    /// The profile feature that states the outline of the flange: the one its
    /// window names, or the object directly before the flange. `None` where
    /// the lanes do not agree.
    pub(crate) outline: Option<String>,
    pub(crate) form: Option<Form>,
    pub(crate) picks: Option<Picks>,
}

#[derive(Debug, Clone, Default, PartialEq)]
struct Reading {
    bend: Option<String>,
    bends: Vec<String>,
    children_disagree: bool,
    outline: Option<String>,
    form: Option<Form>,
    picks: Option<Picks>,
}

pub(crate) fn read(
    histories: &[FeatureHistory],
    lanes: &[FeatureInputLane],
    votes: &StreamVotes,
) -> Vec<EdgeFlange> {
    let mut flanges = Vec::new();
    for history in histories {
        let by_source = history.features_by_source();
        for feature in history
            .features
            .iter()
            .filter(|feature| feature.input_class.as_deref() == Some(EDGE_FLANGE_CLASS))
        {
            let source = feature.source_value();
            let reading = source
                .map(|source| agreed(lanes, source, &by_source, votes))
                .unwrap_or_default();
            flanges.push(EdgeFlange {
                feature: feature.id.clone(),
                source,
                bend: reading.bend,
                bends: reading.bends,
                children_disagree: reading.children_disagree,
                outline: reading.outline,
                form: reading.form,
                picks: reading.picks,
            });
        }
    }
    flanges
}

fn agreed(
    lanes: &[FeatureInputLane],
    source: u32,
    by_source: &HashMap<u32, Option<&Feature>>,
    votes: &StreamVotes,
) -> Reading {
    let readings = lanes
        .iter()
        .filter_map(|lane| Some((lane, lane_reading(lane, source, by_source)?)))
        .collect::<Vec<_>>();
    let Some(((_, first), rest)) = readings.split_first() else {
        return Reading::default();
    };
    let named = readings
        .iter()
        .map(|(lane, reading)| (*lane, Some(&reading.bends)))
        .collect::<Vec<_>>();
    let decided = votes.decided(&named).copied();
    let children_disagree = decided.is_none();
    let bends = decided.map_or_else(
        || {
            let held = |child: &&String| rest.iter().all(|(_, other)| other.bends.contains(child));
            first.bends.iter().filter(held).cloned().collect()
        },
        Clone::clone,
    );
    let bend = sole(&bends).filter(|_| !children_disagree).cloned();
    Reading {
        bend,
        bends,
        children_disagree,
        outline: votes.stored(
            readings
                .iter()
                .map(|(lane, reading)| (*lane, reading.outline.clone())),
        ),
        form: votes.stored(readings.iter().map(|(lane, reading)| (*lane, reading.form))),
        picks: votes.stored(
            readings
                .iter()
                .map(|(lane, reading)| (*lane, reading.picks)),
        ),
    }
}

fn lane_reading(
    lane: &FeatureInputLane,
    source: u32,
    by_source: &HashMap<u32, Option<&Feature>>,
) -> Option<Reading> {
    let (begin, after) = from_object(lane, source)?;
    let mut bends = Vec::new();
    let mut outlines = Vec::new();
    let mut end = lane.native_payload.len();
    for (offset, id) in after {
        match by_source.get(&id) {
            Some(Some(feature)) if feature.input_class.as_deref() == Some(BEND_CLASS) => {
                bends.push(feature.id.clone());
            }
            Some(Some(feature)) if is_profile_feature_object(feature) => {
                outlines.push(feature.id.clone());
            }
            _ => {
                end = offset;
                break;
            }
        }
    }
    let window = lane.native_payload.get(begin..end)?;
    let bend = sole(&bends).cloned();
    Some(Reading {
        bend,
        bends,
        children_disagree: false,
        outline: match outlines.split_first() {
            Some((only, rest)) => sole(std::iter::once(only).chain(rest)).cloned(),
            None => before(lane, begin)
                .first()
                .and_then(|source| *by_source.get(source)?)
                .filter(|feature| is_profile_feature_object(feature))
                .map(|feature| feature.id.clone()),
        },
        form: form(window),
        picks: picks(lane, begin, window),
    })
}

/// The form words of the one bend block of `window`: an f64 angle between
/// zero and π, the f64 relief ratio, two f64 lengths in metres, then u32 words
/// of which the first two are `0` or `1` and the fifth to the eighth are `0`.
/// The two lengths are equal where the first word is `1`. Two such blocks
/// state no form.
fn form(window: &[u8]) -> Option<Form> {
    let mut found = None;
    for at in 0..window.len() {
        if let Some(form) = form_at(window, at) {
            if found.is_some() {
                return None;
            }
            found = Some(form);
        }
    }
    found
}

fn form_at(window: &[u8], at: usize) -> Option<Form> {
    let angle = View::f64_le_at(window, at.checked_add(BLOCK_ANGLE_AT)?)?;
    let ratio = View::f64_le_at(window, at.checked_add(RELIEF_RATIO_AT)?)?;
    let length = View::f64_le_at(window, at.checked_add(BLOCK_LENGTH_AT)?)?;
    let radius = View::f64_le_at(window, at.checked_add(BLOCK_RADIUS_AT)?)?;
    let word = |index: usize| {
        index
            .checked_mul(WORD_BYTES)
            .and_then(|offset| at.checked_add(BLOCK_WORDS_AT)?.checked_add(offset))
            .and_then(|pos| View::u32_le_at(window, pos))
    };
    let block = (BLOCK_ANGLE_FLOOR..PI).contains(&angle)
        && (RELIEF_RATIO_FLOOR..=RELIEF_RATIO_CEILING).contains(&ratio)
        && [length, radius]
            .iter()
            .all(|value| (BLOCK_LENGTH_FLOOR..=BLOCK_LENGTH_CEILING).contains(value))
        && match word(0)? {
            0 => true,
            1 => length.to_bits() == radius.to_bits(),
            _ => false,
        }
        && word(1)? <= 1
        && ZERO_WORDS.map(word).all(|word| word == Some(0));
    if !block {
        return None;
    }
    let position = match word(POSITION_WORD)? {
        POSITION_INSIDE => Some(Position::MaterialInside),
        POSITION_OUTSIDE => Some(Position::MaterialOutside),
        POSITION_AT_EDGE => Some(Position::AtEdge),
        POSITION_OUTER_SHARP => Some(Position::OuterSharp),
        _ => None,
    };
    let datum = match word(DATUM_WORD)? {
        DATUM_OUTER => Some(Datum::OuterSharp),
        DATUM_INNER => Some(Datum::InnerSharp),
        _ => None,
    };
    Some(Form {
        turn: PI - angle,
        position,
        datum,
    })
}

fn picks(lane: &FeatureInputLane, begin: usize, window: &[u8]) -> Option<Picks> {
    let within = |name: &str| {
        lane.classes
            .iter()
            .filter(|class| class.name == name)
            .filter_map(|class| usize::try_from(class.offset).ok()?.checked_sub(begin))
            .filter(|at| *at < window.len())
            .collect::<Vec<_>>()
    };
    let (data, geometry) = match (
        within(EDGE_DATA_CLASS).as_slice(),
        within(EDGE_GEOMETRY_CLASS).as_slice(),
    ) {
        ([data], [geometry]) if geometry > data => (*data, *geometry),
        _ => return None,
    };
    if component_vector_markers(window, data..window.len()).count() != 1 {
        return None;
    }
    let point = |index: usize| {
        let at = geometry
            .checked_add(POINTS_AT)?
            .checked_add(index.checked_mul(POINT_BYTES)?)?;
        let value = [
            View::f64_le_at(window, at)?,
            View::f64_le_at(window, at.checked_add(F64_BYTES)?)?,
            View::f64_le_at(window, at.checked_add(2 * F64_BYTES)?)?,
        ];
        value
            .iter()
            .all(|coordinate| coordinate.is_finite() && coordinate.abs() <= POINT_LIMIT)
            .then_some(value)
    };
    Some(Picks {
        faces: [point(0)?, point(1)?],
        edge: point(2)?,
    })
}

#[cfg(test)]
mod tests;
