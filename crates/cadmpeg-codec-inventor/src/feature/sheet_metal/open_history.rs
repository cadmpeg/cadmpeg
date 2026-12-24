// SPDX-License-Identifier: Apache-2.0
//! The closed history of the ASM carrier with the `PmDc` edge selectors that
//! name edges in it.

use std::collections::HashMap;

use cadmpeg_core::decode::{unique_index, DecodeContext};
use cadmpeg_core::CodecError;

use crate::feature::edge_selection::historical;
use crate::feature::history_states::{Closed, History, Read};
use crate::kernel::ActiveCarrierState;
use crate::rse::SegmentKind;

pub(super) struct OpenHistory<'h, 'a> {
    /// The edge selectors of the one `PmDc` segment, by segment token.
    pub(super) selectors: HashMap<&'h str, Vec<historical::StoredSelector>>,
    pub(super) schema: u32,
    pub(super) chain: &'h Closed<'a>,
}

/// The history of the active carrier. `None` where it does not close or the
/// part does not have one `PmDc` segment.
pub(super) fn read<'h, 'a>(
    ctx: &DecodeContext<'_>,
    document: &'h crate::rse::RseInventory<'_>,
    history: &'h History<'a>,
) -> Result<Option<OpenHistory<'h, 'a>>, CodecError> {
    let ActiveCarrierState::Selected(carrier) = &document.active_carrier else {
        return Ok(None);
    };
    if !historical::supported_schema(carrier.schema) {
        return Ok(None);
    }
    let selectors = selectors_by_token(ctx, document)?;
    if selectors.len() != 1 {
        return Ok(None);
    }
    let Read::Closed(chain) = history.read(ctx, None)? else {
        return Ok(None);
    };
    Ok(Some(OpenHistory {
        selectors,
        schema: carrier.schema,
        chain,
    }))
}

/// The edge selectors of each `PmDc` segment that link to their record types,
/// by segment token.
fn selectors_by_token<'a>(
    ctx: &DecodeContext<'_>,
    document: &'a crate::rse::RseInventory<'_>,
) -> Result<HashMap<&'a str, Vec<historical::StoredSelector>>, CodecError> {
    let mut selectors = HashMap::new();
    for segment in &document.segments {
        if segment.kind != SegmentKind::PmDc {
            continue;
        }
        let Some(version) = segment.readable_version() else {
            continue;
        };
        let Some(table) = segment.record_table() else {
            continue;
        };
        let types = unique_index(
            table
                .records
                .iter()
                .map(|record| (record.ordinal, record.type_id)),
        );
        let bodies = unique_index(
            table
                .records
                .iter()
                .filter(|record| record.type_id == super::super::face_selection::BODY_TYPE)
                .filter_map(|record| {
                    Some((
                        record.ordinal,
                        historical::source(record.payload, version).ok()?,
                    ))
                }),
        );
        let mut parsed = Vec::new();
        for record in &table.records {
            if record.type_id != super::super::edge_selection::SELECTOR_TYPE {
                continue;
            }
            let selector = match historical::parse(ctx, record.payload, version) {
                Ok(Some(selector)) => selector,
                Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
                Ok(None) | Err(_) => continue,
            };
            if historical::links(
                &selector,
                |ordinal| types.get(&ordinal).copied().flatten(),
                |ordinal| bodies.get(&ordinal).copied().flatten(),
            ) {
                parsed.push(selector);
            }
        }
        selectors.insert(segment.pair.token.key().as_str(), parsed);
    }
    Ok(selectors)
}
