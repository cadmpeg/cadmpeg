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
}
