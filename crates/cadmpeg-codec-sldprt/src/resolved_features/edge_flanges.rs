// SPDX-License-Identifier: Apache-2.0
//! The sheet-metal edge flange (`moEdgeFlange_c`) as its object stream
//! states it: the bend children its window names, the form words of its bend
//! block, and the pick points of its one edge record
//! (`docs/formats/sldprt.md` §2, sheet metal).

use std::collections::HashMap;
use std::f64::consts::PI;

use cadmpeg_core::decode::View;

use super::component_paths::is_profile_feature_object;
use super::lane_objects::{before, from_object};
use super::sheet_classes::{BEND_CLASS, EDGE_FLANGE_CLASS};
use crate::records::{Feature, FeatureHistory, FeatureInputLane};

const EDGE_DATA_CLASS: &str = "moMultiEdgeFlangeDataPerEdge_c";
const EDGE_GEOMETRY_CLASS: &str = "moLinearEdgeGeom_c";

/// The constant f64 that follows the angle of the bend block.
const BLOCK_CONSTANT: f64 = 0.5;
/// The greatest length, in metres, that the bend block states.
const BLOCK_LENGTH_CEILING: f64 = 0.1;
/// The bytes of one f64.
const F64_BYTES: usize = 8;
/// The offset of the f64 angle in the bend block.
const BLOCK_ANGLE_AT: usize = 0;
/// The offset of the constant.
const BLOCK_CONSTANT_AT: usize = F64_BYTES;
/// The offset of the length that the feature states for its bend radius.
const BLOCK_LENGTH_AT: usize = 2 * F64_BYTES;
/// The offset of the radius of the bend.
const BLOCK_RADIUS_AT: usize = 3 * F64_BYTES;
/// The offset of the first u32 word of the bend block.
const BLOCK_WORDS_AT: usize = 4 * F64_BYTES;
/// The bytes of one u32 word.
const WORD_BYTES: usize = 4;
/// The index of the word that states the bend position.
const POSITION_WORD: usize = 2;
/// The index of the word that states the height datum.
const DATUM_WORD: usize = 8;
/// The word values that state a bend position.
const POSITION_INSIDE: u32 = 1;
const POSITION_OUTSIDE: u32 = 2;
/// The word values that state a height datum.
const DATUM_OUTER: u32 = 1;
const DATUM_INNER: u32 = 0;

/// The bytes that precede the first pick point, from the start of the
/// `moLinearEdgeGeom_c` class declaration.
const POINTS_AT: usize = 76;
/// The bytes of one pick point: three f64.
const POINT_BYTES: usize = 3 * F64_BYTES;
/// The greatest coordinate, in metres, of a pick point.
const POINT_LIMIT: f64 = 1000.0;
/// The identity mark that opens the 16 bytes after the header of an edge
/// reference.
const REFERENCE_MARK: [u8; 16] = [
    0x7d, 0xc3, 0x94, 0x25, 0xad, 0x49, 0xb2, 0x54, 0x7d, 0xc3, 0x94, 0x25, 0xad, 0x49, 0xb2, 0x54,
];

/// How the bend of an edge flange lies against the picked edge.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Position {
    /// The material of the flange lies inside the plane of the picked edge.
    MaterialInside,
    /// The material of the flange lies outside that plane.
    MaterialOutside,
}

/// The faces from which the flange height is measured.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Datum {
    /// The intersection of the outer faces of the sheet and the flange.
    OuterSharp,
    /// The intersection of their inner faces.
    InnerSharp,
}

/// What the bend block of an edge flange states. A word that holds no stated
/// value is `None`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Form {
    pub(crate) position: Option<Position>,
    pub(crate) datum: Option<Datum>,
}

/// The points, in metres, that the edge record stores: one on
/// each of the two faces beside the edge and one on the edge.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Picks {
    pub(crate) faces: [[f64; 3]; 2],
    pub(crate) edge: [f64; 3],
}

/// What the object stream states of one edge flange.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct EdgeFlange {
    /// The history record of the edge flange.
    pub(crate) feature: String,
    /// The object identifier of the edge flange.
    pub(crate) source: Option<u32>,
    /// The history record of its one `moOneBend_c` child, when every lane's
    /// window holds that one child. Several children, or lanes that do not
    /// agree, leave this empty; the reader does not project that flange.
    pub(crate) bend: Option<String>,
    /// Every `moOneBend_c` that every lane's window names, in the stream
    /// order of the first lane that holds the flange.
    pub(crate) bends: Vec<String>,
    /// The lanes that hold the flange name different bend children.
    pub(crate) children_disagree: bool,
    /// The profile feature that states the outline of the flange: the one its
    /// window names, or the object directly before the flange. `None` where
    /// the lanes do not agree.
    pub(crate) outline: Option<String>,
    /// The form words of its bend block.
    pub(crate) form: Option<Form>,
    /// The pick points of its one edge record.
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

/// The edge flanges of `histories`, with what each lane of `lanes` that holds
/// the object states. The bend block and the pick points are `None` where
/// those lanes do not agree on that field, or where no lane states it. The
/// bend is the one child every such lane names, and `None` where they do not
/// name exactly one. The bend children are the ones every such lane names.
pub(crate) fn read(histories: &[FeatureHistory], lanes: &[FeatureInputLane]) -> Vec<EdgeFlange> {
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
                .map(|source| agreed(lanes, source, &by_source))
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

/// The reading of the lanes that hold the object `source`. The bend block and
/// the pick points stay where those lanes agree on that field. The bend stays
/// where every such lane names the same one child. The bend children are the
/// ones every such lane names, in the stream order of the first lane.
fn agreed(
    lanes: &[FeatureInputLane],
    source: u32,
    by_source: &HashMap<u32, Option<&Feature>>,
) -> Reading {
    let readings = lanes
        .iter()
        .filter_map(|lane| lane_reading(lane, source, by_source))
        .collect::<Vec<_>>();
    let Some((first, rest)) = readings.split_first() else {
        return Reading::default();
    };
    let form = rest
        .iter()
        .all(|other| other.form == first.form)
        .then_some(first.form)
        .flatten();
    let picks = rest
        .iter()
        .all(|other| other.picks == first.picks)
        .then_some(first.picks)
        .flatten();
    let outline = rest
        .iter()
        .all(|other| other.outline == first.outline)
        .then(|| first.outline.clone())
        .flatten();
    let bends = first
        .bends
        .iter()
        .filter(|child| {
            rest.iter()
                .all(|other| other.bends.iter().any(|named| named == *child))
        })
        .cloned()
        .collect::<Vec<_>>();
    let children_disagree = rest.iter().any(|other| other.bends != first.bends);
    let bend = (!children_disagree && bends.len() == 1).then(|| bends[0].clone());
    Reading {
        bend,
        bends,
        children_disagree,
        outline,
        form,
        picks,
    }
}

/// What `lane` states of the edge flange object `source`, or `None` where the
/// lane holds no such object. The object runs to the next object that is
/// neither a bend child nor a profile feature.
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
    let bend = match bends.as_slice() {
        [only] => Some(only.clone()),
        _ => None,
    };
    Some(Reading {
        bend,
        bends,
        children_disagree: false,
        outline: match outlines.as_slice() {
            [only] => Some(only.clone()),
            [] => before(lane, begin)
                .first()
                .and_then(|source| *by_source.get(source)?)
                .filter(|feature| is_profile_feature_object(feature))
                .map(|feature| feature.id.clone()),
            _ => None,
        },
        form: form(window),
        picks: picks(lane, begin, window),
    })
}

/// The form words of the one bend block of `window`: an f64 angle between
/// zero and π, the f64 constant, two f64 lengths in metres, then u32 words of
/// which the first is `0` or `1` and the second `0`. The two lengths are equal
/// where the first word is `1`. Two such blocks state no form.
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
    let angle = View::f64_le_at(window, at + BLOCK_ANGLE_AT)?;
    let constant = View::f64_le_at(window, at + BLOCK_CONSTANT_AT)?;
    let length = View::f64_le_at(window, at + BLOCK_LENGTH_AT)?;
    let radius = View::f64_le_at(window, at + BLOCK_RADIUS_AT)?;
    let word = |index: usize| View::u32_le_at(window, at + BLOCK_WORDS_AT + index * WORD_BYTES);
    let block = angle > 0.0
        && angle < PI
        && constant.to_bits() == BLOCK_CONSTANT.to_bits()
        && [length, radius]
            .iter()
            .all(|value| *value > 0.0 && *value <= BLOCK_LENGTH_CEILING)
        && match word(0)? {
            0 => true,
            1 => length.to_bits() == radius.to_bits(),
            _ => false,
        }
        && word(1)? == 0;
    if !block {
        return None;
    }
    let position = match word(POSITION_WORD)? {
        POSITION_INSIDE => Some(Position::MaterialInside),
        POSITION_OUTSIDE => Some(Position::MaterialOutside),
        _ => None,
    };
    let datum = match word(DATUM_WORD)? {
        DATUM_OUTER => Some(Datum::OuterSharp),
        DATUM_INNER => Some(Datum::InnerSharp),
        _ => None,
    };
    Some(Form { position, datum })
}

/// The pick points of the one edge record of `window`, which starts at
/// `begin` in the lane: the record declares its class once and holds one
/// edge reference, and its linear edge geometry declares its class after it.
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
    let references = window
        .get(data..)?
        .windows(REFERENCE_MARK.len())
        .filter(|bytes| **bytes == REFERENCE_MARK)
        .count();
    if references != 1 {
        return None;
    }
    let point = |index: usize| {
        let at = geometry + POINTS_AT + index * POINT_BYTES;
        let value = [
            View::f64_le_at(window, at)?,
            View::f64_le_at(window, at + F64_BYTES)?,
            View::f64_le_at(window, at + 2 * F64_BYTES)?,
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
