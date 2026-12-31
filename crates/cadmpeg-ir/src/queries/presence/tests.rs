// SPDX-License-Identifier: Apache-2.0
//! Which instances and definitions stand in the current product.

use crate::design::nested_override::NestedOverride;
use crate::document::CadIr;
use crate::ids::{BodyId, OccurrenceId, ProductDefinitionId};
use crate::products::{InstanceBodies, Occurrence, ProductDefinition, Storage};
use crate::provenance::ExternalDocument;
use crate::queries::presence::{Absence, AbsentParts, Presence};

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

fn suppression(path: &[&str], suppressed: bool) -> NestedOverride {
    NestedOverride {
        suppressed: Some(suppressed),
        ..NestedOverride::new(path.iter().map(|name| occurrence_id(name)).collect())
    }
}

fn absent(ir: &CadIr) -> [Vec<&str>; 3] {
    fn name(id: &str) -> &str {
        id.rsplit('#').next().unwrap()
    }
    let AbsentParts {
        definitions,
        occurrences,
        bodies,
    } = Presence::new(ir).absent_parts();
    [
        definitions.iter().map(|id| name(id.as_str())).collect(),
        occurrences.iter().map(|id| name(id.as_str())).collect(),
        bodies.iter().map(|id| name(id.as_str())).collect(),
    ]
}

#[test]
fn an_instance_is_absent_by_its_resolved_suppression_or_its_definition() {
    let mut ir = assembly();
    ir.model.occurrences[2].suppressed = Some(true);
    ir.model.occurrences[0].overrides = vec![suppression(&["frame-bolt"], false)];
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
    assert_eq!(absent(&ir), [Vec::<&str>::new(), vec![], vec![]]);
    ir.model.occurrences[1].suppressed = Some(true);
    let below = ["spare", "spare-pin"];
    assert_eq!(absent(&ir)[..2], [vec!["pin", "spare"], below.to_vec()]);
    ir.model.occurrences[2] = occurrence("frame-bolt", "pin");
    assert_eq!(absent(&ir)[..2], [vec!["spare"], below.to_vec()]);
}

#[test]
fn an_override_brings_a_component_back_or_takes_it_out() {
    let mut ir = assembly();
    ir.model.occurrences[2].suppressed = Some(true);
    assert_eq!(absent(&ir)[..2], [vec!["bolt"], vec!["frame-bolt"]]);
    ir.model.occurrences[0].overrides = vec![suppression(&["frame-bolt"], false)];
    assert_eq!(absent(&ir)[..2], [Vec::<&str>::new(), vec![]]);
    ir.model.occurrences[1].overrides = vec![suppression(&["spare-pin"], true)];
    assert_eq!(absent(&ir)[..2], [vec!["pin"], vec!["spare-pin"]]);
    ir.model.occurrences.push(occurrence("spare-2", "spare"));
    let root = &mut ir.model.product_definitions[0];
    root.occurrences.push(occurrence_id("spare-2"));
    assert_eq!(absent(&ir)[..2], [Vec::<&str>::new(), vec![]]);
}

#[test]
fn a_body_is_absent_where_no_present_part_shows_it() {
    let body = |name: &str| BodyId::mint(format!("test:model:body#{name}")).unwrap();
    let mut ir = assembly();
    let definitions = &mut ir.model.product_definitions;
    definitions[1].bodies = vec![body("shared")];
    definitions[2].bodies = vec![body("shared"), body("spare")];
    definitions[0].instance_bodies = vec![InstanceBodies {
        bodies: vec![body("cut")],
        ..InstanceBodies::new([occurrence_id("spare")].into_iter().collect())
    }];
    assert!(absent(&ir)[2].is_empty());
    ir.model.occurrences[1].suppressed = Some(true);
    assert_eq!(absent(&ir)[2], ["cut", "spare"]);
}

#[test]
fn a_definition_that_only_a_cycle_places_stands_for_itself() {
    let mut ir = assembly();
    let definitions = &mut ir.model.product_definitions;
    definitions.push(definition("loop", &["loop", "loop-pin"]));
    ir.model.occurrences.push(occurrence("loop", "loop"));
    ir.model.occurrences.push(occurrence("loop-pin", "pin"));
    ir.model.occurrences[1].suppressed = Some(true);
    let parts = [vec!["spare"], vec!["spare", "spare-pin"]];
    assert_eq!(absent(&ir)[..2], parts);
}

#[test]
fn relist_places_duplicate_id_in_the_last_named_owner() {
    let x = occurrence_id("x");
    let run = |b_has_x: bool| {
        let mut definitions = vec![
            definition("a", &[]),
            definition("b", if b_has_x { &["x"] } else { &[] }),
        ];
        let a_id = definitions[0].id.clone();
        let b_id = definitions[1].id.clone();
        crate::products::relist(
            &mut definitions,
            |d| &mut d.occurrences,
            &[(&x, &a_id), (&x, &b_id)],
        );
        (
            definitions[0].occurrences.clone(),
            definitions[1].occurrences.clone(),
        )
    };
    let (a_empty, b_empty) = run(false);
    let (a_existing, b_existing) = run(true);
    assert_eq!(a_empty, a_existing);
    assert_eq!(b_empty, b_existing);
    assert!(a_empty.is_empty());
    assert_eq!(b_empty, vec![x]);
}
