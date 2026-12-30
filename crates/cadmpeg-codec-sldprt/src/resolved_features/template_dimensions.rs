// SPDX-License-Identifier: Apache-2.0
//! The thickness and the bend radius that a sheet-metal template
//! (`moTemplateSheetMetal_c`) stores beside the rounded numbers of its
//! Keywords text (`docs/formats/sldprt.md` §2, sheet metal).
//!
//! The thickness is the value of the template's thickness dimension object,
//! a `ParallelPlaneDistanceDim_c` that the object stream declares after the
//! template. The object stores that value in four f64 cells. The bend radius
//! is the template's own scalar named `D1`.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::HashMap;

use cadmpeg_core::decode::View;

use super::lane_objects::{from_object, scalar};
use super::stream_votes::StreamVotes;
use crate::records::{Feature, FeatureHistory, FeatureInputLane};
use crate::sheet_classes::{BODY_CLASS, GAUGE_TABLE_CLASS, TEMPLATE_CLASS};

const RADIUS_NAME: &str = "D1";
const BODY_THICKNESS_NAME: &str = "D7";

/// The class declaration of the thickness dimension object: the class marker
/// `ff ff 01 00`, the u16 length of the name, and the name.
const THICKNESS_DECLARATION: &[u8] = b"\xff\xff\x01\x00\x1a\x00ParallelPlaneDistanceDim_c";
const OBJECT_SPAN: usize = 700;
const CELL_GAPS: [usize; 4] = [0, 24, 170, 194];
const EPS_CELLS: f64 = 1.0e-9;
const THICKNESS_FLOOR: f64 = 1.0e-5;
const THICKNESS_CEILING: f64 = 0.1;

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct TemplateDimensions {
    pub(crate) feature: String,
    pub(crate) thickness: Option<f64>,
    pub(crate) radius: Option<f64>,
}

pub(crate) fn read(
    histories: &[FeatureHistory],
    lanes: &[FeatureInputLane],
    votes: &StreamVotes,
) -> Vec<TemplateDimensions> {
    let mut templates = Vec::new();
    for history in histories {
        let by_source = history.features_by_source();
        for feature in history
            .features
            .iter()
            .filter(|feature| feature.input_class.as_deref() == Some(TEMPLATE_CLASS))
        {
            let Some(source) = feature.source_value() else {
                continue;
            };
            let readings = lanes
                .iter()
                .filter_map(|lane| Some((lane, template_window(lane, source, &by_source)?)))
                .collect::<Vec<_>>();
            let windows = readings.iter();
            let radii = readings.iter();
            templates.push(TemplateDimensions {
                feature: feature.id.clone(),
                thickness: votes.stored(windows.map(|(lane, window)| (*lane, thickness(window)))),
                radius: votes
                    .stored(radii.map(|(lane, _)| (*lane, scalar(lane, feature, RADIUS_NAME)))),
            });
        }
    }
    templates
}

fn template_window<'a>(
    lane: &'a FeatureInputLane,
    source: u32,
    by_source: &HashMap<u32, Option<&Feature>>,
) -> Option<&'a [u8]> {
    let (start, after) = from_object(lane, source)?;
    let end = after
        .iter()
        .find(|&&(_, id)| !is_gauge_table(by_source, id))
        .map_or(lane.native_payload.len(), |&(offset, _)| offset);
    lane.native_payload.get(start..end)
}

fn is_gauge_table(by_source: &HashMap<u32, Option<&Feature>>, id: u32) -> bool {
    matches!(by_source.get(&id), Some(Some(feature))
        if feature.input_class.as_deref() == Some(GAUGE_TABLE_CLASS))
}

fn thickness(window: &[u8]) -> Option<f64> {
    let declared = window
        .windows(THICKNESS_DECLARATION.len())
        .position(|bytes| bytes == THICKNESS_DECLARATION)?;
    let object = window.get(declared..)?;
    let object = object.get(..OBJECT_SPAN).unwrap_or(object);
    let mut found: Option<f64> = None;
    for at in 0..object.len() {
        let Some(value) = cells_at(object, at) else {
            continue;
        };
        match found {
            None => found = Some(value),
            Some(prior) if same_length(prior, value) => {}
            Some(_) => return None,
        }
    }
    found
}

fn cells_at(object: &[u8], at: usize) -> Option<f64> {
    let value = View::f64_le_at(object, at)?;
    if !(THICKNESS_FLOOR..=THICKNESS_CEILING).contains(&value) {
        return None;
    }
    CELL_GAPS
        .iter()
        .all(|gap| {
            at.checked_add(*gap)
                .and_then(|pos| View::f64_le_at(object, pos))
                .is_some_and(|other| same_length(value, other))
        })
        .then_some(value)
}

pub(crate) fn same_length(a: f64, b: f64) -> bool {
    (a - b).abs() <= EPS_CELLS * a.abs().max(b.abs())
}

pub(crate) fn body_thicknesses(
    histories: &[FeatureHistory],
    lanes: &[FeatureInputLane],
    votes: &StreamVotes,
) -> HashMap<String, f64> {
    let mut thicknesses = HashMap::new();
    for feature in histories
        .iter()
        .flat_map(|history| &history.features)
        .filter(|feature| feature.input_class.as_deref() == Some(BODY_CLASS))
    {
        let values = lanes.iter();
        let thickness =
            votes.stored(values.map(|lane| (lane, scalar(lane, feature, BODY_THICKNESS_NAME))));
        thicknesses.extend(thickness.map(|thickness| (feature.id.clone(), thickness)));
    }
    thicknesses
}

#[cfg(test)]
mod tests {
    use crate::test_support::history::bare_lane;
    use crate::test_support::history::classed_feature;

    use super::*;
    use crate::records::{FeatureInputName, FeatureInputScalar, FeatureInputScalarRole, ObjectId};
    use cadmpeg_ir::scalar::FiniteReal;

    fn history() -> FeatureHistory {
        crate::test_support::history::history(vec![
            classed_feature("template", 2, Some(TEMPLATE_CLASS)),
            classed_feature("gauge", 3, Some(GAUGE_TABLE_CLASS)),
            classed_feature("flange", 4, Some("moSMBaseFlange_c")),
        ])
    }

    fn dimension(cells: [f64; 4]) -> Vec<u8> {
        let mut bytes = THICKNESS_DECLARATION.to_vec();
        bytes.extend_from_slice(&[7; 40]);
        let first = bytes.len();
        bytes.resize(first + CELL_GAPS[3] + 8, 7);
        for (gap, cell) in CELL_GAPS.iter().zip(cells) {
            bytes[first + gap..first + gap + 8].copy_from_slice(&cell.to_le_bytes());
        }
        bytes.extend_from_slice(&[7; 30]);
        bytes
    }

    fn lane(payload: Vec<u8>, scalars: Vec<(&str, f64)>) -> FeatureInputLane {
        let object = |source: u32, offset: u64| FeatureInputName {
            id: format!("name:{source}"),
            parent: "lane".into(),
            ordinal: 0,
            offset,
            object_id: ObjectId::from_value(source),
            value: format!("object-{source}"),
        };
        let flange = u64::try_from(payload.len()).unwrap() - 10;
        let mut names = vec![object(2, 0), object(3, 10), object(4, flange)];
        let mut records = Vec::new();
        for (index, (name, value)) in scalars.into_iter().enumerate() {
            names.push(FeatureInputName {
                id: format!("scalar-name:{index}"),
                parent: "lane".into(),
                ordinal: 0,
                offset: 0,
                object_id: None,
                value: name.into(),
            });
            records.push(FeatureInputScalar {
                id: format!("scalar:{index}"),
                parent: "lane".into(),
                feature_ref: Some("template".into()),
                ordinal: 0,
                offset: 0,
                object_id: Some(1),
                name: format!("scalar-name:{index}"),
                value: Some(FiniteReal::new(value).unwrap()),
                role: FeatureInputScalarRole::Native,
                operands: Vec::new(),
                archive_class: None,
                archive_object_id: None,
            });
        }
        FeatureInputLane {
            native_payload: payload.into(),
            names,
            scalars: records,
            ..bare_lane("lane")
        }
    }

    fn stream(cells: [f64; 4]) -> Vec<u8> {
        let mut payload = vec![7; 20];
        payload.extend_from_slice(&dimension(cells));
        payload.extend_from_slice(&[7; 20]);
        payload
    }

    #[test]
    fn the_active_configuration_decides_where_the_lanes_disagree() {
        let mut second = lane(stream([0.003; 4]), vec![("D1", 0.0015)]);
        second.id = "second".into();
        second.configuration = Some("1".into());
        let lanes = [lane(stream([0.0025; 4]), vec![("D1", 0.0015)]), second];
        for (active, thickness) in [(None, None), (Some(1), Some(0.003))] {
            let found = read(&[history()], &lanes, &StreamVotes::new(active));
            assert_eq!(found[0].thickness, thickness);
            assert_eq!(found[0].radius, Some(0.0015));
        }
    }

    #[test]
    fn a_lane_without_a_value_leaves_it_to_the_lanes_that_store_it() {
        let first = lane(stream([0.0025; 4]), vec![("D1", 0.0015)]);
        let silent = lane(vec![7; 60], Vec::new());
        for lanes in [[first.clone(), silent.clone()], [silent, first]] {
            let found = read(&[history()], &lanes, &StreamVotes::default());
            assert_eq!(found[0].thickness, Some(0.0025));
            assert_eq!(found[0].radius, Some(0.0015));
        }
    }
}
