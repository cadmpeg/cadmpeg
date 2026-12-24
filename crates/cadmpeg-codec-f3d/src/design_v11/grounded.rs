// SPDX-License-Identifier: Apache-2.0
//! The grounding of each placed component occurrence, and the occurrence that
//! each pin of a timeline fixes.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::design::scope::OccurrenceDesign;
use cadmpeg_ir::design::selection::{
    Anchor, OccurrencePath, PathStep, PickContext, PickTarget, Picked, SetSelection, StepRef,
};
use cadmpeg_ir::ids::{OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::CadIr;

use super::joint::{codec_name, native_name, Places};
use super::records::Records;
use super::timeline::{container_id, item_feature_id};
use crate::design::assembly::operand_keys::OperandKeys;
use crate::design::components::paths::LocalOccurrencePaths;
use crate::ids::{document_prefix, native_stream};
use crate::loss::F3dLossCode;
use crate::records::entity_header::PIN_TYPE_GUID;

/// The native option of a pin that selects the occurrence it fixes.
const PINNED_OCCURRENCE: &str = "occurrence";

/// The pins of every merged document.
#[derive(Default)]
struct Pins {
    /// The occurrences of the pins' own documents that a pin fixes. An
    /// occurrence that the root component does not hold has the features of
    /// its pins.
    fixed: BTreeMap<OccurrenceId, Vec<FeatureId>>,
    /// The number of pins in each document whose occurrence is not known, by
    /// document prefix.
    unread: BTreeMap<String, usize>,
}

/// State in each design scope whether its occurrences are grounded, and in
/// each pin feature the occurrence it fixes. An occurrence is grounded by its
/// own record, the placement record of a linked design included, or by a pin
/// that is in force. In a document with a pin whose occurrence is not known, an
/// occurrence that neither grounds has no stated grounding. The arenas hold the
/// records of every merged document.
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
    let mut unstated = BTreeMap::<&str, usize>::new();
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
                *unstated.entry(document).or_default() += 1;
                return None;
            }
            Some((id, to_parent))
        })
        .collect::<HashMap<_, _>>();
    for (document, unread) in &pins.unread {
        let unstated = unstated.get(document.as_str()).copied().unwrap_or_default();
        losses.push(F3dLossCode::AssemblyOccurrencePinNative.note(format!(
            "{unread} pin feature(s) keep the occurrence they fix as native references; {unstated} occurrence(s) of the same document that are not grounded to their parent have no stated grounding."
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
            unframed.join(", ")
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
                .or_insert_with(|| OccurrenceDesign {
                    configuration: None,
                    arrangements: Vec::new(),
                    grounded: None,
                    flexible: None,
                    parameters: BTreeMap::new(),
                })
                .grounded = Some(*grounded);
        }
    }
}

/// Read the pins, and state in the feature of each the occurrence it names. A
/// suppressed or rolled-back pin fixes nothing.
fn pins(ir: &mut CadIr, records: &Records, losses: &mut Vec<LossNote>) -> Pins {
    let mut pins = Pins::default();
    for registered in &records.design_types {
        let count = registered.entities.values().count();
        if count > 0
            && registered
                .type_guid
                .as_str()
                .eq_ignore_ascii_case(PIN_TYPE_GUID)
        {
            *pins
                .unread
                .entry(document_prefix(registered.id()).to_owned())
                .or_default() += count;
        }
    }
    if pins.unread.is_empty() {
        return pins;
    }
    let paths = LocalOccurrencePaths::new(
        &records.design_component_occurrences,
        &records.xref_references,
        &ir.model.product_definitions,
        &ir.model.occurrences,
        &records.design_parameter_scopes,
    );
    let places = Places::new(
        &ir.model.product_definitions,
        &ir.model.occurrences,
        OperandKeys::new(
            &records.design_component_occurrences,
            &records.xref_references,
            &records.design_parameter_scopes,
        ),
    );
    let mut assumed = Vec::new();
    let mut linked = Vec::new();
    let mut read = BTreeMap::<&str, usize>::new();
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
            let target = Target::of(&paths, &places, scope, stream, &keys);
            if let Some(target) = target {
                *read.entry(document_prefix(stream)).or_default() += 1;
                let state = timeline.item_tail(pin.record_index);
                let released = state.is_some_and(|state| state.suppressed() || state.rolled_back);
                if state.is_none() {
                    assumed.push(feature_id.clone());
                }
                if target.linked && !released {
                    linked.push(feature_id.clone());
                } else if !released {
                    let nested = places.owners.get(&target.occurrence).copied() != scope;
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
    pins.unread.retain(|document, count| {
        let read = read.get(document.as_str()).copied().unwrap_or_default();
        match count.checked_sub(read) {
            Some(unread) if unread != 0 => {
                *count = unread;
                true
            }
            _ => false,
        }
    });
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

fn list(features: &[FeatureId]) -> String {
    features
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(", ")
}

/// What the occurrence keys of a pin name.
struct Target<'k> {
    /// The last occurrence of the model that a key names.
    occurrence: OccurrenceId,
    /// The path to `occurrence` from the root component of the design. `None`
    /// where the keys start inside a component that is placed more than once.
    path: Option<OccurrencePath>,
    /// The keys below `occurrence`, which a linked design holds.
    below: &'k [String],
    /// Whether the keys name an occurrence inside a linked design.
    linked: bool,
}

impl<'k> Target<'k> {
    /// `None` where a key names no occurrence of the design of `stream`.
    fn of(
        paths: &LocalOccurrencePaths,
        places: &Places<'_>,
        scope: Option<&ProductDefinitionId>,
        stream: &str,
        keys: &'k [String],
    ) -> Option<Self> {
        let (start, consumed) = paths.resolve(stream, keys)?;
        let start = places
            .occurrences
            .iter()
            .find(|occurrence| occurrence.id == start)?;
        let (_, rest) = keys.split_at(consumed);
        let named = places.below(start, rest);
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
                path.0.push(PathStep {
                    occurrence: StepRef::Occurrence(next.id.clone()),
                    configuration: None,
                });
            }
        }
        if !below.is_empty() {
            linked |= !paths.refuses_residual_keys(stream, &occurrence.id, true);
        }
        (linked || below.is_empty()).then(|| Self {
            occurrence: occurrence.id.clone(),
            path,
            below,
            linked,
        })
    }
}

/// The pick of the occurrence at the end of `path`, or below it in the
/// occurrences that the native keys `below` name and the document does not
/// hold.
fn selection(mut path: OccurrencePath, below: &[String]) -> Option<NativeOption> {
    for key in below {
        path.0.push(PathStep {
            occurrence: StepRef::Native(native_name([key.as_str()])?),
            configuration: None,
        });
    }
    SetSelection::named(
        Anchor::Input,
        vec![Picked {
            target: PickTarget::Component,
            context: Some(PickContext::Occurrence(path)),
            native: None,
            domain: None,
            witness: None,
            resolved: None,
            resolution: None,
        }],
    )
    .ok()
    .map(NativeOption::Selection)
}
