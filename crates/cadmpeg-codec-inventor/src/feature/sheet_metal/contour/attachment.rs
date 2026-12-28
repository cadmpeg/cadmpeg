// SPDX-License-Identifier: Apache-2.0
use std::collections::{HashMap, HashSet};

use cadmpeg_asm::history::materialize_record_refs;
use cadmpeg_core::decode::{work_units, DecodeContext, WorkBudget};
use cadmpeg_core::error::readable;
use cadmpeg_core::CodecError;

use super::{attachment_edges, AttachmentEdges};
use crate::feature::sheet_metal::flange::FlangeKind;
use crate::feature::sheet_metal::open_history::{self, OpenHistory};
use crate::feature::FeatureInventory;
use crate::feature::{
    edge_selection::historical::{self, EdgeKey},
    history_states::{Cut, History, StateReader, StateRef, Walked},
};

// resource-cap: MAX_ATTACHMENT_WORK = 4
const MAX_ATTACHMENT_WORK: usize = 1 << 21;

pub(super) fn read(
    ctx: &DecodeContext<'_>,
    document: &crate::rse::RseInventory<'_>,
    history: &History<'_>,
    inventory: &FeatureInventory,
) -> Result<HashMap<(String, u32), AttachmentEdges>, CodecError> {
    let mut resolved = HashMap::new();
    let plates = inventory
        .features
        .iter()
        .filter(|plate| {
            plate.slot_is_set(12)
                && inventory.sheet_metal_flanges.iter().any(|flange| {
                    FlangeKind::of(flange) == Some(FlangeKind::Contour)
                        && flange.identity.segment_token == plate.identity.segment_token
                        && flange
                            .children
                            .references()
                            .first()
                            .and_then(|reference| reference.record_ordinal())
                            == Some(plate.identity.record_ordinal)
                })
        })
        .collect::<Vec<_>>();
    if plates.is_empty() {
        return Ok(resolved);
    }
    let Some(OpenHistory {
        selectors,
        schema,
        chain,
    }) = open_history::read(ctx, document, history)?
    else {
        return Ok(resolved);
    };
    let Some(stream) = chain.stream() else {
        return Ok(resolved);
    };
    let properties = crate::record_identity::record_index(&inventory.properties);
    let work = WorkBudget::new(MAX_ATTACHMENT_WORK);
    let mut signatures = HashMap::<_, Vec<(i64, _)>>::new();
    let mut ambiguous = HashSet::new();
    let walked = chain.walk_back_to(0, |state| {
        if !work.charge_by(work_units(plates.len())) {
            return Err(Cut::Bounded);
        }
        let candidates = plates
            .iter()
            .filter(|plate| {
                candidate(
                    chain.index.first.get(&plate.header.source_index).copied(),
                    state.ordinal,
                )
            })
            .collect::<Vec<_>>();
        if candidates.is_empty() {
            return Ok(());
        }
        let versions = state.versions;
        if !work.charge_by(work_units(versions.len())) {
            return Err(Cut::Bounded);
        }
        let Some(table) = materialize_record_refs(
            versions,
            |slot| versions.contains_key(&slot),
            |revision| stream.archive.get(&revision),
        ) else {
            return Ok(());
        };
        for plate in candidates {
            let token = plate.identity.segment_token.as_str();
            let Some(selectors) = selectors.get(token) else {
                continue;
            };
            let selected = historical::selected(ctx, &table, stream.subtypes, selectors, schema);
            let Some(selected) = readable(selected)? else {
                continue;
            };
            let Some(mut attachment) = attachment_edges(
                plate,
                |reference| {
                    properties
                        .get(&(token, reference.record_ordinal()?))?
                        .as_ref()
                        .copied()
                },
                |item, source| selected_owner(selected.get(&EdgeKey::new(item, source)?)?),
            ) else {
                continue;
            };
            let key = (token.to_owned(), plate.identity.record_ordinal);
            if ambiguous.contains(&key) {
                continue;
            }
            for edge in &mut attachment.edges {
                edge.sample = EdgeKey::new(edge.item, edge.selector_source)
                    .and_then(|key| Some(selected.get(&key)?.geometry.clone()));
            }
            let signature = attachment
                .edges
                .iter()
                .map(|edge| Some((*versions.get(&edge.entity_index)?, edge.sample.clone())))
                .collect::<Option<Vec<_>>>();
            let Some(signature) = signature else {
                continue;
            };
            if signatures.get(&key).is_some_and(|previous: &Vec<_>| {
                previous.len() != signature.len()
                    || previous.iter().zip(&signature).any(|(a, b)| {
                        !open_history::same_live_owner(&(Some(a.0), &a.1), &(Some(b.0), &b.1))
                    })
            }) {
                resolved.remove(&key);
                ambiguous.insert(key);
                continue;
            }
            signatures.insert(key.clone(), signature);
            for edge in &mut attachment.edges {
                edge.revision = versions.get(&edge.entity_index).copied();
            }
            attachment.state = Some(StateRef {
                ordinal: state.ordinal,
                state_id: state.view.state_id,
            });
            resolved.insert(key, attachment);
        }
        Ok(())
    })?;
    if walked == Walked::Bounded {
        chain.note_cut(StateReader::ContourAttachments, plates.len());
        resolved.clear();
    }
    Ok(resolved)
}

pub(super) fn selected_owner(edge: &historical::SelectedEdge) -> Option<i64> {
    (edge.owners == 1).then_some(edge.owner)
}

fn candidate(first_output: Option<u32>, ordinal: u32) -> bool {
    first_output.and_then(|after| after.checked_sub(1)) == Some(ordinal)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_first_output_skips_state_instead_of_scanning_all() {
        assert!(!candidate(None, 0));
        assert!(candidate(Some(2), 1));
        assert!(!candidate(Some(2), 0));
    }
}
