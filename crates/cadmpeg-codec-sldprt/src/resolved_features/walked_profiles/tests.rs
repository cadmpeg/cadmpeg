// SPDX-License-Identifier: Apache-2.0

use super::bind;
use crate::brep::feature_source::FeatureSourceId;
use crate::records::{
    Feature, FeatureHistory, FeatureInputLane, FeatureInputName, FeatureSource, ObjectId,
};
use crate::test_support::history::bare_feature;
use crate::test_support::history::history;
use std::collections::HashMap;

use crate::test_support::history::bare_lane;

fn feature(source: u32) -> Feature {
    Feature {
        source_id: Some(FeatureSource::Id(
            FeatureSourceId::try_from(source).unwrap(),
        )),
        ordinal: source,
        name: format!("Feature{source}"),
        kind: "Extrude".into(),
        ..bare_feature(&format!("synthetic:feature#{source}"))
    }
}

fn classed(source: u32, input_class: &str) -> Feature {
    Feature {
        input_class: Some(input_class.into()),
        ..feature(source)
    }
}

/// A lane that names each feature of `history`, at offsets 100 apart.
fn naming_lane(history: &FeatureHistory) -> FeatureInputLane {
    let names = history
        .features
        .iter()
        .enumerate()
        .map(|(i, f)| FeatureInputName {
            id: format!("name-{i}"),
            parent: "lane".into(),
            ordinal: u32::try_from(i).unwrap(),
            offset: u64::try_from(i * 100).unwrap(),
            value: f.name.clone(),
            object_id: ObjectId::from_value(f.source_value().unwrap()),
        })
        .collect();
    FeatureInputLane {
        names,
        ..bare_lane("lane")
    }
}

/// Walked inputs that put `Feature20` in the block of `Feature30`.
fn feature20_in_feature30() -> HashMap<String, Vec<(String, String)>> {
    HashMap::from([(
        "lane".into(),
        vec![("Feature30".into(), "Feature20".into())],
    )])
}

fn profile(history: &FeatureHistory, index: usize) -> Option<&str> {
    history.features[index]
        .properties
        .get("Profile")
        .map(String::as_str)
}

#[test]
fn walked_revolve_profile_requires_one_named_sketch_and_lane_agreement() {
    let sketch = classed(20, "moProfileFeature_c");
    let revolve = classed(30, "moRevolution_c");
    let history = history(vec![sketch, revolve]);
    let lane = naming_lane(&history);

    let mut histories = [history.clone()];
    let inputs = feature20_in_feature30();
    bind(&mut histories, std::slice::from_ref(&lane), &inputs);
    assert_eq!(profile(&histories[0], 1), Some("20"));
    let mut explicit = [history.clone()];
    explicit[0].features[1]
        .properties
        .insert(cadmpeg_core::nonblank_literal!("Profile"), "99".into());
    bind(&mut explicit, std::slice::from_ref(&lane), &inputs);
    assert_eq!(profile(&explicit[0], 1), Some("99"));
    for class in ["moRevCutThin_c", "moRevolvRefSurf_c", "moRefPlane_c"] {
        let mut other = history.clone();
        other.features[1].input_class = Some(class.into());
        let mut others = [other];
        bind(&mut others, std::slice::from_ref(&lane), &inputs);
        let bound = (class != "moRefPlane_c").then_some("20");
        assert_eq!(profile(&others[0], 1), bound, "{class}");
    }
    let mut helix = history.clone();
    helix.features[1].input_class = Some("moHelix_c".into());
    let mut helices = [helix];
    bind(&mut helices, std::slice::from_ref(&lane), &inputs);
    assert_eq!(profile(&helices[0], 1), Some("20"));
    let mut duplicate_lane = lane.clone();
    let mut duplicate_name = duplicate_lane.names[1].clone();
    duplicate_name.object_id = ObjectId::from_value(40);
    duplicate_lane.names.push(duplicate_name);
    let mut duplicate = [history.clone()];
    bind(&mut duplicate, &[duplicate_lane], &inputs);
    assert_eq!(profile(&duplicate[0], 1), None);
    let mut repeated = [history.clone(), history.clone()];
    bind(&mut repeated, std::slice::from_ref(&lane), &inputs);
    assert!(repeated.iter().all(|history| profile(history, 1).is_none()));
    let mut absent = [history.clone()];
    bind(&mut absent, std::slice::from_ref(&lane), &HashMap::new());
    assert_eq!(profile(&absent[0], 1), None);
    let mut other = lane.clone();
    other.id = "other".into();
    let mut conflicting = inputs;
    conflicting.insert(
        "other".into(),
        vec![("Feature30".into(), "other sketch".into())],
    );
    let mut rejected = [history];
    bind(&mut rejected, &[lane, other], &conflicting);
    assert_eq!(profile(&rejected[0], 1), None);
}

#[test]
fn an_extrusion_takes_the_profile_feature_its_block_holds() {
    for (class, binds) in [
        ("moExtrusion_c", true),
        ("moICE_c", true),
        ("moCut_c", true),
        ("moHelix_c", true),
        ("moSweepThread_c", false),
    ] {
        let sketch = classed(20, "moProfileFeature_c");
        let owner = classed(30, class);
        let history = history(vec![sketch, owner]);
        let lane = naming_lane(&history);
        let mut histories = [history];
        let inputs = feature20_in_feature30();
        bind(&mut histories, std::slice::from_ref(&lane), &inputs);
        assert_eq!(profile(&histories[0], 1), binds.then_some("20"), "{class}");
    }
}

#[test]
fn an_extrusion_takes_its_block_profile_across_intervening_features() {
    let sketch = classed(20, "moProfileFeature_c");
    let plane = classed(25, "moRefPlane_c");
    let other = classed(27, "moProfileFeature_c");
    let extrusion = classed(30, "moExtrusion_c");
    let history = history(vec![sketch, plane, other, extrusion]);
    let lane = naming_lane(&history);
    let mut histories = [history];
    let inputs = feature20_in_feature30();
    bind(&mut histories, std::slice::from_ref(&lane), &inputs);
    assert_eq!(profile(&histories[0], 3), Some("20"));
    assert_eq!(profile(&histories[0], 2), None);
}
