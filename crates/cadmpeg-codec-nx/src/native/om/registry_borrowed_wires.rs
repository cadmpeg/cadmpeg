// SPDX-License-Identifier: Apache-2.0
//! Borrowed class and field registry metadata serialization.

use super::{ClassDefinition, FieldDefinition};
use serde::ser::SerializeMap;
use serde::Serialize;

fn serialize_registry_definition<S: serde::Serializer>(
    serializer: S,
    id: &str,
    name: &str,
    ordinal: u32,
    trailing_code: u8,
    section_offset: u64,
    source_entry: &str,
    source_offset: u64,
    extra: impl FnOnce(&mut S::SerializeMap) -> Result<(), S::Error>,
) -> Result<S::Ok, S::Error> {
    let mut wire = serializer.serialize_map(None)?;
    wire.serialize_entry("id", id)?;
    wire.serialize_entry("name", name)?;
    wire.serialize_entry("ordinal", &ordinal)?;
    wire.serialize_entry("trailing_code", &trailing_code)?;
    extra(&mut wire)?;
    wire.serialize_entry("section_offset", &section_offset)?;
    wire.serialize_entry("source_entry", source_entry)?;
    wire.serialize_entry("source_offset", &source_offset)?;
    wire.end()
}

impl Serialize for ClassDefinition {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let registry = self.registry_layout();
        serialize_registry_definition(
            serializer,
            &self.id,
            &self.name,
            self.ordinal,
            self.trailing_code,
            self.section_offset,
            &self.source_entry,
            self.source_offset,
            |wire| {
                if let Some(registry) = registry {
                    wire.serialize_entry("registry_storage_code", &registry.storage_code.value())?;
                    wire.serialize_entry(
                        "registry_base_class",
                        &registry.base_class.map_or(0, std::num::NonZeroU32::get),
                    )?;
                    wire.serialize_entry("registry_reference", &registry.reference.get())?;
                }
                if let Some(reference) = &self.registry_reference_declaration {
                    wire.serialize_entry("registry_reference_declaration", reference)?;
                }
                if !self.registry_suffix.is_empty() {
                    wire.serialize_entry("registry_suffix", &self.registry_suffix)?;
                }
                if let Some(fingerprint) = registry.map(|value| value.schema_fingerprint) {
                    wire.serialize_entry(
                        "schema_fingerprint",
                        &cadmpeg_ir::native::bytes::NativeBytes::from(fingerprint),
                    )?;
                }
                Ok(())
            },
        )
    }
}

impl Serialize for FieldDefinition {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let registry = self.registry_layout();
        serialize_registry_definition(
            serializer,
            &self.id,
            &self.name,
            self.ordinal,
            self.trailing_code,
            self.section_offset,
            &self.source_entry,
            self.source_offset,
            |wire| {
                if let Some(registry) = registry {
                    wire.serialize_entry("registry_storage_code", &registry.storage_code.value())?;
                    wire.serialize_entry("registry_owner_class", &registry.owner_class.get())?;
                }
                if !self.registry_suffix.is_empty() {
                    wire.serialize_entry("registry_suffix", &self.registry_suffix)?;
                }
                Ok(())
            },
        )
    }
}
