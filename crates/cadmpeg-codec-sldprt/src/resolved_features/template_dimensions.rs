// SPDX-License-Identifier: Apache-2.0
//! The thickness and the bend radius that a sheet-metal template
//! (`moTemplateSheetMetal_c`) stores beside the rounded numbers of its
//! Keywords text (`docs/formats/sldprt.md` §2, sheet metal).
//!
//! The thickness is the value of the template's thickness dimension object,
//! a `ParallelPlaneDistanceDim_c` that the object stream declares after the
//! template. The object stores that value in four f64 cells. The bend radius
//! is the template's own scalar named `D1`.

use std::collections::HashMap;

use cadmpeg_core::decode::View;

use super::sheet_classes::{BODY_CLASS, GAUGE_TABLE_CLASS, TEMPLATE_CLASS};
use crate::records::{Feature, FeatureHistory, FeatureInputLane, ObjectId};

const RADIUS_NAME: &str = "D1";
/// The name of the thickness scalar of a body's sheet-metal feature.
const BODY_THICKNESS_NAME: &str = "D7";

/// The class declaration of the thickness dimension object: the class marker
/// `ff ff 01 00`, the u16 length of the name, and the name.
const THICKNESS_DECLARATION: &[u8] = b"\xff\xff\x01\x00\x1a\x00ParallelPlaneDistanceDim_c";
/// The bytes of the thickness dimension object that hold its value cells,
/// from the start of its class declaration.
const OBJECT_SPAN: usize = 700;
/// The distances from the first value cell to the four value cells.
const CELL_GAPS: [usize; 4] = [0, 24, 170, 194];
/// The relative difference within which the four cells state one value.
const EPS_CELLS: f64 = 1.0e-9;
/// The least thickness, in metres, a value cell states.
const THICKNESS_FLOOR: f64 = 1.0e-5;
/// The greatest thickness, in metres, a value cell states.
const THICKNESS_CEILING: f64 = 0.1;

/// What the object stream states exactly of one sheet-metal template.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct TemplateDimensions {
    /// The history record of the template.
    pub(crate) feature: String,
    /// The thickness in metres, where its dimension object states one.
    pub(crate) thickness: Option<f64>,
    /// The bend radius in metres, where the template holds one scalar `D1`.
    pub(crate) radius: Option<f64>,
}

/// One lane's reading, as the bits of each value, so that lanes compare
/// exactly.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Reading {
    thickness: Option<u64>,
    radius: Option<u64>,
}

/// The sheet-metal templates of `histories`, with what each lane of `lanes`
/// that holds the template's object states. A value that the lanes holding
/// the object do not agree on, or that no lane states, is `None`.
pub(crate) fn read(
    histories: &[FeatureHistory],
    lanes: &[FeatureInputLane],
) -> Vec<TemplateDimensions> {
    let mut templates = Vec::new();
    for history in histories {
        let mut by_source = HashMap::<u32, Option<&Feature>>::new();
        for feature in &history.features {
            if let Some(source) = feature.source_value() {
                by_source
                    .entry(source)
                    .and_modify(|slot| *slot = None)
                    .or_insert(Some(feature));
            }
        }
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
                .filter_map(|lane| lane_reading(lane, feature, source, &by_source))
                .collect::<Vec<_>>();
            let stated = agreed(&readings);
            templates.push(TemplateDimensions {
                feature: feature.id.clone(),
                thickness: stated.thickness.map(f64::from_bits),
                radius: stated.radius.map(f64::from_bits),
            });
        }
    }
    templates
}

/// The values that every reading states alike.
fn agreed(readings: &[Reading]) -> Reading {
    let Some((first, rest)) = readings.split_first() else {
        return Reading::default();
    };
    Reading {
        thickness: first
            .thickness
            .filter(|_| rest.iter().all(|other| other.thickness == first.thickness)),
        radius: first
            .radius
            .filter(|_| rest.iter().all(|other| other.radius == first.radius)),
    }
}

/// What `lane` states of the template `feature` whose object identifier is
/// `source`, or `None` where the lane holds no such object.
fn lane_reading(
    lane: &FeatureInputLane,
    feature: &Feature,
    source: u32,
    by_source: &HashMap<u32, Option<&Feature>>,
) -> Option<Reading> {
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
    let at = order.iter().position(|&(_, id)| id == source)?;
    let end = match order[at + 1..]
        .iter()
        .find(|&&(_, id)| !is_gauge_table(by_source, id))
    {
        Some(&(offset, _)) => usize::try_from(offset).ok()?,
        None => lane.native_payload.len(),
    };
    let window = lane.native_payload.get(usize::try_from(start).ok()?..end)?;
    Some(Reading {
        thickness: thickness(window).map(f64::to_bits),
        radius: scalar(lane, feature, RADIUS_NAME).map(f64::to_bits),
    })
}

/// Whether the object `id` is a sheet-metal gauge table, which the stream
/// can write between a template and the objects that follow it.
fn is_gauge_table(by_source: &HashMap<u32, Option<&Feature>>, id: u32) -> bool {
    matches!(by_source.get(&id), Some(Some(feature))
        if feature.input_class.as_deref() == Some(GAUGE_TABLE_CLASS))
}

/// The thickness the first thickness dimension object of `window` states: the
/// value of its four value cells. Two readings that differ state none.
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

/// The value that the four cells at `at` and the gaps after it state alike,
/// where it is a plausible thickness.
fn cells_at(object: &[u8], at: usize) -> Option<f64> {
    let value = View::f64_le_at(object, at)?;
    if !(THICKNESS_FLOOR..=THICKNESS_CEILING).contains(&value) {
        return None;
    }
    CELL_GAPS
        .iter()
        .all(|gap| View::f64_le_at(object, at + gap).is_some_and(|other| same_length(value, other)))
        .then_some(value)
}

/// Whether two lengths in metres are one value: equal up to the last bits.
pub(crate) fn same_length(a: f64, b: f64) -> bool {
    (a - b).abs() <= EPS_CELLS * a.abs().max(b.abs())
}

/// The thickness in metres that the scalar `D7` of each body's sheet-metal
/// feature (`moSheetMetal_c`) of `histories` states, by history record, where
/// every lane that holds the scalar states one value.
pub(crate) fn body_thicknesses(
    histories: &[FeatureHistory],
    lanes: &[FeatureInputLane],
) -> HashMap<String, f64> {
    let mut thicknesses = HashMap::new();
    for feature in histories
        .iter()
        .flat_map(|history| &history.features)
        .filter(|feature| feature.input_class.as_deref() == Some(BODY_CLASS))
    {
        let mut values = lanes
            .iter()
            .filter_map(|lane| scalar(lane, feature, BODY_THICKNESS_NAME).map(f64::to_bits));
        let Some(first) = values.next() else {
            continue;
        };
        if values.all(|other| other == first) {
            thicknesses.insert(feature.id.clone(), f64::from_bits(first));
        }
    }
    thicknesses
}

/// The value of the one scalar named `name` that `lane` holds for `feature`.
/// Two such scalars with different values state none.
fn scalar(lane: &FeatureInputLane, feature: &Feature, name: &str) -> Option<f64> {
    let names = lane
        .names
        .iter()
        .map(|entry| (entry.id.as_str(), entry.value.as_str()))
        .collect::<HashMap<_, _>>();
    let mut found: Option<u64> = None;
    for record in &lane.scalars {
        if record.feature_ref.as_deref() != Some(feature.id.as_str())
            || names.get(record.name.as_str()) != Some(&name)
        {
            continue;
        }
        let bits = record.value?.get().to_bits();
        match found {
            None => found = Some(bits),
            Some(prior) if prior == bits => {}
            Some(_) => return None,
        }
    }
    found.map(f64::from_bits)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;
    use crate::records::{
        FeatureInputName, FeatureInputScalar, FeatureInputScalarRole, FeatureSource,
    };
    use cadmpeg_ir::scalar::FiniteReal;

    fn feature(id: &str, source: u32, class: Option<&str>) -> Feature {
        Feature {
            id: id.into(),
            parent: "history".into(),
            xml_tag: "Feature".into(),
            tree_parent: None,
            source_id: FeatureSource::from_value(source),
            ordinal: source,
            name: id.into(),
            kind: "Feature".into(),
            input_class: class.map(Into::into),
            suppressed: false,
            parameters: BTreeMap::new(),
            dimension_properties: BTreeMap::new(),
            properties: BTreeMap::new(),
            text: None,
            content: Vec::new(),
        }
    }

    fn history() -> FeatureHistory {
        FeatureHistory {
            id: "history".into(),
            part_name: None,
            properties: BTreeMap::new(),
            content: Vec::new(),
            configurations: Vec::new(),
            features: vec![
                feature("template", 2, Some(TEMPLATE_CLASS)),
                feature("gauge", 3, Some(GAUGE_TABLE_CLASS)),
                feature("flange", 4, Some("moSMBaseFlange_c")),
            ],
        }
    }

    /// The thickness dimension object with its four cells at the fixed gaps.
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
            id: "lane".into(),
            configuration: None,
            native_payload: payload.into(),
            classes: Vec::new(),
            names,
            scalars: records,
            relation_bindings: Vec::new(),
            relation_instances: Vec::new(),
            body_selections: Vec::new(),
            edge_selections: Vec::new(),
            surface_selections: Vec::new(),
            generated_surface_identities: Vec::new(),
            references: Vec::new(),
            sketch_entities: Vec::new(),
        }
    }

    /// A stream of a template, a gauge table whose own bytes precede the
    /// dimension object, and a base flange.
    fn stream(cells: [f64; 4]) -> Vec<u8> {
        let mut payload = vec![7; 20];
        payload.extend_from_slice(&dimension(cells));
        payload.extend_from_slice(&[7; 20]);
        payload
    }

    #[test]
    fn a_dimension_object_after_a_gauge_table_states_the_thickness() {
        let lane = lane(stream([0.0025; 4]), vec![("D1", 0.0015)]);
        let found = read(&[history()], &[lane]);
        assert_eq!(
            found,
            vec![TemplateDimensions {
                feature: "template".into(),
                thickness: Some(0.0025),
                radius: Some(0.0015),
            }]
        );
    }

    #[test]
    fn cells_that_differ_state_no_thickness() {
        let lane = lane(stream([0.0025, 0.0025, 0.003, 0.0025]), Vec::new());
        assert_eq!(read(&[history()], &[lane])[0].thickness, None);
    }

    #[test]
    fn cells_computed_to_the_last_bit_state_one_thickness() {
        let near = 0.0025 * (1.0 + 1.0e-12);
        let lane = lane(stream([0.0025, 0.0025, near, 0.0025]), Vec::new());
        assert_eq!(read(&[history()], &[lane])[0].thickness, Some(0.0025));
    }

    #[test]
    fn a_value_beyond_the_thickness_bounds_is_no_thickness() {
        for value in [0.5, 0.0, 1.0e-9] {
            let lane = lane(stream([value; 4]), Vec::new());
            assert_eq!(read(&[history()], &[lane])[0].thickness, None);
        }
    }

    #[test]
    fn two_different_values_in_the_object_state_none() {
        let mut payload = stream([0.0025; 4]);
        let second = payload.len();
        payload.extend_from_slice(&[7; 300]);
        for (gap, cell) in CELL_GAPS.iter().zip([0.004_f64; 4]) {
            let at = second + gap;
            payload[at..at + 8].copy_from_slice(&cell.to_le_bytes());
        }
        let lane = lane(payload, Vec::new());
        assert_eq!(read(&[history()], &[lane])[0].thickness, None);
    }

    #[test]
    fn lanes_that_disagree_state_nothing() {
        let first = lane(stream([0.0025; 4]), vec![("D1", 0.0015)]);
        let second = lane(stream([0.003; 4]), vec![("D1", 0.0015)]);
        let found = read(&[history()], &[first, second]);
        assert_eq!(found[0].thickness, None);
        assert_eq!(found[0].radius, Some(0.0015));
    }

    #[test]
    fn two_radius_scalars_with_different_values_state_none() {
        let lane = lane(
            stream([0.0025; 4]),
            vec![("D1", 0.0015), ("D1", 0.002), ("D2", 0.5)],
        );
        assert_eq!(read(&[history()], &[lane])[0].radius, None);
    }

    #[test]
    fn a_lane_without_the_template_states_nothing() {
        let found = read(&[history()], &[]);
        assert_eq!(found[0].thickness, None);
        assert_eq!(found[0].radius, None);
    }
}
