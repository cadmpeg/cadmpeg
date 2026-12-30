// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::design::configuration::{DesignConfiguration, Overrides};
use cadmpeg_ir::design::feature::FeatureDefinition;
use cadmpeg_ir::design::ids::{ConfigurationId, FeatureId};
use cadmpeg_ir::design::options::NativeOptions;
use cadmpeg_ir::ids::ProductDefinitionId;

use super::*;

/// The number of bodies that an import with one bound body states in each of
/// `records`, given by name and parent: `None` where the configuration states
/// no definition of its own.
fn own_bodies(records: &[(&str, Option<&str>)], active: &str) -> Vec<Option<usize>> {
    let configuration =
        |name: &str| ConfigurationId::mint(format!("sldprt:model:configuration#{name}")).unwrap();
    let scope = ProductDefinitionId::mint("sldprt:model:product-definition#root").unwrap();
    let import = Feature::new(
        FeatureId::mint("sldprt:model:feature#1").unwrap(),
        FeatureDefinition::new(FeatureOperation::Stored {
            bodies: Some(vec![BodyId::mint("sldprt:brep:body#1").unwrap()]),
            tessellations: Vec::new(),
            origin: StoredOrigin::Imported {},
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
        }),
    );
    let mut configurations = Configurations {
        records: records
            .iter()
            .map(|(name, parent)| DesignConfiguration {
                parent: parent.map(configuration),
                ..DesignConfiguration::new(configuration(name), scope.clone(), Overrides::default())
            })
            .collect(),
        active: Some(configuration(active)),
    };
    unbind_inactive(std::slice::from_ref(&import), &mut configurations);
    configurations
        .records
        .iter()
        .map(|record| {
            let state = record.overrides.features.get(&import.id)?;
            let FeatureOperation::Stored { bodies, .. } = &state.definition.as_ref()?.operation
            else {
                panic!("a stored import: {state:#?}");
            };
            Some(bodies.as_ref().map_or(0, Vec::len))
        })
        .collect()
}

#[test]
fn an_import_names_its_bodies_in_the_active_configuration_alone() {
    let records = [
        ("active", None),
        ("other", None),
        ("other-child", Some("other")),
        ("active-child", Some("active")),
    ];
    assert_eq!(
        own_bodies(&records, "active"),
        [None, Some(0), None, Some(0)]
    );
}

#[test]
fn an_active_configuration_keeps_the_bodies_that_its_parent_does_not_have() {
    let records = [
        ("parent", None),
        ("active", Some("parent")),
        ("sibling", Some("parent")),
        ("active-child", Some("active")),
    ];
    assert_eq!(
        own_bodies(&records, "active"),
        [Some(0), Some(1), None, Some(0)]
    );
}
