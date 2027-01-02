// SPDX-License-Identifier: Apache-2.0
//! Protein appearance catalog projection without inferred topology bindings.
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use std::collections::BTreeMap;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::ids::{AppearanceId, PhysicalMaterialId};
use cadmpeg_ir::physics::PhysicalMaterial;
use cadmpeg_protein::appearance::{appearance_catalog, AppearanceCatalog};
use cadmpeg_protein::catalog::DefinitionCatalog;
use cadmpeg_protein::guid_identity_key;
use cadmpeg_protein::physics::{
    insert_physical_material_def, physical_materials, DecodedPhysicalMaterial,
};

use crate::protein::ProteinInstanceRecords;

pub(crate) struct ProjectedCatalog {
    pub(crate) catalog: AppearanceCatalog,
    pub(crate) physical: Vec<PhysicalMaterial>,
    pub(crate) conflicts: Vec<String>,
    pub(crate) density_issues: Vec<String>,
}

pub(crate) fn project_catalog(
    ctx: &DecodeContext<'_>,
    instances: &[ProteinInstanceRecords],
    definitions: &DefinitionCatalog,
    admitted_entities: &mut u64,
) -> Result<ProjectedCatalog, CodecError> {
    let records = instances
        .iter()
        .enumerate()
        .flat_map(|(ordinal, instance)| {
            instance.records.iter().map(move |record| (ordinal, record))
        });
    let mut catalog = appearance_catalog(records, |instance, record| {
        admit_entity(ctx, admitted_entities, "Inventor neutral appearance")?;
        Ok(appearance_id(instance, record.ordinal))
    })?;
    definitions.apply_to_appearances(&mut catalog.appearances);
    let mut phys_defs = BTreeMap::<String, DecodedPhysicalMaterial>::new();
    let mut conflicts = Vec::new();
    let mut density_issues = Vec::new();
    for instance in instances {
        let extracted = physical_materials(&instance.records, definitions);
        density_issues.extend(extracted.density_issues);
        for material in extracted.materials {
            let guid = material.guid.clone();
            if insert_physical_material_def(&mut phys_defs, material).is_err() {
                conflicts.push(guid);
            }
        }
    }
    let mut physical = Vec::new();
    for (guid, def) in phys_defs {
        admit_entity(ctx, admitted_entities, "Inventor neutral physical material")?;
        let id = physical_material_id(&guid);
        physical.push(PhysicalMaterial {
            name: def.name,
            density: def.density,
            ..PhysicalMaterial::new(id)
        });
    }
    Ok(ProjectedCatalog {
        catalog,
        physical,
        conflicts,
        density_issues,
    })
}

fn admit_entity(
    ctx: &DecodeContext<'_>,
    admitted_entities: &mut u64,
    operation: &'static str,
) -> Result<(), CodecError> {
    let next_entity = admitted_entities
        .checked_add(1)
        .ok_or_else(|| CodecError::Malformed("Inventor entity count overflows".into()))?;
    ctx.admit_entities(next_entity, admitted_entities, operation)
}

fn physical_material_id(guid: &str) -> PhysicalMaterialId {
    let namespace = cadmpeg_ir::identity_namespace!("inventor", "protein", "physical-material");
    PhysicalMaterialId::compose(&namespace, guid_identity_key(guid))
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

    use super::project_catalog;
    use crate::protein::ProteinInstanceRecords;
    use std::collections::BTreeMap;

    fn project_fixture(
        instances: &[ProteinInstanceRecords],
    ) -> Result<super::AppearanceCatalog, cadmpeg_core::CodecError> {
        let arena = DecodeArena::new();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service())?;
        let mut admitted_entities = 0;
        project_catalog(
            &ctx,
            instances,
            &super::DefinitionCatalog::default(),
            &mut admitted_entities,
        )
        .map(|projected| projected.catalog)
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
    fn inventor_appearance_entity_refuses_before_creation() {
        let instances = one_float_appearance();
        let arena = DecodeArena::new();
        let mut policy = DecodePolicy::service();
        policy.limits.max_entities = 0;
        let (ctx, _) =
            DecodeContext::from_root_bytes(&[], &arena, &policy).expect("fixture fits input limit");
        assert!(matches!(
            project_catalog(&ctx, &instances, &super::DefinitionCatalog::default(), &mut 0),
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
        assert_eq!(catalog.appearances[0].textures[0].paths, ["first.png"]);
        assert_eq!(catalog.ambiguous_textures, ["duplicate-texture"]);
    }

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
    fn unknown_texture_unit_keeps_the_texture_and_counts_the_distance() {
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
        assert_eq!(catalog.appearances[0].textures.len(), 1);
    }

    #[test]
    fn unrecognized_density_unit_is_returned_in_density_issues() {
        let aspect = DecodedRecord {
            ordinal: 0,
            logical_offset: 0,
            schema: "StructuralMetalSchema".into(),
            guid: "aspect-1".into(),
            base: "SteelAspect".into(),
            asset_lib_id: String::new(),
            properties: BTreeMap::from([(
                "structural_Density".into(),
                DecodedProperty {
                    value_offset: 0,
                    content: cadmpeg_protein::property::PropertyContent::Value {
                        value: PropertyValue::UnitFloat {
                            unit: 0x11002,
                            value: cadmpeg_ir::scalar::FiniteReal::new(7850.0).expect("finite"),
                        },
                        connections: Vec::new(),
                    },
                },
            )]),
        };
        let phys = DecodedRecord {
            ordinal: 1,
            logical_offset: 0,
            schema: "PhysMatSchema".into(),
            guid: "phys-1".into(),
            base: "Steel".into(),
            asset_lib_id: String::new(),
            properties: BTreeMap::from([(
                "physmat_aspects".into(),
                DecodedProperty {
                    value_offset: 0,
                    content: cadmpeg_protein::property::PropertyContent::Reference(vec![
                        "aspect-1".into(),
                    ]),
                },
            )]),
        };
        let instances = [ProteinInstanceRecords {
            entry_name: "AssetData/InstanceProperties.bin".into(),
            records: vec![aspect, phys],
            rejected: Vec::new(),
        }];
        let arena = DecodeArena::new();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service())
            .expect("decode context");
        let projected = project_catalog(
            &ctx,
            &instances,
            &super::DefinitionCatalog::default(),
            &mut 0,
        )
        .expect("projected catalog");
        assert_eq!(projected.physical.len(), 1);
        assert!(projected.physical[0].density.is_none());
        assert_eq!(projected.density_issues.len(), 1);
        assert!(projected.density_issues[0].contains("0x11002"));
    }
}
