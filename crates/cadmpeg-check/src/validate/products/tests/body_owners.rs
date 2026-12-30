// SPDX-License-Identifier: Apache-2.0
//! Part 10: every body of the geometry is listed by exactly one definition's
//! `bodies` and by no `instance_bodies` entry, or by `instance_bodies` entries
//! and by no definition's `bodies` (§8.1).

use cadmpeg_ir::design::selection::OccurrencePath;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::products::{InstanceBodies, ProductDefinition, Storage};
use cadmpeg_ir::report::check::Finding;
use cadmpeg_ir::report::Severity;
use cadmpeg_ir::test_support::root_file_source;
use cadmpeg_ir::ExternalDocument;

fn cube() -> (CadIr, BodyId) {
    let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
    ir.source = Some(root_file_source());
    ir.model
        .product_definitions
        .retain(|definition| !definition.is_root());
    ir.model.product_definitions.push(ProductDefinition::root(
        "test:model:product-definition#root".try_into().unwrap(),
        ExternalDocument::default(),
    ));
    let body = ir.geometry.bodies[0].id.clone();
    (ir, body)
}

fn part(key: &str) -> ProductDefinition {
    ProductDefinition::new(
        format!("test:model:product-definition#{key}")
            .as_str()
            .try_into()
            .unwrap(),
        Storage::Embedded,
    )
}

fn owner_findings(ir: &CadIr) -> Vec<Finding> {
    const RULES: &[&str] = &[
        "products.body-listed-several-definitions",
        "products.body-listed-definition-and-instance-bodies",
        "products.body-listed-no-definition",
    ];
    let mut findings = Vec::new();
    super::super::check_products(ir, &mut findings);
    findings
        .into_iter()
        .filter(|finding| RULES.contains(&finding.rule.as_str()))
        .collect()
}

#[test]
fn a_body_is_listed_by_exactly_one_definition() {
    let (ir, body) = cube();
    let found = owner_findings(&ir);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].entity.as_deref(), Some(body.as_str()));
    assert_eq!(found[0].severity, Severity::Error);
    assert_eq!(found[0].rule.as_str(), "products.body-listed-no-definition");

    let (mut ir, body) = cube();
    ir.model.product_definitions[0].bodies.push(body.clone());
    let mut other = part("other");
    other.bodies.push(body.clone());
    ir.model.product_definitions.push(other);
    let found = owner_findings(&ir);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].entity.as_deref(), Some(body.as_str()));
    assert_eq!(found[0].severity, Severity::Error);
    assert_eq!(
        found[0].related,
        [
            "test:model:product-definition#other",
            "test:model:product-definition#root"
        ]
    );
}

#[test]
fn a_body_listed_once_or_by_instance_bodies_breaks_no_rule() {
    let (mut ir, body) = cube();
    ir.model.product_definitions[0].bodies.push(body.clone());
    assert!(owner_findings(&ir).is_empty());

    let (mut ir, body) = cube();
    ir.model.product_definitions[0]
        .instance_bodies
        .push(InstanceBodies {
            bodies: vec![body],
            ..InstanceBodies::new(OccurrencePath(Vec::new()))
        });
    assert!(owner_findings(&ir).is_empty());

    let (mut ir, _) = cube();
    ir.fragment = true;
    assert!(owner_findings(&ir).is_empty());
}

#[test]
fn a_body_an_instance_bodies_entry_shows_is_listed_by_no_definition() {
    let (mut ir, body) = cube();
    let mut other = part("other");
    other.bodies.push(body.clone());
    ir.model.product_definitions.push(other);
    ir.model.product_definitions[0]
        .instance_bodies
        .push(InstanceBodies {
            bodies: vec![body.clone()],
            ..InstanceBodies::new(OccurrencePath(Vec::new()))
        });
    let found = owner_findings(&ir);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].entity.as_deref(), Some(body.as_str()));
    assert_eq!(found[0].severity, Severity::Error);
    assert_eq!(found[0].related, ["test:model:product-definition#other"]);
    assert_eq!(
        found[0].rule.as_str(),
        "products.body-listed-definition-and-instance-bodies"
    );
}
