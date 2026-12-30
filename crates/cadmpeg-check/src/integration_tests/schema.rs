// SPDX-License-Identifier: Apache-2.0

use crate::validate::validate_neutral;
use cadmpeg_ir::products::{ProductDefinition, ProductDefinitionKind};
use cadmpeg_ir::report::check::Check;

#[test]
fn typed_reference_walk_ignores_id_shaped_plain_strings() {
    let mut ir = cadmpeg_ir::CadIr::empty();
    let owner = cadmpeg_ir::ids::ProductDefinitionId::mint("test:model:product#owner")
        .expect("valid identity");
    let target = cadmpeg_ir::ids::BodyId::mint("test:model:body#missing").expect("valid identity");
    ir.model.product_definitions.push(ProductDefinition {
        id: owner.clone(),
        kind: Some(ProductDefinitionKind::Part),
        source_name: Some("test:model:name#not-a-reference".into()),
        label: None,
        description: None,
        part_number: None,
        title: None,
        bom_properties: std::collections::BTreeMap::new(),
        generated_from: None,
        bodies: vec![target.clone()],
        native_ref: None,
        storage: cadmpeg_ir::products::Storage::Embedded,
        occurrences: Vec::new(),
        instance_bodies: Vec::new(),
        representations: None,
        default_representation: None,
        units: None,
        general_tolerance: None,
        unstated: None,
        active: None,
    });

    let mut references = Vec::new();
    cadmpeg_ir::schema::EntitySchema::visit_references(
        &ir.model.product_definitions[0],
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &mut |reference| {
            references.push(reference.to_owned());
            Ok(())
        },
    )
    .expect("every entity states its typed references");
    assert_eq!(references, vec![target.as_str().to_owned()]);
    let mut borrowed_references = Vec::new();
    cadmpeg_ir::schema::EntitySchema::visit_references(
        &ir.model.product_definitions[0],
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &mut |reference| {
            borrowed_references.push(reference.to_owned());
            Ok(())
        },
    )
    .expect("every entity states its typed references");
    assert_eq!(borrowed_references, references);

    let report = validate_neutral(&ir).expect("validate the neutral model");
    assert!(report.findings.iter().any(|finding| {
        finding.check == Check::ReferentialIntegrity
            && finding.entity.as_deref() == Some(owner.as_str())
            && finding.message.contains(target.as_str())
    }));
    assert!(!report
        .findings
        .iter()
        .any(|finding| finding.message.contains("not-a-reference")));
}
