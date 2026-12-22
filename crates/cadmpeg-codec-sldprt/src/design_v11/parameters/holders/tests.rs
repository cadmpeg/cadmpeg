// SPDX-License-Identifier: Apache-2.0

use std::collections::BTreeMap;

use cadmpeg_core::text::NonBlankString;

use super::{borne_once, Holders};
use crate::records::{Feature, FeatureHistory, FeatureSource};

fn record(number: u32, tag: &str, dimension: &str) -> Feature {
    Feature {
        id: format!("{tag}{number}"),
        parent: "history".into(),
        xml_tag: tag.into(),
        tree_parent: None,
        source_id: FeatureSource::from_value(number),
        ordinal: number,
        name: format!("{tag}{number}"),
        kind: tag.into(),
        input_class: None,
        suppressed: false,
        parameters: BTreeMap::from([(
            NonBlankString::new(dimension.to_owned()).unwrap(),
            "1".to_owned(),
        )]),
        dimension_properties: BTreeMap::new(),
        properties: BTreeMap::new(),
        text: None,
        content: Vec::new(),
    }
}

#[test]
fn a_companion_dimension_lies_between_its_sketch_and_the_next_record() {
    let histories = [FeatureHistory {
        id: "history".into(),
        part_name: None,
        properties: BTreeMap::new(),
        content: Vec::new(),
        configurations: Vec::new(),
        features: vec![
            record(41, "Feature", "D1"),
            record(26, "Sketch", "D1"),
            record(56, "Sketch", "D2"),
            record(56, "Sketch", "D2"),
        ],
    }];
    let holders = Holders::new(&histories);
    assert_eq!(holders.of(27, "D1"), Some("Sketch26"));
    assert_eq!(holders.of(40, "D1"), Some("Sketch26"));
    // No sketch of that name, no sketch, no record before it, the number of a
    // record, and two records of one number.
    for (object, name) in [(27, "D2"), (42, "D1"), (20, "D1"), (41, "D1"), (57, "D2")] {
        assert_eq!(holders.of(object, name), None, "{object} {name}");
    }
}

#[test]
fn a_number_that_several_objects_hold_is_not_borne_once() {
    let borne = borne_once([27, 28, 14, 28, 14, 14].into_iter());
    assert_eq!(borne, [27].into());
}
