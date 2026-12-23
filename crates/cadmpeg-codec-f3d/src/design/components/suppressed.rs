// SPDX-License-Identifier: Apache-2.0
//! The occurrences that a suppressed timeline item creates.

use std::collections::BTreeMap;

use cadmpeg_ir::ids::Identity;
use cadmpeg_ir::products::Occurrence;
use cadmpeg_ir::report::loss::LossNote;

use crate::design::decode::scopes::base_feature::BODY_TO_COMPONENT_TYPE_GUID;
use crate::ids::native_stream;
use crate::loss::F3dLossCode;
use crate::records::entity_header::{DesignFeatureTimeline, SegmentType};
use crate::records::feature::assembly_features::DesignComponentOccurrence;
use crate::records::feature::new_component::DesignNewComponent;
use crate::records::feature::occurrence_transfer::DesignOccurrenceTransferMode;
use crate::records::feature::patterns::DesignRectangularPatternInstances;
use crate::records::feature::scope::{DesignParameterScope, DesignScopeTailFlags};
use crate::records::xref::XrefReference;

const PCB_TYPE_GUID: &str = "B0EEF272-DF39-419E-905C-38FDB5032817";

/// The records that create occurrences, and the timelines that state them.
pub(crate) struct Sources<'a> {
    pub(crate) scopes: &'a [DesignParameterScope],
    pub(crate) timelines: &'a [DesignFeatureTimeline],
    pub(crate) types: &'a [SegmentType],
    pub(crate) groups: &'a [DesignNewComponent],
    pub(crate) carriers: &'a [DesignComponentOccurrence],
    pub(crate) references: &'a [XrefReference],
}

/// What the items that create one occurrence state.
struct Created {
    /// Each of them is suppressed.
    suppressed: bool,
    /// One of them is of a family whose suppression is assumed to take its
    /// occurrences out of the product.
    assumed: bool,
}

/// The state of each created occurrence, by its native record or, for an
/// insert that joins no record, by its own identity.
#[derive(Default)]
struct Creations(BTreeMap<String, Created>);

impl Creations {
    fn add(&mut self, key: &str, suppressed: bool, assumed: bool) {
        self.0
            .entry(key.to_owned())
            .and_modify(|created| {
                created.suppressed &= suppressed;
                created.assumed |= assumed;
            })
            .or_insert(Created {
                suppressed,
                assumed,
            });
    }
}

/// State each occurrence whose creating items are all suppressed as
/// suppressed. An item after the rollback marker states nothing here: its
/// feature stands after the marker, and the occurrence exists from there on.
pub(crate) fn state(occurrences: &mut [Occurrence], sources: &Sources<'_>) -> Vec<LossNote> {
    let creations = creations(sources);
    let mut assumed = 0_usize;
    for occurrence in occurrences {
        let created = occurrence
            .native_ref
            .as_ref()
            .and_then(|native| creations.0.get(native.as_str()))
            .or_else(|| creations.0.get(occurrence.id.as_str()));
        if let Some(created) = created.filter(|created| created.suppressed) {
            occurrence.suppressed = Some(true);
            assumed += usize::from(created.assumed);
        }
    }
    let mut losses = Vec::new();
    if assumed != 0 {
        losses.push(F3dLossCode::FeatureOccurrenceSuppressionAssumed.note(format!(
            "{assumed} occurrence(s) that a suppressed Component Insert or component pattern creates are stated as suppressed (open item DR-4567)"
        )));
    }
    losses.extend(unjoined(sources));
    losses
}

fn creations(sources: &Sources<'_>) -> Creations {
    let mut by_record = BTreeMap::new();
    let mut by_guid = BTreeMap::new();
    for carrier in sources.carriers {
        let Some(stream) = native_stream(&carrier.id) else {
            continue;
        };
        by_record.insert((stream, u64::from(carrier.record_index)), carrier);
        by_guid
            .entry((
                stream,
                carrier.occurrence_guid.as_str().to_ascii_lowercase(),
            ))
            .and_modify(|entry| *entry = None)
            .or_insert(Some(carrier));
    }
    let mut creations = Creations::default();
    for group in sources.groups {
        let Some(stream) = native_stream(&group.id) else {
            continue;
        };
        let Some(flags) = item_flags(sources, stream, u64::from(group.record_index)) else {
            continue;
        };
        if let Some(carrier) = by_record.get(&(stream, u64::from(group.occurrence_record_index))) {
            creations.add(&carrier.id, flags.suppressed(), false);
        }
    }
    for scope in sources.scopes {
        let Some(stream) = native_stream(&scope.id) else {
            continue;
        };
        let suppressed = crate::design::features::suppressed(scope, &mut Vec::new());
        let mut records = Vec::new();
        if let Some(operation) = scope.copy_paste_component_operation() {
            records.push(u64::from(operation.copied_occurrence_record_index));
        }
        if let Some(intent) = scope.occurrence_transfer_intent.as_ref().filter(|intent| {
            intent.mode == DesignOccurrenceTransferMode::Copy && intent.valid_for_scope(scope)
        }) {
            records.extend(intent.occurrence_record_index.map(u64::from));
        }
        if let Some(construction) = scope
            .derived_instance_construction()
            .filter(|construction| !construction.places_no_source())
        {
            records.extend(
                construction
                    .sources
                    .iter()
                    .filter_map(|source| source.relation.as_ref())
                    .map(|relation| relation.carrier_reference.target),
            );
        }
        for record in records {
            if let Some(carrier) = by_record.get(&(stream, record)) {
                creations.add(&carrier.id, suppressed, false);
            }
        }
        if let Some(DesignRectangularPatternInstances::Components { generated, .. }) = scope
            .rectangular_pattern_construction()
            .and_then(|construction| construction.instances())
        {
            for instance in generated {
                let guid = instance.occurrence_guid.as_str().to_ascii_lowercase();
                if let Some(Some(carrier)) = by_guid.get(&(stream, guid)) {
                    creations.add(&carrier.id, suppressed, true);
                }
            }
        }
        if let Some(reference) =
            crate::xref::component_insert_scope_reference(sources.references, scope)
        {
            creations.add(&reference.id, suppressed, true);
        } else if scope.component_insert_construction().is_some()
            || scope.component_insert_placement().is_some()
        {
            let own = crate::record_ids::neutral_component_insert_occurrence_id(scope);
            creations.add(Identity::from(own).as_str(), suppressed, true);
        }
    }
    creations
}

/// The stored state of the timeline item `record` of `stream`, from its
/// record or from its parameter scope.
fn item_flags<'a>(
    sources: &Sources<'a>,
    stream: &str,
    record: u64,
) -> Option<&'a DesignScopeTailFlags> {
    let timeline = sources.timelines.iter().find(|timeline| {
        native_stream(timeline.id()) == Some(stream)
            && timeline
                .frame()
                .items()
                .iter()
                .any(|item| item.value == record)
    })?;
    timeline.item_tail(record).or_else(|| {
        sources
            .scopes
            .iter()
            .find(|scope| {
                u64::from(scope.record_index) == record && native_stream(&scope.id) == Some(stream)
            })
            .and_then(|scope| scope.tail_flags.as_ref())
    })
}

/// A loss for each item out of the built design whose record type creates
/// occurrences that the decoder joins to no item.
fn unjoined(sources: &Sources<'_>) -> Vec<LossNote> {
    let creating = sources
        .types
        .iter()
        .filter_map(|row| {
            let guid = row.type_guid.as_str();
            let kind = if guid.eq_ignore_ascii_case(BODY_TO_COMPONENT_TYPE_GUID) {
                "body-to-component"
            } else if guid.eq_ignore_ascii_case(PCB_TYPE_GUID) {
                "PCB"
            } else {
                return None;
            };
            Some((kind, native_stream(row.id())?, row))
        })
        .collect::<Vec<_>>();
    if creating.is_empty() {
        return Vec::new();
    }
    let mut losses = Vec::new();
    for timeline in sources.timelines {
        let Some(stream) = native_stream(timeline.id()) else {
            continue;
        };
        let Some(entry) = stream
            .strip_prefix("f3d:")
            .and_then(crate::ids::decode_identity_key_component)
        else {
            continue;
        };
        for item in timeline.frame().items() {
            let Some((kind, ..)) = creating.iter().find(|(_, scope, row)| {
                crate::design::decode::meta::meta_scope_matches_bulk(scope, &entry)
                    && row.entities.values().any(|entity| *entity == item.value)
            }) else {
                continue;
            };
            let Some(flags) = item_flags(sources, stream, item.value) else {
                continue;
            };
            let state = if flags.suppressed() {
                "suppressed"
            } else if flags.rolled_back {
                "rolled back"
            } else {
                continue;
            };
            losses.push(F3dLossCode::FeatureOccurrenceSuppressionAssumed.note(format!(
                "{kind} item {} of {stream} is {state}; the occurrences that it creates are not joined to it and are stated in the product (open item DR-4567)",
                item.value
            )));
        }
    }
    losses
}
