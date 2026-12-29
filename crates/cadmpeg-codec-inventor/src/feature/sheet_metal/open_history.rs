// SPDX-License-Identifier: Apache-2.0
//! The closed history of the ASM carrier with the `PmDc` edge selectors that
//! name edges in it.

use std::collections::HashMap;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::error::readable;
use cadmpeg_core::CodecError;

use crate::feature::edge_selection::historical;
use crate::feature::face_selection::SelectorTargets;
use crate::feature::history_states::{Closed, History, Read};
use crate::kernel::ActiveCarrierState;
use crate::rse::SegmentKind;

pub(super) fn before_state(first_output: Option<u32>) -> Option<u32> {
    first_output?.checked_sub(1)
}

pub(super) struct OpenHistory<'h, 'a> {
    pub(super) selectors: &'h HashMap<String, Vec<historical::StoredSelector>>,
    pub(super) schema: u32,
    pub(super) chain: &'h Closed<'a>,
}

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
    let selectors = history.selectors_or_init(|| selectors_by_token(ctx, document))?;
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

fn selectors_by_token(
    ctx: &DecodeContext<'_>,
    document: &crate::rse::RseInventory<'_>,
) -> Result<HashMap<String, Vec<historical::StoredSelector>>, CodecError> {
    let mut selectors = HashMap::new();
    for (segment, version, table) in document.readable_tables(&[SegmentKind::PmDc]) {
        let targets = SelectorTargets::of(table, version);
        let mut parsed = Vec::new();
        for record in &table.records {
            if record.type_id != crate::sketch::projection::SELECTOR_TYPE {
                continue;
            }
            let Some(selector) =
                readable(historical::parse(ctx, record.payload, version))?.flatten()
            else {
                continue;
            };
            if crate::feature::face_selection::selector_links(
                [selector.body, selector.item, selector.context],
                selector.body_source,
                crate::feature::EDGE_ITEM_TYPE,
                |ordinal| targets.type_at(ordinal),
                |ordinal| targets.body_source_at(ordinal),
            ) {
                parsed.push(selector);
            }
        }
        selectors.insert(segment.pair.token.key().as_str().to_owned(), parsed);
    }
    Ok(selectors)
}
