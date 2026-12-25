//! Component indexes retain only sources named by the path.

use super::{component_path_features, component_path_terminal_feature};
use crate::brep::feature_source::FeatureSourceId;
use crate::records::{Feature, FeatureInputComponentPathEntry, FeatureSource};
use crate::resolved_features::feature_sources::FeatureIndex;
use crate::test_support::history::bare_feature;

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

fn component(source: u32) -> FeatureInputComponentPathEntry {
    let mut type_signature = [0; 12];
    type_signature[4..8].copy_from_slice(&source.to_le_bytes());
    FeatureInputComponentPathEntry {
        instance: None,
        type_signature: type_signature.into(),
        local_id: None,
    }
}

#[test]
fn component_indexes_preserve_ambiguous_source_identity() {
    let mut second = feature(500);
    second.id = "synthetic:feature#duplicate".into();
    let features = [feature(500), second];
    let index = FeatureIndex::new(&features);
    let components = [component(500)];
    assert!(component_path_features(&components, &index).is_empty());
    assert_eq!(component_path_terminal_feature(&components, &index), None);
}
