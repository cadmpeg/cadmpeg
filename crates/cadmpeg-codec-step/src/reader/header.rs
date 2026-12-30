// SPDX-License-Identifier: Apache-2.0
//! HEADER section strings as source attributes.

use std::collections::BTreeMap;

use cadmpeg_core::text::{attribute_text_checked, insert_attribute_text, NonBlankString};
use cadmpeg_ir::report::loss::LossNote;

use crate::loss::StepLossCode;
use crate::parse::{Exchange, HeaderRecord, RawRecord, Value};

use super::RecordExt;

struct Field {
    record: &'static str,
    position: usize,
    key: &'static str,
}

const FIELDS: [Field; 10] = [
    Field {
        record: "FILE_DESCRIPTION",
        position: 0,
        key: "file_description.description",
    },
    Field {
        record: "FILE_DESCRIPTION",
        position: 1,
        key: "file_description.implementation_level",
    },
    Field {
        record: "FILE_NAME",
        position: 0,
        key: "file_name.name",
    },
    Field {
        record: "FILE_NAME",
        position: 1,
        key: "file_name.time_stamp",
    },
    Field {
        record: "FILE_NAME",
        position: 2,
        key: "file_name.author",
    },
    Field {
        record: "FILE_NAME",
        position: 3,
        key: "file_name.organization",
    },
    Field {
        record: "FILE_NAME",
        position: 4,
        key: "file_name.preprocessor_version",
    },
    Field {
        record: "FILE_NAME",
        position: 5,
        key: "file_name.originating_system",
    },
    Field {
        record: "FILE_NAME",
        position: 6,
        key: "file_name.authorization",
    },
    Field {
        record: "FILE_SCHEMA",
        position: 0,
        key: "file_schema.schema_identifiers",
    },
];

pub(super) fn add_source_attributes(
    exchange: &Exchange,
    attributes: &mut BTreeMap<NonBlankString, String>,
) -> Vec<LossNote> {
    let mut losses = Vec::new();
    let mut add = |key: String, bytes: &[u8]| {
        let Some(key) = NonBlankString::new(key) else {
            return;
        };
        let text = match exchange.decode_string(bytes) {
            Ok(text) => text,
            Err(error) => {
                losses.push(StepLossCode::MetadataStringInvalid.note(format!(
                    "STEP header attribute {key} has an invalid string: {error}"
                )));
                return;
            }
        };
        if insert_attribute_text(attributes, key.clone(), &text) {
            losses.push(controls_omitted("header", &key));
        }
    };
    for field in &FIELDS {
        let Some(record) = first_record(exchange.header(), field.record) else {
            continue;
        };
        match record.parameters.get(field.position) {
            Some(Value::String(bytes)) => add(field.key.to_owned(), bytes),
            Some(Value::List(members)) => {
                for (position, member) in members.iter().enumerate() {
                    if let Value::String(bytes) = member {
                        add(format!("{}.{position}", field.key), bytes);
                    }
                }
            }
            _ => {}
        }
    }
    losses
}

fn controls_omitted(source: &str, key: &NonBlankString) -> LossNote {
    StepLossCode::HeaderControlsOmitted.note(format!(
        "STEP {source} attribute {key} contained control characters that were omitted."
    ))
}

fn first_record<'a>(header: &'a [HeaderRecord], name: &str) -> Option<&'a HeaderRecord> {
    header.iter().find(|record| record.name == name)
}

pub(super) fn add_protocol_attributes(
    exchange: &Exchange,
    attributes: &mut BTreeMap<NonBlankString, String>,
    losses: &mut Vec<LossNote>,
) -> super::Claims {
    let mut claims = super::Claims::default();
    for (id, record) in exchange.entities_any(&["APPLICATION_PROTOCOL_DEFINITION"]) {
        if record.simple_name() != Some("APPLICATION_PROTOCOL_DEFINITION") {
            continue;
        }
        let mut complete = record.parameters().len() == 4;
        let mut fields = Vec::new();
        for (position, field) in ["status", "application_interpreted_model_schema_name"]
            .into_iter()
            .enumerate()
        {
            let value = record
                .parameter(position)
                .and_then(|value| super::decode_metadata_text(exchange, value, losses, id, field));
            if let Some(value) = value {
                fields.push((field, value));
            } else {
                complete = false;
            }
        }
        if let Some(Value::Integer(year)) = record.parameter(2) {
            fields.push(("application_protocol_year", year.to_string()));
        } else {
            complete = false;
        }
        let application = match record.parameter(3) {
            Some(Value::Reference(application)) => {
                fields.push(("application", format!("#{application}")));
                Some(*application)
            }
            _ => None,
        };
        let context = application.and_then(|id| exchange.records().get(id));
        let application_name = context.and_then(|context| {
            if context.simple_name() == Some("APPLICATION_CONTEXT") {
                if let [value] = context.parameters() {
                    return super::decode_metadata_text(
                        exchange,
                        value,
                        losses,
                        application?,
                        "application_context.application",
                    );
                }
            }
            None
        });
        if let Some(application_name) = application_name {
            fields.push(("application_context.application", application_name));
        } else {
            complete = false;
        }
        for (field, value) in fields {
            let key = NonBlankString::new(format!("application_protocol_definition.{id}.{field}"));
            if let Some(key) = key {
                let (value, removed) = attribute_text_checked(&value);
                if removed {
                    losses.push(controls_omitted("protocol", &key));
                }
                attributes.insert(key, value.unwrap_or_default());
            }
        }
        if complete {
            claims.insert(id);
            claims.extend(application);
        }
    }
    claims
}

pub(super) fn application_context(exchange: &Exchange, record: &RawRecord) -> Option<String> {
    if record.simple_name() != Some("APPLICATION_CONTEXT") {
        return None;
    }
    let [Value::String(bytes)] = record.parameters() else {
        return None;
    };
    exchange.decode_string(bytes).ok()
}
