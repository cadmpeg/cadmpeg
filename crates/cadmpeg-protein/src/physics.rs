// SPDX-License-Identifier: Apache-2.0
//! Physical material extraction from `PhysMatSchema` records and their
//! connected `Structural*` / `Thermal*` aspect records.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use std::collections::{BTreeMap, HashMap};

use cadmpeg_core::CodecError;
use cadmpeg_ir::physics::KG_PER_M3_TO_KG_PER_MM3;
use cadmpeg_ir::scalar::PositiveReal;

use crate::catalog::DefinitionCatalog;
use crate::property::{DecodedProperty, PropertyValue};
use crate::DecodedRecord;

/// Protein unit identifier for kilograms per cubic metre (`kg/m^3`).
pub const KILOGRAM_PER_CUBIC_METER_UNIT: u32 = 0x11001;

/// One physical material extracted from a `PhysMatSchema` record.
#[derive(Clone, Debug, PartialEq)]
pub struct DecodedPhysicalMaterial {
    /// Asset instance GUID.
    pub guid: String,
    /// Base asset token.
    pub token: String,
    /// Display name selected from label, catalog description, or base token.
    pub name: Option<String>,
    /// Density in kilograms per cubic millimetre, if stated by a connected aspect.
    pub density: Option<PositiveReal>,
}

/// Inserts `material` keyed by lowercased GUID, refusing conflicting payloads.
pub fn insert_physical_material_def(
    defs: &mut BTreeMap<String, DecodedPhysicalMaterial>,
    material: DecodedPhysicalMaterial,
) -> Result<(), CodecError> {
    let key = material.guid.to_ascii_lowercase();
    match defs.entry(key) {
        std::collections::btree_map::Entry::Vacant(slot) => {
            slot.insert(material);
        }
        std::collections::btree_map::Entry::Occupied(slot) if slot.get() == &material => {}
        std::collections::btree_map::Entry::Occupied(_) => {
            return Err(CodecError::malformed(format_args!(
                "Protein physical material asset {} has conflicting payloads",
                material.guid
            )));
        }
    }
    Ok(())
}

/// Physical materials extracted from decoded Protein records plus any stored
/// density properties that could not be converted.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DecodedPhysicalMaterials {
    /// Decoded physical material definitions.
    pub materials: Vec<DecodedPhysicalMaterial>,
    /// Descriptions of density properties skipped due to unrecognized units or
    /// non-positive/non-finite values.
    pub density_issues: Vec<String>,
}

/// Extracts physical material definitions and densities from decoded Protein
/// records using `catalog` descriptions as a name fallback.
#[must_use]
pub fn physical_materials(
    records: &[DecodedRecord],
    catalog: &DefinitionCatalog,
) -> DecodedPhysicalMaterials {
    let by_guid = records
        .iter()
        .map(|record| (record.guid.to_ascii_lowercase(), record))
        .collect::<HashMap<_, _>>();
    let mut materials = Vec::new();
    let mut density_issues = Vec::new();
    for record in records
        .iter()
        .filter(|record| record.schema == "PhysMatSchema")
    {
        let label = record
            .properties
            .get("physmat_Label")
            .and_then(DecodedProperty::value)
            .and_then(|value| match value {
                PropertyValue::String(text) if !text.trim().is_empty() => {
                    Some(text.trim().to_owned())
                }
                _ => None,
            });
        let description = catalog
            .description(&record.base, "PhysMatSchema")
            .map(str::to_owned);
        let base_name = (!record.base.trim().is_empty()).then(|| record.base.trim().to_owned());
        let name = label.or(description).or(base_name);
        let density = physical_density_for_aspects(record, &by_guid, &mut density_issues);
        materials.push(DecodedPhysicalMaterial {
            guid: record.guid.clone(),
            token: record.base.clone(),
            name,
            density,
        });
    }
    DecodedPhysicalMaterials {
        materials,
        density_issues,
    }
}

fn physical_density_for_aspects(
    physmat: &DecodedRecord,
    by_guid: &HashMap<String, &DecodedRecord>,
    issues: &mut Vec<String>,
) -> Option<PositiveReal> {
    let aspects: &[String] = physmat
        .properties
        .get("physmat_aspects")
        .map_or(&[], DecodedProperty::connections);
    let mut read_density = |aspect: &DecodedRecord, key: &str| match aspect
        .properties
        .get(key)?
        .value()?
    {
        PropertyValue::UnitFloat { unit, value } if *unit == KILOGRAM_PER_CUBIC_METER_UNIT => {
            let scaled = PositiveReal::new(value.get() * KG_PER_M3_TO_KG_PER_MM3);
            if scaled.is_none() {
                issues.push(format!(
                    "Protein physical material {} property {key} has invalid density value {}",
                    physmat.guid,
                    value.get()
                ));
            }
            scaled
        }
        PropertyValue::UnitFloat { unit, .. } => {
            issues.push(format!(
                "Protein physical material {} property {key} uses unrecognized density unit {unit:#x}",
                physmat.guid
            ));
            None
        }
        _ => None,
    };
    aspects
        .iter()
        .filter_map(|guid| by_guid.get(&guid.to_ascii_lowercase()).copied())
        .filter(|aspect| aspect.schema.starts_with("Structural"))
        .find_map(|aspect| read_density(aspect, "structural_Density"))
        .or_else(|| {
            aspects
                .iter()
                .filter_map(|guid| by_guid.get(&guid.to_ascii_lowercase()).copied())
                .filter(|aspect| aspect.schema.starts_with("Thermal"))
                .find_map(|aspect| read_density(aspect, "thermal_Density"))
        })
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use cadmpeg_ir::scalar::FiniteReal;

    use super::{
        insert_physical_material_def, physical_materials, DecodedPhysicalMaterial,
        KG_PER_M3_TO_KG_PER_MM3, KILOGRAM_PER_CUBIC_METER_UNIT,
    };
    use crate::catalog::DefinitionCatalog;
    use crate::property::{DecodedProperty, PropertyContent, PropertyValue};
    use crate::DecodedRecord;

    fn unit_float(unit: u32, value: f64) -> DecodedProperty {
        DecodedProperty {
            value_offset: 0,
            content: PropertyContent::Value {
                value: PropertyValue::UnitFloat {
                    unit,
                    value: FiniteReal::new(value).expect("finite"),
                },
                connections: Vec::new(),
            },
        }
    }

    fn phys_record(guid: &str, label: Option<&str>, aspects: &[&str]) -> DecodedRecord {
        let mut properties = BTreeMap::from([(
            "physmat_aspects".to_owned(),
            DecodedProperty {
                value_offset: 0,
                content: PropertyContent::Reference(
                    aspects.iter().map(|guid| (*guid).to_owned()).collect(),
                ),
            },
        )]);
        if let Some(label) = label {
            properties.insert(
                "physmat_Label".to_owned(),
                DecodedProperty {
                    value_offset: 0,
                    content: PropertyContent::Value {
                        value: PropertyValue::String(label.to_owned()),
                        connections: Vec::new(),
                    },
                },
            );
        }
        DecodedRecord {
            ordinal: 0,
            logical_offset: 0,
            schema: "PhysMatSchema".to_owned(),
            guid: guid.to_owned(),
            base: "SteelBase".to_owned(),
            asset_lib_id: String::new(),
            properties,
        }
    }

    #[test]
    fn structural_density_overrides_thermal_and_scales_to_kg_per_mm3() {
        let records = [
            phys_record("PHYS-1", Some("Alloy Steel"), &["therm-1", "struct-1"]),
            phys_record("PHYS-2", None, &["therm-1"]),
            phys_record("PHYS-3", Some("   "), &["bad-unit"]),
            DecodedRecord {
                ordinal: 1,
                logical_offset: 0,
                schema: "StructuralMetalSchema".to_owned(),
                guid: "STRUCT-1".to_owned(),
                base: "Struct".to_owned(),
                asset_lib_id: String::new(),
                properties: BTreeMap::from([(
                    "structural_Density".to_owned(),
                    unit_float(KILOGRAM_PER_CUBIC_METER_UNIT, 7850.0),
                )]),
            },
            DecodedRecord {
                ordinal: 2,
                logical_offset: 0,
                schema: "ThermalSolidSchema".to_owned(),
                guid: "THERM-1".to_owned(),
                base: "Therm".to_owned(),
                asset_lib_id: String::new(),
                properties: BTreeMap::from([(
                    "thermal_Density".to_owned(),
                    unit_float(KILOGRAM_PER_CUBIC_METER_UNIT, 2700.0),
                )]),
            },
            DecodedRecord {
                ordinal: 3,
                logical_offset: 0,
                schema: "StructuralMetalSchema".to_owned(),
                guid: "BAD-UNIT".to_owned(),
                base: "Bad".to_owned(),
                asset_lib_id: String::new(),
                properties: BTreeMap::from([(
                    "structural_Density".to_owned(),
                    unit_float(0x11002, 5000.0),
                )]),
            },
        ];
        let decoded = physical_materials(&records, &DefinitionCatalog::default());
        let materials = decoded.materials;
        assert_eq!(materials.len(), 3);
        assert_eq!(materials[0].name.as_deref(), Some("Alloy Steel"));
        assert!(
            (materials[0].density.expect("structural density").get()
                - 7850.0 * KG_PER_M3_TO_KG_PER_MM3)
                .abs()
                < 1e-15
        );
        assert_eq!(materials[1].name.as_deref(), Some("SteelBase"));
        assert!(
            (materials[1].density.expect("thermal density").get()
                - 2700.0 * KG_PER_M3_TO_KG_PER_MM3)
                .abs()
                < 1e-15
        );
        assert!(materials[2].density.is_none());
        assert_eq!(decoded.density_issues.len(), 1);
        assert!(decoded.density_issues[0].contains("0x11002"));
    }

    #[test]
    fn insert_physical_material_def_dedups_case_insensitively_and_rejects_conflicts() {
        let mut defs = BTreeMap::new();
        let first = DecodedPhysicalMaterial {
            guid: "PHYS-A".to_owned(),
            token: "Steel".to_owned(),
            name: Some("Steel".to_owned()),
            density: None,
        };
        insert_physical_material_def(&mut defs, first.clone()).expect("insert first");
        insert_physical_material_def(&mut defs, first).expect("equal repeat allowed");
        assert_eq!(defs.len(), 1);
        let conflict = DecodedPhysicalMaterial {
            guid: "phys-a".to_owned(),
            token: "Steel".to_owned(),
            name: Some("Aluminum".to_owned()),
            density: None,
        };
        assert!(matches!(
            insert_physical_material_def(&mut defs, conflict),
            Err(cadmpeg_core::CodecError::Malformed(message))
                if message.contains("conflicting payloads")
        ));
    }
}
