// SPDX-License-Identifier: Apache-2.0
//! The closed history of the ASM carrier with the `PmDc` edge selectors that
//! name edges in it.

use std::collections::HashMap;

use cadmpeg_asm::history::materialize_record_refs;
use cadmpeg_core::decode::{work_units, DecodeContext, WorkBudget};
use cadmpeg_core::error::readable;
use cadmpeg_core::CodecError;

use crate::feature::edge_selection::historical::{self, EdgeKey, SelectedEdge};
use crate::feature::face_selection::SelectorTargets;
use crate::feature::history_states::{Closed, Cut, History, Read, StateRef, Walked};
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

impl<'h, 'a> OpenHistory<'h, 'a> {
    pub(super) fn walk_selected_states<T>(
        &self,
        ctx: &DecodeContext<'_>,
        oldest: u32,
        work_limit: usize,
        mut select_state: impl FnMut(u32, &WorkBudget) -> Result<Option<T>, Cut>,
        mut on_state: impl FnMut(
            StateRef,
            &std::collections::BTreeMap<i64, i64>,
            &mut HashMap<EdgeKey, SelectedEdge>,
            T,
        ),
    ) -> Result<Option<Walked>, CodecError> {
        let Some(stream) = self.chain.stream() else {
            return Ok(None);
        };
        let Some(stored) = (self.selectors.len() == 1)
            .then(|| self.selectors.values().next())
            .flatten()
        else {
            return Ok(None);
        };
        let work = WorkBudget::new(work_limit);
        let walked = self.chain.walk_back_to(oldest, |state| {
            let Some(items) = select_state(state.ordinal, &work)? else {
                return Ok(());
            };
            if !work.charge_by(work_units(state.versions.len())) {
                return Err(Cut::Bounded);
            }
            let Some(table) = materialize_record_refs(
                state.versions,
                |slot| state.versions.contains_key(&slot),
                |revision| stream.archive.get(&revision),
            ) else {
                return Ok(());
            };
            let selected = historical::selected(ctx, &table, stream.subtypes, stored, self.schema);
            let Some(mut selected) = readable(selected)? else {
                return Ok(());
            };
            let state_ref = StateRef {
                ordinal: state.ordinal,
                state_id: state.view.state_id,
            };
            on_state(state_ref, state.versions, &mut selected, items);
            Ok(())
        })?;
        Ok(Some(walked))
    }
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
