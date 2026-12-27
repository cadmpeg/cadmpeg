// SPDX-License-Identifier: Apache-2.0
//! Bodies retired from the current geometry and stored states installed in
//! it.

use super::*;
use crate::edit::Editor;
use cadmpeg_ir::products::{Occurrence, ProductDefinition, Storage};

#[test]
fn a_switched_body_without_an_owner_entry_stays_with_the_definition_that_lists_it() {
    let mut document = configured();
    let child: ProductDefinitionId = id("product-definition", 2);
    let occurrence: OccurrenceId = id("occurrence", 1);
    let mut nested = ProductDefinition::new(child.clone(), Storage::Embedded);
    nested.bodies.push(id("body", 1));
    document.model.product_definitions[0].bodies.clear();
    document.model.product_definitions[0]
        .occurrences
        .push(occurrence.clone());
    document.model.product_definitions.push(nested);
    document
        .model
        .occurrences
        .push(Occurrence::new(occurrence, child, None));
    let held = document
        .design
        .evaluations
        .iter_mut()
        .find(|evaluation| evaluation.id == id("evaluation", 5))
        .unwrap();
    held.content = Some(with_bodies(&[1]));

    Editor::new(
        &mut document,
        &cadmpeg_ir::report::strictness::Strictness::default(),
    )
    .unwrap()
    .set_active_configuration(&definition(), &configuration(2))
    .unwrap();

    assert_eq!(
        document.model.product_definitions[1].bodies,
        vec![id::<BodyId>("body", 1)]
    );
    assert!(document.model.product_definitions[0].bodies.is_empty());
}
