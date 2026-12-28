// SPDX-License-Identifier: Apache-2.0
//! External document and source dependency decoding.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::report::loss::LossNote;

use crate::loss::StepLossCode;
use crate::parse::{Exchange, Value};

use super::decode_text;
use super::product::ProductData;
use super::StageOutcome;
use super::{RecordExt, ValueExt};

mod documents;

pub(crate) const EXTERNAL_DOCUMENT_NOTE_PREFIX: &str = "external document ";
pub(crate) const EXTERNAL_SOURCE_NOTE_PREFIX: &str = "external source ";

/// Reads the documents and external sources that the exchange refers to, and
/// attaches each document link to the product definition it applies to.
pub(super) fn decode(
    exchange: &Exchange,
    product: &ProductData,
    ir: &mut CadIr,
    ctx: &DecodeContext<'_>,
    admitted_ir_entities: &mut u64,
) -> Result<StageOutcome<()>, CodecError> {
    let mut outcome = documents::decode(exchange, product, ir, ctx, admitted_ir_entities)?;
    let mut sources = BTreeMap::new();
    for (id, record) in exchange.entities("EXTERNAL_SOURCE") {
        let source = record
            .partial("EXTERNAL_SOURCE")
            .and_then(|partial| partial.parameters.first())
            .and_then(|value| {
                source_text(exchange, value, &mut outcome.losses, id, "external source")
            });
        if let Some(source) = source {
            sources.insert(id, source);
        }
    }
    let mut notes = BTreeSet::new();
    for (id, record) in exchange.entities("EXTERNALLY_DEFINED_ITEM") {
        let Some(partial) = record.partial("EXTERNALLY_DEFINED_ITEM") else {
            continue;
        };
        let Some(source_id) = partial.parameters.get(1).and_then(ValueExt::reference) else {
            continue;
        };
        let Some(source) = sources.get(&source_id) else {
            continue;
        };
        let item = partial
            .parameters
            .first()
            .and_then(|value| {
                source_text(exchange, value, &mut outcome.losses, id, "external item")
            })
            .unwrap_or_default();
        outcome
            .losses
            .push(StepLossCode::DocumentLinkNotRepresented.note(format!(
                "EXTERNALLY_DEFINED_ITEM #{id} names item '{item}' of external source '{source}', \
                 which no model record carries"
            )));
        notes.insert([EXTERNAL_SOURCE_NOTE_PREFIX, source, " item ", &item].concat());
    }
    outcome.notes.extend(notes);
    Ok(outcome)
}

fn source_text(
    exchange: &Exchange,
    value: &Value,
    losses: &mut Vec<LossNote>,
    record_id: u64,
    field: &str,
) -> Option<String> {
    match value {
        Value::Typed(_, value) => source_text(exchange, value, losses, record_id, field),
        value => decode_text(
            exchange,
            value,
            losses,
            record_id,
            field,
            StepLossCode::MetadataStringInvalid,
        ),
    }
}

#[cfg(test)]
pub(crate) mod tests;
