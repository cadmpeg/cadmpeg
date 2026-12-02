// SPDX-License-Identifier: Apache-2.0

use std::collections::BTreeMap;

use cadmpeg_ir::design::ids::FeatureId;

use super::{differences, projects, same_row, Bases};
use crate::design::configurations::{read, Configuration, OwnFeature};
use crate::records::configuration::{DesignConfiguration, DesignConfigurationKind};
use crate::test_support::configuration_table::{
    bool_cell, neutral_feature, object_target, scope, table_document, Natives,
};

/// A table whose one column names the feature of scope 314, with a
/// suppressed row and a computed row.
fn document() -> DesignConfiguration {
    let document = table_document(
        "1",
        &[("F", object_target("314", "DcFeature"))],
        &[
            ("off", "Off", vec![("F", bool_cell(false))]),
            ("on", "On", vec![("F", bool_cell(true))]),
        ],
        &["off", "on"],
    );
    DesignConfiguration::try_new(
        "FusionAssetName[Active]/DesignConfigurationTable.f.dsgcfg".into(),
        DesignConfigurationKind::Table,
        document.as_object().unwrap().clone(),
    )
    .unwrap()
}

/// The states of the features of `natives`.
fn history(natives: &Natives) -> BTreeMap<FeatureId, OwnFeature> {
    natives
        .own_features()
        .into_iter()
        .map(|(id, _, own)| (id, own))
        .collect()
}

/// The configurations of [`document`].
fn configurations() -> Vec<Configuration> {
    read(&[&document()], &Natives::complete().targets())
        .unwrap()
        .configurations
}

#[test]
fn a_configuration_edit_makes_the_configurations_differ() {
    let decoded = configurations();
    let mut edited = decoded.clone();
    let computed = edited[0].features.values_mut().next().unwrap();
    *computed = !*computed;
    let bases = Bases {
        features: &history(&Natives::complete()),
        parameters: &BTreeMap::new(),
    };
    assert!(projects(&decoded, &decoded, &bases));
    assert!(!projects(&edited, &decoded, &bases));
    let mut reordered = decoded.clone();
    reordered[0].ordinal = 7;
    assert!(!projects(&reordered, &decoded, &bases));
}

#[test]
fn a_feature_state_a_configuration_does_not_state_is_the_feature_s_own_state() {
    let mut natives = Natives::complete();
    let mut suppressed = neutral_feature(&scope(2), "f3d:test:feature#a");
    suppressed.suppressed = Some(true);
    natives.neutral_features.push(suppressed.clone());
    let bases = Bases {
        features: &history(&natives),
        parameters: &BTreeMap::new(),
    };
    let stated = configurations()[0].clone();

    let mut explicit = stated.clone();
    explicit.features.insert(suppressed.id.clone(), false);
    assert!(same_row(&explicit, &stated, &bases));

    let mut active = explicit;
    active.features.insert(suppressed.id.clone(), true);
    assert_eq!(
        differences(&active, &stated, &bases)
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>(),
        [format!(
            "feature_states.{} stated {{\"kind\":\"active\",\"outputs\":[]}}, reads back {{\"kind\":\"suppressed\"}}",
            suppressed.id
        )]
    );

    let unknown = FeatureId::mint("f3d:model:feature#unknown").unwrap();
    let mut stray = stated.clone();
    stray.features.insert(unknown.clone(), false);
    assert_eq!(
        differences(&stray, &stated, &bases)
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>(),
        [format!(
            "feature_states.{unknown} stated {{\"kind\":\"suppressed\"}}, reads back absent"
        )]
    );
}
