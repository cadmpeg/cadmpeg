// SPDX-License-Identifier: Apache-2.0
//! Attribute and value readers of a Parasolid stream.
//!
//! The grammar is the same in every host: type-79 identifiers, type-80
//! declarations, type-81 instances, type-99 field-name lists, and the counted
//! value families. `readers` holds the stream-level entry points and the
//! record types they return; each other module owns one part of the grammar.
//! [`facts::attribute_facts`] joins the records into the owned classes and
//! instances that a host maps. Hosts keep their native rows and loss
//! vocabularies and import these items directly.

mod attribute_action;
mod attribute_field;
mod attribute_nodes;
mod counted_values;
mod entity_references;
mod facts;
mod name_references;
mod readers;
mod unicode_value;
mod value_records;

pub use attribute_action::AttributeAction;
pub use attribute_field::AttributeField;
pub use counted_values::{CountedValue, CountedValues};
pub use entity_references::{EntityReferences, FieldPosition};
pub use facts::{
    attribute_facts, attribute_facts_with_primary, AttributeClass, AttributeFacts,
    AttributeFactsPath, AttributeFieldValue, AttributeInstance, AttributeUnresolved,
};
pub use name_references::NameReferences;
pub(crate) use readers::attribute_record_end;
pub use readers::{
    attribute_definitions, attribute_definitions_in, entity_51_records, entity_51_records_in,
    field_names_record_at, field_names_records, field_names_records_in, omitted_entity_51_xmts,
    omitted_entity_51_xmts_in, referenced_value_record_offsets, referenced_value_records,
    referenced_value_records_in, referenced_value_xmts, terminated_nodes, AttributeDefinition,
    Entity51Record, FieldNamesRecord, LegalOwnerFlags,
};
pub use unicode_value::UnicodeValue;
pub use value_records::value_record_candidates;
pub(crate) use value_records::EntityValueRecords;
