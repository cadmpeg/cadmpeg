// SPDX-License-Identifier: Apache-2.0
//! The occurrences selected by component Remove timeline items.

use std::collections::BTreeMap;

use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::design::selection::{Anchor, PickContext, PickTarget, Picked, SetSelection};
use cadmpeg_ir::ids::OccurrenceId;
use cadmpeg_ir::CadIr;

use super::joint::Places;
use crate::design::decode::removed_occurrences::RemovalTargets;
use crate::tree::operand_keys::OperandKeys;
use cadmpeg_f3d_native::ids::document_prefix;

pub(super) type Options = BTreeMap<(String, u64), Option<NativeOption>>;

pub(super) fn options(ir: &CadIr, targets: &RemovalTargets) -> Options {
    if targets.0.is_empty() {
        return Options::new();
    }
    let places = Places::new(
        &ir.model.product_definitions,
        &ir.model.occurrences,
        &OperandKeys::new(&[], &[], &[]),
    );
    targets
        .0
        .iter()
        .map(|((stream, record), occurrences)| {
            (
                (stream.clone(), *record),
                selection(ir, &places, stream, occurrences),
            )
        })
        .collect()
}

fn selection(
    ir: &CadIr,
    places: &Places<'_>,
    stream: &str,
    occurrences: &[OccurrenceId],
) -> Option<NativeOption> {
    if occurrences.is_empty() {
        return None;
    }
    let definition =
        super::scope_definition(&ir.model.product_definitions, document_prefix(stream))?;
    let picks = occurrences
        .iter()
        .map(|id| {
            ir.model
                .occurrences
                .iter()
                .find(|occurrence| occurrence.id == *id)?;
            Some(Picked {
                target: PickTarget::Component,
                context: Some(PickContext::Occurrence(places.path(id, &definition)?)),
                native: None,
                domain: None,
                witness: None,
                resolved: None,
                resolution: None,
            })
        })
        .collect::<Option<Vec<_>>>()?;
    SetSelection::named(Anchor::Input, picks)
        .ok()
        .map(NativeOption::Selection)
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadmpeg_ir::design::selection::{Picks, StepRef};
    use cadmpeg_ir::ids::ProductDefinitionId;
    use cadmpeg_ir::products::{ExternalDocument, Occurrence, ProductDefinition};

    #[test]
    fn two_declared_targets_are_selected_and_an_absent_target_keeps_the_whole_item_native() {
        let mut ir = CadIr::default();
        let root = crate::tree::file_root_id();
        let part = ProductDefinitionId::new("f3d:test:component#part").unwrap();
        let first = OccurrenceId::new("f3d:test:occurrence#first").unwrap();
        let second = OccurrenceId::new("f3d:test:occurrence#second").unwrap();
        ir.model.product_definitions.push(ProductDefinition {
            occurrences: vec![first.clone(), second.clone()],
            ..ProductDefinition::root(root, ExternalDocument::default())
        });
        ir.model.occurrences.extend([
            Occurrence::new(first.clone(), part.clone(), None),
            Occurrence::new(second.clone(), part, None),
        ]);
        let key = ("f3d:Design/BulkStream.dat".to_owned(), 7);
        let targets = RemovalTargets(BTreeMap::from([(
            key.clone(),
            vec![first.clone(), second.clone()],
        )]));
        let selected = options(&ir, &targets);
        let Some(Some(NativeOption::Selection(selection))) = selected.get(&key) else {
            panic!("an occurrence selection")
        };
        let Picks::Named(picks) = &selection.picks else {
            panic!("named picks")
        };
        let paths = picks
            .iter()
            .map(|pick| {
                let Some(PickContext::Occurrence(path)) = &pick.context else {
                    panic!("an occurrence path")
                };
                path.0
                    .iter()
                    .map(|step| step.occurrence.clone())
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>();
        assert_eq!(
            paths,
            [
                vec![StepRef::Occurrence(first)],
                vec![StepRef::Occurrence(second)]
            ]
        );
        ir.model.occurrences.pop();
        assert_eq!(options(&ir, &targets).get(&key), Some(&None));
    }
}
