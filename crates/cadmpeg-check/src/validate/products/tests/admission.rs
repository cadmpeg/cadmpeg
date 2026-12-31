// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::products::{Occurrence, ProductDefinition, Storage};
use cadmpeg_ir::report::check::Finding;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::ExternalDocument;

fn occurrence(id: &str, prototype: &str) -> Occurrence {
    Occurrence::new(
        id.try_into().unwrap(),
        prototype.try_into().unwrap(),
        Some(Transform::identity()),
    )
}

fn definition(id: &str, occurrences: &[&str]) -> ProductDefinition {
    let mut definition = ProductDefinition::new(id.try_into().unwrap(), Storage::Embedded);
    definition.occurrences = occurrences
        .iter()
        .map(|id| (*id).try_into().unwrap())
        .collect();
    definition
}

fn findings(ir: &CadIr) -> Vec<Finding> {
    let mut ir = ir.clone();
    cadmpeg_ir::examples::add_document_root(&mut ir);
    let mut findings = Vec::new();
    super::super::check_products(&ir, &mut findings);
    findings
}

fn messages(ir: &CadIr) -> Vec<(Option<String>, String)> {
    findings(ir)
        .into_iter()
        .map(|finding| (finding.entity, finding.message))
        .collect()
}

fn missing_body(ir: &mut CadIr) {
    let mut row = definition("test:model:product#definition", &[]);
    row.bodies
        .push("test:model:body#missing".try_into().unwrap());
    ir.model.product_definitions.push(row);
}

fn assembly() -> CadIr {
    let mut ir = CadIr::empty();
    let mut root = definition("test:model:product#root", &["test:model:occurrence#part"]);
    root.storage = Storage::File {
        document: ExternalDocument::default(),
        source: None,
    };
    ir.model.product_definitions = vec![root, definition("test:model:product#part", &[])];
    ir.model.occurrences = vec![occurrence(
        "test:model:occurrence#part",
        "test:model:product#part",
    )];
    ir
}

#[test]
fn an_occurrence_has_exactly_one_owner() {
    let mut ir = assembly();
    ir.model.product_definitions[0].occurrences.clear();
    assert_eq!(
        messages(&ir),
        [(
            Some("test:model:occurrence#part".into()),
            "occurrence has no owning definition".into()
        )]
    );

    let mut ir = assembly();
    let mut other = definition("test:model:product#other", &["test:model:occurrence#part"]);
    other.storage = Storage::Embedded;
    ir.model.product_definitions.push(other);
    assert_eq!(
        messages(&ir),
        [(
            Some("test:model:product#other".into()),
            "occurrence has more than one owning definition".into()
        )]
    );

    let mut ir = assembly();
    // A bad reference does not leave the occurrences listed after it unowned.
    ir.model.product_definitions[0]
        .occurrences
        .insert(0, "test:model:occurrence#absent".try_into().unwrap());
    assert!(messages(&ir).is_empty());
    let report = crate::validate::validate_neutral(&ir).unwrap();
    let missing: Vec<_> = report
        .findings
        .iter()
        .filter(|finding| finding.entity.as_deref() == Some("test:model:product#root"))
        .map(|finding| (finding.rule.as_str(), finding.message.as_str()))
        .collect();
    assert_eq!(
        missing,
        [(
            "referential_integrity.unresolved-typed-reference",
            "references missing occurrence `test:model:occurrence#absent`"
        )]
    );
}

#[test]
fn a_definition_does_not_place_itself() {
    let mut ir = assembly();
    ir.model.product_definitions[1]
        .occurrences
        .push("test:model:occurrence#back".try_into().unwrap());
    ir.model.occurrences.push(occurrence(
        "test:model:occurrence#back",
        "test:model:product#root",
    ));
    assert_eq!(
        messages(&ir),
        [
            (
                Some("test:model:product#root".into()),
                "an occurrence places the root definition".into()
            ),
            (
                Some("test:model:product#part".into()),
                "product definition is the prototype of an occurrence it owns, directly or transitively".into()
            )
        ]
    );

    assert_eq!(findings(&ir)[1].related, ["test:model:product#root"]);

    let mut ir = assembly();
    ir.model.product_definitions[1]
        .occurrences
        .push("test:model:occurrence#self".try_into().unwrap());
    ir.model.occurrences.push(occurrence(
        "test:model:occurrence#self",
        "test:model:product#part",
    ));
    assert_eq!(
        messages(&ir),
        [(
            Some("test:model:product#part".into()),
            "product definition is the prototype of an occurrence it owns, directly or transitively".into()
        )]
    );
    assert!(findings(&ir)
        .iter()
        .all(|finding| finding.severity == cadmpeg_ir::report::Severity::Error));
}

#[test]
fn a_shared_definition_placed_twice_is_no_cycle() {
    let mut ir = assembly();
    ir.model.product_definitions[0]
        .occurrences
        .push("test:model:occurrence#again".try_into().unwrap());
    ir.model.occurrences.push(occurrence(
        "test:model:occurrence#again",
        "test:model:product#part",
    ));
    assert!(findings(&ir).is_empty());
}

#[test]
fn product_validation_keeps_definition_occurrence_finding_order() {
    let mut ir = CadIr::empty();
    missing_body(&mut ir);
    ir.model.occurrences.push(occurrence(
        "test:model:occurrence#bad",
        "test:model:product#absent",
    ));
    assert!(messages(&ir).is_empty());
    let report = crate::validate::validate_neutral(&ir).unwrap();
    let missing: Vec<_> = report
        .findings
        .iter()
        .filter(|finding| {
            finding.rule.as_str() == "referential_integrity.unresolved-typed-reference"
        })
        .map(|finding| (finding.entity.as_deref(), finding.message.as_str()))
        .collect();
    assert_eq!(
        missing,
        [
            (
                Some("test:model:product#definition"),
                "references missing body `test:model:body#missing`"
            ),
            (
                Some("test:model:occurrence#bad"),
                "references missing product definition `test:model:product#absent`"
            ),
        ]
    );
}
