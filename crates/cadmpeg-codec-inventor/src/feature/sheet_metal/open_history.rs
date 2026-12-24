// SPDX-License-Identifier: Apache-2.0
//! The closed history of the ASM carrier with the `PmDc` edge selectors that
//! name edges in it.

use std::collections::HashMap;

use cadmpeg_asm::kernel_header::KernelFamily;
use cadmpeg_asm::sab::Record;
use cadmpeg_core::decode::{unique_index, DecodeContext};
use cadmpeg_core::CodecError;

use crate::feature::{edge_selection::historical, history_states};
use crate::kernel::ActiveCarrierState;
use crate::rse::SegmentKind;

pub(super) struct OpenHistory<'h, 'a> {
    /// The edge selectors of the one `PmDc` segment, by segment token.
    pub(super) selectors: &'h HashMap<&'h str, Vec<historical::StoredSelector>>,
    pub(super) schema: u32,
    pub(super) chain: &'h history_states::Closed<'a>,
    /// Records of every revision, by revision identifier.
    pub(super) archive: &'h HashMap<i64, Record>,
}

/// Call `then` with the history of the active carrier. The result is `None`,
/// and `then` does not run, when the carrier history does not close or the
/// part does not have one `PmDc` segment.
pub(super) fn read<T>(
    ctx: &DecodeContext<'_>,
    document: &crate::rse::RseInventory<'_>,
    then: impl FnOnce(OpenHistory<'_, '_>) -> Result<T, CodecError>,
) -> Result<Option<T>, CodecError> {
    let ActiveCarrierState::Selected(carrier) = &document.active_carrier else {
        return Ok(None);
    };
    if carrier.family != KernelFamily::Asm
        || !historical::supported_schema(carrier.schema)
        || carrier.header.is_err()
    {
        return Ok(None);
    }
    let selectors = selectors_by_token(ctx, document)?;
    if selectors.len() != 1 {
        return Ok(None);
    }
    let framed = history_states::frame_carrier(ctx, carrier)?;
    let history_states::Read::Closed(chain) = history_states::read(ctx, carrier, &framed, None)?
    else {
        return Ok(None);
    };
    let Some(archive) = chain.archive() else {
        return Ok(None);
    };
    then(OpenHistory {
        selectors: &selectors,
        schema: carrier.schema,
        chain: &chain,
        archive,
    })
    .map(Some)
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
