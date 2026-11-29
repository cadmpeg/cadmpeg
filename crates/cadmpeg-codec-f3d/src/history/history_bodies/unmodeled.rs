// SPDX-License-Identifier: Apache-2.0
//! History bodies for the body slots that a feature's state lists and the
//! model omits, and the `body_centers_unmodeled` property for the slots that
//! stay without a body.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use cadmpeg_core::decode::{DecodeContext, WorkBudget};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::Model;
use cadmpeg_ir::features::{Feature, FeatureId};
use cadmpeg_ir::history_body::HistoryBody;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::topology::Body;

use super::Want;
use crate::container::ContainerScan;
use crate::history::history_states::PlacedState;
use crate::history_records::{AsmHistoricalEntityDelta, AsmHistory};
use crate::loss::F3dLossCode;

/// The placed state of one feature and the body-centre slots of that state
/// that hold no model body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PlacedFeature {
    pub(crate) feature: FeatureId,
    pub(crate) history: String,
    pub(crate) state: i64,
    pub(crate) slots: Vec<i64>,
}

/// The placed features of a design in timeline order.
#[derive(Debug, Default)]
pub(crate) struct UnmodeledBodies {
    pub(crate) features: Vec<PlacedFeature>,
}

fn join(slots: &[i64], separator: &str) -> String {
    slots
        .iter()
        .map(i64::to_string)
        .collect::<Vec<_>>()
        .join(separator)
}

fn body_centers_unmodeled() -> NonBlankString {
    cadmpeg_core::nonblank_literal!("body_centers_unmodeled")
}

fn center_slots(feature: &Feature) -> BTreeSet<i64> {
    let centers = feature
        .source_properties
        .get(&cadmpeg_core::nonblank_literal!("body_centers"))
        .into_iter()
        .flat_map(|value| value.split(';'))
        .filter_map(|entry| entry.split_once(':')?.0.parse().ok());
    let incomplete = feature
        .source_properties
        .get(&cadmpeg_core::nonblank_literal!("body_centers_incomplete"))
        .into_iter()
        .flat_map(|value| value.split(';'))
        .filter_map(|slot| slot.parse().ok());
    centers.chain(incomplete).collect()
}

pub(crate) fn collect(
    features: &[Feature],
    histories: &[AsmHistory],
    placements: &[Option<PlacedState>],
    active_bodies: &[Body],
    primary_brep: Option<&str>,
) -> UnmodeledBodies {
    let active = crate::history::stored_bodies::ActiveBodies::new(active_bodies, primary_brep);
    let mut order = (0..features.len()).collect::<Vec<_>>();
    order.sort_by_key(|&index| features[index].ordinal);
    let mut out = Vec::new();
    for index in order {
        let feature = &features[index];
        if feature.suppressed == Some(true) {
            continue;
        }
        let Some(placement) = placements.get(index).and_then(Option::as_ref) else {
            continue;
        };
        let Some(history) = histories.get(placement.history) else {
            continue;
        };
        let source = crate::history::face_resolution::historical_brep_source(&history.id);
        let slots = center_slots(feature)
            .into_iter()
            .filter(|&slot| !active.contains_in_source(slot, source))
            .collect();
        out.push(PlacedFeature {
            feature: feature.id.clone(),
            history: history.id.clone(),
            state: placement.state_id,
            slots,
        });
    }
    UnmodeledBodies { features: out }
}

/// The stable body slot of a history body, from the key of its body record.
fn nest_slot(body: &HistoryBody) -> Option<i64> {
    let key = body.topology.body.id.as_str().rsplit_once('#')?.1;
    key.split_once('-')?.1.split(':').next()?.parse().ok()
}

/// The (history, slot) pairs that a history body holds. The history of a
/// body is the history of the placed feature that produces or consumes it.
pub(super) fn covered(bodies: &[HistoryBody], placed: &UnmodeledBodies) -> BTreeSet<(String, i64)> {
    let histories = placed
        .features
        .iter()
        .map(|entry| (&entry.feature, entry.history.as_str()))
        .collect::<HashMap<_, _>>();
    bodies
        .iter()
        .filter_map(|body| {
            let slot = nest_slot(body)?;
            let history = [&body.produced_by, &body.consumed_by]
                .into_iter()
                .flatten()
                .find_map(|feature| histories.get(feature))?;
            Some(((*history).to_owned(), slot))
        })
        .collect()
}

/// The transition into `state` of `history`.
fn transition(
    history: &AsmHistory,
    state: i64,
) -> Option<&crate::history_records::AsmHistoricalTransition> {
    let mut matches = history
        .states()
        .iter()
        .filter(|candidate| candidate.state_id == state);
    let found = matches.next()?;
    matches.next().is_none().then_some(())?;
    found.transition.as_ref()
}

/// One history-body request: the feature whose state inserts the slot, at
/// that state, and the first later feature whose state deletes it, at the
/// state before that feature.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Request {
    pub(crate) history: usize,
    pub(crate) slot: i64,
    pub(crate) producer: Option<(FeatureId, i64)>,
    pub(crate) consumer: Option<(FeatureId, i64)>,
    /// The producer's state revises the slot, and no placed state inserts it.
    pub(crate) revised: bool,
}

pub(super) fn requests(
    placed: &UnmodeledBodies,
    histories: &[AsmHistory],
    covered: &BTreeSet<(String, i64)>,
) -> Vec<Request> {
    let mut wanted = BTreeSet::new();
    for entry in &placed.features {
        for &slot in &entry.slots {
            if !covered.contains(&(entry.history.clone(), slot)) {
                wanted.insert((entry.history.as_str(), slot));
            }
        }
    }
    let mut out = Vec::new();
    for (history_id, slot) in wanted {
        let mut matches = histories
            .iter()
            .enumerate()
            .filter(|(_, history)| history.id == history_id);
        let (Some((index, history)), None) = (matches.next(), matches.next()) else {
            continue;
        };
        let in_history = placed
            .features
            .iter()
            .enumerate()
            .filter(|(_, entry)| entry.history == history_id);
        let changes = |entry: &PlacedFeature, slots: fn(&AsmHistoricalEntityDelta) -> &Vec<i64>| {
            transition(history, entry.state)
                .is_some_and(|transition| slots(&transition.topology.bodies).contains(&slot))
        };
        let inserted = in_history
            .clone()
            .find(|(_, entry)| changes(entry, |bodies| &bodies.inserted));
        let revised = inserted.is_none().then(|| {
            in_history
                .clone()
                .find(|(_, entry)| entry.slots.contains(&slot))
                .filter(|(_, entry)| changes(entry, |bodies| &bodies.updated))
        });
        let revised = revised.flatten();
        let is_revised = revised.is_some();
        let producer = inserted.or(revised);
        let after = producer.as_ref().map_or(0, |(position, _)| position + 1);
        let consumer = in_history
            .filter(|(position, _)| *position >= after)
            .find_map(|(_, entry)| {
                let transition = transition(history, entry.state)?;
                if !transition.topology.bodies.deleted.contains(&slot) {
                    return None;
                }
                Some(transition.previous_state_id.map(|input| (entry, input)))
            })
            .flatten();
        if producer.is_none() && consumer.is_none() {
            continue;
        }
        out.push(Request {
            history: index,
            slot,
            producer: producer.map(|(_, entry)| (entry.feature.clone(), entry.state)),
            consumer: consumer.map(|(entry, input)| (entry.feature.clone(), input)),
            revised: is_revised,
        });
    }
    out
}

/// The wants of `requests` by history index. The consumer's want comes
/// first, so that the producer's want joins its nest when the two states hold
/// equal records.
pub(super) fn wants<'a>(
    requests: &[Request],
    features: &'a [Feature],
) -> BTreeMap<usize, Vec<Want<'a>>> {
    let features = features
        .iter()
        .map(|feature| (&feature.id, feature))
        .collect::<HashMap<_, _>>();
    let find = |owner: &Option<(FeatureId, i64)>| {
        owner
            .as_ref()
            .and_then(|(id, state)| Some((*features.get(id)?, *state)))
    };
    let mut wants = BTreeMap::<usize, Vec<Want<'a>>>::new();
    for request in requests {
        let wanted = wants.entry(request.history).or_default();
        if let Some((consumer, state)) = find(&request.consumer) {
            wanted.push(Want {
                origin: consumer,
                producer: None,
                consumer: Some(consumer),
                state,
                slot: request.slot,
                capture_current: false,
                consumed: true,
                identity: None,
            });
        }
        if let Some((producer, state)) = find(&request.producer) {
            wanted.push(Want {
                origin: producer,
                producer: Some(producer),
                consumer: None,
                state,
                slot: request.slot,
                capture_current: true,
                consumed: false,
                identity: None,
            });
        }
    }
    wants
}

/// Add the history bodies of the body-centre slots that hold no body, then
/// list the slots that still hold none in `body_centers_unmodeled`.
pub(super) fn fill(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan<'_>,
    model: &mut Model,
    histories: &[AsmHistory],
    placed: &UnmodeledBodies,
    work: &WorkBudget,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let requests = requests(placed, histories, &covered(&model.history_bodies, placed));
    let mut revised = BTreeMap::<usize, Vec<i64>>::new();
    for request in requests.iter().filter(|request| request.revised) {
        revised
            .entry(request.history)
            .or_default()
            .push(request.slot);
    }
    losses.extend(revised.into_iter().map(|(history, slots)| {
        F3dLossCode::HistoricalBodyProducerAssumed.note(format!(
            "No placed state of {} inserts body slot(s) [{}]; the first feature whose state lists and revises each slot produces its history body.",
            histories[history].id,
            join(&slots, ",")
        ))
    }));
    let result = {
        let wants = wants(&requests, &model.features);
        super::fill_requests(
            ctx,
            scan,
            (histories, None),
            &wants,
            &mut model.history_bodies,
            work,
            losses,
        )
    };
    super::contain_consumed_failure(ctx, result, losses)?;
    mark(model, placed, losses);
    Ok(())
}

/// Write `body_centers_unmodeled` on each feature whose body-centre slots
/// hold no model body and no history body.
pub(super) fn mark(model: &mut Model, placed: &UnmodeledBodies, losses: &mut Vec<LossNote>) {
    let covered = covered(&model.history_bodies, placed);
    let mut unmodeled = HashMap::new();
    let mut by_history = BTreeMap::<&str, (usize, BTreeSet<i64>)>::new();
    for entry in &placed.features {
        let slots = entry
            .slots
            .iter()
            .copied()
            .filter(|&slot| !covered.contains(&(entry.history.clone(), slot)))
            .collect::<Vec<_>>();
        if slots.is_empty() {
            continue;
        }
        let tally = by_history.entry(entry.history.as_str()).or_default();
        tally.0 += 1;
        tally.1.extend(&slots);
        unmodeled.insert(&entry.feature, slots);
    }
    for feature in &mut model.features {
        let Some(slots) = unmodeled.get(&feature.id) else {
            continue;
        };
        feature
            .source_properties
            .insert(body_centers_unmodeled(), join(slots, ";"));
    }
    losses.extend(by_history.into_iter().map(|(history, (states, slots))| {
        F3dLossCode::HistoricalBodyCenterUnmodeled.note(format!(
            "{states} feature state(s) of {history} list body slot(s) [{}] that hold no model body and no history body; `body_centers_unmodeled` names them.",
            join(&slots.into_iter().collect::<Vec<_>>(), ",")
        ))
    }));
}
