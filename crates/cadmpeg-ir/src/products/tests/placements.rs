// SPDX-License-Identifier: Apache-2.0
//! The path from a definition down to an occurrence.

use crate::ids::{OccurrenceId, ProductDefinitionId};
use crate::products::{sole, ExternalDocument, Occurrence, Placements, ProductDefinition, Storage};

fn definition_id(key: &str) -> ProductDefinitionId {
    ProductDefinitionId::try_from(format!("test:model:product-definition#{key}").as_str()).unwrap()
}

fn occurrence_id(key: &str) -> OccurrenceId {
    OccurrenceId::try_from(format!("test:model:occurrence#{key}").as_str()).unwrap()
}

/// The root and the definitions `a` and `b`, with the occurrences `rows`
/// states as owner, key and prototype.
fn structure(rows: &[(&str, &str, &str)]) -> (Vec<ProductDefinition>, Vec<Occurrence>) {
    let mut definitions = vec![
        ProductDefinition::root(definition_id("root"), ExternalDocument::default()),
        ProductDefinition::new(definition_id("a"), Storage::Embedded),
        ProductDefinition::new(definition_id("b"), Storage::Embedded),
    ];
    let mut occurrences = Vec::new();
    for (owner, key, prototype) in rows {
        definitions
            .iter_mut()
            .find(|definition| definition.id == definition_id(owner))
            .unwrap()
            .occurrences
            .push(occurrence_id(key));
        occurrences.push(Occurrence::new(
            occurrence_id(key),
            definition_id(prototype),
            None,
        ));
    }
    (definitions, occurrences)
}

fn keys(path: Option<Vec<&Occurrence>>) -> Option<Vec<&str>> {
    path.map(|path| {
        path.iter()
            .map(|step| {
                step.id
                    .as_str()
                    .trim_start_matches("test:model:occurrence#")
            })
            .collect()
    })
}

#[test]
fn a_path_runs_from_the_top_through_the_one_placement_of_each_definition() {
    let (definitions, occurrences) =
        structure(&[("root", "1", "a"), ("a", "2", "b"), ("b", "3", "leaf")]);
    let placements = Placements::new(&definitions, &occurrences);
    let leaf = &occurrences[2];
    let to = |top: &str| {
        keys(placements.path_to(leaf, |definition| definition.id == definition_id(top), sole))
    };
    assert_eq!(to("root"), Some(vec!["1", "2", "3"]));
    assert_eq!(to("a"), Some(vec!["2", "3"]));
    assert_eq!(to("b"), Some(vec!["3"]));
    assert_eq!(to("leaf"), None);
}

#[test]
fn a_definition_with_two_placements_has_the_path_that_the_caller_chooses() {
    let (definitions, occurrences) =
        structure(&[("root", "1", "a"), ("root", "2", "a"), ("a", "3", "leaf")]);
    let placements = Placements::new(&definitions, &occurrences);
    let leaf = &occurrences[2];
    assert_eq!(
        placements.path_to(leaf, ProductDefinition::is_root, sole),
        None
    );
    assert_eq!(
        keys(
            placements.path_to(leaf, ProductDefinition::is_root, |placements| {
                placements.first().copied()
            })
        ),
        Some(vec!["1", "3"])
    );
}

#[test]
fn definitions_that_place_one_another_have_no_path() {
    let (definitions, occurrences) = structure(&[("a", "1", "b"), ("b", "2", "a")]);
    let placements = Placements::new(&definitions, &occurrences);
    assert_eq!(
        placements.path_to(&occurrences[0], ProductDefinition::is_root, sole),
        None
    );
}
