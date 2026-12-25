// SPDX-License-Identifier: Apache-2.0
//! Protein appearance catalog projection without inferred topology bindings.

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::ids::AppearanceId;
use cadmpeg_protein::appearance::{appearance_catalog, AppearanceCatalog};

use crate::protein::ProteinInstanceRecords;

/// The appearances of all library instances of a document. An appearance is
/// admitted against the entity limit before it is built.
pub(crate) fn project_catalog(
    ctx: &DecodeContext<'_>,
    instances: &[ProteinInstanceRecords],
    admitted_entities: &mut u64,
) -> Result<AppearanceCatalog, CodecError> {
    let records = instances
        .iter()
        .enumerate()
        .flat_map(|(ordinal, instance)| {
            instance.records.iter().map(move |record| (ordinal, record))
        });
    appearance_catalog(records, |instance, record| {
        let next_entity = admitted_entities
            .checked_add(1)
            .ok_or_else(|| CodecError::Malformed("Inventor entity count overflows".into()))?;
        ctx.admit_entities(
            next_entity,
            admitted_entities,
            "Inventor neutral appearance",
        )?;
        Ok(appearance_id(instance, record.ordinal))
    })
}

fn appearance_id(instance_ordinal: usize, record_ordinal: u64) -> AppearanceId {
    let instance_key = cadmpeg_ir::ids::IdentityKey::from(instance_ordinal);
    let record_key = cadmpeg_ir::ids::IdentityKey::from(record_ordinal);
    let key = instance_key.dash(record_key);
    let namespace = cadmpeg_ir::identity_namespace!("inventor", "protein", "appearance");
    AppearanceId::compose(&namespace, key)
}

#[cfg(test)]
mod tests {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, ResourceDimension};
    use cadmpeg_protein::property::{DecodedProperty, PropertyValue};
    use cadmpeg_protein::DecodedRecord;

    use super::{appearance_id, project_catalog};
    use crate::protein::ProteinInstanceRecords;
    use std::collections::BTreeMap;

    #[test]
    fn appearance_identity_names_instance_and_record() {
        assert_eq!(
            appearance_id(0, 1).as_str(),
            "inventor:protein:appearance#0-1"
        );
    }

    fn project_fixture(
        instances: &[ProteinInstanceRecords],
    ) -> Result<super::AppearanceCatalog, cadmpeg_core::CodecError> {
        let arena = DecodeArena::new();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service())?;
        let mut admitted_entities = 0;
        project_catalog(&ctx, instances, &mut admitted_entities)
    }

    fn one_float_appearance() -> [ProteinInstanceRecords; 1] {
        [ProteinInstanceRecords {
            entry_name: "AssetData/InstanceProperties.bin".into(),
            records: vec![DecodedRecord {
                ordinal: 0,
                logical_offset: 0,
                schema: "GenericSchema".into(),
                guid: "appearance".into(),
                base: "Matte".into(),
                asset_lib_id: String::new(),
                properties: BTreeMap::from([(
                    "generic_roughness".into(),
                    DecodedProperty {
                        value_offset: 0,
                        content: cadmpeg_protein::property::PropertyContent::Value {
                            value: PropertyValue::Float(
                                cadmpeg_ir::scalar::FiniteReal::new(0.5).expect("finite"),
                            ),
                            connections: Vec::new(),
                        },
                    },
                )]),
            }],
            rejected: Vec::new(),
        }]
    }

    fn one_connected_texture() -> [ProteinInstanceRecords; 1] {
        let texture_guid = "texture";
        [ProteinInstanceRecords {
            entry_name: "AssetData/InstanceProperties.bin".into(),
            records: vec![
                DecodedRecord {
                    ordinal: 0,
                    logical_offset: 0,
                    schema: "GenericSchema".into(),
                    guid: "appearance".into(),
                    base: "Paint".into(),
                    asset_lib_id: String::new(),
                    properties: BTreeMap::from([(
                        "generic_diffuse".into(),
                        DecodedProperty {
                            value_offset: 0,
                            content: cadmpeg_protein::property::PropertyContent::Value {
                                value: PropertyValue::Color([0.0, 0.25, 1.0, 1.0].map(|value| {
                                    cadmpeg_ir::scalar::FiniteReal::new(value).expect("finite")
                                })),
                                connections: vec![texture_guid.into()],
                            },
                        },
                    )]),
                },
                DecodedRecord {
                    ordinal: 1,
                    logical_offset: 0,
                    schema: "UnifiedBitmapSchema".into(),
                    guid: texture_guid.into(),
                    base: "Bitmap".into(),
                    asset_lib_id: String::new(),
                    properties: BTreeMap::new(),
                },
            ],
            rejected: Vec::new(),
        }]
    }

    #[test]
    fn inventor_connection_projects_its_texture() {
        let instances = one_connected_texture();
        assert_eq!(
            project_fixture(&instances)
                .expect("project the connected appearance")
                .appearances[0]
                .textures
                .len(),
            1
        );
    }

    #[test]
    fn inventor_property_map_projects_one_appearance() {
        let instances = one_float_appearance();
        assert_eq!(
            project_fixture(&instances)
                .expect("project the appearance")
                .appearances
                .len(),
            1
        );
    }

    #[test]
    fn inventor_appearance_entity_refuses_before_creation() {
        let instances = one_float_appearance();
        let arena = DecodeArena::new();
        let mut policy = DecodePolicy::service();
        policy.limits.max_entities = 0;
        let (ctx, _) =
            DecodeContext::from_root_bytes(&[], &arena, &policy).expect("fixture fits input limit");
        assert!(matches!(
            project_catalog(&ctx, &instances, &mut 0),
            Err(cadmpeg_core::CodecError::ResourceLimit(limit))
                if limit.dimension == ResourceDimension::Entities
                    && limit.operation == "Inventor neutral appearance"
        ));
        assert_eq!(
            project_fixture(&instances)
                .expect("project the appearance")
                .appearances
                .len(),
            1
        );
    }

    /// A blue generic appearance whose diffuse color connects the texture
    /// `texture_guid`.
    fn diffuse_record(texture_guid: &str) -> DecodedRecord {
        DecodedRecord {
            ordinal: 0,
            logical_offset: 0,
            schema: "GenericSchema".into(),
            guid: "appearance".into(),
            base: "Blue".into(),
            asset_lib_id: String::new(),
            properties: BTreeMap::from([(
                "generic_diffuse".into(),
                DecodedProperty {
                    value_offset: 0,
                    content: cadmpeg_protein::property::PropertyContent::Value {
                        value: PropertyValue::Color([0.0, 0.25, 1.0, 1.0].map(|value| {
                            cadmpeg_ir::scalar::FiniteReal::new(value).expect("finite")
                        })),
                        connections: vec![texture_guid.into()],
                    },
                },
            )]),
        }
    }

    #[test]
    fn catalog_projects_assets_and_refuses_ambiguous_texture_guids() {
        let color = diffuse_record("duplicate-texture");
        let texture = |path: &str| DecodedRecord {
            ordinal: 1,
            logical_offset: 0,
            schema: "UnifiedBitmapSchema".into(),
            guid: "duplicate-texture".into(),
            base: "Texture".into(),
            asset_lib_id: String::new(),
            properties: BTreeMap::from([(
                "unifiedbitmap_Bitmap".into(),
                DecodedProperty {
                    value_offset: 0,
                    content: cadmpeg_protein::property::PropertyContent::Value {
                        value: PropertyValue::TextureUri(vec![path.into()]),
                        connections: Vec::new(),
                    },
                },
            )]),
        };
        let instances = [ProteinInstanceRecords {
            entry_name: "AssetData/InstanceProperties.bin".into(),
            records: vec![color, texture("first.png"), texture("second.png")],
            rejected: Vec::new(),
        }];
        let catalog = project_fixture(&instances).expect("the fixture states named properties");

        assert_eq!(catalog.appearances.len(), 1);
        assert_eq!(
            catalog.appearances[0]
                .base_color
                .expect("valid catalog color")
                .b(),
            1.0
        );
        assert!(catalog.appearances[0].textures.is_empty());
        assert_eq!(catalog.ambiguous_textures, ["duplicate-texture"]);
    }

    /// Each library instance of a document can repeat the assets of the others.
    #[test]
    fn a_texture_that_two_library_instances_repeat_stays_connected() {
        let [first] = one_connected_texture();
        let [second] = one_connected_texture();
        let catalog = project_fixture(&[first, second]).expect("project both instances");

        assert_eq!(catalog.appearances.len(), 2);
        assert!(catalog
            .appearances
            .iter()
            .all(|look| look.textures.len() == 1));
        assert!(catalog.ambiguous_textures.is_empty());
    }

    #[test]
    fn unknown_texture_unit_omits_connected_texture_and_counts_loss() {
        let texture_guid = "unknown-unit-texture";
        let color = diffuse_record(texture_guid);
        let texture = DecodedRecord {
            ordinal: 1,
            logical_offset: 0,
            schema: "UnifiedBitmapSchema".into(),
            guid: texture_guid.into(),
            base: "Texture".into(),
            asset_lib_id: String::new(),
            properties: BTreeMap::from([(
                "texture_RealWorldScaleX".into(),
                DecodedProperty {
                    value_offset: 0,
                    content: cadmpeg_protein::property::PropertyContent::Value {
                        value: PropertyValue::Distance {
                            unit: 0x0002_1008,
                            value: cadmpeg_ir::scalar::FiniteReal::new(7.0).expect("finite"),
                        },
                        connections: Vec::new(),
                    },
                },
            )]),
        };
        let instances = [ProteinInstanceRecords {
            entry_name: "AssetData/InstanceProperties.bin".into(),
            records: vec![color, texture],
            rejected: Vec::new(),
        }];
        let catalog = project_fixture(&instances).expect("catalog projects the valid appearance");
        assert_eq!(catalog.untyped_distances, 1);
        assert!(catalog.appearances[0].textures.is_empty());
    }
}
