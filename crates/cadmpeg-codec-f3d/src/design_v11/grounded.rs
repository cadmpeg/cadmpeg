// SPDX-License-Identifier: Apache-2.0
//! The grounding of each placed component occurrence, and the occurrence that
//! each pin of a timeline fixes.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::design::selection::{
    Anchor, OccurrencePath, PathStep, PickContext, PickTarget, Picked, SetSelection, StepRef,
};
use cadmpeg_ir::ids::{OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::products::{Occurrence, ProductDefinition};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::CadIr;

use super::joint::{codec_name, native_name, Places};
use super::records::Records;
use super::timeline::{container_id, item_feature_id};
use crate::design::components::paths::LocalOccurrencePaths;
use crate::loss::named_records::NamedRecords;
use crate::loss::F3dLossCode;
use crate::tree::operand_keys::{KeyMode, KeyedChildren, OperandKeys};
use cadmpeg_f3d_native::ids::{document_prefix, native_stream};
use cadmpeg_f3d_native::records::entity_header::PIN_TYPE_GUID;

const PINNED_OCCURRENCE: &str = "occurrence";

#[derive(Default)]
struct Pins {
    fixed: BTreeMap<OccurrenceId, Vec<FeatureId>>,
    unread: BTreeMap<String, NamedRecords>,
}

pub(super) fn state(ir: &mut CadIr, records: &Records, losses: &mut Vec<LossNote>) {
    let pins = pins(ir, records, losses);
    let fixed = ir
        .model
        .occurrences
        .iter()
        .filter(|occurrence| pins.fixed.contains_key(&occurrence.id))
        .filter_map(|occurrence| occurrence.native_ref.as_ref())
        .map(cadmpeg_ir::ids::Identity::as_str)
        .collect::<BTreeSet<_>>();
    let mut unstated = BTreeMap::<&str, NamedRecords>::new();
    let local = records
        .design_component_occurrences
        .iter()
        .filter_map(|carrier| Some((carrier.id.as_str(), carrier.grounded_to_parent()?)));
    let linked = records.xref_references.iter().filter_map(|reference| {
        Some((
            reference.id.as_str(),
            crate::xref::grounded_to_parent(reference)?,
        ))
    });
    let stored = local
        .chain(linked)
        .filter_map(|(id, to_parent)| {
            let document = document_prefix(id);
            if !to_parent && !fixed.contains(id) && pins.unread.contains_key(document) {
                unstated.entry(document).or_default().push(id);
                return None;
            }
            Some((id, to_parent))
        })
        .collect::<HashMap<_, _>>();
    for (document, unread) in &pins.unread {
        let unstated = unstated.get(document.as_str()).cloned().unwrap_or_default();
        losses.push(F3dLossCode::AssemblyOccurrencePinNative.note(format!(
            "{} pin feature(s) keep the occurrence they fix as native references; {} occurrence(s) of the same document that are not grounded to their parent have no stated grounding. Pins: {unread}.{}",
            unread.count(),
            unstated.count(),
            if unstated.is_empty() {
                String::new()
            } else {
                format!(" Records: {unstated}.")
            }
        )));
    }
    let grounded = ir
        .model
        .occurrences
        .iter()
        .filter_map(|occurrence| {
            if pins.fixed.contains_key(&occurrence.id) {
                return Some((occurrence.id.clone(), true));
            }
            let native = occurrence.native_ref.as_ref()?;
            Some((occurrence.id.clone(), *stored.get(native.as_str())?))
        })
        .collect::<BTreeMap<_, _>>();
    if grounded.is_empty() {
        return;
    }
    let unframed = ir
        .model
        .occurrences
        .iter()
        .filter(|occurrence| {
            occurrence
                .native_ref
                .as_ref()
                .and_then(|native| stored.get(native.as_str()))
                != Some(&true)
        })
        .filter_map(|occurrence| {
            let pins = pins.fixed.get(&occurrence.id)?;
            (!pins.is_empty()).then(|| format!("{} (pin {})", occurrence.id, list(pins)))
        })
        .collect::<Vec<_>>();
    if !unframed.is_empty() {
        losses.push(F3dLossCode::AssemblyOccurrencePinFrameNative.note(format!(
            "{} nested occurrence(s) are stated grounded because a pin holds each one in place against the whole design, along the occurrence path of the pin's native option; they are not grounded to their parent component, and the grounding states no frame and applies to each placement of the component that holds the occurrence: {}",
            unframed.len(),
            unframed.iter().collect::<crate::loss::named_records::NamedRecords>()
        )));
    }
    let spans = ir.spanned_definitions_of_scopes();
    for scope in &mut ir.design.scopes {
        let Some(spanned) = spans.get(scope.definition.as_str()) else {
            continue;
        };
        let owned = ir
            .model
            .product_definitions
            .iter()
            .filter(|definition| spanned.contains(definition.id.as_str()))
            .flat_map(|definition| &definition.occurrences);
        for occurrence in owned {
            let Some(grounded) = grounded.get(occurrence) else {
                continue;
            };
            scope
                .occurrences
                .entry(occurrence.clone())
                .or_default()
                .grounded = Some(*grounded);
        }
    }
}

fn pins(ir: &mut CadIr, records: &Records, losses: &mut Vec<LossNote>) -> Pins {
    let mut pins = Pins::default();
    let mut stored = Vec::new();
    for registered in &records.design_types {
        if registered.is_type(PIN_TYPE_GUID) {
            let (stream, _) = registered.table_position();
            stored.extend(registered.entities.values().map(|entity| (stream, *entity)));
        }
    }
    if stored.is_empty() {
        return pins;
    }
    let targets = Targets::new(
        &ir.model.product_definitions,
        &ir.model.occurrences,
        records,
    );
    let places = &targets.places;
    let mut assumed = Vec::new();
    let mut linked = Vec::new();
    let mut read = BTreeSet::<(&str, u64)>::new();
    for timeline in &records.design_feature_timelines {
        let Some(stream) = native_stream(timeline.id()) else {
            continue;
        };
        let container = container_id(timeline.id());
        let scope = ir
            .design
            .scopes
            .iter()
            .find(|scope| scope.roots.contains(&container))
            .map(|scope| &scope.definition);
        for pin in timeline.pins() {
            let keys = pin
                .occurrence_keys
                .iter()
                .map(|key| key.as_str().to_ascii_lowercase())
                .collect::<Vec<_>>();
            let feature_id = item_feature_id(stream, pin.record_index);
            let mut picked = (OccurrencePath(Vec::new()), keys.as_slice());
            let target = targets.target(scope, stream, &keys);
            if let Some(target) = target {
                read.insert((segment(stream), pin.record_index));
                let state = timeline.item_tail(pin.record_index);
                let released = state.is_some_and(|state| state.suppressed() || state.rolled_back);
                if state.is_none() {
                    assumed.push(feature_id.clone());
                }
                if target.linked && !released {
                    linked.push(feature_id.clone());
                } else if !released {
                    let nested = places.owner(&target.occurrence) != scope;
                    pins.fixed
                        .entry(target.occurrence)
                        .or_default()
                        .extend(nested.then(|| feature_id.clone()));
                }
                if let Some(path) = target.path {
                    picked = (path, target.below);
                }
            }
            let Some(FeatureOperation::Native { native_options, .. }) = ir
                .design
                .features
                .iter_mut()
                .find(|feature| feature.id == feature_id)
                .map(|feature| &mut feature.definition.operation)
            else {
                continue;
            };
            let option = selection(picked.0, picked.1);
            if let (Some(name), Some(option)) = (codec_name(PINNED_OCCURRENCE), option) {
                native_options.insert(name, option);
            }
        }
    }
    for (stream, entity) in stored {
        if !read.contains(&(segment(stream), entity)) {
            pins.unread
                .entry(document_prefix(stream).to_owned())
                .or_default()
                .push(&format!("{stream} entity {entity}"));
        }
    }
    if !assumed.is_empty() {
        losses.push(F3dLossCode::AssemblyOccurrencePinStateAssumed.note(format!(
            "{} pin feature(s) have no read state and are assumed to be in force: {}",
            assumed.len(),
            list(&assumed)
        )));
    }
    if !linked.is_empty() {
        losses.push(F3dLossCode::AssemblyOccurrencePinNative.note(format!(
            "{} pin feature(s) fix an occurrence inside a linked design; the grounding that the linked design states does not include the pin: {}",
            linked.len(),
            list(&linked)
        )));
    }
    pins
}

fn segment(stream: &str) -> &str {
    stream
        .rsplit_once('/')
        .map_or(stream, |(segment, _)| segment)
}

fn list(features: &[FeatureId]) -> crate::loss::named_records::NamedRecords {
    features
        .iter()
        .map(ToString::to_string)
        .collect::<crate::loss::named_records::NamedRecords>()
}

struct Target<'k> {
    occurrence: OccurrenceId,
    path: Option<OccurrencePath>,
    below: &'k [String],
    linked: bool,
}

/// The occurrences that the occurrence keys of a source path name.
pub(super) struct Targets<'a> {
    paths: LocalOccurrencePaths,
    places: Places<'a>,
    native: KeyedChildren<&'a ProductDefinitionId, usize>,
    by_id: BTreeMap<&'a OccurrenceId, &'a Occurrence>,
}

impl<'a> Targets<'a> {
    pub(super) fn new(
        definitions: &'a [ProductDefinition],
        occurrences: &'a [Occurrence],
        records: &Records,
    ) -> Self {
        let keys = OperandKeys::new(
            &records.design_component_occurrences,
            &records.xref_references,
            &records.design_parameter_scopes,
        )
        .among(occurrences);
        let places = Places::new(definitions, occurrences, &keys);
        let native = keys.index_with(
            KeyMode::NativeOnly,
            occurrences
                .iter()
                .enumerate()
                .filter_map(|(at, child)| Some((places.owner(&child.id)?, at, child))),
        );
        Self {
            paths: LocalOccurrencePaths::new(
                &records.design_component_occurrences,
                &records.xref_references,
                definitions,
                occurrences,
                &records.design_parameter_scopes,
            ),
            places,
            native,
            by_id: occurrences
                .iter()
                .map(|occurrence| (&occurrence.id, occurrence))
                .collect(),
        }
    }

    /// The path from `component` through `keys`. The keys inside a linked
    /// design that name no keyed occurrence there are native steps.
    pub(super) fn path(
        &self,
        component: &ProductDefinitionId,
        stream: &str,
        keys: &[String],
    ) -> Option<OccurrencePath> {
        let target = self.target(Some(component), stream, keys)?;
        native_steps(target.path?, target.below)
    }

    fn target<'k>(
        &self,
        scope: Option<&ProductDefinitionId>,
        stream: &str,
        keys: &'k [String],
    ) -> Option<Target<'k>> {
        let Self {
            paths,
            places,
            native,
            by_id,
        } = self;
        let (start, consumed) = paths.resolve(stream, keys)?;
        let start = *by_id.get(&start)?;
        let (_, rest) = keys.split_at(consumed);
        let (named, ambiguous) = places.below_in(native, start, rest);
        if ambiguous.is_some() {
            return None;
        }
        let mut occurrence = start;
        let mut path = scope.and_then(|scope| places.path(&start.id, scope));
        let mut linked = false;
        let mut below = rest;
        for next in named {
            linked |= !paths.refuses_residual_keys(stream, &occurrence.id, true)
                || next.native_ref.as_ref().is_some_and(|native| {
                    document_prefix(native.as_str()) != document_prefix(stream)
                });
            occurrence = next;
            below = below.get(1..)?;
            if let Some(path) = &mut path {
                path.0
                    .push(PathStep::new(StepRef::Occurrence(next.id.clone())));
            }
        }
        if !below.is_empty() {
            linked |= !paths.refuses_residual_keys(stream, &occurrence.id, true);
        }
        (linked || below.is_empty()).then(|| Target {
            occurrence: occurrence.id.clone(),
            path,
            below,
            linked,
        })
    }
}

fn native_steps(mut path: OccurrencePath, below: &[String]) -> Option<OccurrencePath> {
    for key in below {
        path.0
            .push(PathStep::new(StepRef::Native(native_name([key.as_str()])?)));
    }
    Some(path)
}

fn selection(path: OccurrencePath, below: &[String]) -> Option<NativeOption> {
    let path = native_steps(path, below)?;
    SetSelection::named(
        Anchor::Input,
        vec![Picked {
            context: Some(PickContext::Occurrence(path)),
            ..Picked::new(PickTarget::Component)
        }],
    )
    .ok()
    .map(NativeOption::Selection)
}

#[cfg(test)]
mod tests;
