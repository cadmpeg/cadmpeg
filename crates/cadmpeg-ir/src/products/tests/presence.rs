// SPDX-License-Identifier: Apache-2.0
//! Which instances and definitions stand in the current product.

use crate::document::CadIr;
use crate::ids::{OccurrenceId, ProductDefinitionId};
use crate::products::{
    Absence, ExternalDocument, NestedOverride, Occurrence, Presence, ProductDefinition, Storage,
};

fn definition(name: &str, occurrences: &[&str]) -> ProductDefinition {
    let id = ProductDefinitionId::mint(format!("test:model:product-definition#{name}")).unwrap();
    let mut definition = if name == "root" {
        ProductDefinition::root(id, ExternalDocument::default())
    } else {
        ProductDefinition::new(id, Storage::Embedded)
    };
    definition.occurrences = occurrences.iter().map(|name| occurrence_id(name)).collect();
    definition
}

fn occurrence_id(name: &str) -> OccurrenceId {
    OccurrenceId::mint(format!("test:model:occurrence#{name}")).unwrap()
}

fn occurrence(name: &str, prototype: &str) -> Occurrence {
    let prototype = format!("test:model:product-definition#{prototype}");
    let prototype = ProductDefinitionId::mint(prototype).unwrap();
    Occurrence::new(occurrence_id(name), prototype, None)
}

/// The root places `frame` and `spare`; both place `bolt`.
fn assembly() -> CadIr {
    let mut ir = CadIr::empty();
    ir.model.product_definitions = vec![
        definition("root", &["frame", "spare"]),
        definition("frame", &["frame-bolt"]),
        definition("spare", &["spare-pin"]),
        definition("bolt", &[]),
        definition("pin", &[]),
    ];
    ir.model.occurrences = vec![
        occurrence("frame", "frame"),
        occurrence("spare", "spare"),
        occurrence("frame-bolt", "bolt"),
        occurrence("spare-pin", "pin"),
    ];
    ir
}

#[test]
fn an_instance_is_absent_by_its_resolved_suppression_or_its_definition() {
    let mut ir = assembly();
    ir.model.occurrences[2].suppressed = Some(true);
    ir.model.occurrences[0].overrides = vec![NestedOverride {
        path: [occurrence_id("frame-bolt")].into_iter().collect(),
        transform: None,
        suppressed: Some(false),
        visible: None,
        representation: None,
    }];
    ir.model.product_definitions[4].active = Some(false);
    let presence = Presence::new(&ir);
    let [frame, spare, bolt, pin] = &ir.model.occurrences[..] else {
        panic!("four occurrences");
    };
    assert_eq!(presence.absence(&[bolt]), Some(Absence::Suppressed));
    assert_eq!(presence.absence(&[frame, bolt]), None);
    assert_eq!(presence.absence(&[spare, pin]), Some(Absence::Inactive));
}

#[test]
fn a_definition_below_a_suppressed_occurrence_alone_is_absent() {
    let mut ir = assembly();
    assert!(Presence::new(&ir).absent_definitions().is_empty());
    ir.model.occurrences[1].suppressed = Some(true);
    let absent = |ir: &CadIr| {
        let absent = Presence::new(ir).absent_definitions();
        let names = absent.into_iter().map(|id| id.as_str().to_owned());
        names.collect::<Vec<_>>()
    };
    assert_eq!(
        absent(&ir),
        [
            "test:model:product-definition#pin",
            "test:model:product-definition#spare"
        ]
    );
    ir.model.occurrences[2] = occurrence("frame-bolt", "pin");
    assert_eq!(absent(&ir), ["test:model:product-definition#spare"]);
}
