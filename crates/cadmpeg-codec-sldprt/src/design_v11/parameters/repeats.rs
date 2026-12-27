// SPDX-License-Identifier: Apache-2.0
//! Dimensions that a history record repeats from another record.
//!
//! The history shows the dimensions of a sketch again on a sketch alias
//! `<base><n>` and on the feature that consumes the sketch, such as the one
//! whose object holds the sketch. It can also show the dimensions of the plane
//! of that sketch. The scalar of such a dimension is the one the sketch or the
//! plane holds.

use std::collections::{BTreeMap, HashMap, HashSet};

use cadmpeg_core::text::NonBlankString;

use super::Decoded;
use crate::history::bind::{repeats_sketch_record, sketch_alias_base_name};
use crate::records::{Feature, FeatureHistory, FeatureInputLane};
use crate::resolved_features::edge_flanges::EdgeFlange;
use crate::resolved_features::profiles::ExactProfiles;
use crate::resolved_features::scalars::FeatureObjects;
use crate::sole::sole;

const SKETCH_TAG: &str = "Sketch";

impl<'a> Decoded<'a> {
    pub(in crate::design_v11) fn repeat_dimensions(&mut self, histories: &'a [FeatureHistory]) {
        for history in histories {
            let mut records = history.features.iter().collect::<Vec<_>>();
            records.sort_by_key(|record| record.ordinal);
            let mut sketches = HashMap::<_, Vec<_>>::new();
            for &record in records.iter().filter(|record| record.xml_tag == SKETCH_TAG) {
                sketches
                    .entry(record.name.as_str())
                    .or_default()
                    .push(record);
            }
            for &record in &records {
                if let Some(base) = aliased(record, &sketches) {
                    self.take_scalars(record, base);
                }
            }
            for pair in records.windows(2) {
                if let [sketch, consumer] = pair {
                    if shows_sketch(consumer, sketch) {
                        self.take_scalars(consumer, sketch);
                    }
                }
            }
        }
    }

    fn take_scalars(&mut self, record: &'a Feature, source: &Feature) {
        for name in record.parameters.keys().map(NonBlankString::as_str) {
            if self.named.contains_key(&(record.id.as_str(), name)) {
                continue;
            }
            if let Some(scalars) = self.named.get(&(source.id.as_str(), name)).cloned() {
                self.named.insert((record.id.as_str(), name), scalars);
                if self.numbered.contains(&(source.id.as_str(), name)) {
                    self.numbered.insert((record.id.as_str(), name));
                }
            }
        }
    }
}

const TRANSFORM_FOLDER_CLASS: &str = "moFoldUpDownSketchFolder_c";
const DETACHED_CLASSES: [&str; 2] = ["moPLine_c", "moPlanarSurface_c"];
const DETACHED_DIMENSIONS: usize = 2;

/// The records whose dimensions a record can show again.
#[derive(Debug, Default)]
pub(in crate::design_v11) struct Shown<'a> {
    pub(in crate::design_v11) records: HashMap<&'a str, Vec<&'a str>>,
    /// The pairs of a record and a sketch or a plane that its object holds. Only the name and the
    /// text of a dimension tell that the record shows it.
    pub(in crate::design_v11) assumed: HashSet<(&'a str, &'a str)>,
}

impl<'a> Shown<'a> {
    /// The records that `record` leads to, and whether the way there is assumed. Those with a
    /// known way stand first.
    pub(in crate::design_v11) fn reached(&self, record: &str) -> Vec<(&'a str, bool)> {
        let mut reached = Vec::<(&'a str, bool)>::new();
        for assumed in [false, true] {
            let mut next = None;
            loop {
                let from = match next {
                    None => record,
                    Some(place) => match reached.get(place) {
                        Some((from, _)) => *from,
                        None => break,
                    },
                };
                next = Some(next.map_or(0, |place| place + 1));
                for &source in self.records.get(from).into_iter().flatten() {
                    let known = assumed || !self.assumed.contains(&(from, source));
                    let new = source != record && reached.iter().all(|(held, _)| *held != source);
                    if known && new {
                        reached.push((source, assumed));
                    }
                }
            }
        }
        reached
    }
}

pub(in crate::design_v11) fn shown_records<'a>(
    histories: &'a [FeatureHistory],
    flanges: &'a [EdgeFlange],
    lanes: &[FeatureInputLane],
    exact: &ExactProfiles,
) -> Shown<'a> {
    let mut shown = HashMap::<_, Vec<_>>::new();
    let mut assumed = HashSet::new();
    for history in histories {
        let mut records = history.features.iter().collect::<Vec<_>>();
        records.sort_by_key(|record| record.ordinal);
        for (index, &record) in records.iter().enumerate() {
            let earlier = &records[..index];
            let source = consumed(record, earlier)
                .or_else(|| base(record, earlier))
                .or_else(|| detached(record, earlier));
            if let Some(source) = source {
                shown
                    .entry(record.id.as_str())
                    .or_default()
                    .push(source.id.as_str());
            }
        }
    }
    for flange in flanges {
        for bend in &flange.bends {
            shown
                .entry(bend.as_str())
                .or_default()
                .push(flange.feature.as_str());
        }
    }
    let numbered = numbered(histories);
    for lane in lanes {
        let mut held = Vec::new();
        for (number, &record) in &numbered {
            let children = exact.children(&lane.id, *number).iter();
            let sketches = children.filter(|child| {
                let child = numbered.get(child);
                child.is_some_and(|child| is_sketch(child))
            });
            held.extend(sketches.map(|child| (record, *child)));
        }
        let objects = FeatureObjects::new(histories, lane);
        for pointer in exact.planes(&lane.id) {
            let sketch = objects.before(pointer.site).last();
            let sketch = sketch.map(|(_, sketch)| *sketch);
            let sketch = sketch.filter(|sketch| {
                let span = objects.span(sketch);
                is_sketch(sketch) && span.is_some_and(|span| span.contains(&pointer.site))
            });
            let plane = pointer.plane.and_then(|plane| plane.feature);
            held.extend(sketch.zip(plane));
        }
        for (record, source) in held {
            let Some(source) = numbered.get(&source) else {
                continue;
            };
            let sources = shown.entry(record.id.as_str()).or_default();
            if source.id != record.id && !sources.contains(&source.id.as_str()) {
                sources.push(source.id.as_str());
                assumed.insert((record.id.as_str(), source.id.as_str()));
            }
        }
    }
    Shown {
        records: shown,
        assumed,
    }
}

fn is_sketch(record: &Feature) -> bool {
    [SKETCH_TAG, "3DSketch"].contains(&record.xml_tag.as_str())
}

/// The records by their numbers, without the numbers that more than one record has.
fn numbered(histories: &[FeatureHistory]) -> BTreeMap<u32, &Feature> {
    let records = histories.iter().flat_map(|history| &history.features);
    let mut numbered = BTreeMap::new();
    for record in records {
        if let Some(number) = record.source_value() {
            let one = numbered.entry(number).or_insert(Some(record));
            *one = one.filter(|one| one.id == record.id);
        }
    }
    let numbered = numbered.into_iter();
    numbered
        .filter_map(|(number, record)| Some((number, record?)))
        .collect()
}

fn consumed<'a>(record: &Feature, earlier: &[&'a Feature]) -> Option<&'a Feature> {
    let sketch = *earlier
        .iter()
        .rev()
        .find(|other| other.input_class.as_deref() != Some(TRANSFORM_FOLDER_CLASS))?;
    if record.xml_tag == SKETCH_TAG
        || sketch.xml_tag != SKETCH_TAG
        || sketch.content.is_empty()
        || sketch.parameters.is_empty()
    {
        return None;
    }
    let mut runs = record.content.windows(sketch.content.len());
    let run = runs.any(|run| run == sketch.content);
    let mut dimensions = sketch.parameters.iter();
    let texts = dimensions.all(|(name, text)| record.parameters.get(name) == Some(text));
    (run || texts).then_some(sketch)
}

fn base<'a>(record: &Feature, earlier: &[&'a Feature]) -> Option<&'a Feature> {
    let name = sketch_alias_base_name(&record.name)?;
    one_equal(record, earlier, |other| other.name == name)
}

fn detached<'a>(record: &Feature, earlier: &[&'a Feature]) -> Option<&'a Feature> {
    let class = record.input_class.as_deref();
    let consumes = class.is_some_and(|class| DETACHED_CLASSES.contains(&class));
    let alias = record.xml_tag == SKETCH_TAG && sketch_alias_base_name(&record.name).is_some();
    if !(consumes || alias) || record.parameters.len() < DETACHED_DIMENSIONS {
        return None;
    }
    one_equal(record, earlier, |other| {
        sketch_alias_base_name(&other.name).is_none()
    })
}

fn one_equal<'a>(
    record: &Feature,
    earlier: &[&'a Feature],
    named: impl Fn(&Feature) -> bool,
) -> Option<&'a Feature> {
    sole(earlier.iter().copied().filter(|other| {
        other.xml_tag == SKETCH_TAG
            && !other.parameters.is_empty()
            && other.parameters == record.parameters
            && other.content == record.content
            && named(other)
    }))
}

fn aliased<'a>(
    record: &Feature,
    sketches: &HashMap<&str, Vec<&'a Feature>>,
) -> Option<&'a Feature> {
    if record.xml_tag != SKETCH_TAG {
        return None;
    }
    sole(
        sketches
            .get(sketch_alias_base_name(&record.name)?)?
            .iter()
            .copied()
            .filter(|base| repeats_sketch_record(record, base)),
    )
}

fn shows_sketch(consumer: &Feature, sketch: &Feature) -> bool {
    sketch.xml_tag == SKETCH_TAG
        && consumer.xml_tag != SKETCH_TAG
        && consumer.ordinal.checked_sub(1) == Some(sketch.ordinal)
        && !consumer.parameters.is_empty()
        && consumer.parameters == sketch.parameters
        && consumer.content == sketch.content
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, HashMap};

    use super::super::{Decoded, NamedScalar};
    use super::NonBlankString;
    use crate::records::{Feature, FeatureHistory};

    fn record(ordinal: u32, tag: &str, name: &str, dimensions: &[(&str, &str)]) -> Feature {
        Feature {
            id: name.to_owned(),
            parent: "history".into(),
            xml_tag: tag.into(),
            tree_parent: None,
            source_id: None,
            ordinal,
            name: name.into(),
            kind: tag.into(),
            input_class: None,
            suppressed: false,
            parameters: dimensions
                .iter()
                .map(|(name, text)| {
                    let name = NonBlankString::new((*name).to_owned()).unwrap();
                    (name, (*text).to_owned())
                })
                .collect(),
            dimension_properties: BTreeMap::new(),
            properties: BTreeMap::new(),
            text: None,
            content: Vec::new(),
        }
    }

    fn held(records: Vec<Feature>, of: &str) -> Vec<Option<f64>> {
        let histories = [FeatureHistory {
            id: "history".into(),
            part_name: None,
            properties: BTreeMap::new(),
            content: Vec::new(),
            configurations: Vec::new(),
            features: records,
        }];
        let scalar = |value| {
            vec![NamedScalar {
                stated: None,
                driving: true,
                value: Some(value),
                class: None,
            }]
        };
        let mut decoded = Decoded {
            parameters: HashMap::new(),
            classes: HashMap::new(),
            stated: HashMap::new(),
            named: HashMap::from([
                (("Base", "D1"), scalar(0.028)),
                (("Base", "D2"), scalar(0.033)),
                (("Own", "D1"), scalar(0.5)),
            ]),
            numbered: std::collections::HashSet::new(),
            shown: std::collections::HashSet::new(),
            loose: std::collections::HashSet::new(),
            by_name: HashMap::new(),
        };
        decoded.repeat_dimensions(&histories);
        ["D1", "D2"]
            .iter()
            .map(|name| decoded.named.get(&(of, *name))?.first()?.value)
            .collect()
    }

    const SHOWN: [(&str, &str); 2] = [("D1", "28"), ("D2", "33")];
    const BOTH: [Option<f64>; 2] = [Some(0.028), Some(0.033)];

    #[test]
    fn a_sketch_alias_holds_the_scalars_of_its_base() {
        let base = || record(1, "Sketch", "Base", &SHOWN);
        let alias = |dimensions| record(5, "Sketch", "Base<2>", dimensions);
        assert_eq!(held(vec![base(), alias(&SHOWN)], "Base<2>"), BOTH);
        let other = [("D1", "28"), ("D2", "34")];
        assert_eq!(held(vec![base(), alias(&other)], "Base<2>"), [None, None]);
        assert_eq!(
            held(vec![base(), base(), alias(&SHOWN)], "Base<2>"),
            [None, None]
        );
    }

    #[test]
    fn a_feature_that_shows_the_sketch_before_it_holds_its_scalars() {
        let base = || record(1, "Sketch", "Base", &SHOWN);
        assert_eq!(
            held(vec![base(), record(2, "Feature", "Split", &SHOWN)], "Split"),
            BOTH
        );
        assert_eq!(
            held(vec![base(), record(2, "Feature", "Own", &SHOWN)], "Own"),
            [Some(0.5), Some(0.033)]
        );
        for later in [
            record(3, "Feature", "Split", &SHOWN),
            record(2, "Feature", "Split", &SHOWN[..1]),
            record(2, "Sketch", "Split", &SHOWN),
        ] {
            assert_eq!(held(vec![base(), later], "Split"), [None, None]);
        }
    }

    fn listed(mut record: Feature, class: Option<&str>, content: &[&str]) -> Feature {
        use crate::records::FeatureContent;
        let item = |name: &&str| FeatureContent::Dimension((*name).to_owned());
        record.input_class = class.map(str::to_owned);
        record.content = content.iter().map(item).collect();
        record
    }

    #[test]
    fn a_feature_after_the_folder_of_a_sketch_holds_the_scalars_of_the_sketch() {
        let sketch = listed(record(1, "Sketch", "Base", &SHOWN), None, &["D2", "D1"]);
        let class = Some(super::TRANSFORM_FOLDER_CLASS);
        let folder = listed(record(2, "Feature", "Folder", &[]), class, &[]);
        let own = [("D1", "28"), ("D2", "33"), ("D4", "90°")];
        let bend = record(3, "Feature", "Bend", &own);
        let bend = listed(bend, Some("moOneBend_c"), &["D2", "D1", "D4"]);
        assert_eq!(held(vec![sketch, folder, bend], "Bend"), BOTH);
    }

    fn sources(records: Vec<Feature>, flanges: &[super::EdgeFlange]) -> Vec<String> {
        let last = records.last().unwrap().id.clone();
        let histories = [FeatureHistory {
            id: "history".into(),
            part_name: None,
            properties: BTreeMap::new(),
            content: Vec::new(),
            configurations: Vec::new(),
            features: records,
        }];
        let shown =
            super::shown_records(&histories, flanges, &[], &super::ExactProfiles::default());
        let sources = shown
            .records
            .get(last.as_str())
            .cloned()
            .unwrap_or_default();
        sources.into_iter().map(str::to_owned).collect()
    }

    #[test]
    fn a_feature_shows_the_sketch_whose_dimensions_it_lists_among_its_own() {
        let sketch = || listed(record(1, "Sketch", "Base", &SHOWN), None, &["D2", "D1"]);
        let folder = || {
            let class = Some(super::TRANSFORM_FOLDER_CLASS);
            listed(record(2, "Feature", "Folder", &[]), class, &[])
        };
        let bend = |dimensions: &[(&str, &str)], content: &[&str]| {
            let bend = record(3, "Feature", "Bend", dimensions);
            listed(bend, Some("moOneBend_c"), content)
        };
        let own = [("D1", "28"), ("D2", "33"), ("D4", "90°")];
        let run = bend(&own, &["D1", "D2", "D1", "D4"]);
        assert_eq!(sources(vec![sketch(), folder(), run], &[]), ["Base"]);
        let hidden = bend(&[("D1", "28"), ("D2", "7")], &["D2", "D1", "D2"]);
        assert_eq!(sources(vec![sketch(), folder(), hidden], &[]), ["Base"]);
        let texts = bend(&own, &["D2", "D4", "D1"]);
        assert_eq!(sources(vec![sketch(), texts], &[]), ["Base"]);
        let neither = bend(&[("D1", "28"), ("D2", "7")], &["D2", "D4", "D1"]);
        assert!(sources(vec![sketch(), neither], &[]).is_empty());
        let other = record(2, "Feature", "Boss", &[]);
        let apart = bend(&own, &["D2", "D1"]);
        assert!(sources(vec![sketch(), other, apart], &[]).is_empty());
    }

    #[test]
    fn a_split_line_shows_the_one_equal_sketch_before_it() {
        let sketch = |ordinal, name| listed(record(ordinal, "Sketch", name, &SHOWN), None, &["D1"]);
        let boss = || record(3, "Feature", "Boss", &[]);
        let split = |class| listed(record(4, "Feature", "Split", &SHOWN), Some(class), &["D1"]);
        assert_eq!(
            sources(vec![sketch(1, "Base"), boss(), split("moPLine_c")], &[]),
            ["Base"]
        );
        let two = vec![
            sketch(1, "Base"),
            sketch(2, "Twin"),
            boss(),
            split("moPLine_c"),
        ];
        assert!(sources(two, &[]).is_empty());
        let boss_like = vec![sketch(1, "Base"), boss(), split("moICE_c")];
        assert!(sources(boss_like, &[]).is_empty());
    }

    #[test]
    fn a_sketch_alias_shows_its_base_under_any_class_and_name() {
        let base = |name| {
            let sketch = record(1, "Sketch", name, &SHOWN);
            listed(sketch, Some("mo3DProfileFeature_c"), &[])
        };
        let alias = || {
            let alias = record(5, "Sketch", "Base<2>", &SHOWN);
            listed(alias, Some("moProfileFeature_c"), &[])
        };
        assert_eq!(sources(vec![base("Base"), alias()], &[]), ["Base"]);
        assert_eq!(sources(vec![base("Renamed"), alias()], &[]), ["Renamed"]);
    }
}
