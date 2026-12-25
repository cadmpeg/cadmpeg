// SPDX-License-Identifier: Apache-2.0
//! Dimensions that a history record repeats from another record.
//!
//! The history shows the dimensions of a sketch again on a sketch alias
//! `<base><n>` and on the feature that consumes the sketch. The scalar of
//! such a dimension is the one the sketch holds.

use std::collections::HashMap;

use cadmpeg_core::text::NonBlankString;

use super::Decoded;
use crate::history::bind::{repeats_sketch_record, sketch_alias_base_name};
use crate::records::{Feature, FeatureHistory};
use crate::resolved_features::edge_flanges::EdgeFlange;

const SKETCH_TAG: &str = "Sketch";

impl<'a> Decoded<'a> {
    /// Gives each record of `histories` that repeats the dimensions of a
    /// sketch the scalars that the sketch holds under the names for which
    /// the record holds none.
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

/// The class of the folder that holds the transformation of a sketch of a
/// folded sheet. It stands between the sketch and the feature that shows it.
const TRANSFORM_FOLDER_CLASS: &str = "moFoldUpDownSketchFolder_c";
/// The classes of the features that consume one sketch that can stand away
/// from them in the history.
const DETACHED_CLASSES: [&str; 2] = ["moPLine_c", "moPlanarSurface_c"];
/// The least number of dimensions by which a detached sketch is identified.
const DETACHED_DIMENSIONS: usize = 2;

/// The records whose dimensions each record of `histories` shows again, by
/// record id: a sketch alias shows its base, a feature the sketch that it
/// consumes, and each bend of an edge flange of `flanges` also the flange.
pub(in crate::design_v11) fn shown_records<'a>(
    histories: &'a [FeatureHistory],
    flanges: &'a [EdgeFlange],
) -> HashMap<&'a str, Vec<&'a str>> {
    let mut shown = HashMap::<_, Vec<_>>::new();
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
    shown
}

/// The sketch just before the feature `record`, where the feature lists the
/// dimensions of that sketch among its own: with no other one between, or with
/// the text of each.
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

/// The one earlier sketch that the sketch alias `record` names, where both
/// show the same dimensions and content. Its class does not matter: an alias
/// of a spatial sketch can have the class of a planar one.
fn base<'a>(record: &Feature, earlier: &[&'a Feature]) -> Option<&'a Feature> {
    let name = sketch_alias_base_name(&record.name)?;
    one_equal(record, earlier, |other| other.name == name)
}

/// The one earlier sketch whose dimensions and content `record` repeats,
/// where `record` is a split line, a planar surface, or an alias of a sketch
/// that has another name now.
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

/// The one sketch of `earlier` that `named` holds for and that shows exactly
/// the dimensions and the content of `record`.
fn one_equal<'a>(
    record: &Feature,
    earlier: &[&'a Feature],
    named: impl Fn(&Feature) -> bool,
) -> Option<&'a Feature> {
    let mut sketches = earlier.iter().copied().filter(|other| {
        other.xml_tag == SKETCH_TAG
            && !other.parameters.is_empty()
            && other.parameters == record.parameters
            && other.content == record.content
            && named(other)
    });
    let sketch = sketches.next()?;
    sketches.next().is_none().then_some(sketch)
}

/// The one sketch record that the sketch alias `record` repeats.
fn aliased<'a>(
    record: &Feature,
    sketches: &HashMap<&str, Vec<&'a Feature>>,
) -> Option<&'a Feature> {
    if record.xml_tag != SKETCH_TAG {
        return None;
    }
    let mut bases = sketches
        .get(sketch_alias_base_name(&record.name)?)?
        .iter()
        .copied()
        .filter(|base| repeats_sketch_record(record, base));
    let base = bases.next()?;
    bases.next().is_none().then_some(base)
}

/// Whether `consumer`, the record after `sketch`, is a feature that shows
/// exactly the dimensions of that sketch.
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

    /// The numbers that `records` hold after the repeat, where the record
    /// `Base` holds `D1` = 0.028 and `D2` = 0.033 and the record `Own` holds
    /// `D1` = 0.5.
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
        // Another display, or two bases, is no repeat.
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
        // A scalar of its own stays.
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

    #[test]
    fn a_feature_after_an_alias_holds_the_scalars_of_the_base() {
        let records = vec![
            record(1, "Sketch", "Base", &SHOWN),
            record(4, "Sketch", "Base<2>", &SHOWN),
            record(5, "Feature", "Split", &SHOWN),
        ];
        assert_eq!(held(records, "Split"), BOTH);
    }

    fn listed(mut record: Feature, class: Option<&str>, content: &[&str]) -> Feature {
        use crate::records::FeatureContent;
        let item = |name: &&str| FeatureContent::Dimension((*name).to_owned());
        record.input_class = class.map(str::to_owned);
        record.content = content.iter().map(item).collect();
        record
    }

    /// The records that the last of `records` shows, the bends of `flanges`
    /// among them.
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
        let shown = super::shown_records(&histories, flanges);
        let sources = shown.get(last.as_str()).cloned().unwrap_or_default();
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
        // A run of the sketch's dimensions, whose last can have the text of its own.
        let run = bend(&own, &["D1", "D2", "D1", "D4"]);
        assert_eq!(sources(vec![sketch(), folder(), run], &[]), ["Base"]);
        let hidden = bend(&[("D1", "28"), ("D2", "7")], &["D2", "D1", "D2"]);
        assert_eq!(sources(vec![sketch(), folder(), hidden], &[]), ["Base"]);
        // No run, and the text of each.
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

    /// An alias of a spatial sketch has the class of a planar one, and an
    /// alias keeps the name that its sketch had.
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

    #[test]
    fn a_bend_shows_the_edge_flange_that_makes_it() {
        let flange = super::EdgeFlange {
            feature: "Flange".into(),
            source: None,
            bend: Some("Bend".into()),
            bends: vec!["Bend".into()],
            children_disagree: false,
            form: None,
            picks: None,
        };
        let records = vec![
            record(1, "Feature", "Flange", &SHOWN),
            record(4, "Feature", "Bend", &SHOWN),
        ];
        assert_eq!(sources(records, &[flange]), ["Flange"]);
    }
}
