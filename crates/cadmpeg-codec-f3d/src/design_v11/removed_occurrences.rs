// SPDX-License-Identifier: Apache-2.0
//! The occurrences selected by component Remove timeline items.

use std::collections::BTreeMap;

use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::design::selection::{Anchor, Picked, SetSelection};
use cadmpeg_ir::ids::OccurrenceId;
use cadmpeg_ir::products::Occurrence;
use cadmpeg_ir::CadIr;

use super::joint::Places;
use crate::design::decode::removed_occurrences::RemovalTargets;
use crate::tree::operand_keys::OperandKeys;
use cadmpeg_f3d_native::ids::document_prefix;

/// The most occurrence paths that one Remove names.
const PATHS: usize = 1024;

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
    let declared = ir
        .model
        .occurrences
        .iter()
        .map(|occurrence| (&occurrence.id, occurrence))
        .collect::<BTreeMap<_, _>>();
    targets
        .0
        .iter()
        .map(|((stream, record), occurrences)| {
            (
                (stream.clone(), *record),
                selection(ir, &places, &declared, stream, occurrences),
            )
        })
        .collect()
}

fn selection<'a>(
    ir: &CadIr,
    places: &Places<'a>,
    declared: &BTreeMap<&OccurrenceId, &'a Occurrence>,
    stream: &str,
    occurrences: &[OccurrenceId],
) -> Option<NativeOption> {
    if occurrences.is_empty() {
        return None;
    }
    let definition =
        super::scope_definition(&ir.model.product_definitions, document_prefix(stream))?;
    let mut picks = Vec::new();
    for id in occurrences {
        let occurrence = *declared.get(id)?;
        if let Some(path) = places.path(id, &definition) {
            picks.push(Picked::component(path));
            continue;
        }
        // The loss that suppresses an occurrence in every placement of its
        // component names that assumption; an item that suppresses none has no
        // such loss.
        if occurrence.suppressed != Some(true) {
            return None;
        }
        let paths = places.every_path(&occurrence.id, &definition, PATHS)?;
        if paths.is_empty() {
            return None;
        }
        picks.extend(paths.into_iter().map(Picked::component));
    }
    SetSelection::named(Anchor::Input, picks)
        .ok()
        .map(NativeOption::Selection)
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadmpeg_ir::design::selection::{PickContext, Picks, StepRef};
    use cadmpeg_ir::ids::ProductDefinitionId;
    use cadmpeg_ir::products::{Occurrence, ProductDefinition};
    use cadmpeg_ir::ExternalDocument;

    #[test]
    fn two_declared_targets_are_selected_and_an_absent_target_keeps_the_whole_item_native() {
        let mut ir = CadIr::empty();
        let root = crate::tree::file_root_id();
        let part = ProductDefinitionId::mint("f3d:test:component#part").unwrap();
        let first = OccurrenceId::mint("f3d:test:occurrence#first").unwrap();
        let second = OccurrenceId::mint("f3d:test:occurrence#second").unwrap();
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
            .as_slice()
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
