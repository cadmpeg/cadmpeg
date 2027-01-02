// SPDX-License-Identifier: Apache-2.0
//! The Convert to Sheet Metal feature (`moSolidToSheetMetal_c`) as its object
//! stream states it: the parameters in the `moCompSheetmetalFeat_c` that
//! follows its bend features, the fixed face, and the bends
//! (`docs/formats/sldprt.md` §2, sheet metal).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::resolved_features::stream_votes::StreamVotes;
use crate::sheet_classes::BEND_CLASS;
use crate::sole::sole;
use crate::word::back_ref_at;
use std::collections::HashMap;

use cadmpeg_core::decode::View;

use super::component_paths::is_profile_feature_object;
use super::is_class_token;
use super::lane_objects;
use super::selections::{component_vector_markers, component_vector_path_at};
use super::terminations::declared_single_face_path;
use crate::layout::sheet_metal_convert_parameters_head as head;
use crate::records::{Feature, FeatureHistory, FeatureInputComponentPathEntry, FeatureInputLane};

pub(crate) const CONVERT_CLASS: &str = "moSolidToSheetMetal_c";
const PARAMETERS_DECLARATION: &[u8] = b"\xff\xff\x01\x00\x16\x00moCompSheetmetalFeat_c";
const FACE_DECLARATION: &[u8] = b"\xff\xff\x01\x00\x11\x00moSingleFaceRef_w";
const BEND_DECLARATION: &[u8] = b"\xff\xff\x01\x00\x12\x00moSingleBendData_c";
const LINE_DECLARATION: &[u8] = b"\xff\xff\x01\x00\x0b\x00moLineRef_w";

/// The four f64 that follow the fixed face.
const FRAME: [f64; 4] = [-1.0, 1.0, 1.0, -1.0];
const F64_BYTES: usize = 8;
const U32_BYTES: usize = 4;
const TOKEN_BYTES: usize = 2;
/// The bytes from the end of the four f64 to the relief ratio: two u32 `0`
/// and one u32 whose meaning is not read.
const RATIO_AT: usize = 3 * U32_BYTES;
/// The bytes from the relief ratio to the bend count: the ratio, the default
/// radius, the default gap and a u32 `0`.
const COUNT_AT: usize = 3 * F64_BYTES + U32_BYTES;
const BEND_FIELDS: usize = F64_BYTES + U32_BYTES;
const BEND_CEILING: u32 = 1024;
const LENGTH_CEILING: f64 = 1.0;
const DEFAULT_RADIUS: f64 = -1.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum BendRadius {
    Default,
    Own(f64),
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Conversion {
    pub(crate) feature: String,
    pub(crate) stated: Option<Stated>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Stated {
    pub(crate) thickness: f64,
    pub(crate) radius: f64,
    pub(crate) relief_ratio: f64,
    pub(crate) fixed: Vec<FeatureInputComponentPathEntry>,
    pub(crate) bends: Vec<BendRadius>,
}

pub(crate) fn read(
    histories: &[FeatureHistory],
    lanes: &[FeatureInputLane],
    votes: &StreamVotes,
) -> Vec<Conversion> {
    let mut conversions = Vec::new();
    for history in histories {
        let by_source = history.features_by_source();
        for feature in history
            .features
            .iter()
            .filter(|feature| feature.input_class.as_deref() == Some(CONVERT_CLASS))
        {
            let stated = match feature.source_value() {
                Some(source) => agreed(lanes, source, &by_source, votes, &feature.name),
                None => None,
            };
            conversions.push(Conversion {
                feature: feature.id.clone(),
                stated,
            });
        }
    }
    conversions
}

fn agreed(
    lanes: &[FeatureInputLane],
    source: u32,
    by_source: &HashMap<u32, Option<&Feature>>,
    votes: &StreamVotes,
    name: &str,
) -> Option<Stated> {
    let mut readings = Vec::new();
    for lane in lanes {
        let Some(window) = window(lane, source, by_source) else {
            continue;
        };
        let stated = stated(&lane.native_payload, window).map(|(stated, _)| stated);
        readings.push((lane, stated));
    }
    votes.settle(format!("{name} conversion"), &readings)
}

fn window(
    lane: &FeatureInputLane,
    source: u32,
    by_source: &HashMap<u32, Option<&Feature>>,
) -> Option<(usize, usize)> {
    let (start, after) = lane_objects::from_object(lane, source)?;
    let end = after.iter().find(|(_, id)| match by_source.get(id) {
        Some(Some(feature)) => {
            feature.input_class.as_deref() != Some(BEND_CLASS)
                && !is_profile_feature_object(feature)
        }
        Some(None) => true,
        None => false,
    });
    Some((
        start,
        end.map_or(lane.native_payload.len(), |(offset, _)| *offset),
    ))
}

pub(crate) fn fixed_face(
    histories: &[FeatureHistory],
    lane: &FeatureInputLane,
    feature: &Feature,
) -> Option<(usize, Vec<FeatureInputComponentPathEntry>)> {
    let source = feature.source_value()?;
    let history = histories
        .iter()
        .find(|history| history.features.iter().any(|held| held.id == feature.id))?;
    let window = window(lane, source, &history.features_by_source())?;
    stated(&lane.native_payload, window).map(|(stated, marker)| (marker, stated.fixed))
}

fn stated(payload: &[u8], (start, end): (usize, usize)) -> Option<(Stated, usize)> {
    let window = payload.get(start..end)?;
    let declarations = memchr::memmem::find_iter(window, PARAMETERS_DECLARATION);
    let parameters = sole(declarations)
        .and_then(|at| start.checked_add(at))?
        .checked_add(PARAMETERS_DECLARATION.len())?;
    let count_at = parameters.checked_add(head::BEND_REFERENCE_COUNT)?;
    let references = View::u16_le_at(payload, count_at)?;
    let list = count_at.checked_add(TOKEN_BYTES)?;
    let thickness_at = (0..references)
        .try_fold(list, |at, _| back_ref_at(payload, at).map(|(_, end)| end))?
        .checked_add(U32_BYTES)?;
    let thickness = View::f64_le_at(payload, thickness_at).filter(|value| length(*value))?;
    let face = thickness_at.checked_add(F64_BYTES)?;
    let face_body = class_end(payload, face, FACE_DECLARATION)?;
    let frame = FRAME
        .iter()
        .flat_map(|value| value.to_le_bytes())
        .collect::<Vec<_>>();
    let after_face = payload
        .get(face..end)
        .and_then(|bytes| memchr::memmem::find(bytes, &frame))
        .and_then(|at| face.checked_add(at))?;
    let (marker, fixed) = declared_single_face_path(payload, face_body, after_face)
        .or_else(|| sole_vector_path(payload, face_body..after_face))?;
    let ratio_at = after_face.checked_add(frame.len())?.checked_add(RATIO_AT)?;
    let relief_ratio = View::f64_le_at(payload, ratio_at)?;
    let radius = View::f64_le_at(payload, ratio_at.checked_add(F64_BYTES)?)?;
    let gap = View::f64_le_at(payload, ratio_at.checked_add(2 * F64_BYTES)?)?;
    let count = View::u32_le_at(payload, ratio_at.checked_add(COUNT_AT)?)?;
    if !relief_ratio.is_finite()
        || relief_ratio <= 0.0
        || !length(radius)
        || !length(gap)
        || count != u32::from(references)
        || count > BEND_CEILING
    {
        return None;
    }
    let first = ratio_at.checked_add(COUNT_AT)?.checked_add(U32_BYTES)?;
    let bends = bends(payload, first, end, count)?;
    Some((
        Stated {
            thickness,
            radius,
            relief_ratio,
            fixed,
            bends,
        },
        marker,
    ))
}

/// The path of the one component vector in `range`, whatever its selection role.
fn sole_vector_path(
    payload: &[u8],
    range: std::ops::Range<usize>,
) -> Option<(usize, Vec<FeatureInputComponentPathEntry>)> {
    let marker = sole(component_vector_markers(payload, range))?;
    Some((marker, component_vector_path_at(payload, marker)?))
}

/// The `count` bend elements from `first`; a conversion of a sheet without a
/// bend has none. Each writes the class of `moSingleBendData_c`, an f64 radius and a u32 flag, then the class of
/// `moLineRef_w` and its reference. A class is its declaration where the
/// stream first writes it and a class token after that.
fn bends(payload: &[u8], first: usize, end: usize, count: u32) -> Option<Vec<BendRadius>> {
    if count == 0 {
        return Some(Vec::new());
    }
    let fields = class_end(payload, first, BEND_DECLARATION)?;
    let line = fields.checked_add(BEND_FIELDS)?;
    let lead_at = class_end(payload, line, LINE_DECLARATION)?;
    let lead_end = lead_at.checked_add(TOKEN_BYTES)?;
    let lead = payload.get(lead_at..lead_end)?;
    let mut radii = vec![radius_at(payload, fields)?];
    let mut tokens = None;
    for at in lead_end..end {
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

fn class_end(payload: &[u8], at: usize, declaration: &[u8]) -> Option<usize> {
    let decl_end = at.checked_add(declaration.len())?;
    if payload.get(at..decl_end)? == declaration {
        return Some(decl_end);
    }
    View::u16_le_at(payload, at)
        .filter(|token| is_class_token(*token))
        .and_then(|_| at.checked_add(TOKEN_BYTES))
}

fn element_at(payload: &[u8], at: usize, lead: &[u8]) -> Option<([u16; 2], BendRadius)> {
    let bend = View::u16_le_at(payload, at).filter(|token| is_class_token(*token))?;
    let fields_at = at.checked_add(TOKEN_BYTES)?;
    let line_at = fields_at.checked_add(BEND_FIELDS)?;
    let line = View::u16_le_at(payload, line_at).filter(|token| is_class_token(*token))?;
    let lead_at = line_at.checked_add(TOKEN_BYTES)?;
    let lead_end = lead_at.checked_add(TOKEN_BYTES)?;
    if payload.get(lead_at..lead_end)? != lead {
        return None;
    }
    Some(([bend, line], radius_at(payload, fields_at)?))
}

fn radius_at(payload: &[u8], at: usize) -> Option<BendRadius> {
    let radius = View::f64_le_at(payload, at)?;
    match View::u32_le_at(payload, at.checked_add(F64_BYTES)?)? {
        1 if radius.to_bits() == DEFAULT_RADIUS.to_bits() => Some(BendRadius::Default),
        0 if length(radius) => Some(BendRadius::Own(radius)),
        _ => None,
    }
}

fn length(value: f64) -> bool {
    value.is_finite() && value > 0.0 && value <= LENGTH_CEILING
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::identity_reference_header::MARKER_VALUE;
    use crate::records::ObjectId;
    use crate::test_support::history::{bare_lane, classed_feature, history};
    use crate::test_support::records::input_name;

    #[test]
    fn an_object_without_a_feature_stays_in_the_window_of_a_conversion() {
        let history = history(vec![
            classed_feature("convert", 1, Some(CONVERT_CLASS)),
            classed_feature("bend", 2, Some(BEND_CLASS)),
            classed_feature("next", 4, Some("moExtrusion_c")),
        ]);
        let objects = [(1, 10), (2, 20), (3, 30), (4, 40)];
        let lane = FeatureInputLane {
            native_payload: vec![0; 50].into(),
            names: objects
                .map(|(source, offset)| crate::records::FeatureInputName {
                    object_id: ObjectId::from_value(source),
                    ..input_name(&format!("name-{source}"), "lane", offset, "object")
                })
                .to_vec(),
            ..bare_lane("lane")
        };
        assert_eq!(
            window(&lane, 1, &history.features_by_source()),
            Some((10, 40))
        );
    }

    /// The parameters of a conversion of `references` listed bends that state `count` bends, each
    /// of the default radius, up to the end of its last element. Its fixed face has the selection
    /// role `role` and the bytes `separator` between its two components.
    fn parameters(
        references: &[&[u8]],
        count: u32,
        (role, separator): ([u8; 4], &[u8]),
    ) -> Vec<u8> {
        let mut bytes = PARAMETERS_DECLARATION.to_vec();
        bytes.extend([0; head::BEND_REFERENCE_COUNT]);
        bytes.extend(u16::try_from(references.len()).unwrap().to_le_bytes());
        bytes.extend(references.concat());
        bytes.extend(3_u32.to_le_bytes());
        bytes.extend(THICKNESS.to_le_bytes());
        bytes.extend(FACE_DECLARATION);
        bytes.extend([0; 20]);
        bytes.extend(2_u32.to_le_bytes());
        bytes.extend(role);
        bytes.extend([0; 4]);
        bytes.extend(MARKER_VALUE);
        bytes.extend([0, 0]);
        for (local, separator) in [(1_u32, separator), (2, &[])] {
            bytes.extend([0xbf, 0x80, 0, 0, 0xb8, 0x80, 0xbb, 0]);
            for word in [37_u32, 0x67cc_b145, local] {
                bytes.extend(word.to_le_bytes());
            }
            bytes.extend(separator);
        }
        bytes.extend([0; 8]);
        for value in FRAME {
            bytes.extend(value.to_le_bytes());
        }
        bytes.extend([0; RATIO_AT]);
        for value in [0.5, RADIUS, 0.002_f64] {
            bytes.extend(value.to_le_bytes());
        }
        bytes.extend([0; U32_BYTES]);
        bytes.extend(count.to_le_bytes());
        for index in 0..count {
            let classes: [&[u8]; 2] = if index == 0 {
                [BEND_DECLARATION, LINE_DECLARATION]
            } else {
                [&[0x10, 0x81], &[0x12, 0x81]]
            };
            bytes.extend(classes[0]);
            bytes.extend(DEFAULT_RADIUS.to_le_bytes());
            bytes.extend(1_u32.to_le_bytes());
            bytes.extend(classes[1]);
            bytes.extend([0x2f, 0x80]);
        }
        bytes
    }

    const THICKNESS: f64 = 0.0015;
    const RADIUS: f64 = 0.006;

    #[test]
    fn the_thickness_follows_the_list_of_bend_references() {
        let long: &[u8] = &[0xff, 0x7f, 1, 0, 1, 0];
        let lists: [&[&[u8]]; 4] = [
            &[],
            &[&[0xea, 8]],
            &[&[0xea, 8], &[0x1b, 9]],
            &[long, &[0x1b, 9]],
        ];
        for references in lists {
            let count = u32::try_from(references.len()).unwrap();
            for face in [
                ([0, 2, 0, 0], &[][..]),
                ([0; 4], &[]),
                ([0, 3, 0, 0], &[2, 0, 0, 0, 0, 0, 0, 0]),
            ] {
                let bytes = parameters(references, count, face);
                let (stated, _) = stated(&bytes, (0, bytes.len())).expect("a conversion");
                assert_eq!(stated.thickness.to_bits(), THICKNESS.to_bits());
                assert_eq!(stated.radius.to_bits(), RADIUS.to_bits());
                assert_eq!(stated.bends, vec![BendRadius::Default; references.len()]);
                assert_eq!(stated.fixed.len(), 2);
            }
        }
    }

    #[test]
    fn a_list_that_differs_from_the_bend_count_states_no_conversion() {
        for (references, count) in [(&[][..], 1), (&[&[0xea, 8][..]][..], 0)] {
            let bytes = parameters(references, count, ([0; 4], &[]));
            assert!(stated(&bytes, (0, bytes.len())).is_none(), "{count}");
        }
    }
}
