// SPDX-License-Identifier: Apache-2.0
//! The grounding of each placed component occurrence.

use std::collections::{BTreeMap, HashMap};

use cadmpeg_ir::design::scope::OccurrenceDesign;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::CadIr;

use super::records::Records;
use crate::ids::document_prefix;
use crate::loss::F3dLossCode;

/// The type of a timeline item that pins one occurrence in place.
const PIN_TYPE_GUID: &str = "21E03EC1-0E53-406D-A852-6D088D4D1E95";

/// State in each design scope whether its occurrences are grounded. An
/// occurrence is grounded to its parent by its own record, the placement
/// record of a linked design included. A pin grounds an occurrence of its
/// document too, so in a document that has one, an occurrence that is not
/// grounded to its parent has no stated grounding. The arenas hold the records
/// of every merged document.
pub(super) fn state(ir: &mut CadIr, records: &Records, losses: &mut Vec<LossNote>) {
    let mut pins = BTreeMap::<&str, usize>::new();
    for design_type in &records.design_types {
        let count = design_type.entities.values().count();
        if count > 0
            && design_type
                .type_guid
                .as_str()
                .eq_ignore_ascii_case(PIN_TYPE_GUID)
        {
            *pins.entry(document_prefix(design_type.id())).or_default() += count;
        }
    }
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
    let stated = local
        .chain(linked)
        .filter_map(|(id, grounded)| {
            let document = document_prefix(id);
            if !grounded && pins.contains_key(document) {
                *unstated.entry(document).or_default() += 1;
                return None;
            }
            Some((id, grounded))
        })
        .collect::<HashMap<_, _>>();
    for (document, unstated) in unstated {
        let pins = pins.get(document).copied().unwrap_or_default();
        losses.push(F3dLossCode::AssemblyOccurrencePinNative.note(format!(
            "{pins} pin feature(s) keep the occurrence they fix as native references; {unstated} occurrence(s) of the same document that are not grounded to their parent have no stated grounding."
        )));
    }
    if stated.is_empty() {
        return;
    }
    let grounded = ir
        .model
        .occurrences
        .iter()
        .filter_map(|occurrence| {
            let native = occurrence.native_ref.as_ref()?;
            Some((occurrence.id.clone(), *stated.get(native.as_str())?))
        })
        .collect::<BTreeMap<_, _>>();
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
