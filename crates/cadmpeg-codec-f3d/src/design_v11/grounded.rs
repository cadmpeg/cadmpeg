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
use cadmpeg_ir::ids::OccurrenceId;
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
    /// occurrence below another one has the feature of its pin.
    fixed: BTreeMap<OccurrenceId, Option<FeatureId>>,
    /// The number of pins in each document whose occurrence is not known, by
    /// document prefix.
    unread: BTreeMap<String, usize>,
}

/// State in each design scope whether its occurrences are grounded, and in
/// each pin feature the occurrence it fixes. An occurrence is grounded by its
/// own record or by a pin that is in force. In a document with a pin whose
/// occurrence is not known, an occurrence that neither grounds has no stated
/// grounding. The arenas hold the records of every merged document.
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
    let stored = records
        .design_component_occurrences
        .iter()
        .filter_map(|carrier| {
            let to_parent = carrier.grounded_to_parent()?;
            let document = document_prefix(&carrier.id);
            if !to_parent
                && !fixed.contains(carrier.id.as_str())
                && pins.unread.contains_key(document)
            {
                *unstated.entry(document).or_default() += 1;
                return None;
            }
            Some((carrier.id.as_str(), to_parent))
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
            let pin = pins.fixed.get(&occurrence.id)?.as_ref()?;
            Some(format!("{} (pin {pin})", occurrence.id))
        })
        .collect::<Vec<_>>();
    if !unframed.is_empty() {
        losses.push(F3dLossCode::AssemblyOccurrencePinFrameNative.note(format!(
            "{} nested occurrence(s) are stated grounded because a pin holds each one in place against the whole design, along the occurrence path of the pin's native option; they are not grounded to their parent component, and the grounding states no frame: {}",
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
            let found = paths
                .resolve(stream, &keys)
                .filter(|(occurrence, consumed)| {
                    *consumed == keys.len()
                        || !paths.refuses_residual_keys(stream, occurrence, true)
                })
                .map(|(occurrence, consumed)| (occurrence, keys[consumed..].to_vec()));
            let feature_id = item_feature_id(stream, pin.record_index);
            let mut path = Some(OccurrencePath(Vec::new()));
            let mut below = keys;
            if let Some((mut occurrence, rest)) = found {
                *read.entry(document_prefix(stream)).or_default() += 1;
                let state = timeline.item_tail(pin.record_index);
                let released = state.is_some_and(|state| state.suppressed() || state.rolled_back);
                if state.is_none() {
                    assumed.push(feature_id.to_string());
                }
                below = rest;
                let fixes = below.is_empty() && !released;
                if !below.is_empty() {
                    places.keys.descend(
                        &ir.model.occurrences,
                        &places.parents,
                        &mut occurrence,
                        &mut below,
                    );
                }
                path = scope.and_then(|scope| places.path(&occurrence, scope));
                if fixes {
                    let nested = path.as_ref().map_or_else(
                        || places.parents.contains_key(&occurrence),
                        |path| path.0.len() > 1,
                    );
                    pins.fixed
                        .insert(occurrence, nested.then(|| feature_id.clone()));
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
            let option = path.and_then(|path| selection(path, &below));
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
            assumed.join(", ")
        )));
    }
    pins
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
