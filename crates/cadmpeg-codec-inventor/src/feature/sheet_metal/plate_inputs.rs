// SPDX-License-Identifier: Apache-2.0
//! Attached-plate edge selections that resolve in the history state before
//! the plate.
//!
//! A selector whose matched owners differ in geometry across the whole
//! construction history selects different edge revisions in different states.
//! The plate consumes the revision that is live in the state before the plate
//! (section 13.10).

use std::collections::{BTreeMap, HashMap, HashSet};

use cadmpeg_asm::history::materialize_record_refs;
use cadmpeg_core::decode::{work_units, DecodeContext, WorkBudget};
use cadmpeg_core::error::readable;
use cadmpeg_core::CodecError;

use super::open_history::{self, OpenHistory};
use super::operands;
use crate::feature::edge_selection::historical::{self, EdgeKey, SelectedEdge};
use crate::feature::history_states::{Cut, History, StateReader, Walked};
use crate::feature::{FeatureFamily, FeatureInventory};

// resource-cap: MAX_PLATE_INPUT_WORK = 4
const MAX_PLATE_INPUT_WORK: usize = 1 << 21;

struct Wanted<'a> {
    plate: &'a crate::feature::PmDcFeature,
    sources: Vec<EdgeKey>,
}

fn wanted(inventory: &FeatureInventory) -> Vec<Wanted<'_>> {
    let properties = crate::record_identity::record_index(&inventory.properties);
    inventory
        .features
        .iter()
        .filter(|plate| {
            let token = plate.identity.segment_token.as_str();
            let mut labels = inventory.labels.iter().filter(|label| {
                label.identity.segment_token.as_str() == token
                    && label.header.owner.record_ordinal() == Some(plate.identity.record_ordinal)
            });
            matches!(
                labels
                    .next()
                    .and_then(|label| FeatureFamily::from_class_id(label.class_id())),
                Some(FeatureFamily::Plate)
            )
        })
        .filter_map(|plate| {
            let token = plate.identity.segment_token.as_str();
            let sources = operands::selection_sources(plate, |reference| {
                properties
                    .get(&(token, reference.record_ordinal()?))?
                    .as_ref()
                    .copied()
            })?;
            let missing = sources
                .into_iter()
                .filter(|selector| {
                    let key = (token.to_owned(), *selector);
                    !inventory.edge_inputs.historical.contains_key(&key)
                        && !matches!(inventory.edge_inputs.names.get(&key), Some(Some(_)))
                })
                .collect::<Vec<_>>();
            (!missing.is_empty()).then_some(Wanted {
                plate,
                sources: missing,
            })
        })
        .collect()
}

type Key = (String, EdgeKey);

fn keep(
    resolved: &mut HashMap<Key, (i64, SelectedEdge)>,
    ambiguous: &mut HashSet<Key>,
    key: Key,
    revision: i64,
    edge: SelectedEdge,
) {
    match resolved.get(&key) {
        Some((prev_rev, previous))
            if *prev_rev != revision || previous.geometry != edge.geometry =>
        {
            ambiguous.insert(key);
        }
        Some(_) => {}
        None => {
            resolved.insert(key, (revision, edge));
        }
    }
}

pub(in crate::feature) fn read(
    ctx: &DecodeContext<'_>,
    document: &crate::rse::RseInventory<'_>,
    history: &History<'_>,
    inventory: &mut FeatureInventory,
) -> Result<(), CodecError> {
    let plates = wanted(inventory);
    if plates.is_empty() {
        return Ok(());
    }
    let Some(OpenHistory {
        selectors,
        schema,
        chain,
    }) = open_history::read(ctx, document, history)?
    else {
        return Ok(());
    };
    let mut before = BTreeMap::<u32, Vec<&Wanted<'_>>>::new();
    for wanted in &plates {
        let after = chain
            .index
            .first
            .get(&wanted.plate.header.source_index)
            .copied();
        if let Some(ordinal) = open_history::before_state(after) {
            before.entry(ordinal).or_default().push(wanted);
        }
    }
    let Some((&oldest, _)) = before.first_key_value() else {
        return Ok(());
    };
    let Some(stream) = chain.stream() else {
        return Ok(());
    };
    let work = WorkBudget::new(MAX_PLATE_INPUT_WORK);
    let mut resolved = HashMap::<Key, (i64, SelectedEdge)>::new();
    let mut ambiguous = HashSet::<Key>::new();
    let walked = chain.walk_back_to(oldest, |state| {
        let Some(before) = before.get(&state.ordinal) else {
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
        for wanted in before {
            let token = wanted.plate.identity.segment_token.as_str();
            let Some(stored) = selectors.get(token) else {
                continue;
            };
            let selected = historical::selected(ctx, &table, stream.subtypes, stored, schema);
            let Some(mut selected) = readable(selected)? else {
                continue;
            };
            for source in &wanted.sources {
                let key = (token.to_owned(), *source);
                let Some(edge) = selected.remove(source).filter(|edge| edge.owners == 1) else {
                    continue;
                };
                let Some(&revision) = state.versions.get(&edge.owner) else {
                    continue;
                };
                keep(&mut resolved, &mut ambiguous, key, revision, edge);
            }
        }
        Ok(())
    })?;
    if walked == Walked::Bounded {
        chain.note_cut(StateReader::PlateEdges, plates.len());
        return Ok(());
    }
    for (key, (_, edge)) in resolved {
        if ambiguous.contains(&key) {
            continue;
        }
        let Some(generators) = selectors
            .get(key.0.as_str())
            .and_then(|stored| stored.iter().find(|selector| selector.key() == Some(key.1)))
            .map(|selector| selector.generators.clone())
        else {
            continue;
        };
        ctx.charge_entities(1, "retain Inventor plate input edge")?;
        inventory
            .edge_inputs
            .historical_generators
            .insert(key.clone(), generators);
        inventory.edge_inputs.historical.insert(key, edge);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::feature::edge_selection::geometry::EdgeGeometry;
    use cadmpeg_ir::math::Point3;
    use cadmpeg_ir::scalar::{FinitePoint3, UnitVector3};

    fn edge_at(end_x: f64) -> SelectedEdge {
        SelectedEdge {
            owner: 1,
            owners: 1,
            geometry: EdgeGeometry {
                start: FinitePoint3::new(Point3::new(0.0, 0.0, 0.0)).expect("start"),
                end: FinitePoint3::new(Point3::new(end_x, 0.0, 0.0)).expect("end"),
                interior: FinitePoint3::new(Point3::new(end_x * 0.5, 0.0, 0.0)).expect("mid"),
                tangent: UnitVector3::X_AXIS,
            },
            generator_mismatch: false,
            owner_geometry_identical: false,
            match_qualifier_assumed: false,
            sweep_tail_assumed: false,
        }
    }

    #[test]
    fn keep_treats_same_revision_edges_within_geometry_tolerance_as_equal() {
        let mut resolved = HashMap::new();
        let mut ambiguous = HashSet::new();
        let key = ("fixture".to_owned(), EdgeKey { item: 1, source: 2 });
        keep(&mut resolved, &mut ambiguous, key.clone(), 7, edge_at(10.0));
        keep(
            &mut resolved,
            &mut ambiguous,
            key.clone(),
            7,
            edge_at(10.0 + 1.0e-12),
        );
        assert!(!ambiguous.contains(&key));
    }
}
